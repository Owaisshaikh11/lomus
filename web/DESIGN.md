---
name: Lomus Website
description: Archival Hi-Fi showcase (/) and Starlight documentation (/docs) visual system — independent of the Braun Nocturne Desktop TUI.
---

# Design System: Lomus Website ("Archival Hi-Fi")

> **Scope:** Public website (`web/`) — flagship `/` showcase and `/docs` Starlight docs.
> **Independent** of root [`../DESIGN.md`](../DESIGN.md) (_Braun Nocturne_ Desktop TUI).
> Canonical CSS tokens live in [`src/styles/tokens.css`](src/styles/tokens.css) (`--lomus-*`).

## 1. Brand Identity (`#151`)

- **Icon mark:** **`1A — Pinch L`** — single-ink flat SVG (`viewBox="0 0 100 100"`, 2 paths kissing at tangent pinch `(60, 62)`), canonical asset at `public/brand/1a-pinch-l.svg`.
- **Wordmark:** Title Case **`Lomus`**, `Funnel Display 700`, tracking `-0.036em`, `14px` gap at `46px` mark / `40px` wordmark. **Production rule:** outlined pure SVG `<path>` (zero `<text>` / font dependency). Desktop TUI keeps its baked `Monoton` `2×4` Unicode Braille wordmark.
- **Tagline (verbatim):** `"Your music, bit-exact across every device."`
- **Brand motif:** **`Tri-Device Conduit`** (`3 × 11px` tracks + `8 × 2px` rails) — `/docs`, README, and OG backdrop only; never in icons; reserved off `/` until Android ships.

## 2. Color & Polarity (`--lomus-*`)

Co-equal **Mono Light** (`#f4f2e8`) and **Mono Dark** (`#0b0e14`), plus up to **2 solid Cobalt Bands** (`#0755b5` with **solid `#f4f2e8` ink**, `6.29:1` AA — never dimmed to `75%`, never `#ffffff`).

| Token                   | Mono Light               | Mono Dark                           | Cobalt Band                 |
| :---------------------- | :----------------------- | :---------------------------------- | :-------------------------- |
| `--lomus-bg`            | `#f4f2e8`                | `#0b0e14`                           | `#0755b5`                   |
| `--lomus-surface`       | `#faf8f1`                | `#121722`                           | `#0755b5`                   |
| `--lomus-surface-alt`   | `#ece9dc`                | `#181f2d`                           | `#06499e`                   |
| `--lomus-ink`           | `#11151b` (`16.32:1`)    | `#f4f2e8` (`17.21:1`)               | `#f4f2e8` (`6.29:1`)        |
| `--lomus-muted`         | `#505863` (`6.41:1`)     | `#98a3b3` (`7.57:1`)                | `#f4f2e8` (solid)           |
| `--lomus-border`        | `rgba(17, 21, 27, 0.16)` | `rgba(244, 242, 232, 0.16)`         | `rgba(244, 242, 232, 0.30)` |
| `--lomus-border-strong` | `rgba(17, 21, 27, 0.44)` | **`rgba(244, 242, 232, 0.46)`**     | `rgba(244, 242, 232, 0.72)` |
| `--lomus-cobalt`        | `#0755b5` (`6.29:1`)     | `#559bff` (`6.92:1`)                | `#f4f2e8`                   |
| `--lomus-cobalt-muted`  | `#326daa` (`4.79:1`)     | **`#6c98cc`** (`6.44:1` / `5.50:1`) | `#f4f2e8` (solid)           |
| `--lomus-focus`         | `#0755b5`                | `#559bff`                           | `#f4f2e8`                   |

- **Theme default & persistence:** OS `prefers-color-scheme` on first visit (Light fallback), persisted in `localStorage["lomus-theme"]`, applied inline in `<head>` before first paint (zero FOUC), shared across `/` and `/docs`.
- **Forbidden polarity swaps:** Never `#559bff` text on `#f4f2e8`; never `#0755b5` text directly on `#0b0e14`; never `75%` dimmed ivory on cobalt bands.
- **Focus rings:** Always `2px solid var(--lomus-focus)` (`outline-offset: 2px`), never `--lomus-border-strong`.
- **Syntax tokens (AA `>= 4.5:1` on `#ece9dc` / `#181f2d`):** See `src/styles/tokens.css` (`--lomus-syntax-*`). Drops `nualt`'s failing `#e36209` / `#d73a49`.

## 3. Typography — Option A: Cohesive Funnel (`SIL OFL-1.1`)

Self-hosted via **Astro 6's Fonts API** (zero third-party font CDNs; `<= 3` critical preloads, `<= 160 KB` above-the-fold).

- **Wordmark:** `Funnel Display 700` (`-0.036em`, Title Case `Lomus`, outlined SVG in prod)
- **Headings (H1–H3):** `Funnel Display 500` (`-0.035em` H1 / `-0.028em` H2 / `-0.02em` H3; LH `1.03–1.08`)
- **Body / UI / `/docs`:** `Funnel Sans 400–600` (variable `400–700`; `15px/1.62` desktop, `14px` short laptop `<=799px h`, `16px` mobile `<=639px`, `<=65ch`)
- **Single Mono:** `Geist Mono 400–500` (commands, hashes, `seq <n>`, eyebrow metadata)
- **Pixel Accents:** `Geist Pixel 400` (strictly oversized FAQ/section index numerals and sparse stat counters)
- **Modular scale:** `--type-ratio: 1.33` desktop / `1.25` mobile.

