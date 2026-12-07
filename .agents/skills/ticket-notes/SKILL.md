---
name: ticket-notes
description: Generate deep, diagram-rich Obsidian study notes in ~/Documents/Engineering-Vault after implementing a ticket. Use when asked to document a ticket, create study/learning notes for implemented work, or explain how a ticket's code, stack, and tooling work.
---

# Ticket Learning Notes

Produce thorough, ground-truth-verified Obsidian study notes from implemented tickets so the owner learns every language idiom, architecture choice, database mechanic, and CLI/tooling command—even when AI wrote the code.

## Vault Layout

All notes live in `~/Documents/Engineering-Vault/`:

```text
~/Documents/Engineering-Vault/
├── Home.md                       # Top-level cross-project index
├── concepts/                     # Shared deep-dive cards across all projects
│   └── <kebab-slug>.md
└── <project>/                    # e.g., lomus/
    ├── MOC.md                    # Project Map of Content (links every ticket)
    └── tickets/
        └── <nnnn>-<kebab-slug>.md
```

Because `~/Documents/Engineering-Vault/` sits outside a repo workspace, write files there explicitly via `read_file`, `write_file`, and `edit_file` (use file tools rather than shell `cat`/`head`/`ls` commands against the vault). When running after `/implement`, delegate this skill to a dedicated `self` subagent supplied with the ticket, commit range, and test verification summary.

## Process

### 1. Gather primary sources first
Never write from memory. Collect exact facts before drafting:
1. Read the originating ticket (`gh issue view <n> --json number,title,body,comments` or local spec) and relevant ADRs/`GLOSSARY.md`.
2. Pin the ticket's commit range (`git log --grep="#<n>" --oneline` or `<base>..HEAD`) and inspect `git diff <base>..<head> --stat` plus the full code diff (excluding lockfiles and generated caches like `.sqlx/`).
3. Read every new or modified source file, migration, and test file you plan to explain.
4. Read `<project>/MOC.md` and `Home.md` via `read_file` to inspect existing `[[wikilinks]]` and concept slugs before creating new concept cards.

### 2. Plan concept cards (lazy creation)
Identify 4–8 transferable concepts central to the ticket (language mechanics, DB internals, sync/distributed patterns, tooling).
- **Existing card**: link to `[[<slug>]]` and append a 1-line "Seen in" backlink under its Projects/Tickets section if helpful.
- **New card**: create `concepts/<kebab-slug>.md` with definition, mental model, diagram/table, minimal example, and pitfalls. Every `[[wikilink]]` inside a ticket note must resolve to a real `.md` file.

### 3. Write the ticket note (`<project>/tickets/<nnnn>-<kebab-slug>.md`)
Assume general programming familiarity (skip basic `if`/`for` syntax); explain language-specific mechanics, crate/library design, database internals, and commands from first principles.

Include these sections in order, formatted for Obsidian:

1. **YAML Frontmatter**: `type: ticket-note`, `project`, `ticket`, `title`, `commits`, `stack` (list), `concepts` (list), `created` (`YYYY-MM-DD`).
2. **1. The Big Picture**:
   - What problem this ticket solved and its acceptance criteria status.
   - End-to-end architecture and request/data flow as **Mermaid diagrams** (`flowchart`, `sequenceDiagram`, and `erDiagram` where schemas exist).
   - Architectural trade-offs (`> [!important]` callouts).
3. **2. Key Learnings**:
   - Concrete, transferable takeaways, non-obvious gotchas, and bugs caught during review/testing (`> [!tip]` and `> [!warning]` callouts).
4. **3. Code & Stack Deep Dive (File-by-File)**:
   - Walk every meaningful module, migration, and test file in the diff.
   - Annotate real snippets from the diff and unpack language idioms (ownership, traits, error propagation, async runtime, macros), schema constraints, and protocol invariants.
5. **4. Tools & Commands Reference**:
   - Every build, migration, container, DB inspection, and test command used, with a table breaking down flags and environment variables.
6. **5. Retention Check**:
   - 3–5 active-recall questions ("What breaks if...?", "Why does X happen before Y?") with collapsed Obsidian answer callouts (`> [!question]- Answer`).

### 4. Update indexes and verify
1. Create or update `<project>/MOC.md` and `Home.md` with the new ticket link, one-line summary, and concept links.
2. Verify every `[[wikilink]]` in the ticket note matches a file in `concepts/` or `<project>/`, and re-check that every cited file path, symbol name, SQL constraint, and command matches the actual repo and tool output.
