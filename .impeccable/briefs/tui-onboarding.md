# Surface Brief: First-Run Welcome & Device Onboarding

- **Target:** `lomus` / `lomus tui` uninitialized entrypoint & `--welcome` replay
- **Mode:** `Operate` (with restrained hero craft on initial arrival)
- **Breakpoints:** Inherits `Wide` (`84×11` Braille hero), `Medium` (`64×9` Braille hero), `Narrow` (`48×3` Half-Block fallback), and `<40×12` guard from [DESIGN.md](../../DESIGN.md)

## Scope & Job

Welcome a first-time **Device** cleanly without boxy clutter or blocking delays, guide the owner through **Pair with an existing Device** or **Initialize first Device** using auto-detected host defaults, optionally mint a single-use QR/pairing code for a second **Device** right after initialization, and hand off smoothly into First Sync / USB **Seed Reconciliation** (`ADR-0009`) or View `1` (**Library**).

## Stages, Transitions & States

1. **Entry & Returning-User Gate**:
   - Bare `lomus` (no subcommand) and `lomus tui` launch the TUI (`cliamp`-style); `lomus <subcommand>` (`init`, `pair`, `sync`, etc.) runs headless CLI commands directly.
   - If local **Device** config is absent, launch enters this Welcome & Onboarding flow; if initialized, launch opens straight into View `1` (**Library**) with zero splash delay (`--welcome` replays the intro anytime).
2. **Stage 1 — Centered Welcome Sanctuary**:
   - Open terminal canvas (`50%+` breathing room, zero heavy card boxes or equalizer clutter).
   - Baked `Monoton` `2×4` Unicode Braille wordmark (`Lomus`) animated once over ~`850ms` via a left-to-right multi-lane vinyl-groove stroke sweep in `Braun Nocturne` blues (`info-cyan` tip settling into `accent-cobalt` / `accent-cerulean` / `accent-indigo` / `ink-phosphor`).
   - Any keypress skips/settles the animation immediately (`NO_COLOR` / `Reduced Motion` renders settled static Braille or `HalfBlock` immediately).
   - Crisp 1-line tagline underneath: `"Your music, bit-exact across every device."`
   - Two borderless `▸` actions: `Pair with an existing Device` and `Initialize first Device`, plus quiet single-line key hints (`1–2 / ↑↓ select · Enter continue · r replay · q quit`).
3. **Stage 2 — Header Morph & Borderless Hairline Form**:
   - Choosing either path morphs the hero smoothly into a compact top-center `L O M U S` header above a subtle hairline rule and reveals a borderless, hairline-underlined form (strict `EditField` modal input isolation):
     - Auto-detected `Device Name` (hostname), inline `Platform` pill selector (`● linux   ○ windows`), `Server URL`, `Pairing Code` (or `lomus://pair?...` URI) / masked `LOMUS_BOOTSTRAP_SECRET` (`[show]`/`[hide]`), and `Library Root` (defaulting to OS music dir e.g. `~/Music` with live Playlist/audio file detection note + `[Browse…]` `rfd` picker).
4. **Stage 3 — Post-Initialize `"Pair another Device?"` Gate** *(Initialize path only; Pair skips to Stage 4)*:
   - Confirms `● First Device initialized · TLS identity saved to OS Keyring`.
   - Offers `Pair another Device now` (expanding in-place to show a UTF-8 half-block `▀▄█` QR code + single-use pairing code + `lomus://pair?...` URI + expiry countdown for Android/laptop) or `Continue to Library & Sync`.
5. **Stage 4 — Device Ready & First Sync / Seed Reconciliation**:
   - Checks `<Library Root>` and offers `[Enter] Run First Sync / Seed Reconciliation` (triggering `ADR-0009` pre-mutation confirmation when local audio files already exist) or `[l] Open Library (View 1)`.
6. **Error & Offline States**:
   - Unreachable server, invalid pairing/bootstrap code, or keyring fallback surfaces an inline recoverable `✗` notice beside the form without wiping typed inputs.

## Direction contract

- **THESIS:** Let a single precision `Monoton` Braille wordmark and borderless hairline flow replace splash dead-ends and noisy card clutter while bridging directly into multi-**Device** QR pairing and **Seed Reconciliation**.
- **OWN-WORLD:** Braun Nocturne (`DESIGN.md` cobalt/cerulean/ice-cyan tokens on transparent `Color::Reset`, baked `Monoton` Braille lanes, hairline underlines, monochrome-safe `▸` / `●` / `▀▄█` glyphs).
- **STORY:** The owner types `lomus`, watches the `Monoton` strokes sweep into place (or skips instantly), picks Initialize or Pair, confirms auto-detected `Device` and `Library Root` details, optionally scans the QR code on Android, and lands straight in sync or View `1`.
- **FIRST VIEWPORT:** Centered `84×11` `Monoton` Braille `Lomus` wordmark, `"Your music, bit-exact across every device."` tagline, two borderless `▸` actions (`Pair with an existing Device`, `Initialize first Device`), and single-line footer hints.
- **FORM:** Centered Sanctuary morphing to Top-Center Hairline Form. `seed: prototype/tui-onboarding (Variant A + Braun Nocturne)`.
- **FINISH:** unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance (no raster assets in Desktop TUI)
