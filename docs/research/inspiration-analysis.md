# Inspiration Website Reverse-Engineering Report: `nualt.fr/en` (December 2026)

> **Scope:** Ground-truth primary-source reverse-engineering of [`https://nualt.fr/en`](https://nualt.fr/en) ([Awwwards listing](https://www.awwwards.com/sites/nualt), HTTP/2 200, no login/CAPTCHA/Turnstile) plus the owner's local 60 fps scroll recording (`~/Videos/nu-alt-inspiration.mp4`, `1896×1030`, `34.13 s`, H.264) and the site's publicly linked [`nualt/responsive-motion`](https://github.com/nualt/responsive-motion) repository.  
> **Decision Status:** Research input for downstream curation tickets under map [Map: Lomus Showcase Website, Brand Identity & Docs](https://github.com/Owaisshaikh11/lomus/issues/144) — specifically visual/motion curation (dark-theme derivation, motion language, quiet toggle) and single-page IA / `/docs` structure.  
> **Method & Separation:** **Observed Facts** (§1–§5) are separated strictly from **Design Interpretation** (§6) and **Anti-Patterns & Agency-Specific Pieces to Skip** (§7). Every measurement was captured on exact full browser viewports (never half-tiled) on **2026-12-24** using `dembrandt 0.49.0`, `@playwright/cli 0.1.27` (Chromium headless), `chrome-devtools` MCP (DOM/network/performance trace `NAVIGATION_0`), `ffmpeg`/`ffprobe`, and direct inspection of downloaded CSS/JS/SVG bundles.

---

## Executive Summary

| Dimension | Ground-Truth Finding |
| :--- | :--- |
| **Application Stack** | Next.js `16.3.3` · React `19.3.0-canary` · Turbopack · Tailwind CSS v4 · Radix UI · Payload CMS · `c15t` consent manager · `z.nualt.fr` exception autocapture |
| **Visual Polarity** | Strict duotone **light-only** (`color-scheme: only light`): cobalt `#0755b5` & warm cream `#f4f2e8`, zero drop shadows, crisp `1px` borders, `0px` buttons/grid, `16px` browser frames, `9999px` badges |
| **Typography** | `Yellix` (commercial paid — **do not copy**), `Geist Pixel` (SIL OFL-1.1), `Inter` (variable 100–900), `IBM Plex Mono`, `Geist Mono` (**6 preloaded `.woff2` files**) |
| **Motion & Graphics** | `gsap 3.15.0` (`ScrollTrigger`, `SplitText`, `CustomEase`) + `lenis 1.3.23` + Framer Motion / Motion co-mounted; **no** Three.js, WebGL, Lottie, Rive, or `<video>`; **2 × 2D `<canvas>`** + **52 inline `<svg>`** (923 nodes) |
| **Core Web Vitals (`1440×900`)** | **TTFB `88 ms`** · **LCP `5,195 ms` lab / `6,151 ms` field CrUX (POOR)** — **`5,108 ms` (98.3%) render delay** · CLS `0.00` lab / `0.05` field · INP `65 ms` field · **`193 ms` forced reflow** |
| **Best Transferable Craft** | Flat `1px` architectural grid, `.on-blue` polarity swap, isometric layer storytelling, `MethodFlow` hex→node→pixel canvas, native `<details name>` dotted FAQ, `8×8px` compositor pixel-hover buttons, hatched-shadow OS browser frame, Tetris block motif, and `responsive-motion` format-vs-machine degradation model |
| **Top Anti-Patterns** | Preloader/failsafe-blocked LCP (`opacity: 0` + `4 s`/`6 s` failsafes), `193 ms` GSAP/ScrollTrigger forced reflows, 3 overlapping motion libraries, redundant mono font preloads, commercial `Yellix`, `c15t` consent variable bloat, AA-failing code syntax tokens on cream, and `color-scheme: only light` |

---

## 1. Observed Facts — Palette, Tokens & Light Anchors

*Sources: `dembrandt 0.49.0` (`2026-12-24T17:44:42.180Z`, run at `1920×1080`), downloaded CSS `2fm3o2sw88e0l.css`, live computed styles (`1440×900`), and `<head>` metadata.*

### 1.1 Core Site Tokens vs. `c15t` Consent Bloat

`dembrandt` extracted 126 color CSS custom properties, **most of which belong to the `c15t` cookie-consent widget** (e.g., `--consent-banner-*`, `--consent-dialog-*`, `--tabs-*`, `--accordion-*`, `--c15t-*`). The actual `nualt.fr` site palette reduces to **four core colors plus `color-mix()` derivatives**:

| Token | Value | OKLCH / LCH (`dembrandt`) | Role on `nualt.fr/en` |
| :--- | :--- | :--- | :--- |
| `--blue` | `#0755b5` (`rgb(7, 85, 181)`) | `oklch(46.78% 0.167 257.87)` · `lch(36.67% 58.6 279.29)` | Primary cobalt ink on cream; `.on-blue` band background; `1px` borders; custom SVG cursors (`count: 197`) |
| `--ivory` | `#f4f2e8` (`rgb(244, 242, 232)`) | `oklch(96.00% 0.013 97.44)` · `lch(95.44% 5.14 96.40)` | Primary warm-cream surface; `.on-blue` inverse ink; `<meta name="theme-color" content="#F4F2E8">` (`count: 95`) |
| `--background-secondary` | `#f5f0e6` (`rgb(245, 240, 230)`) | `oklch(95.63% 0.014 84.58)` · `lch(94.98% 5.52 84.98)` | Slightly warmer cream secondary surface / `--cta-grid-shade` / code-preview background |
| `--foreground-muted` | `#326daa` (`rgb(50, 109, 170)`) | `oklch(52.53% 0.114 251.55)` · `lch(44.39% 39.16 264.57)` | Muted steel-cobalt body ink (FAQ `<details><p>` answers, secondary descriptions; `count: 18`) |
| `--guide-color` | `color-mix(in srgb, var(--foreground) 40%, transparent)` | — | Structural hairlines/guides; swaps to `40%` `--ivory` under `.on-blue` |
| `nav-surface` muted (on-blue) | `color-mix(in srgb, var(--ivory) 75%, var(--background))` ≈ `#b9cbdb` | — | Muted nav ink when `html[data-nav-on-blue]` or `[data-nav-start-blue]` is active |
| Declared polarity | `color-scheme: only light` | — | Explicitly suppresses browser auto-darkening (no dark theme ships on `nualt.fr`) |

### 1.2 Polarity Swap Mechanics (`.on-blue`)

Verbatim from `2fm3o2sw88e0l.css`:

```css
html[data-nav-on-blue] .nav-surface,
.nav-surface[data-nav-start-blue],
.on-blue {
  --background: var(--blue);
  --foreground: var(--ivory);
  --foreground-inverse: var(--blue);
  --guide-color: color-mix(in srgb, var(--ivory) 40%, transparent);
}
html[data-nav-on-blue] .nav-surface,
.nav-surface[data-nav-start-blue] {
  --foreground-muted: color-mix(in srgb, var(--ivory) 75%, var(--background));
}
```

### 1.3 Live Code-Preview Syntax Tokens (`#contact`)

Verified live via `getComputedStyle()` on `#contact` `IBM Plex Mono` spans — these are exact **GitHub Light** syntax colors (explaining `dembrandt`'s `#24292e` count of 29):

| Syntax Role | Hex / RGB | Sample Tokens |
| :--- | :--- | :--- |
| Keywords & operators | `#d73a49` (`rgb(215, 58, 73)`) | `type`, `=`, `:`, `?:`, `export`, `async`, `function`, `if`, `??`, `>`, `return` |
| Type / function identifiers | `#6f42c1` (`rgb(111, 66, 193)`) | `Project`, `contactNualt`, `warn` |
| Properties & parameters | `#e36209` (`rgb(227, 98, 9)`) | `name`, `email`, `message`, `monthlyBill`, `plugins`, `project` |
| Primitive types & numbers | `#005cc5` (`rgb(0, 92, 197)`) | `string`, `number`, `0`, `40`, `30` |
| String literals | `#032f62` (`rgb(3, 47, 98)`) | `"That's a lot for a website."`, `"That's a lot of plugins."`, `"in your repo"` |
| Punctuation & plain text | `#24292e` (`rgb(36, 41, 46)`) | `{`, `}`, `(`, `console.`, `code:` |

### 1.4 Measured WCAG 2.x Contrast Ratios

Calculated programmatically (and cross-checked against `dembrandt` WCAG output):

| Foreground | Background | Ratio | WCAG AA Normal (4.5:1) | WCAG AAA Large (4.5:1) | Notes |
| :--- | :--- | :---: | :---: | :---: | :--- |
| `#0755b5` (`--blue`) | `#f4f2e8` (`--ivory`) | **6.29:1** | Pass | Pass | Matches `dembrandt` verbatim; primary text & display |
| `#0755b5` (`--blue`) | `#f5f0e6` (`--background-secondary`) | **6.21:1** | Pass | Pass | Secondary warm-cream surface |
| `#326daa` (`--foreground-muted`) | `#f4f2e8` (`--ivory`) | **4.79:1** | Pass | Pass | FAQ answer text (`15px / 24px`) |
| `#326daa` (`--foreground-muted`) | `#f5f0e6` (`--background-secondary`) | **4.74:1** | Pass | Pass | Passes AA normal |
| `#b9cbdb` (75% ivory on blue) | `#0755b5` (`--blue`) | **4.24:1** | **Fail** | Pass (large only) | Muted nav ink falls `0.26` short of AA normal |
| `#d73a49` (code keyword) | `#f5f0e6` | **4.03:1** | **Fail** | — | GitHub Light keyword token on warm cream |
| `#e36209` (code property) | `#f5f0e6` | **3.07:1** | **Fail** | — | GitHub Light property token on warm cream |
| `#6f42c1` (code ident) | `#f5f0e6` | **5.73:1** | Pass | — | — |
| `#005cc5` (code type/num) | `#f5f0e6` | **5.54:1** | Pass | — | — |
| `#032f62` (code string) | `#f5f0e6` | **11.65:1** | Pass | — | — |
| `#24292e` (code punct) | `#f5f0e6` | **12.91:1** | Pass | — | — |

### 1.5 Elevation, Borders & Radii

- **Drop shadows:** **Zero** (`box-shadow: none` site-wide). `dembrandt` logged only `rgb(7, 85, 181) 0px 0px 0px 1px inset` (`count: 2`) on the `c15t` consent primary button. Depth on `nualt.fr` is conveyed exclusively through flat `1px` borders, polarity flips, isometric line drawings, and diagonal `135deg` hatch offset planes.
- **Border radii:** `0px` for buttons, grid cells, FAQ containers, and structural blocks; `16px` (`rounded-2xl`, `count: 4`) for browser-window frames; `9999px` (`count: 6`) for pill badges.

### 1.6 Dark-Theme Derivation Anchors (Design Input for Visual Curation)

Because `nualt.fr/en` is **light-only**, Lomus's visual curation ticket needs concrete anchors rather than guessing from screenshots:
1. **Anchor hue & temperature:** Warm paper neutral (`oklch(96% 0.013 97.4)` — yellow-warm ivory, *not* pure `#fff`) paired with vivid cobalt ink (`oklch(46.8% 0.167 257.9)` — *not* neon cyan or flat `#00f`). Keep that exact hue pairing axis (`~97°` warm neutral vs `~258°` cobalt) when lifting luminance polarity into dark mode so light and dark feel like **one system**.
2. **Avoid naive invert or pure `#000`:** Swap the structural polarity semantically (`--surface`, `--surface-secondary`, `--ink`, `--ink-muted`, `--accent-surface`, `--guide-color`) instead of CSS `invert()`. Pair deep midnight-cobalt/slate-ink ground with warm ivory primary ink (`>= 7:1` contrast) and cobalt structural bands whose darkness/chroma sit comfortably next to the dark surface without glowing neon.
3. **Declare `color-scheme: light dark`:** Do **not** copy `color-scheme: only light`. Native form controls, scrollbars, and browser UI must honor both themes cleanly.
4. **Fix syntax & muted-ink contrast from day one:** Do not port `nualt`'s `4.24:1` muted nav mix or GitHub Light `#e36209` (`3.07:1`) / `#d73a49` (`4.03:1`) onto warm cream; pick dual AA-passing code themes (e.g., Expressive Code / Shiki dual light+dark themes calibrated for `>= 4.5:1` against `--surface-secondary`).

---

## 2. Observed Facts — Typography, Scale & Licensing Audit

*Sources: `2pzk6didr3r_7.css`, `0xj_whquillqu.css`, `2fm3o2sw88e0l.css`, `dembrandt DESIGN.md`, Displaay Type Foundry, Vercel Geist Pixel release.*

### 2.1 Font Families, Preloads & Licensing

| Family | Weights / Subsets | Preloaded? | Role | License | Safe for Lomus? |
| :--- | :--- | :---: | :--- | :--- | :---: |
| **`yellix`** (`Yellix_Regular`) | `400` (`ascent-override: 81.59%`, `descent-override: 18.41%`, `line-gap-override: 20.02%`) | Yes | Display headings (`h1`/`h2`/`h3`), card titles, hero statements | **Commercial paid** (Displaay Type Foundry, Martin Vácha) | **NO — do not copy** |
| **`geistPixel`** | `400`, Latin + LatinExt (2 `.woff2` files) | Yes | Pixelated accents, oversized FAQ numerals (`01`, `02`, …) | **SIL OFL-1.1** (Vercel; 5 styles: Square/Circle/Grid/Triangle/Line) | **Yes** |
| **`Inter`** | Variable `100 900` (7 unicode-range subsets) | Yes | Body prose, navigation, buttons, UI labels | **SIL OFL-1.1** | **Yes** |
| **`IBM Plex Mono`** | `400` | Yes | Typing code preview in `#contact` | **SIL OFL-1.1** | **Yes** |
| **`Geist Mono`** | `400`, `500` (6 unicode-range subsets per weight) | Yes | Loaded globally in `0xj_whquillqu.css` (redundant alongside `IBM Plex Mono`) | **SIL OFL-1.1** | **Yes (pick one mono!)** |

- **Total preloaded `.woff2` files:** **6** on initial page load (flagged in §7 as font bloat; `IBM Plex Mono` and `Geist Mono` overlap completely).
- **OpenType stylistic sets enabled on `yellix`:** `"ss01" off, "ss02" off, "ss03" on, "ss04" off, "ss05" off, "ss06" off, "ss07" off, "ss08" on, "ss09" off, "ss10" off, "ss11" off, "ss12" off, "ss13" on, "ss14" off, "ss15" on, "ss16" off, "ss17" off, "ss18" off, "ss19" off, "ss20" off`. Note also `nualt-logo.svg` (`viewBox="0 0 249 75"`, `8.5 KB`) pairs smooth vector glyphs (`nu{...}`) with pixel-stepped horizontal scanline bars (`alt`) in `#0755b5`.

### 2.2 Fluid Type Scale & Spacing Tokens

Verbatim from `2fm3o2sw88e0l.css`:

- **Base modular ratio:** `--type-ratio: 1.33` (mobile `<= 639px`: `1.25`).
- **Base body & control tokens:**
  - Default (`< 1024px`): `--text-body: 1rem`, `--text-control: 1rem`, `--text-input: 1rem`, `--text-subhead: 0.875rem`.
  - Desktop (`>= 1024px`): `--text-body: 0.9375rem` (`15px`), `--text-subhead: 1rem`, `--text-control: 0.8125rem` (`13px`), `--text-display-responsive: clamp(var(--text-h1-responsive), calc(1.5rem + 2.7vw), var(--text-display))`.
  - Short desktop (`min-width: 1024px` and `max-height: 799px`): `--text-body: 0.875rem` (`14px`), `--text-display-responsive: min(clamp(var(--text-h1-responsive), calc(1.5rem + 2.7vw), var(--text-display)), 6.5dvh)`.
  - Large desktop (`>= 1440.02px`):
    - `--text-body: clamp(0.9375rem, calc(0.625rem + 0.347222vw), 1.25rem)`
    - `--text-control: clamp(0.8125rem, calc(0.625rem + 0.208333vw), 1rem)`
    - `--text-input: clamp(1rem, calc(0.75rem + 0.277778vw), 1.25rem)`
    - `--text-subhead: clamp(1rem, calc(0.875rem + 0.138889vw), 1.125rem)`
    - `--text-display-responsive: var(--text-display)`
  - Derived tokens: `--text-caption: calc(var(--text-body) / var(--type-ratio))`, `--text-display: calc(var(--text-h1) * var(--type-ratio))`, `--text-title-mobile: min(calc(1rem * 1.33 * 1.33 * 1.33), calc((100vw - 2.5rem) / 9.8))`.
- **Spacing tokens:**
  - Base: `--space-section: 6rem`, `--space-visual: 6rem`, `--space-group: 3rem`, `--space-columns: 2rem`, `--space-text-action: 1.5rem`, `--space-cell: 1rem`.
  - `>= 1440.02px`: `--space-section: clamp(6rem, calc(6rem + (100vw - 90rem) * 0.15), 16rem)`, `--space-visual: clamp(6rem, calc(6rem + (100vw - 90rem) * 0.08), 10rem)`.
  - `>= 1872px`: `--space-group: 3.5rem`, `--space-columns: 2.5rem`, `--space-cell: 1.25rem`.
  - `>= 2208px`: `--space-group: 4rem`, `--space-columns: 3rem`, `--space-text-action: 2rem`, `--space-cell: 1.5rem`.

---

## 3. Observed Facts — Runtime Motion Stack, Graphics & Performance Trace

*Sources: live `chrome-devtools` MCP probe (`pageId 2`, `1440×900`), `chrome-devtools` cold-load trace (`NAVIGATION_0`), and downloaded JS bundles (`2j3bzyc-wld_d.js`, `34-ay_4y1w2oa.js`, `2yby0rs7zj9w_.js`, `0slat8lcpkt0q.js`, `3n2-1r7l720vy.js`, `29-rwscbte1xg.js`, `0hl8s1gi0eeuu.js`, `1jk5rwv1m5vjh.js`).*

### 3.1 Runtime Library Probe

| Library / Technology | Present? | Version / Details |
| :--- | :---: | :--- |
| **GSAP** | **Yes** | `3.15.0` with `ScrollTrigger`, `SplitText`, and `CustomEase` (`"roll"` = `M0,0 C0.32,0 0.16,1 1,1`, `"trace"` = `M0,0 C0.65,0 0.35,1 1,1`, `"settle"` = `M0,0 C0.22,1 0.36,1 1,1`) |
| **Lenis** | **Yes** | `1.3.23` (`ReactLenis root: true, options: { autoRaf: true, lerp: 0.08, anchors: { offset: -80 } }`, syncing `ScrollTrigger.update()` via `useLenis`) |
| **Framer Motion / Motion** | **Yes** | `MotionIsMounted: true`, `motion.` components inside `29-rwscbte1xg.js` & `0hl8s1gi0eeuu.js` |
| **Three.js / WebGL / WebGL2** | **No** | Not present (Spector.js unnecessary) |
| **Lottie / Rive / `<video>`** | **No** | Not present |
| **CSS View Transitions** | Not active | Not observed on homepage |
| **2D `<canvas>`** | **Yes (2)** | `MethodFlow` (`1440×596` at `1440×900`) & `OpenSourceTree` (`1231×978` at `1440×900`) |
| **Inline `<svg>`** | **Yes (52)** | `923` DOM nodes total, `16` SVGs `>= 100px` (hero Tetris `950×594`, services stack `529×579`, footer Tetris spine `119×2375`, contact Tetris `713×396`, isometric social tiles `800×800`, 4 OS icons `96×96`) |
| **Custom SVG cursors** | **Yes (3)** | `/cursors/default.svg` (`24×24`, hotspot `2 1`), `/cursors/pointer.svg` (`28×28`, hotspot `11 4`), `/cursors/zoom-in.svg` (hotspot `3 1`) — all rendered in `#0755B5` + `#F4F2E8` |
| **Audio Easter egg** | **Yes (hidden)** | Hidden playable Tetris game (`.tetris-game-module__DJ86hq__errorCode{font-size:14vw}`, likely 404 route) with Web Audio `AudioContext` square-wave synth + `/audio/tetris-theme.mp3` (`loop: true`, `volume: 0.35`) |

- **`dembrandt` CSS transition profile:** durations `0.12s` (`count: 13`), `0.16s` (`12`), `0.3s` (`3`), `0.4s` (`36`), `0.5s` (`3`); easings `cubic-bezier(0.4, 0, 0.2, 1)` (`36`), `ease-out` (`16`), `ease` (`13`), `cubic-bezier(0, 0, 0.2, 1)` (`3`).

### 3.2 Cold-Load Performance Trace (`1440×900`, `NAVIGATION_0`)

| Metric | Lab (`chrome-devtools` Trace) | Field CrUX | Breakdown / Root Cause |
| :--- | :---: | :---: | :--- |
| **TTFB** | **`88 ms`** | — | Only `1.7%` of LCP — server/CDN delivery is fast |
| **LCP** | **`5,195 ms`** (POOR) | **`6,151 ms`** (POOR) | **`5,108 ms` (98.3%) element render delay** on `SPAN.rolling-text-module__skpmNW__text` (nodeId `121`): caused by `opacity: 0` initial paint + `4 s` CSS failsafe + full-screen `home-loader` curtain (`6 s` failsafe in `1jk5rwv1m5vjh.js`) |
| **CLS** | `0.00` | `0.05` | Clean layout stability (no hero shift despite `pin-spacer`) |
| **INP** | — | **`65 ms`** | Healthy responsiveness once loaded |
| **Forced Reflow** | **`193 ms` total** | — | `168 ms` GSAP (`26lo9xhs8mjsh.js`), `49 ms` + `16 ms` ScrollTrigger (`3iwawbqdzwo4r.js`), `32 ms` + `26 ms` Hero (`34-ay_4y1w2oa.js`) |
| **Legacy JS** | `22.8 kB` wasted | — | Minor polyfill/transpile overhead |

### 3.3 Live `prefers-reduced-motion: reduce` Verification (`1440×900`)

Measured directly with `@playwright/cli set-reduced-motion reduce` + full page reload:
- `scrollH`: **`9,517 px`** (vs. `12,403 px` full motion — **`2,886 px` shorter**!)
- `pinSpacerH`: **`0`** (vs. `5,487 px` — hero scroll pin completely dropped; renders static hero)
- `contactBtnFillCells`: **`0`** (vs. `70` cells on the `108×40px` `#contact` button — radial pixel-hover DOM nodes not even mounted!)
- `h1` computed `opacity`: **`"1"`** immediately
- `canvases`: **`[1312×1048, 1246×978]`** (`MethodFlow` switches from horizontal `1440×596` funnel to taller vertical/static layout)
- **Subtle caveat observed:** `document.documentElement.classList.contains('lenis')` stayed **`true`** under `prefers-reduced-motion: reduce` (because `ReactLenis` mounts globally in `2j3bzyc-wld_d.js` even though it listens to `prefers-reduced-motion` separately).

---

## 4. Deep Dive — The 11 Mechanics (Source-Verified)

| # | Mechanic | Source Evidence | Exact Implementation | Motion Cost & Observed Quirks |
| :-: | :--- | :--- | :--- | :--- |
| **1** | **Duotone cream/cobalt polarity + crisp `1px` borders** | `2fm3o2sw88e0l.css`, [`d1440_00_clean.png`](./assets/inspiration/d1440_00_clean.png) | Entire site alternates `--ivory` (`#f4f2e8`) and `.on-blue` (`#0755b5`) full-bleed bands with zero drop shadows, `0px` structural corners, and `1px` hairline cell dividers (`--guide-color` at `40%` opacity). | Pure CSS variables; ultra-cheap painting. Zero visual mush. |
| **2** | **Sticky header inversion** | `2fm3o2sw88e0l.css`, live scroll probes | `IntersectionObserver` tracks `[data-nav-blue]` bands (`#open-source`, `#contact`, `FOOTER`, and hero panels at `4684–5536 px`) and toggles `html[data-nav-on-blue]`. Transition: `--nav-swap: .4s cubic-bezier(.4, 0, .2, 1)`; `html[data-nav-instant]` suppresses transition `250 ms` on mount. | Compositor-friendly color swap (`49px` desktop header, `65px` mobile, `81px` tablet). At `y=11503` (footer), header verified `rgb(7, 85, 181)` (`data-nav-on-blue="true"`), though rapid instant scroll jumps can briefly read stale before `IntersectionObserver` flushes. |
| **3** | **Horizontal hero takeover** | `34-ay_4y1w2oa.js`, [`d1440_01_hero_mid.png`](./assets/inspiration/d1440_01_hero_mid.png) | GSAP `ScrollTrigger` pins the hero (`pin-spacer` `5,487 px` at `1440×900`, `6,594 px` at `1920×1080`, `4,792 px` at `1280×720`), `scrub: true`, `anticipatePin: 1`, `invalidateOnRefresh: true`. Scroll factor **`5.15×`** vh in `scene` mode, **`1.2×`** vh in `expansionOnly` (`height < 600px`). Cobalt panel scales `scaleX/scaleY → 1` over cream, with `SplitText` line roll. | `transform` scrubbed cleanly, **but** contributes `32 ms + 26 ms` forced reflows on init and is visually responsible for the massive vertical scroll budget (`+2,886 px`). |
| **4** | **Stacking isometric layers** | `34-ay_4y1w2oa.js`, [`d1440_02_services_p1.png`](./assets/inspiration/d1440_02_services_p1.png), [`d1440_04_services_p4.png`](./assets/inspiration/d1440_04_services_p4.png) | 4 stacked isometric plates (`agentique`, `ecommerce`, `saas`, `design`) slide in from right (`power2.out`, `0.22 s`), drop `-30px → 0` (`power2.in`, `0.15 s`); prior plate fill fades `opacity → 0` and line pattern turns `--ivory` so stacked layers read as cobalt wireframe history underneath the cream active top plate. Active card border draws via `clipPath: inset(0% 100% 0% 0%) → inset(0% -2% 0% 0%)` (`0.1 s` `"trace"`). | Mostly compositor (`transform`, `opacity`, `clip-path`). **Observed mid-scroll quirk:** in `d1440_04_services_p4.png`, the two CTA buttons inside the *Design* card appear collapsed to horizontal `1px` hairlines while caught mid-reveal. Degrades cleanly to 2×2 grid on tablet ([`t768_02_services.png`](./assets/inspiration/t768_02_services.png)) and 1-column stack on mobile ([`m390_02_services.png`](./assets/inspiration/m390_02_services.png)). |
| **5** | **Tetris-block & pixel accents** | `2fm3o2sw88e0l.css`, [`d1440_00_clean.png`](./assets/inspiration/d1440_00_clean.png), [`w1920_00_top.png`](./assets/inspiration/w1920_00_top.png) | Inline SVG grids (`viewBox="0 0 16 10"`, `58` nodes hero; `viewBox="0 0 18 10"`, `41` nodes contact) with crisp `1px` cobalt gaps. CSS drop animation gated on `#home:has(h1 [data-state=done])`: `0.9s linear`, `translateY(calc(-20 * var(--cell)))` (`4s` opacity failsafe). Shapes randomize/re-stack across reloads (`d1440_00_clean.png` vs. `w1920_00_top.png`). Pixel arrow nudges `-4px, -4px` at `35%` of a `3.2s ease-in-out infinite` loop. | Pure `transform` CSS animation. **Warning:** tying start to `h1 [data-state=done]` plus `4s` failsafe compounds LCP delay when combined with the loader curtain. |
| **6** | **Full-viewport data-stream workflow diagram (`MethodFlow`)** | `2yby0rs7zj9w_.js`, [`d1440_05_method_clean.png`](./assets/inspiration/d1440_05_method_clean.png) | Full-bleed 2D `<canvas>` (`1440×596` desktop; `1920×776` ultrawide; `1280×416` short laptop). Draws **24 cubic Bézier streams** (`offset: t/23 - 0.5`) — incoming **hex characters** (`"0123456789abcdef"`) + dots on the left converging through 4 wireframe isometric icons (*Scoping*, *Build*, *Delivery*, *Training*), connected by dashed lines (`[2, 3]`), fanning out as **small square pixels** on the right. Speed: `0.16 * (0.7 + 0.6 * Math.random())`. GSAP gently bobs nodes (`y: -4`, `2.4s`, `sine.inOut`, `yoyo`, `stagger: 0.35`). | Smooth GPU-composited `<canvas>` bitmap, no DOM churn per particle! Cleanly switches to vertical `704×1048` / `350×1071` / `1312×1048` layouts on tablet, mobile, and reduced-motion. |
| **7** | **Dotted line-draw FAQ accordion** | `2fm3o2sw88e0l.css`, `2yby0rs7zj9w_.js`, [`d1440_07b_faq_open.png`](./assets/inspiration/d1440_07b_faq_open.png) | **Native HTML `<details name="…">` + `<summary>`** (15 items, native exclusive accordion grouping!). Left column displays oversized `Geist Pixel` numerals (`01`, `02`, …). Horizontal internal dividers use `radial-gradient(circle, currentColor 1.1px, transparent 1.3px)`. Outer rules draw in via `clipPath: inset(0% 0% 100% 0%) → inset(0% 0% 0% 0%)`, `0.7s power2.inOut`, `start: "top 75%"`, `once: true`, `refreshPriority: -1`. `12×12` `shape-rendering="crispEdges"` `+` SVG turns into `×` when `[open]`. | Zero accordion JS overhead; crisp keyboard/a11y semantics; answer prose uses `#326daa` (`15px / 24px`, `4.79:1` AA pass). |
| **8** | **Split CTA + typing code preview + isometric social tiles** | `0slat8lcpkt0q.js`, [`d1440_btn_hover.png`](./assets/inspiration/d1440_btn_hover.png) | Left side: heading + 2 buttons above Tetris blocks + isometric social tile cluster (`GitHub` 2×2 span + stacked `LinkedIn`/`Instagram`, `800×800` SVGs, `14` nodes each). `CtaIconsHint` `IntersectionObserver` (`threshold: 0.6`) triggers `data-hint` `150 ms → 1,350 ms`. Right side: `#f5f0e6` code window (`rounded-2xl`) with **hatched-circle window dots** (zero traffic-light colors!) running `CtaCodeTyping` in `IBM Plex Mono` (`22 ms/char` type, `80 ms/char` delete, comedic self-correcting pauses: `49` → `400 ms` → `null,`, `2.9` → `400 ms` → `0,`, `null` → `600 ms` → `undefined,`). | Disabled cleanly under `prefers-reduced-motion` / `isLiteMotion` (renders final object instantly). **Watch contrast:** `#e36209` (`3.07:1`) and `#d73a49` (`4.03:1`) fail AA normal on `#f5f0e6`. |
| **9** | **Pixel-hover buttons** | `3n2-1r7l720vy.js`, `0xj_whquillqu.css`, [`d1440_btn_hover.png`](./assets/inspiration/d1440_btn_hover.png) | `8×8px` pixel cell grid injected inside `.fill` (`70` cells measured live on a `108×40px` `#contact` button: `left: 0px; top: 0px; --delay: 48ms;`). Radial delay `0..420 ms` computed via `Math.hypot` from pointer entry coordinates. Pure compositor `opacity` + `@starting-style`. Desktop height `40px`, `< 1024px`/coarse pointer **`48px`** touch target. Completely skipped on `tertiary`, `:disabled`, `[aria-disabled="true"]`, `prefers-reduced-motion: reduce` (`0` cells live-verified), and non-fine pointers. | Zero layout thrashing on hover; crisp tactile signature. **Minor hygiene note:** 70 `<span>` children per button is fine for ~10 CTAs/page, but avoid mounting on dense lists/tables. |
| **10** | **Connected Tetris spine & footer** | [`s1280_00_top.png`](./assets/inspiration/s1280_00_top.png), [`m390_09_footer.png`](./assets/inspiration/m390_09_footer.png) | Continuous 3-column vertical SVG Tetris spine (`viewBox="0 0 3 60"`, `119×2375` desktop, `100` nodes) connects directly out of `#contact`'s left block cluster and runs down the full height of the footer on **every viewport** (desktop, short laptop, tablet, mobile). Right side holds sitemap columns + oversized `nu{alt}` wordmark + legal/France Num row. | Pure static SVG; zero JS/animation cost. Gives an unmistakable continuous vertical anchor to the bottom of the page. |
| **11** | **Open-source browser-window frame (`OpenSourceTree`)** | `0slat8lcpkt0q.js`, `0xj_whquillqu.css`, [`d1440_06_os_clean.png`](./assets/inspiration/d1440_06_os_clean.png), [`rm1440_00_top.png`](./assets/inspiration/rm1440_00_top.png) | Ivory `rounded-2xl` (`16px`) frame inside `.on-blue` band with `1px solid var(--foreground)`, 3 hatched monochrome window circles, and an offset diagonal-hatched shadow (`repeating-linear-gradient(135deg, var(--foreground) 0 1px, transparent 1px 10px)` + `translate-y-5 ±translate-x-5`). Inside, 2D `<canvas>` `OpenSourceTree` (`1231×978` desktop, `0×0` tablet/mobile) draws dotted orthogonal branches with `4px` square dots linking `github/nualt` to 5 isometric icons + bordered repo cards (`medusa-plugin-better-auth`, `payload-plugin-comments`, `memsift`, `agent-memory-starter`, `responsive-motion`). | Crisp zero-blur depth matching flat brutalist-duotone rules. Canvas gracefully zeroes out (`0×0`) on tablet/mobile so DOM cards stack cleanly. |

---

## 5. Observed Facts — Multi-Viewport Behavior & `nualt/responsive-motion`

### 5.1 Live Full-Viewport Matrix (Exact `innerWidth × innerHeight`)

| Viewport | Overflow-X | `scrollH` | `h1` Size / LH | `body` Size | `--space-section` | `pinSpacerH` | `headerH` | `btnH` | Canvases (`w×h`) |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :--- |
| **`1920×1080`** (ultrawide) | `false` | `14,783 px` | `69.36 / 72.83 px` | `16.67 px` | `clamp(6rem, …, 16rem)` | `6,594 px` | `49 px` | `40 px` | `1920×776`, `1726×994` |
| **`1440×900`** (desktop) | `false` | `12,403 px` | `62.42 / 65.54 px` | `15 px` | `6rem` | `5,487 px` | `49 px` | `40 px` | `1440×596`, `1231×978` |
| **`1280×720`** (short laptop) | `false` | `11,229 px` | `46.80 / 49.14 px` (`6.5dvh` cap!) | `14 px` (`0.875rem`) | `6rem` | `4,792 px` | `49 px` | `40 px` | `1280×416`, `1086×968` |
| **`768×1024`** (tablet) | `false` | `13,282 px` | `50.06 / 52.57 px` | `16 px` | `6rem` | **`0`** | `81 px` | **`48 px`** | `704×1048`, `0×0` |
| **`390×844`** (mobile) | `false` | `16,679 px` | `35.71 / 37.50 px` | `16 px` | `6rem` | **`0`** | `65 px` | **`48 px`** | `350×1071`, `0×0` |
| **`1440×900` + `reduced-motion`** | `false` | **`9,517 px`** | `62.42 / 65.54 px` | `15 px` | `6rem` | **`0`** | `49 px` | `40 px` | `1312×1048`, `1246×978` |

- **CSS breakpoints observed (`dembrandt` + `2fm3o2sw88e0l.css`):** `2px`, `400px`, `600px`, `639px`, `640px`, `720px`, `767px`, `768px`, `799px`, `1023px`, `1024px`, `1152px`, `1280px`, `1440.02px`, `1872px`, `2208px`.
- **Motion query gates (verbatim from module `30747` & `34-ay_4y1w2oa.js`):**
  - `scene`: `(min-width: 1024px) and (hover: hover) and (prefers-reduced-motion: no-preference) and (min-height: 600px)` → pin factor `5.15`
  - `expansionOnly`: `(min-width: 1024px) and (hover: hover) and (prefers-reduced-motion: no-preference)` → pin factor `1.2`
  - `FLOW_QUERY`: `(min-width: 1280px) and (hover: hover) and (prefers-reduced-motion: no-preference)`
  - `METHOD_QUERY`: `(min-width: 1152px) and (hover: hover) and (prefers-reduced-motion: no-preference)`
  - `SECTION_ENTRANCE_QUERY`: `(min-width: 1024px) and (hover: hover) and (pointer: fine) and (prefers-reduced-motion: no-preference)`
  - `isLiteMotion(nav)`: `nav.connection?.saveData === true || (nav.deviceMemory !== undefined && nav.deviceMemory <= 2) || (nav.hardwareConcurrency !== undefined && nav.hardwareConcurrency <= 2)`

### 5.2 Bonus Inspection: `nualt/responsive-motion`

*Source: [`https://github.com/nualt/responsive-motion`](https://github.com/nualt/responsive-motion) (`MIT`, 3 stars, last pushed `2026-10-05T17:29:15Z`), inspected via `gh api`.*

- **5-level degradation model:** Separates **format** (`scene`, `expansion-only`, `flat`, `mobile`) from **machine** (`lite`: `prefers-reduced-motion`, Save-Data, `<= 2 GB` RAM, `<= 2` cores).
- **Contents:** `SKILL.md` + 5 reference docs (`principles.md`, `anti-patterns.md`, `large-screens.md`, `recipes.md`, `verify.md`) documenting **7 rules** and **23 recipes**.
- **Large-screen principle (`large-screens.md`):** At `@media (min-width: 1440.02px)`, keep a single horizontal axis, freeze layout topology/grid column counts, and grow fluid spacing/visuals via bounded `clamp()` caps (matches what we measured on `1920×1080` in [`w1920_00_top.png`](./assets/inspiration/w1920_00_top.png) and `w1920_05_method.png`!).
- **Key caveat for Lomus:** Their rule recommending `color-scheme: only light` exists to stop Chrome Android's forced-dark inversion on **light-only** sites. Because Lomus explicitly ships a **first-class dark theme**, Lomus should declare `color-scheme: light dark` with complete semantic dark tokens rather than `only light`.

---

## 6. Design Interpretation — Mapping to Lomus (`PRODUCT.md` / `GLOSSARY.md`)

> *Interpretation, not observed fact:* Why the site feels cohesive and how Lomus's real domain concepts could adapt each mechanic cleanly without mimicking an agency site.

1. **Cohesion comes from restraint, not WebGL:** The entire "awwwards feel" is achieved with **two hues + `1px` borders + zero drop shadows + crisp typography + disciplined isometric SVGs + two small 2D canvases**. That fits an open-source, self-hosted, local-first music tool (`Lomus`) far better than glossy SaaS gradients or heavy 3D shaders.
2. **Authentic Lomus mappings for the 11 mechanics:**
   - **Duotone + `.on-blue` polarity swap** → Alternate calm editorial reading bands (paper/cream in light; deep slate-cobalt in dark) with cobalt feature bands across `/`, while keeping `/docs` crisp and high-contrast.
   - **Sticky header inversion** → Smooth single-row header (`<= 49px` desktop) flipping seamlessly over dark/cobalt showcase bands, with a compact link set (`Docs`, `Architecture`, `GitHub`, quiet theme icon — *no* agency dropdowns).
   - **Horizontal hero takeover (toned down!)** → Keep a tighter, non-sluggish scroll moment (avoid `5.15×` vh dead-zone fatigue!) expanding the flagship value proposition over flat-filesystem Playlists & Devices, fading straight into immediate `opacity: 1` LCP paint.
   - **Stacking isometric layers** → Represent Lomus's real 4-layer architecture: e.g., **1. Audio Stream Identity (`Track`)** → **2. Flat `Playlist` Folders & `Library Root`** → **3. `Catalog` + `Tombstone` & `Sync Conflict` Audit** → **4. Multi-`Device` Hybrid Sync (LAN P2P + R2)** — fading older plates to wireframe outlines underneath the active cream plate.
   - **Tetris-block & pixel accents (kept per owner note!)** → Playful modular blocks arranged like stacked lossless audio blocks / playlist crates along band transitions and footer spine; `Geist Pixel` (`SIL OFL-1.1`) for section numerals (`01`, `02`, `03`) and subtle micro-glyphs — zero licensing risk.
   - **Data-stream workflow diagram (`MethodFlow` canvas)** → A *perfect* visual metaphor for Lomus: raw audio files + messy tags on the left converging as hex hashes/streams into **4 isometric nodes** (*Scan & Stream Hash* → *Canonical Filename & `Playlist Membership`* → *`Catalog` & `Tombstone` Merge* → *`Sync Session` to `Device`*), fanning out as clean square lossless blocks on the right.
   - **Dotted line-draw FAQ accordion** → Native `<details name="…">` for honest open-source questions (e.g., *"Why flat folders instead of `.m3u8`?"*, *"What happens if I delete a `Track` offline?"*, *"Do I need a cloud server?"*), zero extra accordion JS.
   - **Split CTA + typing preview + isometric tiles** → Replace agency contact intake with a real **terminal/CLI snippet** (`lomus init`, `lomus sync`, showing real output — *never* fake pricing/agency code!) and isometric monochrome tiles for **GitHub**, **Releases / Install**, and **Docs**.
   - **Pixel-hover buttons** → Reserve the `8×8px` radial pixel fill strictly for primary/secondary CTAs (`40px` desktop, `48px` touch), automatically disabled on reduced motion / coarse pointers / quiet-motion toggle.
   - **Connected vertical Tetris spine & footer** → Ties the final CTA/install band down through the minimal footer (`Docs`, `GitHub`, `Changelog`, `License`, plus the **quiet theme toggle and quiet reduced-motion toggle** tucked cleanly in the footer — no loud banners).
   - **Open-source browser/window frame** → Replace agency plugins with **real Lomus surfaces** framed in `rounded-2xl` + diagonal hatched shadow: Desktop TUI (*Braun Nocturne* preview), Android companion status, `lomus-core`, `lomus-server` — or a clean crate architecture tree (`crates/lomus-core`, `lomus-server`, `lomus-cli`).

---

## 7. Anti-Patterns & Agency-Specific Pieces to Skip

### 7.1 Technical & Performance Anti-Patterns Observed

| Anti-Pattern | Evidence | Lesson for Lomus |
| :--- | :--- | :--- |
| **Preloader-blocked LCP (`5.2 s` lab / `6.2 s` field)** | `home-loader` curtain (`6 s` failsafe) + `h1` `opacity: 0` (`4 s` failsafe) → `5,108 ms` render delay (`98.3%` of LCP) | Render hero `<h1>` and LCP graphic at **`opacity: 1` on first paint**; never gate above-the-fold text behind loaders or animation completion |
| **`193 ms` GSAP/ScrollTrigger forced reflows** | `168 ms` GSAP + `65 ms` ScrollTrigger + `58 ms` Hero init | Minimize DOM layout reads on boot; prefer native CSS/Scroll-driven animations or lightweight triggers, and batch `matchMedia` setup |
| **3 overlapping motion runtimes** | `gsap 3.15.0` + `lenis 1.3.23` + Framer Motion (`MotionIsMounted: true`) simultaneously | Pick **one** choreography spine (plus native CSS) rather than paying triple bundle/mental-model cost |
| **Redundant font preloads (6 `.woff2` files)** | Both `IBM Plex Mono` AND `Geist Mono` preloaded alongside `Inter`, `Geist Pixel` (2 subsets), and `Yellix` | Pick **1 sans + 1 mono + optional 1 pixel accent** (e.g., `Inter` + `Geist Mono` + `Geist Pixel`), subset tightly, preload only above-the-fold critical faces |
| **Commercial paid display font (`Yellix`)** | Displaay Type Foundry paid license | **Never** download or self-host `Yellix`; substitute an open SIL OFL geometric grotesk paired with `Geist Pixel` |
| **`c15t` consent token pollution** | Most of `dembrandt`'s 126 CSS color vars belong to the cookie banner | Don't ship analytics/cookie consent chrome at all if `$0` static showcase stays privacy-free |
| **AA-failing syntax & muted nav colors** | `#e36209` (`3.07:1`), `#d73a49` (`4.03:1`), muted nav mix `#b9cbdb` (`4.24:1`) | Gate every text/code token pair at `>= 4.5:1` in both light and dark modes |
| **`html.lenis` retained under reduced motion** | Verified live under `prefers-reduced-motion: reduce` | Fully short-circuit smooth-scroll hijacking when reduced motion *or* Lomus's quiet toggle is on |
| **`color-scheme: only light`** | Suppresses dark mode intentionally for a light-only site | Ship `color-scheme: light dark` with harmonized semantic tokens |
| **Mid-reveal clipped buttons on scroll scrub** | Observed in [`d1440_04_services_p4.png`](./assets/inspiration/d1440_04_services_p4.png) | Avoid hiding interactive CTAs behind `scaleY`/`clipPath` states that stall mid-scrub if a user stops scrolling halfway |

### 7.2 Agency-Specific Content & Chrome to Explicitly Exclude

Per the owner's explicit guidance and dictation clarification in the source ticket:
- **Exclude *"The blog"* section** (`00:17.5–00:19.5` in `nu-alt-inspiration.mp4`) — **NOT** the Tetris-block visual motif, which the owner explicitly **wants kept** and adapted creatively!
- **Exclude testimonials & `€0` agency hosting comparison block** (Lomus is an open-source tool, not an agency selling hosting freedom against agencies).
- **Exclude *Consulting* / *Clients* navigation dropdowns & French `FR` locale toggle** (replace with focused open-source nav).
- **Exclude French institutional badges** visible in [`d1440_00_clean.png`](./assets/inspiration/d1440_00_clean.png) and [`s1280_00_top.png`](./assets/inspiration/s1280_00_top.png): *Maison des Entrepreneurs / Région Hauts-de-France*, *CCI Grand Hainaut Hauts-de-France*, *Les Rives Créatives*, and *Activateur France Num* footer badge.
- **Exclude SaaS/agency intake chrome**: `monthlyBill` / `plugins` agency contact form logic, `bonjour@nualt.fr` lead-gen CTAs, and `c15t` cookie-consent banner (visible only in 3 pre-dismissal captures noted below).

---

## 8. Screenshots & Primary-Source Assets Manifest

### 8.1 Committed Curated Screenshots (`docs/research/assets/inspiration/`, 15 PNGs, ~1.3 MB)

All captures taken on exact full browser viewports (`window.innerWidth × window.innerHeight` verified in Playwright; PNG retained losslessly to preserve crisp `1px` borders without JPEG ringing).

| File | Viewport | State / Scroll Context | Size | Cookie Banner | What It Proves |
| :--- | :---: | :--- | :---: | :---: | :--- |
| [`d1440_00_clean.png`](./assets/inspiration/d1440_00_clean.png) | `1440×900` | `y=0`, Hero top | `66K` | Dismissed | Duotone cream/cobalt hero, `49px` header, 3 French badges, falling Tetris blocks, pixel arrow |
| [`d1440_01_hero_mid.png`](./assets/inspiration/d1440_01_hero_mid.png) | `1440×900` | Mid hero scroll takeover | `61K` | Visible* | Cobalt panel scaling right→left over cream hero + pixel arrow |
| [`d1440_02_services_p1.png`](./assets/inspiration/d1440_02_services_p1.png) | `1440×900` | Pinned Services, plate 1 | `96K` | Visible* | Active ivory isometric plate 1 (*AI consulting and agents*) + cobalt sticky header |
| [`d1440_04_services_p4.png`](./assets/inspiration/d1440_04_services_p4.png) | `1440×900` | Pinned Services, plate 4 | `105K` | Visible* | 4 stacked isometric plates (3 wireframe cobalt below 1 ivory) + **mid-reveal collapsed buttons quirk** |
| [`d1440_05_method_clean.png`](./assets/inspiration/d1440_05_method_clean.png) | `1440×900` | `y=5536`, `MethodFlow` | `129K` | Dismissed | Full-bleed 2D canvas: hex chars converging left → 4 isometric wireframe nodes → pixel squares right |
| [`d1440_06_os_clean.png`](./assets/inspiration/d1440_06_os_clean.png) | `1440×900` | `y=8100`, `#open-source` | `93K` | Dismissed | `rounded-2xl` browser frame, hatched circle dots, `135deg` diagonal-hatched offset shadow, `OpenSourceTree` canvas |
| [`d1440_07b_faq_open.png`](./assets/inspiration/d1440_07b_faq_open.png) | `1440×900` | `y=9521`, FAQ item 1 open | `91K` | Dismissed | `Geist Pixel` `01`/`02` numerals, `radial-gradient` dotted rules, native `<details open>`, `crispEdges` `+`→`×`, `#326daa` answer |
| [`d1440_btn_hover.png`](./assets/inspiration/d1440_btn_hover.png) | `1440×900` | `y=11117`, `#contact` hover | `108K` | Dismissed | Hovered `Get in touch` pixel-fill button (`70` × `8×8px` cells), GitHub Light typing code preview, isometric social tiles |
| [`w1920_00_top.png`](./assets/inspiration/w1920_00_top.png) | `1920×1080` | `y=0`, Ultrawide hero | `76K` | Dismissed | Randomized Tetris layout across reloads + bounded single-axis ultrawide composition |
| [`s1280_00_top.png`](./assets/inspiration/s1280_00_top.png) | `1280×720` | Footer bottom (reloaded scroll) | `100K` | Dismissed | Full footer, `nu{alt}` wordmark, *Activateur France Num* badge, `© 2026 Nualt`, continuous left Tetris spine |
| [`t768_00_top.png`](./assets/inspiration/t768_00_top.png) | `768×1024` | `y=0`, Tablet hero | `53K` | Dismissed | `81px` header w/ 2-line menu, full-width `48px` CTA, horizontal 3-badge strip, full-width Tetris base |
| [`t768_02_services.png`](./assets/inspiration/t768_02_services.png) | `768×1024` | Tablet Services | `126K` | Dismissed | Degrades pinned isometric stack to clean 2×2 card grid w/ `48px` buttons |
| [`m390_02_services.png`](./assets/inspiration/m390_02_services.png) | `390×844` | Mobile Services | `63K` | Dismissed | Single-column card stack w/ full-width `48px` ivory button |
| [`m390_09_footer.png`](./assets/inspiration/m390_09_footer.png) | `390×844` | Mobile Footer | `33K` | Dismissed | Continuous left vertical Tetris spine down to copyright line |
| [`rm1440_00_top.png`](./assets/inspiration/rm1440_00_top.png) | `1440×900` | `prefers-reduced-motion: reduce` | `88K` | Dismissed | Open-source frame bottom showing `agent-memory-starter` & `responsive-motion` card + hatched shadow wrapping left+bottom |

*\*Pre-dismissal captures retained because they preserve exact mid-pin / hero-takeover scroll states (`c15t` consent banner visible bottom-right; ignored as site chrome).*

### 8.2 Non-Committed Primary-Source Inputs (Local Session Scratch)

- **Local scroll recording:** `~/Videos/nu-alt-inspiration.mp4` (`1896×1030`, `60 fps`, `h264`, `34.133 s`) — 34 `1 fps` keyframes & 2 contact sheets inspected.
- **`dembrandt 0.49.0` outputs:** `DESIGN.md`, `2026-12-24T17-44-42-193Z_v0.49.0.json`, `2026-12-24T17-44-42-193Z_v0.49.0.tokens.json` (`url: https://nualt.fr/en`, `extractedAt: 2026-12-24T17:44:42.180Z`).
- **Downloaded bundles:** 5 CSS chunks (`2pzk6didr3r_7.css` `6.8K`, `0xj_whquillqu.css` `38K`, `2zlpkz7lx5tcy.css` `457B`, `2fm3o2sw88e0l.css` `187K`, `1gsarv0vaa3vu.css` `5.4K`), 25 JS chunks (`1.9 MB`), 4 SVGs (`cursor-default.svg`, `cursor-pointer.svg`, `github.svg`, `nualt-logo.svg`).
- **External primary sources cited:**
  - Live site: [`https://nualt.fr/en`](https://nualt.fr/en)
  - Awwwards listing: [`https://www.awwwards.com/sites/nualt`](https://www.awwwards.com/sites/nualt)
  - Responsive motion skill repo: [`https://github.com/nualt/responsive-motion`](https://github.com/nualt/responsive-motion) (`MIT`, pushed `2026-10-05`)
  - Displaay Type Foundry `Yellix` commercial licensing (paid; do not self-host without license)
  - Vercel `Geist Pixel` (`SIL OFL-1.1`)
