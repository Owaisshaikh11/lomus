# Lomus Web Site Prototype (Cumulative)

Zero-build-step cumulative prototype locking each visual/motion slice sequentially (`#159 → #160 → #161 → #162`) before production porting. Currently locked through **`#159` Hero (`C2 — Antiphonal Relay`)** with Band 2 fenced as a placeholder for **`#160`**.

See [`PROTOTYPE_LEDGER.md`](./PROTOTYPE_LEDGER.md) for edit boundaries and [`LOCKED_HERO_SPEC.md`](./LOCKED_HERO_SPEC.md) for the `#159` contract.

## Run locally

```bash
python3 -m http.server 4175 --directory prototypes/web-site
```

Open `http://127.0.0.1:4175/`.

## URL parameters

- `?theme=dark|light` — `Mono Dark` (`#0b0e14`, default) or `Mono Light` (`#f4f2e8`)
- `?motion=full|reduced` — full choreography or calm instant reduced state (defaults to OS `prefers-reduced-motion`)
- `?bar=0|1` — hide/show the minimal throwaway `SITE LAB` bar (`0` for clean captures)

## Playwright verification suite

```bash
node prototypes/web-site/capture.mjs
```

Serves on port `4175`, writes fresh PNGs + `audit-report.json` to `prototypes/web-site/captures/159-hero-c2/`, and asserts fonts, LCP, overflow, `04C`, `?bar=0` datum centering, zoom handoff opacity, and exact `C2` conduit invariants.

## Branches & Archives

| Branch / Tag | Purpose |
|---|---|
| `prototype/web-site-combined` | Active cumulative prototype (`prototypes/web-site/`) |
| `backup/159-hero-c2-final` / `lock/159-hero-c2` | Immutable `#159` Hero lock snapshot |
| `prototype/web-hero-lab @ 7d969eb` | Archived `C1`/`C2`/`C3` polish lab (read-only) |
| `backup/web-hero-c-v1 @ 660088d` | Archived A/B/C v1 comparison lab (read-only) |
| `prototype/web-motifs-and-motion @ a8f6fdb` | Locked `#152` motif & motion spec (`LOCKED_MOTION_SPEC.md`) |
| `prototype/lomus-brand-mark @ db9ba39` | Locked `#150/#151` mark & palette (`BRAND_SHEET.md`) |
