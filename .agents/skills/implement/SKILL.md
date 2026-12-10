---
name: implement
description: "Implement a piece of work based on a spec or set of tickets."
disable-model-invocation: true
---

Implement the work described by the user in the spec or tickets.

If the user passes a ticket reference, fetch it from the issue tracker and state its title before starting. If the reference is ambiguous, ask.

Call the Skill tool with "tdd" where possible, at pre-agreed seams.

Run typechecking regularly, single test files regularly, and `cargo fmt` before running or delegating `./scripts/check.sh` at the end. Run `cargo sqlx prepare --workspace` after Postgres query edits.

When delegating test or check runs to a `self` subagent, reuse its `conversationId` via `send_message` across fix and re-test cycles.

Once done, commit your work to the current branch.

Then call the Skill tool with "code-review" to review the work. Commit any fixes on top.
