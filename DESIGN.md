---
name: Lomus Desktop TUI
description: Operate-mode ratatui TUI visual system ("Braun Nocturne") for offline multi-device music library curation and synchronization.
colors:
  bg-canvas: "transparent"
  ink-primary: "currentColor"
  ink-muted: "#6e7787"
  accent-cobalt: "#3e7bff"
  accent-cerulean: "#5ea8ff"
  accent-indigo: "#6e7bf2"
  info-cyan: "#64d2ff"
  ink-phosphor: "#dce8ff"
  status-synced: "#4e9a65"
  status-warning: "#e0a526"
  status-error: "#c94f4f"
  border-quiet: "#262e3d"
  border-active: "#3e7bff"
spacing:
  xs: "1ch"
  sm: "2ch"
  md: "1em"
---

# Design System: Lomus Desktop TUI

> **Scope:** Desktop TUI ONLY — see [`web/DESIGN.md`](web/DESIGN.md) for the website.

<!-- Pre-implementation TUI seed locking visual tokens, NO_COLOR rules, grapheme truncation, breakpoints, and modal input isolation; re-run $impeccable document after ratatui widgets ship. -->

## Overview

**Creative North Star: "Braun Nocturne"**

Lomus's Desktop TUI (default entrypoint when running bare `lomus`, or explicitly `lomus tui`, while `lomus <subcommand>` executes CLI commands directly) is an **Operate**-mode terminal workbench for curating a 1,000–5,000 **Track** offline music library and synchronizing it bit-exactly across a Linux PC, Windows laptop, and Android phone. Precision, fast keyboard scanning, and honest state reporting outrank decorative chrome: the tool disappears into repeatable curation, **Sync Mode** control, and **Hygiene** resolution while leaving playback to Audacious and OS players.

Rather than mimicking a garish neon dashboard, the system pairs Braun-inspired retro-modern hi-fi restraint with crisp cobalt-to-ice-cyan accents on the owner's own terminal canvas. An electric cobalt/cerulean accent marks active focus and in-flight work, quiet panes recede behind rounded light borders, and the single focused pane steps forward with a heavy square border and bold title. On first run (uninitialized **Device**), an ultra-minimal centered welcome stage presents a baked `Monoton` `2×4` Unicode Braille wordmark (`Lomus`) with a left-to-right vinyl-groove stroke sweep and tagline (`"Your music, bit-exact across every device."`), morphing cleanly to a compact top-center header as the owner pairs or initializes their **Device**.

Surface direction contracts live in `.impeccable/briefs/`:

| Surface | Brief | Scope |
|---|---|---|
| Welcome & Onboarding | [tui-onboarding.md](.impeccable/briefs/tui-onboarding.md) | First-run `Monoton` Braille stroke-draw, borderless Pair/Init form, post-init QR gate, Seed handoff |
| App Shell & Chrome | [tui-shell-and-status.md](.impeccable/briefs/tui-shell-and-status.md) | Top status bar, notice strip, footer key hints, global grammar, modal isolation |
| View `1`: Library | [tui-view-1-library.md](.impeccable/briefs/tui-view-1-library.md) | **Playlists** + `"All Tracks"`, `Space` batch bar, grouped **Track** editor |
| View `2`: Sync & LAN Serve | [tui-view-2-sync.md](.impeccable/briefs/tui-view-2-sync.md) | Fleet health banner, per-**Device** cards, **Sync Mode**, **Sync Now**, **Serve on LAN** |
| View `3`: Hygiene | [tui-view-3-hygiene.md](.impeccable/briefs/tui-view-3-hygiene.md) | **Sync Conflicts**, **Duplicates**, **Missing Tags** (jump to View `1`), **Trash** |
| View `4`: Devices & Trash | [tui-view-4-devices-trash.md](.impeccable/briefs/tui-view-4-devices-trash.md) | QR pairing, **Device** revocation, seed reconciliation confirmation, `.lomus/trash/` |
| `?` Help Overlay | [tui-help-overlay.md](.impeccable/briefs/tui-help-overlay.md) | Context-sensitive + global keybinding reference modal |

