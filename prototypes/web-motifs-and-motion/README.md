# Lomus Web Motifs & Motion Prototype (#152)

> **Decision prototype branch** (`prototype/web-motifs-and-motion`) — **NO PR, never merged to `main`.**
>
> Upstream pins: `prototype/lomus-brand-mark @ db9ba39` · `research/inspiration-analysis @ a248634`.

---

## CANONICAL — Implement from here

Everything in this section is the **locked source of truth** for `#152`, `#154`, `#155`, and `web/DESIGN.md`:

- **[`LOCKED_MOTION_SPEC.md`](./LOCKED_MOTION_SPEC.md)** — Authoritative implementation contract (exact tokens, curves, coordinates, timings, interaction semantics, production library adaptation rule, and `DO NOT DRIFT` list).
- **[`tangent-motion-final.html`](./tangent-motion-final.html)** — Preserved interactive final refinement lab for **`04 · Tangent Keystones & Quarter-Arcs`** (visual/timing/interaction spec; adapt to production libraries in `#154` rather than copy-pasting raw `<script>` code).
- **[`captures/`](./captures/)** — Canonical verification screenshots:
  - `final-dark-hero-dividers.png` — Mono Dark · `01A+01F` Hero Conduit & Band Dividers
  - `final-dark-spines.png` — Mono Dark · `03C-*` Braided Conduit Spines
  - `final-light-buttons.png` — Mono Light · `05D-*` Button Systems
  - `final-cobalt-band.png` — Cobalt Band (`#0755b5`) with solid `#f4f2e8` ink
  - `prompt-04c-live.png` — Mono Dark · Live `04C` Pinch-Corner Specimen Card
  - `prompt-ack-1-reduced.png` — Mono Dark · Live `ACK-1` confirmation strip + `Undo`
  - `toggle-01f-03a-light-cobalt.png` — Mono Light + Cobalt Band · `01F` header toggle & `03A` footer control with sync dot
  - `prompt-mobile-390.png` — Mobile `390px` header (`01F`) & bottom-inset prompt verification

### Locked Picks At a Glance

| Slot | Pick |
|---|---|
| Visual Family | **`04 — Tangent Keystones & Quarter-Arcs`** (zero audio clichés) |
| Hero | **`01A+01F`** (`90°` Detent Lock-In → `+280ms` → Calm Ambient Breath) |
| Dividers | **`02B-1`** (`Dual-Ear Pinch Unfold`) |
| Braided Spine | **`03C-1`** (`Fluid Damped + Travelling Packets`) |
| Patchboard | **`04D+Wheel`** (`Coupled Gear Cascade + Wheel Detent · 1-hop`, zero `04E` circles) |
| Buttons | **`05D-0`** (`Original Conduit Perimeter Trace` + top-right corner notch) |
| Easing | **`settle`** `cubic-bezier(0.22, 1, 0.36, 1)` (supporting: `roll`, `trace`) |
| Polarity | Co-equal `Mono Dark` (`#0b0e14`) & `Mono Light` (`#f4f2e8`) + `#0755b5` Cobalt Band (solid `#f4f2e8` ink) |
| Theme Toggle | **`01F`** (`Braided Bus Rocker` · `LT`/`DK` + `90°` elbow SVG) |
| Page Transition | **`02E`** (`Pinch-Seam Split` · `480ms settle`, `0ms` when reduced) |
| Footer Motion Control | **`03A`** (`Live Conduit Waveform → Flatline` · **NO keyboard shortcut / NO `Shift+M`**) |
| Rough-Scroll Prompt | **`04C`** (`Pinch-Corner Specimen Card` · bottom-left · `05D-0` notch) |
| Acknowledgment | **`ACK-1`** (`Calm In-Place Confirmation + Undo` · `2800ms` hold) |
| Sensitivity Preset | **`Balanced`** (`1800ms` window · burst `1900 px/s` · reversal `65px`) |

---

## ARCHIVE — Historical only (DO NOT implement)

Superseded exploration prototypes and screenshots are preserved verbatim under [`archive/`](./archive/) so decision history stays intact without risking implementation drift. **Implement ONLY `01F`, `02E`, `03A`, `04C`, `ACK-1`, `Balanced` from the addendum in `LOCKED_MOTION_SPEC.md` (with NO `Shift+M` keybind):**

- `archive/scroll-prompt-lab.html` — Archived exploratory lab for rough-scroll prompts & ack styles (reference only; implement **ONLY** `01F`, `02E`, `03A`, `04C`, `ACK-1`, `Balanced`)
- `archive/toggle-motion-lab.html` — Archived exploratory lab for theme toggles, transitions & footer motion controls (reference only; contains superseded `Shift+M` keybind — **DO NOT implement unpicked options or any keybind**)
- `archive/motif-lab.html` — Initial 5-motif visual comparison lab (`01`–`05`, including rejected `05` Tetris baseline)
- `archive/tangent-motion-lab.html` — v1 28-specimen motion exploration lab (contains superseded `01B–E`, `04E` guide circles, etc.)
- `archive/captures/` — Earlier exploration captures (`shot-2-dark-m2.png`, `v2-cobalt-m4.png`, `v2-light-m5.png`, `v2-light-top.png`, `v3-mixer.png`, `v3-mobile.png`)

---

## Open Locally

```sh
python3 -m http.server -d prototypes/web-motifs-and-motion 8766
# Open http://localhost:8766/tangent-motion-final.html
```
