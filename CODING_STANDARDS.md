# Lomus Coding Standards

Concise review rules for `lomus-core`, `lomus-server`, and `lomus-cli` (applied by `/code-review` alongside the repo ADRs and `GLOSSARY.md`). Mechanical formatting and lints belong to `cargo clippy -- -D warnings`, not here.

## 1. Domain Vocabulary & Boundaries

- **Use `GLOSSARY.md` terms everywhere** (types, SQL, API error messages, tests): **Device**, **Library Root**, **Playlist**, **Track**, **Playlist Membership**, **Catalog**, **Tombstone**, **Sync Conflict** (avoid `client`, `song`, `soft delete`).
- **Keep `lomus-core` pure**: Put OS credential storage, file pickers, terminal UI, and server code behind edge traits/crates—never add `axum`, `sqlx`, `ratatui`, `rfd`, or `keyring` to `lomus-core`.
- **Share wire DTOs**: Request/response and **Catalog** entity types shared between `lomus-core` and `lomus-server` live in `lomus-core` so schema drift fails at compile time.

## 2. Sync, Database & Transaction Invariants

- **Pull before local scan**: Sync sessions must pull **Catalog** deltas before scanning `<Library Root>` so existing local files match Catalog identities instead of generating conflicting `base_version = 0` creates.
- **Retire only `applied` outbox items**: After `POST /catalog/mutations`, delete only `sync_outbox` rows matched in `response.applied`—never the entire pre-request snapshot—so a cached idempotency replay never drops items scanned mid-flight.
- **Authoritative changelog payloads**: On `POST /catalog/mutations`, build `catalog_changelog.payload` from Postgres `RETURNING` columns rather than echoing raw incoming **Device** JSON.
- **Snapshot-consistent delta reads & conservative cursor**: Wrap multi-query `GET /catalog/deltas` reads (`MAX(seq)` + `WHERE seq > $1`) in `REPEATABLE READ`, and advance `device_sync_state.last_pulled_seq` only up to `since_seq` (sequences the **Device** already committed).
- **SQLite `BEGIN IMMEDIATE` migrations**: Set `WAL`, `foreign_keys = ON`, and `busy_timeout` on open, then read `PRAGMA user_version` *inside* `BEGIN IMMEDIATE` before applying migrations.
- **Keep `.sqlx/` offline cache current**: Regenerate `.sqlx/` (`cargo sqlx prepare --workspace -- --all-targets`) whenever `sqlx::query!` queries change.

## 3. Secrets & Error Handling

- **Atomic `0o600` secret creation**: Create local credential/key files with `0o600` mode at open time (`OpenOptionsExt::mode(0o600)` + temp-file rename), never `fs::write` followed by `set_permissions`.
- **Typed library errors, contextual CLI errors**: Use `thiserror` enums in `lomus-core` and `lomus-server` (mapping SQLSTATE `23505` constraints to structured `409` codes), and `anyhow` in `lomus-cli`.
