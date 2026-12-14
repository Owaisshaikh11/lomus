# Lomus Coding Standards

Judgement-based review rules for `lomus-core`, `lomus-server`, and `lomus-cli` (applied by `/code-review` alongside the repo ADRs and `GLOSSARY.md`).

Mechanical checks (formatting, `clippy -- -D warnings`, `allow(clippy::...)` bans, `lomus-core` banned-dependency purity, `GLOSSARY.md` banned-term scans, `.sqlx/` freshness, and tests) are enforced directly by `scripts/check.sh` and `.githooks/` (activate locally with `git config core.hooksPath .githooks`).

## 1. Domain Vocabulary & Boundaries

- **Use `GLOSSARY.md` terms in types, SQL, API errors, and tests**: **Device**, **Library Root**, **Playlist**, **Track**, **Playlist Membership**, **Catalog**, **Tombstone**, **Sync Conflict** (avoid `client` when referring to a **Device**).
- **Keep `lomus-core` pure**: Put OS credential storage, file pickers, terminal UI, and control-plane server code behind edge traits/crates rather than leaking OS or UI concerns into core domain logic; embedded LAN P2P HTTP serving in `lomus-core` uses `hyper` + `tokio-rustls` directly, keeping `axum` in `lomus-server`.
- **Share wire DTOs**: Request/response and **Catalog** entity types shared between `lomus-core` and `lomus-server` live in `lomus-core` so schema drift fails at compile time.

## 2. Sync, Database & Transaction Invariants

- **Pull before local scan**: Sync sessions enforce a two-branch ordering invariant:
  1. Detect and scan already-indexed `<Library Root>` files whose `mtime_ns`/size drifted *before* materializing pulled deltas, so unscanned offline tag edits are not overwritten.
  2. Pull **Catalog** deltas before scanning *new/unindexed* files, so existing Catalog identities match instead of generating conflicting `base_version = 0` creates.
- **Retire only `applied` outbox items**: After `POST /catalog/mutations`, delete only `sync_outbox` rows matched in `response.applied`—never the entire pre-request snapshot—so a cached idempotency replay never drops items scanned mid-flight.
- **Cancel unpushed (`version == 0`) outbox rows instead of tombstoning**: Every `tombstone_or_cancel_*` handler (`Track`, `Playlist`, `PlaylistMembership`) must require `base_version > 0` before queuing `MutationOp::Tombstone`; when `version == 0`, delete the local row and remove its `sync_outbox` entry so `lomus-server` never receives a tombstone for an uncreated entity.
- **Authoritative changelog payloads**: On `POST /catalog/mutations`, build `catalog_changelog.payload` from Postgres `RETURNING` columns rather than echoing raw incoming **Device** JSON.
- **Snapshot-consistent delta reads & conservative cursor**: Wrap multi-query `GET /catalog/deltas` reads (`MAX(seq)` + `WHERE seq > $1`) in `REPEATABLE READ`, and advance `device_sync_state.last_pulled_seq` only up to `since_seq` (sequences the **Device** already committed).
- **SQLite `BEGIN IMMEDIATE` migrations**: Set `WAL`, `foreign_keys = ON`, and `busy_timeout` on open, then read `PRAGMA user_version` *inside* `BEGIN IMMEDIATE` before applying migrations.

## 3. Secrets & Error Handling

- **Atomic `0o600` secret creation**: Create local credential/key files with `0o600` mode at open time (`OpenOptionsExt::mode(0o600)` + temp-file rename), never `fs::write` followed by `set_permissions`.
- **Typed library errors, contextual CLI errors**: Use `thiserror` enums in `lomus-core` and `lomus-server` (mapping SQLSTATE `23505` constraints to structured `409` codes), and `anyhow` in `lomus-cli`.
- **Surface deferred filesystem-lock warnings (`ADR 0007 §4`)**: Forward `ctx.warnings` from `lomus-core` mutations (`rename_playlist`, `tombstone_*`, `batch_update_*`) and keep `pending_fs_ops` warnings visible in CLI/TUI rather than dropping them or hiding them behind generic success notices.
