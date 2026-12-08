---
name: Lomus Desktop TUI
description: Operate-mode ratatui TUI visual system ("Archival Liner Notes") for offline multi-device music library curation and synchronization.
colors:
  bg-canvas: "transparent"
  ink-primary: "#e6e1d6"
  ink-muted: "#6e737d"
  accent-amber: "#d99b26"
  info-cyan: "#4ea8b8"
  status-synced: "#4e9a65"
  status-warning: "#d99b26"
  status-error: "#c94f4f"
  border-quiet: "#6e737d"
  border-active: "#d99b26"
typography:
  title:
    fontFamily: "monospace"
    fontSize: "1cell"
    fontWeight: 700
    lineHeight: 1
    letterSpacing: "0em"
  body:
    fontFamily: "monospace"
    fontSize: "1cell"
    fontWeight: 400
    lineHeight: 1
    letterSpacing: "0em"
  label:
    fontFamily: "monospace"
    fontSize: "1cell"
    fontWeight: 400
    lineHeight: 1
    letterSpacing: "0em"
rounded:
  quiet-pane: "1cell-rounded"
  active-pane: "1cell-heavy"
  modal-sheet: "1cell-heavy"
spacing:
  xs: "1cell"
  sm: "2cells"
  md: "1row"
components:
  status-bar:
    backgroundColor: "{colors.bg-canvas}"
    textColor: "{colors.ink-primary}"
    height: "1row"
  footer-hints:
    backgroundColor: "{colors.bg-canvas}"
    textColor: "{colors.ink-muted}"
    height: "1row"
  pane-active:
    backgroundColor: "{colors.bg-canvas}"
    textColor: "{colors.ink-primary}"
    rounded: "{rounded.active-pane}"
  pane-quiet:
    backgroundColor: "{colors.bg-canvas}"
    textColor: "{colors.ink-muted}"
    rounded: "{rounded.quiet-pane}"
  row-focused:
    backgroundColor: "{colors.accent-amber}"
    textColor: "{colors.bg-canvas}"
    padding: "0 1cell"
  badge-pill:
    backgroundColor: "{colors.bg-canvas}"
    textColor: "{colors.info-cyan}"
    padding: "0 1cell"
  input-field:
    backgroundColor: "{colors.bg-canvas}"
    textColor: "{colors.ink-primary}"
    height: "1row"
---

# Design System: Lomus Desktop TUI

## Overview

**Creative North Star: "Archival Liner Notes"**

Lomus's Desktop TUI (`lomus tui`) is an **Operate**-mode terminal workbench for curating a 1,000–5,000 **Track** offline music library and synchronizing it bit-exactly across a Linux PC, Windows laptop, and Android phone. Precision, fast keyboard scanning, and honest state reporting outrank decorative chrome: the interface disappears into repeatable curation, **Sync Mode** control, and **Hygiene** resolution while leaving playback to Audacious and OS players.

Rather than mimicking a hardware cockpit or neon dashboard, the system adopts the visual discipline of printed liner notes and archival catalog cards on the owner's own terminal canvas. A single warm amber/ochre accent marks active focus and in-flight work, quiet panes recede behind rounded light borders, and the single focused pane steps forward with a heavy square border and bold title.

This global system is paired with six route/surface direction contracts in `.impeccable/briefs/`:

| Surface | Brief | Scope |
|---|---|---|
| App Shell & Chrome | [tui-shell-and-status.md](.impeccable/briefs/tui-shell-and-status.md) | Top status bar, footer key hints, global grammar, modal isolation, `pending_fs_ops` |
| View `1`: Library | [tui-view-1-library.md](.impeccable/briefs/tui-view-1-library.md) | **Playlists** + `"All Tracks"`, `Space` multi-select batch bar, grouped **Track** editor |
| View `2`: Sync & LAN Serve | [tui-view-2-sync.md](.impeccable/briefs/tui-view-2-sync.md) | Fleet health banner, per-**Device** cards, **Sync Mode**, **Sync Now**, **Serve on LAN** |
| View `3`: Hygiene | [tui-view-3-hygiene.md](.impeccable/briefs/tui-view-3-hygiene.md) | **Sync Conflicts**, **Duplicates**, **Missing Tags** (jump to View `1`), **Trash** |
| View `4`: Devices & Trash | [tui-view-4-devices-trash.md](.impeccable/briefs/tui-view-4-devices-trash.md) | QR pairing, **Device** revocation, seed reconciliation confirmation, `.lomus/trash/` |
| `?` Help Overlay | [tui-help-overlay.md](.impeccable/briefs/tui-help-overlay.md) | Context-sensitive + global keybinding reference modal |

**Key Characteristics:**
- Preserves the terminal emulator's own dark or light background via `Color::Reset` canvas slots.
- Guarantees monochrome and `NO_COLOR` legibility through heavy-vs-rounded borders, `▸` cursor markers, `[✓]`/`[ ]` checkboxes, and paired status glyphs (`●`, `◐`, `▲`, `✗`, `○`).
- Enforces strict modal input isolation so printable keys in filter or metadata fields never fire global shortcuts.
- Renders `Cover Art` strictly as metadata (`dimensions · MIME · byte size`) without fragile terminal image protocols (Sixel/Kitty/iTerm2).

## Colors

The palette uses a **Restrained** strategy tuned for transparent terminal backgrounds across Linux TTYs, GNOME/Wayland terminals, Windows Terminal, SSH, and `tmux`/`zellij`. Hex values in frontmatter represent true-color targets; implementations map every role through semantic ANSI slots (`ratatui::style::Color`) so user themes remain readable on both dark and light backgrounds.

### Primary
- **`accent-amber`** (`Color::Yellow`): Marks the active view tab, focused pane border (`┏━┓`), focused input cursor label, multi-select batch count, and active `◐` syncing / `Serve on LAN` progress.

### Secondary
- **`info-cyan`** (`Color::Cyan`): Marks **Playlist Membership** pills (`[Playlist]`), LAN P2P reachability (`LAN ●`), and `rfd` / external handoff action hints.

### Semantic Status
- **`status-synced`** (`Color::Green`): All-in-sync fleet health (`● In Sync`), delivered `blob_deliveries`, and confirmed atomic writes.
- **`status-warning`** (`Color::Yellow`): Behind `seq` lag, deferred `pending_fs_ops` player locks, **Missing Core Tags** / **Incomplete Metadata** counts, and `Local-Only` deferred transfers (`▲`).
- **`status-error`** (`Color::Red`): Unresolved **Sync Conflicts**, revoked/unreachable errors, failed hash verifications, and destructive confirmation actions (`Purge Now`, `Revoke Device`) (`✗`).

### Neutral
- **`bg-canvas`** (`Color::Reset`): Always inherits the user's terminal background. Never paint full-screen opaque background fills.
- **`ink-primary`** (`Color::Reset`): Primary **Track** titles, **Canonical Filenames**, and editable values—inheriting crisp foreground contrast from the user's terminal.
- **`ink-muted`** / **`border-quiet`** (`Color::DarkGray` + `Modifier::DIM` fallback): Secondary metadata labels, inactive pane borders (`╭─╮`), and key-hint descriptions.
- **`row-focused`**: Uses `Modifier::REVERSED | Modifier::BOLD` (with optional `accent-amber` foreground when color is active) so the active cursor row never relies on hardcoded dark-gray backgrounds that clash on light terminals.

### `NO_COLOR` Contract
`lomus tui` MUST resolve color preference **before** terminal capability detection:
1. If `NO_COLOR` is present and non-empty (`std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty())`), disable all foreground and background `Color` assignments (`Color::Reset` everywhere).
2. Under `NO_COLOR`, keep `Modifier::BOLD`, `Modifier::DIM`, `Modifier::UNDERLINED`, `Modifier::REVERSED`, heavy (`┏━┓`) vs. rounded (`╭─╮`) borders, and all structural glyphs intact.
3. Explicit CLI/config color override (`--color always` vs `never` vs `auto`) may supersede automatic detection if added later, with `NO_COLOR` governing `auto`.

