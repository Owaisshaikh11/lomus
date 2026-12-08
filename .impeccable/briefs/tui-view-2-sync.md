# Surface Brief: View 2 — Sync & LAN Serve Dashboard

- **Target:** `lomus tui` View `2` (`Sync & LAN Serve`) — #41
- **Mode:** `Operate`
- **Breakpoints:** `Wide` (`>=120`: banner + 3-col or 2-col **Device** cards + split action/issues lower half), `Medium` (`80–119`: stacked banner + compact **Device** grid + action strip), `Narrow` (`<80`: single-column vertical cards)

## Purpose & Job

Give the owner instant fleet-level truth across **Linux PC**, **Windows laptop**, and **Android phone**, full control over persisted **Sync Mode** (**Auto**, **Local-Only**, **Cloud-Only**), explicit **Sync Now** and **Serve on LAN** triggers with live byte-level transfer progress, and one-key jumps to active **Hygiene** or `pending_fs_ops` items.

## Layout, Interaction & States

1. **Fleet Health Banner (top `2`–`3` rows)**:
   - Healthy: `● ALL DEVICES IN SYNC · Catalog seq 142 · Last check 2m ago` (`status-synced`).
   - Attention needed: `▲ 2 SYNC ISSUES · Android phone lag +4 · 1 Sync Conflict · 2 pending_fs_ops` (`status-warning` / `status-error`).
2. **Per-Device Fleet Cards (`Linux PC`, `Windows laptop`, `Android phone`)**:
   - Each card stays flat (`╭─╮` resting, `┏━┓` when focused) and displays:
     - Header: `<Device Name> (<platform>)` + `(this device)` tag if local.
     - Reachability: `● LAN (mDNS)` / `● LAN (Tailscale)` (`info-cyan`) or `○ Offline (R2 fallback ready)` (`ink-muted`) or `✗ Unreachable`.
     - Sync cursor: `seq 142 (in sync)` or `▲ seq 138 (lag +4)` + `last_sync_at` (`2m ago`).
     - Blob queue: `pending blob_deliveries: 0` (or `3 Tracks · 118.4 MB pending`).
3. **Sync Mode, Sync Now & Serve on LAN Controls**:
   - **Sync Mode Selector** (`m` cycles or `Enter`/`←`/`→` when focused): `[Auto]` | `[Local-Only]` | `[Cloud-Only]` with a concise 1-line consequence hint (`Auto: LAN P2P first, R2 transient fallback` / `Local-Only: Catalog syncs now, audio waits for LAN` / `Cloud-Only: route blobs via R2 presigned URLs`). Persisted per-**Device** in local config/SQLite.
   - **Sync Now (`s`)**: Runs 5-phase sync non-blockingly (`Drain pending_fs_ops → Pull deltas → Local Scan → Push outbox → Transfer & Ack blobs`). Displays phase label + HTTP `Range` `.part` progress bar (`[████████░░░░] 67% · 18.4 / 27.5 MB · LAN P2P`).
   - **Serve on LAN (`L`)**: Explicit trigger-first toggle starting/stopping `lomus-core`'s HTTPS + mDNS LAN server; shows `● Serving on 192.168.1.14:8443 · TLS sha256:9f3a…` when active, `○ LAN Server Off` when stopped.
4. **Hygiene Jump Links & `pending_fs_ops` Deferral Drawer**:
   - Actionable summary links with live counts (`Enter` jumps directly to View `3` sub-tab):
     - `Sync Conflicts (N)` · `Duplicates (N)` · `Missing Core Tags (N)` · `Incomplete Metadata (N)`
   - **Deferred File Operations (`pending_fs_ops`)**: Lists locked paths (`WriteTags`, `RenameFile`, `RenameDir`, attempt count, last OS error such as Audacious sharing violation) with explicit note `"Non-blocking: will retry automatically at start of next Sync Now"`.
5. **Empty / Offline / Error States**:
   - Control plane offline in `Local-Only` or disconnected network: distinguishes `Control plane unreachable` (`✗`) from `Zero pending blobs` (`●`), keeping LAN **Serve on LAN** operational if already paired.

## Direction contract

- **THESIS:** Pair a single honest fleet-health verdict with live per-**Device** telemetry cards and explicit **Sync Mode** / **Sync Now** / **Serve on LAN** controls, refusing opaque background spinners or hiding `seq` lag and `pending_fs_ops` behind sub-menus.
- **OWN-WORLD:** Archival Liner Notes telemetry on `Color::Reset` canvas; `status-synced` (`●`), `info-cyan` (`LAN ●`), `status-warning` (`▲`), and `accent-amber` (`┏━┓` active control & `[████████░░░░]` progress bar) with right-aligned tabular `seq` and byte readouts.
- **STORY:** The owner opens View `2`, confirms whether Linux PC, Windows laptop, and Android phone match `Catalog seq`, switches **Sync Mode** if off-LAN, triggers **Sync Now** or **Serve on LAN** with live byte progress, and jumps straight to any flagged **Sync Conflict** or locked file.
- **FIRST VIEWPORT:** Top: Fleet health banner (`●` or `▲` headline); Upper-middle: 3-column (Wide) / stacked (Medium/Narrow) **Device** cards (`last_sync_at`, `seq` lag, `blob_deliveries`, LAN state); Lower-middle: **Sync Mode** selector + `[Sync Now (s)]` + `[Serve on LAN (L)]` + live progress gauge; Bottom: Hygiene jump links + `pending_fs_ops` list.
- **FORM:** Telemetry Grid + Control Strip + Action Jump Matrix (Position 1 for Sync dashboard). `seed: none (unavailable)`.
- **FINISH:** unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance
