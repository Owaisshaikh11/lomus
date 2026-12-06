# Device Onboarding, Credential Storage, and Bulk-Copy Reconciliation

Lomus v1 pairs its 3 **Devices** (**Linux PC**, **Windows laptop**, **Android phone**) with minimal friction, keeps **Cloudflare R2** secrets off client **Devices**, authenticates LAN P2P via **Catalog**-registered TLS fingerprints, and reconciles USB/SSD bulk-seeded libraries without redundant network transfers.

1. **R2 Credential Boundary**:
   - **Cloudflare R2** API keys live exclusively on `lomus-server`, which mints short-lived S3 presigned `PUT`/`GET` URLs for authenticated **Devices** on demand. **Devices** never store R2 credentials.
2. **Device Pairing & Revocation**:
   - **Initial & Fallback Bootstrap**: `lomus-server` holds a single-owner `LOMUS_BOOTSTRAP_SECRET` environment variable. The first **Device** runs `lomus init` with the server URL + bootstrap secret to register its `device_id` and receive a long-lived per-**Device** bearer token.
   - **Low-Friction Pairing (`lomus pair`)**: Any already-paired **Device** can generate a short-lived, single-use pairing code / terminal QR code (encoding server URL + one-time token) so the Android phone and Windows laptop pair without typing long secrets.
   - **Revocation & Replacement**: `lomus devices list` and `lomus devices revoke <device>` (plus an Android equivalent) invalidate a wiped or replaced **Device**'s token and clean up its `device_sync_state` and pending `blob_deliveries` rows so **R2** blob deletion and **Catalog** **Tombstone** cleanup never stall.
3. **OS-Secure Credential & TLS Key Storage**:
   - **Linux**: OS Secret Service (`keyring` crate via D-Bus) with an automatic `0600` config-file fallback in `~/.config/lomus/` when no Secret Service daemon is running.
   - **Windows**: Windows Credential Manager (`keyring` crate / DPAPI).
   - **Android**: Android Keystore + `EncryptedSharedPreferences`.
4. **LAN P2P TLS Identity**:
   - Each **Device** generates a self-signed TLS keypair locally during `init` and registers its SHA-256 certificate fingerprint with `lomus-server` (updating it automatically on rotation or re-pair). Peers verify LAN HTTPS connections strictly against the **Catalog**'s registered fingerprint.
5. **USB/SSD Seed Reconciliation**:
   - **Empty Catalog (`catalog_seq == 0`)**: The first **Device**'s initial sync (`last_pulled_seq == 0`) scans `<Library Root>` and uploads its **Tracks** and **Playlists** to seed the **Catalog**.
   - **Non-Empty Catalog (`catalog_seq > 0`)**: When a newly paired **Device** (`last_pulled_seq == 0`) already has files in `<Library Root>`, `lomus sync` (and Android's first sync, plus `lomus reconcile` on demand) automatically runs seed reconciliation:
     - Pull the **Catalog** snapshot first, then hash `<Library Root>` locally.
     - **Matched Tracks**: For every local file matching a live **Catalog** **Track** by `(codec, stream_hash)`, mark `blob_deliveries` as `delivered` (zero network audio transfer) and treat the **Catalog** as authoritative for **Playlist Memberships**, **Canonical Filename**, and embedded tags—copying/moving/renaming/re-tagging locally without resurrecting **Tombstones**.
     - **Tombstoned & Unknown Files**: Move files matching a **Catalog** **Tombstone** to `.lomus/trash/` (30-day safety net), leave completely unknown files untouched, and present a clear confirmation summary before mutating local files.

## Considered Options

- **Distributing R2 API keys to all 3 Devices**: Avoids presigned-URL endpoints on `lomus-server`, but exposes full bucket credentials on mobile/laptop endpoints and complicates key rotation.
- **Requiring `LOMUS_BOOTSTRAP_SECRET` on every Device**: Simpler server code without pairing codes, but adds typing friction on Android and forces Koyeb secret lookup on every re-pair.
- **Treating USB-seeded local files as normal Local Scan edits**: Avoids a dedicated reconciliation path, but risks resurrecting **Tombstones** or re-uploading stale **Playlist Memberships** created before the USB snapshot.

## Consequences

- `lomus-server` exposes `/devices/pair`, `/devices/pairing-codes`, `/devices/revoke`, and presigned R2 URL endpoints, backed by hashed `device_token`s and `tls_cert_fingerprint`s in Postgres.
- Initial sync on a USB-seeded **Device** requires zero audio-byte downloads for matched **Tracks**, while remaining safe against stale USB deletions or tag drift.
