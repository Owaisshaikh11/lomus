# Lomus Web — Locked Motif & Motion Spec (`04 · Tangent Keystones`)

> **Status:** `LOCKED — AUTHORITATIVE SOURCE OF TRUTH FOR #152 / #154 / #155 / web/DESIGN.md`
>
> This document is the single canonical motion, geometry, and token contract for Lomus's marketing/web surfaces. All superseded labs and earlier candidates live in [`archive/`](./archive/) for historical reference only — **do not implement from `archive/`**.

## Upstream Pins

| Reference | Branch / Commit | Canonical Artifact(s) |
|---|---|---|
| Brand Mark & Palette (#151) | `prototype/lomus-brand-mark @ db9ba39` | `BRAND_SHEET.md`, `1a-pinch-l.svg`, `conduit-tri-device-conduit.svg` |
| Inspiration Audit | `research/inspiration-analysis @ a248634` | `docs/research/inspiration-analysis.md` |
| Canonical Motion Prototype | `prototype/web-motifs-and-motion` | [`tangent-motion-final.html`](./tangent-motion-final.html) |
| Canonical Captures | `prototype/web-motifs-and-motion` | [`captures/final-*.png`](./captures/) |

## Visual Family

**`04 — Tangent Keystones & Quarter-Arcs`** — Archival Hi-Fi geometry (`1px` collapsed hairline grid, `0px` panel corners, `0` shadows, `0` blur, `0` bouncy springs). Completely replaces `nualt.fr/en`'s Tetris baseline; **zero audio clichés** (no waveforms, VU meters, vinyl grooves, equalizer bars, or turntables).

---

## Locked Picks Summary

| Slot | Locked Pick | Prototype Source | Key Verbatim Parameter |
|---|---|---|---|
| **Hero** | **`01A+01F`** | `tangent-motion-final.html` (`#sec-01`) | `6×3` matrix, `28ms` stagger, `460ms settle` → `+280ms` → `5200ms` calm breath |
| **Dividers** | **`02B-1`** | `tangent-motion-final.html` (`#card-02B-1`) | Dual-Ear Pinch Unfold (`40ms` → `120ms` → `520ms`), `±90°` quarter-arc ears |
| **Braided Spine** | **`03C-1`** | `tangent-motion-final.html` (`#card-03C-1`) | `rAF` damped lerp (`0.10`/frame) + tapered velocity packets + kiss wakes |
| **Patchboard** | **`04D+Wheel`** | `tangent-motion-final.html` (`#sec-04`) | `4×3` closed conduit, **1-hop** `45ms` stagger, `42px`/`140ms` wheel lock, **zero `04E` rings** |
| **Buttons** | **`05D-0`** | `tangent-motion-final.html` (`#card-05D-0`) | `1.75px` `non-scaling-stroke` perimeter trace (`440ms trace`) + `90°` corner notch |
| **Primary Ease** | **`settle`** | `:root` `--ease-settle` | `cubic-bezier(0.22, 1, 0.36, 1)` (supporting: `roll`, `trace`) |
| **Polarity** | **Co-equal Dark & Light + Cobalt Band** | `:root`, `[data-surface]` | `#0b0e14` Mono Dark · `#f4f2e8` Mono Light · `#0755b5` Cobalt Band (solid `#f4f2e8` ink) |

---

## Production Library Adaptation Rule (CRITICAL)

`tangent-motion-final.html` is a **visual, timing, and interaction specification prototype** — **not** production runtime code.

- **DO** implement these exact motions, geometries, cadences, eased curves, and interaction semantics in `web/` using the production-grade motion/UI libraries locked in ticket **`#154`** (e.g., GSAP / Motion / Lenis / native CSS / Astro View Transitions, as decided in `#154`), with proper lifecycle cleanup, `prefers-reduced-motion` support, keyboard accessibility, bundle-budget compliance, and zero layout thrash.
- **DO NOT** blindly copy-paste raw prototype `<script>` blocks (global `rAF` loops, un-cleaned timers, inline HTML strings) into `web/`.
- **DO NOT** pivot away from the locked visual identity, tile/conduit coordinates, easing curves, stagger timings, polarity rules, or interaction semantics below.

---

## Canonical Tokens (`tangent-motion-final.html` verbatim)

### Typography

| Role | Token | Value | Weights |
|---|---|---|---|
| Display | `--font-display` | `"Funnel Display", system-ui, -apple-system, sans-serif` | `500`, `700` |
| Body / UI Sans | `--font-sans` | `"Funnel Sans", system-ui, -apple-system, sans-serif` | `400`, `500`, `600` |
| Monospace | `--font-mono` | `"Geist Mono", ui-monospace, SFMono-Regular, monospace` | `400`, `500` |
| Pixel Numerals | `--font-pixel` | `"Geist Pixel", "Geist Mono", ui-monospace, monospace` | `400` (`tabular-nums`) |

### Easing Curves (zero bouncy springs)

| Token | Curve | Role |
|---|---|---|
| `--ease-settle` *(primary)* | `cubic-bezier(0.22, 1, 0.36, 1)` | Detent lock-ins, rotations, ear unfolds, press snaps, notch turns |
| `--ease-roll` *(supporting)* | `cubic-bezier(0.32, 0, 0.16, 1)` | Fast symmetric hover/focus color, background, and opacity transitions |
| `--ease-trace` *(supporting)* | `cubic-bezier(0.65, 0, 0.35, 1)` | Balanced hairline & button perimeter `stroke-dashoffset` draws |

### Surface Palettes (`--lomus-*` canonical namespace)

Co-equal `Mono Dark` (`#0b0e14`, prototype default) and `Mono Light` (`#f4f2e8`), plus the `#0755b5` **Cobalt Band** with **solid `#f4f2e8` ink (never dimmed to `75%`)**. Note terminology lock: use **`seq <n>`** (never internal/legacy sync phrasing) in UI copy.

| Token | Mono Dark (`data-surface="dark"`) | Mono Light (`data-surface="light"`) | Cobalt Band (`data-surface="cobalt"`) |
|---|---|---|---|
| `--lomus-bg` | `#0b0e14` | `#f4f2e8` | `#0755b5` |
| `--lomus-surface` | `#121722` | `#faf8f1` | `#0755b5` |
| `--lomus-surface-alt` | `#181f2d` | `#ece9dc` | `#06499e` |
| `--lomus-ink` | `#f4f2e8` | `#11151b` | `#f4f2e8` |
| `--lomus-muted` | `#98a3b3` | `#505863` | **`#f4f2e8`** *(solid — never dimmed)* |
| `--lomus-border` | `rgba(244, 242, 232, 0.16)` | `rgba(17, 21, 27, 0.16)` | `rgba(244, 242, 232, 0.30)` |
| `--lomus-border-strong` | `rgba(244, 242, 232, 0.46)` | `rgba(17, 21, 27, 0.44)` | `rgba(244, 242, 232, 0.72)` |
| `--lomus-cobalt` | `#559bff` | `#0755b5` | `#f4f2e8` |
| `--lomus-cobalt-muted` | `#6c98cc` | `#326daa` | **`#f4f2e8`** *(solid — never dimmed)* |
| `--lomus-cobalt-band` | `#0755b5` | `#0755b5` | `#0755b5` |
| `--lomus-cobalt-ink` | `#f4f2e8` | `#f4f2e8` | `#f4f2e8` |
| `--lomus-btn-bg` / `--lomus-btn-fg` | `#f4f2e8` / `#0b0e14` | `#11151b` / `#f4f2e8` | `#f4f2e8` / `#0755b5` |
| `--lomus-accent-bg` / `--lomus-accent-fg` | `#559bff` / `#0b0e14` | `#0755b5` / `#f4f2e8` | `#f4f2e8` / `#0755b5` |
| `--lomus-guide` | `rgba(244, 242, 232, 0.22)` | `rgba(17, 21, 27, 0.20)` | `rgba(244, 242, 232, 0.34)` |
| `--lomus-soft-fill` | `rgba(244, 242, 232, 0.055)` | `rgba(17, 21, 27, 0.05)` | `rgba(244, 242, 232, 0.12)` |
| `--lomus-cobalt-soft` | `rgba(85, 155, 255, 0.14)` | `rgba(7, 85, 181, 0.10)` | `rgba(244, 242, 232, 0.18)` |
| `--lomus-hatch` | `rgba(244, 242, 232, 0.26)` | `rgba(17, 21, 27, 0.26)` | `rgba(244, 242, 232, 0.44)` |
| `--lomus-focus` | `#559bff` | `#0755b5` | `#f4f2e8` |

---

## Component Contracts (Verbatim Geometry, Timing & Behavior)

### 01 · Hero Conduit — `01A+01F` (`90°` Detent Lock-In → Calm Ambient Breath)

- **Matrix:** `6×3` grid (`18` square `aspect-ratio: 1 / 1` tiles, `max-width: 564px`, `1px` collapsed borders). Tile SVG primitives live in `m4TileSVG()` (`viewBox="0 0 100 100"`, primary stroke `11`, guide stroke `2`):
  - Row 1: `se`, `h`, `dual (accent)`, `h`, `sw (accent)`, `se`
  - Row 2: `v`, `se (accent)`, `dual`, `pinch`, `nw (accent)`, `v`
  - Row 3: `ne (accent)`, `nw`, `ne`, `dual2 (accent)`, `h`, `nw`
- **Phase 1 — `01A` Lock-In:**
  - Initial rotation per tile index `i = 0..17`: `((i * 90) % 270) + 90` (`90° / 180° / 270°`).
  - Stagger delay: `30 + i * 28` ms (`28ms` step; last tile starts at `506ms`).
  - Transition: `transform 460ms var(--ease-settle)` → `rotate(0deg)`.
  - Total lock-in complete: `30 + 17 * 28 + 460 = 966ms`.
- **Phase Handoff:** **`+280ms`** calm beat after last tile settles (`1246ms` total) before starting `01F`.
- **Phase 2 — `01F` Calm Ambient Breath:**
  - Unbroken SVG path (`viewBox="0 0 600 300"`, `#ambientPath`):
    ```
    M 50 100 A 50 50 0 0 1 100 50 L 200 50 A 50 50 0 0 0 250 100 A 50 50 0 0 1 200 150 A 50 50 0 0 0 150 200 A 50 50 0 0 1 100 250 A 50 50 0 0 1 50 200 Z
    ```
  - Cadence: **default Serene `5200ms`** (`activeDur = 2050ms`); optional Brisk `3400ms` (`activeDur = 1550ms`).
  - Path progress easing: quadratic ease-in-out (`u < 0.5 ? 2*u*u : 1 - (-2*u+2)^2 / 2`).
  - Envelope opacity: ramp in `u < 0.12`, hold `1`, ramp out `u > 0.84`.
  - **5-segment tapered cobalt whisper** (`stroke="var(--lomus-cobalt)"`, `stroke-linecap="round"`):
    | Layer | Length fraction | `stroke-width` | `opacity` |
    |---|---|---|---|
    | `ambSeg-0` | `0.14` | `3.5` | `0.18` |
    | `ambSeg-1` | `0.10` | `5.5` | `0.34` |
    | `ambSeg-2` | `0.068` | `7.5` | `0.56` |
    | `ambSeg-3` | `0.04` | `9.5` | `0.80` |
    | `ambSeg-4` | `0.018` | `11` | `1.00` |
  - Leading head (`#ambientHead`): `<circle r="5.5" fill="var(--lomus-cobalt)">`, opacity `env * 0.94`.
  - **Kiss rings** at 4 exact tangent pinch nodes: `(200, 50)`, `(250, 100)`, `(200, 150)`, `(150, 200)`.
    - Stroke `1.5`, `fill="none"`, `stroke="var(--lomus-cobalt)"`.
    - Duration `620ms`, cubic ease-out `1 - (1 - p)^3`, radius `5.5 → 26.5` (clamped `Math.max(0, ...)` against clock skew), opacity `(1 - p) * 0.72`.
- **Cancellation safety (`heroRunId`):** Every replay increments a monotonic `heroRunId`, cancels all active timeout IDs (`stopHeroTimers()`), and guards every scheduled callback with `if (runId === heroRunId)`. Reduced motion snaps immediately to `rotate(0deg)` with whisper/kiss rings hidden.

---

### 02 · Band Dividers — `02B-1` (`Dual-Ear Pinch Unfold`)

- **ViewBox:** `0 0 480 64`, `max-width: 520px`.
- **Geometry:**
  - Two symmetric center-out hairlines: `(240, 32) → (28, 32)` and `(240, 32) → (452, 32)`, `stroke="var(--lomus-border-strong)"`, `stroke-width="1.5"`, `pathLength="100"`.
  - Center split pinch halves: `M 239 25 A 7 7 0 0 0 239 39 Z` (left) and `M 241 25 A 7 7 0 0 1 241 39 Z` (right), `fill="var(--lomus-accent-bg)"`, plus center core circle `(240, 32) r="2.2" fill="var(--lomus-bg)"`.
  - Twin 1A-derived quarter-arc corner ears (`stroke="var(--lomus-cobalt)"`, `stroke-width="2"`, `stroke-linecap="square"`):
    - Left ear (pivot `28px 32px`): `M 28 32 A 16 16 0 0 1 12 16` + terminal dot `(12, 16) r="2.5"`.
    - Right ear (pivot `452px 32px`): `M 452 32 A 16 16 0 0 1 468 48` + terminal dot `(468, 48) r="2.5"`.
- **Choreography:**
  - `t = 40ms`: center pinch halves part (`translateX(-1.5px)` / `translateX(1.5px)`) and core dot scales `0.3 → 1` (`380ms var(--ease-settle)` / opacity `280ms var(--ease-roll)`).
  - `t = 120ms`: symmetric hairlines draw outward (`stroke-dashoffset: 100 → 0`, `680ms var(--ease-trace)`).
  - `t = 520ms`: left ear pivots `-90° → 0°` and right ear pivots `+90° → 0°` (`520ms var(--ease-settle)`, opacity `280ms var(--ease-roll)`).
- **Reduced motion:** Instant `stroke-dashoffset: 0`, ears at `0deg`, pinch at rest.

---

### 03 · Braided Conduit Spine — `03C-1` (`Fluid Damped + Travelling Packets`)

- **ViewBox:** `0 0 220 300`, symmetric 3-strand exits at **`x = 58` (LNX), `110` (WIN), `162` (AND)**:
  - `lnx` (`--lomus-cobalt`, `width 3.4`): `M 58 0 V 42 C 58 76, 110 76, 110 110 V 142 C 110 176, 162 176, 162 210 V 242 C 162 272, 110 272, 110 300`
  - `win` (`--lomus-ink`, `width 3.4`): `M 110 0 V 42 C 110 76, 162 76, 162 110 V 142 C 162 176, 58 176, 58 210 V 242 C 58 272, 58 272, 58 300`
  - `and` (`--lomus-cobalt`, `width 2.4`): `M 162 0 V 42 C 162 76, 58 76, 58 110 V 142 C 58 176, 110 176, 110 210 V 242 C 110 272, 162 272, 162 300`
  - Underlying dashed guide rails: `stroke="var(--lomus-border)"`, `stroke-width="1.75"`, `stroke-dasharray="3 4"`.
- **Crossing Nodes:**
  - `K-01`: **`(110, 76)`** · activation threshold `0.28`
  - `K-02`: **`(110, 176)`** · activation threshold `0.56`
  - `K-03`: **`(136, 271)`** · activation threshold `0.84`
  - Outer circle `r="8.5"`, inner dot `r="3"`. Lit state swaps to `--lomus-accent-bg` / `--lomus-accent-fg`.
- **Damped Lerp (frame-rate independent):**
  - `dt` clamped to `[0.001, 0.05]s`.
  - `factor = 1 - Math.pow(1 - 0.10, dt * 60)` (`0.10` per normalized `16.6ms` frame).
  - Snap when `Math.abs(target - current) <= 0.0004`; idle velocity decays `*= 0.88` (zeroed below `0.005`).
- **Bounded Wheel Behavior:**
  - Wheel delta clamped to `[-0.14, 0.14]` at `dy * 0.00115`.
  - **Must yield to natural page scroll** at bounds: if `(dy > 0 && target >= 0.999) || (dy < 0 && target <= 0.001)`, do **not** call `preventDefault()`.
  - Default resting preview scrub: `62%` (`0.62`).
- **Velocity-Reactive Tapered Travelling Packets** (hidden when `progress < 0.03` or reduced motion):
  - Lanes: `lnx` (`speed 0.25`, `phase 0.0`, `baseLen 0.14`), `win` (`speed 0.19`, `phase 0.34`, `baseLen 0.12`), `and` (`speed 0.15`, `phase 0.68`, `baseLen 0.10`).
  - `speedBoost = 1 + Math.min(2.6, Math.abs(vel) * 28)` → `packetTailScale = Math.min(2.4, 1 + (speedBoost - 1) * 0.55)`.
  - 4 tapered segments per lane (`stroke-linecap="round"`): `{ f: 1.0, w: 3.0, a: 0.22 }`, `{ f: 0.68, w: 4.0, a: 0.45 }`, `{ f: 0.40, w: 4.8, a: 0.72 }`, `{ f: 0.18, w: 5.5, a: 0.96 }`, plus leading bead `r="3.2"` with `stroke="var(--lomus-bg)" stroke-width="1"`.
- **Crossing Kiss Wakes:** Fire once on rising threshold crossing (`lit && lit !== prev`). Duration `540ms`, cubic ease-out, radius `8.5 → 25.5`, opacity `(1 - p) * 0.75`, `stroke="var(--lomus-cobalt)" stroke-width="1.4"`.

---

### 04 · Patchboard — `04D+Wheel` (`Coupled Gear Cascade + Wheel Detent · 1-hop`)

- **Closed `4×3` Conduit Layout (`12` tiles, `max-width: 452px`):**
  ```
  ["se", "h", "sw", "se", "v", "se", "dual", "pinch", "ne", "nw", "ne", "nw"]
  ```
  Accent flag alternates `i % 2 === 1`.
- **Interaction Contract:**
  - **Click:** `+90°` on clicked tile + `45ms`-staggered `−90°` counter-turn on orthogonal neighbors (`Manhattan distance === 1`).
  - **Wheel (`Tile Wheel` toggle, default `On`):** Accumulator threshold **`42px`**, cooldown lock **`140ms`** per tile. Scroll down → `+90°` primary / `−90°` neighbors; scroll up → `−90°` primary / `+90°` neighbors. When toggled `Off`, wheel events must pass through unobstructed to page scroll.
  - **Locked hop depth:** **`1-hop` (`45ms` stagger)** — `2-Hop Wave` in the lab was comparison-only and is **not** locked.
- **Motion:**
  - Tile rotation: `transform 380ms var(--ease-settle)`.
  - Transient click/wheel torque ring (`.is-torque::after`): `inset: 6px`, `1.5px solid var(--lomus-cobalt)`, `torqueWave 460ms var(--ease-settle) forwards` (`scale(0.76), opacity 0.85 → scale(1.06), opacity 0`).
- **Hard Purity Constraint:** **STRICTLY zero `04E` static guide circles, dial rings, corner halos, or tick halos.**

---

### 05 · Buttons — `05D-0` (`Original Conduit Perimeter Trace` + top-right corner notch)

- **4 Canonical Variants** (`height: 40px`, `0px` corners, `isolation: isolate`):
  | Variant | Surface / Ink | Border | Padding / Font |
  |---|---|---|---|
  | **Primary** | `--lomus-btn-bg` / `--lomus-btn-fg` | `1px solid var(--lomus-btn-bg)` | `0 18px` · `--font-sans 13px / 500` |
  | **Secondary** | `--lomus-bg` / `--lomus-ink` | `1px solid var(--lomus-border-strong)` | `0 18px` · `--font-sans 13px / 500` |
  | **Tertiary** | `transparent` / `--lomus-ink` | `1px solid transparent` | `0 17px 0 10px` · `--font-mono 11.5px / 500` |
  | **Icon** | `--lomus-bg` / `--lomus-ink` | `1px solid var(--lomus-border-strong)` | `40×40px` (`padding: 0`) |
- **Uniform Perimeter Trace SVG:**
  - `svg.perim` positioned `inset: -1px; width: calc(100% + 2px); height: calc(100% + 2px)`.
  - Pixel-measured `viewBox="0 0 ${w} ${h}"` updated via `ResizeObserver` (`w = round(offsetWidth) + 2`, `h = round(offsetHeight) + 2`, rect inset `0.9px`, `width = w - 1.8`, `height = h - 1.8`, `pathLength="100"`).
  - `.perim-stroke`: `fill: none`, `stroke: var(--lomus-cobalt)`, `stroke-width: 1.75`, **`vector-effect: non-scaling-stroke`**, `stroke-dasharray: 50 100`, `stroke-dashoffset: 50 → 0`, `opacity: 0 → 1`, `transition: stroke-dashoffset 440ms var(--ease-trace), opacity 180ms var(--ease-roll)`.
  - *Pointer-entry edge tracking note:* `tangent-motion-final.html` uses the fixed `<rect>` trace origin; production `#155` may start the trace from the pointer-entry edge/corner (like v1's `05A` pattern) **only** if it preserves uniform `1.75px` `non-scaling-stroke`, `440ms var(--ease-trace)`, the `90°` notch, and the `:active` detent.
- **Top-right 1A Corner Notch:** `top: 3px; right: 3px; width: 8px; height: 8px`, path `M 1 1 L 5 1 A 4 4 0 0 1 9 5 L 9 9` (`stroke-width="1.6"`), rotates `90deg` on hover over `280ms var(--ease-settle)`. Uses `--lomus-cobalt` (`--lomus-btn-fg` on Primary).
- **`:active` Press Detent:** `transform: scale(0.975)` (`90ms var(--ease-settle)`).
- **Focus Ring:** `:focus-visible { outline: 2px solid var(--lomus-focus); outline-offset: 2px; z-index: 8; }` — `2px solid var(--lomus-cobalt)` in Light/Dark (`#0755b5` / `#559bff`) and `#f4f2e8` on Cobalt Band.

---

## Explicit `DO NOT DRIFT` / Superseded List

Future agents working on `#154`, `#155`, or `web/DESIGN.md` **MUST NOT** pull from or reintroduce any item below:

- **Archived labs:** [`archive/motif-lab.html`](./archive/motif-lab.html), [`archive/tangent-motion-lab.html`](./archive/tangent-motion-lab.html), and all PNGs in [`archive/captures/`](./archive/captures/).
- **Superseded button variants:** `05D-1` (Dual-Head Tangent Kiss), `05D-2` (Notch-Detent Micro-Slide), `05D-3` (Tapered Signal Comet), `05D-4` (Pinch-Squeeze Polarity Stamp), `05D-5` (Hatch-Edge Keycap).
- **Superseded divider variants:** `02B-0` (raw v1 Hairline Conduit Draw), `02B-2` (Datum Pulse Hairline), `02B-3` (Editorial Index Double-Rule).
- **Superseded spine variants:** `03C-0` (raw un-damped scrub), `03C-2` (single Harmonic Bead Kiss).
- **Superseded patchboard features:** `04E` static guide circles, dial rings, corner halos, tick halos, and `2-Hop Wave` as default.
- **Superseded hero variants:** `01B`, `01C`, `01D`, `01E`.
- **Superseded motifs:** `05` Architectural Tetris (and `01`, `02`, `03` as primary site motif family).
- **Wrong typography & wordmark:** `Inter`, `IBM Plex Mono`, uppercase `LOMUS` (always title-case **`Lomus`** in `Funnel Display` `700`).
- **`nualt.fr/en` anti-patterns (explicitly rejected per `research/inspiration-analysis @ a248634`):**
  - `opacity: 0` LCP blockers
  - `home-loader` splash/pre-loader curtain
  - `5.15× vh` dead scroll zone
  - `193ms` layout reflow jank
  - `3` co-mounted animation runtimes
  - `75%` dimmed cobalt nav ink (always solid `#f4f2e8` on `#0755b5`)
  - AA-failing syntax highlighting tokens

## Verification Captures (Canonical)

Stored in [`captures/`](./captures/):

- `final-dark-hero-dividers.png` — Mono Dark · `01A+01F` Hero Conduit & `02B-*` Band Dividers
- `final-dark-spines.png` — Mono Dark · `03C-*` Braided Conduit Spines
- `final-light-buttons.png` — Mono Light · `05D-*` Button Systems (all 4 variants)
- `final-cobalt-band.png` — Cobalt Band (`#0755b5`) with solid `#f4f2e8` ink verification

---

## Addendum — Theme Toggle, Page Transition, Quiet Footer Control & Rough-Scroll Prompt (Locked)

> **Status:** `LOCKED — AUTHORITATIVE ADDENDUM FOR #152 / #154 / #155 / web/DESIGN.md`
>
> **Supersedes:** Earlier draft notes suggesting a `Shift+M` keyboard shortcut in `archive/toggle-motion-lab.html`. **NO keyboard shortcut (`Shift+M` omitted) exists anywhere** — motion is controlled strictly by the quiet `03A` footer control, the `04C` rough-scroll prompt, and OS `prefers-reduced-motion` when no manual override is stored.
>
> Source of truth extracted verbatim from [`archive/scroll-prompt-lab.html`](./archive/scroll-prompt-lab.html) (latest integrated reference) and [`archive/toggle-motion-lab.html`](./archive/toggle-motion-lab.html) (archived comparison lab).

### 1. Locked Picks Summary

| Slot | Locked Pick | Name | Key Verbatim Parameter |
|---|---|---|---|
| **Theme Toggle** | **`01F`** | Braided Bus Rocker | `98×36px` · `LT`/`DK` + `90°` elbow SVG (`30×22`) · `300ms settle` · `localStorage["lomus-theme"]` |
| **Page Transition** | **`02E`** | Pinch-Seam Split | `clip-path: inset(50% 0 50% 0) → inset(0 0 0 0)` · `480ms settle` · twin `1px` cobalt seam edges · `0ms` when reduced |
| **Footer Motion Control** | **`03A`** | Live Conduit Waveform → Flatline | `viewBox="0 0 58 18"` (`52×18px` rendered) · `0.08` lerp damping · `localStorage["lomus-motion"]` → OS → `"full"` |
| **Rough-Scroll Prompt UI** | **`04C`** | Pinch-Corner Specimen Card | Bottom-left · `min(302px, calc(100vw - 24px))` · `05D-0` notch · `02E` seam unfold `380ms settle` · `9000ms` auto-dismiss |
| **Acknowledgment Style** | **`ACK-1`** | Calm In-Place Confirmation + Undo | `2800ms` hold (pauses on hover/focus) · flattened strip + `Undo` + `3200ms` footer sync dot |
| **Sensitivity Preset** | **`Balanced`** | Default Heuristic Profile | `1800ms` window · burst `≥ 1900 px/s` (`+30`) · reversal `≥ 65px` (`+38`) · single-glide cap `68` · threshold `100` |
| **Keyboard Shortcut** | **NONE** | Explicit Amendment | **NO `Shift+M` or any other motion keybind anywhere** |

---

### 2. `01F` · Braided Bus Rocker (Theme Toggle)

- **Shared Placement & Sticky Header Heights:** Mounted identically in the sticky header on both `/` and `/docs`:
  - Desktop (`>= 1024px`): **`49px`**
  - Tablet (`768px – 1023px`): **`81px`**
  - Mobile (`<= 767px`): **`65px`**
- **Container & Hit Target:**
  - `button.lm-tg.tg-01f` (`type="button"`): `height: 36px; min-width: 98px; padding: 0 10px; gap: 6px; border: 1px solid var(--lomus-border-strong); background: var(--lomus-bg);` (`0px` corners; `98×36px` exceeds the `>= 32px` hit-target minimum).
  - Hover: `border-color: var(--lomus-cobalt)`.
  - `:active` press detent: `transform: scale(0.975)` (`90ms var(--ease-settle)`).
  - Transitions: `color 180ms var(--ease-roll), border-color 180ms var(--ease-roll), background 180ms var(--ease-roll), transform 90ms var(--ease-settle)`.
- **Labels (`LT` / `DK`):**
  - `aria-hidden="true"`, `--font-mono`, `9.5px`, weight `500`, `letter-spacing: 0.06em`, `line-height: 1`, `transition: color 180ms var(--ease-roll)`.
  - **Dark (`data-theme="dark"`):** `LT` = `--lomus-muted` (`#98a3b3`) · `DK` = `--lomus-ink` (`#f4f2e8`) with `text-decoration: underline; text-decoration-color: var(--lomus-cobalt); text-underline-offset: 4px;` (`#559bff`).
  - **Light (`data-theme="light"`):** `LT` = `--lomus-ink` (`#11151b`) with cobalt underline (`#0755b5`) · `DK` = `--lomus-muted` (`#505863`).
- **SVG Geometry (`viewBox="0 0 30 22"`, rendered `width: 30px; height: 22px; display: block; flex-shrink: 0`):**
  ```html
  <svg viewBox="0 0 30 22" aria-hidden="true">
    <path d="M 6 6 H 13 A 2 2 0 0 1 15 8 V 14 A 2 2 0 0 0 17 16 H 24"
          fill="none" stroke="var(--lomus-border-strong)" stroke-width="1.4"
          vector-effect="non-scaling-stroke"/>
    <path class="bus-preview"
          d="M 6 6 H 13 A 2 2 0 0 1 15 8 V 14 A 2 2 0 0 0 17 16 H 24"
          fill="none" stroke="var(--lomus-cobalt)" stroke-width="1.6"
          vector-effect="non-scaling-stroke"/>
    <circle cx="6" cy="6" r="1.5" fill="var(--lomus-guide)"/>
    <circle cx="24" cy="16" r="1.5" fill="var(--lomus-guide)"/>
    <circle class="bus-node" cx="24" cy="16" r="3.4" fill="var(--lomus-cobalt)"/>
  </svg>
  ```
- **Hover & Toggle Travel Choreography:**
  - Hover preview stroke `.bus-preview`: `opacity: 0 → 0.45` (`transition: opacity 200ms var(--ease-roll)`).
  - Cobalt bus node `.bus-node`: `transition: cx 300ms var(--ease-settle), cy 300ms var(--ease-settle)`:
    - Light (`data-theme="light"`): `cx: 6px; cy: 6px;`
    - Dark (`data-theme="dark"`): `cx: 24px; cy: 16px;`
  - *Implementation note:* The visual rail is the exact `90°` elbow path above; the lab animates straight CSS `cx`/`cy` between `(6, 6)` and `(24, 16)` in `300ms var(--ease-settle)`. Production may animate the node along the `90°` elbow path (or via `cx`/`cy`) provided it keeps the exact endpoints, `300ms var(--ease-settle)`, and `0ms` instant snap under `data-motion="reduced"`.
- **ARIA Attributes:**
  - `aria-label="Route theme bus between LT and DK"`
  - `aria-pressed="false"` in Dark · `aria-pressed="true"` in Light (matches lab `String(nextTheme === "light")`).
  - Focus ring: global `:focus-visible { outline: 2px solid var(--lomus-focus); outline-offset: 2px; z-index: 20; }`.
- **Persistence, OS Default & Zero-FOUC Inline `<head>` Script:**
  - Storage key: **`localStorage["lomus-theme"]`** (`"light"` | `"dark"`).
  - Default precedence when absent: OS `window.matchMedia("(prefers-color-scheme: dark)")` → `"dark"` if matched, else **`"light"` fallback**.
  - Production **must** run a synchronous inline script in `<head>` (before CSS paint / first render) setting both `data-theme` and `data-surface` on `<html>` to guarantee **zero FOUC**. *(Note: `scroll-prompt-lab.html` and `toggle-motion-lab.html` initialized `state.theme = "dark"` purely for lab display.)*

---

### 3. `02E` · Pinch-Seam Split (Page Transition)

- **Trigger:** Fired whenever `01F` switches theme polarity (`dark ↔ light`).
- **Duration & Easing:** **`480ms`** · **`cubic-bezier(0.22, 1, 0.36, 1)`** (`--ease-settle`).
- **View Transition Rules:**
  ```css
  ::view-transition-old(root),
  ::view-transition-new(root) {
    animation: none;
    mix-blend-mode: normal;
    display: block;
  }
  ::view-transition-old(root) { z-index: 1; }
  ::view-transition-new(root) { z-index: 2; }
  ```
- **Choreography (`document.startViewTransition` path):**
  1. Swap `data-theme` and `data-surface` inside the `startViewTransition` callback.
  2. Animate `::view-transition-new(root)` from `{ clipPath: "inset(50% 0 50% 0)" }` → `{ clipPath: "inset(0 0 0 0)" }` (`duration: 480`, `easing: "cubic-bezier(0.22, 1, 0.36, 1)"`).
  3. Mount twin transient seam edges (`.vt-seam-edge`) inside `#vtOverlayLayer` (`position: fixed; inset: 0; z-index: 9999; pointer-events: none; overflow: hidden;`):
     - CSS: `position: fixed; left: 0; right: 0; height: 1px; background: var(--lomus-cobalt); top: 50%; will-change: transform, opacity;`
     - Top edge: `translateY(0), opacity: 1` → `translateY(-vh/2 px), opacity: 0.2` (`480ms`, `cubic-bezier(0.22, 1, 0.36, 1)`, `fill: "forwards"`).
     - Bottom edge: `translateY(0), opacity: 1` → `translateY(+vh/2 px), opacity: 0.2` (`480ms`, `cubic-bezier(0.22, 1, 0.36, 1)`, `fill: "forwards"`).
- **Fallback (browsers without `document.startViewTransition`):** Apply `data-theme` / `data-surface` directly, run the twin `.vt-seam-edge` animations, and clear `#vtOverlayLayer` after `540ms`.
- **Concurrency & Zero Leftover Overlays:** Maintain a monotonic `transitionRunId`; cancel prior cleanup timers and empty `#vtOverlayLayer` before every transition, in `vt.finished.finally(...)`, and via a safety timeout (`700ms`). If `startViewTransition` throws, apply theme directly and return.
- **Reduced Motion (MANDATORY):** When `<html data-motion="reduced">`, perform a **`0ms` instant snap** — apply theme directly, clear overlays, and skip both `startViewTransition` and `.vt-seam-edge` creation.

---

### 4. `03A` · Live Conduit Waveform → Flatline (Quiet Footer Control)

- **Placement:** Quiet right side of the site footer colophon (`#realFooter`), never in the sticky header or floating chrome.
- **Container & Hit Target:**
  - `button.m-ctrl-03a.m-ctrl-03a--quiet` (`type="button"`): `height: 32px; padding: 0 8px; gap: 8px; border: 1px solid transparent; display: inline-flex; align-items: center; flex-shrink: 0;`
  - Hover: `border-color: var(--lomus-border-strong); background: var(--lomus-soft-fill);` (`transition: border-color 160ms var(--ease-roll), background 160ms var(--ease-roll)`).
- **SVG Geometry:**
  - `viewBox="0 0 58 18"`, rendered `width: 52px; height: 18px` in the integrated footer (`scroll-prompt-lab.html`; `58px` in earlier `toggle-motion-lab.html`).
  - Path: `<path data-wave-path="footer" d="M 1 9 H 57" fill="none" stroke="var(--lomus-cobalt)" stroke-width="1.4" stroke-linecap="square" vector-effect="non-scaling-stroke"/>` (`stroke-width="1.5"` inside the `04C` offer prompt; `1.6` at `42×16px` inside `ACK-1`).
- **Waveform & Flatline Damping Math (verbatim from `scroll-prompt-lab.html`):**
  - Initial amplitude: `waveAmp = state.motion === "full" ? 4.2 : 0`.
  - Per-frame target & exponential damping:
    ```js
    const targetAmp = reduced ? 0 : 4.2;
    waveAmp += (targetAmp - waveAmp) * (reduced ? 1 : 0.08);
    ```
  - Flatline snap when `waveAmp < 0.05`: `d = "M 1 9 H 57"`.
  - Active wave path (`x = 1, 3, ..., 57`, `t` in elapsed seconds):
    ```js
    const norm = (x - 1) / 56;
    const env = Math.sin(norm * Math.PI);
    const y = 9 + Math.sin(norm * Math.PI * 3.5 - t * 3.2) * waveAmp * env;
    ```
- **Quiet Cue Label (`.wave-cue`):**
  - `--font-mono`, `9px`, weight `500`, `letter-spacing: 0.05em`, uppercase, `color: var(--lomus-cobalt)`, `white-space: nowrap`.
  - At rest (`.m-ctrl-03a--quiet`): `opacity: 0.72`; on `:hover` / `:focus-visible`: `opacity: 1` (`transition: opacity 160ms var(--ease-roll)`).
  - Copy: `MOTION · LIVE` (`full`) / `MOTION · STILL` (`reduced`).
- **Global DOM Attribute & Precedence:**
  - Attribute: `<html data-motion="full" | "reduced">`.
  - Precedence: `localStorage["lomus-motion"]` (`"full"` | `"reduced"`, manual override) → OS `window.matchMedia("(prefers-reduced-motion: reduce)")` → **`"full"`**.
  - **Live OS sync:** Attach `addEventListener("change", ...)` on the `(prefers-reduced-motion: reduce)` media query. When **no** manual `localStorage["lomus-motion"]` override is stored, update `data-motion` immediately when the OS setting changes; when a manual override exists, preserve the manual setting.
- **Footer Cobalt Sync Pulse (when flipped via `04C` prompt or `Undo`):**
  - Adds `.is-synced` to `.real-footer` (`border-top-color: var(--lomus-cobalt)`).
  - Reveals `.footer-sync-note` (`opacity: 0 → 1`, `220ms var(--ease-roll)`) containing a `6×6px` cobalt dot (`border-radius: 9999px; background: var(--lomus-cobalt);`) + text `"Still mode on · Lives here"` (when confirming `04C`) or `"Restored · Lives here"` (when clicking `Undo`). Clears automatically after **`3200ms`**.
- **ARIA & Reduced-Motion Scope:**
  - `aria-label="Toggle motion preference"` (no shortcut mentioned in label or `title`).
  - `aria-pressed="false"` when `full` · `aria-pressed="true"` when `reduced`.
  - When `html[data-motion="reduced"]`, set `scroll-behavior: auto` and clamp CSS animations/transitions to `0.001ms !important` with `0ms` delay (`animation-iteration-count: 1 !important`).
  - **NO keyboard shortcut / NO `Shift+M` keybind anywhere.**

---

### 5. `04C` · Pinch-Corner Specimen Card (Rough-Scroll Prompt)

- **Anchor & Dimensions:**
  - `position: fixed; left: 16px; bottom: 12px;` in production *(note: `scroll-prompt-lab.html` offsets `bottom: calc(var(--summary-h) + 12px)` solely to clear its `42px` lab-only picks bar; use `calc(12px + env(safe-area-inset-bottom))` in production)*.
  - `width: min(302px, calc(100vw - 24px));`
  - `0px` structural border-radius, `0` shadow, `0` blur, `0` backdrop dim.
  - `background: var(--lomus-surface); border: 1px solid var(--lomus-border-strong); padding: 12px 14px 13px; display: flex; flex-direction: column; gap: 9px; overflow: hidden;`
- **Top-Right Cobalt Corner Notch (`05D-0` echo):**
  - `position: absolute; top: 4px; right: 4px; width: 9px; height: 9px; color: var(--lomus-cobalt); pointer-events: none;`
  - SVG `viewBox="0 0 10 10"`: `<path d="M 1 1 L 5 1 A 4 4 0 0 1 9 5 L 9 9" stroke="currentColor" stroke-width="1.6" fill="none"/>`.
- **`02E`-Echo Horizontal Seam Unfold / Retract:**
  - `transform-origin: left bottom;`
  - Enter (`lp04cIn`, **`380ms var(--ease-settle) forwards`**): `from { opacity: 0; clip-path: inset(48% 0 48% 0); } to { opacity: 1; clip-path: inset(0 0 0 0); }`
  - Exit (`lp04cOut`, **`280ms var(--ease-settle) forwards`**): `from { opacity: 1; clip-path: inset(0 0 0 0); } to { opacity: 0; clip-path: inset(48% 0 48% 0); }` (unmounted after `320ms`, or `10ms` when reduced).
- **Exact Live Copy Strings (`PROMPTS[2]` in `scroll-prompt-lab.html`):**
  - Index eyebrow (`.lp-sub`): **`MOTION`** (`--font-mono`, `9.5px`, `letter-spacing: 0.04em`, uppercase, `--lomus-muted`)
  - Headline (`.lp-copy`): **`Short on time? Keep the page still.`** (`--font-sans`, `12.5px`, `line-height: 1.38`, `--lomus-ink`)
  - Embedded `03A` primary button (`[data-prompt-toggle]`): **`Go still`** (`aria-label="Turn on reduced motion (Go still)"`, live `03A` wave SVG `stroke-width="1.5"`)
  - Dismiss button (`.lp-dismiss`, `[data-prompt-dismiss]`): **`Keep moving`** (`min-width: 32px; height: 32px; padding: 0 7px; border: 1px solid transparent;`, `aria-label="Keep moving and dismiss"`)
  - *(Note: the static mini anatomy preview inside `scroll-prompt-lab.html`'s gallery card abbreviated the headline to `"Short on time? Stay still."`; production uses the **live** `PROMPTS` strings verbatim above.)*
- **Auto-Dismiss Countdown Hairline Bar:**
  - `.lp-progress`: `position: absolute; left: 0; right: 0; bottom: 0; height: 2px; background: var(--lomus-border); pointer-events: none;`
  - `.lp-progress > i`: `display: block; height: 100%; width: 100%; background: var(--lomus-cobalt); transform-origin: left center; will-change: transform;`
  - Offer duration: **`9000ms`** (`dt` clamped to `[0, 80]` ms per tick; scales via `scaleX(remainingMs / totalMs)`).
  - **Pause on hover/focus:** pauses on `mouseenter` and `focusin`; resumes on `mouseleave` and `focusout` (when `!el.contains(e.relatedTarget)`).
  - Expiring unhandled closes with `markDismissed: true` (sets `sessionStorage["lomus-scroll-prompt-seen"] = "1"`).
- **Non-Blocking Accessibility:**
  - Wrapper `#livePromptRoot`: `position: fixed; inset: 0; pointer-events: none; z-index: 88; aria-live="polite";`
  - Card: `<aside class="lp lp-04c" role="status" aria-live="polite" data-prompt-code="04C">` with `pointer-events: auto`.
  - Non-modal, no backdrop, **never steals focus**, **never blocks scrolling**.
- **Mobile `390px` Responsive Rule:**
  - `width: min(302px, calc(100vw - 24px))` anchored `left: 16px` (`318px` right edge — clears `390px` viewport cleanly with `72px` right margin; on ultra-narrow viewports `< 342px`, shift `left: 12px` for symmetric `12px` gutters).
  - Action row uses `display: flex; align-items: center; justify-content: space-between; gap: 8px; flex-wrap: wrap;` so `Go still` and `Keep moving` never collide or clip.

---

### 6. `ACK-1` · Calm In-Place Confirmation + Undo

- **Trigger:** User clicks `Go still` inside `04C`.
- **State Transition:**
  1. Call `applyMotion("reduced", "MANUAL", { fromPrompt: true })` → sets `<html data-motion="reduced">`, persists `localStorage["lomus-motion"] = "reduced"`, clears any active `02E` overlays, updates footer `03A` to flatline (`MOTION · STILL`), and triggers the `3200ms` cobalt footer sync note (`"Still mode on · Lives here"`).
  2. Set `sessionStorage["lomus-scroll-prompt-seen"] = "1"`.
  3. Replace card content in place with `.lp-04c.is-ack`.
- **Flattened Specimen Strip Style (`.lp-04c.is-ack`):**
  - `gap: 6px; padding: 9px 12px 11px;` (keeps `.corner-notch` and `.lp-progress` countdown bar).
  - Static flatline SVG: `viewBox="0 0 58 18"`, `width: 42px; height: 16px; flex-shrink: 0;`, `<path d="M 1 9 H 57" fill="none" stroke="var(--lomus-cobalt)" stroke-width="1.6" stroke-linecap="square" vector-effect="non-scaling-stroke"/>`.
- **Exact Copy & Controls:**
  - Message: **`STILL · Toggle anytime in footer`** (`font-size: 12px`, `var(--lomus-ink)`).
  - Undo button (`.lp-undo`, `[data-prompt-undo]`): **`Undo`** (`height: 32px; padding: 0 10px; --font-mono 9.5px / 500 / 0.05em uppercase; color: var(--lomus-cobalt); border: 1px solid var(--lomus-cobalt); background: var(--lomus-cobalt-soft);`, hover swaps to `--lomus-accent-bg` / `--lomus-accent-fg`; `aria-label="Undo reduced motion and restore full motion"`).
- **Hold Duration & Hover/Focus Pause:** **`2800ms`** (`ACK-1.holdMs = 2800`); pauses countdown on hover/focus identically to the offer phase.
- **`Undo` Behavior:** Calls `applyMotion("full", "DEFAULT", { fromPrompt: true })` (sets `<html data-motion="full">`, removes `localStorage["lomus-motion"]`, restores footer `03A` wave + `MOTION · LIVE`, triggers `3200ms` footer sync note **`"Restored · Lives here"`**), and immediately unmounts the prompt.
  - *Implementation nuance:* If the user's OS has `prefers-reduced-motion: reduce`, removing `localStorage["lomus-motion"]` restores full motion for the current session and reverts to OS-reduced on next reload — intentional in the lab; preserve or explicitly decide in `#155` if session-long `"full"` override is preferred.
- **Retraction:** When `2800ms` expires, retracts back into the horizontal seam via `.is-exiting` (`lp04cOut`: `280ms var(--ease-settle)`, or `10ms` when reduced) and empties `#livePromptRoot`.

---

### 7. `Balanced` Rough-Scroll Detection Heuristic (Verbatim)

Extracted verbatim from `PRESETS.balanced` and `processScrollDelta()` in [`archive/scroll-prompt-lab.html`](./archive/scroll-prompt-lab.html):

```js
const STORAGE_KEY = "lomus-motion";
const SESSION_SEEN_KEY = "lomus-scroll-prompt-seen";

const BALANCED = {
  label: "Balanced",
  windowMs: 1800,         // rolling time window (ms)
  burstVel: 1900,         // minimum velocity (px/s) for a flick burst
  minBurstDelta: 150,     // burst gate uses minBurstDelta * 0.45 = 67.5px
  reversalMinDelta: 65,   // prior direction travel >= 65px; opposite step >= 65 * 0.45 = 29.25px
  pointsPerBurst: 30,     // score per counted burst in window
  pointsPerReversal: 38,  // score per counted reversal in window
  singleGlideCap: 68,     // monotonic glide (0 reversals) capped below threshold
  threshold: 100          // triggers prompt when score >= 100
};
```

#### Reference Pseudocode

```js
// Scroll listener MUST be { passive: true }
function onScroll() {
  const now = performance.now();
  const y = window.scrollY;
  const dy = y - lastY;
  const dt = now - lastT;
  lastY = y;
  lastT = now;

  if (now < programmaticIgnoreUntil) return; // anchor jumps ignore for +1100ms
  processScrollDelta(dy, dt, now);
}

function processScrollDelta(dy, dtMs, now) {
  if (Math.abs(dy) < 2) return;
  const dt = Math.max(8, dtMs);
  const vel = (Math.abs(dy) / dt) * 1000;
  speed = vel;

  const dir = dy > 0 ? 1 : -1;
  if (lastDir === dir) {
    lastDirDelta += Math.abs(dy);
  } else {
    if (
      lastDir !== 0 &&
      lastDirDelta >= BALANCED.reversalMinDelta &&
      Math.abs(dy) >= BALANCED.reversalMinDelta * 0.45
    ) {
      reversals.push({ t: now });
    }
    lastDir = dir;
    lastDirDelta = Math.abs(dy);
  }

  const isBurst =
    vel >= BALANCED.burstVel &&
    Math.abs(dy) >= BALANCED.minBurstDelta * 0.45;
  if (isBurst && now - lastBurstTime >= 95) {
    bursts.push({ t: now, dir });
    lastBurstTime = now;
  }

  evaluateHeuristic(now);
}

function evaluateHeuristic(now) {
  const cutoff = now - BALANCED.windowMs;
  bursts = bursts.filter((b) => b.t >= cutoff);
  reversals = reversals.filter((r) => r.t >= cutoff);

  let rawScore =
    bursts.length * BALANCED.pointsPerBurst +
    reversals.length * BALANCED.pointsPerReversal;

  // False-positive guard: single smooth monotonic glide cannot trigger
  if (reversals.length === 0) {
    rawScore = Math.min(rawScore, BALANCED.singleGlideCap);
  }
  score = Math.min(100, rawScore);

  if (score >= BALANCED.threshold && isArmed()) {
    sessionStorage.setItem(SESSION_SEEN_KEY, "1"); // max 1x/session
    mountPrompt04C();
  }
}

// Eligibility gates: ALL must pass
function isArmed() {
  if (activePrompt) return false;                                 // already visible
  if (document.documentElement.dataset.motion === "reduced") return false; // already reduced
  if (localStorage.getItem(STORAGE_KEY) !== null) return false;   // manual override exists
  if (sessionStorage.getItem(SESSION_SEEN_KEY) === "1") return false; // max 1x/session
  return true;
}

// Anchor / programmatic jump guard
document.querySelectorAll('a[href^="#"]').forEach((a) => {
  a.addEventListener("click", () => {
    programmaticIgnoreUntil = performance.now() + 1100;
  });
});

// Idle decay (inside rAF when now - lastT > 160ms):
// speed *= 0.86; if (speed < 8) speed = 0; prune bursts/reversals to now - 1800.
```

---

### 8. Ground-Truth Visual Captures & Archived Reference Labs

Stored in [`captures/`](./captures/):

- [`captures/prompt-04c-live.png`](./captures/prompt-04c-live.png) — Mono Dark · **live `04C` Pinch-Corner Specimen Card** anchored bottom-left with `05D-0` cobalt corner notch, live `03A` wave, `Go still` / `Keep moving`, and countdown hairline bar.
- [`captures/prompt-ack-1-reduced.png`](./captures/prompt-ack-1-reduced.png) — Mono Dark · **live `ACK-1` confirmation strip** (`flatline` + message + `Undo` + countdown bar). *(Captured while `04A` was active in the lab; `04C`'s `ACK-1` strip uses the same flatline + `Undo` pattern plus `04C`'s corner notch and `"STILL · Toggle anytime in footer"` copy.)*
- [`captures/toggle-01f-03a-light-cobalt.png`](./captures/toggle-01f-03a-light-cobalt.png) — Mono Light + solid Cobalt Band (`#0755b5` / `#f4f2e8` ink) · **`01F` Braided Bus Rocker** in header (`LT` active) and **`03A` footer control** with cobalt sync dot.
- [`captures/prompt-mobile-390.png`](./captures/prompt-mobile-390.png) — Mobile `390px` layout verification showing `01F` in the `65px` mobile header and bottom-inset prompt behavior. *(Captured while `04A` was active in the lab; `04C` shares the exact `calc(100vw - 24px)` responsive width cap and wrapped action row.)*

Archived exploratory labs (reference only — **do not implement unpicked options**):

- [`archive/scroll-prompt-lab.html`](./archive/scroll-prompt-lab.html) — Latest integrated reference lab (`01F` + `02E` + `03A` + `04C` + `ACK-1` + `Balanced`, zero keybind).
- [`archive/toggle-motion-lab.html`](./archive/toggle-motion-lab.html) — Earlier 19-option toggle/transition/footer-control comparison lab (contains superseded `Shift+M` keybind — **ignored**).

---

### 9. Production Implementation Rule

`archive/scroll-prompt-lab.html` and `archive/toggle-motion-lab.html` specify exact **geometry, visuals, copy, timings, state machine, and heuristics** — production `web/` implements them cleanly using the locked stack (`#154`) with proper lifecycle cleanup, zero global un-cleaned `rAF`/timer leaks, zero FOUC `<head>` theme script, and strict adherence to `data-motion="reduced"`. Do **not** copy-paste lab `<script>` blocks verbatim.

---

### 10. Rejected / Do-Not-Implement List

Future agents **MUST NOT** implement or reintroduce any of the following:

- **Rejected Theme Toggles:** `01A`, `01B`, `01C`, `01D`, `01E`, `01G`
- **Rejected Page Transitions:** `02A`, `02B`, `02C`, `02D`, `02F`
- **Rejected Footer Motion Controls:** `03B`, `03C`, `03D`, `03E`, `03F`
- **Rejected Rough-Scroll Prompts:** `04A`, `04B`, `04D`, `04E`, `04F`
- **Rejected Acknowledgment Styles:** `ACK-2`, `ACK-3`
- **Rejected Default Sensitivity Presets:** `Strict` and `Sensitive` as defaults *(default is strictly **`Balanced`**)*
- **Rejected Keyboard Shortcuts:** **`Shift+M`** and **any other keyboard shortcut** for toggling motion
