# Lomus Web Hero Lab (`#159` Throwaway Prototype)

Zero-build-step interactive prototype comparing **3 radically distinct art-direction hero concepts** (`A`, `B`, `C`) built directly on Lomus's locked brand assets (`1A — Pinch L`, `01A+01F` conduit matrix, `02B-1`, `02E`, `05D-0`, `Tri-Device Conduit` Q3 test).

This lives exclusively in the throwaway worktree branch `prototype/web-hero-lab` and is **not** production code.

## Run locally

```bash
python3 -m http.server 4173 --directory prototypes/web-hero-lab
```

Open `http://127.0.0.1:4173/`.

## URL parameters

- `?variant=A|B|C` — active hero concept (default `A`)
  - `A`: **Master Tape Splice** (`01A+01F` solo · pinch-axis shutter split at Col 4)
  - `B`: **Drafting Press & Tangent Spine** (90°-rotated `3×6` conduit tower + quiet `Tri-Device Conduit` Q3 test · counterweight tracks + upward cobalt curtain)
  - `C`: **Acoustic Aperture Plate** (`01A+01F` solo · unified `6×3` viewport matrix w/ knock-outs · pinch-tile aperture portal)
- `?theme=dark|light` — `Mono Dark` (`#0b0e14`, default) or `Mono Light` (`#f4f2e8`)
- `?motion=full|reduced` — full mechanical choreography or calm instant reduced state (defaults to OS `prefers-reduced-motion`)
- `?bar=0|1` — hide/show the bottom-center throwaway switcher bar (`0` for clean screenshots)

Keyboard: `←` / `→` cycle variants `A ↔ B ↔ C` (ignored when focus is inside an input/textarea/select).

## Playwright capture suite

```bash
node prototypes/web-hero-lab/capture.mjs
```

Writes PNG captures to `prototypes/web-hero-lab/captures/` and prints a JSON audit report (console/page errors, overflow checks, font load status, LCP first-paint `opacity`, hero pin heights, and `04C` simulated steady-scroll peak score).
