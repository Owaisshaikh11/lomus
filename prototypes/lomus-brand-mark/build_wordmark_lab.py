#!/usr/bin/env python3
"""Builds prototypes/lomus-brand-mark/wordmark-lab.html from assets.json.

Focused typography & wordmark pairing lab for the owner's selected combo:
  Mark: 1A (Pinch L)
  Motif: Tri-Device Conduit
  Themes: Mono Light & Mono Dark (plus optional Cobalt accent peek)
"""

from __future__ import annotations

import json
from pathlib import Path

ROOT = Path(__file__).parent
ASSETS = json.loads((ROOT / "assets.json").read_text())

MARK_1A = next(m for m in ASSETS["marks"] if m["id"] == "1a")
MOTIF_CONDUIT = next(mt for mt in ASSETS["motifs"] if mt["id"] == "conduit")
WM_BASE = next(w for w in ASSETS["wordmarks"] if w["id"] == "soundaura")

CANDIDATES = [
    {
        "id": "onest",
        "name": "Onest",
        "family": "'Onest', 'Inter', sans-serif",
        "badge": "TOP PICK · HI-FI BALANCE",
        "defaultWeight": 700,
        "defaultTrack": -0.042,
        "defaultScale": 1.0,
        "vOffset": 1,
        "pairWith": "Website H1–H3, Wordmark, UI labels",
        "why": "Built specifically for digital products with clean circular bowls, optical balance, and quiet confidence. Mirrors 1A's rounded corners without feeling bouncy — looks like a real flagship audio app in both Mono Light and Mono Dark.",
        "verdict": "Best overall ecosystem fit",
        "google": "Onest:wght@400;500;600;700;800",
    },
    {
        "id": "plus-jakarta",
        "name": "Plus Jakarta Sans",
        "family": "'Plus Jakarta Sans', 'Inter', sans-serif",
        "badge": "SOUNDAURA SUCCESSOR",
        "defaultWeight": 800,
        "defaultTrack": -0.048,
        "defaultScale": 0.96,
        "vOffset": 1,
        "pairWith": "Wordmark, Hero display headings",
        "why": "Closest spiritual evolution to Tight Lowercase — warm, tight, geometric confidence with fuller curves that match 1A's chunky ink weight seamlessly. Pair with Inter for dense body/docs copy.",
        "verdict": "Warmest & punchiest beside 1A",
        "google": "Plus+Jakarta+Sans:wght@500;600;700;800",
    },
    {
        "id": "schibsted",
        "name": "Schibsted Grotesk",
        "family": "'Schibsted Grotesk', 'Inter', sans-serif",
        "badge": "EDITORIAL GRID PICK",
        "defaultWeight": 800,
        "defaultTrack": -0.044,
        "defaultScale": 0.99,
        "vOffset": 1,
        "pairWith": "Website headings, 1px editorial grid, Docs",
        "why": "Razor-sharp Nordic grotesque engineered for flat hairline layouts — harmonizes brilliantly with nualt-inspired 1px grids and Mono Light/Dark contrast while staying warmer and sharper than plain Inter.",
        "verdict": "Sharpest for your 1px website grid",
        "google": "Schibsted+Grotesk:wght@500;600;700;800;900",
    },
    {
        "id": "albert",
        "name": "Albert Sans",
        "family": "'Albert Sans', 'Inter', sans-serif",
        "badge": "CALM MINIMALIST",
        "defaultWeight": 700,
        "defaultTrack": -0.036,
        "defaultScale": 1.02,
        "vOffset": 1,
        "pairWith": "Wordmark, minimalist headings, Android UI",
        "why": "Understated Scandinavian geometric sans with generous, even round counters (o, m, u) echoing 1A's clean curves. Zero visual noise — ages gracefully for years.",
        "verdict": "Cleanest timeless minimalism",
        "google": "Albert+Sans:wght@500;600;700;800",
    },
    {
        "id": "instrument",
        "name": "Instrument Sans",
        "family": "'Instrument Sans', 'Inter', sans-serif",
        "badge": "AUDIO HARDWARE VIBE",
        "defaultWeight": 700,
        "defaultTrack": -0.038,
        "defaultScale": 1.0,
        "vOffset": 1,
        "pairWith": "Wordmark, product specs, Docs headers",
        "why": "Slightly taut neo-grotesque proportions with razor-clean horizontal cuts — feels like precision hi-fi equipment labeling (think Teenage Engineering / Braun / Nagra) paired against 1A's tactile curve.",
        "verdict": "Most engineered / hardware feel",
        "google": "Instrument+Sans:wght@500;600;700",
    },
    {
        "id": "bricolage",
        "name": "Bricolage Grotesque",
        "family": "'Bricolage Grotesque', 'Inter', sans-serif",
        "badge": "CHARACTERFUL WILDCARD",
        "defaultWeight": 700,
        "defaultTrack": -0.04,
        "defaultScale": 1.0,
        "vOffset": 1,
        "pairWith": "Hero display & bespoke wordmark",
        "why": "Subtle expressive curve transitions and pinched shoulder tension mirror 1A's signature tangent pinch — zero generic AI-SaaS feel. Best used as a distinct brand/display voice with Inter for UI body.",
        "verdict": "Most distinctive / non-generic",
        "google": "Bricolage+Grotesque:wght@500;600;700;800",
    },
    {
        "id": "sora",
        "name": "Sora",
        "family": "'Sora', 'Inter', sans-serif",
        "badge": "WIDE TECH-AUDIO",
        "defaultWeight": 700,
        "defaultTrack": -0.045,
        "defaultScale": 0.9,
        "vOffset": 1,
        "pairWith": "Wordmark, Hero & README headers",
        "why": "Low-contrast wide geometric stance mirrors 1A's solid horizontal foot (x=11–89), giving the navbar lockup a wide, anchored hi-fi audio silhouette.",
        "verdict": "Widest, most grounded stance",
        "google": "Sora:wght@500;600;700;800",
    },
    {
        "id": "funnel",
        "name": "Funnel Display",
        "family": "'Funnel Display', 'Inter', sans-serif",
        "badge": "MODERN EDITORIAL",
        "defaultWeight": 700,
        "defaultTrack": -0.036,
        "defaultScale": 0.99,
        "vOffset": 1,
        "pairWith": "Hero display & wordmark",
        "why": "Refined contemporary display sans with crisp vertical rhythm and subtly softened joints — feels fresh and current in dark obsidian hero banners without leaning on trendy clichés.",
        "verdict": "Freshest modern display edge",
        "google": "Funnel+Display:wght@500;600;700;800",
    },
]

