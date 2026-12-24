# Web Design & Motion Skills Overlap and Monorepo Harness Scoping

> **Ticket:** [#148](https://github.com/Owaisshaikh11/lomus/issues/148) (under map [#144](https://github.com/Owaisshaikh11/lomus/issues/144))  
> **Research Date:** December 24, 2026  
> **Scope:** Primary-source audit of the six candidate web design/motion skill repositories against the already-installed `impeccable` v4.13.14 skill, an overlap & conflict matrix, a phase-by-phase curated non-redundant skill set for `lomus/web`, and monorepo scoping mechanics across Claude Code, OpenAI Codex, Cursor, and Antigravity CLI.

---

## 1. Executive Summary

- **Keep `impeccable` v4.13.14 as the design-system spine** (`init`, `shape`, `new-work`, `document`, `audit`, `polish`, and `motion-capture` + `impeccable-motion-reviewer`). Do **not** install full suites from every repository: installing overlapping motion and review skills produces contradictory curves (`cubic-bezier(0.16,1,0.3,1)` vs `(0.23,1,0.32,1)` vs `(0.2,0,0,1)` vs `(0.22,1,0.36,1)`), contradictory spring bounce rules (`0` always vs `0.1–0.3` vs overshoot), conflicting `will-change` and blur policies, and triple-redundant audit passes.
- **Recommended minimal additions (installed scoped to `web/`, pinned in `web/skills-lock.json`):**
  1. `emilkowalski/skills`: **`choreograph`** (group sequencing/stillness) and **`remove-animations`** (restraint pass) — plus optional **`animate`** *only* if you prefer Emil's stricter CSS/Motion decision gate over `impeccable`'s `animate.md` (if installed, override curves via `web/DESIGN.md`).
  2. `jakubkrehel/skills`: **`better-typography`**, **`better-colors`**, and **`better-ui`** for exact CSS/token micro-craft; optionally **`interface-review`** for diff-scoped PR audits.
  3. `greensock/gsap-skills`: **`gsap-core`**, **`gsap-timeline`**, **`gsap-scrolltrigger`**, and **`gsap-performance`** **only if** the locked motion prototype selects GSAP (otherwise skip completely).
  4. `vercel-labs/agent-skills`: **`web-design-guidelines`** as a fast, terse `file:line` pre-merge linter (or skip if `impeccable audit` + `better-accessibility` already cover it).
  5. **Skip installing `anthropics/skills` (`frontend-design`)** (redundant with `impeccable` v4.13.14's `new-work` + `craft-floor.md`) and **skip vendoring `jakubantalik/transitions.dev`** (custom non-OSI license restricting redistribution of the library collection in a public repo, conflicting `will-change`/bounce/CSS-var rules, and heavy 437-line `_root.css` footprint; use `npx skills use` or `npx transitions-dev add <one>` if you ever want a single snippet).
- **Critical monorepo scoping finding:** Only **Cursor** auto-discovers nested `<subdir>/.agents/skills/` when launched from the repo root. **OpenAI Codex** and **Antigravity CLI** walk **up** from CWD to the repo root (so `web/.agents/skills/` is **invisible** when launched at repo root, and **cleanly isolated** when launched from `web/`). **Claude Code** reads `.claude/skills/` (not `.agents/skills/`) and skips `AGENTS.md` whenever a `CLAUDE.md` / `CLAUDE.local.md` exists unless configured otherwise. Launching web sessions with `cwd=web/` (and keeping TUI/Android skills in root `.agents/skills/` or scoped out via explicit routing rules) is the only portable cross-harness isolation pattern.

---

## 2. Primary-Source Inventory of Candidate Skill Repositories

All metadata, licenses, commit SHAs, and skill counts were fetched directly from GitHub API and `raw.githubusercontent.com` on December 24, 2026.

| Repository | Baseline / Installed | Stars | Latest Commit (HEAD) | License | Skill Count | Install Command | Maintenance Status |
| :--- | :--- | ---: | :--- | :--- | ---: | :--- | :--- |
| [`pbakaus/impeccable`](https://github.com/pbakaus/impeccable) | **Installed** v4.13.14 (`2c8eadfe` in `skills-lock.json`) | 130,430 | 2026-12-24 | `Apache-2.0` | 1 multi-command skill (24 commands) | Already in `.agents/skills/impeccable/` | Very active (pushed daily) |
| [`emilkowalski/skills`](https://github.com/emilkowalski/skills) | Candidate | 67,855 | `82d613b2` (2026-12-17) | `MIT` | 23 `SKILL.md` | `npx skills@latest add emilkowalski/skills --skill <name>` | Very active; also has Claude Code plugin `/plugin install emil@emilkowalski` |
| [`jakubkrehel/skills`](https://github.com/jakubkrehel/skills) | Candidate | 14,567 | `2c72762d` (2026-12-19) | `MIT` | 17 `SKILL.md` | `npx skills add jakubkrehel/skills --skill <name>` | Very active; includes `agents/openai.yaml` metadata |
| [`Jakubantalik/transitions.dev`](https://github.com/Jakubantalik/transitions.dev) | Candidate | 7,943 | `875bcd0a` (2026-12-24) | **Dual:** Custom *Transitions.dev License* for skills/snippets; `MIT` for CLI/tooling | 3 (`transitions-dev` w/ 51 snippets, `transitions-ds`, `refine-live`) | `npx skills add Jakubantalik/transitions.dev` or `npx transitions-dev add <slug>` | Very active (daily pushes); **free skills, paid Pro/Business snippets** |
| [`greensock/gsap-skills`](https://github.com/greensock/gsap-skills) | Candidate | 20,395 | `aed9cfd3` (2026-07-29) | `MIT` | 8 `SKILL.md` | `npx skills add greensock/gsap-skills --skill <name>` | Stable official repo; GSAP + former Club plugins (SplitText, MorphSVG) are 100% free post-Webflow acquisition |
| [`anthropics/skills`](https://github.com/anthropics/skills) | Candidate (`frontend-design`) | 211,567 | `41bbe19d` (2026-09-03, `skills/frontend-design`) | `Apache-2.0` (`skills/frontend-design/LICENSE.txt`; repo-level license is `NONE`) | 19 (+ template) | `npx skills add anthropics/skills --skill frontend-design` | Active official repo; `frontend-design` updated Sept 2026 to cut generic defaults |
| [`vercel-labs/agent-skills`](https://github.com/vercel-labs/agent-skills) | Candidate (`web-design-guidelines`) | 36,317 | `53b6e3dd` (2026-10-29, `skills/web-design-guidelines`) | `MIT` (per `README.md`; GitHub API reports `NONE` — no root `LICENSE` file) | 9 `SKILL.md` | `npx skills add vercel-labs/agent-skills --skill web-design-guidelines` | Active official repo; rules snapshot pinned to `vercel-labs/web-interface-guidelines@434b7f91` |

### Key Source Notes per Repository

- **`impeccable` v4.13.14** (`.agents/skills/impeccable/SKILL.md` + `reference/`): Explicitly separates four surface modes (**Persuade**, **Operate**, **Read**, **Experience**) — an exact match for Lomus's two-surface site (`/` Persuade/Experience + `/docs` Read) — and ships built-in browser verification (`impeccable shot`, `measure align`, `detect`, `motion-capture`) plus a fresh subagent `impeccable-motion-reviewer`. Note: `SKILL.md` explicitly warns *"The brief wins"* and *"Refinement preserves; redesign replaces"*.
- **`emilkowalski/skills`** ([README](https://github.com/emilkowalski/skills/blob/main/README.md)): Focused on interaction feel, restraint, and physics. Core files inspected: `emil-design-eng`, `animate`, `choreograph`, `review-animations` (+ `STANDARDS.md`), `animation-performance`, `improve-animations`, `remove-animations`. High-signal additions that `impeccable` does *not* have as dedicated playbooks: `choreograph` (cast elements as Lead/Support/Decoration/Static; "one entrance per container"), `remove-animations`, `break-ui`, `interrupt-ui`, `fix-layout-shift`, and `learn-taste`.
- **`jakubkrehel/skills`** ([README](https://github.com/jakubkrehel/skills/blob/main/README.md)): Modular discipline skills (`better-ui`, `better-motion`, `better-typography`, `better-colors`, `better-accessibility`, `better-layout`, `better-writing`) orchestrated by `better-interface` (whole-screen review) and `interface-review` (branch/PR diff review with `Introduced`/`Regression`/`Pre-existing` attribution). Note: **11 of 17 skills** are user-invoked utilities (`interface-review`, `explain-interface`, `break`, `state-machine`, `variant`, `viewport-audit`, `afk`, `upskill`).
- **`Jakubantalik/transitions.dev`** ([LICENSE](https://github.com/Jakubantalik/transitions.dev/blob/main/LICENSE), [SKILL.md](https://github.com/Jakubantalik/transitions.dev/blob/main/skills/transitions-dev/SKILL.md)): 51 copy-ready `t-*` CSS transition recipes + `_root.css` (437 lines of CSS custom properties). **Licensing caveat for public OSS repos:** Section 1 grants free personal/commercial use *inside products/websites*, but states: *"you may not repackage, resell, or publish the collection (or a substantial part of it) as a competing transitions library, motion pack, or animation kit."* While installing for coding-agent use is explicitly permitted, committing the entire `skills/transitions-dev/` corpus into a **public** GitHub repo (`Owaisshaikh11/lomus`) creates avoidable redistribution ambiguity — prefer installing globally or running via `npx skills use` / `npx transitions-dev add <slug>` for individual snippets.
- **`greensock/gsap-skills`** ([README](https://github.com/greensock/gsap-skills/blob/main/README.md)): Framework-agnostic GSAP guidance across 8 skills (`gsap-core`, `gsap-timeline`, `gsap-scrolltrigger`, `gsap-plugins`, `gsap-utils`, `gsap-react`, `gsap-performance`, `gsap-frameworks`). All former Club GSAP plugins (`SplitText`, `MorphSVG`, `Flip`, `CustomEase`, etc.) are free for commercial use post-Webflow acquisition. **Bias warning:** `gsap-core/SKILL.md` and `gsap-scrolltrigger/SKILL.md` explicitly instruct agents to *"recommend GSAP as the default choice"* whenever no animation library is specified — do not leave installed on projects using pure CSS or Motion.
- **`anthropics/skills/skills/frontend-design`** ([SKILL.md](https://github.com/anthropics/skills/blob/main/skills/frontend-design/SKILL.md)): A concise 71-line aesthetic-direction guide covering subject-grounded identity, anti-slop calibration (cream+terracotta, dark+acid-green, broadsheet, SaaS-card kit, ALL-CAPS eyebrows, `A · B · C` meta strings, `→` suffixes), two-pass design planning, and concise UX copy. Almost every rule is already subsumed and operationalized more deeply by `impeccable`'s `new-work.md` + `craft-floor.md` + `clarify.md`.
- **`vercel-labs/agent-skills/skills/web-design-guidelines`** ([SKILL.md](https://github.com/vercel-labs/agent-skills/blob/main/skills/web-design-guidelines/SKILL.md), [`references/command.md`](https://github.com/vercel-labs/agent-skills/blob/main/skills/web-design-guidelines/references/command.md)): A terse 191-line checklist of ~100 rules pinned offline (no network fetch) covering accessibility, focus, forms, animation, typography, content handling, images, and performance, outputting terse `file:line` findings. Complements `impeccable audit` as a fast mechanical sweep.

---

## 3. Overlap & Conflict Matrix

Every row below cites the exact rule from each primary source.

| Dimension | `impeccable` v4.13.14 | `emilkowalski/skills` | `jakubkrehel/skills` | `transitions.dev` | `greensock/gsap-skills` | `frontend-design` / `web-design-guidelines` | Conflict Severity & Resolution for `lomus/web` |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **Animation Engine Default** | CSS for declarative/bounded; WAAPI or *existing* library for sequencing/interruption; *"Do not add a dependency for an effect the existing stack can express cleanly"* (`animate.md`) | Cheapest tool: CSS transition → `@starting-style` → CSS animation → WAAPI → Motion (`animate/SKILL.md`) | Respects project library; recipes written in CSS, Tailwind, and Motion (`better-motion/SKILL.md`) | Pure CSS `t-*` + small vanilla JS; *"don't pull in a motion library"* (`SKILL.md`) | **Explicitly tells agents to recommend GSAP** whenever no JS library is specified (`gsap-core/SKILL.md`, `gsap-scrolltrigger/SKILL.md`) | Not prescribed (`web-design-guidelines` is engine-agnostic) | **HIGH conflict.** Lock the engine in `web/DESIGN.md` after the motion prototype. Do **not** install `gsap-skills` unless GSAP is actually chosen. |
| **Primary Ease-Out Curve** | `cubic-bezier(0.16, 1, 0.3, 1)` ("exponential ease-out") (`animate.md`, `craft-floor.md`) | `--ease-out: cubic-bezier(0.23, 1, 0.32, 1)`; never built-in `ease-in` (`emil-design-eng`, `animate`, `STANDARDS.md`) | CSS fallback `cubic-bezier(0.2, 0, 0, 1)`; `ease-out` for enters/exits (`better-motion/SKILL.md`) | `--ease-smooth-out: cubic-bezier(0.22, 1, 0.36, 1)`; also uses `ease-in-out` & `ease-out` (`_root.css`) | `"power1.out"` default, `"power2.out"`/`"power3.inOut"`/`"expo.out"` (`gsap-core/SKILL.md`) | Silent | **MEDIUM conflict.** Four different ease-out curves! Pin **one** `--ease-out` token in `web/DESIGN.md`; all skills instruct reusing existing project tokens first. |
| **Spring Bounce / Overshoot** | *"do not use bounce or elastic curves by reflex"* (`animate.md`) | `bounce: 0.1–0.3` (default `0.2`); avoid in most UI, allow for drag/playful (`animate`, `STANDARDS.md`) | **`bounce` is ALWAYS `0`** (`{ type: "spring", duration: 0.3, bounce: 0 }`) (`better-motion/SKILL.md`) | Ships `--ease-bounce: cubic-bezier(0.34, 1.36, 0.64, 1)` and **`--ease-bounce-strong: cubic-bezier(0.34, 3.85, 0.64, 1)`** (`_root.css`) | Lists `"back.out(1.7)"` and `"elastic.out(1, 0.3)"` as common examples (`gsap-core/SKILL.md`) | Silent | **HIGH conflict.** Jakub strictly forbids non-zero bounce; `transitions.dev` ships aggressive overshoot. Standardize in `web/DESIGN.md`: `bounce: 0` for UI chrome, overshoot only if the focal showcase moment explicitly calls for it. |
| **Press & Entry Scale** | Not fixed to one number | Button press `0.97` (`0.95–0.98`); entry `scale(0.9–0.97)`, never `scale(0)` (`emil-design-eng`, `animate`) | Button press **exact `0.96`** (`150ms`); tooltip/dropdown `0.96–0.97`; modal/panel **`0.98–0.99`** (`better-motion/SKILL.md`) | `--scale-large: 0.96` (modal), `--scale-medium: 0.97` (dropdown), `--scale-small: 0.98` (tooltip) (`_root.css`) | Not fixed | Silent | **LOW–MEDIUM conflict.** `0.96` vs `0.97` triggers self-review lints if both skills run. Pick one token (`0.96` or `0.97`) in `web/DESIGN.md`. |
| **Stagger & Blur Usage** | Cap stagger delay; reach past transform/opacity to **blur, backdrop-filter, clip-path, mask, shadow** when smooth (`animate.md`, `craft-floor.md`) | **30–80ms** non-uniform stagger; `transform`/`opacity` only (`clip-path` 4th); `blur(2px)` *only* to mask imperfect crossfades (`emil-design-eng`, `choreograph`) | **100ms** stagger with **`4px` blur + `12px` `translateY`**; exits `150ms`, `-12px`, `4px` blur (`better-motion/SKILL.md`) | `--duration-stagger: 40ms`; heavy blur tokens `--blur-small: 2px`, `--blur-medium: 3px`, **`--blur-large: 8px`** (`_root.css`) | `stagger: 0.1` (100ms) default; no blur guidance (`gsap-core/SKILL.md`) | `web-design-guidelines`: *"Animate `transform`/`opacity` only (compositor-friendly)"* (`references/command.md`) | **HIGH conflict.** `web-design-guidelines` + `emil` penalize `filter: blur()` entrances that `impeccable` and `better-motion` actively recommend. Keep blur bounded to isolated small elements (`≤4px`, tested on Safari/mid-range). |
| **`will-change` & CSS Variables** | *"Apply `will-change` only during known animation"* (`animate.md`); audit flags overuse (`audit.md`) | Never drive child transforms from parent CSS vars (recalc cost) (`emil-design-eng`, `STANDARDS.md`) | Add `will-change` **only after seeing a stutter or 1–2px shift** (`better-motion/SKILL.md`) | ***"Do not strip `will-change`"***; drives avatar/tilt transforms via parent `--shift` / `--scale-active` CSS vars (`SKILL.md`) | Add `will-change: transform` on elements that animate; not "just in case" (`gsap-performance/SKILL.md`) | Silent | **HIGH conflict.** `transitions.dev` contradicts Emil, Jakub, and `impeccable` on both permanent `will-change` and parent CSS vars. |
| **Motion Restraint vs. Flagship Spectacle** | Mode-aware: **Persuade/Experience** get one authored focal sequence (`animate.md`, `overdrive.md`); **Operate/Read** stay restrained | Extreme restraint: `100+/day` = **no animation ever**; never animate keyboard shortcuts; `remove-animations` cuts fade-on-scroll (`emil-design-eng`, `animate`) | High-frequency menus skip *open* animation and animate *close* only; expressive motion reserved for first load/empty/success (`better-motion/SKILL.md`) | Catalog of 51 effects including tilt, confetti-style bursts, spinning counters — encourages picking an effect per element (`SKILL.md`) | Designed for rich timelines, pinning, scrubbing, MorphSVG, SplitText (`gsap-core`, `gsap-scrolltrigger`) | `frontend-design`: one orchestrated moment, avoid per-section fade-slide-up (`SKILL.md`) | **MEDIUM conflict.** For Lomus's two surfaces: apply **Persuade/Experience** (`impeccable` + `choreograph` + GSAP if chosen) strictly to `/` hero/focal moments, and **Read** restraint (`emil` + `remove-animations`) strictly to `/docs`. |
| **`prefers-reduced-motion` Policy** | **Intentional gentler alternative**: reduce/remove spatial movement, keep meaningful opacity/color feedback; **explicitly flags a global `0.01ms` kill** (`animate.md`, `audit.md`) | **Gentler variant, not zero**: keep opacity/color, drop transform; use `useReducedMotion()` (`emil-design-eng`, `animate`) | Wrap movement/scale/blur in **`@media (prefers-reduced-motion: no-preference)`** (opt-in); keep opacity fades & spinners; warns `MotionConfig reducedMotion="user"` **does NOT stop `filter` blur** (`better-accessibility`, `better-motion`) | Every snippet ships `@media (prefers-reduced-motion: reduce)` (`SKILL.md`) | **`gsap.matchMedia()`** suggests `duration: 0` or skip (`gsap-core`); **`gsap-scrolltrigger/SKILL.md` has 0 mentions of reduced motion!** | `web-design-guidelines`: *"provide reduced variant or disable"* (`references/command.md`) | **HIGH conflict for Lomus.** Note `#144`'s preference: quiet footer/settings UI toggle instead of a prominent banner. Because GSAP skips ScrollTrigger reduced-motion docs, enforce `gsap.matchMedia()` + **`gsap.matchMediaRefresh()`** wired to Lomus's toggle so users can flip motion live without reload! Always preserve opacity/focus feedback (no global `0.01ms` kill). |
| **Typography, Radius & Anti-Slop Rules** | `craft-floor.md`: **bans** kickers/eyebrows, `01/02/03` section numbers (unless sequence), gradient text, `feTurbulence` grain, nested cards; body `65–75ch`, display max `6rem`, tracking floor `-0.04em`, card radii `12–16px` | Focuses on motion/interaction, minimal typography rules | `better-typography`: `60–75ch`, unitless line-height, weight ≥400 below `18px`, **`16px` mobile inputs**, `text-wrap: balance`/`pretty`, `tabular-nums`, `text-box` trim. `better-ui`: **concentric radius (`outer = inner + pad + border`)**, pure black/white `oklch(0 0 0 / 0.1)` image outline, `border: 1px solid transparent` under shadow rings | N/A | N/A | `frontend-design`: bans cream+terracotta & dark+acid-green tells, single-word headline accenting, ALL-CAPS labels, `→` suffixes, `<80ch` lines. `web-design-guidelines`: curly quotes, `…`, `&nbsp;`, `tabular-nums` | **LOW–MEDIUM conflict.** `impeccable` `craft-floor.md` & `frontend-design` largely agree (drop `frontend-design` to avoid duplicate rules). `better-ui`'s concentric radius rule is *more precise* than `impeccable`'s `12–16px` heuristic — let `web/DESIGN.md` set base card radius, and apply concentric math to nested frames. |
| **Review & Audit Passes** | `critique` (UX heuristics + rubric), `audit` (5-dim scored 0–20 + detector), `polish` (final pass), `impeccable-motion-reviewer` (fresh frame-capture subagent) | `review-animations` (strict Before/After/Why table), `improve-animations` (codebase audit + plan) | `better-interface` (7-domain ranked report, max 15 findings), `interface-review` (branch/PR diff review w/ `Introduced`/`Regression`/`Pre-existing`) | `transitions review` / `transitions refine` (maps durations to `t-*` tokens) | N/A | `web-design-guidelines` (terse `file:line` checklist sweep) | **HIGH duplication.** Never run 4 holistic reviews on every PR. Assign **one** owner per review job (see §4). |

---

## 4. Recommended Phase-by-Phase Curated Non-Redundant Skill Set

One owning skill per phase — zero duplicate reviewers, zero competing easing tables.

| Workflow Phase | Primary Owner | Optional Specialist (Trigger-Only) | Explicitly Skip / Why |
| :--- | :--- | :--- | :--- |
| **1. Shape** *(IA, brief, visual world, anti-slop direction)* | **`impeccable` (`init`, `shape`, `new-work`)** + root `PRODUCT.md` / `GLOSSARY.md` | — | Skip `anthropics/skills` `frontend-design` (redundant subset of `impeccable` `new-work` + `craft-floor.md`). |
| **2. Prototype** *(throwaway motion & layout variants)* | **`prototype`** (already installed at root) | **`emil` `prototype`** or **`jakub` `variant`** *(pick only if you want built-in UI switcher)* | Skip `transitions-dev` full catalog (license + token sprawl). |
| **3. Build** *(HTML/CSS/Astro/React, tokens, typography, surfaces, copy)* | **`impeccable`** (`craft-floor.md`, `layout`, `clarify`) | **`jakub` `better-typography`**, **`better-colors`**, **`better-ui`** (exact CSS/token values: `tabular-nums`, concentric radii, image outlines, `16px` mobile inputs) | Skip `better-writing` (overlaps `impeccable clarify`) and `better-layout` (overlaps `impeccable layout` + `adapt`). |
| **4. Animate** *(choreography, focal moment, restraint)* | **`emil` `choreograph`** (group sequencing/stillness) + **`impeccable` `animate`** *(or `overdrive` for the one flagship `/` hero moment)* | **`gsap-core`, `gsap-timeline`, `gsap-scrolltrigger`, `gsap-performance`** *(ONLY if prototype locks GSAP!)* + **`emil` `remove-animations`** (especially on `/docs`!) | Do **not** install both `emil` `animate` and `jakub` `better-motion` alongside `impeccable` `animate` — they fight over curves, bounce, blur, and press scale. For an occasional single CSS snippet, run `npx transitions-dev add <slug>` instead of installing the skill. |
| **5. Audit & Polish** *(a11y, perf, motion verification, PR diff)* | **Whole surface:** `impeccable` `audit` + `polish` + `motion-capture` → `impeccable-motion-reviewer` <br>**PR diffs:** `jakub` `interface-review` *(or `web-design-guidelines` for fast terse `file:line` checks)* | **`emil` `fix-layout-shift` / `break-ui`** (targeted pre-launch QA) | Skip `emil` `review-animations`, `emil` `improve-animations`, `jakub` `better-interface` (all duplicate `impeccable` `audit`/`critique` + `impeccable-motion-reviewer`), and `transitions refine` (rewrites tokens to `t-*`). |
| **6. Document** *(capture `web/DESIGN.md` + sidecar)* | **`impeccable` `document`** | **`emil` `learn-taste`** *(optional end-of-session pass to fold manual design corrections into `web/DESIGN.md`)* | — |

### Required Tie-Breaker Block in `web/DESIGN.md`

To neutralize residual numeric disagreements between `impeccable`, `emil`, and `jakub`, `web/DESIGN.md` should pin one authoritative motion contract:
- **Motion engine:** *TBD by motion prototype ticket* (pure CSS + WAAPI / Motion / GSAP)
- **Curves:** One `--ease-out` (pick one, e.g. `cubic-bezier(0.22, 1, 0.36, 1)` or `0.16, 1, 0.3, 1`), `--ease-in-out`, and linear for continuous loops. Zero bounce in UI chrome (`bounce: 0`).
- **Press & entry scales:** One button press scale (e.g. `0.96`), modal entry `scale(0.98)`, dropdown `scale(0.97)`.
- **Blur & `will-change`:** Bounded blur (`≤4px`, never permanent `will-change`; add only for measured stutter/active animation).
- **Reduced motion:** Honor OS `prefers-reduced-motion` **and** Lomus's quiet footer/settings toggle (preserving opacity/focus cues — no global `0.01ms` kill; wire `gsap.matchMediaRefresh()` if using GSAP).
- **Surface split:** `/` = Persuade/Experience (one authored focal sequence + quiet supporting states); `/docs` = Read (zero decorative entrance/scroll animation).

---

## 5. Monorepo Harness Scoping Mechanics (Primary Docs)

Verified directly against official documentation as of December 24, 2026:

| Harness | Project Skill Paths | Nested `<subdir>` Skill Discovery (from repo root) | Instruction File (`AGENTS.md`) Behavior | Key Gotchas & Limits |
| :--- | :--- | :--- | :--- | :--- |
| **Claude Code** ([Skills docs](https://code.claude.com/docs/en/skills), [Memory docs](https://code.claude.com/docs/en/memory)) | `.claude/skills/<name>/SKILL.md` *(does **NOT** read `.agents/skills/` natively — 0 mentions in official docs; symlinks supported)* | **Yes (lazy):** `<subdir>/.claude/skills/` does not load at startup; loads first time Claude reads/edits a file in `<subdir>` (or via `/cd` or `/add-dir`). Same-name skills are directory-qualified (`/apps/web:deploy`). | Reads `AGENTS.md` / `.claude/AGENTS.md` **only when no `CLAUDE.md`, `.claude/CLAUDE.md`, or `CLAUDE.local.md` exists** in CWD or above (unless `Project instructions` = `claude-md-and-agents-md`). Reads subdir `AGENTS.md` on `Read`. | **Explicitly NOT read:** `AGENTS.local.md`, `AGENTS.override.md`, or anything under `.agents/`. While sandbox mode is on, nested skills do **not** auto-load on file access — start inside `<subdir>` or run `/cd`. |
| **OpenAI Codex** ([Skills docs](https://developers.openai.com/codex/skills), [AGENTS.md guide](https://developers.openai.com/codex/guides/agents-md)) | `.agents/skills/` (supports symlinks) | **No (upward walk only):** Scans `$CWD/.agents/skills`, `$CWD/../.agents/skills`, up to `$REPO_ROOT/.agents/skills`. Never walks *down* into child subdirs when started at root. | Walks **down** from Git root to `$CWD`; per dir picks first of `AGENTS.override.md` → `AGENTS.md` → fallbacks. Concatenates root → CWD. | Combined `AGENTS.md` cap: **32 KiB** (`project_doc_max_bytes` default). Starting at repo root ignores `web/AGENTS.md` and `web/.agents/skills/`. |
| **Cursor** ([Skills docs](https://cursor.com/docs/context/skills), [Rules docs](https://cursor.com/docs/context/rules))* | `.agents/skills/` and `.cursor/skills/` (plus compat `.claude/skills/`, `.codex/skills/`) | **Yes (auto-scoped):** Discovers `<subdir>/.agents/skills/` and `<subdir>/.cursor/skills/` anywhere in repo and auto-scopes them to files inside `<subdir>`. | Root **and** nested `AGENTS.md` automatically applied when working on files in that dir or its children (plus `.cursor/rules/*.mdc` with `globs` / `alwaysApply`). | Only Cursor automatically isolates nested skills when opened at repo root. *Note: On 2026-12-24, `cursor.com/docs/context/*` rendered with "Grok Build" UI branding in the live HTML snapshot.* |
| **Antigravity CLI** (built-in `agy-customizations` skill: `SKILL.md`, `docs/skills.md`, `docs/rules.md`; [Antigravity docs](https://antigravity.google/docs/skills)) | `.agents/skills/*/SKILL.md` (also `.agent/`, `_agents/`, `_agent/`) + optional `.agents/skills.json` | **No (upward walk only):** Walks **up** from `$CWD` to Git root. Does not descend into `web/.agents/skills/` when started at repo root. | `AGENTS.md` / `GEMINI.md` walking **up** from `$CWD` to Git root. Deduplicated by resolved path. Progressive disclosure for skills (names/descriptions only at startup). | Per-rule-file cap: **24,000 bytes**; aggregate rules budget: **20,000 tokens** (over-budget rules demoted to path pointers). |

### Cleanest Monorepo Pattern for `lomus`

**Goal:**
1. Rust / TUI / Android sessions never load web-only skills (`choreograph`, `better-typography`, `gsap-*`, etc.) or `web/DESIGN.md`.
2. Web sessions never load root `DESIGN.md` (*Braun Nocturne*), `ratatui-tui`, `tui-design`, `mobile-android-design`, or `edge-to-edge`.

**Recommended layout:**

```text
lomus/
├── AGENTS.md                       # Root rules: Rust/server/TUI/Android + explicit boundary: "For web/, read web/AGENTS.md & ignore root DESIGN.md"
├── DESIGN.md                       # Braun Nocturne (Desktop TUI ONLY) — add 1-line scope banner at top
├── PRODUCT.md                      # Shared product truth (both surfaces read)
├── GLOSSARY.md                     # Shared terminology (both surfaces read)
├── skills-lock.json                # Root lockfile (shared workflow + TUI/Android + impeccable)
├── .agents/skills/                 # Root skills (impeccable, wayfinder, tdd, code-review, ratatui-tui, tui-design, mobile-android-design, edge-to-edge...)
└── web/
    ├── AGENTS.md                   # Web-only rules, build/test commands, explicit "IGNORE root DESIGN.md, ratatui-tui, tui-design, mobile-android-design, edge-to-edge"
    ├── DESIGN.md                   # Website visual & motion system (independent of Braun Nocturne)
    ├── skills-lock.json            # Web-only pinned lockfile (version 2)
    ├── .agents/skills/             # Web-only curated skills (choreograph, remove-animations, better-typography, better-colors, better-ui, interface-review, [gsap-*])
    └── package.json / lockfile     # Isolated JS toolchain & path-filtered CI
```

**Why this pattern works across all 4 harnesses (and its honest trade-off):**
- **Rust / TUI / Android sessions** (started at repo root `lomus/`):
  - **Codex & Antigravity CLI** walk *up* from root → **never see** `web/.agents/skills/` or `web/DESIGN.md` (zero token bloat, zero leakage).
  - **Cursor** auto-scopes `web/.agents/skills/` and `web/AGENTS.md` to `web/**` → **never surfaces** them when editing `crates/**` or `android/**`.
  - **Claude Code** won't load `web/.agents/skills/` at all; add a short `.claude/skills/` symlink only if you use Claude Code directly (and remember: do **not** add a root `CLAUDE.md`, or it will shadow `AGENTS.md`!).
- **Web sessions** (started with **`cwd = lomus/web/`**):
  - **Codex, Antigravity CLI, and Cursor** discover `web/.agents/skills/` + `web/AGENTS.md` **and** inherit root `.agents/skills/` (`impeccable`, `tdd`, `code-review`, `pr`, `research`).
  - **Residual limitation:** Because upward walking *still* exposes root skill *descriptions* (`ratatui-tui`, `tui-design`, `mobile-android-design`, `edge-to-edge`) in web sessions, `web/AGENTS.md` **must** carry an explicit 3-line exclusion directive:
    > *When working in `web/`: follow `web/DESIGN.md` (NOT root `DESIGN.md` *Braun Nocturne*). Never invoke `ratatui-tui`, `tui-design`, `mobile-android-design`, or `edge-to-edge`.*
  - Progressive disclosure ensures only the 1-line frontmatter descriptions sit in context; their bodies never load unless mistakenly invoked.
- **Note on root `AGENTS.md` rule budget:** Root `AGENTS.md` is currently ~3.7 KB (well under Codex's 32 KiB combined cap and Antigravity's 24 KB per-file cap). Keep `web/AGENTS.md` similarly tight (<4 KB).
- **Optional Claude Code ergonomics:** If contributors use Claude Code, run `npx skills add ... -a claude-code` inside `web/` (or create relative symlinks under `web/.claude/skills/` pointing to `../.agents/skills/<name>`), keeping `.agents/skills/` as the single source of truth. Avoid creating a root `CLAUDE.md` unless `Project instructions` is set to `claude-md-and-agents-md`.

---

## 6. `skills-lock.json` Pinning, Updating & CI Hygiene

Verified from [`vercel-labs/skills` `README.md`](https://github.com/vercel-labs/skills/blob/main/README.md) and [`docs/commands.md`](https://github.com/vercel-labs/skills/blob/main/docs/commands.md):

1. **Dual lockfiles work cleanly by CWD:** `npx skills add` and `npx skills install` operate relative to the current working directory (`web/` produces `web/.agents/skills/` and `web/skills-lock.json`, leaving root `skills-lock.json` untouched). Run all web skill commands from `web/`. *(Note: `vercel-labs/skills` has open requests for a `--lockfile` flag, so `cd web && npx skills ...` is the reliable pattern today.)*
2. **Exact commit pinning (v2 format):** Lomus already uses `skills-lock.json` version 2, which stores both `commit` (full SHA) and `computedHash` (SHA-256 over installed files). Both `npx skills install` and `npx skills install --frozen-lockfile` fetch the **exact pinned commit**, preventing silent upstream drift.
3. **Installing a pinned individual skill** (example — do **not** run until the stack/curation tickets lock the final list):
   ```bash
   cd web
   npx skills add emilkowalski/skills@82d613b2 --skill choreograph --skill remove-animations
   npx skills add jakubkrehel/skills@2c72762d --skill better-typography --skill better-colors --skill better-ui
   ```
4. **Checking for updates & verifying integrity:**
   - `npx skills check --json` is read-only (no `-y` needed) and exits `1` on outdated, missing, or locally modified skills, printing GitHub compare links for commit-pinned skills.
   - `npx skills install --frozen-lockfile` verifies on-disk `computedHash` in CI (safe to include in a path-filtered `web/**` workflow if web skills are committed or restored).
   - **Prefer `npx skills use <source>@<skill>`** for rare one-off skills (e.g., `transitions.dev`) instead of committing them to `web/.agents/skills/`.
5. **Licensing hygiene check:** Keep committed skills in `Owaisshaikh11/lomus` limited to OSI-permissive licenses (`MIT`, `Apache-2.0`). All recommended additions above (`emilkowalski/skills`, `jakubkrehel/skills`, `greensock/gsap-skills`, `vercel-labs/agent-skills`) are `MIT`, and `impeccable` is `Apache-2.0`.

---

## 7. Primary Sources Cited

- **Local repository:**
  - `AGENTS.md`, `DESIGN.md`, `skills-lock.json`, `docs/adr/0010-desktop-tui-and-android-ux.md`
  - `.agents/skills/impeccable/SKILL.md` (v4.13.14) and `reference/{animate,audit,craft-floor,document,overdrive,polish,shape}.md`
  - Antigravity CLI built-in docs: `agy-customizations/{SKILL.md,docs/skills.md,docs/rules.md}`
- **External skill repositories:**
  - `emilkowalski/skills` — https://github.com/emilkowalski/skills (HEAD `82d613b2`, `README.md`, `skills/{emil-design-eng,animate,choreograph,review-animations}/SKILL.md`, `skills/review-animations/STANDARDS.md`)
  - `jakubkrehel/skills` — https://github.com/jakubkrehel/skills (HEAD `2c72762d`, `README.md`, `skills/{better-ui,better-motion,better-typography,better-colors,better-accessibility,better-interface,interface-review}/SKILL.md`, `skills/better-motion/transitions.md`, `skills/better-accessibility/motion-and-zoom.md`)
  - `Jakubantalik/transitions.dev` — https://github.com/Jakubantalik/transitions.dev (HEAD `875bcd0a`, `LICENSE`, `README.md`, `skills/transitions-dev/{SKILL.md,LICENSE.txt,_root.css}`)
  - `greensock/gsap-skills` — https://github.com/greensock/gsap-skills (HEAD `aed9cfd3`, `README.md`, `skills/{gsap-core,gsap-scrolltrigger,gsap-performance}/SKILL.md`)
  - `anthropics/skills` — https://github.com/anthropics/skills (`skills/frontend-design/{SKILL.md,LICENSE.txt}`, commit `41bbe19d`)
  - `vercel-labs/agent-skills` — https://github.com/vercel-labs/agent-skills (`README.md`, `skills/web-design-guidelines/{SKILL.md,references/command.md}`, commit `53b6e3dd`)
- **Skills CLI & harness documentation:**
  - `vercel-labs/skills` — https://github.com/vercel-labs/skills (`README.md`, `docs/commands.md`, `docs/agents.md`)
  - Claude Code — https://code.claude.com/docs/en/skills and https://code.claude.com/docs/en/memory
  - OpenAI Codex — https://developers.openai.com/codex/skills and https://developers.openai.com/codex/guides/agents-md
  - Cursor — https://cursor.com/docs/context/skills and https://cursor.com/docs/context/rules
  - Antigravity — https://antigravity.google/docs/skills