## 4. Layout, Radii & Chrome (`#159`–`#162`)

- **Radii:** `0px` structural cards/buttons/dividers · `16px` **window frames only** (Band 4 `#tui` + Split CTA right-column CLI plate; monochrome hatched dots + `135deg` diagonal-hatched offset backing, zero shadows) · `9999px` pills.
- **Sticky navbar (`Option A`, `#162`):** `49px` desktop / `81px` tablet / `65px` mobile; `280px` seam; links `Docs`, `Releases`, `GitHub`; flush-right `01F-T` toggle; `× CLOSE` mobile drawer (`<=767px`); `400ms` polarity flip.
- **Z-index stack:** `content 0–10 < pinned 10–30 < 04C/ACK-1 88 < header 90 < 02E overlay 100`.
- **Flagship `/` band order:** `#top` (Hero `C2 — Antiphonal Relay`, `214.6vh`/`120vh`/`0` pin) → `#how-it-works` (Cobalt `1/2`, sole `02B-1` top seam, horizontal pin) → `#sync` (2D `<canvas>` relay) → `#tui` (sticky `16px` Desktop TUI frame) → `#install` (off-axis `04D+Wheel` bay, zero `04E` circles, NO toggle UI) → `#faq` (`0` JS `<details>`) → `#get-lomus` (Patchbay v3 Cobalt `2/2`, silent `#f4f2e8` `03C-1` `280/132/52px` terminating in `A2` 3-socket manifold dock) → Footer (`M1 · Pressing-Plate Sleeve Reveal`, `100vw`, `1px` grooves w/ lathe drift, `238px` `Lomus`, `388px` `4px` Bayer `1A Pinch-L`, mark-only `INV · 4×4` stamper, `© 2026 Owais Shaikh · MIT` + `↑ Top` + `03A`).
- **Total desktop pins:** `3` (`0` below `1024px`, `h < 600px`, or `data-motion="reduced"`).
- **Controls:** Native OS cursors; `40px` desktop / `48px` touch (`>= 32px` hit on `03A`).

## 5. Motion Language & Quiet Controls (`#152`, `#154`, `#162`)

- **Curves (zero bouncy springs):** `--ease-settle: cubic-bezier(0.22, 1, 0.36, 1)` · `--ease-roll: cubic-bezier(0.32, 0, 0.16, 1)` · `--ease-trace: cubic-bezier(0.65, 0, 0.35, 1)`.
- **Reduced motion:** `<html data-motion="full"|"reduced">` inline in `<head>` before first paint (`sessionStorage["lomus-motion-override"]` → `localStorage["lomus-motion"]` → OS `prefers-reduced-motion` → `"full"`). **Zero keyboard shortcuts** (no `Shift+M`).
- **Locked controls:**
  - `01F-T` _Braided Bus Rocker_ (`98×36px`, `LT`/`DK`, `90°` elbow SVG, `300ms settle`, solid `#f4f2e8` active chip on Cobalt; Hero ambient breath renamed `01F-H`)
  - `02E` _Pinch-Seam Split_ (pure MPA `@view-transition { navigation: auto; }` across `/` ↔ `/docs` + twin `1px` cobalt seam on same-document `01F-T` toggle, `480ms settle`, `0ms` reduced)
  - `03A` _Live Conduit Waveform_ (`52×18px`, `>=32px` hit area, solid `#f4f2e8` on Cobalt; `applyTheme()` never fires sync dot)
  - `04C` _Rough-Scroll Prompt_ (`bottom-right` above `03A`, `z: 88`, `Balanced` sensitivity driven from raw wheel/touch deltas, `9000ms` hover/focus-pausing hairline, max `1×/session`) + `ACK-1` (`Undo` writes `sessionStorage["lomus-motion-override"] = "full"`)
- **Production stack (`#154`):** `GSAP 3.15.x` (`core` + `ScrollTrigger`) + `Lenis 1.3.x` strictly on `/` (single `gsap.ticker`, `lagSmoothing(0)`, no double-damping on `03C-1`, full `lenis.destroy()` when reduced), exactly 2 lazy 2D `<canvas>` islands (`#sync` and Footer `M1`).

## 6. `DO NOT DRIFT` Tie-Breakers

- Zero `opacity: 0` LCP blockers or preloader curtains; zero drop shadows, blur, neon, glassmorphism, or bouncy springs.
- Zero `archive/` drift (`05D-1..5`, `02B-0/2/3`, `03C-0/2`, `04E` circles, `01B–E`, Tetris, `Inter`/`IBM Plex Mono`, uppercase `LOMUS`, `Shift+M`, `m2`/`m3`, `31b9d93`'s 3-column footer sitemap).
- Zero `GPLv3`, `BLAKE3`, `QUIC/HTTP/3`, `Koyeb Free`, macOS installer tabs, or `Catalog rev` (use `seq <n>`).
- Zero fake SaaS pricing, fake waitlists, or fabricated Android screenshots.
- Canonical prototypes: `origin/prototype/lomus-brand-mark @ db9ba39` · `origin/prototype/web-motifs-and-motion @ a8f6fdb` · `lock/159-hero-c2 @ ae10689` · `prototype/160-layout-wireframe @ b751c7e` · `lock/161-prefooter-patchbay @ 31b9d93` (footer overridden) · `lock/162-chrome-runout-m1 @ 83665d4`.
