# Surface Brief: View 3 — Library Hygiene Hub

- **Target:** `lomus tui` View `3` (`Hygiene`) — #43
- **Mode:** `Operate`
- **Breakpoints:** `Wide` (`>=120`: list + side-by-side comparison/detail pane), `Medium` (`80–119`: list + bottom/modal comparison), `Narrow` (`<80`: single-pane list ↔ detail via `Enter`/`Esc`)

## Purpose & Job

Unify all library integrity workflows into one keyboard-first triage hub—**Sync Conflicts**, **Duplicates**, **Missing Tags**, and 30-day **Trash** recovery—so concurrent offline edits, near-duplicates, missing metadata, and accidental deletions are resolved quickly without blocking sync.

## Sub-Tabs & Surface Behavior

Sub-tabs sit in a `1row` inner register switched via `[` / `]` (or `Tab` when the sub-tab bar is focused—never `1`–`4`, which stay global):
`[Conflicts (N)]  [Duplicates (N)]  [Missing Tags (N)]  [Trash (N)]`

1. **Sub-Tab 1: Sync Conflicts (`lww_collision` & `initial_divergence`)**:
   - Left/top list: **Track** title / **Canonical Filename**, conflicting field (`title`, `rating`, `cover_art_hash`, etc.), kind badge (`[LWW]` | `[Initial]`), and timestamp.
   - Right/bottom diff pane: Side-by-side or stacked comparison of `Winning Value` (active **Catalog** value + origin **Device** + timestamp) vs. `Overwritten Value` (retained value + origin **Device**). For `cover_art_hash`, displays `[WxH · MIME · bytes]` for both winner and overwritten blobs.
   - Actions: `[a] Accept Winner` (dismisses) and `[r] Revert to Overwritten Value` (writes losing value as new LWW edit via `POST /conflicts/{id}/resolve` and marks resolved).
2. **Sub-Tab 2: Duplicates (Near-Duplicate Clusters)**:
   - Lists cross-format (`.flac` vs `.mp3`/`.wav`) and same-format clusters matched on normalized `(Title, Artist)` within ±3s or **Canonical Filename** stem.
   - Detail comparison columns: **Track** format/codec, sample rate / bit depth / bitrate, byte size, **Playlist** count + **Playlist Membership** list, and tag completeness summary.
   - Actions:
     - `[c] Consolidate & Keep Selected`: Opens confirmation modal naming the kept **Track**, listing **Playlist Memberships** merged from dropped **Tracks**, tag/rating/notes preservation summary, and confirming dropped **Tracks** move to `.lomus/trash/` as reversible 30-day **Tombstones** (default `[Cancel]`).
     - `[n] Not a Duplicate`: Persists synced `duplicate_ignores` pair `(track_a_id, track_b_id)` across all **Devices**.
3. **Sub-Tab 3: Missing Tags (Tiered Audit)**:
   - Grouped into two explicit collapsible/ordered tiers:
     1. `▲ MISSING CORE TAGS (N)` — `Title` or `Artist` blank.
     2. `○ INCOMPLETE METADATA (N)` — `Album`, `Genre`, `Year`, or `Cover Art` missing.
   - Selecting any **Track** and pressing `Enter` jumps directly to **View `1` (Library)** with that **Track** selected and its grouped **Track** editor open and focused on the first missing field.
4. **Sub-Tab 4: Trash (30-Day `.lomus/trash/` Recovery)**:
   - Reuses the exact shared `.lomus/trash/` state and widget from **View `4` (`Devices & Trash`)** so deletions from **Consolidate & Keep Selected** or **Library** are immediately inspectable, restorable (`Restore to Playlist(s)`), or purgeable (`Purge Now` with confirmation) in either view.
5. **Empty States**:
   - Zero items in a sub-tab render clear confirmation (`● No unresolved Sync Conflicts`, `● No near-duplicates detected`, `● All Tracks have core and extended tags`, `○ Trash is empty`).

## Direction contract

- **THESIS:** Bring **Sync Conflicts**, **Duplicates**, **Missing Tags**, and **Trash** under one `[` / `]` sub-tab hub that resolves differences side-by-side and jumps straight into View `1`'s grouped editor for tag fixes, refusing separate disconnected CLI-only cleanup flows.
- **OWN-WORLD:** Archival Liner Notes on `Color::Reset` canvas; `status-error` (`✗`) for unresolved conflicts, `status-warning` (`▲`) for Missing Core Tags, tabular codec/bitrate/size columns for duplicate clusters, and `┏━┓` active focus border.
- **STORY:** The owner clears a `Sync Conflict` with `a` or `r`, consolidates a duplicate `.mp3` into its `.flac` master while preserving every **Playlist Membership**, hits `Enter` on a Missing Core Tags **Track** to jump straight into View `1` to tag it, or restores an accidental **Tombstone**.
- **FIRST VIEWPORT:** `1row` sub-tab strip (`[Conflicts (2)]  [Duplicates (3)]  [Missing Tags (5)]  [Trash (1)]`); Below on Wide: Left `40%` issue queue list, Right `60%` side-by-side field diff / duplicate comparison / action panel.
- **FORM:** Sub-Tab Master-Detail Split with Direct Editor Jump (Position 1 for Hygiene triage). `seed: none (unavailable)`.
- **FINISH:** unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance
