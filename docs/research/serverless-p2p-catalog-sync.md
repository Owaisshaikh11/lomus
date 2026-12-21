# Serverless Multi-Device Catalog Sync Protocols and Peer Trust over LAN / Tailscale

- **Research Ticket:** [Owaisshaikh11/lomus#124](https://github.com/Owaisshaikh11/lomus/issues/124)
- **Parent Map:** [Owaisshaikh11/lomus#123](https://github.com/Owaisshaikh11/lomus/issues/123)
- **Unblocks:** [Owaisshaikh11/lomus#129](https://github.com/Owaisshaikh11/lomus/issues/129) (reopens [ADR-0002](../adr/0002-hybrid-trigger-first-sync-topology.md))
- **Status:** Primary-source research report (throwaway branch `research/serverless-p2p-catalog-sync`; no PR)

## Executive Summary

Removing `lomus-server`, Postgres, and cloud relays turns Lomus into a multi-master, offline-first system across Linux, Windows, and Android **Devices** connected intermittently over LAN mDNS and optional user-managed Tailscale. Four core conclusions emerge from primary sources and Lomus's current codebase (`crates/lomus-core`):

1. **Replication model:** Extend Lomus's existing SQLite-backed, field-level LWW + **Tombstone** + **Sync Conflict** audit rules ([ADR-0005](../adr/0005-sync-state-machine-and-conflict-resolution.md)) with a **Hybrid Logical Clock (HLC) + per-Device append-only op-log / watermark vector** (optionally paired with range-based set reconciliation for anti-entropy repair). Off-the-shelf CRDT crates (`loro`, `automerge`, `yrs`) optimize for collaborative rich text/JSON trees, add multi-MB binary weight and redundant state alongside `rusqlite`, and still cannot solve **Tombstone** GC for unbounded offline **Devices** without an ack/watermark floor.
2. **Pairing & TLS trust:** Combine **Ed25519 self-signed X.509 certificates** (`rcgen 0.14` `PKCS_ED25519`) and **mutual TLS (mTLS)** via `rustls 0.23` (`ClientCertVerifier` + `ServerCertVerifier` pinned to a SHA-256 fingerprint allowlist, following Syncthing's Device ID model), bootstrapped via **QR code** (primary) or **SPAKE2 (RFC 9382)** short-code PAKE (`spake2` crate, fallback for keyboard-only pairing). Replace server-mediated revocation with **signed revocation/rotation events** replicated in the **Catalog** op-log plus immediate TLS allowlist removal, accepting the inherent offline-CRL delay.
3. **Android platform limits:** Use `NsdManager.registerServiceInfoCallback` (API 34+), `NEARBY_WIFI_DEVICES` (`neverForLocation`, API 33+), conditional `WifiManager.MulticastLock` on Android 12/background, and plan for **Android 17 (API 37) `ACCESS_LOCAL_NETWORK`** (or `DiscoveryRequest.FLAG_SHOW_PICKER`). Avoid relying on `FOREGROUND_SERVICE_TYPE_DATA_SYNC` for long transfers (6-hour/24-hour cap in Android 15+); prefer **User-Initiated Data Transfer (UIDT)** jobs (`JobInfo.Builder.setUserInitiated(true)`, API 34+). Tailscale's `VpnService` coexists cleanly because Lomus does not run its own VPN.
4. **Discovery caveats:** mDNS (RFC 6762) is strictly link-local (`224.0.0.251:5353`), blocked across L3 subnets/VLANs, Docker bridge/WSL 2 VM boundaries, guest Wi-Fi client isolation, and unconfigured Windows Firewall profiles. Tailscale does not carry mDNS across the tunnel; desktop **Devices** can discover tailnet peers locally via `tailscale status --json` / LocalAPI, while sandboxed Android **Devices** cannot query `tailscaled.sock` directly and need out-of-band peer IP/MagicDNS exchange (e.g., QR payload or cached peer registry replicated in the **Catalog**).

---

## Baseline: What Lomus Already Has vs. What Serverless Changes

Inspection of the current repository (`main` at `29c8439`) highlights how close the P2P transport already is—and the exact trust gaps introduced by removing `lomus-server`:

| Component | Current Implementation in Repo | Serverless Gap |
| :--- | :--- | :--- |
| **TLS library & crypto** | `rustls = "0.23"` (`ring`), `tokio-rustls = "0.26"`, `rcgen = "0.14"` in [`Cargo.toml`](../../Cargo.toml) | Ready for `musl` & Android; switch `generate_tls_identity()` from default keypair to explicit `&PKCS_ED25519` if Ed25519 identities are desired. |
| **Server TLS auth** | `build_rustls_server_config()` calls `.with_no_client_auth()` ([`crates/lomus-core/src/p2p/tls.rs`](../../crates/lomus-core/src/p2p/tls.rs#L105)) | Must flip to `.with_client_cert_verifier(...)` (mTLS) against the trusted **Device** allowlist so arbitrary LAN hosts cannot read **Catalog** deltas or audio blobs. |
| **Client TLS pinning** | `PinnedFingerprintVerifier` strictly checks SHA-256 of DER cert ([`tls.rs`](../../crates/lomus-core/src/p2p/tls.rs#L114-L185)) | Already implements constant-time fingerprint pinning (`subtle::ConstantTimeEq`); currently trusts the server-supplied `tls_fingerprint` instead of a local peer allowlist. |
| **mDNS discovery** | `MdnsDeviceDiscovery` (`mdns-sd = "0.22"`) advertises `_lomus._tcp.local.` with `device_id`, `proto`, `tls_fp` TXT records ([`discovery.rs`](../../crates/lomus-core/src/p2p/discovery.rs#L18-L216)) | In serverless mode, TXT `tls_fp` is **unauthenticated**—use it strictly as a routing/UI hint, never as a trust root. |
| **Tailscale detection** | `detect_tailscale_ip()` scans `if_addrs` for `100.64.0.0/10` and `fd7a:115c:a1e0::/48` ([`discovery.rs`](../../crates/lomus-core/src/p2p/discovery.rs#L65-L92)) | Only discovers *self* IP; remote peer `p2p_addr` currently flows through `lomus-server`. Serverless mode needs LocalAPI/`status --json` (desktop) + replicated/manual peer addresses (Android). |
| **Catalog & SQLite** | `rusqlite = "0.41"` (`bundled`, WAL mode, `foreign_keys = ON`) with `last_pulled_seq` ([`store/mod.rs`](../../crates/lomus-core/src/store/mod.rs)) | Central server assigns `catalog_seq`; serverless mode replaces the single integer cursor with per-**Device** sequence vectors + HLC timestamps. |

---

## 1. Catalog Replication Models

### 1.1 Hybrid Logical Clocks (HLC) + Op-Log / Delta-Cursor Replication

Introduced by Kulkarni, Demirbas, Madeppa, Avva, and Leone (*"Logical Physical Clocks and Consistent Snapshots in Globally Distributed Databases"*, 2014), an HLC pairs a wall-clock component `l` (bounded close to NTP/physical time) with a logical counter `c` in a compact scalar (commonly packed into 64 bits or `(wall_ms, logical_counter, device_id)`). It preserves strict Lamport causality ($e \to f \implies hlc(e) < hlc(f)$) while staying tied to physical time and tolerating backward NTP jumps without external hardware clocks like TrueTime.

How it maps to Lomus's existing [ADR-0005](../adr/0005-sync-state-machine-and-conflict-resolution.md) semantics:
- **Disjoint fields:** Per-field `(hlc, device_id)` metadata means concurrent edits to `Genre` on **Device A** and `Rating` on **Device B** both survive identically to v1.
- **Same-field collision:** Deterministic total order on `(hlc_wall, hlc_counter, device_id)` replaces server-clamped `edited_at`. Overwritten values remain logged locally in `sync_conflicts` as **Sync Conflict** records.
- **Edit/Add vs. Delete:** Preserving ADR-0005's **edit-wins-over-delete** rule is straightforward with an explicit causal-length / generation counter (as used in `cr-sqlite`) or comparing op-log causality directly—whereas naive LWW maps treat delete as just another timestamped write.
- **Delta pull without a central sequence:** Instead of one server `catalog_seq`, each **Device** assigns its own monotonic local sequence number `origin_seq` to mutations it originates. Peers track a compact **version vector** `{ origin_device_id -> max_seen_origin_seq }` (comparable to Syncthing's BEP delta index `IndexID` + `max_sequence` and `cr-sqlite`'s `crsql_changes` / peer tracking). Pulling from any online peer simply requests `origin_seq > peer_vector[origin_device_id]` for each origin.
- **Optional anti-entropy repair:** If a peer's op-log is ever compacted or out of sync, **Range-Based Set Reconciliation (RBSR)** (Aljoscha Meyer, arXiv 2022/2023; implemented in **Negentropy** and **`iroh-docs`**) recursively partitions sorted key/timestamp ranges and exchanges cryptographic fingerprints, transferring bandwidth proportional to the symmetric difference without shipping the entire **Catalog**.

### 1.2 Comparison with CRDT & Sync Crates

| Approach | Conflict Semantics | History / Tombstone Model | Binary & Storage Impact | `musl` / `cargo-ndk` (Android) Fit |
| :--- | :--- | :--- | :--- | :--- |
| **Custom HLC + Op-Log in `rusqlite`** (Recommended) | Exact match for ADR-0005: per-field LWW, **edit-wins-over-delete**, explicit **Sync Conflict** log | Per-origin `origin_seq` op-log + ack-gated **Tombstones**; SQLite WAL | **0 KB** new CRDT dependency; reuses bundled `rusqlite 0.41` | Pure Rust + already-bundled SQLite C amalgamation |
| **`cr-sqlite`** (`vlcn-io/cr-sqlite`) | Column-level LWW + causal length (`cl`) for delete/resurrection | Full change history via `crsql_changes`; manual GC constrained by `tracked_peers` | SQLite loadable extension; adds native build complexity | Extra C/Rust extension linkage alongside `rusqlite` bundled |
| **`iroh-docs`** (Range-Based Set Reconciliation) | LWW per `(namespace, author, key)` referencing 32-byte BLAKE3 hashes; dual Ed25519 signatures | Tombstone entries participate in RBSR; author/namespace capabilities | Pulls in `iroh` QUIC/networking stack if used whole | Pure Rust, but replaces Lomus's existing HTTPS/`Range`/mDNS stack |
| **`loro` (`loro-crdt` v1.x)** | Fugue/Peritext rich text, maps, lists, **movable trees** | Full op DAG; **Shallow Snapshots** truncate history & GC tombstones | Adds multiple MBs to stripped binary; duplicates SQLite state unless serialized as opaque blobs | Compiles via `cargo-ndk` / `musl`; requires `opt-level = "z"`, `lto = true`, `panic = "abort"` to curb size |
| **`automerge` (v3.x, Hexane engine)** | JSON-like nested maps, lists, RGA text, counters | Full Git-like change DAG; columnar Hexane v1 reduces memory/decode overhead vs 2.x; supports compaction | Adds multiple MBs to stripped binary; full history grows without compaction | Compiles to `musl` / Android; unwind tables & monomorphization inflate `.so` size |
| **`yrs`** (Yjs Rust port) | YATA sequence CRDT, `Map`, `Array`, `Text`, `Xml*` | State vectors + delete sets (no Git-like DAG); smallest CRDT footprint | Leaner than `loro`/`automerge`, still redundant over relational SQLite **Catalog** | Best CRDT crate for minimal binary size; mainly valuable for JS/Yjs interop |

*Note on edit-wins-over-delete:* Rich collaborative CRDTs (`loro`, `automerge`, `yrs`) shine for concurrent character-by-character text editing or arbitrary nested JSON/tree moves. A Lomus **Catalog** consists of flat **Track** records, scalar tags, **Playlists**, and **Playlist Memberships** where **audio blobs are immutable and content-addressed**. Mapping Lomus's relational queries and **Sync Conflict** audit rows into an opaque CRDT document forces dual storage (CRDT blob + SQLite query index) with little semantic upside.

### 1.3 Tombstone Pruning with Unbounded Offline Devices

Every distributed system surveyed (`cr-sqlite`, Syncthing, Loro shallow snapshots, Automerge compaction) hits the same fundamental invariant: **a Tombstone (or deleted history segment) cannot be safely purged while any active peer might still be behind that version.**

- **Naive TTL-only pruning hazard:** If a **Device** stays offline longer than a fixed TTL (e.g., 30 days) and syncs afterward, a pruned **Tombstone** is indistinguishable from a brand-new local file—silently resurrecting deleted **Tracks** during Local Scan.
- **Safe options for Lomus:**
  1. **Ack-gated watermark + 30-day floor (ADR-0005 pattern):** Track a `peer_watermarks` table recording each trusted **Device**'s last confirmed version vector. Prune a **Tombstone** only when **every non-revoked trusted Device** has confirmed `>= tombstone_origin_seq` **and** at least 30 days have passed.
  2. **Handling unbounded offline Devices:** In a personal 2–5 **Device** library, **Catalog** metadata **Tombstones** are tiny (hundreds of bytes per deleted **Track**—even 10,000 deletions is only a few MB in SQLite). Keeping metadata **Tombstones** indefinitely until acked (while still purging the **30–150 MB audio files** from `.lomus/trash/` after 30 days locally!) avoids resurrection completely.
  3. **Revocation / Snapshot Fallback:** If a **Device** is permanently retired, revoking it removes it from the watermark quorum so pruning resumes. If a node ever *must* compact history (analogous to Loro shallow snapshots / Automerge compaction), lagging **Devices** detect `peer_last_seq < min_retained_seq` and automatically trigger a **full Catalog snapshot + Seed Reconciliation** ([ADR-0009](../adr/0009-device-onboarding-and-seed-reconciliation.md)) instead of incremental delta merge—treating any local files matching live snapshot **Tombstones** as trash rather than new uploads.

### 1.4 Build & Binary Footprint (`musl` / `cargo-ndk`)

- Lomus's current [`Cargo.toml`](../../Cargo.toml) already enables `lto = "thin"`, `codegen-units = 1`, `strip = "symbols"` in `[profile.release]`.
- For Android `cargo-ndk` (`aarch64-linux-android` `.so` libraries) and static `musl` binaries, keeping **HLC + op-log** directly on `rusqlite` (`bundled`) avoids pulling in CRDT DAG/compression/serialization graphs. If `panic = "abort"` is ever acceptable on Android/CLI release builds, it further removes `.eh_frame` unwind tables.
- Notice `rustls` is already configured with `ring` (not `aws-lc-rs`), avoiding CMake/NASM headaches across `musl` and Android NDK builds.

---

## 2. Serverless Pairing & TLS Trust

### 2.1 How Existing Tools Establish Trust Without a Central CA

| Tool | Identity & Transport | Pairing / Bootstrap | Multi-Device & Revocation |
| :--- | :--- | :--- | :--- |
| **Syncthing (BEP v1)** | Self-signed X.509 cert (`cert.pem`/`key.pem`, Ed25519 or ECDSA/RSA); **Device ID** = Base32(SHA-256(DER cert)) + Luhn mod N check digits; **mTLS** (TLS 1.2/1.3) + BEP `Hello` | Out-of-band Device ID exchange (QR code, copy/paste, or auto-accept prompt / TOFU) | `introducer` flag copies peer list & folders transitively (`skipIntroductionRemovals` guards against unwanted removals; `introducedBy` tracks origin). Revocation = delete peer from config on remaining devices (or regenerate own cert/key). |
| **LocalSend (v2)** | Self-signed X.509 cert; HTTPS (`53317`) or optional HTTP; `fingerprint` = SHA-256 of TLS cert (or random string over HTTP) | UDP multicast announcement (`224.0.0.167:53317`) + `POST /api/localsend/v2/register`; TOFU/PIN on "favorite" devices | No mesh trust graph or revocation protocol; pairwise ephemeral or manually pinned fingerprints. Multicast announcements themselves are unauthenticated. |
| **Magic Wormhole** | **SPAKE2** (RFC 9382) PAKE derives strong session key from a short, single-use human-typable code (e.g. `7-crossbow-banana`) | Verbal / out-of-band short code; resistant to eavesdropping and offline dictionary attacks | Ephemeral 1-to-1 transfer trust; does not manage persistent multi-device membership. Direct transit fallback via mailbox relay. |
| **Tailscale** | WireGuard (Noise IK handshake) with Curve25519 machine & node keys | Authenticated against Tailscale coordination server (OAuth/SSO) | Coordination server distributes keys and revokes expired/removed nodes immediately; optional transport layer, not itself serverless. |

### 2.2 Recommended Rust Cryptographic Primitives

Lomus already depends on `rcgen = "0.14"`, `rustls = "0.23"` (`ring`), `tokio-rustls = "0.26"`, `sha2 = "0.10"`, `subtle = "2.6"`, and `qrcode = "0.15"`. Only minimal additions are needed for serverless pairing:
- **Ed25519 Device certificates (`rcgen 0.14`):** Call `KeyPair::generate_for(&PKCS_ED25519)` (RFC 8410) to generate deterministic, compact, fast Ed25519 self-signed X.509 certificates. Compute the canonical **Device** fingerprint as SHA-256 of the DER certificate (matching existing `cert_sha256_fingerprint()`).
- **Mutual TLS (`rustls 0.23`):**
  - Client side: keep `PinnedFingerprintVerifier` (implements `ServerCertVerifier`), verifying the server cert's SHA-256 against the local trusted-**Device** allowlist in constant time.
  - Server side: replace `.with_no_client_auth()` in `build_rustls_server_config()` with `.with_client_cert_verifier(Arc::new(AllowlistClientCertVerifier))` implementing `rustls::server::danger::ClientCertVerifier::verify_client_cert(...)` against the exact same allowlist (allowing a narrowly scoped unauthenticated pairing endpoint only during an explicit, short-lived `lomus pair` session).
- **Keyboard-only fallback pairing (`spake2` crate):** RustCrypto's pure-Rust `spake2` crate (RFC 9382, default `Ed25519Group`) lets two **Devices** exchange and verify each other's Ed25519 certificate fingerprints over an untrusted LAN/Tailscale link using a short one-time code when QR scanning is unavailable (e.g., Linux desktop ↔ Windows laptop without a camera).

### 2.3 Transitive vs. Pairwise 3rd+ Device Enrollment

With 3+ **Devices** (Linux PC, Windows laptop, Android phone, plus future replacements):
- **Pure pairwise pairing:** Requires pairing every new **Device** with *every* existing **Device** ($O(n^2)$ pairings). Simple trust semantics, high friction even at 4+ **Devices**.
- **Transitive introduction (Syncthing `introducer` / signed membership log):** Pair **Device C** once with **Device A** (QR or SPAKE2). **Device A** records a signed `device_added` entry (containing `device_id`, `ed25519_cert_sha256`, `added_by`, `hlc`, optional `last_known_addr`) in the **Catalog** op-log. When **Device B** next syncs with **Device A**, **Device B** verifies **A**'s signature and automatically trusts **C** (matching a personal-owner trust model where every **Device** belongs to the same user—similar to Syncthing's `introducer` with explicit opt-in or prompt on untrusted introductions).
- **Note on cryptographic delegation frameworks (Keyhive):** Ink & Switch's **Keyhive** demonstrates capability-based local-first authorization, causal revocation graphs, and separating read vs. pull access—valuable for multi-user collaborative apps. For a single-owner music library, a flat **signed membership op-log** with Ed25519 signatures from any currently trusted (non-revoked) **Device** delivers 90% of the safety at a fraction of the complexity.

### 2.4 Key Rotation and Offline Device Revocation

- **Key rotation:** An active **Device** rotating its TLS keypair signs a `device_key_rotated(old_fp, new_fp, hlc)` record using its **old** private key (proving continuity) and distributes it via the **Catalog** op-log.
- **Offline Device revocation:** Any remaining trusted **Device** signs a `device_revoked(target_device_id, target_fp, hlc)` record and immediately drops `target_fp` from its local mTLS allowlist (closing active connections and unblocking **Tombstone** watermark pruning).
- **Inherent serverless limit (explicitly accepted):** As both Syncthing and Keyhive document, without a central server or CRL/OCSP responder, **an offline Device cannot learn about a revocation until it syncs with a non-revoked peer.** Furthermore, revocation blocks future writes/syncs and future data access, not audio files already stored locally on a stolen **Device**.

---

## 3. Android Constraints (Android 12–17 / API 31–37)

### 3.1 `NsdManager`, `MulticastLock`, and Local Network Permissions

| Android Version / API | Discovery & Multicast Behavior | Required Handling |
| :--- | :--- | :--- |
| **Android 12 (API 31–32)** | Wi-Fi stack filters multicast/broadcast packets by default to save battery. | Acquire `WifiManager.MulticastLock` during active discovery; release immediately when done. |
| **Android 13 (API 33)** | Splits Wi-Fi discovery out of location via `NEARBY_WIFI_DEVICES`. Starting with **T-extensions 7+**, foreground apps receive multicast automatically. | Declare `NEARBY_WIFI_DEVICES` with `android:usesPermissionFlags="neverForLocation"` (when not deriving location). Keep conditional `MulticastLock` for older devices / non-foreground contexts. |
| **Android 14 (API 34)** | **`NsdManager.resolveService()` deprecated** because one-shot snapshots frequently missed IPv4/IPv6 dual-stack records. | Migrate to `NsdManager.registerServiceInfoCallback(info, executor, callback)` (with API-level fallback on < 34) and unregister promptly. |
| **Android 15–16 (API 35–36)** | Tighter background execution; Android 16 provides opt-in testing toggles for Local Network Protections while local traffic remains allowed by default under `INTERNET` for `targetSdk <= 36`. | Prepare discovery layer for API 37 opt-in testing; prefer `NsdManager` over raw UDP multicast sockets. |
| **Android 17 (API 37+)** | **Local Network Protections mandatory** for `targetSdk 37+`. Local RFC1918 TCP times out and multicast/broadcast UDP (`224.0.0.0/4`, `ff00::/8`) fails with `EPERM` unless authorized. | Either request the dangerous runtime permission **`ACCESS_LOCAL_NETWORK`** (`NEARBY_DEVICES` group; requires Google Play Console policy justification) **or** use the system-mediated **`DiscoveryRequest.FLAG_SHOW_PICKER`** flow in `NsdManager` (grants narrow access without the broad runtime permission). |

*Note on `mdns-sd` crate on Android:* Because Android restricts raw multicast sockets across versions and requires `MulticastLock` / `ACCESS_LOCAL_NETWORK` coordination with the Java/Kotlin lifecycle, Lomus's existing `DeviceDiscovery` trait ([`discovery.rs`](../../crates/lomus-core/src/p2p/discovery.rs#L48-L62)) should remain backed by a Kotlin **`NsdManager` adapter** on Android rather than raw `mdns-sd` UDP sockets.

### 3.2 Tailscale `VpnService` Coexistence

- Android permits **only one active `VpnService` at a time**. Because Lomus uses trigger-first HTTPS sockets and does **not** create its own `VpnService`, **Tailscale's Android app runs completely independently** alongside Lomus.
- **Routing & LAN bypass:** Tailscale injects routes into its `VpnService.Builder`. When a user enables an exit node on Tailscale, local LAN traffic (e.g., `192.168.x.x`) is routed through the exit node unless **"Allow LAN access"** is enabled in Tailscale's Android settings.
- **MagicDNS:** Tailscale configures system DNS (`100.100.100.100`) when MagicDNS is enabled (historical Android Private DNS conflicts were largely resolved in Tailscale v1.20+).
- **No multicast over VPN:** WireGuard/Tailscale does **not** carry L2 mDNS multicast packets, so `NsdManager` only discovers peers on the physical Wi-Fi LAN, never across the tailnet.

### 3.3 `ForegroundService` (`dataSync`) Limits vs. Trigger-First Jobs

- **Android 15 (API 35) & 16 (API 36) `dataSync` cap:** Apps are limited to a **cumulative 6 hours of `FOREGROUND_SERVICE_TYPE_DATA_SYNC` execution per 24-hour window**, shared across *all* `dataSync` foreground services in the app. Bringing the app to the foreground resets the timer.
- **Fatal crash on overrun:** When the limit hits, Android strips foreground status and invokes `Service.onTimeout(int startId, int fgsType)`. The service has only **a few seconds** to call `stopSelf()`, or the system throws `RemoteServiceException: A foreground service of type dataSync did not stop within its timeout`.
- **Recommended Android transfer model (Android 14 / API 34+):** Use **User-Initiated Data Transfer (UIDT)** jobs via `JobScheduler` (`JobInfo.Builder.setUserInitiated(true)` + `RUN_USER_INITIATED_JOBS` permission + `setEstimatedNetworkBytes(...)` + visible progress notification) for large multi-GB FLAC syncs triggered by the user. UIDT jobs are exempt from App Standby Bucket quotas and fit Lomus's **trigger-first** design naturally—whereas `dataSync` FGS should only be used for short, bounded sessions.

---

## 4. LAN mDNS & Tailscale Discovery Caveats

### 4.1 mDNS (RFC 6762) Real-World Failure Modes

- **Link-local boundary:** RFC 6762 uses `224.0.0.251:5353` (IPv4) and `ff02::fb:5353` (IPv6) with link-local scope. Queries **do not cross routers, VLANs, or L3 subnets** unless the network runs an mDNS reflector (e.g., Avahi reflector / router multicast proxy).
- **AP / client isolation:** Guest, hotel, campus, and café Wi-Fi networks commonly enable L2 client isolation, dropping both multicast discovery and direct peer-to-peer TCP/HTTPS traffic even on the same SSID.
- **Android multicast compatibility (LocalSend note):** LocalSend deliberately chose `224.0.0.167:53317` (inside `224.0.0.0/24`) for better compatibility with strict Android multicast filters, and still retains unicast HTTP fallback probing (`/api/localsend/v2/info`) for multicast-blocked networks. Lomus should similarly keep **manual/cached IP fallback** (`last_known_addrs` + direct HTTPS `/p2p/v1/health`) whenever mDNS finds zero peers.
- **Docker & Podman:** Default bridge networks isolate L2 multicast. `--network host` works natively on Linux, but **Docker Desktop on Windows** runs Linux containers inside a WSL 2 utility VM where `224.0.0.251` multicast rarely traverses cleanly to physical LAN interfaces, and binding UDP `5353` can collide with the host OS's mDNS responder.
- **Windows Firewall & `dnscache`:** Inbound/cross-interface UDP `5353` may be blocked by Windows Firewall (especially on **Public** vs. **Private** network profiles) unless explicitly permitted. Windows' built-in DNS Client service (`dnscache`) also manages native `.local` mDNS handling, which can cause port/resolution quirks alongside userspace mDNS libraries.

### 4.2 Tailscale Peer Discovery Without a Central Server

When two **Devices** are on the same tailnet but different physical networks (so mDNS finds nothing), there is no `lomus-server` to register `p2p_addr`. Primary peer-discovery options by platform:

| Platform | Local Peer Discovery Capability | Details / Constraints |
| :--- | :--- | :--- |
| **Linux / macOS** | `tailscale status --json` or **LocalAPI** over `/var/run/tailscale/tailscaled.sock` | Returns JSON with `Self` and `Peer[]`, including `TailscaleIPs` (`100.x.y.z` / `fd7a:115c:a1e0::...`) and MagicDNS `DNSName` (`host.tailnet.ts.net.`). No Tailscale cloud API key required. |
| **Windows** | `tailscale status --json` or **LocalAPI** over `\\.\pipe\ProtectedPrefix\Administrators\Tailscale\tailscaled` | The named pipe lives under `ProtectedPrefix\Administrators` to prevent spoofing; invoking `tailscale status --json` (with safe timeout and graceful fallback if absent) avoids low-level pipe handling. |
| **Android** | **Self IP only** (cannot query peer list) | App sandboxing blocks access to `tailscaled.sock` and CLI binaries. Android can detect its own Tailscale interface IP (`100.64.0.0/10` / `fd7a:115c:a1e0::/48`), but **cannot enumerate remote tailnet peers** without either: (a) cached `last_known_addrs` (Tailscale IPs & MagicDNS `DNSName`) embedded in the pairing QR/SPAKE2 payload and replicated in the **Catalog** op-log, or (b) manual entry. |

*Practical takeaway:* **Tailscale IPs (`100.64.0.0/10`) and MagicDNS names (`*.ts.net`) are relatively stable across reboots and network changes.** Recording each **Device**'s observed LAN + Tailscale endpoints (`last_known_addrs` + `tailscale_dns_name`) inside pairing payloads and replicated **Catalog** metadata lets *every* platform (including Android) dial remote peers directly over Tailscale with zero central server and zero Tailscale API credentials.

---

## Primary Sources

### Replication & Set Reconciliation
1. Kulkarni, S., Demirbas, M., Madeppa, D., Avva, B., & Leone, M. (2014). *Logical Physical Clocks and Consistent Snapshots in Globally Distributed Databases* (SUNY Buffalo CSE Tech Report 2014-04) — <https://cse.buffalo.edu/tech-reports/2014-04.pdf>
2. Meyer, A. (2022/2023). *Range-Based Set Reconciliation* (arXiv) — <https://arxiv.org/abs/2212.13567>
3. Negentropy protocol & wire specification (`hoytech/negentropy` / Log Periodic) — <https://github.com/hoytech/negentropy> and <https://logperiodic.com/rbsr.html>
4. `iroh-docs` API documentation (`docs.rs/iroh-docs`) — <https://docs.rs/iroh-docs/>
5. `cr-sqlite` repository & design (`vlcn-io/cr-sqlite`) — <https://github.com/vlcn-io/cr-sqlite>
6. Loro documentation — Shallow Snapshots & architecture — <https://loro.dev/docs/concepts/shallow_snapshot>
7. Automerge documentation — Hexane v3 engine & compaction — <https://automerge.org/> / <https://docs.rs/automerge/>
8. `yrs` crate documentation — <https://docs.rs/yrs/>
9. Syncthing Block Exchange Protocol v1 specification (`IndexID`, `max_sequence`, delta index) — <https://docs.syncthing.net/specs/bep-v1.html>

### Pairing, Cryptography & Trust
10. Syncthing — *Understanding Device IDs* (DER SHA-256, Base32, Luhn mod N) — <https://docs.syncthing.net/dev/device-ids.html>
11. Syncthing — *Configuration Specification* (`introducer`, `skipIntroductionRemovals`, `introducedBy`) — <https://docs.syncthing.net/users/config.html>
12. Syncthing — *Security Principles* & device revocation — <https://docs.syncthing.net/users/security.html>
13. LocalSend Protocol v2 specification (`localsend/protocol`, `224.0.0.167:53317`, `POST /api/localsend/v2/register`, TLS fingerprint) — <https://github.com/localsend/protocol>
14. RFC 9382 — *SPAKE2, a Password-Authenticated Key Exchange* — <https://www.rfc-editor.org/rfc/rfc9382>
15. RustCrypto `spake2` crate documentation — <https://docs.rs/spake2/>
16. Magic Wormhole protocol documentation — <https://magic-wormhole.readthedocs.io/en/latest/>
17. Ink & Switch — *Keyhive: Local-First Access Control* — <https://www.inkandswitch.com/keyhive/>
18. `rcgen` 0.14 (`PKCS_ED25519`, `KeyPair::generate_for`) — <https://docs.rs/rcgen/0.14/>
19. `rustls` 0.23 (`ClientCertVerifier`, `with_client_cert_verifier`) — <https://docs.rs/rustls/0.23/>

### Android Platform Documentation
20. Android Developers — `NsdManager` (`registerServiceInfoCallback`, deprecated `resolveService`) — <https://developer.android.com/reference/android/net/nsd/NsdManager>
21. Android Developers — Network Service Discovery guide (foreground multicast on Android 13 T-ext 7+) — <https://developer.android.com/develop/connectivity/wifi/use-nsd>
22. Android Developers — Local Network Protections (`ACCESS_LOCAL_NETWORK`, `DiscoveryRequest.FLAG_SHOW_PICKER`, Android 16 opt-in / Android 17 API 37 enforcement) — search `developer.android.com` for `ACCESS_LOCAL_NETWORK` / *Local network permissions* (`Manifest.permission.ACCESS_LOCAL_NETWORK`)
23. Android Developers — Foreground service timeout behavior (`FOREGROUND_SERVICE_TYPE_DATA_SYNC` 6-hour limit, `Service.onTimeout`) — <https://developer.android.com/develop/background-work/services/fgs/timeout>
24. Android Developers — User-initiated data transfer jobs (`JobInfo.Builder.setUserInitiated`, `RUN_USER_INITIATED_JOBS`) — <https://developer.android.com/develop/background-work/background-tasks/user-initiated-data-transfers>

### Networking, mDNS & Tailscale
25. RFC 6762 — *Multicast DNS* — <https://www.rfc-editor.org/rfc/rfc6762>
26. Docker Engine Docs — Host network driver (`--network host` Linux vs. Docker Desktop VM) — <https://docs.docker.com/engine/network/drivers/host/>
27. Tailscale KB — LocalAPI & CLI `tailscale status --json` — <https://tailscale.com/kb/1080/cli>
28. Tailscale Go package docs (`safesocket`: `/var/run/tailscale/tailscaled.sock`, Windows `\\.\pipe\ProtectedPrefix\Administrators\Tailscale\tailscaled`) — <https://pkg.go.dev/tailscale.com/safesocket>
29. Tailscale KB — MagicDNS — <https://tailscale.com/kb/1081/magicdns>
30. Tailscale Android client (open-source `VpnService` architecture) — <https://github.com/tailscale/tailscale-android>
