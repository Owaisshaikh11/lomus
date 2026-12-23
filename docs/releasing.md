# Releasing Lomus

Lomus uses **unified stable SemVer tags (`vX.Y.Z`)** across the `lomus` CLI and (once `#50` / `#78` ship) the Android APK. Prerelease suffixes (`-alpha`, `-beta`, `-rc`) and separate `android-v*` tags are rejected by `.github/workflows/release.yml` so GitHub's `/releases/latest/download/release-manifest.json` endpoint always resolves consistently.

## One-Time Repository Setup

Before cutting **`v0.1.0`**, verify the following in GitHub repository settings for `Owaisshaikh11/lomus`:

- **Enable Immutable Releases** (*Settings → General → Releases → Enable release immutability*). Once a draft release is published, its assets and tag are permanently locked; `.github/workflows/release.yml` follows the required `draft → upload all assets → verify → publish` order.
- Ensure `actions/attest@v4` attestations are permitted for the repository (default on GitHub.com).

## Maintainer Release Checklist

1. **Confirm CI is green on `main`**
   - Verify `.github/workflows/ci.yml` (lint, `cargo-deny`, workspace tests, Docker build, static CLI packaging) is passing on the target `main` commit.
2. **Open a release prep PR (`chore(release): vX.Y.Z`)**
   - Update `[workspace.package] version` in [`Cargo.toml`](../Cargo.toml) (and Android `versionName` once `#50` exists).
   - Regenerate [`CHANGELOG.md`](../CHANGELOG.md) with [`git-cliff`](https://git-cliff.org/) using [`cliff.toml`](../cliff.toml):
     ```bash
     git-cliff --tag vX.Y.Z -o CHANGELOG.md
     ```
   - Review the generated `## [X.Y.Z] - YYYY-MM-DD` section (it becomes the GitHub Release body verbatim; `release.yml` fails if missing or empty). Internal `refactor`, `chore`, `ci`, `docs`, `test`, `style`, and `build` commits are omitted unless marked breaking (`!` or `BREAKING CHANGE`).
   - Run the local validation helper as a sanity check:
     ```bash
     python3 scripts/release.py validate \
       --tag vX.Y.Z \
       --cargo-toml Cargo.toml \
       --changelog CHANGELOG.md \
       --notes-out /tmp/lomus-release-notes.md
     ```
3. **Merge the prep PR** into `main` and pull the updated `main`.
4. **Create and push an annotated SemVer tag** pointing to the merged `main` commit (`release.yml` rejects tags not reachable from `origin/main`):
   ```bash
   git checkout main && git pull --ff-only origin main
   git tag -a vX.Y.Z -m "Release vX.Y.Z"
   git push origin vX.Y.Z
   ```
5. **Wait for `.github/workflows/release.yml` to finish**
   - `validate`: verifies tag is reachable from `origin/main`, matches `^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$`, matches `Cargo.toml`, and has a non-empty `## [X.Y.Z]` section in `CHANGELOG.md`.
   - `build-cli`: builds static `x86_64-unknown-linux-musl` (`lomus`, zero `NEEDED`, zero GTK/GLib) and `x86_64-pc-windows-msvc` (`lomus.exe`), verifies `--version` prints `lomus X.Y.Z`, and packages archives with the binary at the archive root.
   - `publish`: downloads archives, generates `SHA256SUMS.txt` and `release-manifest.json`, verifies checksums, runs `actions/attest@v4` over both archives + `SHA256SUMS.txt` + `release-manifest.json`, creates a draft release, uploads all assets, verifies the exact draft asset list, and publishes last (`--draft=false --latest`).
6. **Verify the published release and run a clean smoke test**
   - Verify immutable release assets and SLSA provenance attestations:
     ```bash
     gh release verify-asset vX.Y.Z lomus-vX.Y.Z-x86_64-unknown-linux-musl.tar.gz --repo Owaisshaikh11/lomus
     gh release verify-asset vX.Y.Z lomus-vX.Y.Z-x86_64-pc-windows-msvc.zip --repo Owaisshaikh11/lomus
     gh release verify-asset vX.Y.Z SHA256SUMS.txt --repo Owaisshaikh11/lomus
     gh release verify-asset vX.Y.Z release-manifest.json --repo Owaisshaikh11/lomus
     gh attestation verify lomus-vX.Y.Z-x86_64-unknown-linux-musl.tar.gz --repo Owaisshaikh11/lomus
     ```
   - Run a clean installer smoke test once `#136` ships (`install.sh` / `install.ps1`), or extract the archive into a temp directory and verify `lomus --version` and `sha256sum -c SHA256SUMS.txt`.
7. **Never delete or reuse tags**
   - Immutable Releases locks published tags and assets. If a defect is found after publishing, fix forward with a new patch release (`vX.Y.(Z+1)`).

## Artifact & Manifest Contract

Shared across the CLI release pipeline (`#77`), installers (`#136`), self-updater (`#137`), and future Android releases (`#78`):

- Linux archive: `lomus-v<version>-x86_64-unknown-linux-musl.tar.gz` (contains `lomus` at archive root, mode `0755`)
- Windows archive: `lomus-v<version>-x86_64-pc-windows-msvc.zip` (contains `lomus.exe` at archive root)
- `SHA256SUMS.txt`: lowercase `<sha256>  <filename>` entries covering the platform archives
- `release-manifest.json`: fixed-name manifest served at `releases/latest/download/release-manifest.json`:
  ```json
  {
    "version": "0.1.0",
    "tag": "v0.1.0",
    "published_at": "2026-12-23T00:00:00Z",
    "notes_url": "https://github.com/Owaisshaikh11/lomus/releases/tag/v0.1.0",
    "assets": {
      "x86_64-unknown-linux-musl": {
        "filename": "lomus-v0.1.0-x86_64-unknown-linux-musl.tar.gz",
        "sha256": "<lowercase-hex>"
      },
      "x86_64-pc-windows-msvc": {
        "filename": "lomus-v0.1.0-x86_64-pc-windows-msvc.zip",
        "sha256": "<lowercase-hex>"
      }
    }
  }
  ```

Offline `minisign` signing (`SHA256SUMS.txt.minisig` + `minisign-verify`) is intentionally deferred to v1.1 hardening. Do **not** embed `sigstore-rs` in `lomus`.

## Android Release Prep (`#78`)

These items track future Android APK release readiness and do not block CLI-only releases:

- **Unified tags & `versionCode`**: Keep using unified `vX.Y.Z` tags. Derive Android `versionCode` deterministically as `MAJOR * 100000 + MINOR * 1000 + PATCH` (assert `MINOR < 100` and `PATCH < 1000` in CI) so upgrades remain strictly monotonic without mutable CI state.
- **Manifest extension**: Once `#50` / `#78` ship, add the optional `"android": { "version_name", "version_code", "filename", "sha256" }` block to `release-manifest.json` in `scripts/release.py` and attach the signed APK from a `build-android` job before `publish` finalizes the draft release.
- **Encrypted offline keystore backups**: Store encrypted offline backups of the Android release signing keystore outside GitHub Secrets. Losing the key or switching certificates breaks in-place upgrades (`INSTALL_FAILED_UPDATE_INCOMPATIBLE`).
- **Signing certificate verification & rotation**: Run `apksigner verify --verbose --print-certs <apk>` in `release.yml` before publishing. If key rotation is ever needed, generate an **APK Signature Scheme v3 / v3.1 signing certificate lineage** using `apksigner rotate` so existing installs can upgrade smoothly across the new key:
  ```bash
  apksigner rotate \
    --out signing-lineage \
    --old-signer --ks old-release.jks --ks-key-alias <old-alias> \
    --new-signer --ks new-release.jks --ks-key-alias <new-alias>
  ```
- **Android Developer Verification (2026–2027, non-blocking tracking item)**: Track Google's Android Developer Verification rollout for sideloaded apps on certified Android devices. Decide between free limited-distribution registration vs. standard developer registration before public launch.
