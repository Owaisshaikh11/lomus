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
