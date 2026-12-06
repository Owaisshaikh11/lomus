# Library Hygiene and Conflict Audit Workflows

Lomus v1 keeps library hygiene and **Sync Conflict** resolution non-blocking across all three **Devices** via fast **Catalog**-based duplicate detection, safe **Tombstone**-backed consolidation, tiered missing-tag audits, and synced **Sync Conflict** review with one-click revert.

1. **Duplicate Detection & Safe Consolidation**:
   - **Detection**: Surface both cross-format (e.g., `.flac` vs. `.mp3`/`.wav`) and same-format near-duplicates from the **Catalog** using normalized `(Title, Artist)` with duration within ±3 seconds, falling back to matching **Canonical Filename** stem when tags are missing. Display codec, bitrate/sample rate, file size, and **Playlist** count side-by-side.
   - **Consolidation**: A single **"Consolidate & Keep Selected"** action moves all **Playlist Memberships** from dropped **Track(s)** onto the kept **Track** (deduplicating if both were in the same **Playlist**), fills blank tags on the kept **Track** (preserving highest `Rating`, combined `Notes`, and earliest `Date Added` in the **Catalog**), and **Tombstones** the dropped **Track(s)** (moving files to `.lomus/trash/` for 30 days).
   - **False-Positive Dismissal**: Store synced `duplicate_ignores` pairs `(track_a_id, track_b_id)` in the **Catalog** so **"Not a Duplicate"** dismissals stay hidden across all **Devices**.
2. **Tiered Missing-Tag Audit**:
   - Flag **Tracks** missing `Title` or `Artist` as **Missing Core Tags**, and surface missing `Album`, `Genre`, `Year`, or `Cover Art` as **Incomplete Metadata**, without ever blocking sync.
3. **Initial Tag Divergences & Sync Conflict Audit**:
   - **Initial Divergence**: When pre-existing overlapping copies of the same `(codec, stream_hash)` have differing embedded tags on first scan/reconciliation, pick a deterministic non-blocking winner per field (non-empty value preferred, then newest `mtime_ns`) and log each differing field to `sync_conflicts` tagged as `initial_divergence`.
   - **Review & Revert**: Sync `sync_conflicts` in the **Catalog** across Desktop TUI and Android with **Accept Winner** (dismisses) and **Revert to Overwritten Value** (writes the losing value as a new LWW edit and marks resolved), pruning resolved entries after 30 days. Retain overwritten `Cover Art` blobs until their **Sync Conflict** is resolved or 30-day pruned.

## Considered Options

- **Full-library decoded PCM hashing for cross-format duplicates**: Accurate for identical masters, but CPU- and battery-prohibitive on Android and redundant when **Catalog** metadata + filename stem catches both cross-format and near-duplicate rips.
- **Hard `unlink` on duplicate cleanup**: Saves disk space immediately, but risks irreversible loss if the user picks the wrong **Track**; using **Tombstones** + 30-day `.lomus/trash/` keeps cleanup reversible.
- **Device-local conflict logs or immediate Cover Art GC**: Simpler storage, but prevents resolving conflicts from the phone-first Android app and breaks **Revert to Overwritten Value** on `Cover Art` collisions.

## Consequences

- **Catalog** Postgres and local SQLite schemas include `duplicate_ignores (track_a_id, track_b_id, created_at)` and `conflict_kind` (`lww_collision` | `initial_divergence`) + `resolved_at` on `sync_conflicts`.
- `Cover Art` garbage collection must check `sync_conflicts` references so losing image hashes remain available for revert until resolved or 30-day pruned.