**Key Characteristics:**
- Preserves dark or light user terminal backgrounds via `Color::Reset` canvas slots.
- Guarantees monochrome and `NO_COLOR` legibility through heavy-vs-rounded borders, `▸` cursor markers, `[✓]`/`[ ]` checkboxes, and paired status glyphs (`●`, `◐`, `▲`, `✗`, `○`).
- Enforces strict modal input isolation so printable keys in filter or metadata fields never fire global shortcuts.
- Renders `Cover Art` strictly as metadata (`dimensions · MIME · byte size`) without terminal image protocols (Sixel/Kitty/iTerm2).

## Colors

The palette uses the **Braun Nocturne** retro-modern blue strategy on transparent terminal backgrounds across Linux TTYs, Wayland/X11 terminals, Windows Terminal, SSH, and multiplexers (`tmux`/`zellij`). Frontmatter hex values give true-color targets (with high-contrast light-canvas equivalents when the user terminal has a light background); `ratatui` maps each token to semantic ANSI slots (`Color::Blue` / `Color::LightBlue` / `Color::Cyan`) so both dark and light user themes stay readable.

### Primary
- **`accent-cobalt`** (`Color::Blue` / `#3e7bff` dark, `#1d4ed8` light): Active view tab, single focused pane border (`┏━┓`), primary **Monoton** groove stroke, active cursor label, multi-select count, and active `◐` sync / transfer progress.
- **`accent-cerulean`** (`Color::LightBlue` / `#5ea8ff` dark, `#2563eb` light): Active hairline form underlines, secondary **Monoton** stroke lane, and focused selector pills.

### Secondary
- **`info-cyan`** (`Color::Cyan` / `#64d2ff` dark, `#0284c7` light): Leading **Monoton** stroke-draw tip, **Playlist Membership** pills (`[Playlist]`), live LAN reachability (`LAN ●`), and external handoff / `rfd` picker hints.
- **`accent-indigo`** (`#6e7bf2` dark, `#4338ca` light) & **`ink-phosphor`** (`#dce8ff` dark, `#0f172a` light): Layered **Monoton** parallel-groove depth and high-contrast hero wordmark core (kept strictly cool cobalt-indigo, never heavy purple).

### Tertiary
- **`status-synced`** (`Color::Green`, `#4e9a65`): All-in-sync fleet health (`● In Sync`), delivered `blob_deliveries`, and confirmed writes.
- **`status-warning`** (`Color::Yellow`, `#e0a526`): Behind `seq` lag, deferred `pending_fs_ops` player locks, **Missing Core Tags** / **Incomplete Metadata** counts, and `Local-Only` deferred transfers (`▲`). Paired with `▲` glyph and text label for monochrome clarity.
- **`status-error`** (`Color::Red`, `#c94f4f`): Unresolved **Sync Conflicts**, unreachable/revoked errors, hash verification failures, and destructive confirmations (`✗`).

### Neutral
- **`bg-canvas`** (`Color::Reset`, `"transparent"`): Always inherits the user's terminal background. Never paint full-screen opaque background fills.
- **`ink-primary`** (`Color::Reset`, `"currentColor"`): Primary **Track** titles, **Canonical Filenames**, and editable values—inheriting contrast from the user's terminal.
- **`ink-muted`** / **`border-quiet`** (`Color::DarkGray` + `Modifier::DIM`, `#6e7787` / `#262e3d`): Secondary labels, resting pane borders (`╭─╮`), hairline dividers, and key-hint descriptions.
- **Focused Row (`Modifier::REVERSED | Modifier::BOLD`)**: Uses reverse-video + bold (with optional `accent-cobalt`/`accent-cerulean` foreground when color is active) instead of hardcoded dark-gray row fills that clash on light terminals.

### `NO_COLOR` Contract
`lomus tui` MUST check `NO_COLOR` **before** terminal capability detection:
1. If `NO_COLOR` is present and non-empty (`std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty())`), emit `Color::Reset` for every foreground and background style.
2. Under `NO_COLOR`, preserve `Modifier::BOLD`, `Modifier::DIM`, `Modifier::UNDERLINED`, `Modifier::REVERSED`, heavy (`┏━┓`) vs. rounded (`╭─╮`) borders, and all structural glyphs (`▸`, `[✓]`, `●`, `◐`, `▲`, `✗`, `○`).

