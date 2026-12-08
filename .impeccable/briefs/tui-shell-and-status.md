# Surface Brief: Desktop TUI App Shell, Status Chrome & Input Grammar

- **Target:** `lomus tui` persistent shell (`Top Status Bar`, `Global Notice Strip`, `Footer Key Hints`, `InputMode` router, TEA async loop)
- **Mode:** `Operate`
- **Breakpoints:** Inherits `Wide` / `Medium` / `Narrow` and `<40×12` guard from [DESIGN.md](../../DESIGN.md)

## Scope & Job

Anchor Views `1`–`4` inside a fixed 1-row top register and 1-row mode-aware footer so live fleet sync state, `pending_fs_ops` deferrals, and text-capture safety remain continuously visible without shifting layout or stealing keystrokes.

## Shell Regions & State Contract

1. **Top Status Bar (1 row)**:
   - Left: `Lomus  [1] Library  [2] Sync  [3] Hygiene(N)  [4] Devices` (`Hygiene(N)` shows live sum of unresolved **Sync Conflicts** + **Duplicates** + **Missing Core Tags**; collapses to `Lib / Sync / Hyg(N) / Dev` on `Narrow`).
   - Right: Live fleet/activity pill (`● In Sync`, `◐ Syncing <phase> <pct>%`, `LAN ● :<port>`, `▲ <N> behind/locks`, or `✗ Sync err`) + `seq <last_pulled_seq>`.
2. **Global Notice Strip (1 row above footer, shown only when active)**:
   - Priority 1 (latest async sync/action error): `✗ <action> failed: <sanitized summary> · Press s to retry or 2 for details`.
   - Priority 2 (`pending_fs_ops` > 0): `▲ N file ops deferred (locked by player) · Press 2 to inspect`.
   - *Invariant*: View `1`'s `Space` multi-select Batch Bar lives inside View `1`'s workspace, so it never hides `pending_fs_ops` or error notices.
3. **Footer Key-Hint Bar (1 row)**:
   - Left: Reversed/bold mode pill (`[NORMAL]` | `[FILTER]` | `[EDIT]` | `[MODAL]`).
   - Center: Context-relevant shortcuts truncated cleanly from the right.
   - Right: `? Help` (or `Esc Close` inside filters/modals).
4. **Shared Input, Async & Error Semantics**:
   - Enforces the `InputMode` stack (`Normal`, `Filter`, `EditField`, `ModalOverlay`) and `KeyEventKind` rules defined in `DESIGN.md`.
   - Global `s` in `Normal` mode triggers **Sync Now** asynchronously in-place while keeping the active view intact.
   - All async scan, search, sync, and LAN queries carry a monotonic `request_id`; stale completions are discarded so fast typing or view switches never overwrite newer state.
   - Unreachable control plane (`lomus-server`) transitions gracefully to an inline recoverable offline banner while keeping local browsing, tag queuing, and **Local-Only** / LAN **Serve on LAN** controls usable.

## Direction contract

- **THESIS:** Keep global fleet telemetry, `pending_fs_ops` deferrals, and text-capture mode permanently anchored in 1-row top/bottom chrome while keeping view-local batch bars inside their own pane so lock warnings never disappear behind selections.
- **OWN-WORLD:** Archival Liner Notes on transparent terminal canvas (`DESIGN.md` semantic tokens), heavy active focus vs. rounded quiet panes, `REVERSED` mode pill, and monochrome-safe status glyphs.
- **STORY:** The owner reads fleet health and `seq` freshness in one glance, fires `s` sync without losing their place, edits tags or `/` filters with zero accidental `q`/`j`/`s` triggers, and sees recoverable `pending_fs_ops` or offline notices non-blockingly.
- **FIRST VIEWPORT:** Row 0: `Lomus  [1] Library  [2] Sync  [3] Hygiene(N)  [4] Devices` + `● In Sync · seq 142`; `Fill(1)`: active view; optional 1-row global notice strip; bottom row: `[NORMAL]` pill, contextual hints, `? Help`.
- **FORM:** Persistent Top-Bottom Workbench Frame (Position 1 for Operate shell). `seed: none (unavailable)`.
- **FINISH:** unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance (no raster assets in Desktop TUI)
