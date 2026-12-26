# Lomus `#159` — Locked Hero Spec (`C2 · Antiphonal Relay`)

> **Status:** `LOCKED` — baseline captured in [`captures/159-hero-c2/`](./captures/159-hero-c2/) and snapshotted on `backup/159-hero-c2-final` / `lock/159-hero-c2`. Do not alter without an explicit owner addendum.

## 1. Layout & Typography

- **Sticky header:** `49px` desktop (`>=1024px`) / `81px` tablet (`640–1023px`) / `65px` mobile (`<=639px`), `1a-pinch-l.svg` + Title Case `Lomus` wordmark, `01F` `LT/DK` Braided Bus Rocker (`98×36px`).
- **Grid:** `6×3` collapsed `1px` hairline grid (`M4_LAYOUT`, 18 tiles mounted in DOM).
  - Desktop (`>=1024px`): slots `[3, 4, 5, 10, 11]` hidden (`.varC-desktop-empty`) to carve out the stepped knock-out aperture; continuous horizontal extension hairlines span outer margins via `.varC-matrix-band`.
  - Tablet & Mobile (`<=1023px`): all 18 tiles intact in a full `6×3` plate with the single `<h1>` stacked in row 1.
- **Headline (`<h1 id="varCH1">`):** Exactly **one** semantic `<h1>`, `Funnel Display 500`, `clamp(2.15rem, 4.15vw, 4.9rem)`, `line-height: 0.94`, `letter-spacing: -0.035em`, CSS `subgrid` across columns `4 / 7`, rows `1 / 3`. First-paint LCP `opacity: 1` (zero entrance fade).
- **Bottom datum rail (`.varC-datum-rail`):** 3-column hairline rail (`3fr / 1fr / 2fr`, `min-height: 112px`):
  - Left: pitch copy (`MIT`, `SHA-256`, `"temporary R2 staging"`).
  - Center: `MIT · v0.1.0` + `Geist Pixel` `00%` scroll readout (`tabular-nums`).
  - Right: `05D-0` CTAs (`Install Lomus` primary, `Read docs` secondary) + `Linux · Windows · Android Planned`.
  - With `?bar=0`, all three `.varC-datum-cell` flex containers report `justify-content: center`.
- **Craft invariants:** `0px` panel/card/button corners, `0` drop shadows, `0` blur, zero `Shift+M` shortcut.

## 2. Idle Motion (`C2 — Antiphonal Relay`)

Implemented in [`conduit-engine.js`](./conduit-engine.js) on exact `viewBox="0 0 600 300"` thick `11px` centerlines:

- **Entrance (`01A`):** Initial `90°` lock-in stagger (`30 + idx * 24ms`), `460ms var(--ease-settle)` → `0°`, `+180ms` pause before travel begins.
- **Curated 3-state progression (strictly interior keystones `[8, 15]`):**
  1. `archival-loop` (`targetMod: {}`) — 9-step closed loop (`2 → 1 → 0 → 6 → 12 → 13 → 7 → 8 → 2`).
  2. `pinch-meridian` (`targetMod: { 8: 90, 15: 90 }`) — 13-step S-curve weaving through `pinch` tile `9`.
  3. `pinch-quartet` (`targetMod: { 15: 90 }`) — 4-tile closed orbit (`9 → 15 → 14 → 8`).
- **Immutability invariants:** `tile 2` locked at `0°` on desktop; `pinch` tile `9` locked at `0°`; zero hidden desktop cells `[3, 4, 5, 10, 11]` traversed; `maxGap === 0`; `maxTrackDeviationPx < 0.01`.
- **Cadence & rings:** `190` SVG units/s (`min 2200ms`), `620ms` quiet hold, `480ms var(--ease-settle)` tile rotation, `160ms` settle buffer before next travel. Landed junction rings (`emitLandedNodeRing`) fire at `+500ms` **post-settle only** — zero mid-rotation wireframe flash paths (`c2MidRotateFlashPaths === 0`).
- **Scroll fade:** Idle whisper stream & kiss waves fade cleanly over `p ∈ [0, 0.14]`.
- **Reduced motion:** Instant `0°` static layout, zero idle `rAF` playback, pin disabled.

