# Lomus Web Motifs & Motion Prototype (#152)

> **Throwaway prototype** on branch `prototype/web-motifs-and-motion` — **NO PR, never merged to `main`.**

Interactive visual motif exploration for ticket **#152**, comparing 5 Archival Hi-Fi geometric motifs across Mono Light, Mono Dark, and Cobalt surfaces, plus an interactive mixer and mobile responsiveness check.

## Open

Double-click `motif-lab.html` in any browser (fonts load from Google Fonts with system fallbacks), or serve locally:

```sh
python3 -m http.server -d prototypes/web-motifs-and-motion 8766
# Open http://localhost:8766/motif-lab.html
```

## Owner Selection

- **Selected motif:** **04 — Tangent Keystones & Quarter-Arcs** (tested on dark surface).
- **v1 Motion Lab (`tangent-motion-lab.html`) locked picks:**
  - **Hero:** `01A` (90° Detent Lock-In) + seamless idle `01F` (Calm Ambient Breath)
  - **Dividers:** `02B` (Hairline Conduit Draw)
  - **Braided Spine:** `03C` (Scroll-Scrubbed Conduit Draw, upgraded with damped fluid lerp + tapered travelling packets)
  - **Patchboard:** `04D` (Coupled Gear Cascade, upgraded with clean wheel-step support without `04E`'s guide circles)
  - **Buttons:** `05D` (Conduit Perimeter Trace + top-right corner notch)
  - **Easing:** `settle` (`cubic-bezier(0.22, 1, 0.36, 1)`) · **Surface:** Dark · **Motion:** Full

## The 5 Motifs Compared

| # | Motif | Lab Role | Motion / Interaction Cue |
|---|---|---|---|
| `01` | **Bitstream & Tri-Lane Tiles** | Recommended · Signature Sync Grid | Hero arrival & negative-space punctuation (`Shuffle`, `Replay Arrival`) |
| `02` | **Braun Perforation / Check-Bit Matrix** | Industrial Hardware | Diagonal aperture sweep & check-bit field (`Run Self-Test Wave`, `Reset Pins`) |
| `03` | **Archival Sleeve Spines** | Flat Playlist Order | Unsorted → canonical shelf order (`Scatter & Sort`) |
| `04` | **Tangent Keystones & Quarter-Arcs** *(selected)* | Wildcard · Pure 1A Sculpture | 90° hardware detents → unbroken conduit (`Scramble`, `90° Snap Aligned`) |
| `05` | **Architectural Tetris** | Reference Baseline · Re-themed | Polyomino drop baseline (`nualt.fr/en` reference control, `Replay Drop`) |

## Verification Captures

Stored in [`captures/`](./captures/) (796K total):

- `v2-light-top.png` — Mono Light top view
- `shot-2-dark-m2.png` — Mono Dark · Motif `02` Braun Perforation / Check-Bit Matrix
- `v2-cobalt-m4.png` — Cobalt · Motif `04` Tangent Keystones & Quarter-Arcs
- `v2-light-m5.png` — Mono Light · Motif `05` Architectural Tetris baseline
- `v3-mixer.png` — Interactive surface/motif mixer view
- `v3-mobile.png` — Mobile layout verification

## Locked Brand Tokens & Upstream Pin

- **Upstream pin:** `prototype/lomus-brand-mark` @ `db9ba39` (closed ticket **#151** — keep untouched)
- **Geometry:** Archival Hi-Fi — `1px` collapsed hairline grid, `0px` corners, `0` shadows
- **Mark:** `1A (Pinch L)`

### Typography

| Role | Token | Value |
|---|---|---|
| Display | `--font-display` | `"Funnel Display", system-ui, -apple-system, sans-serif` (`500`, `700`) |
| Body / UI Sans | `--font-sans` | `"Funnel Sans", system-ui, -apple-system, sans-serif` (`400`, `500`, `600`) |
| Monospace | `--font-mono` | `"Geist Mono", ui-monospace, SFMono-Regular, monospace` (`400`, `500`) |
| Pixel Numerals | `--font-pixel` | `"Geist Pixel", "Geist Mono", ui-monospace, monospace` (`400`) |

### Motion Curves (zero bouncy springs)

- `--ease-settle`: `cubic-bezier(0.22, 1, 0.36, 1)`
- `--ease-roll`: `cubic-bezier(0.32, 0, 0.16, 1)`
- `--ease-trace`: `cubic-bezier(0.65, 0, 0.35, 1)`

### Surface Palettes

| Token | Mono Light (`data-surface="light"`) | Mono Dark (`data-surface="dark"`) | Cobalt (`data-surface="cobalt"`) |
|---|---|---|---|
| `--lomus-bg` | `#f4f2e8` | `#0b0e14` | `#0755b5` |
| `--lomus-surface` | `#faf8f1` | `#121722` | `#0755b5` |
| `--lomus-surface-alt` | `#ece9dc` | `#181f2d` | `#064ca3` |
| `--lomus-ink` | `#11151b` | `#f4f2e8` | `#f4f2e8` |
| `--lomus-muted` | `#505863` | `#98a3b3` | `rgba(244, 242, 232, 0.80)` |
| `--lomus-border` | `rgba(17, 21, 27, 0.16)` | `rgba(244, 242, 232, 0.16)` | `rgba(244, 242, 232, 0.24)` |
| `--lomus-border-strong` | `rgba(17, 21, 27, 0.44)` | `rgba(244, 242, 232, 0.48)` | `rgba(244, 242, 232, 0.58)` |
| `--lomus-cobalt` | `#0755b5` | `#559bff` | `#f4f2e8` |
| `--lomus-cobalt-muted` | `#326daa` | `#6c98cc` | `rgba(244, 242, 232, 0.74)` |
| `--lomus-cobalt-band` | `#0755b5` | `#0755b5` | `#0755b5` |
| `--lomus-cobalt-ink` | `#f4f2e8` | `#f4f2e8` | `#f4f2e8` |
| `--lomus-focus` | `#0755b5` | `#559bff` | `#f4f2e8` |

## Final Refinement Pass (`tangent-motion-final.html`)

Focused single-file lab executing the locked `04 · Tangent Keystones` picks plus requested polish (no bloat, zero shadows/blur/bounce):

| # | Section | Preserved Baseline | Refinements Built |
|---|---|---|---|
| `01` | **Hero Conduit** | `01A` (90° Detent Lock-In) | Seamless `+280ms` handoff → tapered `01F` ambient breath with tangent pinch kiss rings & `Serene 5.2s` / `Brisk 3.4s` cadence (timer-safe replay) |
| `02` | **Band Dividers** | `02B-0` (Hairline Conduit Draw) | `02B-1` Dual-Ear Pinch Unfold · `02B-2` Datum Pulse Hairline · `02B-3` Editorial Index Double-Rule |
| `03` | **Braided Spine** | `03C-0` (Original Raw Scrub) | `03C-1` Fluid Damped + Travelling Packets *(recommended)* · `03C-2` Fluid Damped + Harmonic Bead Kiss (bounded wheel capture, velocity-reactive tapered packets, crossing kiss wakes) |
| `04` | **Patchboard** | `04D` (Coupled Gear Cascade) | Clean click + wheel accumulator (`42px` threshold, `140ms` lock, `±90°`), `Tile Wheel` toggle, `1-Hop` vs `2-Hop Wave`, zero `04E` guide circles |
| `05` | **Buttons** | `05D-0` (Conduit Perimeter Trace) | `05D-1` Dual-Head Tangent Kiss · `05D-2` Notch-Detent + Micro-Slide · `05D-3` Tapered Signal Comet · `05D-4` Pinch-Squeeze + Polarity Flash · `05D-5` Precision Hatch-Edge Keycap |

Captures in `captures/`: `final-dark-hero-dividers.png`, `final-dark-spines.png`, `final-light-buttons.png`, `final-cobalt-band.png`.

## Files

- `motif-lab.html` — self-contained 5-motif interactive visual lab (throwaway prototype)
- `tangent-motion-lab.html` — v1 28-specimen `04 · Tangent Keystones` motion & micro-interaction lab (preserved before final refinement pass)
- `tangent-motion-final.html` — final refinement pass focused on the locked `04 · Tangent Keystones` picks
- `captures/` — verification screenshots across light, dark, cobalt, mixer, mobile, and final refinement states
- `README.md` — this archival record
