# Lomus Brand Sheet & Identity Specification

> **Ticket:** [#151 — Prototype Lomus logo & monogram SVG concepts](https://github.com/Owaisshaikh11/lomus/issues/151)  
> **Status:** Locked final direction (handoff spec for `/to-spec` and `#152`)  
> **Branch:** `prototype/lomus-brand-mark`  
> **Interactive board:** [`brand-board.html`](brand-board.html) (rebuild via `python3 build_brand_board.py`)

This document is the single source of truth for Lomus's visual identity across web, documentation, GitHub, Open Graph cards, and Android. It uses exact **GLOSSARY** terminology (**Device**, **Library Root**, **Playlist**, **Track**, **Playlist Membership**, **Catalog**, **Tombstone**, **Sync Conflict**, **Sync Session**).

---

## 1. Final Locked Selections

| Element | Locked Choice | Spec / Detail | Source Asset |
| :--- | :--- | :--- | :--- |
| **Icon Mark** | `1A — Pinch L` | Single-ink flat SVG, `viewBox="0 0 100 100"`, 2 paths kissing at tangent pinch `(60, 62)` | [`svg/marks/1a-pinch-l.svg`](svg/marks/1a-pinch-l.svg) |
| **Wordmark** | `Funnel Display` (`Lomus`) | Weight `700`, tracking `-0.036em`, Title Case `Lomus`, **SIL OFL-1.1**; **export to outlined SVG paths for production** | Google Fonts / OFL (`Funnel Display`) |
| **Lockup Ratio** | `14px` gap @ `40px` wordmark / `46px` mark | Proportional gap = `0.304 × mark width` (`0.35 × wordmark size`) | [`brand-board.html`](brand-board.html) |
| **Brand Motif** | `Tri-Device Conduit` | 3 primary `11px` tracks + 8 concentric `2px` guide rails (`viewBox="0 0 600 320"`). **Never inside favicons or app icons.** | [`svg/motifs/conduit-tri-device-conduit.svg`](svg/motifs/conduit-tri-device-conduit.svg) |
| **Polarity** | `Mono Light` & `Mono Dark` | First-class dual polarity with consistent **subtle Cobalt Peek** accent (`#0755b5` light / `#559bff` dark) | Section 2 below |
| **Canonical Tagline** | Verbatim | `"Your music, bit-exact across every device."` | Locked |
| **Ecosystem Fonts** | `Funnel Display` · `Funnel Sans` · `Geist Mono` · `Geist Pixel` | Locked **Option A · Cohesive Funnel** (100% **SIL OFL-1.1**, single mono only); Desktop TUI retains its baked `Monoton` `2×4` Unicode Braille wordmark | Section 3 below |

Companion prototype artifacts on this branch: [`index.html`](index.html) (12-mark studio), [`wordmark-lab.html`](wordmark-lab.html) (font pairing lab), [`typography-lab.html`](typography-lab.html) (UI typography lab), and [`brand-board.html`](brand-board.html) (final mood board).

---

## 2. Color & Polarity System

Lomus runs **Mono Light** and **Mono Dark** as co-equal polarities grounded in warm newsprint (`#f4f2e8`) and deep obsidian (`#0b0e14`). **Cobalt Peek** is applied subtly and consistently across both polarities — never as loud neon or gradients.

### 2.1 Core Design Tokens

| Token Role | CSS Custom Property | Mono Light | Mono Dark | Usage |
| :--- | :--- | :--- | :--- | :--- |
| **Canvas** | `--lomus-bg` | `#f4f2e8` | `#0b0e14` | Primary page background |
| **Surface** | `--lomus-surface` | `#faf8f1` | `#121722` | Cards, panels, sticky headers, doc boxes |
| **Surface Alt** | `--lomus-surface-alt` | `#ece9dc` | `#181f2d` | Recessed strips, specimen wells, code blocks |
| **Ink** | `--lomus-ink` | `#11151b` | `#f4f2e8` | Primary text, wordmark, monochrome mark |
| **Muted** | `--lomus-muted` | `#505863` | `#98a3b3` | Secondary copy, captions, metadata labels |
| **Border** | `--lomus-border` | `rgba(17, 21, 27, 0.16)` | `rgba(244, 242, 232, 0.16)` | Structural 1px hairlines & editorial grid dividers |
| **Border Strong** | `--lomus-border-strong` | `rgba(17, 21, 27, 0.44)` | `rgba(244, 242, 232, 0.48)` | Active/hover hairline borders (use `--lomus-accent` for `focus-visible`) |
| **Cobalt Peek** | `--lomus-cobalt` | `#0755b5` | `#559bff` | Subtle accent: mark peek, active nav/tabs, links, focus ring, primary status cue |
| **Muted Cobalt** | `--lomus-cobalt-muted` | `#326daa` | `#559bff` *(at reduced opacity on dark rules)* | Secondary cobalt labels, subtle light-mode badges & tinted metadata |
| **Cobalt Band** | `--lomus-cobalt-band` | `#0755b5` | `#0755b5` | Solid accent surface for Android adaptive icon option & feature callouts |

### 2.2 Computed WCAG 2.1 Contrast Ratios

All ratios below are computed directly via the W3C relative-luminance formula (no estimates):

| Mode | Foreground on Background | Ratio | WCAG Grade |
| :--- | :--- | :---: | :--- |
| **Mono Light** | Ink `#11151b` on Canvas `#f4f2e8` | `16.32:1` | AAA |
| **Mono Light** | Ink `#11151b` on Surface `#faf8f1` | `17.23:1` | AAA |
| **Mono Light** | Ink `#11151b` on Surface Alt `#ece9dc` | `15.05:1` | AAA |
| **Mono Light** | Muted `#505863` on Canvas `#f4f2e8` | `6.41:1` | AA |
| **Mono Light** | Muted `#505863` on Surface `#faf8f1` | `6.77:1` | AA |
| **Mono Light** | Muted `#505863` on Surface Alt `#ece9dc` | `5.92:1` | AA |
| **Mono Light** | Cobalt Peek `#0755b5` on Canvas `#f4f2e8` | `6.29:1` | AA |
| **Mono Light** | Cobalt Peek `#0755b5` on Surface `#faf8f1` | `6.64:1` | AA |
| **Mono Light** | Cobalt Peek `#0755b5` on Surface Alt `#ece9dc` | `5.80:1` | AA |
| **Mono Light** | Muted Cobalt `#326daa` on Canvas `#f4f2e8` | `4.79:1` | AA |
| **Mono Light** | Muted Cobalt `#326daa` on Surface `#faf8f1` | `5.06:1` | AA |
| **Mono Light** | Canvas `#f4f2e8` on Cobalt Peek `#0755b5` | `6.29:1` | AA |
| **Mono Light** | Pure White `#ffffff` on Cobalt Peek `#0755b5` | `7.06:1` | AAA |
| **Mono Dark** | Ink `#f4f2e8` on Canvas `#0b0e14` | `17.21:1` | AAA |
| **Mono Dark** | Ink `#f4f2e8` on Surface `#121722` | `15.97:1` | AAA |
| **Mono Dark** | Ink `#f4f2e8` on Surface Alt `#181f2d` | `14.70:1` | AAA |
| **Mono Dark** | Muted `#98a3b3` on Canvas `#0b0e14` | `7.57:1` | AAA |
| **Mono Dark** | Muted `#98a3b3` on Surface `#121722` | `7.02:1` | AAA |
| **Mono Dark** | Muted `#98a3b3` on Surface Alt `#181f2d` | `6.46:1` | AA |
| **Mono Dark** | Cobalt Peek `#559bff` on Canvas `#0b0e14` | `6.92:1` | AA |
| **Mono Dark** | Cobalt Peek `#559bff` on Surface `#121722` | `6.42:1` | AA |
| **Mono Dark** | Cobalt Peek `#559bff` on Surface Alt `#181f2d` | `5.91:1` | AA |
| **Mono Dark** | Canvas `#0b0e14` on Cobalt Peek `#559bff` | `6.92:1` | AA |
| **Mono Dark** | Ink `#f4f2e8` on Cobalt Band `#0755b5` | `6.29:1` | AA |

**Alpha-composited hairline border note** (decorative grid rules vs. interactive contrast):
- Light `Border` (`0.16` ink on `#f4f2e8`) composites to `#d0cfc7` (`1.39:1` — decorative divider only).
- Light `Border Strong` (`0.44` ink on `#f4f2e8`) composites to `#90918e` (`2.82:1`). Focus rings **must** use `2px solid var(--lomus-cobalt)` or `var(--lomus-ink)` rather than border opacity so WCAG 1.4.11 (`>= 3:1`) is comfortably exceeded.
- Dark `Border` (`0.16` ink on `#0b0e14`) composites to `#303236` (`1.50:1` — decorative divider only).
- Dark `Border Strong` (`0.48` ink on `#0b0e14`) composites to `#7b7b7a` (`4.56:1`).

### 2.3 Usage Hierarchy: Pure Monochrome vs. Subtle Cobalt Peek

- **Keep pure monochrome (`Ink` + `Canvas`/`Surface`):** body prose, long-form `/docs`, legal/footer text, wordmark letterforms, `16px` monochrome favicons, API 33+ themed Android icons, print specs, and structural 1px borders.
- **Apply subtle Cobalt Peek (`#0755b5` light / `#559bff` dark):**
  - Icon mark `1A (Pinch L)` paired beside a monochrome `Lomus` wordmark (never color both the mark *and* whole headlines).
  - Soft `Tri-Device Conduit` backdrop tint (`0.09–0.18` opacity; see Section 5).
  - Active navigation indicator, selected toggle pill, inline links, focus-visible ring, and tiny eyebrow/section index numerals (`01`, `02`, etc.).
  - Optional Android launcher foreground/background pairing (`#f4f2e8` mark on `#0755b5` tile).
- **Avoid:** saturating entire pages in blue, cobalt gradients, glowing borders, or using `#559bff` as text on light `#f4f2e8` backgrounds (it fails AA on light paper — always use `#0755b5` or `#326daa` on light).

---

## 3. Typography System — Option A: Cohesive Funnel

All ecosystem web/app fonts are **100% SIL Open Font License 1.1** (free for commercial, embedded, and self-hosted use). Grounded in the `nualt.fr/en` reverse-engineering audit (`research/inspiration-analysis`), commercial `Yellix` is replaced by `Funnel Display` at calm weight `500` and **strictly one monospace family** (`Geist Mono`) is loaded to avoid dual-mono preload bloat.

| Role | Family | License | Weights | Tracking | CSS Custom Property |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Wordmark (locked)** | `Funnel Display` | SIL OFL-1.1 | `700` | `-0.036em` | `--font-wordmark` *(outlined SVG in prod)* |
| **Display Headings (H1–H3)** | `Funnel Display` | SIL OFL-1.1 | `500` *(UI display)* | `-0.035em` (H1) / `-0.028em` (H2) | `--font-display` |
| **Body / UI / Docs** | `Funnel Sans` | SIL OFL-1.1 | `400`, `500`, `600`, `700` | `0` | `--font-sans` |
| **Code / CLI / Metadata** | `Geist Mono` | SIL OFL-1.1 | `400`, `500` | `0` to `+0.03em` | `--font-mono` |
| **Pixel Numerals / Accents** | `Geist Pixel` | SIL OFL-1.1 | `400` *(2 small woff2 subsets)* | `0` | `--font-pixel` *(FAQ `01`/`02`/`03`, stat counters)* |

```css
:root {
  --font-display: "Funnel Display", system-ui, sans-serif;
  --font-sans: "Funnel Sans", system-ui, sans-serif;
  --font-mono: "Geist Mono", ui-monospace, monospace;
  --font-pixel: "Geist Pixel", ui-monospace, monospace;

  /* Measured modular scale (nualt.fr/en audit) */
  --type-ratio: 1.33;          /* mobile <= 639px: 1.25 */
  --text-body: 0.9375rem;      /* 15px desktop; short laptop (<=799px h): 0.875rem (14px); mobile: 1rem (16px) */
  --text-subhead: 1rem;        /* 16px */
  --text-control: 0.8125rem;   /* 13px desktop; mobile: 1rem */
}
```

### 3.1 Fluid Modular Scale (`--type-ratio: 1.33` / Mobile `1.25`)

| Token | Formula / Desktop Size | Line Height | Tracking | Font |
| :--- | :--- | :---: | :---: | :--- |
| **Hero / Display XL** | `h1 × 1.33` (`~46.9px` base; fluid `clamp(2.15rem, 4.4vw, var(--text-display))`) | `1.03` | `-0.035em` | `Funnel Display 500` |
| **Section Title (H1/H2)** | `h2 × 1.33` (`~35.3px` / `26.5px`) | `1.08` | `-0.028em` | `Funnel Display 500` |
| **Card / Subhead (H3)** | `body × 1.33` (`~20.0px`) | `1.22` | `-0.02em` | `Funnel Display 500` |
| **Body Prose** | `0.9375rem` (`15px`; short `14px`, mobile `16px`) | `1.62` | `0` | `Funnel Sans 400` (`max-width: 65ch`) |
| **UI Control / Label** | `0.8125rem` (`13px`; touch `< 1024px`: `48px` height) | `1.3` | `0` | `Funnel Sans 500` |
| **Meta / Eyebrow / CLI** | `body ÷ 1.33` (`~11.3px`–`12.5px`) | `1.55` | `0` to `+0.03em` | `Geist Mono 400–500` |
| **FAQ / Stat Numerals** | `clamp(2.2rem, 3.6vw, 3.1rem)` (FAQ) / `26px` (stats) | `0.95` | `0` | `Geist Pixel 400` |

### 3.2 Verified AA-Passing Code Syntax Tokens (`>= 4.5:1`)

Replaces `nualt.fr/en`'s failing GitHub Light tokens on warm cream (`#e36209` `3.07:1`, `#d73a49` `4.03:1`) with verified AA-passing syntax palettes on both polarities:

| Syntax Role | Light (`#ece9dc`) | Ratio | Dark (`#181f2d`) | Ratio |
| :--- | :--- | :---: | :--- | :---: |
| **Command / Link** | `#0755b5` | `5.80:1` | `#559bff` | `5.91:1` |
| **Flags / Identifier** | `#5a32a3` | `7.13:1` | `#c4b5fd` | `8.94:1` |
| **Strings / Paths** | `#0a5c36` | `6.64:1` | `#6ee7b7` | `10.82:1` |
| **Numbers / Counts** | `#9a3412` | `6.00:1` | `#fdba74` | `9.78:1` |
| **Keys / Keywords** | `#9e1c23` | `6.53:1` | `#fca5a5` | `8.69:1` |
| **Comments / Meta** | `#505863` | `5.92:1` | `#98a3b3` | `6.46:1` |

### 3.3 Outlined SVG Production Rule

> **Zero font dependency for the logo:** When exporting production lockup SVGs (`lomus-lockup-horizontal*.svg`, `lomus-lockup-stacked*.svg`, README banners, and OG master SVG), convert the live `Lomus` text set in `Funnel Display 700` at `-0.036em` tracking into **pure outlined `<path>` geometry** with no `<text>` elements or font imports. Retain live `Funnel Display 500` webfont only for page headings and interactive UI chrome.

### 3.4 Desktop TUI Exception

The **Desktop TUI** intentionally **retains its existing baked `Monoton` `2×4` Unicode Braille wordmark**. Do not replace the TUI Braille header with `Funnel Display` or attempt to rasterize `1A` into terminal Braille blocks.

---

## 4. Logo Lockup & Spacing Rules

### 4.1 `1A (Pinch L)` Exact Geometry (`viewBox="0 0 100 100"`)

- **Path 1 (L stem + wave shoulder):** `x: 11..60`, `y: 13..88` (stem thickness `24` units, top corner radius `8`, bottom-left outer radius `13`, inner bottom curve radius `26`).
- **Path 2 (Detached right foot):** `x: 60..89`, `y: 62..88` (`29 × 26` units, corner radius `7` on three outer corners, square miter at tangent node).
- **Visual bounding box:** `x: 11..89` (`78` units wide) × `y: 13..88` (`75` units tall) — optically centered at `(50, 50.5)`.
- **Signature tangent pinch:** Path 1's vertical edge meets Path 2's top-left corner at **exactly `(60, 62)`**. Never round, separate, or weld that pinch node.

### 4.2 Clearspace & Proportional Gap

- **Minimum clearspace:** `>= 0.5 × mark width` (`50` viewBox units / half the visible mark width) on all four sides of any standalone mark or lockup. No text, borders, or Conduit tracks may enter this zone.
- **Horizontal icon-to-wordmark gap:** Reference lockup is **`46px` mark + `14px` gap + `40px` `Lomus` wordmark** (`Funnel Display 700`, `-0.036em`, optical baseline offset `+1px` at 40px).
  - Preserve the proportional ratio when scaling:
    - `gap ≈ 0.304 × markHeight` (equivalently `0.35 × wordmarkFontSize`)
    - `wordmarkFontSize ≈ 0.87 × markHeight`
  - Example reference sizes:
    - Navbar (`28px` mark): `~8.5px` gap, `24px` wordmark
    - Standard (`46px` mark): `14px` gap, `40px` wordmark
    - Hero (`68px` mark): `~21px` gap, `59px` wordmark
- **Stacked 1:1 lockup:** Vertically center `1A` over `Lomus` with gap `0.24 × markHeight` and padding `>= 0.5 × markWidth`.
- **Minimum sizes:**
  - Standalone mark: **`16px`** digital (`favicon-16.png` / inline UI); crisp vector preferred at `>= 20px`.
  - Full horizontal lockup (`1A` + `Lomus`): **`112px` total width** (mark `>= 24px`). Below `112px`, drop the wordmark and render the standalone mark.
- **Polarity inversions:**
  - Mono Light: `#11151b` mark + `#11151b` wordmark on `#f4f2e8` / `#faf8f1`
  - Cobalt Peek Light: `#0755b5` mark + `#11151b` wordmark on `#f4f2e8` / `#faf8f1`
  - Mono Dark: `#f4f2e8` mark + `#f4f2e8` wordmark on `#0b0e14` / `#121722`
  - Cobalt Peek Dark: `#559bff` mark + `#f4f2e8` wordmark on `#0b0e14` / `#121722`
  - Solid Cobalt Band: `#f4f2e8` mark (+ `#f4f2e8` wordmark) on `#0755b5`

---

## 5. Motif Usage Rules — `Tri-Device Conduit`

`Tri-Device Conduit` ([`svg/motifs/conduit-tri-device-conduit.svg`](svg/motifs/conduit-tri-device-conduit.svg), `viewBox="0 0 600 320"`) encodes Lomus's three equal **Devices** (Linux PC, Windows laptop, Android phone) as **3 bold primary `11px` L-conduit tracks** (`opacity="1"`) flanked by **8 concentric `2px` guide rails** (`opacity="0.26"` inside the SVG).

| Surface | Motif Color | Recommended Container Opacity | Placement |
| :--- | :--- | :---: | :--- |
| **Mono Light hero / banner** | `#11151b` | `0.07 – 0.11` | Bleed off top-right or bottom-right edge |
| **Cobalt Peek Light hero / banner** | `#0755b5` | `0.10 – 0.15` | Bleed off right edge behind lockup |
| **Mono Dark hero / banner** | `#f4f2e8` | `0.08 – 0.12` | Bleed off top-right or bottom-right edge |
| **Cobalt Peek Dark hero / banner** | `#559bff` | `0.11 – 0.17` | Bleed off right edge behind lockup |
| **Solid Cobalt Band (`#0755b5`)** | `#f4f2e8` | `0.12 – 0.18` | Decorative edge crop on OG / README feature cards |

**Safe placements:** Landing hero backdrops, `/docs` section headers, GitHub README banners, OG `1200×630` cards, release announcement cards.  
**Strictly prohibited:** Never place `Tri-Device Conduit` inside favicons, Android app icons, avatar badges, tight buttons, or behind dense body prose where track intersections compete with text legibility.

---

## 6. Deliverable Matrix

| Surface | Format / Dimensions | Lockup / Asset | Polarity & Color |
| :--- | :--- | :--- | :--- |
| **Website `/` navbar** | Inline SVG (`26–28px` mark) + wordmark | Horizontal lockup (`gap ~8.5px`) | Cobalt Peek mark + Ink wordmark (or pure Mono) |
| **Website `/` hero** | Outlined lockup + `Tri-Device Conduit` | Hero horizontal + tagline | Dual polarity (`Mono Light` & `Mono Dark`) |
| **`/docs` header** | Inline SVG (`24px` mark) + subtle Conduit crop | Horizontal lockup (`docs` mono badge) | Dual polarity, `0.08–0.14` Conduit opacity |
| **Favicon (vector)** | `favicon.svg` (`viewBox="0 0 100 100"`) | `1A` only (no motif) | `@media (prefers-color-scheme: dark)` `#11151b` / `#f4f2e8` (or solid `#0755b5` tile) |
| **Favicon (raster)** | `16×16`, `32×32` PNG | `1A` only, padded ~10% | Solid `#f4f2e8` mark on `#0755b5` or dark `#0b0e14` |
| **Apple Touch Icon** | `180×180` PNG (opaque, no rounding) | `1A` centered at ~62% width | `#f4f2e8` mark on `#0755b5` or `#0b0e14` |
| **PWA / Web Manifest** | `512×512` PNG (`any` + `maskable`) | `1A` inside 66%–72% safe circle | `#f4f2e8` mark on `#0755b5` (or `#0b0e14`) |
| **GitHub README Banner** | Dual SVG/PNG `<picture>` (`1280×360` recommended) | Outlined horizontal lockup + tagline + Conduit | Light `#f4f2e8` canvas / Dark `#0b0e14` canvas |
| **Open Graph / Social** | `1200×630` PNG (generated from SVG/HTML) | Lockup + verbatim tagline + mono meta + Conduit | Dark `#0b0e14` + `#559bff` Cobalt Peek (primary share card) |
| **Android Adaptive Icon** | `108×108dp` canvas, **`66×66dp` safe zone** | `1A` scaled inside `66dp` circle (never touch `72dp` mask edge) | Foreground `#f4f2e8` on Background `#0755b5` (or `#0b0e14`) |
| **Android 13+ (API 33) Monochrome** | `108×108dp` vector drawable (`monochrome`) | Single-color `1A` inside `66dp` safe zone | Single flat fill (`#000000` / system-tinted) |
| **Desktop TUI** | Terminal header (unchanged) | Existing baked `Monoton` `2×4` Unicode Braille wordmark | Terminal theme palette |

**GitHub README dual-polarity `<picture>` snippet:**

```html
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/brand/lomus-readme-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="assets/brand/lomus-readme-light.svg" />
  <img alt="Lomus — Your music, bit-exact across every device." src="assets/brand/lomus-readme-light.svg" width="100%" />
</picture>
```

---

## 7. Do / Don't Brand Guardrails & Anti-Slop Checklist

### Do
- Keep `1A (Pinch L)` completely flat, single-ink, and unstroked with crisp outer arcs and the exact `(60, 62)` tangent pinch.
- Maintain `>= 0.5×` mark width clearspace on all sides.
- Pair `Funnel Display 700 (-0.036em)` wordmark with **Option A · Cohesive Funnel**: `Funnel Display 500` UI headings, `Funnel Sans` body prose, single `Geist Mono` metadata/CLI, and subtle `Geist Pixel` numerals (`01`, `02`, `03`).
- Support both `Mono Light` (`#f4f2e8`) and `Mono Dark` (`#0b0e14`) as equal first-class polarities.
- Keep Cobalt Peek subtle (`#0755b5` on light, `#559bff` on dark) for active accents, focus rings, mark peek, and faint Conduit tints.
- Convert `Lomus` wordmark text to pure outlined SVG paths for every exported lockup asset.
- Use `GLOSSARY.md` terms in all brand copy (**Device**, **Library Root**, **Playlist**, **Track**, **Playlist Membership**, **Catalog**, **Tombstone**, **Sync Conflict**, **Sync Session**).

### Don't
- **No gradients, drop shadows, blurs, glows, neon rims, or glassmorphism** on the mark, wordmark, or Conduit motif.
- **No audio-app clichés:** no headphones, musical notes, vinyl records, equalizer bars, play triangles, or cloud-sync arrows.
- **No Conduit inside tiny surfaces:** never put `Tri-Device Conduit` inside favicons, Android app icons, or avatars.
- **No distortion or re-stroking:** never stretch non-proportionally, rotate `1A`, add an outline stroke around it, or open a gap at `(60, 62)`.
- **No low-contrast cobalt inversions:** never use `#559bff` on `#f4f2e8` light paper or `#0755b5` text directly on `#0b0e14` obsidian.
- **No live `<text>` dependencies** in exported logo SVGs.

---

## 8. Handoff Notes for `/to-spec` & Issue `#152`

- **Issue `#152` ("Curate website visual system, motion language & quiet toggle"):**
  - Adopt the exact `Mono Light`, `Mono Dark`, and `Cobalt Peek` tokens in Section 2 and **Option A · Cohesive Funnel** typography + AA syntax tokens in Section 3 directly as CSS custom properties (`color-scheme: light dark`, single monospace only).
  - Pair `1A` + `Lomus` (`Funnel Display 700 -0.036em`) with the flat `1px` architectural grid already proven in [`brand-board.html`](brand-board.html).
  - Keep motion restrained and hardware-inspired (`cubic-bezier(0.22, 1, 0.36, 1)` ease, subtle opacity/transform transitions, full `prefers-reduced-motion` support) — **no bouncy springs, no pulsing glows**.
  - Consider exposing the quiet theme/accent polarity toggle (`Mono Light` / `Mono Dark` + optional pure-mono vs. subtle Cobalt Peek) using the same semantic contrast guarantees documented here.
- **Asset production follow-up (`/to-spec`):**
  - Export outlined-path master SVGs (converting `Funnel Display 700, -0.036em` text to `<path>` via FontTools / Inkscape / HarfBuzz) for horizontal, stacked, light/dark README `<picture>`, and OG `1200×630`.
  - Generate Android vector drawables (`ic_launcher_foreground.xml`, `ic_launcher_background.xml`, `ic_launcher_monochrome.xml`) with `1A` strictly inside the `66dp` safe zone of the `108dp` viewport.
  - Generate raster favicons (`16`, `32`, `180`, `512` normal + maskable) and verify crisp pixel alignment at `16×16`.
  - Leave Desktop TUI Braille wordmark untouched.
