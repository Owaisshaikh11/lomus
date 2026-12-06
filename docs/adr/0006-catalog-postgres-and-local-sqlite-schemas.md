# Catalog Postgres and Local SQLite Schemas

Lomus v1 models the hosted **Catalog** in **Neon Free Postgres** with surrogate `UUID` primary keys (`track_id`, `playlist_id`) backed by `UNIQUE (codec, stream_hash)` and case-insensitive `UNIQUE (LOWER(name))` domain constraints, a normalized `(track_id, field_name)` `track_tags` table for per-field Last-Write-Wins metadata, metadata-only `cover_art_blobs` (transferring image bytes via LAN P2P / R2 staging to stay well within Neon's 0.5 GB free tier), and an append-only `catalog_changelog` pruned behind `MIN(device_sync_state.last_pulled_seq)` with a 30-day floor. Each **Device**'s local embedded SQLite cache and `PRAGMA user_version` forward-only migrations live inside `lomus-core` so `lomus-cli` and the Android app share identical local indexing (`(file_size, mtime_ns)` skip-hash cache), `sync_outbox`, `pending_downloads`, and `.lomus/trash/` tracking.

## Considered Options

- **Composite `(codec, stream_hash)` primary keys everywhere**: Avoids surrogate UUIDs, but bloats foreign keys across `playlist_memberships`, `track_tags`, `blob_deliveries`, `sync_conflicts`, and `catalog_changelog`.
- **Wide typed columns on `tracks` for LWW metadata**: Avoids key-value lookups, but requires 30+ `*_edited_at` / `*_device_id` columns and schema migrations to add any new tag field.
- **Storing cover art `BYTEA` directly in Postgres**: Simplifies blob delivery for album art, but 200 KB–2 MB images across a personal library would rapidly exhaust Neon's 0.5 GB storage cap.
- **Separate SQLite schemas in `lomus-cli` and Android Kotlin**: Lets each client tailor local tables, but duplicates Local Scan caching, outbox serialization, and `.part` download state.

## Consequences

- Postgres migrations live in `migrations/postgres/` via `sqlx::migrate!()` with `.sqlx/` offline query cache checked into git, while SQLite migrations live in `migrations/sqlite/` inside `lomus-core`.
- Any **Device** offline longer than the 30-day changelog retention floor falls back to a clean full-snapshot **Catalog** bootstrap rather than incremental `catalog_seq` replay.
- `tracks.canonical_filename` and `playlists.name` enforce case-insensitive uniqueness in Postgres so Windows and Android filesystems never receive colliding names.
