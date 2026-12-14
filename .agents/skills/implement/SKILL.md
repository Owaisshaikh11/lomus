---
name: implement
description: "Implement a piece of work based on a spec or set of tickets."
disable-model-invocation: true
---

Implement the work described by the user in the spec or tickets.

If the user passes a ticket reference, fetch it from the issue tracker and state its title before starting. If the reference is ambiguous, ask.

Locate exact signatures, state structs, and test-harness helpers with `rg`, or delegate broad codebase surveys to a `research` subagent.

Call the Skill tool with "tdd" where possible, at pre-agreed seams.

Run `cargo check`, affected test files, `./scripts/check.sh --pre-commit` (fmt, purity, clippy-allow, glossary terms), and `cargo clippy --workspace --all-targets -- -D warnings` as you go, before running or delegating the full `./scripts/check.sh` suite at the end. Run `cargo sqlx prepare --workspace` after Postgres query edits.

When delegating test or check runs to a `self` subagent, reuse its `conversationId` via `send_message` across fix and re-test cycles.

Before committing, check off every ticket acceptance criterion and verify tests exercise the specified backend (e.g. `lomus-server` when required).

Once done, commit your work to the current branch.

Then call the Skill tool with "code-review" to review the work. Commit any fixes on top.