### Named Rules
**The Terminal-Canvas Rule.** Never assume a dark terminal background or hardcode `Color::Black`/`Color::White`; inherit `Color::Reset` for canvas and primary text so dark and light user themes stay readable.
**The Color-Never-Alone Rule.** Every status color (`Green`, `Yellow`, `Red`, `Cyan`) must pair with an explicit glyph (`●`, `◐`, `▲`, `✗`, `○`) and text label so state stays legible in monochrome and `NO_COLOR` modes.

## Typography

All text renders on the terminal's fixed-width monospace grid (`1cell` = 1 column × 1 row). Hierarchy relies on weight modifiers, alignment, spacing, and quiet prefixes rather than font-size variation.

**Display / View Title:** Terminal monospace, `Modifier::BOLD` (e.g., active tab `[1 Library]` and centered modal headers).
**Body / Track Row:** Terminal monospace, default weight (`Color::Reset`), `1row` per row in dense lists.
**Label / Key Hint:** Terminal monospace, `Modifier::DIM` for descriptors paired with `Modifier::BOLD` key caps (`[Space] select`).

### Hierarchy
- **Title** (`BOLD`, `1row`): Active view name in top bar, modal dialog headers, and fleet health banner headline.
- **Section Header** (`BOLD`, `1row` with `1row` breathing room above): Grouped inspector headers (`PLAYLIST MEMBERSHIPS`, `CATALOG FIELDS`, `EMBEDDED TAGS`, `COVER ART`).
- **Body** (`Regular`, `1row`): **Track** `Title — Artist` / **Canonical Filename**, **Playlist** names, and **Sync Conflict** field values.
- **Label** (`DIM`, `1row`): Key-hint descriptions, read-only `Date Added`, byte sizes, and empty-state guidance.
- **Telemetry** (`Regular`, right-aligned tabular numerals): Sample rate/bit depth (`24/96`), duration (`04:18`), **Catalog** `seq` lag (`lag +3`), and byte counts (`42.8 MB`).

### Grapheme-Safe Truncation & Control-Sequence Sanitization
1. Never truncate strings by byte index (`&s[..n]`) or Unicode scalar count (`.chars().take(n)`). Segment text into UAX #29 extended grapheme clusters (`unicode-segmentation`) and measure terminal cell width (`unicode-width`, matching `ratatui` layout cells).
2. **Middle-ellipsize Canonical Filenames** preserving the file extension so format identity remains visible even in `Narrow` viewports (e.g., `03 - Long Track Name…(Live).flac`).
3. **End-ellipsize** `Title`, `Artist`, `Album`, `Notes`, and **Playlist** names with `…` (1 cell) when exceeding column width.
4. **Sanitize untrusted display strings**: Strip or replace C0/C1 control characters (`0x00–0x1F`, `0x7F–0x9F`) and ANSI/OSC escape sequences from all filenames, embedded tags, **Device** names, and server error messages before passing to `ratatui` widgets so malformed metadata cannot move the cursor or alter terminal titles.

### Named Rules
**The Extension-Preserving Truncation Rule.** **Canonical Filenames** always truncate from the middle on grapheme-width boundaries so the `.flac` / `.mp3` / `.opus` / `.m4a` / `.wav` extension stays intact.

## Layout

The shell divides every terminal frame vertically into deterministic regions using `ratatui::layout::Layout`:
- Row `0`: **Top Status Bar** (`1row` fixed) — Product mark `Lomus`, numbered tabs `[1] Library  [2] Sync  [3] Hygiene(N)  [4] Devices`, live **Sync** / **Serve on LAN** badge, **Catalog** `seq`, and fleet status dot.
- Middle `Fill(1)`: **Active View Workspace** — Adapts cleanly across the three breakpoints below.
- Optional `1row` above footer: **Transient / Action Strip** — Renders either the View `1` `Space` multi-select batch bar OR a non-blocking `pending_fs_ops` lock-deferral notice when present.
- Bottom `1row`: **Footer Key-Hint Bar** (`1row` fixed) — Mode pill (`NORMAL` | `FILTER` | `EDIT` | `MODAL`) on the left, context-sensitive key hints in the middle, and `? Help` on the right.

