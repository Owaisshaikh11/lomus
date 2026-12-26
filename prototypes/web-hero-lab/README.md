# Lomus Web Hero Lab (`#159` Throwaway Prototype)

Zero-build-step interactive prototype refining **Variant C — Acoustic Aperture Plate** across **3 switchable kinetic idle modes** (`C1`, `C2`, `C3`) and a mathematically seamless SVG rounded-rectangle pinch-block expansion into Band 2.

> **Immutable archive:** The original A / B / C v1 comparison lab is preserved untouched on branch `backup/web-hero-c-v1`.

This lives exclusively in the throwaway worktree branch `prototype/web-hero-lab` and is **not** production code.

## Run locally

```bash
python3 -m http.server 4174 --directory prototypes/web-hero-lab
```

Open `http://127.0.0.1:4174/`.

## URL parameters

- `?variant=C1|C2|C3` — active Variant C kinetic idle mode (default `C1`; alias `?variant=C` → `C1`)
  - `C1`: **Live Switchyard** — 3-phase graph-routed switchyard (travel → quiet hold → 2–3 tile ±90° detent rearrange guaranteed to produce a fresh `≥4`-tile connected path)
  - `C2`: **Antiphonal Relay** — curated 3-state interior patchbay progression (`archival-loop` → `pinch-meridian` 13-segment S-curve → `pinch-quartet` 4-tile closed orbit around `pinch` tile `9`) with `tile 2` locked at `0°` and settled landed-node rings (zero mid-rotation wireframe overlap)
  - `C3`: **Dual-Stream Sync** — two high-contrast synchronized streams (solid Cobalt circle + solid Ink pinch-rect on `var(--lomus-bg)` knockout casing) with `tile 2` locked at `0°`, toggling mirror corners `[13, 14]` between `split` and `converge` arriving simultaneously inside tile `9`'s cobalt pinch dot
- `?theme=dark|light` — `Mono Dark` (`#0b0e14`, default) or `Mono Light` (`#f4f2e8`)
- `?motion=full|reduced` — full mechanical choreography or calm instant reduced state (defaults to OS `prefers-reduced-motion`)
- `?bar=0|1` — hide/show the bottom-left throwaway switcher bar (`0` for clean screenshots)

Keyboard: `←` / `→` cycle modes `C1 ↔ C2 ↔ C3` (ignored when focus is inside an input/textarea/select).

## Playwright capture suite

```bash
node prototypes/web-hero-lab/capture.mjs
```

Writes fresh PNG captures to `prototypes/web-hero-lab/captures/c-polish/` and prints a JSON audit report (console/page errors, overflow checks, font load status, LCP first-paint `opacity`, `04C` simulated steady-scroll peak, zoom close-up checks, idle rotation diffs, and exact conduit path-continuity / centerline deviation assertions).
