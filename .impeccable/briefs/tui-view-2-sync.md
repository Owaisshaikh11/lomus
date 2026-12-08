# Surface Brief: View 2 — Sync & LAN Serve Dashboard

- **Target:** `lomus tui` View `2` (`Sync & LAN Serve`) — #41
- **Mode:** `Operate`
- **Breakpoints:** Inherits `Wide` (banner + multi-column cards + split controls/issues), `Medium` (compact grid), and `Narrow` (single-column stack) from [DESIGN.md](../../DESIGN.md)

## Scope & Job

Surface fleet health across **Linux PC**, **Windows laptop**, and **Android phone**, manage persisted **Sync Mode** (**Auto**, **Local-Only**, **Cloud-Only**), run trigger-first **Sync Now** and **Serve on LAN** with live HTTP `Range` transfer progress, and jump directly to View `3` **Hygiene** or inspect `pending_fs_ops`.

## Regions, Controls & States

1. **Fleet Health Banner**:
   - Healthy: `● ALL DEVICES IN SYNC · Catalog seq N · Last check <rel>`.
   - Degraded/Behind: `▲ N ISSUES · <Device> lag +K · <M> Sync Conflicts · <P> pending_fs_ops`.
2. **Per-Device Fleet Cards (`Linux PC`, `Windows laptop`, `Android phone`)**:
   - Displays `<Device Name> (<platform>)` + `(this device)` marker, `last_sync_at`, **Catalog** `seq` lag (`in sync` vs `▲ lag +N`), pending `blob_deliveries` count/bytes, and live LAN reachability (`● LAN mDNS`, `● LAN Tailscale`, or `○ Offline / R2 ready`).
3. **Sync Mode, Sync Now & Serve on LAN Controls**:
   - **Sync Mode** (`m` cycles or `←`/`→` when focused): `Auto` | `Local-Only` | `Cloud-Only` with 1-line delivery consequence note; persisted per-**Device**.
   - **Sync Now (`s`)**: Executes 5-phase sync non-blockingly (`Drain pending_fs_ops → Pull deltas → Local Scan → Push outbox → Transfer & Ack blobs`) with phase label and `[████████░░░░] pct% · MB` progress bar.
   - **Serve on LAN (`L`)**: Trigger-first toggle starting/stopping the embedded HTTPS + mDNS LAN server, displaying bound `ip:port` and `tls_fingerprint` prefix while active.
4. **Hygiene Jump Links & `pending_fs_ops` Drawer**:
   - Actionable counts (`Sync Conflicts (N)`, `Duplicates (N)`, `Missing Core Tags (N)`, `Incomplete Metadata (N)`); `Enter` jumps directly to View `3` on the matching sub-tab.
   - Expandable `pending_fs_ops` list (`WriteTags`, `RenameFile`, `RenameDir`, path, attempt count, OS lock error) noting automatic retry on next sync.
5. **Empty / Loading / Error States**:
   - *Loading*: `◐ Refreshing fleet state…` / active 5-phase transfer gauge without locking navigation or `Serve on LAN` toggle.
   - *Error / Offline*: Distinguishes `✗ Control plane unreachable (using cached state)` from `● Zero pending blobs`; retains LAN serving and jump links cleanly.

## Direction contract

- **THESIS:** Put an honest fleet-health verdict, per-**Device** `seq`/delivery cards, and explicit **Sync Mode** / **Sync Now** / **Serve on LAN** triggers on one screen so sync lag and `pending_fs_ops` locks are immediately actionable without background daemons.
- **OWN-WORLD:** Archival Liner Notes telemetry (`DESIGN.md` tokens, right-aligned tabular `seq` and MB readouts, `●`/`◐`/`▲`/`✗` badges, heavy active focus border).
- **STORY:** The owner jumps to View `2`, verifies all three **Devices** match `Catalog seq`, sets **Sync Mode**, triggers **Sync Now** or **Serve on LAN** with live byte progress, and jumps straight to any flagged **Sync Conflict** or player-locked file.
- **FIRST VIEWPORT:** Top: Fleet health banner; Upper-middle: 3 **Device** cards (`last_sync_at`, `seq` lag, `blob_deliveries`, LAN state); Lower-middle: **Sync Mode** selector + `[Sync Now (s)]` + `[Serve on LAN (L)]` + progress bar; Bottom: Hygiene jump links + `pending_fs_ops` list.
- **FORM:** Telemetry Grid + Control Strip + Action Jump Matrix (Position 1 for Sync dashboard). `seed: none (unavailable)`.
- **FINISH:** unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance (no raster assets in Desktop TUI)
