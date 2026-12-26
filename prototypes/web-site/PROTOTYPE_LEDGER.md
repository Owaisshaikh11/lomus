# Lomus Web Site — Cumulative Prototype Ledger

> **Golden rule:** **DO NOT regenerate already-locked slices.** Always build the next slice directly on top of branch `prototype/web-site-combined` inside `prototypes/web-site/`, keeping every upstream locked slice byte-faithful unless the owner approves an explicit addendum.

This folder is a **throwaway, zero-build-step interactive prototype** used to lock visual geometry, choreography, and scroll handoffs across tickets `#159 → #160 → #161 → #162`. Production implementation lives separately in `web/`.

## Slice Progression

| Slice | Ticket | Status | Branch / Snapshot / Tag | Notes & Archives |
|---|---|---|---|---|
| **Brand Mark & Palette** | `#150` / `#151` | LOCKED | `prototype/lomus-brand-mark @ db9ba39` | `1a-pinch-l.svg`, `conduit-tri-device-conduit.svg`, `BRAND_SHEET.md` (`backup/lomus-brand-mark-v1` archive) |
| **Motifs & Motion** | `#152` | LOCKED | `prototype/web-motifs-and-motion @ a8f6fdb` | `LOCKED_MOTION_SPEC.md`, `tangent-motion-final.html` (`01A+01F`, `02B-1`, `02E`, `03A`, `04C` Balanced, `05D-0`) |
| **Hero (`C2` — Antiphonal Relay)** | `#159` | **LOCKED** | `backup/159-hero-c2-final` / tag `lock/159-hero-c2` | Built in `prototypes/web-site/` on `prototype/web-site-combined`. Lab archives preserved untouched: `backup/web-hero-c-v1 @ 660088d` (A/B/C v1) & `prototype/web-hero-lab @ 7d969eb` (C1/C2/C3 polish). Fresh verification captures: [`captures/159-hero-c2/`](./captures/159-hero-c2/). |
| **Narrative (Band 2 .. FAQ)** | `#160` | **NEXT** | Build inside `SLICE #160` slot → snapshot `backup/160-narrative-final` + tag `lock/160-narrative` | Replace the fenced `data-band2-stub` placeholder on top of the locked `#159` Hero (`02B-1` top seam on solid `#0755b5` Cobalt Band). |
| **Footer / Docs / Final Flows** | `#161` | PENDING | Branch/append on `prototype/web-site-combined` | Downstream of `#160` lock. |
| **Production Port / Token Sync** | `#162` | PENDING | Downstream production handoff | Reconcile dark token notes & OS-first `<head>` polarity fallback (see [`LOCKED_HERO_SPEC.md`](./LOCKED_HERO_SPEC.md)). |

## File Ownership & Edit Boundaries

Future slice agents working in `prototypes/web-site/` **must** respect these boundaries so locked `#159` Hero pixels and timings stay untouched:

| File | `#159` Locked Zone (DO NOT CLOBBER) | `#160+` Safe Append / Edit Zone |
|---|---|---|
| `index.html` | `<head>` fonts/bootstrap, `.site-header` (`49`/`81`/`65px`, `01F` `LT/DK`), `#vtOverlayLayer`, minimal `.proto-bar` | Append extra section containers only if mounted below `#heroPinWrap` or via `app.js` inside the `SLICE #160` slot |
| `tokens.css` | All `:root`, `light`, `.cobalt-surface`, header, `01F`, `05D-0`, `.m4-*`, `.hairline-conduit`, `.proto-bar` tokens & rules | Append new shared utilities only below existing blocks; do **not** mutate `#159` values without an addendum |
| `variants.css` | `.hero-pin-wrap`, `.hero-sticky`, and entire `SLICE #159 (LOCKED)` `.varC-*` block | Edit/replace `SLICE #160 PLACEHOLDER` `.band-2-*` / `.proof-*` / `.term-*` styles and append Band 3..FAQ sections below |
| `geometry.js` | `SVG_NS`, `MARK_1A_SVG`, `NOTCH_SVG`, `WHISPER_SEG_SPECS`, `M4_LAYOUT`, `m4TileSVG`, `DIVIDER_02B1_SVG`, `buildBtn05D0`, `syncButtonGeometry`, `observeButtons` | `TRI_DEVICE_CONDUIT_SVG` is already reserved here from `#151` (unmounted in Hero). Append new section SVGs below. |
| `conduit-engine.js` | **Entire file is `#159` locked** (`C2 — Antiphonal Relay`, ~390 lines) | Do **not** edit; place new section motion controllers in separate modules (e.g., `narrative-engine.js`) |
| `app.js` | `buildHeroGridHTML`, `buildHeroAndBand2Stub` Hero shell, `measureLayout`, `applyHeroExit`, `getPortalFill`, `applyScrollVisuals`, `02B-1`, `02E`, `04C`, `window.__lomusHeroDebug` | Replace **only** `PROOF_STATES` / `renderProofTerminal` / `buildBand2HTML()` between `<!-- SLICE #160 PLACEHOLDER START ... -->` and `<!-- SLICE #160 PLACEHOLDER END -->` |
| `capture.mjs` | Keep `#159` `159-hero-c2` assertions intact when checking regressions | Add `#160` capture suite into its own folder (`captures/160-.../`) or a companion script |
| `captures/` | `captures/159-hero-c2/` (locked baseline) | Write future captures under `captures/<ticket>-<slice>/` — never overwrite `captures/159-hero-c2/` |