### Named Rules
**The Terminal-Canvas Rule.** Never assume a dark terminal background or hardcode `Color::Black`/`Color::White`; inherit `Color::Reset` for canvas and primary text so dark and light user themes stay readable.
**The Color-Never-Alone Rule.** Every status color (`Green`, `Yellow`/`LightYellow`, `Red`, `Cyan`) pairs with an explicit glyph (`●`, `◐`, `▲`, `✗`, `○`) and text label so state stays legible in monochrome and `NO_COLOR` modes.

## Typography

All text renders on the terminal's fixed-width monospace grid (`1ch` × `1em` cell). Hierarchy relies on weight modifiers, alignment, spacing, and prefixes rather than font-size variation.

**Display / View Title:** Terminal monospace, `Modifier::BOLD` (active tab and modal titles).
**Body / Track Row:** Terminal monospace, regular weight (`Color::Reset`), 1 row per list item.
**Label / Key Hint:** Terminal monospace, `Modifier::DIM` descriptors paired with `Modifier::BOLD` key caps.

### Hierarchy
- **Title** (`BOLD`, 1 row): Active view name in top bar, modal dialog headers, and fleet banner headline.
- **Section Header** (`BOLD`, 1 row with 1 row above): Grouped inspector dividers (`PLAYLIST MEMBERSHIPS`, `CATALOG FIELDS`, `EMBEDDED TAGS`, `COVER ART & HANDOFFS`).
- **Body** (`Regular`, 1 row): **Track** `Title — Artist` / **Canonical Filename**, **Playlist** names, and **Sync Conflict** field values.
- **Label** (`DIM`, 1 row): Key-hint descriptions, read-only `Date Added`, byte sizes, and empty-state guidance.
- **Telemetry** (`Regular`, right-aligned tabular numerals): Format/rate (`24/96`), duration (`04:18`), **Catalog** `seq` lag (`lag +3`), and byte counts (`42.8 MB`).

### Grapheme-Safe Truncation & Control-Sequence Sanitization
1. Never truncate strings by byte index or `.chars().count()`. Segment into UAX #29 extended grapheme clusters (`unicode-segmentation`) and measure terminal cell width (`unicode-width`, matching `ratatui` cells).
2. **Middle-ellipsize Canonical Filenames** preserving the file extension so format identity remains visible even on `Narrow` screens (e.g., `03 - Long Track Name…(Live).flac`).
3. **End-ellipsize** `Title`, `Artist`, `Album`, `Notes`, and **Playlist** names with `…` (1 cell) when exceeding column width.
4. **Sanitize untrusted display strings**: Strip C0/C1 control characters (`0x00–0x1F`, `0x7F–0x9F`) and ANSI/OSC escape sequences from all filenames, tags, **Device** names, and server messages before rendering so untrusted strings cannot move the cursor or inject terminal commands.

### Named Rules
**The Extension-Preserving Truncation Rule.** **Canonical Filenames** always truncate from the middle on grapheme-width boundaries so the `.flac` / `.mp3` / `.opus` / `.m4a` / `.wav` extension stays intact.

## Layout

Every frame divides vertically via `ratatui::layout::Layout`:
- Row `0`: **Top Status Bar** (1 row fixed) — Product mark `Lomus`, tabs `[1] Library  [2] Sync  [3] Hygiene(N)  [4] Devices`, live **Sync** / **Serve on LAN** / `pending_fs_ops` status pill, and `seq <n>`.
- Middle `Fill(1)`: **Active View Workspace** — Adapts across the three breakpoints below.
- Optional 1 row above footer: **Global Notice Strip** — Surfaces `pending_fs_ops` deferrals or latest async sync error (never suppressed by View `1`'s local batch selection bar, which renders inside View `1`'s workspace).
- Bottom 1 row: **Footer Key-Hint Bar** (1 row fixed) — `[MODE]` pill (`NORMAL` | `FILTER` | `EDIT` | `MODAL`), context shortcuts, and `? Help`.

### Responsive Breakpoints
| Breakpoint | Terminal Width | View `1` (Library) | Views `2` / `3` / `4` |
|---|---|---|---|
| **Wide** | `>= 120` cols | 3 panes: **Playlists** (`22%`, min `24`) \| **Tracks** (`43%`) \| **Track Inspector / Batch Editor** (`35%`, min `36`) | 2-column Device/Hygiene grids and side-by-side detail comparisons |
| **Medium** | `80–119` cols | 2 panes: **Playlists** (`28%`, min `22`) \| **Tracks** (`72%`); Inspector/Batch Editor opens as centered `ModalOverlay` (`Enter` / `e` / `b`) | 2-column compact cards or stacked split with inline detail |
| **Narrow** | `< 80` cols | Single pane (`100%`) with `Tab` / `BackTab` cycling **Playlists** ↔ **Tracks** ↔ **Inspector** + 1-row pane breadcrumb | Single-column vertical stack with `Tab` pane focus and `[` / `]` sub-tabs |

### Minimum & Zero-Size Guard
- Recompute layout on every `Event::Resize`; never treat a `0×0` transient frame as an error or panic.
- When `width < 40` or `height < 12`, render a centered `"Terminal too small (min 40×12) — resize or press q to quit"` message that preserves `q` and `Ctrl+C`.
- Clamp all list, table, and scroll offsets after filtering, **Tombstone** deletion, or viewport shrink.

### Keybinding Grammar & Strict Modal Input Isolation
Input routes through an explicit mode stack (`InputMode`: `Normal`, `Filter`, `EditField`, `ModalOverlay`):
- **`Normal` mode**:
  - Global views & actions: `1`–`4` (switch views), `?` (toggle Help overlay), `s` (trigger **Sync Now** asynchronously in-place while keeping the active view), `q` / `Ctrl+C` (quit cleanly).
  - Pane & sub-tab navigation: `Tab` / `BackTab` (always cycles focus between panes within the active view), `[` / `]` (always switches sub-tabs/sections inside Views `3` and `4`), `h`/`l` or `←`/`→` (move pane/control focus horizontally).
  - List navigation & selection: `j`/`k` or `↑`/`↓` (step row), `g`/`G` (first/last row), `Ctrl+D`/`Ctrl+U` (half-page), `/` (enter `Filter` mode), `Space` (toggle multi-select in View `1`), `Enter` or `e` (open/focus Inspector or primary action).
- **`Filter` mode** (inline `/` search bar active):
  - All printable characters append to the filter query; `Backspace`/`Delete`/`←`/`→`/`Home`/`End` edit cursor; `Enter` commits the filter and returns to `Normal` keeping the query active; `Esc` clears the query and returns to `Normal`.
  - **Global shortcuts (`q`, `j`, `k`, `/`, `s`, `1`–`4`, `?`) MUST NEVER fire in `Filter` mode.**
- **`EditField` mode** (editing `Title`, `Artist`, `Album`, `Genre`, `Year`, `Canonical Filename`, `Notes`, `Rating`, or **Playlist** name):
  - All printable characters edit the active field (`Rating` accepts `1`–`5`, `←`/`→`, or `0` to clear when focused on the discrete rating control); `Enter` or `Tab` commits/advances; `Esc` discards unsaved field edits and returns to `Normal`.
  - **Global shortcuts MUST NEVER fire in `EditField` mode.**
- **`ModalOverlay` mode** (`?` Help, Medium Inspector, Confirmation sheets, QR Pairing modal, Sync Mode picker):
  - Captures all input for the top-most modal; `Esc` (plus `?` or `q` inside `?` Help) closes the modal and restores exact prior pane and entity identity.
  - Destructive confirmations (`Tombstone`, `Purge Now`, `Revoke Device`, `Seed Reconcile`) name the exact target/counts and default focus to `[Cancel]`.
- **Event Kind & Terminal Lifecycle**: Process `KeyEventKind::Press` (and `Repeat` only for navigation/text editing—never `Release`, and never `Repeat` for `Space`, `s`, `Enter` confirm, or `q`). Acquire terminal modes via `ratatui::run` (or scoped raw-mode/alternate-screen/bracketed-paste guard) and restore before external player/picker handoffs, panics, or `Ctrl+C`.

### Named Rules
**The Stable-Shell Rule.** Keep the Top Status Bar and Footer Key Hints fixed at 1 row across every breakpoint so view switches never shift primary chrome.
**The Modal-Isolation Rule.** Printable keys in `Filter` and `EditField` modes belong unconditionally to text entry; global mnemonics stay unreachable until `Enter` or `Esc` exits text mode.

## Elevation & Depth

Surfaces are **flat by default** inside the terminal cell grid. Depth comes from border weight contrast and explicit cell clearing:
- **Resting Layer**: Inactive panes use `BorderType::Rounded` (`╭─╮ │ ╰─╯`) in `border-quiet`.
- **Focused Layer**: Exactly one pane carries `BorderType::Thick` (`┏━┓ ┃ ┗━┛`) in `accent-cobalt` (`BOLD` in `NO_COLOR`).
- **Modal Layer**: Centered overlays clear underlying cells with `ratatui::widgets::Clear` and draw `BorderType::Thick` (`┏━┓`) borders without relying on non-standard shadow widgets.

### Named Rules
**The One-Heavy-Border Rule.** Only the single keyboard-focused pane or active top-most modal uses `┏━┓` heavy borders; every sibling pane remains `╭─╮` light rounded.

## Shapes

Consistent box-drawing and status glyphs preserve clarity across SSH, Windows Terminal, and Linux emulators without Nerd Fonts:
- **Pane Borders**: `╭─╮ │ ╰─╯` (resting), `┏━┓ ┃ ┗━┛` (focused/modal).
- **Internal Separators**: Light horizontal rules (`───`) between inspector groups; whitespace-aligned borderless columns inside tables.
- **Monochrome-Safe Glyphs**:
  - Cursor focus: `▸` (`>` ASCII fallback) + `REVERSED | BOLD`
  - Multi-select checkboxes: `[✓]` selected, `[ ]` unselected (fixed 3 cells)
  - Status badges (paired with text): `●` synced/online/serving, `◐` syncing/in-flight, `▲` warning/lag/conflict/`pending_fs_ops`, `✗` error/offline/revoked, `○` idle/disabled
  - Rating: `★★★★☆ (4/5)` (or `[4/5]` on `Narrow`)
  - Transfer gauge: `[████████░░░░] 67%` with explicit MB readout
  - Terminal QR code: UTF-8 half-block (`▀`, `▄`, `█`, ` `) matrix with plaintext pairing URL + code beside/below it.

## Do's and Don'ts

### Do:
- **Do** keep `lomus-core` pure: all `ratatui`, `crossterm`, `rfd`, and terminal-lifecycle code stays in `lomus-cli`, communicating via TEA messages and request-ID-tagged async effects.
- **Do** track list/table selection by stable domain ID (`TrackId`, `PlaylistId`, `ConflictId`, `DeviceId`) so async sync completions keep cursor identity intact.
- **Do** use `GLOSSARY.md` terms verbatim across every UI label (**Device**, **Library Root**, **Playlist**, **Track**, **Playlist Membership**, **Catalog**, **Tombstone**, **Sync Conflict**).
- **Do** verify every view with `ratatui::backend::TestBackend` + simulated `crossterm` events **and** inspect at least one real PTY session across `Wide`/`Medium`/`Narrow`, `NO_COLOR`, grapheme truncation, and modal input isolation.

### Don't:
- **Don't** require Nerd Fonts, Sixel/Kitty/iTerm2 image protocols, or hardcoded dark-background RGB fills.
- **Don't** fire global shortcuts (`q`, `j`, `k`, `/`, `s`, `1`–`4`, `?`) while a `Filter` or `EditField` buffer is active.
- **Don't** block the render/event loop on audio hashing, `lofty`/`metaflac` writes, `rfd` file dialogs, or network I/O.
- **Don't** invent built-in playback controls, `.m3u8` export toggles, or placeholder metrics—Lomus v1 delegates listening strictly to Audacious and external OS players.