### Responsive Breakpoints
| Breakpoint | Terminal Width | View `1` (Library) | Views `2` / `3` / `4` |
|---|---|---|---|
| **Wide** | `>= 120` cols | 3 panes: **Playlists** (`22%`, min `24`) \| **Tracks** (`43%`) \| **Track Inspector / Batch Editor** (`35%`, min `36`) | 2-column Device/Hygiene grids and side-by-side detail comparisons |
| **Medium** | `80–119` cols | 2 panes: **Playlists** (`28%`, min `22`) \| **Tracks** (`72%`); Inspector/Batch Editor opens as centered `ModalOverlay` (`Enter` / `e` / `b`) | 2-column compact cards or stacked split with inline detail |
| **Narrow** | `< 80` cols | Single pane (`100%`) with `Tab` / `BackTab` cycling **Playlists** ↔ **Tracks** ↔ **Inspector** + `1row` pane breadcrumb | Single-column vertical stack with `Tab` / `[` `]` section switching |

### Minimum & Zero-Size Guard
- Recompute constraints cleanly on every `Event::Resize` without caching stale widths or treating a `0×0` area as an error.
- When `width < 40` or `height < 12`, suppress normal view panes and render a minimal single-message resize prompt that continues honoring `q` and `Ctrl+C`.
- Clamp all list, table, and viewport scroll offsets after filtering, deletion, **Tombstone** move, or resize.

### Keybinding Grammar & Strict Modal Input Isolation
Input routes through an explicit mode stack (`InputMode`), never raw global character matching:
- **`Normal` mode**:
  - Global views & actions: `1`–`4` (switch view), `?` (toggle `?` Help overlay), `s` (trigger **Sync Now** asynchronously in-place while streaming status into Top Status Bar), `q` / `Ctrl+C` (quit cleanly).
  - Pane & section movement: `Tab` / `BackTab` (cycle panes in View `1`, or cycle sub-tabs in View `3`), `[` / `]` (direct previous/next sub-tab in View `3` or View `4`), `h`/`l` or `←`/`→` (move focus horizontally).
  - List navigation & selection: `j`/`k` or `↑`/`↓` (step row), `g`/`G` (first/last row), `Ctrl+D`/`Ctrl+U` (half-page), `/` (enter `Filter` mode), `Space` (toggle multi-select in View `1` Track list), `Enter` (open/focus primary item or inspector).
- **`Filter` mode** (inline `/` search bar focused):
  - All printable characters append to the filter query; `Backspace`/`Delete`/`←`/`→`/`Home`/`End` edit the query; `Enter` commits the filter and returns to `Normal` keeping results filtered; `Esc` clears the query and returns to `Normal`.
  - **Global shortcuts (`q`, `j`, `k`, `/`, `s`, `1`–`4`, `?`) MUST NEVER fire in `Filter` mode.**
- **`EditField` mode** (editing `Title`, `Artist`, `Album`, `Genre`, `Year`, `Canonical Filename`, `Notes`, `Rating`, or **Playlist** name):
  - All printable characters edit the active field buffer (`Rating` also accepts `1`–`5` and `←`/`→` when focused on the discrete star selector); `Enter` or `Tab` saves/advances; `Esc` discards unsaved field edits and returns to `Normal`.
  - **Global shortcuts MUST NEVER fire in `EditField` mode.**
- **`ModalOverlay` mode** (`?` Help overlay, Medium-width Track Inspector modal, Confirmation dialogs, Sync Mode picker):
  - Captures all input for the top-most modal; `Esc` (plus `?` or `q` inside `?` Help) closes the overlay and restores the exact prior pane and selection identity.
  - Destructive confirmations (`Purge Now`, `Revoke Device`, `Seed Reconcile`) display exact target name/counts, default focus to `[Cancel]`, and require explicit confirmation.
- **Event Kind & Lifecycle Guard**: Handle `KeyEventKind::Press` (and `Repeat` solely for cursor movement or text editing/backspace—never `Release`, and never `Repeat` for `Space`, `s`, `Enter` confirm, or `q`). Use `ratatui::run` (or scoped raw-mode/alternate-screen/bracketed-paste guard) so panics, `Ctrl+C`, and external player/picker handoffs always restore terminal state.