## 3. Scroll & Zoom Aperture

- **Pin height:** `calc(var(--stage-h) + 120svh)` (`214.6vh` on `1440×900` desktop) · `120svh` on short desktop (`>=1024px` and `max-height: 599px`) · `auto` (unpinned) on tablet, mobile, and `data-motion="reduced"`.
- **3-stage scroll progress (`p ∈ [0, 1]`):**
  - Hero exit (`#varCH1`, `#varCDatumRail`): `p ∈ [0.00, 0.28]`, opacity `1 - easeOutQuad(exitP)`, `translateY(-14px * exitP)`.
  - Non-pinch grid fade: hairline stubs fade over `p ∈ [0.14, 0.30]`; non-pinch cells fade over `p ∈ [0.18, 0.42]`.
  - Plate zoom (`#varCPlateZoom`): `1.0 → 4.8` over `p ∈ [0.16, 0.64]` anchored dynamically at exact `[data-pinch-block]` rest center (`rx="6"` in `26×22` block).
  - Rounded portal (`<rect id="varCPortalRect">` inside `#varCPortalSvg`): active for `p ∈ [0.20, 0.64]`, expands smoothly past all 4 viewport bounds (`targetRx = min(stageW, stageH) * 0.16`). In Dark, fill blends `#559bff → #0755b5` over `p ∈ [0.20, 0.52]`; in Light, stays solid `#0755b5`.
  - Band-2 handoff (`#band-2-layer` / `#band2Content`): layer mounts solid at `p >= 0.64`; `#f4f2e8` crisp ink fades `0 → 1` over `p ∈ [0.64, 0.74]` (`>= 0.98` at `p = 0.72`) and slides `14px → 0` over `p ∈ [0.64, 0.84]`; `02B-1` unfolds at `p >= 0.66`.
- **`04C` Balanced detector:** Steady scroll peak must stay `< 100` (cannot false-positive on monotonic glides).

## 4. Band-2 Opening Seam Contract for `#160`

- Replace the fenced `<!-- SLICE #160 PLACEHOLDER START ... -->` block (`[data-band2-stub]`) while keeping these opening constraints intact:
  - Opens on **solid `#0755b5` Cobalt Band** — this spends **1 of `#152`'s 1–2 cobalt bands**.
  - Top seam uses **`02B-1` Dual-Ear Pinch Unfold** (`#div-02B-1`, `viewBox="0 0 480 64"`), unfolded once when `p >= 0.66` (or immediately on unpinned/reduced).
  - **Solid `#f4f2e8` ink everywhere** on `.cobalt-surface` (never dimmed muted ink).
  - Keep `#band2Content` opacity settling over `p ∈ [0.64, 0.74]` so the zoom handoff lands smoothly.
  - Keep `04C` peak budget `< 100`.

## 5. Deferred Token & Bootstrap Sync Notes for `#162`

- **Surface default:** Prototype defaults to `data-surface="dark"` (matching `#159` lab display). Per `LOCKED_MOTION_SPEC.md`, production `<head>` must adopt **OS-first fallback** (`prefers-color-scheme: dark` → `"dark"`, else `"light"`), persisted under `localStorage["lomus-theme"]`, setting both `data-theme` and `data-surface`.
- **Token reconciliation (`#151` `BRAND_SHEET.md` vs `#152` `LOCKED_MOTION_SPEC.md`):**
  - `--lomus-border-strong` (dark): `BRAND_SHEET.md` specifies `rgba(244, 242, 232, 0.48)`, while `LOCKED_MOTION_SPEC.md` & `tokens.css` currently use `rgba(244, 242, 232, 0.46)`. Confirm final canonical value in `#162`.
  - `--lomus-cobalt-muted` (dark): `BRAND_SHEET.md` notes `#559bff` *(at reduced opacity on dark rules)*, while `LOCKED_MOTION_SPEC.md` & `tokens.css` use `#6c98cc`. Confirm final canonical value in `#162`.