HTML = r"""<!doctype html>
<html lang="en" data-mode="light">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>Lomus 1A (Pinch L) — Wordmark &amp; Font Pairing Lab</title>
  <link rel="preconnect" href="https://fonts.googleapis.com" />
  <link rel="preconnect" href="https://fonts.gstatic.com" crossorigin />
  <link href="https://fonts.googleapis.com/css2?family=Onest:wght@400;500;600;700;800&family=Plus+Jakarta+Sans:wght@500;600;700;800&family=Schibsted+Grotesk:wght@500;600;700;800;900&family=Albert+Sans:wght@500;600;700;800&family=Instrument+Sans:wght@500;600;700&family=Bricolage+Grotesque:wght@500;600;700;800&family=Sora:wght@500;600;700;800&family=Funnel+Display:wght@500;600;700;800&family=IBM+Plex+Mono:wght@400;500&family=Inter:wght@400;500;600;700&display=swap" rel="stylesheet" />
  <style>
    :root {
      --bg: #f4f2e8;
      --surface: #faf8f1;
      --surface-alt: #ece9dc;
      --ink: #11151b;
      --muted: #505863;
      --accent: #11151b;
      --accent-ink: #f4f2e8;
      --border: rgba(17, 21, 27, 0.16);
      --border-strong: rgba(17, 21, 27, 0.44);
      --ui-sans: "Inter", "Adwaita Sans", ui-sans-serif, system-ui, sans-serif;
      --mono: "IBM Plex Mono", "JetBrainsMono NF", ui-monospace, monospace;
      --ease: cubic-bezier(0.22, 1, 0.36, 1);
    }

    html[data-mode="dark"] {
      --bg: #0b0e14;
      --surface: #121722;
      --surface-alt: #181f2d;
      --ink: #f4f2e8;
      --muted: #98a3b3;
      --accent: #f4f2e8;
      --accent-ink: #0b0e14;
      --border: rgba(244, 242, 232, 0.16);
      --border-strong: rgba(244, 242, 232, 0.48);
    }

    *, *::before, *::after { box-sizing: border-box; }
    ::selection { background: var(--accent); color: var(--accent-ink); }

    body {
      margin: 0;
      background: var(--bg);
      color: var(--ink);
      font-family: var(--ui-sans);
      font-size: 14px;
      line-height: 1.5;
      padding-bottom: 108px;
      -webkit-font-smoothing: antialiased;
    }

    a { color: inherit; }
    button, input, select { font: inherit; color: inherit; }
    button {
      background: none;
      border: 1px solid var(--border);
      cursor: pointer;
      transition: background 140ms var(--ease), color 140ms var(--ease), border-color 140ms var(--ease);
    }
    button:hover { border-color: var(--border-strong); }
    button:focus-visible, input:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }

    /* Top bar */
    .topbar {
      position: sticky;
      top: 0;
      z-index: 40;
      background: var(--bg);
      border-bottom: 1px solid var(--border);
      padding: 12px 24px;
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      justify-content: space-between;
      gap: 12px;
    }
    .brand-stub { display: flex; align-items: center; gap: 12px; }
    .brand-stub svg { width: 24px; height: 24px; color: var(--ink); flex-shrink: 0; }
    .brand-title { font-weight: 700; font-size: 15px; letter-spacing: -0.02em; }
    .brand-sub { font-family: var(--mono); font-size: 11px; color: var(--muted); }

    .controls-row {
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
      padding: 6px 10px;
      font-size: 12px;
      font-weight: 500;
      white-space: nowrap;
    }
    .seg button:last-child { border-right: 0; }
    .seg button[aria-pressed="true"] { background: var(--accent); color: var(--accent-ink); }

    .pill-btn {
      border-radius: 9999px;
      padding: 6px 13px;
      font-size: 12px;
      font-weight: 600;
      background: var(--surface);
      white-space: nowrap;
    }
    .pill-btn.primary {
      background: var(--accent);
      color: var(--accent-ink);
      border-color: var(--accent);
    }

    main { max-width: 1420px; margin: 0 auto; padding: 28px 24px 40px; }

    /* Intro */
    .intro {
      display: grid;
      grid-template-columns: minmax(0, 1.45fr) minmax(0, 1fr);
      gap: 24px;
      padding-bottom: 22px;
      border-bottom: 1px solid var(--border);
      margin-bottom: 24px;
      align-items: end;
    }
    .intro h1 {
      margin: 0 0 8px;
      font-size: clamp(28px, 3.6vw, 44px);
      line-height: 1.04;
      letter-spacing: -0.03em;
      font-weight: 700;
      max-width: 22ch;
    }
    .intro p { margin: 0; color: var(--muted); max-width: 66ch; }
    .locked-meta {
      border-left: 1px solid var(--border);
      padding-left: 20px;
      display: grid;
      gap: 7px;
      font-size: 12px;
    }
    .locked-meta div { display: flex; justify-content: space-between; gap: 12px; }
    .locked-meta span:first-child { font-family: var(--mono); color: var(--muted); }
    .locked-meta strong { font-weight: 600; text-align: right; }

    /* Fine-tune strip */
    .tune-bar {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: 18px;
      padding: 12px 16px;
      border: 1px solid var(--border);
      background: var(--surface);
      margin-bottom: 24px;
      font-size: 12px;
    }
    .tune-item { display: flex; align-items: center; gap: 8px; }
    .tune-item label { font-family: var(--mono); font-size: 11px; color: var(--muted); white-space: nowrap; }
    .tune-item input[type="range"] { width: 112px; accent-color: var(--accent); }
    .tune-val { font-family: var(--mono); font-size: 11px; min-width: 44px; text-align: right; }
    .font-status {
      margin-left: auto;
      font-family: var(--mono);
      font-size: 11px;
      color: var(--muted);
    }

    /* Comparison grid */
    .font-grid {
      display: grid;
      grid-template-columns: repeat(2, minmax(0, 1fr));
      border-left: 1px solid var(--border);
      border-top: 1px solid var(--border);
      margin-bottom: 36px;
    }
    .font-card {
      border-right: 1px solid var(--border);
      border-bottom: 1px solid var(--border);
      background: var(--surface);
      display: flex;
      flex-direction: column;
      min-width: 0;
      transition: background 140ms var(--ease);
    }
    .font-card.is-selected {
      background: var(--surface-alt);
      box-shadow: inset 0 0 0 2px var(--accent);
    }
    .fc-head {
      padding: 12px 16px;
      border-bottom: 1px solid var(--border);
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 10px;
      flex-wrap: wrap;
    }
    .fc-title-group { display: flex; align-items: baseline; gap: 10px; min-width: 0; }
    .fc-name { font-weight: 700; font-size: 16px; letter-spacing: -0.02em; }
    .fc-badge {
      font-family: var(--mono);
      font-size: 10px;
      padding: 2px 7px;
      border: 1px solid var(--border-strong);
      color: var(--ink);
      white-space: nowrap;
    }
    .fc-badge.muted { color: var(--muted); border-color: var(--border); }
    .fc-actions { display: flex; gap: 6px; align-items: center; }
    .mini-btn {
      padding: 4px 10px;
      font-family: var(--mono);
      font-size: 11px;
      font-weight: 600;
      background: var(--bg);
    }
    .mini-btn.active {
      background: var(--accent);
      color: var(--accent-ink);
      border-color: var(--accent);
    }

    /* Dual polarity lockup tiles */
    .dual-lockup {
      display: grid;
      grid-template-columns: 1fr 1fr;
      border-bottom: 1px solid var(--border);
    }
    .lock-tile {
      padding: 34px 22px;
      display: flex;
      flex-direction: column;
      align-items: center;
      justify-content: center;
      gap: 14px;
      position: relative;
      overflow: hidden;
      min-height: 152px;
    }
    .lock-tile.light {
      background: #f4f2e8;
      color: #11151b;
      border-right: 1px solid var(--border);
    }
    .lock-tile.dark {
      background: #0b0e14;
      color: #f4f2e8;
    }
    .lock-tile .motif-bg {
      position: absolute;
      right: -30px;
      top: -10px;
      width: 78%;
      height: 120%;
      opacity: 0.08;
      pointer-events: none;
    }
    .cobalt-peek .lock-tile.light .lock-mark { color: #0755b5; }
    .cobalt-peek .lock-tile.dark .lock-mark { color: #559bff; }
    .cobalt-peek .lock-tile.light .motif-bg { color: #0755b5; opacity: 0.14; }
    .cobalt-peek .lock-tile.dark .motif-bg { color: #559bff; opacity: 0.16; }

    .lock-pair {
      display: inline-flex;
      align-items: center;
      gap: var(--lock-gap, 14px);
      position: relative;
      z-index: 1;
    }
    .lock-mark { width: 46px; height: 46px; flex-shrink: 0; display: block; }
    .lock-word {
      font-size: 40px;
      line-height: 1;
      white-space: nowrap;
      display: inline-block;
      transform: translateY(var(--word-y, 0px));
    }
    .nav-strip {
      display: grid;
      grid-template-columns: 1fr 1fr;
      border-bottom: 1px solid var(--border);
      font-size: 12px;
    }
    .nav-cell {
      padding: 10px 16px;
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 10px;
    }
    .nav-cell.light { background: #f4f2e8; color: #11151b; border-right: 1px solid var(--border); }
    .nav-cell.dark { background: #0b0e14; color: #f4f2e8; }
    .nav-cell-brand { display: inline-flex; align-items: center; gap: 8px; }
    .nav-cell-brand svg { width: 20px; height: 20px; display: block; }
    .nav-cell-word { font-size: 17px; line-height: 1; }
    .nav-cell-links { display: flex; gap: 10px; opacity: 0.65; font-size: 11px; }

    /* Ecosystem UI sample */
    .fc-body {
      padding: 16px;
      display: flex;
      flex-direction: column;
      gap: 10px;
      flex: 1;
    }
    .sample-line {
      font-size: 19px;
      line-height: 1.18;
      letter-spacing: -0.025em;
      font-weight: 700;
      padding-bottom: 10px;
      border-bottom: 1px solid var(--border);
    }
    .fc-why { margin: 0; font-size: 12.5px; color: var(--muted); line-height: 1.48; }
    .fc-meta {
      margin-top: auto;
      padding-top: 8px;
      display: flex;
      flex-wrap: wrap;
      justify-content: space-between;
      gap: 8px;
      font-family: var(--mono);
      font-size: 11px;
      color: var(--muted);
    }
    .fc-meta strong { color: var(--ink); font-weight: 600; }

    /* Spotlight preview */
    .spot-panel {
      border: 1px solid var(--border-strong);
      background: var(--surface);
      margin-bottom: 36px;
    }
    .spot-head {
      padding: 14px 20px;
      border-bottom: 1px solid var(--border);
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 14px;
      flex-wrap: wrap;
    }
    .spot-head h2 { margin: 0; font-size: 20px; letter-spacing: -0.02em; }
    .spot-head p { margin: 2px 0 0; font-size: 12px; color: var(--muted); }
    .hero-pair {
      display: grid;
      grid-template-columns: 1fr 1fr;
      border-bottom: 1px solid var(--border);
    }
    .hero-box {
      padding: 48px 36px;
      position: relative;
      overflow: hidden;
      min-height: 250px;
      display: flex;
      flex-direction: column;
      justify-content: center;
      gap: 18px;
    }
    .hero-box.light { background: #f4f2e8; color: #11151b; border-right: 1px solid var(--border); }
    .hero-box.dark { background: #0b0e14; color: #f4f2e8; }
    .hero-box .motif-bg {
      position: absolute;
      right: -24px;
      top: 0;
      width: 72%;
      height: 100%;
      opacity: 0.12;
      pointer-events: none;
    }
    .cobalt-peek .hero-box.light .hm { color: #0755b5; }
    .cobalt-peek .hero-box.dark .hm { color: #559bff; }
    .cobalt-peek .hero-box.light .motif-bg { color: #0755b5; opacity: 0.18; }
    .cobalt-peek .hero-box.dark .motif-bg { color: #559bff; opacity: 0.2; }
    .hero-lock { display: inline-flex; align-items: center; gap: 18px; position: relative; z-index: 1; }
    .hero-lock svg.hm { width: 68px; height: 68px; flex-shrink: 0; }
    .hero-lock .hw { font-size: 56px; line-height: 1; white-space: nowrap; }
    .hero-tag { margin: 0; font-size: 16px; opacity: 0.85; position: relative; z-index: 1; letter-spacing: -0.01em; }
    .spot-foot {
      padding: 16px 20px;
      display: grid;
      grid-template-columns: repeat(3, minmax(0, 1fr));
      gap: 16px;
      align-items: center;
    }
    .stacked-box {
      padding: 20px;
      border: 1px solid var(--border);
      display: flex;
      flex-direction: column;
      align-items: center;
      justify-content: center;
      gap: 10px;
      aspect-ratio: 16 / 9;
    }
    .stacked-box.light { background: #f4f2e8; color: #11151b; }
    .stacked-box.dark { background: #0b0e14; color: #f4f2e8; }
    .stacked-box svg { width: 42px; height: 42px; }
    .stacked-box .sw { font-size: 20px; line-height: 1; }
    .css-box {
      padding: 12px 14px;
      background: var(--bg);
      border: 1px solid var(--border);
      font-family: var(--mono);
      font-size: 11px;
      line-height: 1.55;
      white-space: pre-wrap;
      word-break: break-word;
    }

    /* Why-not-others note */
    .notes-strip {
      border: 1px solid var(--border);
      background: var(--surface);
      padding: 18px 20px;
      display: grid;
      grid-template-columns: repeat(3, minmax(0, 1fr));
      gap: 18px;
      font-size: 12.5px;
    }
    .notes-strip h3 { margin: 0 0 6px; font-size: 13px; letter-spacing: -0.01em; }
    .notes-strip p { margin: 0; color: var(--muted); line-height: 1.48; }

    /* Bottom bar */
    .switcher-bar {
      position: fixed;
      left: 50%;
      bottom: 18px;
      transform: translateX(-50%);
      z-index: 60;
      display: flex;
      align-items: center;
      gap: 6px;
      padding: 6px 8px;
      border-radius: 9999px;
      background: #11151b;
      color: #f4f2e8;
      border: 1px solid rgba(244, 242, 232, 0.25);
      box-shadow: 0 12px 32px rgba(0, 0, 0, 0.28);
      max-width: calc(100vw - 24px);
      overflow-x: auto;
    }
    .switcher-bar button {
      border-radius: 9999px;
      border-color: rgba(244, 242, 232, 0.22);
      color: #f4f2e8;
      padding: 6px 11px;
      font-size: 12px;
      font-weight: 600;
      white-space: nowrap;
    }
    .switcher-bar button:hover { background: rgba(244, 242, 232, 0.14); }
    .switcher-bar .sw-label { font-family: var(--mono); font-size: 11px; padding: 0 10px; white-space: nowrap; }
    .switcher-bar .copy-pick { background: #f4f2e8; color: #11151b; border-color: #f4f2e8; }

    .toast {
      position: fixed;
      bottom: 72px;
      left: 50%;
      transform: translateX(-50%);
      background: #11151b;
      color: #f4f2e8;
      border: 1px solid rgba(244, 242, 232, 0.28);
      padding: 7px 14px;
      border-radius: 9999px;
      font-family: var(--mono);
      font-size: 11px;
      opacity: 0;
      pointer-events: none;
      transition: opacity 160ms var(--ease);
      z-index: 70;
    }
    .toast.show { opacity: 1; }

    .modal-backdrop {
      position: fixed;
      inset: 0;
      z-index: 90;
      background: rgba(11, 14, 20, 0.62);
      display: grid;
      place-items: center;
      padding: 20px;
    }
    .modal-card {
      width: 100%;
      max-width: 580px;
      background: var(--surface);
      color: var(--ink);
      border: 1px solid var(--border-strong);
      box-shadow: 0 24px 60px rgba(0, 0, 0, 0.35);
    }
    .modal-head {
      padding: 14px 18px;
      border-bottom: 1px solid var(--border);
      display: flex;
      align-items: center;
      justify-content: space-between;
    }
    .modal-head h3 { margin: 0; font-size: 16px; }
    .modal-body { padding: 18px; display: grid; gap: 10px; }
    .modal-body p { margin: 0; font-size: 12.5px; color: var(--muted); }
    .modal-textarea {
      width: 100%;
      min-height: 92px;
      padding: 12px;
      font-family: var(--mono);
      font-size: 12px;
      background: var(--bg);
      color: var(--ink);
      border: 1px solid var(--border-strong);
      resize: vertical;
    }
    .modal-foot { padding: 12px 18px; border-top: 1px solid var(--border); display: flex; justify-content: flex-end; gap: 8px; }
    .hidden { display: none !important; }

    @media (max-width: 1080px) {
      .font-grid, .hero-pair, .spot-foot, .notes-strip, .intro { grid-template-columns: 1fr; }
      .locked-meta { border-left: 0; border-top: 1px solid var(--border); padding-left: 0; padding-top: 12px; }
      .hero-box.light { border-right: 0; border-bottom: 1px solid var(--border); }
    }
    @media (max-width: 640px) {
      .dual-lockup, .nav-strip { grid-template-columns: 1fr; }
      .lock-tile.light, .nav-cell.light { border-right: 0; border-bottom: 1px solid var(--border); }
      .lock-word { font-size: 32px; }
    }
  </style>
</head>
<body>
  <header class="topbar">
    <div class="brand-stub">
      <svg viewBox="0 0 100 100" fill="currentColor" aria-hidden="true">__MARK_1A__</svg>
      <div>
        <div class="brand-title">1A (Pinch L) — Wordmark &amp; Font Pairing Lab</div>
        <div class="brand-sub">Locked Mark: 1A Pinch L · Motif: Tri-Device Conduit · Mono Light &amp; Dark</div>
      </div>
    </div>
    <div class="controls-row">
      <div class="seg" role="group" aria-label="Wordmark case">
        <button type="button" data-case="lomus" aria-pressed="true">lomus</button>
        <button type="button" data-case="Lomus" aria-pressed="false">Lomus</button>
        <button type="button" data-case="LOMUS" aria-pressed="false">LOMUS</button>
      </div>
      <div class="seg" role="group" aria-label="Page polarity">
        <button type="button" data-page-mode="light" aria-pressed="true">Mono Light</button>
        <button type="button" data-page-mode="dark" aria-pressed="false">Mono Dark</button>
      </div>
      <button type="button" class="pill-btn" id="cobalt-toggle" aria-pressed="false">Cobalt Peek</button>
      <a class="pill-btn" href="index.html" style="text-decoration:none;">← Full Studio</a>
    </div>
  </header>

  <main>
    <section class="intro">
      <div>
        <h1>Find the voice that makes 1A feel effortless.</h1>
        <p>
          Your current pick — <strong>1A (Pinch L)</strong> + <strong>Tri-Device Conduit</strong> — has chunky rounded
          shoulders and a crisp pinch joint. Here are <strong>8 curated open-source (SIL OFL-1.1) typefaces</strong>
          tuned specifically to pair with it in both <strong>Mono Light</strong> and <strong>Mono Dark</strong>,
          compared directly against the original <em>Tight Lowercase</em> SVG baseline. Once you lock a font, we will
          export the final wordmark as pure outlined SVG paths (zero font dependency).
        </p>
      </div>
      <div class="locked-meta">
        <div><span>Locked icon mark</span><strong>1A — Pinch L</strong></div>
        <div><span>Locked motif</span><strong>Tri-Device Conduit</strong></div>
        <div><span>Preferred themes</span><strong>Mono Light &amp; Mono Dark</strong></div>
        <div><span>Font license</span><strong>100% SIL OFL-1.1 (free &amp; safe)</strong></div>
      </div>
    </section>

    <div class="tune-bar" aria-label="Live optical tuning">
      <div class="tune-item">
        <label for="weight-range">Weight</label>
        <input id="weight-range" type="range" min="500" max="800" step="100" value="700" />
        <span class="tune-val" id="weight-val">Auto</span>
      </div>
      <div class="tune-item">
        <label for="track-range">Tracking</label>
        <input id="track-range" type="range" min="-0.07" max="0.04" step="0.002" value="-0.04" />
        <span class="tune-val" id="track-val">Auto</span>
      </div>
      <div class="tune-item">
        <label for="gap-range">Icon gap</label>
        <input id="gap-range" type="range" min="6" max="24" step="1" value="14" />
        <span class="tune-val" id="gap-val">14px</span>
      </div>
      <button type="button" class="mini-btn" id="reset-tune">Reset optical defaults</button>
      <span class="font-status" id="font-status">Loading Google Fonts…</span>
    </div>

    <section class="spot-panel" id="spot-panel" aria-label="Active pairing spotlight"></section>

    <section class="font-grid" id="font-grid" aria-label="Font pairings comparison"></section>

    <section class="notes-strip" aria-label="Design notes">
      <div>
        <h3>Why “Tight Lowercase v1” felt slightly off</h3>
        <p>Hand-drawn SVG strokes had uniform thinner weight (~14% vs. 1A's heavy ~28% silhouette), flat plotter-like joins, and no optical overshoot on <code>o</code>/<code>s</code>. Real optically engineered fonts lock in visually right away.</p>
      </div>
      <div>
        <h3>Why we skipped Yellix, Space Grotesk &amp; Poppins</h3>
        <p><strong>Yellix</strong> (used on nualt.fr) is commercial paid. <strong>Space Grotesk</strong> is heavily overused in AI-SaaS sites. <strong>Poppins</strong> is overly circular/toy-like next to a bit-exact audio sync tool.</p>
      </div>
      <div>
        <h3>How we finalize after you pick</h3>
        <p>Pick your favorite font (e.g. <em>Onest</em> or <em>Plus Jakarta Sans</em>), then we'll convert the exact <code>lomus</code>/<code>Lomus</code> glyphs into <strong>pure outlined SVG paths</strong> (optionally adding a tiny custom <code>1A</code> rounding detail) and close #151.</p>
      </div>
    </section>
  </main>

  <nav class="switcher-bar" aria-label="Font pick bar">
    <button type="button" id="prev-font" title="Previous font (←)">←</button>
    <span class="sw-label" id="sw-label">Onest · lomus</span>
    <button type="button" id="next-font" title="Next font (→)">→</button>
    <button type="button" id="open-modal" title="View or copy summary manually">Summary</button>
    <button type="button" id="copy-pick" class="copy-pick">Copy Pick</button>
  </nav>
  <div class="toast" id="toast" role="status" aria-live="polite">Copied pick to clipboard</div>

  <div class="modal-backdrop hidden" id="pick-modal" role="dialog" aria-modal="true" aria-labelledby="modal-title">
    <div class="modal-card">
      <div class="modal-head">
        <h3 id="modal-title">Your #151 Final Brand Pick</h3>
        <button type="button" class="pill-btn" id="close-modal">Close</button>
      </div>
      <div class="modal-body">
        <p id="modal-hint">Select and copy this summary, then paste it back in chat to lock the brand system and close #151.</p>
        <textarea class="modal-textarea" id="modal-text" readonly></textarea>
      </div>
      <div class="modal-foot">
        <button type="button" class="pill-btn primary" id="modal-copy">Copy Pick Text</button>
      </div>
    </div>
  </div>

  <script>
    const MARK_1A_SVG = __MARK_1A_JSON__;
    const MOTIF_CONDUIT_SVG = __MOTIF_CONDUIT_JSON__;
    const WM_BASE_SVG = __WM_BASE_JSON__;
    const CANDIDATES = __CANDIDATES_JSON__;
    const TAGLINE = "Your music, bit-exact across every device.";

    const state = {
      selectedId: "onest",
      wordCase: "lomus",
      pageMode: "light",
      cobaltPeek: false,
      weightOverride: null,
      trackOverride: null,
      gap: 14,
    };

    const getCand = (id = state.selectedId) => CANDIDATES.find(c => c.id === id) || CANDIDATES[0];
    const markSvg = (cls = "") => `<svg class="${cls}" viewBox="0 0 100 100" fill="currentColor" aria-hidden="true">${MARK_1A_SVG}</svg>`;
    const motifSvg = (cls = "") => `<svg class="${cls}" viewBox="0 0 600 320" preserveAspectRatio="xMidYMid slice" aria-hidden="true">${MOTIF_CONDUIT_SVG}</svg>`;

    function effWeight(c) { return state.weightOverride ?? c.defaultWeight; }
    function effTrack(c) { return state.trackOverride ?? c.defaultTrack; }

    function buildSummary() {
      const c = getCand();
      return `Lomus #151 Final Pick — Mark: 1A (Pinch L) | Wordmark Font: ${c.name} (${state.wordCase}, weight ${effWeight(c)}, tracking ${effTrack(c).toFixed(3)}em, gap ${state.gap}px) | Motif: Tri-Device Conduit | Themes: Mono Light & Mono Dark${state.cobaltPeek ? " (with subtle cobalt accent peek)" : ""}`;
    }

    function showToast(msg) {
      const t = document.getElementById("toast");
      t.textContent = msg;
      t.classList.add("show");
      clearTimeout(showToast._t);
      showToast._t = setTimeout(() => t.classList.remove("show"), 2000);
    }

    async function copyText(txt) {
      try {
        if (navigator.clipboard && navigator.clipboard.writeText) {
          await navigator.clipboard.writeText(txt);
          return true;
        }
      } catch {}
      try {
        const ta = document.createElement("textarea");
        ta.value = txt;
        ta.setAttribute("readonly", "");
        ta.style.position = "fixed";
        ta.style.opacity = "0";
        document.body.appendChild(ta);
        ta.select();
        const ok = document.execCommand("copy");
        document.body.removeChild(ta);
        return ok;
      } catch {
        return false;
      }
    }

    function openModal(hint) {
      const m = document.getElementById("pick-modal");
      const ta = document.getElementById("modal-text");
      if (hint) document.getElementById("modal-hint").textContent = hint;
      ta.value = buildSummary();
      m.classList.remove("hidden");
      clearTimeout(openModal._t);
      openModal._t = setTimeout(() => { ta.focus(); ta.select(); }, 20);
    }

    function closeModal() {
      clearTimeout(openModal._t);
      const ta = document.getElementById("modal-text");
      if (document.activeElement === ta) ta.blur();
      document.getElementById("pick-modal").classList.add("hidden");
    }

    function renderSpotlight() {
      const c = getCand();
      const w = effWeight(c);
      const tr = effTrack(c);
      const wordStyle = `font-family:${c.family};font-weight:${w};letter-spacing:${tr}em;font-size:${Math.round(56 * c.defaultScale)}px;`;
      const swStyle = `font-family:${c.family};font-weight:${w};letter-spacing:${tr}em;`;
      const cssSnippet =
`/* ${c.name} — SIL OFL-1.1 */
font-family: ${c.family};
font-weight: ${w};
letter-spacing: ${tr.toFixed(3)}em;
/* Body/docs pairing: Inter · Code/meta: IBM Plex Mono */`;

      document.getElementById("spot-panel").innerHTML = `
        <div class="spot-head">
          <div>
            <h2>Selected Preview: ${c.name} <span class="fc-badge" style="margin-left:8px;vertical-align:middle;">${c.badge}</span></h2>
            <p>${c.verdict} — ${c.pairWith}</p>
          </div>
          <div style="display:flex;gap:8px;flex-wrap:wrap;">
            <button type="button" class="pill-btn primary" data-copy-pick="1">Copy This Pick</button>
          </div>
        </div>
        <div class="hero-pair">
          <div class="hero-box light">
            <div class="motif-bg">${motifSvg()}</div>
            <div class="hero-lock" style="gap:${Math.round(state.gap * 1.2)}px">
              ${markSvg("hm")}
              <span class="hw" style="${wordStyle}">${state.wordCase}</span>
            </div>
            <p class="hero-tag">${TAGLINE}</p>
          </div>
          <div class="hero-box dark">
            <div class="motif-bg">${motifSvg()}</div>
            <div class="hero-lock" style="gap:${Math.round(state.gap * 1.2)}px">
              ${markSvg("hm")}
              <span class="hw" style="${wordStyle}">${state.wordCase}</span>
            </div>
            <p class="hero-tag">${TAGLINE}</p>
          </div>
        </div>
        <div class="spot-foot">
          <div class="stacked-box light">
            ${markSvg()}
            <span class="sw" style="${swStyle}">${state.wordCase}</span>
          </div>
          <div class="stacked-box dark">
            ${markSvg()}
            <span class="sw" style="${swStyle}">${state.wordCase}</span>
          </div>
          <div class="css-box">${cssSnippet}</div>
        </div>
      `;
    }

    function renderGrid() {
      const cards = CANDIDATES.map(c => {
        const w = effWeight(c);
        const tr = effTrack(c);
        const active = c.id === state.selectedId;
        const wordStyle = `font-family:${c.family};font-weight:${w};letter-spacing:${tr}em;font-size:${Math.round(40 * c.defaultScale)}px;`;
        const navStyle = `font-family:${c.family};font-weight:${w};letter-spacing:${tr}em;font-size:${Math.round(17 * c.defaultScale)}px;`;
        const sampleStyle = `font-family:${c.family};font-weight:${Math.min(w, 700)};letter-spacing:${Math.max(tr, -0.032)}em;`;
        return `
          <article class="font-card ${active ? "is-selected" : ""}">
            <div class="fc-head">
              <div class="fc-title-group">
                <span class="fc-name">${c.name}</span>
                <span class="fc-badge">${c.badge}</span>
              </div>
              <div class="fc-actions">
                <button type="button" class="mini-btn ${active ? "active" : ""}" data-select-font="${c.id}">${active ? "✓ Active" : "Select"}</button>
              </div>
            </div>
            <div class="dual-lockup">
              <div class="lock-tile light">
                <div class="motif-bg">${motifSvg()}</div>
                <div class="lock-pair" style="--lock-gap:${state.gap}px;">
                  ${markSvg("lock-mark")}
                  <span class="lock-word" style="${wordStyle}">${state.wordCase}</span>
                </div>
              </div>
              <div class="lock-tile dark">
                <div class="motif-bg">${motifSvg()}</div>
                <div class="lock-pair" style="--lock-gap:${state.gap}px;">
                  ${markSvg("lock-mark")}
                  <span class="lock-word" style="${wordStyle}">${state.wordCase}</span>
                </div>
              </div>
            </div>
            <div class="nav-strip">
              <div class="nav-cell light">
                <div class="nav-cell-brand">${markSvg()}<span class="nav-cell-word" style="${navStyle}">${state.wordCase}</span></div>
                <div class="nav-cell-links"><span>Docs</span><span>GitHub</span></div>
              </div>
              <div class="nav-cell dark">
                <div class="nav-cell-brand">${markSvg()}<span class="nav-cell-word" style="${navStyle}">${state.wordCase}</span></div>
                <div class="nav-cell-links"><span>Docs</span><span>GitHub</span></div>
              </div>
            </div>
            <div class="fc-body">
              <div class="sample-line" style="${sampleStyle}">${TAGLINE}</div>
              <p class="fc-why">${c.why}</p>
              <div class="fc-meta">
                <span><strong>${w}</strong> · tracking <strong>${tr.toFixed(3)}em</strong></span>
                <span>SIL OFL-1.1 · ${c.verdict}</span>
              </div>
            </div>
          </article>
        `;
      }).join("");

      const baselineCard = `
        <article class="font-card" style="grid-column: 1 / -1;">
          <div class="fc-head">
            <div class="fc-title-group">
              <span class="fc-name">Original Baseline — Tight Lowercase v1 (SVG)</span>
              <span class="fc-badge muted">FOR COMPARISON</span>
            </div>
            <span class="fc-badge muted">Hand-drawn monoline stroke</span>
          </div>
          <div class="dual-lockup">
            <div class="lock-tile light">
              <div class="motif-bg">${motifSvg()}</div>
              <div class="lock-pair" style="--lock-gap:${state.gap}px;">
                ${markSvg("lock-mark")}
                <svg viewBox="0 0 280 80" fill="currentColor" style="height:34px;width:auto;display:block;" aria-label="lomus">${WM_BASE_SVG}</svg>
              </div>
            </div>
            <div class="lock-tile dark">
              <div class="motif-bg">${motifSvg()}</div>
              <div class="lock-pair" style="--lock-gap:${state.gap}px;">
                ${markSvg("lock-mark")}
                <svg viewBox="0 0 280 80" fill="currentColor" style="height:34px;width:auto;display:block;" aria-label="lomus">${WM_BASE_SVG}</svg>
              </div>
            </div>
          </div>
        </article>
      `;

      document.getElementById("font-grid").innerHTML = cards + baselineCard;
    }

    function render() {
      document.documentElement.dataset.mode = state.pageMode;
      document.body.classList.toggle("cobalt-peek", state.cobaltPeek);

      document.querySelectorAll("button[data-case]").forEach(b => b.setAttribute("aria-pressed", String(b.dataset.case === state.wordCase)));
      document.querySelectorAll("button[data-page-mode]").forEach(b => b.setAttribute("aria-pressed", String(b.dataset.pageMode === state.pageMode)));
      document.getElementById("cobalt-toggle").setAttribute("aria-pressed", String(state.cobaltPeek));

      document.getElementById("weight-val").textContent = state.weightOverride === null ? "Auto" : String(state.weightOverride);
      document.getElementById("track-val").textContent = state.trackOverride === null ? "Auto" : `${state.trackOverride.toFixed(3)}em`;
      document.getElementById("gap-val").textContent = `${state.gap}px`;

      const c = getCand();
      document.getElementById("sw-label").textContent = `${c.name} · ${state.wordCase}`;

      renderSpotlight();
      renderGrid();
    }

    function stepFont(delta) {
      const idx = CANDIDATES.findIndex(c => c.id === state.selectedId);
      state.selectedId = CANDIDATES[(idx + delta + CANDIDATES.length) % CANDIDATES.length].id;
      render();
      showToast(`Selected: ${getCand().name}`);
    }

    async function doCopyPick() {
      const ok = await copyText(buildSummary());
      if (ok) showToast("Copied #151 font pick to clipboard");
      else openModal("Clipboard blocked by browser — press Ctrl/Cmd+C to copy your pick below.");
    }

    document.addEventListener("click", (e) => {
      if (e.target.id === "pick-modal" || e.target.closest("#close-modal")) { closeModal(); return; }
      if (e.target.closest("#open-modal")) { openModal(); return; }
      if (e.target.closest("#modal-copy")) {
        const ta = document.getElementById("modal-text");
        ta.focus(); ta.select();
        copyText(ta.value).then(ok => showToast(ok ? "Copied pick summary" : "Selected — press Ctrl/Cmd+C"));
        return;
      }
      if (e.target.closest("#copy-pick") || e.target.closest("[data-copy-pick]")) { doCopyPick(); return; }
      const sel = e.target.closest("button[data-select-font]");
      if (sel) {
        state.selectedId = sel.dataset.selectFont;
        render();
        document.getElementById("spot-panel").scrollIntoView({ behavior: "smooth", block: "nearest" });
        return;
      }
      const cBtn = e.target.closest("button[data-case]");
      if (cBtn) { state.wordCase = cBtn.dataset.case; render(); return; }
      const mBtn = e.target.closest("button[data-page-mode]");
      if (mBtn) { state.pageMode = mBtn.dataset.pageMode; render(); return; }
      if (e.target.closest("#cobalt-toggle")) { state.cobaltPeek = !state.cobaltPeek; render(); return; }
      if (e.target.closest("#prev-font")) { stepFont(-1); return; }
      if (e.target.closest("#next-font")) { stepFont(1); return; }
      if (e.target.closest("#reset-tune")) {
        state.weightOverride = null;
        state.trackOverride = null;
        state.gap = 14;
        document.getElementById("weight-range").value = "700";
        document.getElementById("track-range").value = "-0.04";
        document.getElementById("gap-range").value = "14";
        render();
        showToast("Reset optical defaults");
      }
    });

    document.getElementById("weight-range").addEventListener("input", (e) => {
      state.weightOverride = Number(e.target.value);
      render();
    });
    document.getElementById("track-range").addEventListener("input", (e) => {
      state.trackOverride = Number(e.target.value);
      render();
    });
    document.getElementById("gap-range").addEventListener("input", (e) => {
      state.gap = Number(e.target.value);
      render();
    });

    document.addEventListener("keydown", (e) => {
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      const modalOpen = !document.getElementById("pick-modal").classList.contains("hidden");
      if (e.key === "Escape" && modalOpen) { closeModal(); return; }
      if (modalOpen) return;
      if (["INPUT", "TEXTAREA", "SELECT"].includes(document.activeElement?.tagName)) return;
      if (e.key === "ArrowLeft") stepFont(-1);
      else if (e.key === "ArrowRight") stepFont(1);
    });

    if (document.fonts && document.fonts.ready) {
      document.fonts.ready.then(() => {
        const loaded = [...new Set([...document.fonts].filter(f => f.status === "loaded").map(f => f.family.replace(/['"]/g, "")))];
        document.getElementById("font-status").textContent = loaded.length
          ? `${loaded.length} font families loaded live`
          : "Offline mode — using system fallback";
      });
    }

    render();
  </script>
</body>
</html>
"""


def main() -> None:
    out = ROOT / "wordmark-lab.html"
    html = (
        HTML
        .replace("__MARK_1A__", MARK_1A["svg"])
        .replace("__MARK_1A_JSON__", json.dumps(MARK_1A["svg"]))
        .replace("__MOTIF_CONDUIT_JSON__", json.dumps(MOTIF_CONDUIT["svg"]))
        .replace("__WM_BASE_JSON__", json.dumps(WM_BASE["svg"]))
        .replace("__CANDIDATES_JSON__", json.dumps(CANDIDATES))
    )
    out.write_text(html)
    print(f"Wrote {out} ({out.stat().st_size // 1024} KB)")


if __name__ == "__main__":
    main()