### Named Rules
**The Stable-Shell Rule.** Keep the Top Status Bar and Footer Key Hints anchored at `1row` across every breakpoint so view switches never shift primary chrome.
**The Modal-Isolation Rule.** Printable keys in `Filter` and `EditField` modes belong unconditionally to text input; global mnemonics are unreachable until `Enter` or `Esc` exits text entry.

## Elevation & Depth

Surfaces are **flat by default** inside the terminal cell grid. Depth is conveyed by border weight and clear region separation rather than background gradients or overlapping card stacks:
- **Resting Layer**: All inactive panes render with rounded light borders (`╭─╮ │ ╰─╯`) in `border-quiet`.
- **Focused Layer**: Exactly one pane per screen carries a heavy square border (`┏━┓ ┃ ┗━┛`) in `accent-amber` (bold in `NO_COLOR`) so keyboard focus is unmistakable in a single glance.
- **Modal Layer**: Centered overlays (`?` Help, Confirmation sheets, Medium-width Inspector) clear underlying cells (`ratatui::widgets::Clear`), use heavy borders (`┏━┓`), and may optionally apply `Block::shadow(Shadow::dark_shade())` only when terminal size is `>= 50×16` and color/shade rendering is safe.

### Named Rules
**The One-Heavy-Border Rule.** Only the single keyboard-focused pane or active top-most modal may use `┏━┓` heavy borders; every sibling pane remains `╭─╮` light rounded.

## Shapes

Consistent box-drawing and status glyphs enforce structural clarity across SSH, Windows Terminal, and Linux emulators without relying on Nerd Fonts:

- **Pane Borders**: `BorderType::Rounded` (`╭─╮ │ ╰─╯`) for inactive panes; `BorderType::Thick` (`┏━┓ ┃ ┗━┛`) for the focused pane and modals.
- **Internal Separators**: Light horizontal hairlines (`───`) between inspector field groups; borderless aligned columns inside **Track** and **Device** tables (prefer whitespace and column alignment over inner vertical grid lines).
- **Monochrome-Safe Row & Selection Markers**:
  - Cursor focus: `▸` (`>` ASCII fallback) + `BOLD` / `REVERSED`
  - Multi-select checkboxes (`View 1` & **Playlist Memberships**): `[✓]` selected, `[ ]` unselected (fixed 3-cell width)
  - Status symbols (paired with text): `●` synced/online/serving, `◐` syncing/transferring, `▲` warning/lag/deferred lock/conflict, `✗` error/offline/revoked, `○` idle/disabled
  - Rating display: `★★★★☆ (4/5)` (or `[4/5]` compact under `Narrow` width)
  - Progress bars (LAN P2P / R2 HTTP `Range` transfer): `[████████░░░░] 67%` (fractional/shade blocks with explicit percentage and byte readout)
  - Terminal QR codes (View `4`): UTF-8 half-block (`▀`, `▄`, `█`, ` `) matrix with manual pairing URL + one-time code printed directly beside/below it.

## Components

Every component is defined behaviorally as a `ratatui` `Widget` / `StatefulWidget` backed by typed TEA (`Model → Message → Update → View`) state—never mutating `lomus-core` or starting async I/O inside `render`.

### Top Status Bar & Tab Strip
- **Layout**: Left: `Lomus` + `[1] Library  [2] Sync  [3] Hygiene(N)  [4] Devices`; Right: live sync/serve state (`● In Sync`, `◐ Syncing 67%`, `LAN ● :8443`, `▲ N`) + `seq <n>`.
- **Active Tab**: `BOLD` + `accent-amber` (+ brackets `[1 Library]` / `UNDERLINED` in `NO_COLOR`).

### Footer Key-Hint Bar
- **Layout**: `[MODE]` pill (`NORMAL`, `FILTER`, `EDIT`, `MODAL`) + up to 5–6 context-relevant shortcuts (`j/k move · Space select · / filter · s sync · ? help`) truncated cleanly from the right on narrower terminals while always retaining `? Help` / `Esc`.

