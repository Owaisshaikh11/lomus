## Agent skills

### Issue tracker

Issues and specs live in GitHub Issues (`Owaisshaikh11/lomus`), managed via `gh`. See `docs/agents/issue-tracker.md`.

### Triage labels

Default five-role triage vocabulary (`needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`). See `docs/agents/triage-labels.md`.

### Domain docs

Single-context layout (`GLOSSARY.md` and `docs/adr/` at the repo root). See `docs/agents/domain.md`.

### UI craft

Before implementing Desktop TUI (`ratatui`) or Android (`Compose`) UI, establish `PRODUCT.md` and `DESIGN.md` with `impeccable` (`init`/`shape`), follow `tui-design`/`ratatui-tui` or `mobile-android-design`/`edge-to-edge`/`android-jetpack-compose`, and run `impeccable` `critique`, `audit`, `harden`, and `polish` before finishing. See `docs/adr/0010-desktop-tui-and-android-ux.md`.

### Local Postgres

Local dev and integration tests run Postgres 17 in rootless Podman (`lomus-pg` container on `127.0.0.1:5432`), not Docker. Default `DATABASE_URL`: `postgres://postgres:postgres@127.0.0.1:5432/lomus_dev` (use `SQLX_OFFLINE=true` for offline `lomus-core` checks).

### Learning notes

After `/implement` finishes `/code-review` fixes for a ticket, delegate `.agents/skills/ticket-notes/SKILL.md` to a dedicated `self` subagent (supplied with the ticket, commit range, and verified test summary) to write study notes in `~/Documents/Engineering-Vault/lomus/`.
