> **Website (`web/`):** For `web/`, launch sessions from `cwd=web/`, read `web/AGENTS.md`, and ignore root `DESIGN.md`.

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

### Code boundaries

- **File size**: Keep source files under ~600–800 lines; when adding a feature would push a file past ~800 lines, split out a cohesive submodule or directory module (`mod.rs` + `render.rs`) in the same PR.
- **Core facades**: Multi-step sync/store/remote policies and preconditions belong on `SyncSession`, `LocalStore`, or `CatalogRemote` — never reimplement or fork them in `lomus-cli` or `lomus-server`.
- **TUI workflows**: Each TUI workflow (`onboarding/`, `library/`, `sync_coordinator`) owns its own state, key handling, and rendering; `tui/app.rs` is only a thin root router + effect dispatcher, with internal state sealed from tests behind a shared test driver.
- **Refactor notes**: When `ticket-notes` documents a refactor ticket, write notes under `~/Documents/Engineering-Vault/lomus/refactors/`.

### Local services

Local integration checks run rootless Podman services (`lomus-pg` on `5432`, `lomus-s3` RustFS on `9000`) configured via `.env.example` and auto-checked by `scripts/check.sh` (`SQLX_OFFLINE=true` is enabled by default via `.cargo/config.toml`, while `cargo sqlx prepare --check` still validates against live Postgres). Offline `lomus-core` scan/unit tests run sandboxed; `lomus-server`, `lomus-core --test integration p2p_server_and_discovery`, `git`, and `gh` require host loopback/Podman/git-lock access.

### Task runner

Prefer `just` recipes (`just check`, `just pre-commit`, `just test-core`, `just test-tui`, `just doctor`, `just services-up`) over ad-hoc `cargo` commands, while keeping `./scripts/check.sh` as the underlying gate. For local manual testing, use the isolated `.lomus-dev/<device>/` sandbox (`just server`, `just tui [device]`, `just cli ...`, `just cli-on <device> ...`, `just dev-seed [device]`, `just dev-reset [device]`) so real `~/.local/share/lomus` and `~/Music` are never touched.

### Build & container hygiene

After local `podman build` / `docker build` checks, remove temporary test tags/containers and run `podman image prune -f` so dangling `<none>` multi-stage `planner`/`builder` images do not accumulate, while keeping `lomus-pg` and `lomus-s3` containers and their volumes intact. Prune stale `target/debug` / `target/release` artifacts when `target/` bloats (all regenerated on demand by Cargo).

### Learning notes

After `/implement` finishes `/code-review` fixes for a ticket, delegate `.agents/skills/ticket-notes/SKILL.md` to a dedicated `self` subagent (supplied with the ticket, commit range, and verified test summary) to write study notes in `~/Documents/Engineering-Vault/lomus/`.
