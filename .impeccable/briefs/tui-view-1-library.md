# Surface Brief: View 1 — Library Browser, Batch Editor & Track Inspector

- **Target:** `lomus tui` View `1` (`Library`, default landing view) — #39, #40
- **Mode:** `Operate`
- **Breakpoints:** Inherits `Wide` (3-pane), `Medium` (2-pane + modal Inspector/Batch), and `Narrow` (single-pane + `Tab`) from [DESIGN.md](../../DESIGN.md)

## Scope & Job

Curate 1,000–5,000 **Tracks** across physical **Playlists** and a deduplicated virtual `"All Tracks"` view: live `/` filtering, `Space` multi-select batch editing, grouped **Track** metadata/`Rating`/`Notes`/`Cover Art` editing, safe **Tombstone** deletion, and Audacious / OS file-manager handoffs.

## Panes, Actions & States

1. **Left Pane — Playlists**:
   - Pinned `◆ All Tracks (N)` (deduplicated by `(codec, stream_hash)`) above alphabetical physical **Playlists** (`Name (count)`).
   - `j`/`k` navigate, `Enter` or `l` focuses **Tracks**, `n` creates a **Playlist** (`EditField`), `r` renames selected **Playlist** (live 64-byte NFC sanitization preview), `d` opens a **Tombstone** confirmation modal (`[Cancel]` default, noting whether **Tracks** remain in other **Playlists** or move to `.lomus/trash/`).
2. **Middle Pane — Track List, `/` Filter & Batch Bar**:
   - Inline `/` filter bar (`Filter` mode isolates all printable keys; `Enter` keeps filter, `Esc` clears).
   - Deduplicated **Track** rows with `[✓]`/`[ ]` multi-select (`Space`), `▸` cursor, `Title — Artist` (or middle-ellipsized **Canonical Filename** when tags blank), `[Playlist]` membership pills, format/rate, `★ Rating`, and duration (progressively simplified on `Medium`/`Narrow`).
   - When `>= 1` **Tracks** are `Space`-selected, renders a 1-row workspace **Batch Bar** at the bottom of the Tracks pane: `[✓] N selected · [b] batch edit · [d] trash · [Esc] clear`.
   - `Enter` or `e` opens/focuses the Inspector (or Batch Editor on `b`); `o` launches Audacious / OS default player; `f` opens **Show in Folder**; `d` confirms moving the **Track** (or selected **Tracks**) to 30-day `.lomus/trash/` (**Tombstone**).
3. **Right Pane / Modal — Grouped Track Inspector & Morphing Batch Editor**:
   - **Single-Track Mode (`0` or `1` `Space`-selected, showing cursor Track)**:
     1. `PLAYLIST MEMBERSHIPS`: `[✓]`/`[ ]` checklist toggling physical **Playlists**.
     2. `CATALOG FIELDS`: `Rating` (`1`–`5` stars or `0` to clear), `Notes`, read-only `Date Added`.
     3. `EMBEDDED TAGS`: `Title`, `Artist`, `Album`, `Genre`, `Year`, **Canonical Filename** (with cross-OS 180-byte NFC sanitization & case-collision notice).
     4. `COVER ART & HANDOFFS`: `Cover Art` strictly as `[WxH · MIME · bytes]` (or `[No Cover Art]`), `[Replace Cover Art]` (`rfd` `xdg-portal` off the render thread), `[Open in External Player]`, `[Show in Folder]`.
   - **Morphing Batch Mode**: On `Wide`, selecting `>= 2` **Tracks** with `Space` automatically morphs the 3rd pane into `BATCH EDIT (N TRACKS)` (on `Medium`/`Narrow`, `b` opens the Batch modal) for bulk **Playlist Membership** add/remove and shared `Artist`/`Album`/`Genre`/`Year`/`Rating` updates with `[Apply to N Tracks]`.
4. **Empty / Loading / Error States**:
   - *Empty*: `"No Tracks indexed under <Library Root> — press s to Sync or 4 for Seed Reconcile."` (or `"No Tracks match '<query>' — Esc to clear"`).
   - *Loading*: Non-blocking `◐ Scanning Library Root…` / `◐ Writing tags…` indicator in pane title; cursor and navigation stay responsive.
   - *Error & Lock Deferral*: Tag write / rename sharing violation queues `pending_fs_ops` and posts a non-blocking notice (`▲ File locked by player — queued in pending_fs_ops`); `rfd` picker unsupported/cancelled or invalid image format/OS launcher failure surfaces an inline recoverable message in the Inspector footer without crashing or losing unsaved fields.

## Direction contract

- **THESIS:** Preserve a stable 3-pane liner-notes workbench where `Space` multi-select smoothly morphs the 3rd pane into a Batch Editor instead of popping extra modals or hiding **Playlist Memberships** behind drill-down screens.
- **OWN-WORLD:** Braun Nocturne (`DESIGN.md` tokens, heavy cobalt active border vs. rounded quiet panes, cyan `[Playlist]` pills, `[✓]`/`[ ]` checkboxes, extension-preserving middle-ellipsized **Canonical Filenames**, `───` group dividers).
- **STORY:** The owner picks `"All Tracks"` or a **Playlist**, filters instantaneously with `/`, checks Tracks with `Space` to batch-update **Playlists** or shared tags, inspects `Cover Art` specs, edits metadata safely, or hands a **Track** to Audacious with `o`.
- **FIRST VIEWPORT:** Left: `◆ All Tracks` + **Playlists**; Center: `/` filter line + **Track** table with `[✓]`/`[ ]`, `▸`, `[Playlist]` pills, and workspace Batch Bar when selected; Right: grouped Inspector (`PLAYLIST MEMBERSHIPS`, `CATALOG FIELDS`, `EMBEDDED TAGS`, `COVER ART & HANDOFFS`).
- **FORM:** Persistent 3-Pane Workbench with Morphing Batch Inspector (Position 1 for Library curation). `seed: none (unavailable)`.
- **FINISH:** unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance (no raster assets in Desktop TUI)
