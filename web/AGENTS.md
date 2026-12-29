# Lomus Website Agent Instructions (`cwd=web/`)

> **Scope:** Open-source showcase (`/`) and Starlight documentation (`/docs`) for Lomus.
> Launch web sessions from **`cwd=web/`**.

## Explicit Deny-List (DO NOT load or apply here)

- **Do NOT** read or follow root `../DESIGN.md` (_Braun Nocturne_ Desktop TUI).
- **Do NOT** invoke `ratatui-tui`, `tui-design`, `mobile-android-design`, or `edge-to-edge`.
- **Do NOT** apply Rust/Cargo/SQLx/Podman conventions or `just check` / `just pre-commit` to `web/`.

## Sources of Truth

- `DESIGN.md` (this directory) — canonical website visual, typography, polarity & motion system (_Archival Hi-Fi_)
- `PRODUCT.md` (this directory) — website audience, positioning & honesty guardrails
- `NOTICE` (this directory) — GSAP Standard "No Charge" License & third-party notices (**never commit raw GSAP source**)
- `../GLOSSARY.md` — canonical Lomus domain terminology (`seq <n>`, `Track`, `Playlist`, `Device`, `Seed Reconciliation`; never `Catalog rev`)
- `../PRODUCT.md` — shipped product capabilities (Android is **`Planned`**)
- `../docs/adr/0011-website-tech-and-motion-stack.md` — locked stack, Lenis 5-rule contract & performance budgets

## Commands (run from `web/`, or via `just web-*` at repo root)

- `pnpm dev` (`just web-dev`) — start Astro dev server
- `pnpm build` (`just web-build`) — static build to `dist/`
- `pnpm typecheck` — `astro check`
- `pnpm format:check` / `pnpm format` — Prettier (+ `prettier-plugin-astro`)
- `pnpm check` (`just web-check`) — `format:check` + `typecheck` + `build`
- `just web-skills-check` — read-only `npx skills check --json` (never a failing CI gate)

## Runtime & Stack Constraints

- **Node `>=22`**, **`pnpm` only** (committed `pnpm-lock.yaml`, `--frozen-lockfile` in CI).
- **Pure `.astro` + modular TS** — zero React/Svelte/Solid runtime unless a later isolated island earns it.
- **`/` vs. `/docs` boundary:** `gsap` (`core` + `ScrollTrigger` only) and `lenis` (`1.3.x`) belong **strictly on `/`**. Zero GSAP, Lenis, or showcase `<canvas>` chunks on `/docs`.
- **CSS split:** `src/styles/tokens.css` (`--lomus-*`) shared by `src/styles/site.css` (`/`) and `src/styles/starlight.css` (`/docs`), preserving `@layer base, starlight, theme, components, utilities;`.
- **Static & honest:** `$0/mo` Cloudflare Workers Static Assets; zero SaaS pricing, fake waitlists, or unshipped claims.

## Phase-by-Phase Skill Routing

- **Design / audit / polish spine (inherited from root):** `impeccable` v4.13.14
- **Choreograph motion:** `choreograph` (`emilkowalski/skills`; `remove-animations` was removed upstream)
- **Typography, color, UI craft & review:** `better-typography`, `better-colors`, `better-ui`, `interface-review` (`jakubkrehel/skills`; note: `interface-review` delegates scoring to `better-interface`, which is skipped — use `impeccable audit` for full reviews)
- **GSAP implementation (`/` only):** `gsap-core`, `gsap-timeline`, `gsap-scrolltrigger`, `gsap-performance` (`greensock/gsap-skills`)
- **Conditional (install only if needed):** `isometric-technical-drawing` (`Smintfy/skills@1ec0b1e8`; copy `scripts/isometric.js` into `src/` with MIT notice if used)
- **Skipped intentionally:** `frontend-design` (overlaps `impeccable`), `web-design-guidelines` (overlaps `impeccable audit` + `interface-review`), `better-interface` (skipped in `#149`), vendored `transitions.dev` (non-OSI terms + conflicts)
