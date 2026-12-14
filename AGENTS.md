## Agent skills

### Issue tracker

Issues and specs live in GitHub Issues (`Owaisshaikh11/lomus`), managed via `gh`. See `docs/agents/issue-tracker.md`.

### Triage labels

Triage issues and map canonical roles to repo labels via `docs/agents/triage-labels.md`.

### Domain docs

Single-context layout (`GLOSSARY.md` and `docs/adr/` at the repo root). See `docs/agents/domain.md`.

### Repo layout

- `crates/lomus-core/src/`: `domain.rs`, `store/` (SQLite), `sync/` (`session`, `push`, `pull`, `library`, `fs_align`, `hygiene`, `reconcile`, `seed_reconcile`), `scanner/`, `hygiene.rs`, `remote.rs` (`CatalogRemote`), `p2p/`.
- `crates/lomus-server/src/`: `lib.rs`, `routes/` (`catalog/`, `blobs.rs`, `conflicts.rs`, `devices.rs`, `hygiene.rs`).
- `crates/lomus-cli/src/`: `lib.rs`, `credentials.rs`, `tui/` (`app.rs`, `state.rs`, `shell.rs`, `library.rs`, `batch.rs`, `help.rs`, `theme.rs`, `text.rs`).

### UI craft

Before designing, implementing, or polishing Desktop TUI or Android UI, read `docs/adr/0010-desktop-tui-and-android-ux.md` and follow its design-doc and craft-skill sequence.

### Local services

Local integration checks run rootless Podman services (`lomus-pg` on `5432`, `lomus-s3` RustFS on `9000`) configured via `.env.example` and auto-checked by `scripts/check.sh` (`SQLX_OFFLINE=true` is enabled by default via `.cargo/config.toml`, while `cargo sqlx prepare --check` still validates against live Postgres). Offline `lomus-core` scan/unit tests run sandboxed; `lomus-server`, `lomus-core --test integration p2p_server_and_discovery`, `git`, and `gh` require host loopback/Podman/git-lock access.

### Build & container hygiene

After local `podman build` / `docker build` checks, remove temporary test tags/containers and run `podman image prune -f` so dangling `<none>` multi-stage `planner`/`builder` images do not accumulate, while keeping `lomus-pg` and `lomus-s3` containers and their volumes intact. Prune stale `target/debug` / `target/release` artifacts when `target/` bloats (all regenerated on demand by Cargo).

### Learning notes

After `/implement` finishes `/code-review` fixes for a ticket, delegate `.agents/skills/ticket-notes/SKILL.md` to a dedicated `self` subagent (supplied with the ticket, commit range, and verified test summary) to write study notes in `~/Documents/Engineering-Vault/lomus/`.
