# Surface Brief: `?` Keybinding Help Overlay

- **Target:** `lomus tui` `?` Help Modal Overlay (#39)
- **Mode:** `Operate`
- **Breakpoints:** Centered `ModalOverlay` clamped to `min(84, width - 4) × min(28, height - 4)` across `Wide` / `Medium` / `Narrow`

## Scope & Job

Deliver an instant, view-contextual keybinding reference and explicit `Filter`/`EditField` safety reminder via `?`, restoring exact prior pane and selection identity when dismissed.

## Modal Behavior & Content Ordering

1. **Modal Lifecycle**:
   - Opens from any view in `Normal` mode via `?`; captures all input (`InputMode::ModalOverlay`) while open.
   - Clears underlying cells (`Clear`) inside a heavy border titled `Lomus Keybindings — [View Name]`.
   - Scrollable via `j`/`k`/`↑`/`↓`/`PgUp`/`PgDn` with `▲`/`▼` indicators when terminal height clips content.
   - Dismissed via `Esc`, `?`, or `q`, restoring the exact prior view, focused pane, scroll offset, and selected entity ID.
2. **Context-First Section Order**:
   - **Current View (`[View N]`) Actions**: Always first so immediate task keys appear in `< 1` second (e.g., View `1`: `Space`, `Enter`/`e`, `b`, `d`, `o`, `f`, `n`, `r`).
   - **Global Navigation & Sync**: `1`–`4` switch views, `s` Sync Now in-place, `Tab`/`BackTab` cycle panes within the view, `[` / `]` switch sub-tabs (Views `3`/`4`), `?` help, `q`/`Ctrl+C` quit.
   - **List, Filter & Multi-Select**: `j`/`k`/`↑`/`↓` move, `g`/`G` top/bottom, `Ctrl+D`/`Ctrl+U` half-page, `/` filter, `Space` multi-select.
   - **Modal Input Isolation**: States explicitly that in `FILTER` (`/`) and `EDIT` modes all printable keys edit text and `q`, `j`, `/`, `s`, `1`–`4`, and `?` never fire globally until `Enter` or `Esc`.
3. **Responsive Columns & Empty/Edge States**:
   - `Wide` & `Medium`: Two aligned keycap-and-action columns; `Narrow`: Single-column list with right-padded keycap column and clean wrapping.
   - Under `<40×12` minimum terminal guard, defers to the shell resize prompt cleanly.

## Direction contract

- **THESIS:** Surface the active view's own actions at the top of a single dismissible sheet instead of a flat alphabetical wall of global shortcuts.
- **OWN-WORLD:** Archival Liner Notes `ModalOverlay` (`DESIGN.md` heavy active border + `Clear`, bold keycaps paired with dim action labels, `NO_COLOR`-safe).
- **STORY:** The owner presses `?` mid-task, immediately spots the active view's shortcut (`Space`, `e`, `d`, `[`, `r`), verifies text-mode safety, and hits `Esc` or `?` to resume without losing cursor position.
- **FIRST VIEWPORT:** Centered modal titled `Lomus Keybindings — View 1: Library`; Top: Current View actions (`Space`, `Enter/e`, `b`, `d`, `o`, `f`, `n`, `r`); Below: Global (`1–4`, `s`, `Tab`, `[/]`, `?`, `q`), Navigation, and Input Isolation notice; Bottom line: `j/k scroll · Esc / ? / q close`.
- **FORM:** Context-First Modal Reference Sheet (Position 1 for TUI help overlay). `seed: none (unavailable)`.
- **FINISH:** unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance (no raster assets in Desktop TUI)
