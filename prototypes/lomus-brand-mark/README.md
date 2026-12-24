# Lomus Brand Mark Prototype (#151)

> **Throwaway prototype** on branch `prototype/lomus-brand-mark` — never merged directly to `main`.

Interactive visual studio comparing **12 single-ink SVG marks** across 4 Lomus-native concept families, **3 custom hand-constructed vector wordmarks** (zero font dependency), and **3 parallel-stream brand graphic motifs** derived from the `#150` *Sculptural Hi-Fi Minimalism* brief.

## Open

Double-click `index.html` in any browser (works fully offline), or run:

```sh
python3 -m http.server -d prototypes/lomus-brand-mark 8765
# Open http://localhost:8765
```

URL params are shareable & reload-stable:
- `?view=gallery|spotlight|compare`
- `?theme=mono-light|mono-dark|cobalt-light|cobalt-dark`
- `?mark=1a..4c`
- `?wm=luvi|chamfer|soundaura`
- `?motif=stream|conduit|horizon|none`
- `?short=1b,2c,3a,4b`

## Keyboard shortcuts

- `←` / `→` — cycle marks
- `W` — cycle wordmark (`LUVI-Cut` / `Chamfered Hi-Fi` / `Tight Lowercase`)
- `M` — cycle optional brand motif (`Phase S-Stream` / `Tri-Device Conduit` / `Groove Horizon` / `None`)
- `T` — cycle polarity (`Mono Light` / `Mono Dark` / `Cobalt Light` / `Cobalt Dark`)
- `G` — toggle construction grid overlay
- `Esc` — close pick summary modal or return to Gallery

## Files

- `brand-board.html` — **Final Brand Mood Board** locking `1A (Pinch L)`, `Funnel Display 700 (-0.036em)` wordmark, **Option A · Cohesive Funnel** UI typography (`Funnel Display 500` · `Funnel Sans` · `Geist Mono` · `Geist Pixel`), `Tri-Device Conduit`, `Mono Light` / `Mono Dark` + subtle `Cobalt Peek`, WCAG ratios, lockups, Android adaptive suite & Do/Don't guardrails
- `typography-lab.html` — interactive **UI Typography Pairing Lab** (100% SIL OFL-1.1) modeled on `nualt.fr/en`'s measured scale (`--type-ratio: 1.33` / `1.25`), comparing Display headings, Body/UI sans, single Monospace (`IBM Plex Mono` vs. `Geist Mono`), and optional `Geist Pixel` numerals
- `BRAND_SHEET.md` — authoritative Markdown identity specification & handoff doc for `/to-spec` and `#152`
- `build_brand_board.py` — mood board HTML builder reading `assets.json` (computes WCAG contrast ratios directly at build time)
- `build_typography_lab.py` — UI typography pairing lab builder reading `assets.json`
- `index.html` — self-contained interactive 12-mark comparison studio
- `wordmark-lab.html` — focused **1A (Pinch L) + Tri-Device Conduit** wordmark & SIL OFL-1.1 font pairing lab (8 live webfonts vs. baseline `Tight Lowercase` SVG)
- `build_assets.py` — parametric SVG geometry generator (exact arc fillets, concentric offsets, zero clipPaths)
- `build_html.py` — HTML studio builder reading `assets.json`
- `build_wordmark_lab.py` — font pairing lab builder reading `assets.json`
- `assets.json` — generated SVG path dataset
- `svg/` — exported standalone monochrome `.svg` files (`marks/`, `wordmarks/`, `motifs/`)
- `refs/` — the 4 owner reference images from `#150`
