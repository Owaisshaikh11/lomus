# Surface Brief: View 3 — Library Hygiene Hub

- **Target:** `lomus tui` View `3` (`Hygiene`) — #43
- **Mode:** `Operate`
- **Breakpoints:** Inherits `Wide` (master-detail split), `Medium` (list + detail/modal), and `Narrow` (single-pane list ↔ detail via `Enter`/`Esc`, panes cycled via `Tab`) from [DESIGN.md](../../DESIGN.md)

## Scope & Job

Unify **Sync Conflicts**, **Duplicates**, **Missing Tags**, and 30-day **Trash** recovery under one `[` / `]` sub-tab hub so metadata collisions, near-duplicates, blank tags, and accidental deletions are triaged without leaving the TUI or stalling sync.

## Sub-Tabs, Actions & States

Sub-tabs in the top `1row` inner strip switch via `[` / `]` (keeping `1`–`4` global and `Tab`/`BackTab` for list ↔ detail pane focus):
`[Conflicts (N)]  [Duplicates (N)]  [Missing Tags (N)]  [Trash (N)]`

1. **Conflicts (`lww_collision` & `initial_divergence`)**:
   - Queue lists **Track** / **Canonical Filename**, field name, kind (`[LWW]` | `[Initial]`), and timestamp.
   - Detail pane compares `Winning Value` (**Catalog** active value + origin **Device** + time) against `Overwritten Value` (rendering `cover_art_hash` as `[WxH · MIME · bytes]` for both sides).
   - `[a] Accept Winner` and `[r] Revert to Overwritten Value` call `POST /conflicts/{id}/resolve`.
2. **Duplicates (Near-Duplicate Clusters)**:
   - Clusters matched on normalized `(Title, Artist)` within ±3s or **Canonical Filename** stem show side-by-side codec, sample rate/bit depth/bitrate, byte size, **Playlist** count, and tag completeness.
   - `[c] Consolidate & Keep Selected` opens confirmation (default `[Cancel]`) summarizing **Playlist Membership** merge, metadata fill, and **Tombstone** move of dropped **Tracks** to `.lomus/trash/`.
   - `[n] Not a Duplicate` saves synced `duplicate_ignores` across **Devices**.
3. **Missing Tags (Tiered Audit)**:
   - Ordered into **Missing Core Tags** (`Title` or `Artist` blank) above **Incomplete Metadata** (`Album`, `Genre`, `Year`, or `Cover Art` missing).
   - Pressing `Enter` on a **Track** jumps directly to **View `1` (Library)** focused on that **Track** with its grouped editor open on the first missing field.
4. **Trash (30-Day `.lomus/trash/` Recovery)**:
   - Shares the exact Trash component and state owned with View `4` (**Restore to Playlist(s)** / **Purge Now** with confirmation).
5. **Empty / Loading / Error States**:
   - *Empty*: Explicit clean confirmation per sub-tab (`● No unresolved Sync Conflicts`, `● No near-duplicates detected`, `● All Tracks have core and extended metadata`, `○ .lomus/trash/ is empty`).
   - *Loading*: Non-blocking `◐ Loading Hygiene queue…` / `◐ Resolving…` indicator in sub-tab header without locking `[` / `]` switching.
   - *Error*: Inline recoverable banner when `POST /conflicts/{id}/resolve`, duplicate consolidation, `duplicate_ignores` write, or Trash filesystem action fails (preserving item selection and surfacing `pending_fs_ops` deferral when player-locked).

## Direction contract

- **THESIS:** Unify **Sync Conflicts**, **Duplicates**, **Missing Tags**, and **Trash** behind `[` / `]` sub-tabs with side-by-side diffs and direct View `1` editor jumps instead of scattering cleanup across separate tools.
- **OWN-WORLD:** Archival Liner Notes (`DESIGN.md` tokens, `status-error`/`status-warning`/`status-synced` glyphs, tabular codec/bitrate/size comparisons, heavy focus border).
- **STORY:** The owner reviews a **Sync Conflict** and accepts or reverts it, consolidates a duplicate `.mp3` into its `.flac` master safely, hits `Enter` on a Missing Core Tags **Track** to tag it immediately in View `1`, or recovers a **Tombstone** from Trash.
- **FIRST VIEWPORT:** Inner `1row` sub-tab strip (`[Conflicts (N)]  [Duplicates (N)]  [Missing Tags (N)]  [Trash (N)]`); below on `Wide`: `40%` issue queue left, `60%` side-by-side diff / duplicate comparison / action detail right.
- **FORM:** Sub-Tab Master-Detail Split with Direct Editor Jump (Position 1 for Hygiene triage). `seed: none (unavailable)`.
- **FINISH:** unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance (no raster assets in Desktop TUI)
