# Sync State Machine, Conflict Resolution, and Tombstone Mechanics

Lomus v1 uses a **monotonic server-sequence delta protocol** (`catalog_seq`) in the hosted **Catalog** paired with **non-blocking field-level conflict resolution**, **edit-wins-over-delete**, **decoupled blob staging**, and **ack-gated tombstones with 30-day local trash**.

Each **Device** executes a deterministic trigger-first sync session in five phases:
1. **Local Scan**: Walk `<Library Root>` against the local SQLite index to enqueue new **Tracks**, external tag edits, and local deletions into a durable `sync_outbox`.
2. **Pull Catalog Deltas**: Fetch all **Catalog** mutations with `seq > last_pulled_seq` and advance `last_pulled_seq` atomically in local SQLite.
3. **Merge & Conflict Resolution**:
   - **Disjoint fields**: Merge at per-field granularity (e.g., `Genre` on **Device A** + `Rating` on **Device B** both survive).
   - **Same-field collision**: Resolve non-blockingly via **per-field Last-Write-Wins** using clock-skew-clamped client `edited_at` with a deterministic `device_id` tie-breaker, recording the overwritten value in a visible **Sync Conflict** log. **Cover Art** is content-addressed by image SHA-256 hash; **Canonical Filename** is a standard LWW field that renames files across all **Playlists**.
   - **Edit/Add vs. Delete**: Concurrent unseen edits or **Playlist Membership** additions **win over deletes**, resurrecting the **Track** or **Playlist Membership** and logging a notice.
4. **Push Local Outbox**: Submit queued mutations with client-generated `idempotency_key`s and entity `base_version`s for optimistic concurrency.
5. **Blob Transfer & Ack**: Publish **Catalog** intent immediately with blob state (`pending`, `lan_only`, `staged_r2`, `delivered`). Download pending audio blobs to `.lomus/tmp/<hash>.part` with HTTP `Range` resume, verify the audio-stream hash, atomically move into **Playlist** folders, and record per-**Device** receipt.

**Tombstones & Cleanup**:
- Removing a non-last **Playlist Membership** deletes only that **Playlist**'s file.
- Removing a **Track**'s last **Playlist Membership** creates a **Catalog** **Tombstone** and moves each **Device**'s local audio file into `<Library Root>/.lomus/trash/` (ignored by Audacious/PowerAmp) for 30 days before local purge.
- **Catalog** **Tombstones** are retained until all 3 **Devices** have `last_pulled_seq >= tombstone_seq` (with a 30-day minimum floor).
- **Cloudflare R2 Free** blobs are deleted immediately once all 3 **Devices** acknowledge receipt (or on **Tombstone**), backed by a TTL/LRU eviction safety net near the 10 GB cap (re-staging from any holding **Device** if needed).

## Considered Options

- **Timestamp-based delta polling (`updated_at`)**: Simpler to query without a changelog, but vulnerable to clock skew across 3 **Devices** and missed/reordered deletes.
- **Delete-wins-over-edit**: Prevents deleted **Tracks** from reappearing, but risks silently discarding offline tag edits or **Playlist** additions.
- **Interactive blocking conflict prompts**: Guarantees manual choice on every same-field collision, but stalls trigger-first mobile/desktop sync sessions mid-transfer.
- **Immediate permanent `unlink` on Tombstone**: Saves disk space, but risks irreversible data loss if a **Track** is accidentally deleted on one **Device** and synced.

## Consequences

- Both **Catalog** (Neon Postgres) and local **Device** (SQLite) schemas must maintain an append-only `catalog_seq` changelog, `idempotency_keys`, per-field `edited_at`/`device_id` metadata, and a `sync_conflicts` audit table.
- Interrupted transfers never corrupt **Playlist** directories or re-pull **Catalog** deltas; re-running sync resumes `.part` downloads at the last byte offset.
