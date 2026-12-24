#!/usr/bin/env python3
"""Builds prototypes/lomus-brand-mark/brand-board.html from assets.json.

Finalized Lomus Brand Mood Board & Identity Specification (#151):
  Mark:     1A (Pinch L)
  Wordmark: Funnel Display 700, -0.036em, "Lomus", 14px gap @ 40px/46px ratio
  Motif:    Tri-Device Conduit
  Polarity: Mono Light & Mono Dark + consistent subtle Cobalt Peek (#0755b5 / #559bff)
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


def wcag_grade(r: float) -> str:
    if r >= 7.0:
        return "AAA"
    if r >= 4.5:
        return "AA"
    if r >= 3.0:
        return "AA UI"
    return "DECOR"


def composite_hex(fg_hex: str, bg_hex: str, alpha: float) -> str:
    fg = tuple(int(fg_hex.lstrip("#")[i : i + 2], 16) for i in (0, 2, 4))
    bg = tuple(int(bg_hex.lstrip("#")[i : i + 2], 16) for i in (0, 2, 4))
    out = tuple(round(fg[i] * alpha + bg[i] * (1.0 - alpha)) for i in range(3))
    return "#{:02x}{:02x}{:02x}".format(*out)


def build_swatch_rows(mode: str) -> str:
    if mode == "light":
        base_bg = "#f4f2e8"
        tokens = [
            ("Canvas", "--lomus-bg", "#f4f2e8", "#11151b", "Primary paper ground", None),
            ("Surface", "--lomus-surface", "#faf8f1", "#11151b", "Cards, panels, topbar", None),
            ("Surface Alt", "--lomus-surface-alt", "#ece9dc", "#11151b", "Wells & code strips", None),
            ("Ink", "--lomus-ink", "#11151b", base_bg, "Wordmark, prose, mono mark", None),
            ("Muted", "--lomus-muted", "#505863", base_bg, "Captions, meta & labels", None),
            ("Cobalt Peek", "--lomus-cobalt", "#0755b5", base_bg, "Subtle active accent & mark peek", None),
            ("Muted Cobalt", "--lomus-cobalt-muted", "#326daa", base_bg, "Secondary light cobalt cue", None),
            ("Border", "--lomus-border", "rgba(17,21,27,0.16)", base_bg, "1px editorial grid divider", ("#11151b", 0.16)),
            ("Border Strong", "--lomus-border-strong", "rgba(17,21,27,0.44)", base_bg, "Hover/active hairline", ("#11151b", 0.44)),
        ]
    else:
        base_bg = "#0b0e14"
        tokens = [
            ("Canvas", "--lomus-bg", "#0b0e14", "#f4f2e8", "Primary obsidian ground", None),
            ("Surface", "--lomus-surface", "#121722", "#f4f2e8", "Cards, panels, topbar", None),
            ("Surface Alt", "--lomus-surface-alt", "#181f2d", "#f4f2e8", "Wells & code strips", None),
            ("Ink", "--lomus-ink", "#f4f2e8", base_bg, "Wordmark, prose, mono mark", None),
            ("Muted", "--lomus-muted", "#98a3b3", base_bg, "Captions, meta & labels", None),
            ("Cobalt Peek", "--lomus-cobalt", "#559bff", base_bg, "Subtle active accent & mark peek", None),
            ("Cobalt Band", "--lomus-cobalt-band", "#0755b5", "#f4f2e8", "Icon tile / solid feature band", None),
            ("Border", "--lomus-border", "rgba(244,242,232,0.16)", base_bg, "1px editorial grid divider", ("#f4f2e8", 0.16)),
            ("Border Strong", "--lomus-border-strong", "rgba(244,242,232,0.48)", base_bg, "Hover/active hairline", ("#f4f2e8", 0.48)),
        ]

    rows: list[str] = []
    for name, var, swatch_val, ref_pair, role, alpha_info in tokens:
        if alpha_info is not None:
            fg_hex, alpha = alpha_info
            comp = composite_hex(fg_hex, base_bg, alpha)
            ratio = contrast_ratio(comp, base_bg)
            grade = wcag_grade(ratio)
            chip_bg = f"background:{swatch_val};border:1px solid rgba(128,128,128,0.35);"
            copy_val = swatch_val
            pair_note = f"vs {base_bg}"
        elif name in ("Canvas", "Surface", "Surface Alt"):
            ratio = contrast_ratio(ref_pair, swatch_val)
            grade = wcag_grade(ratio)
            chip_bg = f"background:{swatch_val};"
            copy_val = swatch_val
            pair_note = f"ink {ref_pair}"
        else:
            ratio = contrast_ratio(swatch_val, ref_pair)
            grade = wcag_grade(ratio)
            chip_bg = f"background:{swatch_val};"
            copy_val = swatch_val
            pair_note = f"vs {ref_pair}"

        grade_cls = "pass-aaa" if grade == "AAA" else ("pass-aa" if grade == "AA" else "decor")
        rows.append(
            f'<button type="button" class="swatch-row" data-copy="{html.escape(copy_val)}" '
            f'title="Copy {html.escape(copy_val)}">'
            f'<span class="swatch-chip" style="{chip_bg}"></span>'
            f'<span class="swatch-meta">'
            f'<span class="swatch-name">{html.escape(name)} <span class="swatch-role">{html.escape(role)}</span></span>'
            f'<span class="swatch-code">{html.escape(copy_val)} · {html.escape(var)}</span>'
            f'</span>'
            f'<span class="swatch-wcag">'
            f'<span class="wcag-pill {grade_cls}">{ratio:.2f}:1 · {grade}</span>'
            f'<span class="wcag-note">{html.escape(pair_note)}</span>'
            f'</span>'
            f'</button>'
        )
    return "\n".join(rows)


def build_key_ratios_strip() -> str:
    pairs = [
        ("Light Ink / Canvas", "#11151b", "#f4f2e8"),
        ("Light Muted / Canvas", "#505863", "#f4f2e8"),
        ("Light Cobalt / Canvas", "#0755b5", "#f4f2e8"),
        ("Light Muted Cobalt / Canvas", "#326daa", "#f4f2e8"),
        ("Dark Ink / Canvas", "#f4f2e8", "#0b0e14"),
        ("Dark Muted / Canvas", "#98a3b3", "#0b0e14"),
        ("Dark Cobalt / Canvas", "#559bff", "#0b0e14"),
        ("White / Cobalt Band", "#ffffff", "#0755b5"),
    ]
    items = []
    for label, fg, bg in pairs:
        r = contrast_ratio(fg, bg)
        g = wcag_grade(r)
        items.append(
            f'<div class="ratio-cell">'
            f'<span class="ratio-sample" style="background:{bg};color:{fg};">Aa</span>'
            f'<div><div class="ratio-val">{r:.2f}:1 <span>{g}</span></div>'
            f'<div class="ratio-label">{html.escape(label)}</div></div>'
            f'</div>'
        )
    return "\n".join(items)


HTML_TEMPLATE = r"""<!doctype html>
<html lang="en" data-mode="light">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>Lomus — Final Brand Mood Board &amp; Identity Spec (#151)</title>
  <link rel="preconnect" href="https://fonts.googleapis.com" />
  <link rel="preconnect" href="https://fonts.gstatic.com" crossorigin />
  <link href="https://fonts.googleapis.com/css2?family=Funnel+Display:wght@500;600;700;800&family=IBM+Plex+Mono:wght@400;500&family=Inter:wght@400;500;600;700&display=swap" rel="stylesheet" />
  <style>
    :root {
      --bg: #f4f2e8;
      --surface: #faf8f1;
      --surface-alt: #ece9dc;
      --ink: #11151b;
      --muted: #505863;
      --cobalt: #0755b5;
      --cobalt-muted: #326daa;
      --cobalt-band: #0755b5;
      --accent: #11151b;
      --accent-ink: #f4f2e8;
      --border: rgba(17, 21, 27, 0.16);
      --border-strong: rgba(17, 21, 27, 0.44);
      --safe-line: rgba(217, 63, 11, 0.85);
      --grid-line: rgba(17, 21, 27, 0.09);
      --font-display: "Funnel Display", "Inter", system-ui, sans-serif;
      --font-sans: "Inter", "Adwaita Sans", ui-sans-serif, system-ui, sans-serif;
      --font-mono: "IBM Plex Mono", "JetBrainsMono NF", ui-monospace, monospace;
      --ease: cubic-bezier(0.22, 1, 0.36, 1);
    }

    html[data-mode="dark"] {
      --bg: #0b0e14;
      --surface: #121722;
      --surface-alt: #181f2d;
      --ink: #f4f2e8;
      --muted: #98a3b3;
      --cobalt: #559bff;
      --cobalt-muted: #7ab0ff;
      --accent: #f4f2e8;
      --accent-ink: #0b0e14;
      --border: rgba(244, 242, 232, 0.16);
      --border-strong: rgba(244, 242, 232, 0.48);
      --grid-line: rgba(244, 242, 232, 0.09);
    }

    body.cobalt-peek {
      --accent: var(--cobalt);
      --accent-ink: #f4f2e8;
    }
    html[data-mode="dark"] body.cobalt-peek {
      --accent-ink: #0b0e14;
    }

    *, *::before, *::after { box-sizing: border-box; }
    ::selection { background: var(--accent); color: var(--accent-ink); }

    body {
      margin: 0;
      background: var(--bg);
      color: var(--ink);
      font-family: var(--font-sans);
      font-size: 14px;
      line-height: 1.52;
      padding-bottom: 72px;
      -webkit-font-smoothing: antialiased;
    }

    a { color: inherit; }
    button {
      font: inherit;
      color: inherit;
      background: none;
      border: 1px solid var(--border);
      cursor: pointer;
      transition: background 140ms var(--ease), color 140ms var(--ease), border-color 140ms var(--ease);
    }
    button:hover { border-color: var(--border-strong); }
    button:focus-visible, a:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }

    /* Sticky Topbar */
    .topbar {
      position: sticky;
      top: 0;
      z-index: 50;
      background: var(--bg);
      border-bottom: 1px solid var(--border);
      padding: 10px 24px;
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      justify-content: space-between;
      gap: 12px;
    }
    .top-brand {
      display: inline-flex;
      align-items: center;
      gap: 9px;
      text-decoration: none;
    }
    .top-brand svg {
      width: 26px;
      height: 26px;
      color: var(--ink);
      flex-shrink: 0;
      transition: color 180ms var(--ease);
    }
    body.cobalt-peek .top-brand svg { color: var(--cobalt); }
    .top-word {
      font-family: var(--font-display);
      font-weight: 700;
      font-size: 22px;
      letter-spacing: -0.036em;
      line-height: 1;
      transform: translateY(0.5px);
    }
    .top-divider {
      width: 1px;
      height: 18px;
      background: var(--border);
      margin: 0 4px;
    }
    .top-meta {
      font-family: var(--font-mono);
      font-size: 11px;
      color: var(--muted);
      letter-spacing: 0.04em;
      white-space: nowrap;
    }

    .top-controls {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: 8px;
    }
    .seg {
      display: inline-flex;
      border: 1px solid var(--border);
      background: var(--surface);
    }
    .seg button {
      border: 0;
      border-right: 1px solid var(--border);
      padding: 5px 10px;
      font-size: 12px;
      font-weight: 500;
      white-space: nowrap;
    }
    .seg button:last-child { border-right: 0; }
    .seg button[aria-pressed="true"] {
      background: var(--ink);
      color: var(--bg);
    }
    .pill-btn {
      border-radius: 9999px;
      padding: 5px 12px;
      font-size: 12px;
      font-weight: 500;
      background: var(--surface);
      white-space: nowrap;
      text-decoration: none;
      display: inline-flex;
      align-items: center;
      gap: 6px;
    }
    .pill-btn[aria-pressed="true"] {
      background: var(--accent);
      color: var(--accent-ink);
      border-color: var(--accent);
    }
    .swatch-dot {
      width: 8px;
      height: 8px;
      border-radius: 50%;
      background: var(--cobalt);
      display: inline-block;
    }
    .pill-btn[aria-pressed="true"] .swatch-dot { background: currentColor; }

    main { max-width: 1440px; margin: 0 auto; padding: 0 24px; }

    /* Shared section framing */
    .board-section {
      padding: 40px 0;
      border-bottom: 1px solid var(--border);
    }
    .sec-head {
      display: flex;
      flex-wrap: wrap;
      align-items: baseline;
      justify-content: space-between;
      gap: 12px 24px;
      margin-bottom: 20px;
    }
    .sec-kicker {
      font-family: var(--font-mono);
      font-size: 11px;
      letter-spacing: 0.08em;
      text-transform: uppercase;
      color: var(--muted);
      margin-bottom: 4px;
    }
    body.cobalt-peek .sec-kicker .idx { color: var(--cobalt); }
    .sec-title {
      margin: 0;
      font-family: var(--font-display);
      font-size: clamp(22px, 2.5vw, 30px);
      font-weight: 700;
      letter-spacing: -0.03em;
      line-height: 1.08;
    }
    .sec-desc {
      margin: 0;
      color: var(--muted);
      max-width: 58ch;
      font-size: 13px;
    }

    /* Wordmark & Lockup Helpers */
    .wm {
      font-family: var(--font-display);
      font-weight: 700;
      letter-spacing: -0.036em;
      line-height: 1;
      white-space: nowrap;
    }
    .motif-layer {
      position: absolute;
      pointer-events: none;
      right: -6%;
      top: 50%;
      transform: translateY(-50%);
      width: 68%;
      height: 120%;
    }

    /* 01 Cover */
    .cover-header {
      padding: 36px 0 24px;
      display: grid;
      grid-template-columns: minmax(0, 1.35fr) minmax(0, 1fr);
      gap: 24px;
      align-items: end;
    }
    .cover-eyebrow {
      font-family: var(--font-mono);
      font-size: 11px;
      letter-spacing: 0.08em;
      text-transform: uppercase;
      color: var(--muted);
      margin-bottom: 10px;
    }
    body.cobalt-peek .cover-eyebrow strong { color: var(--cobalt); font-weight: 500; }
    .cover-h1 {
      margin: 0 0 10px;
      font-family: var(--font-display);
      font-weight: 700;
      font-size: clamp(32px, 4.4vw, 56px);
      line-height: 1.01;
      letter-spacing: -0.035em;
    }
    .cover-sub {
      margin: 0;
      color: var(--muted);
      font-size: 15px;
      max-width: 60ch;
    }
    .spec-strip {
      border-left: 1px solid var(--border);
      padding-left: 20px;
      display: grid;
      gap: 6px;
      font-size: 12px;
    }
    .spec-strip div { display: flex; justify-content: space-between; gap: 12px; }
    .spec-strip span { font-family: var(--font-mono); color: var(--muted); }
    .spec-strip strong { font-weight: 600; text-align: right; }

    .hero-pair {
      display: grid;
      grid-template-columns: repeat(2, minmax(0, 1fr));
      border: 1px solid var(--border);
    }
    .hero-card {
      position: relative;
      overflow: hidden;
      min-height: 290px;
      padding: 28px 34px;
      display: flex;
      flex-direction: column;
      justify-content: space-between;
    }
    .hero-card.light {
      background: #f4f2e8;
      color: #11151b;
      border-right: 1px solid var(--border);
    }
    .hero-card.dark {
      background: #0b0e14;
      color: #f4f2e8;
    }
    .hero-card .motif-layer { opacity: 0.08; width: 78%; height: 112%; right: -8%; }
    .hero-card.light .motif-layer { color: #11151b; }
    .hero-card.dark .motif-layer { color: #f4f2e8; }
    body.cobalt-peek .hero-card.light .hero-mark { color: #0755b5; }
    body.cobalt-peek .hero-card.dark .hero-mark { color: #559bff; }
    body.cobalt-peek .hero-card.light .motif-layer { color: #0755b5; opacity: 0.13; }
    body.cobalt-peek .hero-card.dark .motif-layer { color: #559bff; opacity: 0.16; }

    .hero-chip {
      position: relative;
      z-index: 1;
      font-family: var(--font-mono);
      font-size: 11px;
      letter-spacing: 0.06em;
      text-transform: uppercase;
      opacity: 0.68;
      display: flex;
      justify-content: space-between;
      gap: 12px;
    }
    .hero-center {
      position: relative;
      z-index: 1;
      margin: 26px 0;
    }
    .hero-lock {
      display: inline-flex;
      align-items: center;
      gap: 20px;
    }
    .hero-mark { width: 66px; height: 66px; flex-shrink: 0; transition: color 180ms var(--ease); }
    .hero-word { font-size: clamp(44px, 4.4vw, 58px); transform: translateY(1px); }
    .hero-tagline {
      margin: 14px 0 0;
      font-size: 15px;
      letter-spacing: -0.01em;
      opacity: 0.84;
    }
    .hero-foot {
      position: relative;
      z-index: 1;
      font-family: var(--font-mono);
      font-size: 11px;
      opacity: 0.62;
    }

    /* 02 Mark Anatomy & Scale Ladder */
    .anatomy-grid {
      display: grid;
      grid-template-columns: minmax(0, 1fr) minmax(0, 1.35fr);
      border: 1px solid var(--border);
      background: var(--surface);
    }
    .anatomy-canvas {
      padding: 28px;
      border-right: 1px solid var(--border);
      display: flex;
      flex-direction: column;
      align-items: center;
      justify-content: space-between;
      gap: 16px;
      background: var(--surface-alt);
    }
    .grid-stage {
      width: 100%;
      max-width: 380px;
      aspect-ratio: 1;
      position: relative;
      background: var(--surface);
      border: 1px solid var(--border);
    }
    .grid-stage svg.grid-svg { width: 100%; height: 100%; display: block; }
    .grid-mark-fill { fill: var(--ink); transition: fill 180ms var(--ease); }
    body.cobalt-peek .grid-mark-fill { fill: var(--cobalt); }
    .anatomy-caption {
      width: 100%;
      display: flex;
      justify-content: space-between;
      font-family: var(--font-mono);
      font-size: 11px;
      color: var(--muted);
    }

    .anatomy-right {
      display: flex;
      flex-direction: column;
    }
    .geom-specs {
      padding: 20px 24px;
      border-bottom: 1px solid var(--border);
      display: grid;
      grid-template-columns: repeat(2, minmax(0, 1fr));
      gap: 12px 24px;
    }
    .geom-item { font-size: 12px; }
    .geom-item span { display: block; font-family: var(--font-mono); font-size: 10.5px; color: var(--muted); text-transform: uppercase; letter-spacing: 0.05em; }
    .geom-item strong { font-weight: 600; }

    .ladder-stack { display: grid; grid-template-rows: repeat(3, 1fr); flex: 1; }
    .ladder-strip {
      padding: 18px 24px;
      display: flex;
      flex-wrap: wrap;
      align-items: flex-end;
      justify-content: space-between;
      gap: 18px;
      border-bottom: 1px solid var(--border);
    }
    .ladder-strip:last-child { border-bottom: 0; }
    .ladder-strip.light { background: #f4f2e8; color: #11151b; }
    .ladder-strip.dark { background: #0b0e14; color: #f4f2e8; }
    .ladder-strip.cobalt { background: #0755b5; color: #f4f2e8; }
    .ladder-strip .ls-label {
      font-family: var(--font-mono);
      font-size: 10.5px;
      text-transform: uppercase;
      letter-spacing: 0.06em;
      opacity: 0.7;
      min-width: 118px;
      align-self: center;
    }
    .ladder-items {
      display: flex;
      flex-wrap: wrap;
      align-items: flex-end;
      gap: 20px;
      flex: 1;
      justify-content: flex-end;
    }
    .ladder-item {
      display: flex;
      flex-direction: column;
      align-items: center;
      gap: 6px;
    }
    .ladder-item span { font-family: var(--font-mono); font-size: 10px; opacity: 0.68; }
    .ladder-box {
      display: grid;
      place-items: center;
      position: relative;
    }
    body.show-safe .ladder-box::after {
      content: "";
      position: absolute;
      inset: -4px;
      border: 1px dashed var(--safe-line);
      pointer-events: none;
    }

    /* 03 Lockup & Surface Suite */
    .suite-grid {
      display: grid;
      grid-template-columns: repeat(12, minmax(0, 1fr));
      border-left: 1px solid var(--border);
      border-top: 1px solid var(--border);
      background: var(--surface);
    }
    .suite-cell {
      border-right: 1px solid var(--border);
      border-bottom: 1px solid var(--border);
      padding: 20px;
      display: flex;
      flex-direction: column;
      justify-content: space-between;
      gap: 16px;
      min-width: 0;
    }
    .span-8 { grid-column: span 8; }
    .span-4 { grid-column: span 4; }
    .span-6 { grid-column: span 6; }
    .span-12 { grid-column: span 12; }

    .cell-head {
      display: flex;
      justify-content: space-between;
      align-items: center;
      gap: 8px;
      font-family: var(--font-mono);
      font-size: 10.5px;
      text-transform: uppercase;
      letter-spacing: 0.06em;
      color: var(--muted);
    }

    .horiz-lock-stage {
      min-height: 150px;
      display: grid;
      place-items: center;
      background: var(--surface-alt);
      border: 1px solid var(--border);
      padding: 24px;
    }
    .measure-lock {
      display: inline-flex;
      align-items: center;
      position: relative;
      padding: 23px;
      border: 1px dashed transparent;
    }
    body.show-safe .measure-lock { border-color: var(--safe-line); }
    .measure-lock svg { width: 46px; height: 46px; color: var(--ink); flex-shrink: 0; }
    body.cobalt-peek .measure-lock svg { color: var(--cobalt); }
    .measure-gap {
      width: 14px;
      height: 46px;
      flex-shrink: 0;
      display: grid;
      place-items: center;
      position: relative;
    }
    body.show-safe .measure-gap {
      background: rgba(217, 63, 11, 0.14);
      border-left: 1px solid var(--safe-line);
      border-right: 1px solid var(--safe-line);
    }
    .measure-gap::after {
      content: "14px";
      position: absolute;
      bottom: -18px;
      font-family: var(--font-mono);
      font-size: 9.5px;
      color: var(--muted);
      white-space: nowrap;
    }
    body.show-safe .measure-gap::after { color: #d93f0b; font-weight: 500; }
    .measure-lock .wm { font-size: 40px; transform: translateY(1px); }

    .stacked-stage {
      min-height: 150px;
      display: grid;
      place-items: center;
      background: var(--surface-alt);
      border: 1px solid var(--border);
      padding: 20px;
    }
    .stacked-lock {
      display: flex;
      flex-direction: column;
      align-items: center;
      gap: 11px;
      padding: 16px 24px;
      border: 1px dashed transparent;
    }
    body.show-safe .stacked-lock { border-color: var(--safe-line); }
    .stacked-lock svg { width: 48px; height: 48px; color: var(--ink); }
    body.cobalt-peek .stacked-lock svg { color: var(--cobalt); }
    .stacked-lock .wm { font-size: 28px; }

    /* Navbars & Favicon strip */
    .nav-stack { display: grid; gap: 10px; align-content: center; flex: 1; }
    .favicon-strip {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: 14px;
      padding: 12px 14px;
      border: 1px solid var(--border);
      background: var(--surface-alt);
      margin-bottom: 4px;
    }
    .fav-item { display: inline-flex; align-items: center; gap: 8px; }
    .fav-chip {
      display: grid;
      place-items: center;
      border: 1px solid rgba(128, 128, 128, 0.25);
    }
    .fav-chip.dark { background: #0b0e14; color: #f4f2e8; }
    .fav-chip.cobalt { background: #0755b5; color: #f4f2e8; }
    .fav-chip.light { background: #f4f2e8; color: #11151b; }
    .fav-label { font-family: var(--font-mono); font-size: 10px; color: var(--muted); }
    .mock-tab {
      margin-left: auto;
      display: inline-flex;
      align-items: center;
      gap: 7px;
      padding: 5px 12px;
      background: var(--surface);
      border: 1px solid var(--border);
      border-bottom: 2px solid var(--accent);
      font-size: 11px;
      font-weight: 500;
    }
    .mock-tab svg { width: 14px; height: 14px; color: var(--ink); }
    body.cobalt-peek .mock-tab svg { color: var(--cobalt); }
    .mock-nav {
      height: 48px;
      padding: 0 18px;
      display: flex;
      align-items: center;
      justify-content: space-between;
      border: 1px solid var(--border);
    }
    .mock-nav.light { background: #faf8f1; color: #11151b; }
    .mock-nav.dark { background: #121722; color: #f4f2e8; }
    .mock-nav.cobalt { background: #0755b5; color: #f4f2e8; border-color: #0755b5; }
    .mock-nav-brand { display: inline-flex; align-items: center; gap: 8px; }
    .mock-nav-brand svg { width: 22px; height: 22px; }
    .mock-nav.light.cb svg { color: #0755b5; }
    .mock-nav.dark.cb svg { color: #559bff; }
    .mock-nav-brand .wm { font-size: 19px; transform: translateY(0.5px); }
    .mock-nav-links { display: flex; gap: 16px; font-size: 12px; opacity: 0.78; align-items: center; }
    .mock-nav-pill {
      padding: 3px 9px;
      border-radius: 9999px;
      font-family: var(--font-mono);
      font-size: 10.5px;
      border: 1px solid currentColor;
      opacity: 0.9;
    }

    /* README banners */
    .readme-pair { display: grid; gap: 12px; }
    .readme-banner {
      position: relative;
      overflow: hidden;
      aspect-ratio: 1280 / 320;
      padding: 20px 28px;
      display: flex;
      flex-direction: column;
      justify-content: center;
      border: 1px solid var(--border);
    }
    .readme-banner.light { background: #f4f2e8; color: #11151b; }
    .readme-banner.dark { background: #0b0e14; color: #f4f2e8; }
    .readme-banner .motif-layer { width: 64%; height: 130%; right: -4%; opacity: 0.09; }
    body.cobalt-peek .readme-banner.light svg.rb-mark { color: #0755b5; }
    body.cobalt-peek .readme-banner.dark svg.rb-mark { color: #559bff; }
    body.cobalt-peek .readme-banner.light .motif-layer { color: #0755b5; opacity: 0.14; }
    body.cobalt-peek .readme-banner.dark .motif-layer { color: #559bff; opacity: 0.16; }
    .rb-lock { position: relative; z-index: 1; display: inline-flex; align-items: center; gap: 12px; }
    .rb-mark { width: 38px; height: 38px; }
    .rb-word { font-size: 32px; transform: translateY(1px); }
    .rb-tag { position: relative; z-index: 1; margin: 7px 0 0; font-size: 13px; opacity: 0.78; }

    /* OG 1200x630 */
    .og-card {
      position: relative;
      overflow: hidden;
      aspect-ratio: 1200 / 630;
      background: #0b0e14;
      color: #f4f2e8;
      border: 1px solid var(--border);
      padding: 28px 34px;
      display: flex;
      flex-direction: column;
      justify-content: space-between;
    }
    .og-card .motif-layer { width: 78%; height: 120%; right: -8%; color: #f4f2e8; opacity: 0.10; }
    body.cobalt-peek .og-card .motif-layer { color: #559bff; opacity: 0.17; }
    body.cobalt-peek .og-card .og-mark { color: #559bff; }
    body.cobalt-peek .og-card .og-kicker { color: #559bff; }
    .og-kicker {
      position: relative;
      z-index: 1;
      font-family: var(--font-mono);
      font-size: 11px;
      letter-spacing: 0.08em;
      text-transform: uppercase;
      color: #98a3b3;
    }
    .og-main { position: relative; z-index: 1; }
    .og-lock { display: inline-flex; align-items: center; gap: 16px; }
    .og-mark { width: 54px; height: 54px; }
    .og-word { font-size: clamp(32px, 3.8vw, 48px); transform: translateY(1px); }
    .og-tag { margin: 10px 0 0; font-size: clamp(13px, 1.3vw, 17px); opacity: 0.88; letter-spacing: -0.01em; }
    .og-foot {
      position: relative;
      z-index: 1;
      display: flex;
      justify-content: space-between;
      font-family: var(--font-mono);
      font-size: 10.5px;
      color: #98a3b3;
    }

    /* Android adaptive */
    .android-row {
      display: grid;
      grid-template-columns: repeat(5, minmax(0, 1fr));
      gap: 18px;
      padding: 8px 0 4px;
    }
    .android-item { display: flex; flex-direction: column; align-items: center; gap: 10px; text-align: center; }
    .android-mask {
      width: 96px;
      height: 96px;
      position: relative;
      display: grid;
      place-items: center;
      overflow: hidden;
      border: 1px solid rgba(128, 128, 128, 0.25);
    }
    .android-mask.circle { border-radius: 50%; }
    .android-mask.squircle { border-radius: 28%; }
    .android-mask.rounded { border-radius: 18px; }
    .android-mask.bg-cobalt { background: #0755b5; color: #f4f2e8; }
    .android-mask.bg-dark { background: #0b0e14; color: #f4f2e8; }
    .android-mask.bg-light { background: #f4f2e8; color: #11151b; }
    .android-mask.bg-mono33 { background: #dce2ec; color: #1a2638; }
    .android-mask svg { width: 48px; height: 48px; }
    .android-safe-ring {
      position: absolute;
      width: 61.1%; /* 66 / 108 */
      height: 61.1%;
      border-radius: 50%;
      border: 1.5px dashed var(--safe-line);
      pointer-events: none;
      opacity: 0;
      transition: opacity 160ms var(--ease);
    }
    body.show-safe .android-safe-ring { opacity: 1; }
    .android-label { font-size: 12px; font-weight: 600; }
    .android-sub { font-family: var(--font-mono); font-size: 10px; color: var(--muted); }

    /* 04 Colors & WCAG */
    .ratio-strip {
      display: grid;
      grid-template-columns: repeat(4, minmax(0, 1fr));
      border-left: 1px solid var(--border);
      border-top: 1px solid var(--border);
      margin-bottom: 20px;
    }
    .ratio-cell {
      border-right: 1px solid var(--border);
      border-bottom: 1px solid var(--border);
      padding: 12px 14px;
      background: var(--surface);
      display: flex;
      align-items: center;
      gap: 12px;
    }
    .ratio-sample {
      width: 38px;
      height: 38px;
      display: grid;
      place-items: center;
      font-family: var(--font-display);
      font-weight: 700;
      font-size: 16px;
      flex-shrink: 0;
      border: 1px solid rgba(128, 128, 128, 0.25);
    }
    .ratio-val { font-family: var(--font-mono); font-size: 12px; font-weight: 500; }
    .ratio-val span { font-size: 10px; color: var(--muted); margin-left: 4px; }
    .ratio-label { font-size: 11px; color: var(--muted); }

    .token-cols {
      display: grid;
      grid-template-columns: repeat(2, minmax(0, 1fr));
      border: 1px solid var(--border);
    }
    .token-col { min-width: 0; }
    .token-col.light { background: #f4f2e8; color: #11151b; border-right: 1px solid var(--border); }
    .token-col.dark { background: #0b0e14; color: #f4f2e8; }
    .token-col-head {
      padding: 12px 18px;
      border-bottom: 1px solid rgba(128, 128, 128, 0.22);
      display: flex;
      justify-content: space-between;
      align-items: center;
      font-family: var(--font-mono);
      font-size: 11px;
      text-transform: uppercase;
      letter-spacing: 0.06em;
    }
    .swatch-row {
      width: 100%;
      border: 0;
      border-bottom: 1px solid rgba(128, 128, 128, 0.16);
      padding: 11px 18px;
      display: grid;
      grid-template-columns: 36px minmax(0, 1fr) auto;
      align-items: center;
      gap: 14px;
      text-align: left;
    }
    .swatch-row:last-child { border-bottom: 0; }
    .swatch-row:hover { background: rgba(128, 128, 128, 0.08); }
    .swatch-chip {
      width: 36px;
      height: 36px;
      border: 1px solid rgba(128, 128, 128, 0.3);
      display: block;
    }
    .swatch-meta { display: flex; flex-direction: column; min-width: 0; }
    .swatch-name { font-size: 13px; font-weight: 600; display: flex; flex-wrap: wrap; align-items: baseline; gap: 8px; }
    .swatch-role { font-size: 11px; font-weight: 400; opacity: 0.68; }
    .swatch-code { font-family: var(--font-mono); font-size: 11px; opacity: 0.72; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .swatch-wcag { text-align: right; display: flex; flex-direction: column; align-items: flex-end; gap: 2px; }
    .wcag-pill {
      font-family: var(--font-mono);
      font-size: 10px;
      padding: 2px 6px;
      border: 1px solid currentColor;
      opacity: 0.85;
      white-space: nowrap;
    }
    .wcag-pill.decor { opacity: 0.62; border-style: dashed; }
    .wcag-note { font-family: var(--font-mono); font-size: 9.5px; opacity: 0.6; }

    .usage-note {
      margin-top: 14px;
      padding: 12px 16px;
      border: 1px solid var(--border);
      background: var(--surface);
      font-size: 12.5px;
      color: var(--muted);
      display: flex;
      flex-wrap: wrap;
      justify-content: space-between;
      gap: 10px;
    }
    .usage-note strong { color: var(--ink); }

    /* 05 Typography */
    .type-pair {
      display: grid;
      grid-template-columns: repeat(2, minmax(0, 1fr));
      border: 1px solid var(--border);
    }
    .type-panel { padding: 26px 28px; display: flex; flex-direction: column; gap: 22px; }
    .type-panel.light { background: #faf8f1; color: #11151b; border-right: 1px solid var(--border); }
    .type-panel.dark { background: #121722; color: #f4f2e8; }
    .type-label {
      font-family: var(--font-mono);
      font-size: 10.5px;
      letter-spacing: 0.06em;
      text-transform: uppercase;
      opacity: 0.66;
      display: flex;
      justify-content: space-between;
      border-bottom: 1px solid rgba(128, 128, 128, 0.2);
      padding-bottom: 6px;
      margin-bottom: 10px;
    }
    .type-h1 {
      font-family: var(--font-display);
      font-weight: 700;
      font-size: clamp(28px, 3vw, 38px);
      line-height: 1.03;
      letter-spacing: -0.036em;
      margin: 0 0 8px;
    }
    .type-h2 {
      font-family: var(--font-display);
      font-weight: 600;
      font-size: 20px;
      letter-spacing: -0.025em;
      margin: 0;
      opacity: 0.85;
    }
    .type-prose {
      margin: 0;
      font-family: var(--font-sans);
      font-size: 14px;
      line-height: 1.62;
      max-width: 58ch;
      opacity: 0.88;
    }
    .type-mono-box {
      font-family: var(--font-mono);
      font-size: 12px;
      line-height: 1.65;
      padding: 14px 16px;
      border: 1px solid rgba(128, 128, 128, 0.24);
      margin: 0;
      overflow-x: auto;
    }
    .type-panel.light .type-mono-box { background: #ece9dc; }
    .type-panel.dark .type-mono-box { background: #181f2d; }
    .type-panel.light.cb .accent-tok { color: #0755b5; }
    .type-panel.dark.cb .accent-tok { color: #559bff; }
    .type-foot {
      margin-top: 12px;
      display: flex;
      flex-wrap: wrap;
      justify-content: space-between;
      gap: 12px;
      font-family: var(--font-mono);
      font-size: 11px;
      color: var(--muted);
    }

    /* 06 Conduit Motif Board */
    .motif-grid {
      display: grid;
      grid-template-columns: repeat(3, minmax(0, 1fr));
      border: 1px solid var(--border);
    }
    .motif-card {
      position: relative;
      overflow: hidden;
      min-height: 220px;
      padding: 20px 22px;
      display: flex;
      flex-direction: column;
      justify-content: space-between;
      border-right: 1px solid var(--border);
    }
    .motif-card:last-child { border-right: 0; }
    .motif-card.light { background: #f4f2e8; color: #11151b; }
    .motif-card.dark { background: #0b0e14; color: #f4f2e8; }
    .motif-card.cobalt { background: #0755b5; color: #f4f2e8; }
    .motif-card .motif-layer { width: 105%; height: 118%; right: -14%; }
    .motif-card.light .motif-layer { color: #11151b; opacity: 0.11; }
    .motif-card.dark .motif-layer { color: #f4f2e8; opacity: 0.12; }
    .motif-card.cobalt .motif-layer { color: #f4f2e8; opacity: 0.16; }
    body.cobalt-peek .motif-card.light .motif-layer { color: #0755b5; opacity: 0.15; }
    body.cobalt-peek .motif-card.dark .motif-layer { color: #559bff; opacity: 0.17; }
    .motif-card-top { position: relative; z-index: 1; font-family: var(--font-mono); font-size: 10.5px; text-transform: uppercase; letter-spacing: 0.06em; opacity: 0.72; }
    .motif-card-bot { position: relative; z-index: 1; }
    .motif-card-bot strong { display: block; font-family: var(--font-display); font-size: 18px; letter-spacing: -0.02em; }
    .motif-card-bot span { font-size: 12px; opacity: 0.78; }

    /* 07 Reference Lineage */
    .refs-grid {
      display: grid;
      grid-template-columns: repeat(4, minmax(0, 1fr));
      border-left: 1px solid var(--border);
      border-top: 1px solid var(--border);
      background: var(--surface);
    }
    .ref-card {
      border-right: 1px solid var(--border);
      border-bottom: 1px solid var(--border);
      display: flex;
      flex-direction: column;
    }
    .ref-img-wrap {
      aspect-ratio: 4 / 3;
      background: var(--surface-alt);
      overflow: hidden;
      border-bottom: 1px solid var(--border);
    }
    .ref-img-wrap img { width: 100%; height: 100%; object-fit: cover; display: block; }
    .ref-body { padding: 14px 16px; display: flex; flex-direction: column; gap: 5px; }
    .ref-file { font-family: var(--font-mono); font-size: 10.5px; color: var(--muted); }
    .ref-body strong { font-size: 13px; font-weight: 600; }
    .ref-body p { margin: 0; font-size: 12px; color: var(--muted); line-height: 1.48; }

    /* 08 Do / Don't */
    .dodont-grid {
      display: grid;
      grid-template-columns: repeat(4, minmax(0, 1fr));
      border-left: 1px solid var(--border);
      border-top: 1px solid var(--border);
      background: var(--surface);
    }
    .dd-card {
      border-right: 1px solid var(--border);
      border-bottom: 1px solid var(--border);
      display: flex;
      flex-direction: column;
    }
    .dd-stage {
      height: 118px;
      display: grid;
      place-items: center;
      border-bottom: 1px solid var(--border);
      background: var(--surface-alt);
      position: relative;
      overflow: hidden;
    }
    .dd-badge {
      position: absolute;
      top: 8px;
      left: 8px;
      font-family: var(--font-mono);
      font-size: 10px;
      font-weight: 500;
      padding: 2px 6px;
      letter-spacing: 0.05em;
    }
    .dd-card.is-do .dd-badge { background: #0755b5; color: #f4f2e8; }
    .dd-card.is-dont .dd-badge { background: #b42318; color: #ffffff; }
    .dd-body { padding: 12px 14px; font-size: 12px; color: var(--muted); }
    .dd-body strong { display: block; color: var(--ink); font-size: 12.5px; margin-bottom: 2px; }

    .dd-grad {
      background: linear-gradient(135deg, #2563eb, #a855f7, #ec4899);
      width: 64px; height: 64px;
      display: grid; place-items: center;
      border-radius: 16px;
      box-shadow: 0 8px 24px rgba(168, 85, 247, 0.55);
      color: #fff;
    }
    .dd-stretched svg { width: 84px; height: 42px; color: var(--ink); }
    .dd-shadow svg {
      width: 54px; height: 54px; color: var(--cobalt);
      filter: drop-shadow(0 0 10px #559bff) drop-shadow(0 6px 8px rgba(0, 0, 0, 0.45));
    }
    .dd-badcontrast {
      background: #f4f2e8;
      width: 100%; height: 100%;
      display: grid; place-items: center;
      color: #559bff;
    }
    .dd-cluttered {
      background: #0b0e14;
      width: 52px; height: 52px;
      border-radius: 10px;
      position: relative;
      display: grid; place-items: center;
      overflow: hidden;
      color: #f4f2e8;
    }

    /* Toast */
    .toast {
      position: fixed;
      bottom: 20px;
      left: 50%;
      transform: translateX(-50%) translateY(16px);
      background: var(--ink);
      color: var(--bg);
      font-family: var(--font-mono);
      font-size: 12px;
      padding: 8px 14px;
      opacity: 0;
      pointer-events: none;
      transition: opacity 160ms var(--ease), transform 160ms var(--ease);
      z-index: 80;
    }
    .toast.show { opacity: 1; transform: translateX(-50%) translateY(0); }

    @media (max-width: 1120px) {
      .cover-header, .anatomy-grid, .token-cols, .type-pair { grid-template-columns: 1fr; }
      .spec-strip { border-left: 0; padding-left: 0; border-top: 1px solid var(--border); padding-top: 14px; }
      .anatomy-canvas, .token-col.light, .type-panel.light { border-right: 0; border-bottom: 1px solid var(--border); }
      .hero-pair { grid-template-columns: 1fr; }
      .hero-card.light { border-right: 0; border-bottom: 1px solid var(--border); }
      .span-8, .span-4, .span-6 { grid-column: span 12; }
      .ratio-strip, .refs-grid, .dodont-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
      .motif-grid { grid-template-columns: 1fr; }
      .motif-card { border-right: 0; border-bottom: 1px solid var(--border); }
      .motif-card:last-child { border-bottom: 0; }
      .android-row { grid-template-columns: repeat(3, minmax(0, 1fr)); }
    }
    @media (max-width: 680px) {
      main { padding: 0 14px; }
      .topbar { padding: 10px 14px; }
      .ratio-strip, .refs-grid, .dodont-grid { grid-template-columns: 1fr; }
      .android-row { grid-template-columns: repeat(2, minmax(0, 1fr)); }
      .geom-specs { grid-template-columns: 1fr; }
    }
    @media print {
      .topbar, .toast { display: none; }
      body { padding-bottom: 0; }
      .board-section { break-inside: avoid; }
    }
  </style>
</head>
<body class="cobalt-peek">
  <header class="topbar">
    <a class="top-brand" href="#top" aria-label="Lomus Brand Board top">
      <svg viewBox="0 0 100 100" fill="currentColor" aria-hidden="true">__MARK_1A__</svg>
      <span class="top-word">Lomus</span>
      <span class="top-divider" aria-hidden="true"></span>
      <span class="top-meta">BRAND BOARD · #151</span>
    </a>
    <div class="top-controls">
      <div class="seg" role="group" aria-label="Page polarity">
        <button type="button" data-mode="light" aria-pressed="true">Mono Light</button>
        <button type="button" data-mode="dark" aria-pressed="false">Mono Dark</button>
      </div>
      <button type="button" class="pill-btn" id="cobalt-toggle" aria-pressed="true">
        <span class="swatch-dot" aria-hidden="true"></span>Cobalt Peek
      </button>
      <button type="button" class="pill-btn" id="safe-toggle" aria-pressed="false">Safe Zones</button>
      <a class="pill-btn" href="BRAND_SHEET.md">BRAND_SHEET.md</a>
      <a class="pill-btn" href="wordmark-lab.html">Wordmark Lab</a>
      <a class="pill-btn" href="index.html">12-Mark Studio</a>
    </div>
  </header>

  <main id="top">
    <!-- 01 COVER -->
    <section class="board-section" aria-labelledby="cover-title">
      <div class="cover-header">
        <div>
          <div class="cover-eyebrow">Final Identity Specification · Wayfinder Ticket <strong>#151</strong> · Locked for <strong>#152</strong></div>
          <h1 class="cover-h1" id="cover-title">Lomus Brand Mood Board</h1>
          <p class="cover-sub">
            Sculptural flat monochrome built around <strong>1A (Pinch L)</strong>, <strong>Funnel Display</strong>, and the <strong>Tri-Device Conduit</strong> motif — running co-equal <strong>Mono Light</strong> and <strong>Mono Dark</strong> polarities with subtle <strong>Cobalt Peek</strong>.
          </p>
        </div>
        <div class="spec-strip">
          <div><span>Mark</span><strong>1A · Pinch L (single-ink SVG)</strong></div>
          <div><span>Wordmark</span><strong>Funnel Display 700 · -0.036em · “Lomus”</strong></div>
          <div><span>Lockup Gap</span><strong>14px @ 40px wordmark / 46px mark</strong></div>
          <div><span>Motif</span><strong>Tri-Device Conduit (never in icons)</strong></div>
          <div><span>Production Rule</span><strong>Outline wordmark to pure SVG paths</strong></div>
          <div><span>Fonts (OFL-1.1)</span><strong>Funnel Display · Inter · IBM Plex Mono</strong></div>
        </div>
      </div>

      <div class="hero-pair">
        <article class="hero-card light">
          <svg class="motif-layer" viewBox="0 0 600 320" preserveAspectRatio="xMaxYMid slice" aria-hidden="true">__MOTIF_CONDUIT__</svg>
          <div class="hero-chip"><span>Mono Light · #f4f2e8</span><span class="cobalt-label">Accent #0755b5</span></div>
          <div class="hero-center">
            <div class="hero-lock">
              <svg class="hero-mark" viewBox="0 0 100 100" fill="currentColor" aria-hidden="true">__MARK_1A__</svg>
              <span class="wm hero-word">Lomus</span>
            </div>
            <p class="hero-tagline">Your music, bit-exact across every device.</p>
          </div>
          <div class="hero-foot">SVG MARK 1A · FUNNEL DISPLAY 700 · TRI-DEVICE CONDUIT</div>
        </article>

        <article class="hero-card dark">
          <svg class="motif-layer" viewBox="0 0 600 320" preserveAspectRatio="xMaxYMid slice" aria-hidden="true">__MOTIF_CONDUIT__</svg>
          <div class="hero-chip"><span>Mono Dark · #0b0e14</span><span class="cobalt-label">Accent #559bff</span></div>
          <div class="hero-center">
            <div class="hero-lock">
              <svg class="hero-mark" viewBox="0 0 100 100" fill="currentColor" aria-hidden="true">__MARK_1A__</svg>
              <span class="wm hero-word">Lomus</span>
            </div>
            <p class="hero-tagline">Your music, bit-exact across every device.</p>
          </div>
          <div class="hero-foot">SVG MARK 1A · FUNNEL DISPLAY 700 · TRI-DEVICE CONDUIT</div>
        </article>
      </div>
    </section>

    <!-- 02 ANATOMY & SCALE LADDER -->
    <section class="board-section" aria-labelledby="anatomy-title">
      <div class="sec-head">
        <div>
          <div class="sec-kicker"><span class="idx">02</span> / Locked Mark Anatomy</div>
          <h2 class="sec-title" id="anatomy-title">1A (Pinch L) — Construction &amp; Optical Ladder</h2>
        </div>
        <p class="sec-desc">Exact single-ink two-path geometry from <code>svg/marks/1a-pinch-l.svg</code>. Rounded stem warmth meets the detached right foot at one exact tangent pinch node <code>(60, 62)</code>.</p>
      </div>

      <div class="anatomy-grid">
        <div class="anatomy-canvas">
          <div class="grid-stage">
            <svg class="grid-svg" viewBox="-20 -20 140 140" role="img" aria-label="1A Pinch L construction grid showing bounding box 11 to 89 by 13 to 88 and tangent pinch at 60, 62">
              <!-- Subtle 10-unit grid -->
              <g stroke="currentColor" opacity="0.11" stroke-width="0.45">
                <line x1="0" y1="0" x2="100" y2="0"/><line x1="0" y1="20" x2="100" y2="20"/>
                <line x1="0" y1="40" x2="100" y2="40"/><line x1="0" y1="60" x2="100" y2="60"/>
                <line x1="0" y1="80" x2="100" y2="80"/><line x1="0" y1="100" x2="100" y2="100"/>
                <line x1="0" y1="0" x2="0" y2="100"/><line x1="20" y1="0" x2="20" y2="100"/>
                <line x1="40" y1="0" x2="40" y2="100"/><line x1="60" y1="0" x2="60" y2="100"/>
                <line x1="80" y1="0" x2="80" y2="100"/><line x1="100" y1="0" x2="100" y2="100"/>
              </g>
              <!-- 100x100 viewBox frame -->
              <rect x="0" y="0" width="100" height="100" fill="none" stroke="currentColor" opacity="0.34" stroke-width="0.65" stroke-dasharray="2.5 2.5"/>
              <!-- Clearspace guide box (visible bounds + ~0.2x inner preview note) -->
              <rect x="-12" y="-12" width="124" height="124" fill="none" stroke="#d93f0b" opacity="0.45" stroke-width="0.65" stroke-dasharray="3 2.5"/>
              <!-- Tight visual bounds -->
              <rect x="11" y="13" width="78" height="75" fill="none" stroke="currentColor" opacity="0.38" stroke-width="0.55"/>
              <!-- Mark 1A -->
              <g class="grid-mark-fill">__MARK_1A__</g>
              <!-- Pinch node highlight -->
              <circle cx="60" cy="62" r="2.7" fill="#d93f0b"/>
              <circle cx="60" cy="62" r="6" fill="none" stroke="#d93f0b" stroke-width="0.7" stroke-dasharray="1.8 1.5"/>
              <line x1="63.5" y1="57" x2="72" y2="38" stroke="#d93f0b" stroke-width="0.65"/>
              <text x="72" y="34.5" fill="#d93f0b" font-family="IBM Plex Mono, monospace" font-size="4.3" font-weight="500" text-anchor="middle">pinch (60, 62)</text>
              <!-- Dimensions -->
              <text x="50" y="-4" fill="currentColor" opacity="0.6" font-family="IBM Plex Mono, monospace" font-size="4" text-anchor="middle">viewBox 0 0 100 100</text>
              <text x="50" y="96.5" fill="currentColor" opacity="0.6" font-family="IBM Plex Mono, monospace" font-size="4" text-anchor="middle">w = 78 (x: 11–89) · h = 75 (y: 13–88)</text>
              <text x="50" y="109.5" fill="#d93f0b" opacity="0.86" font-family="IBM Plex Mono, monospace" font-size="3.6" text-anchor="middle">clearspace: ≥ 0.5× mark width on all sides</text>
            </svg>
          </div>
          <div class="anatomy-caption">
            <span>Optical Center: (50, 50.5)</span>
            <span>Paths: 2 · Single-ink · Zero clipPaths</span>
          </div>
        </div>

        <div class="anatomy-right">
          <div class="geom-specs">
            <div class="geom-item"><span>Stem Thickness</span><strong>24 units (x: 11 → 35)</strong></div>
            <div class="geom-item"><span>Right Foot</span><strong>29 × 26 units (x: 60–89, y: 62–88)</strong></div>
            <div class="geom-item"><span>Corner Radii</span><strong>r=8 stem · r=13 bottom-left · r=7 foot</strong></div>
            <div class="geom-item"><span>Tangent Node</span><strong>Exact kiss at (60, 62) — never gap/weld</strong></div>
            <div class="geom-item"><span>Minimum Digital Size</span><strong>16px mark · 112px horizontal lockup</strong></div>
            <div class="geom-item"><span>Clearspace Rule</span><strong>≥ 0.5× mark width on all 4 sides</strong></div>
          </div>

          <div class="ladder-stack">
            <div class="ladder-strip light">
              <div class="ls-label">Mono Light<br/>#11151b / #0755b5</div>
              <div class="ladder-items" data-ladder="light"></div>
            </div>
            <div class="ladder-strip dark">
              <div class="ls-label">Mono Dark<br/>#f4f2e8 / #559bff</div>
              <div class="ladder-items" data-ladder="dark"></div>
            </div>
            <div class="ladder-strip cobalt">
              <div class="ls-label">Cobalt Band<br/>#f4f2e8 on #0755b5</div>
              <div class="ladder-items" data-ladder="cobalt"></div>
            </div>
          </div>
        </div>
      </div>
    </section>

    <!-- 03 LOCKUP & SURFACE SUITE -->
    <section class="board-section" aria-labelledby="suite-title">
      <div class="sec-head">
        <div>
          <div class="sec-kicker"><span class="idx">03</span> / Lockup &amp; Surface Suite</div>
          <h2 class="sec-title" id="suite-title">Horizontal, Stacked, Web, README, OG &amp; Android</h2>
        </div>
        <p class="sec-desc">Toggle <strong>Safe Zones</strong> above to inspect the 14px gap ratio, clearspace perimeter, and Android <code>66dp</code> safe circle inside the <code>108dp</code> adaptive canvas.</p>
      </div>

      <div class="suite-grid">
        <div class="suite-cell span-8">
          <div class="cell-head"><span>Horizontal Primary Lockup</span><span>46px mark : 14px gap : 40px Funnel Display 700 (-0.036em)</span></div>
          <div class="horiz-lock-stage">
            <div class="measure-lock">
              <svg viewBox="0 0 100 100" fill="currentColor" aria-hidden="true">__MARK_1A__</svg>
              <span class="measure-gap" aria-hidden="true"></span>
              <span class="wm">Lomus</span>
            </div>
          </div>
        </div>

        <div class="suite-cell span-4">
          <div class="cell-head"><span>Stacked 1:1 Lockup</span><span>Avatar / Badge</span></div>
          <div class="stacked-stage">
            <div class="stacked-lock">
              <svg viewBox="0 0 100 100" fill="currentColor" aria-hidden="true">__MARK_1A__</svg>
              <span class="wm">Lomus</span>
            </div>
          </div>
        </div>

        <div class="suite-cell span-6">
          <div class="cell-head"><span>Favicons &amp; Navbar Context Previews</span><span>16/32px · 22px nav mark</span></div>
          <div class="nav-stack">
            <div class="favicon-strip">
              <div class="fav-item">
                <span class="fav-chip cobalt" style="width:20px;height:20px;"><svg viewBox="0 0 100 100" fill="currentColor" style="width:14px;height:14px;" aria-hidden="true">__MARK_1A__</svg></span>
                <span class="fav-label">16px</span>
              </div>
              <div class="fav-item">
                <span class="fav-chip dark" style="width:32px;height:32px;"><svg viewBox="0 0 100 100" fill="currentColor" style="width:22px;height:22px;" aria-hidden="true">__MARK_1A__</svg></span>
                <span class="fav-label">32px</span>
              </div>
              <div class="fav-item">
                <span class="fav-chip light" style="width:32px;height:32px;"><svg viewBox="0 0 100 100" fill="currentColor" style="width:22px;height:22px;" aria-hidden="true">__MARK_1A__</svg></span>
                <span class="fav-label">svg</span>
              </div>
              <div class="mock-tab">
                <svg viewBox="0 0 100 100" fill="currentColor" aria-hidden="true">__MARK_1A__</svg>
                <span>Lomus — Local Sync</span>
              </div>
            </div>
            <div class="mock-nav light cb">
              <div class="mock-nav-brand">
                <svg viewBox="0 0 100 100" fill="currentColor" aria-hidden="true">__MARK_1A__</svg>
                <span class="wm">Lomus</span>
              </div>
              <div class="mock-nav-links"><span>Docs</span><span>Releases</span><span class="mock-nav-pill">v0.1</span></div>
            </div>
            <div class="mock-nav dark cb">
              <div class="mock-nav-brand">
                <svg viewBox="0 0 100 100" fill="currentColor" aria-hidden="true">__MARK_1A__</svg>
                <span class="wm">Lomus</span>
              </div>
              <div class="mock-nav-links"><span>Docs</span><span>Releases</span><span class="mock-nav-pill">v0.1</span></div>
            </div>
            <div class="mock-nav cobalt">
              <div class="mock-nav-brand">
                <svg viewBox="0 0 100 100" fill="currentColor" aria-hidden="true">__MARK_1A__</svg>
                <span class="wm">Lomus</span>
              </div>
              <div class="mock-nav-links"><span>Docs</span><span>Releases</span><span class="mock-nav-pill">v0.1</span></div>
            </div>
          </div>
        </div>

        <div class="suite-cell span-6">
          <div class="cell-head"><span>GitHub README &lt;picture&gt; Banners</span><span>Light + Dark automatic swap</span></div>
          <div class="readme-pair">
            <div class="readme-banner light">
              <svg class="motif-layer" viewBox="0 0 600 320" preserveAspectRatio="xMaxYMid slice" aria-hidden="true">__MOTIF_CONDUIT__</svg>
              <div class="rb-lock">
                <svg class="rb-mark" viewBox="0 0 100 100" fill="currentColor" aria-hidden="true">__MARK_1A__</svg>
                <span class="wm rb-word">Lomus</span>
              </div>
              <p class="rb-tag">Your music, bit-exact across every device.</p>
            </div>
            <div class="readme-banner dark">
              <svg class="motif-layer" viewBox="0 0 600 320" preserveAspectRatio="xMaxYMid slice" aria-hidden="true">__MOTIF_CONDUIT__</svg>
              <div class="rb-lock">
                <svg class="rb-mark" viewBox="0 0 100 100" fill="currentColor" aria-hidden="true">__MARK_1A__</svg>
                <span class="wm rb-word">Lomus</span>
              </div>
              <p class="rb-tag">Your music, bit-exact across every device.</p>
            </div>
          </div>
        </div>

        <div class="suite-cell span-6">
          <div class="cell-head"><span>Open Graph Share Card</span><span>1200 × 630 ratio</span></div>
          <div class="og-card">
            <svg class="motif-layer" viewBox="0 0 600 320" preserveAspectRatio="xMaxYMid slice" aria-hidden="true">__MOTIF_CONDUIT__</svg>
            <div class="og-kicker">LINUX · WINDOWS · ANDROID</div>
            <div class="og-main">
              <div class="og-lock">
                <svg class="og-mark" viewBox="0 0 100 100" fill="currentColor" aria-hidden="true">__MARK_1A__</svg>
                <span class="wm og-word">Lomus</span>
              </div>
              <p class="og-tag">Your music, bit-exact across every device.</p>
            </div>
            <div class="og-foot">
              <span>github.com/Owaisshaikh11/lomus</span>
              <span>LOSSLESS · LOCAL-FIRST · OFFLINE</span>
            </div>
          </div>
        </div>

        <div class="suite-cell span-6">
          <div class="cell-head"><span>Android Adaptive Icon Suite</span><span>108dp canvas · 66dp safe circle</span></div>
          <div class="android-row">
            <div class="android-item">
              <div class="android-mask circle bg-cobalt">
                <svg viewBox="0 0 100 100" fill="currentColor" aria-hidden="true">__MARK_1A__</svg>
                <span class="android-safe-ring" aria-hidden="true"></span>
              </div>
              <span class="android-label">Circle</span>
              <span class="android-sub">#0755b5 bg</span>
            </div>
            <div class="android-item">
              <div class="android-mask squircle bg-dark">
                <svg viewBox="0 0 100 100" fill="currentColor" aria-hidden="true">__MARK_1A__</svg>
                <span class="android-safe-ring" aria-hidden="true"></span>
              </div>
              <span class="android-label">Squircle</span>
              <span class="android-sub">#0b0e14 bg</span>
            </div>
            <div class="android-item">
              <div class="android-mask rounded bg-cobalt">
                <svg viewBox="0 0 100 100" fill="currentColor" aria-hidden="true">__MARK_1A__</svg>
                <span class="android-safe-ring" aria-hidden="true"></span>
              </div>
              <span class="android-label">Rounded Sq</span>
              <span class="android-sub">#0755b5 bg</span>
            </div>
            <div class="android-item">
              <div class="android-mask circle bg-light">
                <svg viewBox="0 0 100 100" fill="currentColor" aria-hidden="true">__MARK_1A__</svg>
                <span class="android-safe-ring" aria-hidden="true"></span>
              </div>
              <span class="android-label">Light Alt</span>
              <span class="android-sub">#f4f2e8 bg</span>
            </div>
            <div class="android-item">
              <div class="android-mask circle bg-mono33">
                <svg viewBox="0 0 100 100" fill="currentColor" aria-hidden="true">__MARK_1A__</svg>
                <span class="android-safe-ring" aria-hidden="true"></span>
              </div>
              <span class="android-label">API 33+ Mono</span>
              <span class="android-sub">System tint</span>
            </div>
          </div>
          <p style="margin:0;font-size:11.5px;color:var(--muted);">No <code>Tri-Device Conduit</code> inside app icons or favicons. All vector drawables stay single-path flat silhouettes inside the <code>66dp</code> safe circle.</p>
        </div>
      </div>
    </section>

    <!-- 04 COLOR & POLARITY TOKENS -->
    <section class="board-section" aria-labelledby="color-title">
      <div class="sec-head">
        <div>
          <div class="sec-kicker"><span class="idx">04</span> / Color &amp; Polarity Tokens</div>
          <h2 class="sec-title" id="color-title">Mono Light, Mono Dark &amp; Subtle Cobalt Peek</h2>
        </div>
        <p class="sec-desc">Exact WCAG 2.1 contrast ratios computed in Python at build time. Click any swatch row to copy its hex/rgba value.</p>
      </div>

      <div class="ratio-strip">
        __KEY_RATIOS__
      </div>

      <div class="token-cols">
        <div class="token-col light">
          <div class="token-col-head"><span>Mono Light Tokens</span><span>Cobalt Peek #0755b5</span></div>
          __LIGHT_SWATCHES__
        </div>
        <div class="token-col dark">
          <div class="token-col-head"><span>Mono Dark Tokens</span><span>Cobalt Peek #559bff</span></div>
          __DARK_SWATCHES__
        </div>
      </div>

      <div class="usage-note">
        <div><strong>Keep monochrome:</strong> prose, /docs copy, wordmark letters, 1px grid rules, API 33+ themed icons, legal/footer metadata.</div>
        <div><strong>Subtle Cobalt Peek:</strong> mark beside mono wordmark, active tabs/toggles, inline links, focus rings, faint Conduit tint.</div>
      </div>
    </section>

    <!-- 05 TYPOGRAPHY SPECIMEN -->
    <section class="board-section" aria-labelledby="type-title">
      <div class="sec-head">
        <div>
          <div class="sec-kicker"><span class="idx">05</span> / Ecosystem Typography (100% SIL OFL-1.1)</div>
          <h2 class="sec-title" id="type-title">Funnel Display · Inter · IBM Plex Mono</h2>
        </div>
        <p class="sec-desc">Production lockup SVGs outline <code>Lomus</code> in Funnel Display 700 (-0.036em) to pure vector paths for zero font dependency.</p>
      </div>

      <div class="type-pair">
        <div class="type-panel light cb">
          <div>
            <div class="type-label"><span>Funnel Display · 700 / 600</span><span>Mono Light</span></div>
            <h3 class="type-h1">Your music, bit-exact across every device.</h3>
            <p class="type-h2">Calm multi-device library sync without cloud lock-in.</p>
          </div>
          <div>
            <div class="type-label"><span>Inter · 400–700</span><span>Body &amp; UI</span></div>
            <p class="type-prose">
              Each <strong>Device</strong> mirrors the same flat <strong>Library Root</strong> of <strong>Playlist</strong> folders. Every <strong>Track</strong> identity lives in the <strong>Catalog</strong> with explicit <strong>Playlist Memberships</strong>, durable <strong>Tombstones</strong> for deletions, and auditable <strong>Sync Conflicts</strong> when offline edits collide inside a <strong>Sync Session</strong>.
            </p>
          </div>
          <div>
            <div class="type-label"><span>IBM Plex Mono · 400 / 500</span><span>CLI &amp; Metadata</span></div>
            <pre class="type-mono-box"><span class="accent-tok">$ lomus sync --dry-run</span>
  Device       linux-desk  · Catalog rev 482
  Library Root ~/Music     · 412 Tracks · 9 Playlists
  Tombstones   3 pending   · Sync Conflicts: 0</pre>
          </div>
        </div>

        <div class="type-panel dark cb">
          <div>
            <div class="type-label"><span>Funnel Display · 700 / 600</span><span>Mono Dark</span></div>
            <h3 class="type-h1">Your music, bit-exact across every device.</h3>
            <p class="type-h2">Calm multi-device library sync without cloud lock-in.</p>
          </div>
          <div>
            <div class="type-label"><span>Inter · 400–700</span><span>Body &amp; UI</span></div>
            <p class="type-prose">
              Each <strong>Device</strong> mirrors the same flat <strong>Library Root</strong> of <strong>Playlist</strong> folders. Every <strong>Track</strong> identity lives in the <strong>Catalog</strong> with explicit <strong>Playlist Memberships</strong>, durable <strong>Tombstones</strong> for deletions, and auditable <strong>Sync Conflicts</strong> when offline edits collide inside a <strong>Sync Session</strong>.
            </p>
          </div>
          <div>
            <div class="type-label"><span>IBM Plex Mono · 400 / 500</span><span>CLI &amp; Metadata</span></div>
            <pre class="type-mono-box"><span class="accent-tok">$ lomus sync --dry-run</span>
  Device       android-ph  · Catalog rev 482
  Library Root /Music      · 412 Tracks · 9 Playlists
  Tombstones   3 pending   · Sync Conflicts: 0</pre>
          </div>
        </div>
      </div>

      <div class="type-foot">
        <span>Desktop TUI exception: retains baked <code>Monoton</code> 2×4 Unicode Braille wordmark (unchanged).</span>
        <span id="font-status">Checking Google Fonts…</span>
      </div>
    </section>

    <!-- 06 CONDUIT MOTIF BOARD -->
    <section class="board-section" aria-labelledby="motif-title">
      <div class="sec-head">
        <div>
          <div class="sec-kicker"><span class="idx">06</span> / Brand Graphic Motif</div>
          <h2 class="sec-title" id="motif-title">Tri-Device Conduit</h2>
        </div>
        <p class="sec-desc">3 bold <code>11px</code> primary Device tracks flanked by 8 fine <code>2px</code> concentric guide rails. Reserved strictly for spacious atmospheric surfaces — never inside favicons or app icons.</p>
      </div>

      <div class="motif-grid">
        <div class="motif-card light">
          <svg class="motif-layer" viewBox="0 0 600 320" preserveAspectRatio="xMaxYMid slice" aria-hidden="true">__MOTIF_CONDUIT__</svg>
          <div class="motif-card-top">Light Canvas · Opacity 0.07–0.15</div>
          <div class="motif-card-bot">
            <strong>Landing Hero &amp; /docs</strong>
            <span>Soft edge crop in Ink #11151b or Cobalt Peek #0755b5</span>
          </div>
        </div>
        <div class="motif-card dark">
          <svg class="motif-layer" viewBox="0 0 600 320" preserveAspectRatio="xMaxYMid slice" aria-hidden="true">__MOTIF_CONDUIT__</svg>
          <div class="motif-card-top">Dark Canvas · Opacity 0.08–0.17</div>
          <div class="motif-card-bot">
            <strong>OG Cards &amp; Dark README</strong>
            <span>Quiet parallel rhythm in #f4f2e8 or Cobalt Peek #559bff</span>
          </div>
        </div>
        <div class="motif-card cobalt">
          <svg class="motif-layer" viewBox="0 0 600 320" preserveAspectRatio="xMaxYMid slice" aria-hidden="true">__MOTIF_CONDUIT__</svg>
          <div class="motif-card-top">Cobalt Band · Opacity 0.12–0.18</div>
          <div class="motif-card-bot">
            <strong>Feature Callout Headers</strong>
            <span>Crisp warm paper tracks #f4f2e8 over solid #0755b5</span>
          </div>
        </div>
      </div>
    </section>

    <!-- 07 REFERENCE LINEAGE -->
    <section class="board-section" aria-labelledby="refs-title">
      <div class="sec-head">
        <div>
          <div class="sec-kicker"><span class="idx">07</span> / Reference Lineage</div>
          <h2 class="sec-title" id="refs-title">How the 4 References Shaped the Locked System</h2>
        </div>
        <p class="sec-desc">Source inspiration images archived in <code>prototypes/lomus-brand-mark/refs/</code> from brief #150.</p>
      </div>

      <div class="refs-grid">
        <figure class="ref-card" style="margin:0;">
          <div class="ref-img-wrap"><img src="refs/01-soundaura.jpg" alt="Soundaura branding reference showing rounded tangent mark and curved parallel lines" /></div>
          <figcaption class="ref-body">
            <span class="ref-file">refs/01-soundaura.jpg</span>
            <strong>Primary DNA → 1A &amp; Conduit</strong>
            <p>Chunky rounded mass meeting a crisp tangent pinch became 1A (Pinch L); parallel curving streams evolved into Tri-Device Conduit.</p>
          </figcaption>
        </figure>
        <figure class="ref-card" style="margin:0;">
          <div class="ref-img-wrap"><img src="refs/02-monochrome-grid.png" alt="Six monochrome geometric logo marks grid" /></div>
          <figcaption class="ref-body">
            <span class="ref-file">refs/02-monochrome-grid.png</span>
            <strong>Monochrome Discipline</strong>
            <p>Validated pure single-ink legibility, generous negative-space channels, and staggered parallel rhythm with zero color crutches.</p>
          </figcaption>
        </figure>
        <figure class="ref-card" style="margin:0;">
          <div class="ref-img-wrap"><img src="refs/03-luvi-wordmark.jpg" alt="LUVI dark geometric wordmark reference" /></div>
          <figcaption class="ref-body">
            <span class="ref-file">refs/03-luvi-wordmark.jpg</span>
            <strong>Dark Poise &amp; Tight Lockup</strong>
            <p>Informed our obsidian dark mode and tight tracking — translated into flat Funnel Display 700 (-0.036em) without the green glow.</p>
          </figcaption>
        </figure>
        <figure class="ref-card" style="margin:0;">
          <div class="ref-img-wrap"><img src="refs/04-folded-l.jpg" alt="Slanted folded L monogram reference" /></div>
          <figcaption class="ref-body">
            <span class="ref-file">refs/04-folded-l.jpg</span>
            <strong>Explored &amp; Compared</strong>
            <p>Inspired Family 3 (Cantilever / Tonearm Lock / Ribbon Fold); upright 1A won for crisper 16px favicon balance and rounded warmth.</p>
          </figcaption>
        </figure>
      </div>
    </section>

    <!-- 08 DO / DON'T -->
    <section class="board-section" style="border-bottom:0;" aria-labelledby="dd-title">
      <div class="sec-head">
        <div>
          <div class="sec-kicker"><span class="idx">08</span> / Guardrails &amp; Anti-Slop Checklist</div>
          <h2 class="sec-title" id="dd-title">Do / Don't Visual Rules</h2>
        </div>
        <p class="sec-desc">Zero gradients, shadows, glows, headphones, notes, play triangles, or cloud-sync arrows anywhere in Lomus's identity.</p>
      </div>

      <div class="dodont-grid">
        <div class="dd-card is-do">
          <div class="dd-stage" style="background:#f4f2e8;color:#11151b;">
            <span class="dd-badge">DO</span>
            <svg viewBox="0 0 100 100" fill="currentColor" style="width:52px;height:52px;color:#0755b5;" aria-hidden="true">__MARK_1A__</svg>
          </div>
          <div class="dd-body"><strong>Flat single-ink + subtle cobalt</strong>Exact unstroked 1A geometry on warm paper or obsidian.</div>
        </div>
        <div class="dd-card is-do">
          <div class="dd-stage" style="background:#0b0e14;color:#f4f2e8;">
            <span class="dd-badge">DO</span>
            <div style="display:inline-flex;align-items:center;gap:10px;">
              <svg viewBox="0 0 100 100" fill="currentColor" style="width:30px;height:30px;color:#559bff;" aria-hidden="true">__MARK_1A__</svg>
              <span class="wm" style="font-size:26px;">Lomus</span>
            </div>
          </div>
          <div class="dd-body"><strong>Preserve lockup proportions</strong>Funnel Display 700, -0.036em, ~0.304× mark-width gap, outlined in SVG exports.</div>
        </div>
        <div class="dd-card is-do">
          <div class="dd-stage" style="background:#faf8f1;color:#11151b;">
            <span class="dd-badge">DO</span>
            <div style="width:72px;height:72px;border:1px dashed rgba(217,63,11,0.75);display:grid;place-items:center;">
              <svg viewBox="0 0 100 100" fill="currentColor" style="width:34px;height:34px;" aria-hidden="true">__MARK_1A__</svg>
            </div>
          </div>
          <div class="dd-body"><strong>Respect ≥ 0.5× clearspace</strong>Keep text, borders, and Conduit tracks outside the breathing zone.</div>
        </div>
        <div class="dd-card is-dont">
          <div class="dd-stage">
            <span class="dd-badge">DON'T</span>
            <div class="dd-grad">
              <svg viewBox="0 0 100 100" fill="currentColor" style="width:38px;height:38px;" aria-hidden="true">__MARK_1A__</svg>
            </div>
          </div>
          <div class="dd-body"><strong>No gradients or glass blobs</strong>Keep icons flat monochrome or solid #0755b5 / #0b0e14.</div>
        </div>
        <div class="dd-card is-dont">
          <div class="dd-stage">
            <span class="dd-badge">DON'T</span>
            <div class="dd-shadow">
              <svg viewBox="0 0 100 100" fill="currentColor" aria-hidden="true">__MARK_1A__</svg>
            </div>
          </div>
          <div class="dd-body"><strong>No drop shadows or neon glows</strong>Never add blur filters, rim lighting, or outer strokes.</div>
        </div>
        <div class="dd-card is-dont">
          <div class="dd-stage">
            <span class="dd-badge">DON'T</span>
            <div class="dd-stretched">
              <svg viewBox="0 0 100 100" preserveAspectRatio="none" fill="currentColor" aria-hidden="true">__MARK_1A__</svg>
            </div>
          </div>
          <div class="dd-body"><strong>No stretching or distorting</strong>Lock 1:1 aspect ratio and preserve the exact (60, 62) pinch node.</div>
        </div>
        <div class="dd-card is-dont">
          <div class="dd-stage">
            <span class="dd-badge">DON'T</span>
            <div class="dd-cluttered">
              <svg viewBox="0 0 600 320" style="position:absolute;inset:0;width:100%;height:100%;color:#559bff;opacity:0.55;" aria-hidden="true">__MOTIF_CONDUIT__</svg>
              <svg viewBox="0 0 100 100" fill="currentColor" style="position:relative;width:30px;height:30px;" aria-hidden="true">__MARK_1A__</svg>
            </div>
          </div>
          <div class="dd-body"><strong>No Conduit inside icons</strong>Never place Tri-Device Conduit in favicons, avatars, or Android icons.</div>
        </div>
        <div class="dd-card is-dont">
          <div class="dd-stage" style="padding:0;">
            <span class="dd-badge">DON'T</span>
            <div class="dd-badcontrast">
              <span class="wm" style="font-size:24px;">Lomus #559bff</span>
            </div>
          </div>
          <div class="dd-body"><strong>No low-contrast cobalt swaps</strong>Never put #559bff on light paper (#f4f2e8); use #0755b5 on light.</div>
        </div>
      </div>
    </section>
  </main>

  <div class="toast" id="toast" role="status" aria-live="polite"></div>

  <script>
    const MARK_1A = __MARK_1A_JSON__;
    const SIZES = [16, 24, 32, 48, 96, 180];

    const params = new URLSearchParams(location.search);
    const state = {
      mode: params.get("mode") === "dark" ? "dark" : "light",
      cobaltPeek: params.get("cobalt") !== "0",
      safeZones: params.get("safe") === "1",
    };

    function renderLadders() {
      document.querySelectorAll("[data-ladder]").forEach((host) => {
        const kind = host.dataset.ladder;
        host.innerHTML = SIZES.map((sz) => {
          const disp = sz;
          const label = `${sz}px`;
          let color = "";
          if (kind === "light") color = state.cobaltPeek ? "#0755b5" : "#11151b";
          if (kind === "dark") color = state.cobaltPeek ? "#559bff" : "#f4f2e8";
          if (kind === "cobalt") color = "#f4f2e8";
          return `<div class="ladder-item">
            <div class="ladder-box" style="width:${disp}px;height:${disp}px;">
              <svg viewBox="0 0 100 100" fill="currentColor" style="width:${disp}px;height:${disp}px;color:${color};" aria-hidden="true">${MARK_1A}</svg>
            </div>
            <span>${label}</span>
          </div>`;
        }).join("");
      });
    }

    function applyState() {
      document.documentElement.dataset.mode = state.mode;
      document.body.classList.toggle("cobalt-peek", state.cobaltPeek);
      document.body.classList.toggle("show-safe", state.safeZones);

      document.querySelectorAll("button[data-mode]").forEach((b) => {
        b.setAttribute("aria-pressed", String(b.dataset.mode === state.mode));
      });
      document.getElementById("cobalt-toggle").setAttribute("aria-pressed", String(state.cobaltPeek));
      document.getElementById("safe-toggle").setAttribute("aria-pressed", String(state.safeZones));

      document.querySelectorAll(".hero-card .cobalt-label").forEach((el, i) => {
        el.textContent = state.cobaltPeek
          ? (i === 0 ? "Cobalt Peek #0755b5" : "Cobalt Peek #559bff")
          : "Pure Monochrome";
      });
      renderLadders();
    }

    let toastTimer = null;
    function showToast(msg) {
      const el = document.getElementById("toast");
      el.textContent = msg;
      el.classList.add("show");
      clearTimeout(toastTimer);
      toastTimer = setTimeout(() => el.classList.remove("show"), 1800);
    }

    document.addEventListener("click", (e) => {
      const modeBtn = e.target.closest("button[data-mode]");
      if (modeBtn) {
        state.mode = modeBtn.dataset.mode;
        applyState();
        return;
      }
      if (e.target.closest("#cobalt-toggle")) {
        state.cobaltPeek = !state.cobaltPeek;
        applyState();
        return;
      }
      if (e.target.closest("#safe-toggle")) {
        state.safeZones = !state.safeZones;
        applyState();
        return;
      }
      const sw = e.target.closest("button[data-copy]");
      if (sw) {
        const val = sw.dataset.copy;
        if (navigator.clipboard && navigator.clipboard.writeText) {
          navigator.clipboard.writeText(val).then(() => showToast(`Copied ${val}`)).catch(() => showToast(val));
        } else {
          showToast(`Copied ${val}`);
        }
      }
    });

    applyState();

    if (document.fonts && document.fonts.ready) {
      document.fonts.ready.then(() => {
        const loaded = new Set([...document.fonts].filter((f) => f.status === "loaded").map((f) => f.family.replace(/['"]/g, "")));
        const wanted = ["Funnel Display", "Inter", "IBM Plex Mono"];
        const ok = wanted.filter((w) => loaded.has(w));
        const el = document.getElementById("font-status");
        el.textContent = `Fonts loaded: ${ok.length}/${wanted.length} (${ok.join(" · ") || "fallback"})`;
      });
    }
  </script>
</body>
</html>
"""


def main() -> None:
    out = (
        HTML_TEMPLATE.replace("__MARK_1A__", MARK_1A["svg"])
        .replace("__MARK_1A_JSON__", json.dumps(MARK_1A["svg"]))
        .replace("__MOTIF_CONDUIT__", MOTIF_CONDUIT["svg"])
        .replace("__KEY_RATIOS__", build_key_ratios_strip())
        .replace("__LIGHT_SWATCHES__", build_swatch_rows("light"))
        .replace("__DARK_SWATCHES__", build_swatch_rows("dark"))
    )
    dest = ROOT / "brand-board.html"
    dest.write_text(out, encoding="utf-8")
    print(f"Wrote {dest} ({len(out):,} bytes)")


if __name__ == "__main__":
    main()
