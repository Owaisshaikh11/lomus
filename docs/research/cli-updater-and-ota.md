# Rust CLI Self-Update, Installer UX & GitHub Releases OTA Security Research Report (December 2026)

> **Scope:** Primary-source evaluation for `lomus` issue [#125](https://github.com/Owaisshaikh11/lomus/issues/125), informing decision ticket [#132](https://github.com/Owaisshaikh11/lomus/issues/132) and potential amendments to [#77](https://github.com/Owaisshaikh11/lomus/issues/77) (CLI release pipeline & `lomus update`) and [#78](https://github.com/Owaisshaikh11/lomus/issues/78) (Android signed APK releases & `PackageInstaller` OTA).
>
> **Workspace Constraints Verified:**
> - Targets already verified in [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml): `x86_64-unknown-linux-musl` (static binary, **zero `NEEDED` dynamic entries**, **zero GTK/GLib**) and `x86_64-pc-windows-msvc`.
> - TLS & HTTP stack already compiled in `lomus-core`: `reqwest 0.12` (`default-features = false`, `features = ["json", "rustls-tls", "stream"]`), `rustls 0.23` (`ring`, `std`), `sha2 0.10`, `serde`, `serde_json`, `tokio`.
> - [`deny.toml`](../../deny.toml): **bans `openssl` and `openssl-sys`**, forbids unknown git sources, allows permissive licenses (`0BSD`, `Apache-2.0`, `Apache-2.0 WITH LLVM-exception`, `BSD-2-Clause`, `BSD-3-Clause`, `BSL-1.0`, `CDLA-Permissive-2.0`, `ISC`, `MIT`, `MPL-2.0`, `Unicode-3.0`, `Unlicense`, `Zlib`), warns on multiple crate versions.
> - Release profile in [`Cargo.toml`](../../Cargo.toml): `lto = "thin"`, `codegen-units = 1`, `strip = "symbols"`.
> - Workspace license: `MIT`.

---

## 1. Packaging & Self-Updater Architecture Options

Because `lomus-cli` already links `lomus-core` (which pulls in `reqwest` with `rustls-tls` + `ring`, `sha2`, `serde_json`, and `tokio`), adding a heavy updater framework duplicates dependencies that are already paid for.

### 1.1 Option Comparison Matrix

| Approach | Crates / Tools | License (`deny.toml` fit) | TLS / Crypto Stack | Static `musl` & Zero GTK3 | Binary Size / Compile Time Impact | Receipt / Manifest Coupling | Maintenance Burden |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **A. `cargo-dist` + `axoupdater`** | `cargo-dist` (`dist` **v0.34.0**), `axoupdater` (**v0.10.2**) | `MIT OR Apache-2.0` (pass) | Transitive via `axoasset` → `reqwest` (`rustls`; watch `aws-lc-rs` vs `ring` feature unification) | Supported (`x86_64-unknown-linux-musl` + Windows MSVC) | **Higher**: pulls `axoasset` + extra updater deps; risk of duplicate `reqwest`/crypto versions (`multiple-versions = "warn"`) | **Tight**: `axoupdater` reads `cargo-dist` JSON install receipts (`~/.config/<app>/` or `%LOCALAPPDATA%\<app>\`); won't update binaries installed without a receipt | **Medium**: `dist` owns/generates `release.yml`, installers, and `dist-workspace.toml`; periodic layout shifts across `0.x` releases |
| **B. Custom Workflow + `self_update`** | Custom `.github/workflows/release.yml` + `self_update` (**v1.4.0**) | `MIT` (pass; transitive `tar`, `flate2`, `zip` are `MIT`/`Apache-2.0`) | Defaults to `reqwest` + `rustls`; must use `default-features = false` + explicit client (`reqwest`/`ureq`) + `rustls` + archive features | Supported when `openssl`/`native-tls` are excluded | **Medium**: adds `self_update` wrapper, archive codecs, and optionally `zipsign` (`signatures` feature) or `checksums` feature | **None**: queries GitHub Releases directly (or consumes checksums) | **Low–Medium**: convenient builder API, but defaults to GitHub REST API calls (`api.github.com`) unless bypassed |
| **C. Custom Workflow + `self-replace` (Recommended)** | Custom `.github/workflows/release.yml` + `self-replace` (**v1.5.1**) + existing `reqwest`/`sha2` + `tar`/`flate2` (or `zip`) | `Apache-2.0` (`self-replace`), `MIT OR Apache-2.0` (`tar`, `flate2`), `MIT` (`zip`) — all pass | **Zero new TLS/crypto**: reuses `lomus-core`'s `reqwest` (`rustls-tls` + `ring`) and `sha2` | **Cleanest**: zero OpenSSL, zero GTK3, zero duplicate `reqwest` | **Lowest**: ~tiny delta over existing `lomus-cli` binary; fast incremental builds | **None**: full control over manifest JSON, redirect-based update check, and install-path detection | **Low**: ~150–250 lines of cohesive updater code, trivial to test against a local mock `axum` server (already a `dev-dependency` of `lomus-cli`!) |

### 1.2 Key Nuances Verified from Primary Sources
- **`cargo-dist` (`dist` v0.34.0) Strengths & Trade-offs:** Excellent when you want generated shell/PowerShell/Homebrew/Winget/MSI installers, `dist-manifest.json`, and built-in `github-attestations = true` support with minimal scripting. However, `axoupdater` strictly expects `cargo-dist` **install receipts** (written by its installers starting in v0.10.0), and its `axoasset` dependency can cause TLS/feature-unification friction in workspaces that pin `rustls` + `ring` (and `deny.toml` flags duplicate crate versions).
- **`self_update` (v1.4.0) Gotchas:**
  - Setting `default-features = false` with only `features = ["rustls"]` fails to compile — you must explicitly pick a client (`reqwest` or `ureq`).
  - Its `checksums` feature supports `Checksum::Sha256`, `Checksum::parse_digest("sha256:...")` (matching GitHub's asset `digest` field), and `Checksum::from_sums_file(...)`.
  - Its `signatures` feature uses **`zipsign`** specifically (not `minisign`).
  - Uses **`self-replace`** under the hood for the actual binary swap.
- **Why Option C (`self-replace` + existing `reqwest`/`sha2`) fits `lomus` best:**
  - `lomus-cli` only targets two platforms right now (`x86_64-unknown-linux-musl`, `x86_64-pc-windows-msvc`), and `.github/workflows/ci.yml` **already has** the verified static build + `readelf` + `cargo tree` GTK3 check.
  - `lomus-cli` already has `axum` and `tempfile` in `[dev-dependencies]`, making end-to-end mock-server tests for `#77`'s acceptance criteria straightforward without fighting `self_update`'s hardcoded GitHub URL assumptions.
  - **Note on archive format:** If both Linux and Windows publish `.tar.gz` (or `.tar.gz` on Linux + `.zip` on Windows), only `tar` + `flate2` (plus `zip` if shipping `.zip` on Windows) are needed — all permissive (`MIT` / `Apache-2.0`), pure Rust, and `musl`-safe.

---

## 2. Atomic Binary Replacement & Rollback

### 2.1 Linux / Unix Semantics
- **`ETXTBSY` ("Text file busy"):** You **cannot** open the currently executing binary for writing (`O_WRONLY` / `O_TRUNC`). Unix **does** allow unlinking or renaming over a running executable's directory entry; the running process continues executing its old inode until exit.
- **`EXDEV` ("Invalid cross-device link"):** Staging the new binary in `/tmp` (often `tmpfs`) and calling `rename(2)` to `~/.local/bin/lomus-cli` or `/usr/local/bin/lomus-cli` fails with `EXDEV` whenever the two paths sit on different mount points. **Always stage the temporary file inside the same parent directory as the destination binary** (`tempfile::NamedTempFile::new_in(target_dir)`).
- **Permissions & Durability:**
  1. Resolve `std::env::current_exe()`, then inspect symlinks carefully (`fs::canonicalize` avoids overwriting a symlink itself instead of its target — unless you detect a package-manager symlink and bail out, see §3.3).
  2. Preflight directory write permissions before downloading a multi-megabyte archive so root-owned installs fail cleanly.
  3. Copy/preserve mode bits (ensuring at least executable bit `0o755` on Unix, or copying `current_exe()`'s existing `Permissions`).
  4. Flush & `sync_all()` the staged file before swapping.
  5. Atomically swap via `rename(2)` (handled by `self-replace` on Unix) and ideally `fsync` the parent directory.
  6. Clean up the staging file on error (automatic with `NamedTempFile` drop guard).

### 2.2 Windows Semantics
- Windows aggressively locks the file backing a running `.exe`: you **cannot overwrite or delete** it directly (`ERROR_SHARING_VIOLATION` / `ERROR_ACCESS_DENIED`).
- **How `self-replace` (`mitsuhiko/self-replace` v1.5.1) solves this:**
  1. Relocates/renames the currently running `.exe` out of the way to a sibling temporary name in the same directory (e.g., `.__relocated__.exe` pattern).
  2. Moves/writes the new executable into the vacated original path.
  3. Schedules cleanup of the relocated old executable once the process exits (using short-lived helper / deferred deletion semantics) rather than leaving stale files behind until reboot (avoiding reliance on `MoveFileExW(..., MOVEFILE_DELAY_UNTIL_REBOOT)`).
- **Why not hand-roll Windows replacement:** Getting antivirus interaction, `FILE_SHARE_DELETE` handles, retry/backoff on transient locks, and post-exit temp cleanup right across Windows 10/11 filesystems is subtle; `self-replace` (Apache-2.0, zero heavy deps) is battle-tested across `self_update`, `uv`/CLI tooling patterns, and others.

### 2.3 Rollback & Pre-Swap Sanity Checks
1. **Verify integrity before touching the target directory:** Download to temp dir → verify SHA-256 (and optional signature) → extract binary → run optional lightweight smoke check (e.g., `<staged_bin> --version` returning exit 0 and matching expected SemVer) → only *then* invoke `self_replace::self_replace(&staged_bin)`.
2. **Rollback guarantee:** Because verification and extraction happen strictly before `self_replace`, any network drop, corrupt archive, checksum mismatch, or wrong-architecture binary leaves the existing binary completely untouched.
3. **Temp-dir cleanup:** Keep staged downloads in a `tempfile::TempDir` created inside the target binary's directory (falling back to OS temp dir only for read-only preflight failure messages), so crashes or `Ctrl-C` leave at most one cleaned-up temp entry.

---

## 3. Supply-Chain Verification, Installer UX & Package-Manager Detection

### 3.1 Verification Mechanism Comparison (Threat Model: GitHub Releases)

| Threat Scenario | Raw `SHA256SUMS.txt` (same host) | GitHub Asset `digest` + **Immutable Releases** | **`minisign`** (`minisign-verify`) | **Sigstore / GitHub Artifact Attestations** (`actions/attest-build-provenance`) |
| :--- | :--- | :--- | :--- | :--- |
| **Truncated / corrupted download** | Protected | Protected | Protected | Protected |
| **Network MITM (if TLS broken)** | Weak (same host) | Weak (same API host) | **Protected** | **Protected** |
| **GitHub Release asset overwritten post-publish** | ❌ **Vulnerable** (attacker edits asset + checksums) | **Protected** (immutable release locks tags & assets permanently) | **Protected** (cannot forge `.minisig` without offline private key) | **Protected** (no valid cert/Rekor entry for swapped file) |
| **Stolen static signing key** | N/A | N/A | ❌ Static key valid until users update pinned pubkey | **Mitigated** (ephemeral OIDC cert; no long-term key to steal) |
| **Compromised active CI runner** | ❌ Vulnerable | ❌ Vulnerable | ❌ Vulnerable *if* private key is in CI secrets | ❌ Vulnerable during run, **but permanently logged in public Rekor transparency log** |
| **Verifiable inside `lomus-cli`?** | ✅ Trivial (`sha2 0.10`, already in workspace) | ✅ Simple (parse `sha256:` field or `SHA256SUMS.txt`) | ✅ **Very easy** (`minisign-verify`: pure Rust, **zero external deps**, MIT, Ed25519 + SLH-DSA) | ⚠️ **Heavy**: `sigstore-rs` (Apache-2.0) pulls `aws-lc-rs` or `openssl` (`rustls-tls` vs `native-tls`), inflating compile time & binary size; best for external `gh attestation verify` |

**Primary-source GitHub supply-chain features (2025–2026):**
- **Release Asset `digest`:** GitHub automatically computes and exposes `digest: "sha256:<hex>"` on release assets in the REST API, GraphQL API, UI, and `gh release view`.
- **Immutable Releases:** Locking releases at the repo/org level prevents modifying/adding/deleting published assets and prevents moving or deleting (or even reusing after deletion) the release Git tag. It requires a **draft → upload all assets → publish** workflow and automatically emits a release attestation verifiable via `gh release verify-asset`.
- **GitHub Artifact Attestations:** `actions/attest-build-provenance` (wrapping `actions/attest`) is **free on public repositories**, requires `id-token: write`, `contents: read`, and `attestations: write`, and lets security-conscious users run `gh attestation verify <file> --owner Owaisshaikh11`.

**Recommended Layered Approach for Lomus:**
1. Enable **Immutable Releases** on `Owaisshaikh11/lomus` and use a draft-then-publish release workflow.
2. Publish `SHA256SUMS.txt` (plus a static `release-manifest.json`, see §4) **and** attach `actions/attest-build-provenance` for external `gh attestation verify` verification.
3. Verify SHA-256 unconditionally in both installer scripts and `lomus update`.
4. **Optional v1.1 hardening (low cost):** Sign `SHA256SUMS.txt` with `minisign` (`SHA256SUMS.txt.minisig`) using a key outside GitHub Releases storage and verify inside `lomus update` via `minisign-verify` (MIT, pure Rust, zero external deps).

### 3.2 Installer UX & Security (`curl | sh` & `irm | iex`)
- **Linux / POSIX (`install.sh`):**
  - Strict POSIX `sh` (not bash-only), `set -eu`.
  - Use `curl --proto '=https' --tlsv1.2 -fsSL` (fallback to `wget` if absent).
  - Create workspace with `mktemp -d` and register `trap 'rm -rf "$tmp_dir"' EXIT`.
  - Download archive + `SHA256SUMS.txt`, verify SHA-256 (`sha256sum -c` / `shasum -a 256 -c`) before extracting.
  - Install to **`~/.local/bin`** (user-space, XDG-friendly, **no `sudo`**). Support overrides like `LOMUS_INSTALL_DIR` and `LOMUS_NO_MODIFY_PATH=1` (modeled on `uv`'s `UV_NO_MODIFY_PATH`).
- **Windows / PowerShell (`install.ps1`):**
  - Set `$ErrorActionPreference = 'Stop'` and enforce TLS 1.2+.
  - Stage inside a unique directory under `$env:TEMP` with `try { ... } finally { Remove-Item -Recurse -Force }`.
  - Verify SHA-256 via `Get-FileHash -Algorithm SHA256`.
  - Install to **`%LOCALAPPDATA%\Programs\lomus\bin`** (user-space, **no UAC / Admin prompt**). Deduplicate before appending to User `PATH`; support `-NoModifyPath` / `LOMUS_NO_MODIFY_PATH=1`.
- **Risk disclosure in docs:** Note the inherent truncation/blind-execution hazard of piping directly into `sh`/`iex` and document the two-step alternative (download script → inspect → run).

### 3.3 Detecting External Package-Manager Installs
To prevent `lomus update` from corrupting or fighting externally managed binaries, follow the precedents established by **`mise`** and **`uv`**:

| Manager / Condition | Detection Heuristic (canonicalized `current_exe()`) | Recommended Action / Message |
| :--- | :--- | :--- |
| **Explicit marker file** (AUR, Homebrew, Nix packagers) | Sibling/prefix marker file (e.g., `../lib/lomus/.disable-self-update` or `../lib/.disable-self-update`, matching `mise`'s pattern) | Refuse self-update; print generic package-manager message (or marker file contents if non-empty) |
| **Compile-time opt-out** | Optional Cargo feature / env flag (e.g., `no-self-update`) for distro packagers | Disable `lomus update` replacement path entirely |
| **Homebrew** | Path contains `/Cellar/` under `/opt/homebrew/`, `/usr/local/`, or `/home/linuxbrew/.linuxbrew/` | Advise `brew upgrade lomus` |
| **Nix** | Path starts with `/nix/store/` | Advise updating via Nix (`nix profile upgrade` / flake / Home Manager) |
| **Scoop (Windows)** | Path contains `\scoop\apps\` (or under `$env:SCOOP`) | Advise `scoop update lomus` |
| **WinGet (Windows)** | Path contains `\Microsoft\WinGet\Packages\` or `\Microsoft\WinGet\Links\` | Advise `winget upgrade <Package.Id>` |
| **Read-only / System path** | Non-writable parent directory (e.g., `/usr/bin`, `/usr/local/bin` without root) or `EACCES` | Advise updating via system package manager / AUR helper (never suggest blind `sudo lomus update`) |

---

## 4. GitHub Releases Update-Check Strategies (Rate-Limit Safe)

### 4.1 The Unauthenticated API Trap
- **Primary rate limit:** `api.github.com` allows only **60 requests/hour per IP address** for unauthenticated clients (shared corporate NATs, universities, coffee shops, VPNs, and carrier-grade NAT hit `403`/`429` quickly). Authenticated requests get **5,000 requests/hour**.
- **Conditional requests (`ETag` / `If-None-Match` → `304 Not Modified`) caveat:** Per official GitHub REST API docs, a `304 Not Modified` response **does NOT count against your primary rate limit *only if* the request was correctly authorized with an `Authorization` header**. Do **not** rely on unauthenticated `ETag` polling to bypass the 60 req/hr/IP cap!

### 4.2 Zero-API-Quota Strategies (Recommended)
GitHub's web frontend routes do **not** consume `api.github.com` REST quota:

1. **`HEAD` / `GET https://github.com/Owaisshaikh11/lomus/releases/latest` (redirect disabled):**
   - Returns HTTP **`302 Found`** with `Location: https://github.com/Owaisshaikh11/lomus/releases/tag/vX.Y.Z`.
   - Zero body bytes, zero API quota consumed, trivial tag extraction.
2. **Static `https://github.com/Owaisshaikh11/lomus/releases/latest/download/<fixed-name>` asset:**
   - GitHub permanently `302`-redirects to the latest non-prerelease release's asset **without touching `api.github.com`**.
   - **Requirement:** the asset filename must be **constant across releases** (e.g., `release-manifest.json` or `SHA256SUMS.txt`, not `lomus-v0.1.0.json`).
   - **Best pattern for Lomus:** Publish a tiny **`release-manifest.json`** asset alongside every release containing:
     ```json
     {
       "version": "0.1.0",
       "tag": "v0.1.0",
       "published_at": "2026-12-21T00:00:00Z",
       "notes_url": "https://github.com/Owaisshaikh11/lomus/releases/tag/v0.1.0",
       "assets": {
         "x86_64-unknown-linux-musl": {
           "filename": "lomus-cli-x86_64-unknown-linux-musl.tar.gz",
           "sha256": "..."
         },
         "x86_64-pc-windows-msvc": {
           "filename": "lomus-cli-x86_64-pc-windows-msvc.zip",
           "sha256": "..."
         }
       },
       "android": {
         "version_name": "0.1.0",
         "version_code": 100,
         "filename": "lomus-android-0.1.0.apk",
         "sha256": "..."
       }
     }
     ```
   - Fetching this single static URL gives both Desktop TUI and Android OTA exact version comparison, download filenames, and SHA-256 digests with **zero `api.github.com` quota usage**.
3. **Optional API fallback:** Query `https://api.github.com/repos/Owaisshaikh11/lomus/releases/latest` only if the user explicitly requests full release notes (or passes `GITHUB_TOKEN`/`GH_TOKEN`, where authenticated `ETag`/`If-None-Match` `304`s *are* free).

### 4.3 Caching, TTL & Offline/Proxy Resilience (TUI Checks)
- **Cache file:** Store `{ checked_at, latest_version, dismissed_version, etag, notes_url }` in the OS cache dir (`$XDG_CACHE_HOME/lomus/update-check.json` on Linux, `%LOCALAPPDATA%\lomus\cache\update-check.json` on Windows).
- **TTL:** **24 hours** between background checks (bypassed on explicit `lomus update` / Settings → "Check for updates").
- **Opt-out & automation safety:** Skip background checks automatically when:
  - `LOMUS_NO_UPDATE_CHECK=1` (or user setting in TUI Settings is disabled),
  - `CI` env var is set,
  - non-interactive stdout/stderr (or running data/script subcommands).
- **Non-blocking & fail-silent:** Spawn on a background Tokio task with a short timeout (**2–3 seconds**), let `reqwest` respect `HTTP_PROXY` / `HTTPS_PROXY` / `NO_PROXY`, and silently ignore offline/DNS/TLS/captive-portal/parse failures (log at `tracing::debug!` only).
- **SemVer strictness:** Parse `tag.trim_start_matches('v')` as SemVer, ignore prereleases (`!ver.pre.is_empty()`), and compare against `env!("CARGO_PKG_VERSION")` (notify only when `latest > current`).

---

## 5. Android `PackageInstaller` OTA Caveats (Relevant to #78)

### 5.1 Keystore Stability & Key Rotation (APK Signature Scheme v3 / v3.1)
- **Single-key risk:** Android refuses in-place upgrades signed by a different certificate (`INSTALL_FAILED_UPDATE_INCOMPATIBLE` / `STATUS_FAILURE_CONFLICT`), forcing users to uninstall and **wipe local app data**. Never rely on ephemeral or debug keystores for releases; maintain encrypted offline backups of the release keystore outside GitHub Secrets.
- **APK Signature Scheme v3 (API 28+) & v3.1 (API 33+):** If you ever must rotate keys, generate a cryptographic **signing certificate lineage** with `apksigner`:
  ```sh
  apksigner rotate --out lineage.xml \
    --old-signer --ks old.keystore --ks-key-alias old_alias \
    --new-signer --ks new.keystore --ks-key-alias new_alias

  apksigner sign \
    --ks old.keystore --ks-key-alias old_alias \
    --next-signer \
    --ks new.keystore --ks-key-alias new_alias \
    --lineage lineage.xml \
    app-release.apk
  ```
  - **v3.1 (Android 13+):** By default, modern `apksig`/Gradle tooling places the rotated signer in a v3.1 block (for Android 13+) while retaining the original signer in v3 (for Android 12 and below) so older devices continue verifying seamlessly.
- **Verify in CI:** Run `apksigner verify --verbose --print-certs <apk>` in the release workflow before publishing.

### 5.2 `REQUEST_INSTALL_PACKAGES` UX on Android 12–16
- **Permission gate (API 26+):** Before launching an install, check `packageManager.canRequestPackageInstalls()`. If `false`, show a clear rationale and deep-link to `Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES` with `Uri.parse("package:$packageName")`.
- **Use `PackageInstaller.Session`, not legacy intents:**
  - Create `SessionParams(MODE_FULL_INSTALL)`, stream APK bytes via `session.openWrite("base.apk", 0, apkSize)`, call `session.fsync(out)`, then `session.commit(intentSender)` using `PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE` (mutability flag required on API 31+).
  - Set `SessionParams.setPackageSource(...)` (API 33+, e.g., `PACKAGE_SOURCE_LOCAL_FILE` or `PACKAGE_SOURCE_STORE`).
- **`USER_ACTION_NOT_REQUIRED` (API 31+):** Setting `params.setRequireUserAction(SessionParams.USER_ACTION_NOT_REQUIRED)` lets an app holding `REQUEST_INSTALL_PACKAGES` self-update without redundant confirmation prompts **only if all conditions hold**:
  1. Target app's `targetSdkVersion` meets OS threshold (**API 29** on Android 12, **API 30** on Android 13, **API 31** on Android 14, **API 33+** on Android 15+).
  2. The installer is **updating itself** (or is the installer of record / update owner via `setRequestUpdateOwnership(true)`).
  - *Always still handle `STATUS_PENDING_USER_ACTION`* as a fallback and launch `Intent.EXTRA_INTENT` with `FLAG_ACTIVITY_NEW_TASK`.
- **Android 14+ foreground context:** Never trigger installation commits silently from the background; initiate from an active foreground Activity/UI action.
- **Android 16+ / Developer Verification (2026–2027 rollout):** Google's **Android Developer Verification** (`com.google.android.verifier`) is rolling out verification requirements for sideloaded APKs on certified Android devices. Unregistered apps face blocking by default and require users to traverse a friction-heavy "Advanced Flow" (Developer Options + risk warnings + PIN/biometrics + cooldown delay). Plan for whether the Lomus maintainer will register under the free limited-distribution / standard developer tier, and document this in release notes.
- **Google Play restriction:** `REQUEST_INSTALL_PACKAGES` is heavily restricted by Google Play policy for general self-updating apps. This is compatible with ADR-0004 (sideloaded GitHub APKs), but would need stripping/a separate flavor if Lomus ever ships on Play.

### 5.3 Verification, Downgrade & Signature-Mismatch Recovery
1. **Hash before handing to `PackageInstaller`:** Download the APK into app-private cache (`cacheDir/updates/`), verify SHA-256 against the manifest/checksum file, and delete corrupt files immediately on mismatch.
2. **Prevent accidental downgrades:** Compare integer **`versionCode`** (not just `versionName`) before downloading. Guarantee CI monotonically increments `versionCode` from release tags (e.g., deterministic SemVer mapping or tag counter).
3. **Map every `PackageInstaller` callback status to actionable UX:**
   - `STATUS_PENDING_USER_ACTION` → launch `EXTRA_INTENT` with `FLAG_ACTIVITY_NEW_TASK`.
   - `STATUS_SUCCESS` → clean up cached APK.
   - `STATUS_FAILURE_CONFLICT` (`INSTALL_FAILED_UPDATE_INCOMPATIBLE` / `EXTRA_OTHER_PACKAGE_NAME`) → explain certificate mismatch (e.g., debug/local build installed vs signed release APK) and warn that uninstalling clears local app data before reinstalling.
   - `STATUS_FAILURE_INVALID` → corrupt APK / manifest / signature; delete cached file and offer retry.
   - `STATUS_FAILURE_INCOMPATIBLE` → `minSdk`, ABI, or hardware mismatch.
   - `INSTALL_FAILED_VERSION_DOWNGRADE` (via `EXTRA_STATUS_MESSAGE`) → inform user a newer version is already installed.
4. **Update check endpoint:** Reuse the exact same `release-manifest.json` URL (§4.2) instead of polling `api.github.com` unauthenticated.

---

## 6. Decision Summary for #132 (Proposed Amendments to #77 and #78)

| Decision Area | Recommended Default | Alternative |
| :--- | :--- | :--- |
| **Packaging & self-updater (#77)** | Custom `.github/workflows/release.yml` (extending existing `ci.yml` matrix) + thin updater using **`self-replace`** + existing `reqwest` (`rustls-tls`/`ring`) & `sha2` | `cargo-dist` (`v0.34.0`) + `axoupdater` (if multi-channel Homebrew/Winget/MSI automation becomes a priority) |
| **Atomic replacement** | Stage in `current_exe().parent()` (`NamedTempFile::new_in`), verify SHA-256 (+ optional `--version` smoke test), swap with `self-replace` | Hand-rolled OS code (not recommended for Windows) |
| **Supply chain** | Enable GitHub **Immutable Releases** (draft-then-publish), publish `SHA256SUMS.txt` + `release-manifest.json`, emit `actions/attest-build-provenance`; optionally add `minisign-verify` (MIT, zero deps) in v1.1 | Embed `sigstore-rs` (rejected: heavy `aws-lc-rs`/`openssl` dep) |
| **Installers & pkg-manager guard** | POSIX `install.sh` (`~/.local/bin`, `set -eu`, `mktemp -d`, SHA-256 check, `LOMUS_NO_MODIFY_PATH=1`) + `install.ps1` (`%LOCALAPPDATA%\Programs\lomus\bin`); detect Homebrew/Nix/Scoop/WinGet + `.disable-self-update` marker file | `cargo-dist` generated installers |
| **Update-check endpoint (#77 & #78)** | Static `https://github.com/<owner>/<repo>/releases/latest/download/release-manifest.json` (zero API quota!), 24h TTL cache, 2–3s timeout, silent fail-open, `LOMUS_NO_UPDATE_CHECK=1` opt-out | `api.github.com/.../releases/latest` (hits 60 req/hr/IP unauthenticated) |
| **Android OTA (#78)** | Keystore backup + `apksigner verify` in CI (+ v3/v3.1 rotation lineage if ever rotated), `PackageInstaller.Session` + `USER_ACTION_NOT_REQUIRED` with `STATUS_PENDING_USER_ACTION` fallback, `versionCode` downgrade guard, explicit conflict/signature UX | Legacy `ACTION_INSTALL_PACKAGE` (avoid) |

---

## 7. Primary Sources

- **Cargo / Crates & Tooling:**
  - `cargo-dist`: https://github.com/axodotdev/cargo-dist (and docs: https://axodotdev.github.io/cargo-dist/)
  - `axoupdater`: https://github.com/axodotdev/axoupdater / https://crates.io/crates/axoupdater
  - `self-replace`: https://github.com/mitsuhiko/self-replace / https://docs.rs/self-replace/
  - `self_update`: https://github.com/jaemk/self_update / https://docs.rs/self_update/
  - `minisign-verify`: https://github.com/jedisct1/rust-minisign-verify / https://docs.rs/minisign-verify/
  - `sigstore-rs`: https://github.com/sigstore/sigstore-rs / https://docs.rs/sigstore/
  - `tar`, `flate2`, `zip`: https://crates.io/crates/tar, https://crates.io/crates/flate2, https://crates.io/crates/zip
- **GitHub Releases, Rate Limits & Supply Chain:**
  - Linking to releases (`/releases/latest/download/...`): https://docs.github.com/en/repositories/releasing-projects-on-github/linking-to-releases
  - REST API rate limits & conditional requests (`ETag`/`304`): https://docs.github.com/en/rest/using-the-rest-api/rate-limits-for-the-rest-api and https://docs.github.com/en/rest/using-the-rest-api/best-practices-for-using-the-rest-api
  - Immutable releases: https://docs.github.com/en/code-security/supply-chain-security/understanding-your-software-supply-chain/immutable-releases
  - Release asset digests: https://docs.github.com/en/rest/releases/assets
  - Artifact Attestations (`actions/attest-build-provenance` / `actions/attest`): https://docs.github.com/en/actions/security-for-actions/using-artifact-attestations
- **CLI Self-Update Disable Precedents:**
  - `mise` self-update detection & `.disable-self-update` marker: https://mise.jdx.dev/cli/self-update.html
  - `uv` installer env vars (`UV_NO_MODIFY_PATH`, `UV_UNMANAGED_INSTALL`): https://docs.astral.sh/uv/getting-started/installation/
- **Android `PackageInstaller` & Signing:**
  - `PackageInstaller` & `SessionParams`: https://developer.android.com/reference/android/content/pm/PackageInstaller and https://developer.android.com/reference/android/content/pm/PackageInstaller.SessionParams
  - APK Signature Scheme v3 / v3.1 & key rotation: https://source.android.com/docs/security/features/apksigning/v3 and https://developer.android.com/tools/apksigner
  - `REQUEST_INSTALL_PACKAGES` & Play policy: https://support.google.com/googleplay/android-developer/answer/12085295
  - `Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES` & `canRequestPackageInstalls()`: https://developer.android.com/reference/android/provider/Settings#ACTION_MANAGE_UNKNOWN_APP_SOURCES
