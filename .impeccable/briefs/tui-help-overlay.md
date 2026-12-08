# Surface Brief: `?` Keybinding Help Overlay

- **Target:** `lomus tui` `?` Help Modal Overlay (#39)
- **Mode:** `Operate` / `Read` reference overlay inside an `Operate` app
- **Breakpoints:** `Wide` (`>=120`), `Medium` (`80–119`), `Narrow` (`<80`) — centered `ModalOverlay` clamped to `min(84, width - 4) × min(28, height - 4)`

## Purpose & Job

Provide an instant, zero-memorization keybinding reference tailored to the active view while documenting strict `Filter` and `EditField` text-input isolation—and return the owner to their exact prior pane and cursor position on close.

## Behavior & Content Structure

1. **Modal Mechanics**:
   - Triggered by `?` in `Normal` mode from any of Views `1`–`4`.
   - Clears underlying cells (`Clear`), draws heavy square border (`┏━┓` in `accent-amber`, bold title `Lomus Keybindings — [View Name]`), and applies `Block::shadow` only when viewport is `>= 50×16`.
   - Captures all keyboard input (`InputMode::ModalOverlay`) while open; `Esc`, `?`, or `q` closes the overlay and restores exact prior `View`, focused pane, scroll offset, and selected entity identity.
   - Scrollable via `j`/`k`/`↑`/`↓`/`PgUp`/`PgDn` when terminal height is short (`Narrow` or `< 24` rows), displaying `▲`/`▼` scroll indicators when clipped.
2. **Information Ordering**:
   - **Section 1 — Current View (`[View N]` Context Actions)**: Listed first so the user's immediate question is answered in `< 1` second (e.g., in View `1`: `Space` select, `Enter`/`e` edit Track, `o` Audacious/player, `f` Show in Folder, `n`/`r` Playlist).
   - **Section 2 — Global Navigation & Sync**: `1`–`4` switch views, `s` Sync Now in-place, `Tab`/`BackTab` cycle panes, `[` / `]` switch sub-tabs, `?` toggle help, `q` / `Ctrl+C` quit.
   - **Section 3 — List & Multi-Select**: `j`/`k`/`↑`/`↓` move, `g`/`G` top/bottom, `Ctrl+D`/`Ctrl+U` half-page, `/` search/filter, `Space` multi-select.
   - **Section 4 — Text Input & Modal Safety**: Explicitly states `"In FILTER (/) and EDIT modes, all printable keys edit text; q, j, /, s, and 1–4 are disabled until Enter or Esc."`
3. **Two-Column vs One-Column Adaptation**:
   - `Wide` & `Medium` (`width >= 80`): Two aligned keycap-and-action columns inside the overlay.
   - `Narrow` (`width < 80`): Single-column stacked sections with fixed `12`-cell right-padded keycap column + wrapped/truncated descriptions.

## Direction contract

- **THESIS:** Put the active view's own actions at the very top of a single dismissible reference sheet instead of forcing the user to hunt through a flat alphabetical wall of global shortcuts.
- **OWN-WORLD:** Archival Liner Notes `ModalOverlay` (`Clear` + heavy `┏━┓` `accent-amber` border, bold keycaps paired with `DIM` action labels, optional `Block::shadow` on roomy viewports, full `NO_COLOR` legibility).
- **STORY:** The owner hits `?` mid-task in View `1` or View `3`, spots the exact shortcut (`Space`, `o`, `[`, `r`) in one glance, confirms text-input safety, and presses `Esc` or `?` to resume with zero lost selection.
- **FIRST VIEWPORT:** Centered modal titled `Lomus Keybindings — View 1: Library`; Top block: Current View actions (`Space`, `Enter/e`, `o`, `f`, `n`, `r`); Next blocks: Global (`1–4`, `s`, `?`, `q`), Navigation (`j/k`, `/`, `Tab`), and Input Mode Isolation note; Footer line inside modal: `j/k scroll · Esc / ? / q close`.
- **FORM:** Context-First Modal Reference Sheet (Position 1 for TUI help overlay). `seed: none (unavailable)`.
- **FINISH:** unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance
