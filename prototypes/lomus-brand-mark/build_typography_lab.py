#!/usr/bin/env python3
"""Builds prototypes/lomus-brand-mark/typography-lab.html from assets.json.

Interactive UI Typography Pairing Lab (100% SIL OFL-1.1) grounded in:
  - Locked #151 Brand Identity: 1A (Pinch L), Funnel Display 700 (-0.036em) "Lomus",
    Tri-Device Conduit, Mono Light (#f4f2e8) & Mono Dark (#0b0e14) + Cobalt Peek (#0755b5 / #559bff).
  - Measured #146 nualt.fr/en research findings:
      * --type-ratio: 1.33 (mobile <= 639px: 1.25)
      * Desktop body 15px (0.9375rem), short laptop 14px (0.875rem), UI control 13px (0.8125rem)
      * NO commercial Yellix — 100% SIL OFL-1.1 substitutes
      * STRICTLY ONE monospace font (IBM Plex Mono OR Geist Mono — never preload both)
      * Optional Geist Pixel (SIL OFL-1.1) for oversized FAQ numerals (01, 02, 03) & accents
      * AA-passing code syntax colors on warm cream & obsidian (computed at build time)
"""

from __future__ import annotations

import html
import json
from pathlib import Path

ROOT = Path(__file__).parent
ASSETS = json.loads((ROOT / "assets.json").read_text())

MARK_1A = next(m for m in ASSETS["marks"] if m["id"] == "1a")
MOTIF_CONDUIT = next(mt for mt in ASSETS["motifs"] if mt["id"] == "conduit")


def hex_to_rgb(h: str) -> tuple[float, float, float]:
    h = h.lstrip("#")
    return tuple(int(h[i : i + 2], 16) / 255.0 for i in (0, 2, 4))  # type: ignore[return-value]


def linearize(c: float) -> float:
    return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4


def luminance(h: str) -> float:
    r, g, b = (linearize(x) for x in hex_to_rgb(h))
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def contrast_ratio(fg: str, bg: str) -> float:
    l1, l2 = luminance(fg), luminance(bg)
    hi, lo = max(l1, l2), min(l1, l2)
    return (hi + 0.05) / (lo + 0.05)


# Calibrated AA-passing (>= 4.5:1) syntax palettes for Light (#ece9dc) and Dark (#181f2d)
# Fixes nualt.fr/en's failing GitHub Light #e36209 (3.07:1) and #d73a49 (4.03:1) tokens.
SYNTAX_LIGHT = {
    "bg": "#ece9dc",
    "plain": "#11151b",
    "comment": "#505863",
    "cmd": "#0755b5",      # Cobalt Peek
    "flag": "#5a32a3",     # Deep violet
    "str": "#0a5c36",      # Deep forest
    "num": "#9a3412",      # Burnt rust (AA replacement for #e36209)
    "key": "#9e1c23",      # Deep crimson (AA replacement for #d73a49)
}
SYNTAX_DARK = {
    "bg": "#181f2d",
    "plain": "#f4f2e8",
    "comment": "#98a3b3",
    "cmd": "#559bff",      # Cobalt Peek dark
    "flag": "#c4b5fd",     # Soft violet
    "str": "#6ee7b7",      # Crisp mint
    "num": "#fdba74",      # Warm amber
    "key": "#fca5a5",      # Soft coral
}

for label, pal in (("light", SYNTAX_LIGHT), ("dark", SYNTAX_DARK)):
    bg = pal["bg"]
    for role, fg in pal.items():
        if role == "bg":
            continue
        r = contrast_ratio(fg, bg)
        assert r >= 4.5, f"Syntax token {label}.{role} ({fg} on {bg}) failed AA: {r:.2f}:1"

DISPLAY_FONTS = [
    {
        "id": "funnel-display",
        "name": "Funnel Display",
        "css": "'Funnel Display', system-ui, sans-serif",
        "tag": "Unified w/ Wordmark",
        "trackH1": -0.035,
        "trackH2": -0.028,
        "defaultWeight": 500,
        "note": "Exact family as the locked Lomus wordmark. Weight 500 echoes Yellix's effortless calm while 700 stays reserved for the logo.",
        "google": "Funnel+Display:wght@400;500;600;700",
    },
    {
        "id": "schibsted-grotesk",
        "name": "Schibsted Grotesk",
        "css": "'Schibsted Grotesk', system-ui, sans-serif",
        "tag": "Closest to Nualt/Yellix",
        "trackH1": -0.038,
        "trackH2": -0.030,
        "defaultWeight": 500,
        "note": "Disciplined Nordic grotesque built for hairline grids. Strongest open-source counterpart to Yellix's flat editorial poise.",
        "google": "Schibsted+Grotesk:wght@400;500;600;700",
    },
    {
        "id": "onest",
        "name": "Onest",
        "css": "'Onest', system-ui, sans-serif",
        "tag": "Balanced Hi-Fi Product",
        "trackH1": -0.032,
        "trackH2": -0.025,
        "defaultWeight": 500,
        "note": "Clean circular bowls that echo 1A (Pinch L). Reads calm and flagship-grade at both 58px hero scale and 15px UI copy.",
        "google": "Onest:wght@400;500;600;700",
    },
    {
        "id": "instrument-sans",
        "name": "Instrument Sans",
        "css": "'Instrument Sans', system-ui, sans-serif",
        "tag": "Swiss Technical Tool",
        "trackH1": -0.034,
        "trackH2": -0.026,
        "defaultWeight": 500,
        "note": "Tight neo-grotesk engineered for modern developer tools. Crisp apertures without distracting quirks — great for CLI/sync docs.",
        "google": "Instrument+Sans:wght@400;500;600;700",
    },
    {
        "id": "bricolage-grotesque",
        "name": "Bricolage Grotesque",
        "css": "'Bricolage Grotesque', system-ui, sans-serif",
        "tag": "Sculptural Indie Soul",
        "trackH1": -0.034,
        "trackH2": -0.026,
        "defaultWeight": 500,
        "note": "Warm optical-size contrast with subtle ink personality. Furthest from generic SaaS templates — unmistakably handmade.",
        "google": "Bricolage+Grotesque:wght@400;500;600;700",
    },
    {
        "id": "plus-jakarta-sans",
        "name": "Plus Jakarta Sans",
        "css": "'Plus Jakarta Sans', system-ui, sans-serif",
        "tag": "Warm Geometric",
        "trackH1": -0.036,
        "trackH2": -0.028,
        "defaultWeight": 500,
        "note": "Friendly rounded geometric counters that pair smoothly with chunky single-ink marks and soft cream paper surfaces.",
        "google": "Plus+Jakarta+Sans:wght@400;500;600;700",
    },
]

BODY_FONTS = [
    {
        "id": "inter",
        "name": "Inter",
        "css": "'Inter', system-ui, sans-serif",
        "tag": "Nualt Baseline",
        "note": "Exact body/UI workhorse measured on nualt.fr/en. Unbeatable readability for dense /docs prose and 13px controls.",
        "google": "Inter:wght@400;500;600;700",
    },
    {
        "id": "funnel-sans",
        "name": "Funnel Sans",
        "css": "'Funnel Sans', system-ui, sans-serif",
        "tag": "Funnel Companion",
        "note": "Built by the same foundry to sit natively under Funnel Display. Zero pairing friction and warmer than Inter.",
        "google": "Funnel+Sans:wght@400;500;600;700",
    },
    {
        "id": "onest",
        "name": "Onest",
        "css": "'Onest', system-ui, sans-serif",
        "tag": "Product Neutral",
        "note": "Open counters and gentle rhythm. Lets you ship a lean 2-root font stack when paired as both Display and Body.",
        "google": None,  # already loaded via DISPLAY_FONTS
    },
    {
        "id": "dm-sans",
        "name": "DM Sans",
        "css": "'DM Sans', system-ui, sans-serif",
        "tag": "Editorial Geometric",
        "note": "Low-contrast geometric sans that feels like hi-fi liner notes at 15px / 1.6 line height on warm newsprint paper.",
        "google": "DM+Sans:wght@400;500;600;700",
    },
    {
        "id": "albert-sans",
        "name": "Albert Sans",
        "css": "'Albert Sans', system-ui, sans-serif",
        "tag": "Nordic Minimal",
        "note": "Calm, even Scandinavian geometry with clean small-size hinting across Linux, Windows, and Android.",
        "google": "Albert+Sans:wght@400;500;600;700",
    },
]

MONO_FONTS = [
    {
        "id": "ibm-plex-mono",
        "name": "IBM Plex Mono",
        "css": "'IBM Plex Mono', ui-monospace, monospace",
        "tag": "Editorial Hi-Fi",
        "note": "Used in nualt.fr/en's code preview. Slightly warmer serifs on i/l/1 give CLI commands a tactile hardware-manual character.",
        "google": "IBM+Plex+Mono:wght@400;500",
    },
    {
        "id": "geist-mono",
        "name": "Geist Mono",
        "css": "'Geist Mono', ui-monospace, monospace",
        "tag": "Modern Precision",
        "note": "Razor-clean geometric monospace built alongside Geist Pixel. Tighter horizontal rhythm for hashes, paths, and status tables.",
        "google": "Geist+Mono:wght@400;500",
    },
]

PIXEL_FONTS = [
    {
        "id": "geist-pixel",
        "name": "Geist Pixel",
        "css": "'Geist Pixel', ui-monospace, monospace",
        "tag": "Nualt Exact (OFL)",
        "numSize": "clamp(2.2rem, 3.6vw, 3.1rem)",
        "note": "Exact SIL OFL-1.1 face from Vercel used for nualt.fr/en's oversized FAQ numerals (01, 02, 03). Only 2 small woff2 subsets.",
        "google": "Geist+Pixel",
    },
    {
        "id": "silkscreen",
        "name": "Silkscreen",
        "css": "'Silkscreen', ui-monospace, monospace",
        "tag": "Hardware Bitmap",
        "numSize": "clamp(1.75rem, 2.8vw, 2.45rem)",
        "note": "Chunkier retro-LCD bitmap numerals reminiscent of classic hi-fi audio decks and studio synthesizers.",
        "google": "Silkscreen:wght@400",
    },
    {
        "id": "off",
        "name": "Off (Pure Sans / Mono)",
        "css": "",
        "tag": "Leanest Budget",
        "numSize": "clamp(1.7rem, 2.6vw, 2.2rem)",
        "note": "Zero pixel font preload — uses your chosen Monospace face for tabular FAQ numerals (01, 02, 03) for minimum page weight.",
        "google": None,
    },
]

PRESETS = [
    {
        "id": "a",
        "label": "A · Cohesive Funnel",
        "badge": "RECOMMENDED",
        "display": "funnel-display",
        "dw": 500,
        "body": "funnel-sans",
        "mono": "geist-mono",
        "pixel": "geist-pixel",
        "summary": "Same Funnel root as the locked logo, lighter weight 500 headings, Geist Mono + Geist Pixel harmony.",
    },
    {
        "id": "b",
        "label": "B · Nualt Faithful",
        "badge": "CLOSEST TO INSPIRATION",
        "display": "schibsted-grotesk",
        "dw": 500,
        "body": "inter",
        "mono": "ibm-plex-mono",
        "pixel": "geist-pixel",
        "summary": "Open-source mirror of nualt.fr/en (Schibsted replaces commercial Yellix) with single IBM Plex Mono.",
    },
    {
        "id": "c",
        "label": "C · Current Spec + Pixel",
        "badge": "BRAND SHEET BASELINE",
        "display": "funnel-display",
        "dw": 600,
        "body": "inter",
        "mono": "ibm-plex-mono",
        "pixel": "geist-pixel",
        "summary": "Your existing BRAND_SHEET.md stack upgraded with optional Geist Pixel FAQ numerals.",
    },
    {
        "id": "d",
        "label": "D · Swiss Zero-Pixel",
        "badge": "LEANEST PAYLOAD",
        "display": "instrument-sans",
        "dw": 500,
        "body": "inter",
        "mono": "geist-mono",
        "pixel": "off",
        "summary": "Pure precision tool aesthetic — zero pixel font preload, crisp Instrument Sans + Inter + Geist Mono.",
    },
    {
        "id": "e",
        "label": "E · Sculptural Indie",
        "badge": "HIGHEST CHARACTER",
        "display": "bricolage-grotesque",
        "dw": 500,
        "body": "dm-sans",
        "mono": "ibm-plex-mono",
        "pixel": "geist-pixel",
        "summary": "Distinctive vinyl-liner warmth with Bricolage headings and calm DM Sans prose.",
    },
    {
        "id": "f",
        "label": "F · Minimal 2-Family",
        "badge": "FASTEST ECOSYSTEM",
        "display": "onest",
        "dw": 500,
        "body": "onest",
        "mono": "geist-mono",
        "pixel": "geist-pixel",
        "summary": "One rounded sans across UI & headings (echoing 1A), paired with Geist Mono + Geist Pixel.",
    },
]


def google_fonts_href() -> str:
    fams: list[str] = []
    seen: set[str] = set()
    for group in (DISPLAY_FONTS, BODY_FONTS, MONO_FONTS, PIXEL_FONTS):
        for item in group:
            g = item.get("google")
            if g and g not in seen:
                seen.add(g)
                fams.append(f"family={g}")
    return "https://fonts.googleapis.com/css2?" + "&".join(fams) + "&display=swap"


def build_syntax_table_html() -> str:
    rows = []
    for role, label in (
        ("cmd", "Command / Link"),
        ("flag", "Flags / Identifier"),
        ("str", "Strings / Paths"),
        ("num", "Numbers / Counts"),
        ("key", "Keys / Keywords"),
        ("comment", "Comments / Meta"),
    ):
        lf, lb = SYNTAX_LIGHT[role], SYNTAX_LIGHT["bg"]
        df, db = SYNTAX_DARK[role], SYNTAX_DARK["bg"]
        lr = contrast_ratio(lf, lb)
        dr = contrast_ratio(df, db)
        rows.append(
            f"<tr>"
            f"<td>{html.escape(label)}</td>"
            f"<td><span class='syn-chip' style='color:{lf};background:{lb};'>Aa {lf}</span> <span class='ratio-tag'>{lr:.2f}:1</span></td>"
            f"<td><span class='syn-chip' style='color:{df};background:{db};'>Aa {df}</span> <span class='ratio-tag'>{dr:.2f}:1</span></td>"
            f"</tr>"
        )
    return "\n".join(rows)


HTML_TEMPLATE = """<!DOCTYPE html>
<html lang="en" data-mode="light" data-scale="desktop">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>Lomus — UI Typography Pairing Lab (SIL OFL-1.1)</title>
  <link rel="preconnect" href="https://fonts.googleapis.com" />
  <link rel="preconnect" href="https://fonts.gstatic.com" crossorigin />
  <link rel="stylesheet" href="__GOOGLE_FONTS__" />
  <style>
    :root {
      --font-wordmark: 'Funnel Display', system-ui, sans-serif;

      /* Live selectable typography slots (updated by JS) */
      --font-ui-display: 'Funnel Display', system-ui, sans-serif;
      --display-weight: 500;
      --display-track-h1: -0.035em;
      --display-track-h2: -0.028em;
      --font-ui-body: 'Funnel Sans', system-ui, sans-serif;
      --font-ui-mono: 'Geist Mono', ui-monospace, monospace;
      --font-ui-pixel: 'Geist Pixel', ui-monospace, monospace;
      --pixel-num-size: clamp(2.2rem, 3.6vw, 3.1rem);

      /* Measured nualt.fr/en scale tokens (#146) */
      --type-ratio: 1.33;
      --text-body: 0.9375rem;      /* 15px desktop */
      --text-subhead: 1rem;        /* 16px */
      --text-control: 0.8125rem;   /* 13px */
      --text-caption: calc(var(--text-body) / var(--type-ratio));
      --text-h3: calc(var(--text-body) * var(--type-ratio));
      --text-h2: calc(var(--text-h3) * var(--type-ratio));
      --text-h1: calc(var(--text-h2) * var(--type-ratio));
      --text-display: calc(var(--text-h1) * var(--type-ratio));

      /* Mono Light tokens (locked #151) */
      --bg: #f4f2e8;
      --surface: #faf8f1;
      --surface-alt: #ece9dc;
      --ink: #11151b;
      --muted: #505863;
      --border: rgba(17, 21, 27, 0.16);
      --border-strong: rgba(17, 21, 27, 0.44);
      --cobalt: #0755b5;
      --cobalt-muted: #326daa;
      --accent: var(--ink);
      --accent-ink: var(--bg);
      --motif-opacity: 0.08;

      /* AA-passing code syntax tokens (light) */
      --syn-bg: #ece9dc;
      --syn-plain: #11151b;
      --syn-comment: #505863;
      --syn-cmd: #0755b5;
      --syn-flag: #5a32a3;
      --syn-str: #0a5c36;
      --syn-num: #9a3412;
      --syn-key: #9e1c23;
      color-scheme: light;
    }

    html[data-mode="dark"] {
      --bg: #0b0e14;
      --surface: #121722;
      --surface-alt: #181f2d;
      --ink: #f4f2e8;
      --muted: #98a3b3;
      --border: rgba(244, 242, 232, 0.16);
      --border-strong: rgba(244, 242, 232, 0.48);
      --cobalt: #559bff;
      --cobalt-muted: #8ab8ff;
      --motif-opacity: 0.09;

      /* AA-passing code syntax tokens (dark) */
      --syn-bg: #181f2d;
      --syn-plain: #f4f2e8;
      --syn-comment: #98a3b3;
      --syn-cmd: #559bff;
      --syn-flag: #c4b5fd;
      --syn-str: #6ee7b7;
      --syn-num: #fdba74;
      --syn-key: #fca5a5;
      color-scheme: dark;
    }

    body.cobalt-peek {
      --accent: var(--cobalt);
      --motif-opacity: 0.13;
    }
    html[data-mode="light"] body.cobalt-peek { --accent-ink: #ffffff; }
    html[data-mode="dark"] body.cobalt-peek { --accent-ink: #0b0e14; }

    /* Scale simulator matching #146 breakpoints */
    html[data-scale="short"] {
      --type-ratio: 1.33;
      --text-body: 0.875rem;   /* 14px short laptop */
      --text-subhead: 0.9375rem;
      --text-control: 0.8125rem;
    }
    html[data-scale="mobile"] {
      --type-ratio: 1.25;
      --text-body: 1rem;       /* 16px mobile */
      --text-subhead: 0.875rem;
      --text-control: 1rem;
    }

    *, *::before, *::after { box-sizing: border-box; }
    html { scroll-behavior: smooth; }
    body {
      margin: 0;
      background: var(--bg);
      color: var(--ink);
      font-family: var(--font-ui-body);
      font-size: var(--text-body);
      line-height: 1.55;
      -webkit-font-smoothing: antialiased;
      padding-bottom: 56px;
    }
    a { color: inherit; text-decoration: none; }
    button, select {
      font: inherit;
      color: inherit;
      background: transparent;
    }
    button:focus-visible, a:focus-visible, select:focus-visible, summary:focus-visible {
      outline: 2px solid var(--accent);
      outline-offset: 2px;
    }

    .wm {
      font-family: var(--font-wordmark);
      font-weight: 700;
      letter-spacing: -0.036em;
      line-height: 1;
    }

    /* Sticky Locked Brand Topbar */
    .topbar {
      position: sticky;
      top: 0;
      z-index: 40;
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 12px;
      min-height: 54px;
      padding: 8px 20px;
      background: var(--surface);
      border-bottom: 1px solid var(--border);
      flex-wrap: wrap;
    }
    .top-brand {
      display: inline-flex;
      align-items: center;
      gap: 9px;
      white-space: nowrap;
    }
    .top-brand svg { width: 24px; height: 24px; color: var(--accent); flex-shrink: 0; }
    .top-word { font-family: var(--font-wordmark); font-weight: 700; font-size: 21px; letter-spacing: -0.036em; transform: translateY(0.5px); }
    .top-divider { width: 1px; height: 18px; background: var(--border-strong); margin: 0 4px; }
    .top-meta { font-family: var(--font-ui-mono); font-size: 11px; letter-spacing: 0.04em; color: var(--muted); text-transform: uppercase; }

    .top-controls { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
    .seg {
      display: inline-flex;
      border: 1px solid var(--border-strong);
      background: var(--surface-alt);
    }
    .seg button {
      border: 0;
      padding: 5px 10px;
      font-family: var(--font-ui-mono);
      font-size: 11px;
      cursor: pointer;
      white-space: nowrap;
      border-right: 1px solid var(--border);
    }
    .seg button:last-child { border-right: 0; }
    .seg button[aria-pressed="true"] {
      background: var(--ink);
      color: var(--bg);
    }
    .pill-btn {
      display: inline-flex;
      align-items: center;
      gap: 6px;
      padding: 5px 11px;
      border: 1px solid var(--border-strong);
      font-family: var(--font-ui-mono);
      font-size: 11px;
      cursor: pointer;
      white-space: nowrap;
      transition: background 140ms ease, color 140ms ease;
    }
    .pill-btn:hover { background: var(--surface-alt); }
    .pill-btn[aria-pressed="true"] {
      background: var(--accent);
      border-color: var(--accent);
      color: var(--accent-ink);
    }
    .pill-btn.primary {
      background: var(--ink);
      color: var(--bg);
      border-color: var(--ink);
    }
    body.cobalt-peek .pill-btn.primary {
      background: var(--cobalt);
      border-color: var(--cobalt);
      color: var(--accent-ink);
    }
    .swatch-dot {
      width: 8px;
      height: 8px;
      background: var(--cobalt);
      display: inline-block;
    }
    .pill-btn[aria-pressed="true"] .swatch-dot { background: currentColor; }

    /* Control Deck */
    .deck {
      background: var(--surface);
      border-bottom: 1px solid var(--border);
      padding: 18px 20px;
    }
    .deck-inner { max-width: 1380px; margin: 0 auto; display: flex; flex-direction: column; gap: 14px; }
    .deck-head {
      display: flex;
      align-items: flex-end;
      justify-content: space-between;
      gap: 16px;
      flex-wrap: wrap;
    }
    .deck-title-wrap h1 {
      margin: 0;
      font-family: var(--font-wordmark);
      font-size: 20px;
      font-weight: 700;
      letter-spacing: -0.025em;
    }
    .deck-title-wrap p {
      margin: 3px 0 0;
      font-size: 13px;
      color: var(--muted);
    }
    .budget-strip {
      display: inline-flex;
      align-items: center;
      gap: 10px;
      padding: 6px 12px;
      border: 1px solid var(--border);
      background: var(--surface-alt);
      font-family: var(--font-ui-mono);
      font-size: 11px;
    }
    .budget-ok { color: var(--accent); font-weight: 500; }

    .preset-row {
      display: grid;
      grid-template-columns: repeat(6, minmax(0, 1fr));
      border-top: 1px solid var(--border);
      border-left: 1px solid var(--border);
    }
    .preset-btn {
      text-align: left;
      border: 0;
      border-right: 1px solid var(--border);
      border-bottom: 1px solid var(--border);
      padding: 10px 12px;
      cursor: pointer;
      display: flex;
      flex-direction: column;
      gap: 3px;
      background: var(--surface);
      transition: background 120ms ease;
    }
    .preset-btn:hover { background: var(--surface-alt); }
    .preset-btn[aria-pressed="true"] {
      background: var(--ink);
      color: var(--bg);
    }
    body.cobalt-peek .preset-btn[aria-pressed="true"] {
      box-shadow: inset 0 3px 0 var(--cobalt);
    }
    .preset-badge {
      font-family: var(--font-ui-mono);
      font-size: 9.5px;
      letter-spacing: 0.06em;
      opacity: 0.72;
      text-transform: uppercase;
    }
    .preset-name { font-size: 12.5px; font-weight: 600; line-height: 1.25; }
    .preset-meta { font-family: var(--font-ui-mono); font-size: 9.5px; opacity: 0.78; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }

    .slot-controls {
      display: grid;
      grid-template-columns: 1.25fr 0.75fr 1.15fr 1fr 1.05fr 0.9fr;
      gap: 10px;
      align-items: end;
    }
    .slot { display: flex; flex-direction: column; gap: 4px; }
    .slot label {
      font-family: var(--font-ui-mono);
      font-size: 10px;
      text-transform: uppercase;
      letter-spacing: 0.06em;
      color: var(--muted);
    }
    .slot select {
      border: 1px solid var(--border-strong);
      background: var(--bg);
      padding: 6px 8px;
      font-size: 12.5px;
      cursor: pointer;
      height: 34px;
    }
    .slot-note {
      font-family: var(--font-ui-mono);
      font-size: 11px;
      color: var(--muted);
      padding: 8px 12px;
      background: var(--surface-alt);
      border-left: 3px solid var(--accent);
    }

    /* Main editorial canvas */
    main { max-width: 1380px; margin: 0 auto; border-left: 1px solid var(--border); border-right: 1px solid var(--border); }
    .lab-section { padding: 36px 28px; border-bottom: 1px solid var(--border); }
    .lab-section:last-child { border-bottom: 0; }

    .sec-head {
      display: flex;
      justify-content: space-between;
      align-items: flex-end;
      gap: 20px;
      margin-bottom: 24px;
      flex-wrap: wrap;
    }
    .sec-kicker {
      font-family: var(--font-ui-mono);
      font-size: 11px;
      text-transform: uppercase;
      letter-spacing: 0.07em;
      color: var(--muted);
      margin-bottom: 6px;
    }
    .sec-kicker .idx { color: var(--accent); font-weight: 500; }
    .sec-title {
      margin: 0;
      font-family: var(--font-ui-display);
      font-weight: var(--display-weight);
      font-size: clamp(1.35rem, 2.2vw, 1.9rem);
      letter-spacing: var(--display-track-h2);
      line-height: 1.08;
    }
    .sec-desc {
      margin: 0;
      max-width: 48ch;
      font-size: 13px;
      color: var(--muted);
    }

    /* 01 LIVE HERO PREVIEW */
    .hero-frame {
      border: 1px solid var(--border);
      background: var(--surface);
      position: relative;
      overflow: hidden;
    }
    .hero-frame-nav {
      display: flex;
      align-items: center;
      justify-content: space-between;
      padding: 0 22px;
      height: 49px; /* measured nualt desktop header height */
      border-bottom: 1px solid var(--border);
      background: var(--surface);
      position: relative;
      z-index: 2;
      font-size: var(--text-control);
    }
    .hero-frame-links { display: flex; gap: 20px; color: var(--muted); }
    .hero-frame-links span.active { color: var(--ink); font-weight: 500; }
    .hero-stage {
      position: relative;
      padding: clamp(36px, 5vw, 68px) clamp(24px, 4vw, 56px);
      display: grid;
      grid-template-columns: minmax(0, 1.35fr) minmax(260px, 0.65fr);
      gap: 32px;
      align-items: end;
      overflow: hidden;
    }
    .hero-motif {
      position: absolute;
      right: -6%;
      top: -10%;
      width: 68%;
      height: 120%;
      color: var(--accent);
      opacity: var(--motif-opacity);
      pointer-events: none;
    }
    .hero-copy { position: relative; z-index: 2; }
    .hero-eyebrow {
      font-family: var(--font-ui-mono);
      font-size: 11px;
      letter-spacing: 0.06em;
      text-transform: uppercase;
      color: var(--muted);
      margin-bottom: 14px;
      display: flex;
      align-items: center;
      gap: 10px;
    }
    .hero-eyebrow .px-tag {
      font-family: var(--font-ui-pixel);
      font-size: 14px;
      letter-spacing: 0;
      color: var(--accent);
      line-height: 1;
    }
    .hero-h1 {
      margin: 0;
      font-family: var(--font-ui-display);
      font-weight: var(--display-weight);
      font-size: clamp(2.15rem, 4.4vw, var(--text-display));
      line-height: 1.03;
      letter-spacing: var(--display-track-h1);
      max-width: 16ch;
    }
    html[data-scale="mobile"] .hero-h1 { font-size: clamp(1.9rem, 3.2vw, 2.5rem); }
    html[data-scale="short"] .hero-h1 { font-size: clamp(2rem, 3.6vw, 3.1rem); }
    .hero-sub {
      margin: 18px 0 26px;
      font-size: var(--text-subhead);
      line-height: 1.55;
      color: var(--muted);
      max-width: 52ch;
    }
    .hero-actions { display: flex; gap: 10px; flex-wrap: wrap; align-items: center; }
    .cta-btn {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      height: 40px;
      padding: 0 18px;
      font-size: var(--text-control);
      font-weight: 500;
      border: 1px solid var(--ink);
      cursor: pointer;
    }
    html[data-scale="mobile"] .cta-btn { height: 48px; padding: 0 22px; }
    .cta-btn.solid { background: var(--ink); color: var(--bg); }
    body.cobalt-peek .cta-btn.solid { background: var(--cobalt); border-color: var(--cobalt); color: var(--accent-ink); }
    .cta-btn.ghost { background: transparent; color: var(--ink); border-color: var(--border-strong); }

    .hero-stats {
      position: relative;
      z-index: 2;
      border: 1px solid var(--border);
      background: var(--bg);
      padding: 16px 18px;
      display: grid;
      grid-template-columns: 1fr 1fr;
      gap: 14px;
    }
    .stat-num {
      font-family: var(--font-ui-pixel);
      font-size: 26px;
      line-height: 1;
      color: var(--accent);
    }
    .stat-num.sans-fallback { font-family: var(--font-ui-mono); font-size: 22px; font-variant-numeric: tabular-nums; }
    .stat-label { font-family: var(--font-ui-mono); font-size: 10.5px; color: var(--muted); margin-top: 4px; }

    /* Dual polarity mini strip */
    .polarity-strip {
      display: grid;
      grid-template-columns: 1fr 1fr;
      border-top: 1px solid var(--border);
    }
    .pol-card {
      padding: 22px 24px;
      display: flex;
      flex-direction: column;
      gap: 8px;
    }
    .pol-card.light { background: #f4f2e8; color: #11151b; border-right: 1px solid var(--border); }
    .pol-card.dark { background: #0b0e14; color: #f4f2e8; }
    .pol-meta { font-family: var(--font-ui-mono); font-size: 10px; letter-spacing: 0.06em; text-transform: uppercase; opacity: 0.72; }
    .pol-h {
      font-family: var(--font-ui-display);
      font-weight: var(--display-weight);
      font-size: clamp(1.3rem, 2.2vw, 1.75rem);
      letter-spacing: var(--display-track-h2);
      line-height: 1.08;
      margin: 0;
    }
    .pol-p { margin: 0; font-size: var(--text-body); line-height: 1.5; max-width: 48ch; }
    .pol-card.light .pol-p { color: #505863; }
    .pol-card.dark .pol-p { color: #98a3b3; }
    .pol-code { font-family: var(--font-ui-mono); font-size: 12px; }
    .pol-card.light .pol-code { color: #0755b5; }
    .pol-card.dark .pol-code { color: #559bff; }

    /* 02 ARCHITECTURAL FEATURE GRID */
    .feat-grid {
      display: grid;
      grid-template-columns: repeat(4, minmax(0, 1fr));
      border-top: 1px solid var(--border);
      border-left: 1px solid var(--border);
      background: var(--surface);
    }
    .feat-cell {
      border-right: 1px solid var(--border);
      border-bottom: 1px solid var(--border);
      padding: 20px;
      display: flex;
      flex-direction: column;
      gap: 10px;
    }
    .feat-idx {
      font-family: var(--font-ui-pixel);
      font-size: 20px;
      line-height: 1;
      color: var(--accent);
    }
    .feat-idx.mono-num { font-family: var(--font-ui-mono); font-size: 13px; }
    .feat-h {
      margin: 0;
      font-family: var(--font-ui-display);
      font-weight: var(--display-weight);
      font-size: var(--text-h3);
      letter-spacing: -0.02em;
      line-height: 1.2;
    }
    .feat-p { margin: 0; font-size: var(--text-body); color: var(--muted); line-height: 1.55; }
    .feat-foot {
      margin-top: auto;
      padding-top: 8px;
      font-family: var(--font-ui-mono);
      font-size: 11px;
      color: var(--muted);
    }

    /* 03 NUALT-STYLE DOTTED FAQ ACCORDION */
    .faq-list { border-top: 1px solid var(--border-strong); }
    .faq-item {
      border-bottom: 0;
      background-image: radial-gradient(circle, var(--border-strong) 1.1px, transparent 1.3px);
      background-size: 7px 2px;
      background-repeat: repeat-x;
      background-position: bottom;
    }
    .faq-item summary {
      list-style: none;
      display: grid;
      grid-template-columns: 78px minmax(0, 1fr) 24px;
      align-items: center;
      gap: 18px;
      padding: 20px 6px;
      cursor: pointer;
    }
    .faq-item summary::-webkit-details-marker { display: none; }
    .faq-num {
      font-family: var(--font-ui-pixel);
      font-size: var(--pixel-num-size);
      line-height: 0.95;
      color: var(--accent);
      font-variant-numeric: tabular-nums;
    }
    .faq-num.mono-num {
      font-family: var(--font-ui-mono);
      font-size: clamp(1.35rem, 2.2vw, 1.9rem);
      font-weight: 500;
    }
    .faq-q {
      font-family: var(--font-ui-display);
      font-weight: var(--display-weight);
      font-size: clamp(1.1rem, 1.75vw, 1.4rem);
      letter-spacing: -0.022em;
      line-height: 1.22;
    }
    .faq-plus {
      width: 14px;
      height: 14px;
      color: var(--ink);
      transition: transform 180ms ease;
    }
    .faq-item[open] .faq-plus { transform: rotate(45deg); color: var(--accent); }
    .faq-a {
      padding: 0 36px 22px 102px;
      max-width: 72ch;
      font-size: var(--text-body);
      line-height: 1.6;
      color: var(--muted);
    }
    body.cobalt-peek html[data-mode="light"] .faq-a,
    html[data-mode="light"] body.cobalt-peek .faq-a { color: #326daa; }
    .faq-a code {
      font-family: var(--font-ui-mono);
      font-size: 0.9em;
      background: var(--surface-alt);
      padding: 1px 5px;
      border: 1px solid var(--border);
      color: var(--ink);
    }

    /* 04 /DOCS PROSE + AA-PASSING CLI WINDOW */
    .docs-split {
      display: grid;
      grid-template-columns: minmax(0, 1.08fr) minmax(0, 0.92fr);
      gap: 28px;
      align-items: start;
    }
    .docs-article {
      background: var(--surface);
      border: 1px solid var(--border);
      padding: 28px 30px;
    }
    .docs-crumb {
      font-family: var(--font-ui-mono);
      font-size: 11px;
      color: var(--muted);
      margin-bottom: 14px;
    }
    .docs-crumb span { color: var(--accent); }
    .docs-article h2 {
      margin: 0 0 12px;
      font-family: var(--font-ui-display);
      font-weight: var(--display-weight);
      font-size: var(--text-h2);
      letter-spacing: var(--display-track-h2);
      line-height: 1.08;
    }
    .docs-article h3 {
      margin: 22px 0 8px;
      font-family: var(--font-ui-display);
      font-weight: var(--display-weight);
      font-size: var(--text-h3);
      letter-spacing: -0.02em;
      line-height: 1.25;
    }
    .docs-article p {
      margin: 0 0 12px;
      font-size: var(--text-body);
      line-height: 1.62;
      max-width: 65ch;
      color: var(--ink);
    }
    .docs-article p.muted-note { color: var(--muted); font-size: calc(var(--text-body) * 0.92); }
    .docs-article code {
      font-family: var(--font-ui-mono);
      font-size: 0.88em;
      background: var(--surface-alt);
      padding: 1px 5px;
      border: 1px solid var(--border);
    }

    /* Browser / Terminal frame echoing nualt's rounded-2xl + hatched shadow */
    .term-wrap { position: relative; padding: 0 12px 12px 0; }
    .term-hatch {
      position: absolute;
      inset: 12px 0 0 12px;
      background: repeating-linear-gradient(
        135deg,
        var(--border-strong) 0 1px,
        transparent 1px 9px
      );
      border: 1px solid var(--border);
    }
    .term-win {
      position: relative;
      z-index: 1;
      border-radius: 16px;
      border: 1px solid var(--ink);
      background: var(--syn-bg);
      overflow: hidden;
    }
    .term-bar {
      display: flex;
      align-items: center;
      justify-content: space-between;
      padding: 10px 16px;
      border-bottom: 1px solid var(--border);
      background: var(--surface);
    }
    .term-dots { display: flex; gap: 6px; }
    .term-dot {
      width: 10px;
      height: 10px;
      border-radius: 999px;
      border: 1px solid var(--ink);
      background: repeating-linear-gradient(135deg, var(--ink) 0 1px, transparent 1px 3px);
    }
    .term-title { font-family: var(--font-ui-mono); font-size: 11px; color: var(--muted); }
    .term-pre {
      margin: 0;
      padding: 18px 20px;
      font-family: var(--font-ui-mono);
      font-size: 12.5px;
      line-height: 1.65;
      overflow-x: auto;
      color: var(--syn-plain);
    }
    .syn-c { color: var(--syn-comment); }
    .syn-cmd { color: var(--syn-cmd); font-weight: 500; }
    .syn-f { color: var(--syn-flag); }
    .syn-s { color: var(--syn-str); }
    .syn-n { color: var(--syn-num); }
    .syn-k { color: var(--syn-key); }

    .syn-audit {
      margin-top: 22px;
      width: 100%;
      border-collapse: collapse;
      font-family: var(--font-ui-mono);
      font-size: 11px;
      background: var(--surface);
      border: 1px solid var(--border);
    }
    .syn-audit th, .syn-audit td {
      padding: 7px 10px;
      border-bottom: 1px solid var(--border);
      text-align: left;
    }
    .syn-audit th { color: var(--muted); font-weight: 500; background: var(--surface-alt); }
    .syn-chip { padding: 2px 6px; border: 1px solid rgba(128,128,128,0.28); font-weight: 500; }
    .ratio-tag { color: var(--muted); margin-left: 4px; }

    /* 05 SIDE-BY-SIDE DISPLAY & MONO COMPARISON */
    .cmp-grid {
      display: grid;
      grid-template-columns: repeat(3, minmax(0, 1fr));
      border-top: 1px solid var(--border);
      border-left: 1px solid var(--border);
      background: var(--surface);
    }
    .cmp-card {
      border-right: 1px solid var(--border);
      border-bottom: 1px solid var(--border);
      padding: 18px 20px;
      display: flex;
      flex-direction: column;
      gap: 10px;
      text-align: left;
      cursor: pointer;
    }
    .cmp-card:hover { background: var(--surface-alt); }
    .cmp-card.is-active {
      box-shadow: inset 0 3px 0 var(--accent);
      background: var(--surface-alt);
    }
    .cmp-head { display: flex; justify-content: space-between; align-items: baseline; gap: 8px; }
    .cmp-head strong { font-family: var(--font-ui-mono); font-size: 11.5px; }
    .cmp-head span { font-family: var(--font-ui-mono); font-size: 9.5px; color: var(--accent); text-transform: uppercase; letter-spacing: 0.05em; }
    .cmp-sample {
      font-size: clamp(1.3rem, 2vw, 1.65rem);
      line-height: 1.08;
      margin: 0;
    }
    .cmp-note { margin: 0; font-size: 12px; color: var(--muted); line-height: 1.48; }

    .mono-cmp {
      margin-top: 20px;
      display: grid;
      grid-template-columns: 1fr 1fr;
      border-top: 1px solid var(--border);
      border-left: 1px solid var(--border);
      background: var(--surface);
    }
    .mono-card {
      border-right: 1px solid var(--border);
      border-bottom: 1px solid var(--border);
      padding: 18px 20px;
      cursor: pointer;
      text-align: left;
    }
    .mono-card:hover { background: var(--surface-alt); }
    .mono-card.is-active { box-shadow: inset 0 3px 0 var(--accent); background: var(--surface-alt); }
    .mono-card pre {
      margin: 10px 0 8px;
      padding: 12px 14px;
      background: var(--syn-bg);
      border: 1px solid var(--border);
      font-size: 12.5px;
      line-height: 1.6;
      overflow-x: auto;
    }

    /* Scale ladder */
    .scale-table {
      width: 100%;
      border-collapse: collapse;
      border: 1px solid var(--border);
      background: var(--surface);
      font-size: 12.5px;
    }
    .scale-table th, .scale-table td {
      padding: 10px 14px;
      border-bottom: 1px solid var(--border);
      text-align: left;
      vertical-align: middle;
    }
    .scale-table th {
      font-family: var(--font-ui-mono);
      font-size: 10.5px;
      text-transform: uppercase;
      letter-spacing: 0.05em;
      color: var(--muted);
      background: var(--surface-alt);
    }
    .scale-token { font-family: var(--font-ui-mono); font-size: 11px; color: var(--accent); white-space: nowrap; }
    .scale-spec { font-family: var(--font-ui-mono); font-size: 11px; color: var(--muted); white-space: nowrap; }

    /* Modal fallback for copy */
    .modal-backdrop {
      position: fixed;
      inset: 0;
      z-index: 90;
      background: rgba(11, 14, 20, 0.56);
      display: none;
      align-items: center;
      justify-content: center;
      padding: 20px;
    }
    .modal-backdrop.open { display: flex; }
    .modal {
      width: min(560px, 100%);
      background: var(--surface);
      border: 1px solid var(--ink);
      padding: 22px;
      display: flex;
      flex-direction: column;
      gap: 12px;
    }
    .modal h3 { margin: 0; font-family: var(--font-wordmark); font-size: 18px; }
    .modal textarea {
      width: 100%;
      min-height: 156px;
      padding: 10px;
      background: var(--bg);
      color: var(--ink);
      border: 1px solid var(--border-strong);
      font-family: var(--font-ui-mono);
      font-size: 12px;
      resize: vertical;
    }
    .modal-actions { display: flex; justify-content: flex-end; gap: 8px; }

    .toast {
      position: fixed;
      bottom: 20px;
      left: 50%;
      transform: translateX(-50%) translateY(16px);
      background: var(--ink);
      color: var(--bg);
      padding: 8px 16px;
      font-family: var(--font-ui-mono);
      font-size: 12px;
      opacity: 0;
      pointer-events: none;
      transition: opacity 160ms ease, transform 160ms ease;
      z-index: 100;
    }
    .toast.show { opacity: 1; transform: translateX(-50%) translateY(0); }

    @media (max-width: 1120px) {
      .preset-row { grid-template-columns: repeat(3, minmax(0, 1fr)); }
      .slot-controls { grid-template-columns: repeat(3, minmax(0, 1fr)); }
      .feat-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
      .cmp-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
      .docs-split, .hero-stage { grid-template-columns: 1fr; }
    }
    @media (max-width: 720px) {
      .preset-row, .slot-controls { grid-template-columns: repeat(2, minmax(0, 1fr)); }
      .polarity-strip, .mono-cmp, .feat-grid, .cmp-grid { grid-template-columns: 1fr; }
      .pol-card.light { border-right: 0; border-bottom: 1px solid var(--border); }
      .faq-item summary { grid-template-columns: 56px minmax(0, 1fr) 20px; gap: 12px; }
      .faq-a { padding: 0 12px 20px 68px; }
      .lab-section { padding: 26px 16px; }
    }
  </style>
</head>
<body class="cobalt-peek">
  <header class="topbar">
    <a class="top-brand" href="#top" aria-label="Lomus Typography Lab top">
      <svg viewBox="0 0 100 100" fill="currentColor" aria-hidden="true">__MARK_1A__</svg>
      <span class="top-word">Lomus</span>
      <span class="top-divider" aria-hidden="true"></span>
      <span class="top-meta">UI TYPOGRAPHY LAB · #151/#152</span>
    </a>
    <div class="top-controls">
      <div class="seg" role="group" aria-label="Page polarity">
        <button type="button" data-mode="light" aria-pressed="true">Mono Light</button>
        <button type="button" data-mode="dark" aria-pressed="false">Mono Dark</button>
      </div>
      <div class="seg" role="group" aria-label="Type scale preset">
        <button type="button" data-scale="desktop" aria-pressed="true">1.33 Desk</button>
        <button type="button" data-scale="short" aria-pressed="false">Short 14px</button>
        <button type="button" data-scale="mobile" aria-pressed="false">1.25 Mob</button>
      </div>
      <button type="button" class="pill-btn" id="cobalt-toggle" aria-pressed="true">
        <span class="swatch-dot" aria-hidden="true"></span>Cobalt Peek
      </button>
      <button type="button" class="pill-btn primary" id="copy-pick">Copy Pick</button>
      <a class="pill-btn" href="brand-board.html">Brand Board</a>
      <a class="pill-btn" href="wordmark-lab.html">Wordmark Lab</a>
    </div>
  </header>

  <section class="deck" id="top" aria-label="Typography stack selector">
    <div class="deck-inner">
      <div class="deck-head">
        <div class="deck-title-wrap">
          <h1>Pick Lomus's UI Typography System</h1>
          <p>100% <strong>SIL OFL-1.1</strong> replacements for commercial <code>Yellix</code> — paired live with your locked <strong>1A (Pinch L)</strong>, <strong>Funnel Display 700</strong> wordmark, and <strong>Tri-Device Conduit</strong>.</p>
        </div>
        <div class="budget-strip" id="budget-strip">
          <span>Font budget: <strong id="budget-count">4</strong></span>
          <span class="budget-ok" id="budget-mono">1 mono only ✓</span>
          <span id="font-loaded">loading…</span>
        </div>
      </div>

      <div class="preset-row" id="preset-row" role="group" aria-label="Curated typography presets"></div>

      <div class="slot-controls">
        <div class="slot">
          <label for="sel-display">Display / Headings (Replaces Yellix)</label>
          <select id="sel-display"></select>
        </div>
        <div class="slot">
          <label for="sel-dw">Display Weight</label>
          <select id="sel-dw">
            <option value="400">400 Regular (nualt)</option>
            <option value="500" selected>500 Medium</option>
            <option value="600">600 SemiBold</option>
            <option value="700">700 Bold</option>
          </select>
        </div>
        <div class="slot">
          <label for="sel-body">Body / UI / Docs Prose</label>
          <select id="sel-body"></select>
        </div>
        <div class="slot">
          <label for="sel-mono">Monospace (Strictly 1)</label>
          <select id="sel-mono"></select>
        </div>
        <div class="slot">
          <label for="sel-pixel">Pixel Numerals / Accents</label>
          <select id="sel-pixel"></select>
        </div>
        <div class="slot">
          <label for="btn-open-summary">Share Selection</label>
          <button type="button" class="pill-btn" id="btn-open-summary" style="height:34px;justify-content:center;">View Summary</button>
        </div>
      </div>

      <div class="slot-note" id="combo-note"></div>
    </div>
  </section>

  <main>
    <!-- 01 HERO & DUAL POLARITY -->
    <section class="lab-section" aria-labelledby="sec1-title">
      <div class="sec-head">
        <div>
          <div class="sec-kicker"><span class="idx">01</span> / Website Hero &amp; Dual Polarity</div>
          <h2 class="sec-title" id="sec1-title">Above-the-Fold Rhythm (49px Header · 1.33 Scale)</h2>
        </div>
        <p class="sec-desc">Locked navbar wordmark stays <strong>Funnel Display 700 (-0.036em)</strong> while page headings, body, mono, and pixel accents switch live.</p>
      </div>

      <div class="hero-frame">
        <div class="hero-frame-nav">
          <div class="top-brand">
            <svg viewBox="0 0 100 100" fill="currentColor" style="width:20px;height:20px;color:var(--accent);" aria-hidden="true">__MARK_1A__</svg>
            <span class="wm" style="font-size:18px;">Lomus</span>
          </div>
          <div class="hero-frame-links">
            <span class="active">Overview</span>
            <span>Architecture</span>
            <span>Docs</span>
            <span>GitHub</span>
          </div>
        </div>

        <div class="hero-stage">
          <svg class="hero-motif" viewBox="0 0 600 320" preserveAspectRatio="xMaxYMid slice" aria-hidden="true">__MOTIF_CONDUIT__</svg>
          <div class="hero-copy">
            <div class="hero-eyebrow">
              <span class="px-tag" id="hero-px-tag">01</span>
              <span>LOCAL-FIRST · OPEN SOURCE · FLAC / MP3 / OPUS</span>
            </div>
            <h3 class="hero-h1">Your music, <span style="white-space:nowrap;">bit-exact</span> across every device.</h3>
            <p class="hero-sub">Keep one flat folder of <strong>Playlists</strong> inside your <strong>Library Root</strong>. Lomus hashes every audio stream, merges your <strong>Catalog</strong> with explicit <strong>Tombstones</strong>, and completes a <strong>Sync Session</strong> across Linux, Windows, and Android without touching cloud lock-in.</p>
            <div class="hero-actions">
              <button type="button" class="cta-btn solid">Install Lomus</button>
              <button type="button" class="cta-btn ghost">Read the Docs</button>
            </div>
          </div>

          <div class="hero-stats">
            <div>
              <div class="stat-num" id="stat-1">03</div>
              <div class="stat-label">Synced Devices</div>
            </div>
            <div>
              <div class="stat-num" id="stat-2">00</div>
              <div class="stat-label">Audio Re-encodes</div>
            </div>
            <div>
              <div class="stat-num" id="stat-3">01</div>
              <div class="stat-label">Flat Library Root</div>
            </div>
            <div>
              <div class="stat-num" id="stat-4">64</div>
              <div class="stat-label">Bit Stream Hash</div>
            </div>
          </div>
        </div>

        <div class="polarity-strip">
          <div class="pol-card light">
            <div class="pol-meta">Mono Light · #f4f2e8 · Cobalt #0755b5</div>
            <h4 class="pol-h">One Catalog, zero hidden playlists.</h4>
            <p class="pol-p">Rename a Track or trim a Playlist Membership offline — your next Sync Session replays the exact intent cleanly.</p>
            <div class="pol-code">$ lomus sync --device laptop --dry-run</div>
          </div>
          <div class="pol-card dark">
            <div class="pol-meta">Mono Dark · #0b0e14 · Cobalt #559bff</div>
            <h4 class="pol-h">One Catalog, zero hidden playlists.</h4>
            <p class="pol-p">Rename a Track or trim a Playlist Membership offline — your next Sync Session replays the exact intent cleanly.</p>
            <div class="pol-code">$ lomus sync --device phone --lan-only</div>
          </div>
        </div>
      </div>
    </section>

    <!-- 02 FEATURE GRID -->
    <section class="lab-section" aria-labelledby="sec2-title">
      <div class="sec-head">
        <div>
          <div class="sec-kicker"><span class="idx">02</span> / 1px Architectural Grid</div>
          <h2 class="sec-title" id="sec2-title">Card Headings &amp; Domain Glossary Prose</h2>
        </div>
        <p class="sec-desc">Tests heading-to-body weight contrast and readability at dense 4-column card width.</p>
      </div>

      <div class="feat-grid">
        <article class="feat-cell">
          <div class="feat-idx" data-px-num>01</div>
          <h3 class="feat-h">Stream Identity</h3>
          <p class="feat-p">Every <strong>Track</strong> is identified by its raw audio stream hash, so ID3 tag edits never trigger duplicate downloads.</p>
          <div class="feat-foot">BLAKE3 · AUDIO ONLY</div>
        </article>
        <article class="feat-cell">
          <div class="feat-idx" data-px-num>02</div>
          <h3 class="feat-h">Flat Playlists</h3>
          <p class="feat-p">Each <strong>Playlist</strong> maps directly to a plain directory inside your <strong>Library Root</strong>. No fragile <code>.m3u8</code> files.</p>
          <div class="feat-foot">POSIX &amp; NTFS SAFE</div>
        </article>
        <article class="feat-cell">
          <div class="feat-idx" data-px-num>03</div>
          <h3 class="feat-h">Safe Tombstones</h3>
          <p class="feat-p">Offline deletes record an explicit <strong>Tombstone</strong> inside the <strong>Catalog</strong>, preventing zombie tracks from resurfacing.</p>
          <div class="feat-foot">HYBRID LWW · AUDITABLE</div>
        </article>
        <article class="feat-cell">
          <div class="feat-idx" data-px-num>04</div>
          <h3 class="feat-h">Sync Conflict Queue</h3>
          <p class="feat-p">When two <strong>Devices</strong> diverge on a <strong>Playlist Membership</strong>, Lomus surfaces a reviewable <strong>Sync Conflict</strong>.</p>
          <div class="feat-foot">ZERO SILENT LOSS</div>
        </article>
      </div>
    </section>

    <!-- 03 NUALT-STYLE DOTTED FAQ -->
    <section class="lab-section" aria-labelledby="sec3-title">
      <div class="sec-head">
        <div>
          <div class="sec-kicker"><span class="idx">03</span> / Dotted FAQ Accordion (Nualt Pattern)</div>
          <h2 class="sec-title" id="sec3-title">Oversized Pixel Numerals &amp; Native &lt;details&gt;</h2>
        </div>
        <p class="sec-desc">Directly mirrors <code>nualt.fr/en</code>'s native <code>&lt;details name&gt;</code> FAQ with radial dotted rules and oversized numerals.</p>
      </div>

      <div class="faq-list">
        <details class="faq-item" name="lab-faq" open>
          <summary>
            <span class="faq-num" data-px-num>01</span>
            <span class="faq-q">Why flat Playlist folders instead of database-only playlists?</span>
            <svg class="faq-plus" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.6" shape-rendering="crispEdges" aria-hidden="true"><line x1="6" y1="0" x2="6" y2="12"/><line x1="0" y1="6" x2="12" y2="6"/></svg>
          </summary>
          <div class="faq-a">
            Any music player — VLC, mpv, Poweramp, or your car stereo — can read plain directories inside your <code>Library Root</code>. Lomus keeps your filesystem authoritative while syncing the underlying <code>Catalog</code> across every registered <code>Device</code>.
          </div>
        </details>
        <details class="faq-item" name="lab-faq">
          <summary>
            <span class="faq-num" data-px-num>02</span>
            <span class="faq-q">What happens if I remove a Track on Linux while my phone is offline?</span>
            <svg class="faq-plus" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.6" shape-rendering="crispEdges" aria-hidden="true"><line x1="6" y1="0" x2="6" y2="12"/><line x1="0" y1="6" x2="12" y2="6"/></svg>
          </summary>
          <div class="faq-a">
            Removing a <code>Track</code> records a timestamped <code>Tombstone</code>. When Android reconnects during its next <code>Sync Session</code>, the phone honors the deletion instead of re-uploading the old file.
          </div>
        </details>
        <details class="faq-item" name="lab-faq">
          <summary>
            <span class="faq-num" data-px-num>03</span>
            <span class="faq-q">Do we need to ship both IBM Plex Mono and Geist Mono?</span>
            <svg class="faq-plus" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.6" shape-rendering="crispEdges" aria-hidden="true"><line x1="6" y1="0" x2="6" y2="12"/><line x1="0" y1="6" x2="12" y2="6"/></svg>
          </summary>
          <div class="faq-a">
            No. Research on <code>nualt.fr/en</code> flagged preloading both monospace families (6 total <code>.woff2</code> preloads) as redundant font bloat. Lomus picks strictly one monospace family for CLI flags, hashes, metadata, and code blocks.
          </div>
        </details>
      </div>
    </section>

    <!-- 04 /DOCS PROSE + AA-PASSING TERMINAL -->
    <section class="lab-section" aria-labelledby="sec4-title">
      <div class="sec-head">
        <div>
          <div class="sec-kicker"><span class="idx">04</span> / Long-Form /docs &amp; AA-Passing Code Frame</div>
          <h2 class="sec-title" id="sec4-title">Reading Comfort &amp; Calibrated Syntax Contrast</h2>
        </div>
        <p class="sec-desc">Replaces <code>nualt</code>'s failing cream syntax colors (<code>#e36209</code> 3.07:1, <code>#d73a49</code> 4.03:1) with verified &gt;= 4.5:1 tokens in both modes.</p>
      </div>

      <div class="docs-split">
        <article class="docs-article">
          <div class="docs-crumb">docs / architecture / <span>sync-session</span></div>
          <h2>How a Sync Session stays deterministic</h2>
          <p>A <strong>Sync Session</strong> runs against your local SQLite store before touching remote storage. Lomus scans modified files inside your <strong>Library Root</strong>, verifies the audio stream hash of each <strong>Track</strong>, and builds a signed delta against the last known <strong>Catalog</strong> cursor.</p>
          <h3>Handling divergent Devices gracefully</h3>
          <p>If your Windows laptop edits metadata while your Linux desktop removes a <strong>Playlist Membership</strong>, Lomus does not silently overwrite either side. Instead, the conflicting record is quarantined as a <strong>Sync Conflict</strong> you can resolve explicitly in the TUI or Android app.</p>
          <p class="muted-note">Measured body rhythm: desktop <code>15px</code> (<code>0.9375rem</code>), line-height <code>1.62</code>, max measure <code>65ch</code>. Switch the topbar scale toggle to check <code>Short 14px</code> and <code>1.25 Mob</code>.</p>
        </article>

        <div>
          <div class="term-wrap">
            <div class="term-hatch" aria-hidden="true"></div>
            <div class="term-win">
              <div class="term-bar">
                <div class="term-dots" aria-hidden="true">
                  <span class="term-dot"></span>
                  <span class="term-dot"></span>
                  <span class="term-dot"></span>
                </div>
                <div class="term-title">lomus-cli · Sync Session output</div>
              </div>
              <pre class="term-pre"><span class="syn-c"># Initialize a Device &amp; inspect pending Catalog delta</span>
<span class="syn-cmd">$ lomus</span> sync <span class="syn-f">--library</span> <span class="syn-s">~/Music</span> <span class="syn-f">--lan-first</span>

<span class="syn-k">device</span>     <span class="syn-s">"linux-desktop"</span>
<span class="syn-k">root</span>       <span class="syn-s">"/home/owaiss/Music"</span>
<span class="syn-k">tracks</span>     <span class="syn-n">1,842</span> scanned  ·  <span class="syn-n">0</span> re-encoded
<span class="syn-k">playlists</span>  <span class="syn-n">14</span> synced     ·  <span class="syn-n">2</span> tombstones applied
<span class="syn-k">conflicts</span>  <span class="syn-n">0</span> pending
<span class="syn-k">transport</span>  <span class="syn-cmd">lan-p2p</span> (<span class="syn-n">41.8</span> MB/s) → <span class="syn-s">catalog@r2</span>

<span class="syn-c">✓ Sync Session complete in 1.4s (bit-exact)</span></pre>
            </div>
          </div>

          <table class="syn-audit" aria-label="WCAG AA syntax token audit">
            <thead>
              <tr><th>Syntax Role</th><th>Light (#ece9dc)</th><th>Dark (#181f2d)</th></tr>
            </thead>
            <tbody>
              __SYNTAX_ROWS__
            </tbody>
          </table>
        </div>
      </div>
    </section>

    <!-- 05 SIDE-BY-SIDE DISPLAY & MONO COMPARISON -->
    <section class="lab-section" aria-labelledby="sec5-title">
      <div class="sec-head">
        <div>
          <div class="sec-kicker"><span class="idx">05</span> / Head-to-Head Matrix</div>
          <h2 class="sec-title" id="sec5-title">Compare All 6 Display Faces &amp; Both Monos</h2>
        </div>
        <p class="sec-desc">Click any card below to load it immediately across the entire preview above.</p>
      </div>

      <div class="cmp-grid" id="display-matrix"></div>
      <div class="mono-cmp" id="mono-matrix"></div>
    </section>

    <!-- 06 MEASURED TYPE SCALE LADDER -->
    <section class="lab-section" aria-labelledby="sec6-title">
      <div class="sec-head">
        <div>
          <div class="sec-kicker"><span class="idx">06</span> / Measured Modular Scale (--type-ratio)</div>
          <h2 class="sec-title" id="sec6-title">Live Computed Scale Ladder</h2>
        </div>
        <p class="sec-desc">Built from <code>nualt.fr/en</code>'s exact modular ratio tokens: <code>1.33</code> desktop/tablet, <code>1.25</code> mobile, <code>14px</code> short laptop body.</p>
      </div>

      <table class="scale-table" id="scale-table">
        <thead>
          <tr><th>Token</th><th>Formula / Role</th><th>Live Size</th><th>Specimen</th></tr>
        </thead>
        <tbody id="scale-tbody"></tbody>
      </table>
    </section>
  </main>

  <div class="modal-backdrop" id="summary-modal" role="dialog" aria-modal="true" aria-labelledby="modal-title">
    <div class="modal">
      <h3 id="modal-title">Copy Your UI Typography Pick</h3>
      <textarea id="summary-text" readonly></textarea>
      <div class="modal-actions">
        <button type="button" class="pill-btn" id="modal-copy">Copy Text</button>
        <button type="button" class="pill-btn primary" id="modal-close">Close</button>
      </div>
    </div>
  </div>

  <div class="toast" id="toast" role="status" aria-live="polite"></div>

  <script>
    const DISPLAY_FONTS = __DISPLAY_JSON__;
    const BODY_FONTS = __BODY_JSON__;
    const MONO_FONTS = __MONO_JSON__;
    const PIXEL_FONTS = __PIXEL_JSON__;
    const PRESETS = __PRESETS_JSON__;

    const byId = (arr, id) => arr.find((x) => x.id === id) || arr[0];

    const params = new URLSearchParams(location.search);
    const state = {
      preset: params.get("preset") || "a",
      display: params.get("display") || "funnel-display",
      dw: Number(params.get("dw")) || 500,
      body: params.get("body") || "funnel-sans",
      mono: params.get("mono") || "geist-mono",
      pixel: params.get("pixel") || "geist-pixel",
      mode: params.get("mode") === "dark" ? "dark" : "light",
      cobaltPeek: params.get("cobalt") !== "0",
      scale: ["desktop", "short", "mobile"].includes(params.get("scale")) ? params.get("scale") : "desktop",
    };

    if (params.has("preset") && !params.has("display")) {
      const p = byId(PRESETS, state.preset);
      state.display = p.display;
      state.dw = p.dw;
      state.body = p.body;
      state.mono = p.mono;
      state.pixel = p.pixel;
    }

    function syncUrl() {
      try {
        const u = new URL(location.href);
        u.searchParams.set("preset", state.preset || "custom");
        u.searchParams.set("display", state.display);
        u.searchParams.set("dw", String(state.dw));
        u.searchParams.set("body", state.body);
        u.searchParams.set("mono", state.mono);
        u.searchParams.set("pixel", state.pixel);
        u.searchParams.set("mode", state.mode);
        u.searchParams.set("cobalt", state.cobaltPeek ? "1" : "0");
        u.searchParams.set("scale", state.scale);
        history.replaceState(null, "", u);
      } catch (_err) {
        // file:// or restricted contexts
      }
    }

    function detectPreset() {
      const match = PRESETS.find(
        (p) =>
          p.display === state.display &&
          p.dw === state.dw &&
          p.body === state.body &&
          p.mono === state.mono &&
          p.pixel === state.pixel
      );
      return match ? match.id : "custom";
    }

    function populateSelects() {
      const fill = (id, list) => {
        const sel = document.getElementById(id);
        sel.innerHTML = list.map((it) => `<option value="${it.id}">${it.name} — ${it.tag}</option>`).join("");
      };
      fill("sel-display", DISPLAY_FONTS);
      fill("sel-body", BODY_FONTS);
      fill("sel-mono", MONO_FONTS);
      fill("sel-pixel", PIXEL_FONTS);
    }

    function renderPresets() {
      const row = document.getElementById("preset-row");
      row.innerHTML = PRESETS.map((p) => {
        const d = {
          "funnel-display": "Funnel",
          "schibsted-grotesk": "Schibsted",
          "onest": "Onest",
          "instrument-sans": "Instr.",
          "bricolage-grotesque": "Bricolage",
          "plus-jakarta-sans": "Jakarta",
        }[p.display] || byId(DISPLAY_FONTS, p.display).name.split(" ")[0];
        const b = p.body === p.display ? "same" : {
          "inter": "Inter",
          "funnel-sans": "FunnelS",
          "dm-sans": "DM",
          "albert-sans": "Albert",
          "onest": "Onest",
        }[p.body] || byId(BODY_FONTS, p.body).name.split(" ")[0];
        const m = p.mono === "geist-mono" ? "GeistM" : "PlexM";
        const px = p.pixel === "off" ? "no px" : (p.pixel === "geist-pixel" ? "Px" : "Silk");
        return `<button type="button" class="preset-btn" data-preset="${p.id}" aria-pressed="${state.preset === p.id}">
          <span class="preset-badge">${p.badge}</span>
          <span class="preset-name">${p.label}</span>
          <span class="preset-meta">${d} ${p.dw} · ${b} · ${m} · ${px}</span>
        </button>`;
      }).join("");
    }

    function renderMatrices() {
      const dm = document.getElementById("display-matrix");
      dm.innerHTML = DISPLAY_FONTS.map((f) => {
        const active = f.id === state.display;
        return `<button type="button" class="cmp-card ${active ? "is-active" : ""}" data-pick-display="${f.id}">
          <div class="cmp-head"><strong>${f.name}</strong><span>${active ? "Active" : f.tag}</span></div>
          <p class="cmp-sample" style="font-family:${f.css};font-weight:${state.dw};letter-spacing:${f.trackH2}em;">Bit-exact music across every device.</p>
          <p class="cmp-note">${f.note}</p>
        </button>`;
      }).join("");

      const mm = document.getElementById("mono-matrix");
      mm.innerHTML = MONO_FONTS.map((m) => {
        const active = m.id === state.mono;
        return `<button type="button" class="mono-card ${active ? "is-active" : ""}" data-pick-mono="${m.id}">
          <div class="cmp-head"><strong>${m.name}</strong><span>${active ? "Active (1 Mono)" : m.tag}</span></div>
          <pre style="font-family:${m.css};">$ lomus status --device linux-desktop
01lI O0  blake3:9f4a21c8  1,842 tracks
~/Music/Late-Night-Flac/01-intro.flac</pre>
          <p class="cmp-note">${m.note}</p>
        </button>`;
      }).join("");
    }

    function renderScaleTable() {
      const d = byId(DISPLAY_FONTS, state.display);
      const b = byId(BODY_FONTS, state.body);
      const m = byId(MONO_FONTS, state.mono);
      const ratio = state.scale === "mobile" ? 1.25 : 1.33;
      const bodyPx = state.scale === "mobile" ? 16 : (state.scale === "short" ? 14 : 15);
      const ctrlPx = state.scale === "mobile" ? 16 : 13;
      const h3 = bodyPx * ratio;
      const h2 = h3 * ratio;
      const h1 = h2 * ratio;
      const disp = h1 * ratio;
      const cap = bodyPx / ratio;

      const rows = [
        ["--text-display", `h1 × ${ratio}`, disp, d.css, state.dw, d.trackH1, "Your music, bit-exact."],
        ["--text-h1", `h2 × ${ratio}`, h1, d.css, state.dw, d.trackH1, "One Catalog across Devices"],
        ["--text-h2", `h3 × ${ratio}`, h2, d.css, state.dw, d.trackH2, "How a Sync Session stays clean"],
        ["--text-h3", `body × ${ratio}`, h3, d.css, state.dw, -0.02, "Flat Playlist folders"],
        ["--text-body", state.scale === "short" ? "Short laptop" : (state.scale === "mobile" ? "Mobile base" : "Desktop base"), bodyPx, b.css, 400, 0, "Every Track is identified by its raw audio stream hash, never fragile filenames."],
        ["--text-control", "Buttons / Nav", ctrlPx, b.css, 500, 0, "Install Lomus · Read Docs · Sync Session"],
        ["--text-caption", `body ÷ ${ratio}`, cap, m.css, 400, 0.03, "BLAKE3 · 1,842 TRACKS · MONO LIGHT / DARK"],
      ];

      document.getElementById("scale-tbody").innerHTML = rows.map(([tok, desc, px, fam, wt, trk, text]) => {
        const previewPx = Math.min(px, 38);
        return `<tr>
          <td class="scale-token">${tok}</td>
          <td class="scale-spec">${desc}</td>
          <td class="scale-spec">${px.toFixed(1)}px</td>
          <td style="font-family:${fam};font-weight:${wt};letter-spacing:${trk}em;font-size:${previewPx.toFixed(1)}px;line-height:1.15;">${text}</td>
        </tr>`;
      }).join("");
    }

    function applyState() {
      state.preset = detectPreset();
      const d = byId(DISPLAY_FONTS, state.display);
      const b = byId(BODY_FONTS, state.body);
      const m = byId(MONO_FONTS, state.mono);
      const px = byId(PIXEL_FONTS, state.pixel);

      const root = document.documentElement;
      root.dataset.mode = state.mode;
      root.dataset.scale = state.scale;
      document.body.classList.toggle("cobalt-peek", state.cobaltPeek);

      root.style.setProperty("--font-ui-display", d.css);
      root.style.setProperty("--display-weight", String(state.dw));
      root.style.setProperty("--display-track-h1", `${d.trackH1}em`);
      root.style.setProperty("--display-track-h2", `${d.trackH2}em`);
      root.style.setProperty("--font-ui-body", b.css);
      root.style.setProperty("--font-ui-mono", m.css);

      const isPxOff = px.id === "off";
      root.style.setProperty("--font-ui-pixel", isPxOff ? m.css : px.css);
      root.style.setProperty("--pixel-num-size", px.numSize);

      document.querySelectorAll("[data-px-num]").forEach((el) => {
        el.classList.toggle("mono-num", isPxOff);
      });
      document.querySelectorAll(".stat-num").forEach((el) => {
        el.classList.toggle("sans-fallback", isPxOff);
      });
      document.getElementById("hero-px-tag").style.display = isPxOff ? "none" : "inline";

      document.querySelectorAll("button[data-mode]").forEach((btn) => {
        btn.setAttribute("aria-pressed", String(btn.dataset.mode === state.mode));
      });
      document.querySelectorAll("button[data-scale]").forEach((btn) => {
        btn.setAttribute("aria-pressed", String(btn.dataset.scale === state.scale));
      });
      document.getElementById("cobalt-toggle").setAttribute("aria-pressed", String(state.cobaltPeek));

      document.getElementById("sel-display").value = state.display;
      document.getElementById("sel-dw").value = String(state.dw);
      document.getElementById("sel-body").value = state.body;
      document.getElementById("sel-mono").value = state.mono;
      document.getElementById("sel-pixel").value = state.pixel;

      // Distinct runtime webfont count (locked wordmark is outlined SVG in production)
      const distinct = new Set([d.name, b.name, m.name]);
      if (!isPxOff) distinct.add(px.name);
      document.getElementById("budget-count").textContent = `${distinct.size} runtime (+ outlined logo)`;
      document.getElementById("budget-mono").textContent = `1 mono (${m.name}) ✓`;

      const presetObj = PRESETS.find((p) => p.id === state.preset);
      document.getElementById("combo-note").textContent = presetObj
        ? `${presetObj.label} — ${presetObj.summary} (Runtime webfonts: ${[...distinct].join(" · ")}; wordmark outlined to SVG paths)`
        : `Custom mix — ${d.name} (${state.dw}) + ${b.name} + ${m.name} + ${isPxOff ? "No pixel font" : px.name}. Runtime webfonts: ${[...distinct].join(" · ")} (+ outlined logo)`;

      renderPresets();
      renderMatrices();
      renderScaleTable();
      syncUrl();
    }

    function buildSummaryText() {
      const d = byId(DISPLAY_FONTS, state.display);
      const b = byId(BODY_FONTS, state.body);
      const m = byId(MONO_FONTS, state.mono);
      const px = byId(PIXEL_FONTS, state.pixel);
      const p = PRESETS.find((x) => x.id === state.preset);
      return [
        `Lomus UI Typography Pick (${p ? p.label : "Custom"})`,
        `Display / Headings: ${d.name} (weight ${state.dw}, tracking ${d.trackH1}em / ${d.trackH2}em)`,
        `Body / UI / Docs: ${b.name}`,
        `Monospace (single): ${m.name}`,
        `Pixel Numerals: ${px.id === "off" ? "Off (use monospace tabular numerals)" : px.name}`,
        `Wordmark (locked #151): Funnel Display 700 (-0.036em, "Lomus") + 1A (Pinch L)`,
        `Scale: --type-ratio ${state.scale === "mobile" ? "1.25 (mobile)" : "1.33 (desktop)"} | Polarity: ${state.mode === "dark" ? "Mono Dark" : "Mono Light"} | Cobalt Peek: ${state.cobaltPeek ? "ON" : "OFF"}`,
      ].join("\\n");
    }

    let toastTimer = null;
    function showToast(msg) {
      const el = document.getElementById("toast");
      el.textContent = msg;
      el.classList.add("show");
      clearTimeout(toastTimer);
      toastTimer = setTimeout(() => el.classList.remove("show"), 2000);
    }

    function copyText(text) {
      if (navigator.clipboard && navigator.clipboard.writeText) {
        return navigator.clipboard.writeText(text).catch(() => fallbackCopy(text));
      }
      return fallbackCopy(text);
    }

    function fallbackCopy(text) {
      const ta = document.createElement("textarea");
      ta.value = text;
      ta.setAttribute("readonly", "");
      ta.style.position = "fixed";
      ta.style.left = "-9999px";
      document.body.appendChild(ta);
      ta.select();
      try {
        document.execCommand("copy");
      } catch (_err) {
        // leave modal option available
      }
      document.body.removeChild(ta);
      return Promise.resolve();
    }

    let modalFocusTimer = null;
    function openModal() {
      const modal = document.getElementById("summary-modal");
      const ta = document.getElementById("summary-text");
      ta.value = buildSummaryText();
      modal.classList.add("open");
      clearTimeout(modalFocusTimer);
      modalFocusTimer = setTimeout(() => { ta.focus(); ta.select(); }, 20);
    }

    function closeModal() {
      clearTimeout(modalFocusTimer);
      const ta = document.getElementById("summary-text");
      ta.blur();
      document.getElementById("summary-modal").classList.remove("open");
    }

    document.addEventListener("click", (e) => {
      const presetBtn = e.target.closest("button[data-preset]");
      if (presetBtn) {
        const p = byId(PRESETS, presetBtn.dataset.preset);
        state.display = p.display;
        state.dw = p.dw;
        state.body = p.body;
        state.mono = p.mono;
        state.pixel = p.pixel;
        applyState();
        return;
      }
      const modeBtn = e.target.closest("button[data-mode]");
      if (modeBtn) {
        state.mode = modeBtn.dataset.mode;
        applyState();
        return;
      }
      const scaleBtn = e.target.closest("button[data-scale]");
      if (scaleBtn) {
        state.scale = scaleBtn.dataset.scale;
        applyState();
        return;
      }
      if (e.target.closest("#cobalt-toggle")) {
        state.cobaltPeek = !state.cobaltPeek;
        applyState();
        return;
      }
      const dispCard = e.target.closest("button[data-pick-display]");
      if (dispCard) {
        state.display = dispCard.dataset.pickDisplay;
        applyState();
        return;
      }
      const monoCard = e.target.closest("button[data-pick-mono]");
      if (monoCard) {
        state.mono = monoCard.dataset.pickMono;
        applyState();
        return;
      }
      if (e.target.closest("#copy-pick")) {
        copyText(buildSummaryText()).then(() => showToast("Copied UI typography pick!"));
        return;
      }
      if (e.target.closest("#btn-open-summary")) {
        openModal();
        return;
      }
      if (e.target.closest("#modal-copy")) {
        copyText(document.getElementById("summary-text").value).then(() => showToast("Copied summary!"));
        return;
      }
      if (e.target.closest("#modal-close") || e.target.id === "summary-modal") {
        closeModal();
        return;
      }
    });

    document.getElementById("sel-display").addEventListener("change", (e) => { state.display = e.target.value; applyState(); });
    document.getElementById("sel-dw").addEventListener("change", (e) => { state.dw = Number(e.target.value); applyState(); });
    document.getElementById("sel-body").addEventListener("change", (e) => { state.body = e.target.value; applyState(); });
    document.getElementById("sel-mono").addEventListener("change", (e) => { state.mono = e.target.value; applyState(); });
    document.getElementById("sel-pixel").addEventListener("change", (e) => { state.pixel = e.target.value; applyState(); });

    document.addEventListener("keydown", (e) => {
      if (e.key === "Escape") {
        closeModal();
        return;
      }
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      const tag = (e.target && e.target.tagName) || "";
      if (["INPUT", "TEXTAREA", "SELECT"].includes(tag)) return;
      if (e.key === "t" || e.key === "T") {
        state.mode = state.mode === "light" ? "dark" : "light";
        applyState();
      } else if (e.key === "c" || e.key === "C") {
        state.cobaltPeek = !state.cobaltPeek;
        applyState();
      } else if (e.key === "p" || e.key === "P") {
        const order = PIXEL_FONTS.map((x) => x.id);
        state.pixel = order[(order.indexOf(state.pixel) + 1) % order.length];
        applyState();
      }
    });

    populateSelects();
    applyState();

    if (document.fonts && document.fonts.ready) {
      // Force-trigger loading of every candidate family for reliable matrix preview
      Promise.allSettled([
        ...DISPLAY_FONTS.map((f) => document.fonts.load(`500 20px "${f.name}"`)),
        ...BODY_FONTS.map((f) => document.fonts.load(`400 15px "${f.name}"`)),
        ...MONO_FONTS.map((f) => document.fonts.load(`400 13px "${f.name}"`)),
        ...PIXEL_FONTS.filter((f) => f.id !== "off").map((f) => document.fonts.load(`400 24px "${f.name}"`)),
      ]).then(() => document.fonts.ready).then(() => {
        const loaded = new Set([...document.fonts].filter((f) => f.status === "loaded").map((f) => f.family.replace(/['"]/g, "")));
        const wanted = [
          ...new Set([
            ...DISPLAY_FONTS.map((f) => f.name),
            ...BODY_FONTS.map((f) => f.name),
            ...MONO_FONTS.map((f) => f.name),
            ...PIXEL_FONTS.filter((f) => f.id !== "off").map((f) => f.name),
          ]),
        ];
        const ok = wanted.filter((w) => loaded.has(w));
        document.getElementById("font-loaded").textContent = `${ok.length}/${wanted.length} OFL loaded`;
      });
    }
  </script>
</body>
</html>
"""


def main() -> None:
    out = (
        HTML_TEMPLATE.replace("__GOOGLE_FONTS__", google_fonts_href())
        .replace("__MARK_1A__", MARK_1A["svg"])
        .replace("__MOTIF_CONDUIT__", MOTIF_CONDUIT["svg"])
        .replace("__SYNTAX_ROWS__", build_syntax_table_html())
        .replace("__DISPLAY_JSON__", json.dumps(DISPLAY_FONTS))
        .replace("__BODY_JSON__", json.dumps(BODY_FONTS))
        .replace("__MONO_JSON__", json.dumps(MONO_FONTS))
        .replace("__PIXEL_JSON__", json.dumps(PIXEL_FONTS))
        .replace("__PRESETS_JSON__", json.dumps(PRESETS))
    )
    dest = ROOT / "typography-lab.html"
    dest.write_text(out, encoding="utf-8")
    print(f"Wrote {dest} ({len(out):,} bytes)")
    print(f"Google Fonts URL length: {len(google_fonts_href())} chars")


if __name__ == "__main__":
    main()