### Non-Blocking Notice & Batch Strip
- **Behavior**: Appears as a `1row` strip above the footer only when active:
  - In View `1` with `>= 1` `Space`-selected **Tracks**: `[✓] 4 Tracks selected · Enter batch edit · Esc clear` (switches right pane to **Batch Editor** when `>= 2` selected on `Wide`).
  - When `pending_fs_ops` is non-empty: `▲ 2 file ops deferred (locked by player) · View in [2] Sync`.

### Navigation Lists & Track Tables
- **Identity Stability**: Selection state tracks stable `PlaylistId`, `TrackId`, `ConflictId`, or `DeviceId` (not raw row index alone) so async sync completions or filter updates keep the user's cursor on the same item when still present, and clamp cleanly when removed.
- **Standard States**:
  - *Loading*: Non-blocking `◐ Scanning Library Root…` / `◐ Pulling Catalog deltas…` indicator in header/status bar without freezing list navigation.
  - *Empty*: Actionable guidance naming the real workflow (`No Tracks match filter — Esc to clear` or `Library Root empty — run local scan or press 4 for Seed Reconcile`).
  - *Error*: Inline recoverable banner naming the failure and action (`Sync failed: control plane unreachable — press s to retry or switch to Local-Only in [2]`).

### Grouped Track Inspector / Editor & Batch Editor
- **Four Explicit Groups** (separated by `───` labeled dividers):
  1. `PLAYLIST MEMBERSHIPS` — Multi-select `[✓]`/`[ ]` toggles for every physical **Playlist**
  2. `CATALOG FIELDS` — `Rating` (`1–5` / clear), `Notes`, read-only `Date Added`
  3. `EMBEDDED TAGS` — `Title`, `Artist`, `Album`, `Genre`, `Year`, **Canonical Filename** (with cross-OS sanitization preview)
  4. `COVER ART & HANDOFFS` — `[WxH · MIME · bytes]` metadata + `[Replace Cover Art]` (`rfd` `xdg-portal` file picker), `[Open in External Player]`, `[Show in Folder]`
- **Batch Editor (`>= 2` `Space`-selected Tracks)**: Edits shared **Playlist Memberships** (add/remove across selection) and shared tags (`Artist`, `Album`, `Genre`, `Year`, `Rating`) with explicit count confirmation (`Apply to N Tracks`).

### `?` Keybinding Help Overlay
- Centered `ModalOverlay` (`Clear` + heavy border, max 84×28 or 90% viewport), grouped into **Current View**, **Global Views & Sync**, **Selection & Filter**, and **Text-Mode Isolation**, scrollable via `j`/`k`/`↑`/`↓`.

## Do's and Don'ts

### Do:
- **Do** keep `lomus-core` pure: all `ratatui` / `crossterm` / `rfd` / terminal-lifecycle code stays in `lomus-cli` (or a dedicated TUI module/crate), consuming `lomus-core` via typed async commands and TEA messages.
- **Do** correlate async scan, search, and sync responses with request IDs so stale results never overwrite newer user queries or selections.
- **Do** expose `GLOSSARY.md` terms verbatim across every label (`Device`, `Library Root`, `Playlist`, `Track`, `Playlist Membership`, `Catalog`, `Tombstone`, `Sync Conflict`).
- **Do** verify every layout (`Wide >=120`, `Medium 80–119`, `Narrow <80`), `NO_COLOR`, grapheme truncation, and modal input isolation path with `ratatui::backend::TestBackend` and simulated `crossterm` events before finishing each view.

### Don't:
- **Don't** require Nerd Fonts, Sixel/Kitty/iTerm2 image protocols, or hardcoded dark-background RGB fills.
- **Don't** fire global shortcuts (`q`, `j`, `k`, `/`, `s`, `1`–`4`, `?`) while a `Filter` or `EditField` buffer is active.
- **Don't** block the render/event loop on audio hashing, `lofty`/`metaflac` tag writes, `rfd` file dialogs, or network transfers.
- **Don't** invent placeholder playback controls, `.m3u8` export toggles, or fake telemetry—Lomus v1 delegates listening strictly to Audacious and external OS players.
