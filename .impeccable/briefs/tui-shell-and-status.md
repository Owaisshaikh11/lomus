# Surface Brief: Desktop TUI App Shell, Status Chrome & Input Grammar

- **Target:** `lomus tui` persistent shell (`Top Status Bar`, `Notice/Batch Strip`, `Footer Key Hints`, global `InputMode` router, and async TEA loop)
- **Mode:** `Operate`
- **Breakpoints:** `Wide` (`>=120`), `Medium` (`80–119`), `Narrow` (`<80`), min guard (`<40×12`), zero-size resize safe

## Purpose & Job

Provide an unmoving, monochrome-safe frame around Views `1`–`4` so the owner always knows: (a) which view and input mode is active, (b) whether the fleet is in sync, currently syncing, or serving on LAN, and (c) whether any non-blocking `pending_fs_ops` player locks or background errors need attention—without ever stealing keystrokes during text entry.

## Architecture & State Contract

1. **Top Status Bar (`1row`)**:
   - Left: `Lomus` + `[1] Library  [2] Sync  [3] Hygiene(N)  [4] Devices` (active tab in `BOLD` + `accent-amber`, bracketed `[N Title]` / `UNDERLINED` in `NO_COLOR`; `Hygiene(N)` shows live sum of unresolved **Sync Conflicts** + **Duplicates** + **Missing Core Tags**).
   - Right: Live state pill (`● In Sync`, `◐ Syncing <phase> <pct>%`, `LAN ● :<port>`, or `▲ <N> behind/issues`) + `seq <last_pulled_seq>`.
   - On `Narrow` (`<80` cols), collapse tab labels cleanly to `[1] Lib  [2] Sync  [3] Hyg(N)  [4] Dev` before truncating right-side status.
2. **Optional Transient Notice / Batch Strip (`1row`, hidden when idle)**:
   - Priority 1 (View `1` when `>=1` **Tracks** `Space`-selected): `[✓] N Tracks selected · [b/Enter] batch edit · [Esc] clear`.
   - Priority 2 (when `pending_fs_ops` count > 0): `▲ N file ops deferred (locked by player) · Press 2 to inspect`.
   - Priority 3 (latest async sync error): `✗ Sync error: <sanitized message> · Press s to retry or 2 for details`.
3. **Footer Key-Hint Bar (`1row`)**:
   - Left mode pill: `NORMAL` | `FILTER` | `EDIT` | `MODAL` (`BOLD` + `REVERSED` in `FILTER`/`EDIT` so active text capture is unmistakable).
   - Center: Context-sensitive shortcuts for the focused pane/mode, truncated from the right if space runs out.
   - Right: `? Help` (or `Esc Close` in modals/filters).
4. **Strict Modal Input Isolation & Event Rules**:
   - `InputMode` enum: `Normal`, `Filter`, `EditField`, `ModalOverlay`.
   - Only `KeyEventKind::Press` triggers discrete actions (`Space`, `s`, `Enter` confirm, `1`–`4`, `?`, `q`); `Repeat` is permitted strictly for cursor movement (`j`/`k`/`↑`/`↓`/`PgUp`/`PgDn`) and text editing (`Backspace`/`Delete`/`←`/`→`); `Release` is ignored.
   - In `Filter` and `EditField` modes, **all printable characters** route exclusively to the active text buffer—global keys (`q`, `j`, `k`, `/`, `s`, `1`–`4`, `?`) MUST NEVER fire.
   - Global `s` in `Normal` mode triggers **Sync Now** asynchronously in-place (streaming progress into Top Status Bar) without navigating away from the active view.
   - Global `Ctrl+C` and `q` (in `Normal` mode) exit cleanly after restoring terminal state (`ratatui::run` / scoped guard).
5. **Async TEA & State Hygiene**:
   - Never invoke `lomus-core` blocking I/O or network calls inside `render`.
   - Tag search/scan/sync responses with monotonic `request_id` so late arrivals never overwrite newer state.
   - Track selection by stable entity ID (`TrackId`, `PlaylistId`, `ConflictId`, `DeviceId`) across refreshes and resizes.

## Direction contract

- **THESIS:** Anchor every screen inside a fixed 1-row top register and 1-row mode-aware footer so live fleet sync state and text-capture safety stay legible at a glance, refusing full-height sidebars or disappearing toast popups that hide `pending_fs_ops` lock deferrals.
- **OWN-WORLD:** Archival Liner Notes on `Color::Reset` terminal canvas; `accent-amber` (`Color::Yellow`) active tab and `FILTER`/`EDIT` reversed mode pill, `status-synced`/`status-warning`/`status-error` glyphs (`●`/`◐`/`▲`/`✗`), `┏━┓` heavy border on the single focused pane vs. `╭─╮` rounded quiet panes.
- **STORY:** The owner checks fleet health and `seq` freshness in one scan line, triggers `s` sync without losing their place in Library, types `/` filters or tag edits confidently without accidental `q`/`j`/`s` triggers, and sees recoverable `pending_fs_ops` notices without blocking work.
- **FIRST VIEWPORT:** Row 0: `Lomus  [1] Library  [2] Sync  [3] Hygiene(3)  [4] Devices` left, `● In Sync · seq 142` right; Center `Fill(1)`: active view; Optional 1-row notice strip; Bottom Row: `[NORMAL]` pill, contextual hints, `? Help`.
- **FORM:** Persistent Top-Bottom Workbench Frame (Position 1 for Operate shell). `seed: none (unavailable)`.
- **FINISH:** unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance
