# Surface Brief: View 1 — Library Browser, Batch Editor & Track Inspector

- **Target:** `lomus tui` View `1` (`Library`) — default landing view on Desktop TUI (#39, #40)
- **Mode:** `Operate`
- **Breakpoints:** `Wide` (`>=120`: 3 panes), `Medium` (`80–119`: 2 panes + modal Inspector/Batch), `Narrow` (`<80`: single pane + `Tab` switcher)

## Purpose & Job

Enable rapid keyboard-driven curation of 1,000–5,000 **Tracks** across physical **Playlists** and a deduplicated virtual `"All Tracks"` view: filtering, `Space` multi-select batch editing of **Playlist Memberships** and shared tags, single-**Track** inspection/editing, `Cover Art` metadata replacement (`rfd` `xdg-portal`), and external handoffs (Audacious / OS player & Show in Folder).

## Layout, Interaction & States

1. **Left Pane — Playlists (`Wide` 22% min 24 cols; `Medium` 28% min 22 cols; `Narrow` tab 1)**:
   - Pinned row `0`: `◆ All Tracks (N)` (virtual deduplicated view by `(codec, stream_hash)`).
   - Divider `───`, followed by alphabetical physical **Playlists** (`PlaylistName (count)`), end-ellipsized on grapheme-width boundaries.
   - Actions (`Normal` mode while left pane focused): `j`/`k` browse, `Enter` or `l` focuses **Tracks** pane, `n` opens inline **New Playlist** input, `r` renames selected **Playlist** (live cross-OS 64-byte NFC sanitization preview).
2. **Middle Pane — Track List & Filter (`Wide` 43%; `Medium` 72%; `Narrow` tab 2)**:
   - Top `1row` inline search bar (shown when `/` active or query non-empty): `/ <query>_` (`Filter` mode isolates all printable keys; `Enter` keeps filter & returns to `Normal`; `Esc` clears filter).
   - Virtualized **Track** table columns:
     - `Wide`: `[✓]`/`[ ]` (3c) + `▸` (1c) + `Title — Artist` (or middle-ellipsized **Canonical Filename** when tags blank) + `[Playlist]` membership pills + `Codec/Spec` (`FLAC 24/96`) + `★ Rating` + `Duration`.
     - `Medium`: Checkbox + pointer + `Title — Artist` / **Canonical Filename** + `[Playlist]` count/pills + `Codec`.
     - `Narrow`: Checkbox + pointer + **Canonical Filename** (middle-ellipsized preserving `.ext`) or `Title` + `Codec`.
   - Actions: `Space` toggles **Track** selection (`KeyEventKind::Press` only), `a` selects/clears all visible filtered **Tracks** (`Ctrl+A` / `V` optional), `Enter` or `l` opens/focuses Inspector (or Batch Editor when `>=2` selected), `o` opens selected **Track** in Audacious / OS player, `f` reveals file in OS file manager (`Show in Folder`).
3. **Right Pane — Grouped Track Inspector / Morphing Batch Editor (`Wide` 35% min 36 cols; `Medium` centered `ModalOverlay`; `Narrow` tab 3)**:
   - **Single-Track Mode (`0` or `1` selected, showing cursor Track)**:
     - Four divided sections (`───` headers):
       1. `PLAYLIST MEMBERSHIPS`: `[✓]`/`[ ]` checklist of all physical **Playlists** (`Space` or `Enter` toggles membership cleanly via `lomus-core`).
       2. `CATALOG FIELDS`: `Rating` (`1`–`5` stars or `0` to clear), `Notes` (editable text), `Date Added` (read-only timestamp).
       3. `EMBEDDED TAGS`: `Title`, `Artist`, `Album`, `Genre`, `Year`, `Canonical Filename` (middle-ellipsized when resting; full editable buffer with live 180-byte NFC sanitization preview & case-collision notice). Saving triggers atomic `.lomus/tmp/` write + stream-hash verification; on player sharing violation, `lomus-core` queues `pending_fs_ops` and shows a non-blocking strip notice.
       4. `COVER ART & HANDOFFS`: Renders `Cover Art` strictly as `[1200×1200 · image/jpeg · 412 KB]` (or `[No Cover Art]`), plus `[Replace Cover Art]` (launches `rfd` `xdg-portal` off the render thread), `[Open in External Player]`, and `[Show in Folder]`.
   - **Morphing Batch Mode (`>= 2` Tracks `Space`-selected)**:
     - At `Wide`, the right pane automatically morphs into `BATCH EDIT (N TRACKS)` (preserving 3-pane stability; on `Medium`/`Narrow`, `b` or `Enter` opens the Batch modal).
     - Allows bulk **Playlist Membership** add/remove (`[+]`/`[-]`/`[mixed]`) and shared tag overrides (`Artist`, `Album`, `Genre`, `Year`, `Rating`) with explicit `[Apply to N Tracks]` and `[Clear Selection (Esc)]`.
4. **Empty / Loading / Error States**:
   - Empty library: `"No Tracks indexed under <Library Root> — run Sync (s) or Seed Reconcile (4)."`
   - Empty filter result: `"No Tracks match '<query>' — press Esc to clear filter."`
   - Loading scan: Non-blocking `◐ Scanning Library Root…` in pane title; list remains navigable.

## Direction contract

- **THESIS:** Keep a stable 3-pane liner-notes workbench (`Playlists | Tracks | Inspector`) where `Space` multi-selection smoothly morphs the 3rd pane into a Batch Editor instead of popping disruptive modals or hiding **Playlist Memberships** behind extra screens.
- **OWN-WORLD:** Rounded quiet borders (`╭─╮`) on resting panes, single `accent-amber` heavy border (`┏━┓`) on the focused pane, `info-cyan` `[Playlist]` membership pills, `[✓]`/`[ ]` checkboxes, middle-ellipsized **Canonical Filenames**, and `───` grouped metadata dividers without image protocols.
- **STORY:** The owner scans a **Playlist** or `"All Tracks"`, narrows 3,000 **Tracks** instantaneously with `/`, checks several with `Space` to move them across **Playlists** or fix a shared `Album` in the morphed Batch pane, inspects `Cover Art` dimensions/bytes, or hands a **Track** straight to Audacious with `o`.
- **FIRST VIEWPORT:** Left `22%`: `◆ All Tracks` + **Playlists**; Center `43%`: `/` filter line + deduplicated **Track** table with `[✓]`/`[ ]`, `▸` cursor, and `[Playlist]` pills; Right `35%`: grouped **Track** Inspector (`PLAYLIST MEMBERSHIPS`, `CATALOG FIELDS`, `EMBEDDED TAGS`, `COVER ART & HANDOFFS`).
- **FORM:** Persistent 3-Pane Miller/Workbench Split with Morphing Inspector (Position 1 for Library curation). `seed: none (unavailable)`.
- **FINISH:** unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance
