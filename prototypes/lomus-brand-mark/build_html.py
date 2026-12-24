#!/usr/bin/env python3
"""Builds prototypes/lomus-brand-mark/index.html from assets.json."""

from __future__ import annotations

import json
from pathlib import Path

ROOT = Path(__file__).parent
ASSETS = json.loads((ROOT / "assets.json").read_text())

HTML = r"""<!doctype html>
<html lang="en" data-theme="mono-light">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>Lomus Brand Mark Prototypes — #151</title>
  <style>
    :root {
      --bg: #f4f2e8;
      --surface: #faf8f1;
      --surface-alt: #ece9dc;
      --ink: #11151b;
      --muted: #525963;
      --accent: #11151b;
      --accent-ink: #f4f2e8;
      --mark-primary: #11151b;
      --mark-alt-bg: #0b0e14;
      --mark-alt-ink: #f4f2e8;
      --border: rgba(17, 21, 27, 0.16);
      --border-strong: rgba(17, 21, 27, 0.42);
      --motif-color: #11151b;
      --cobalt-band: #0755b5;
      --cobalt-band-ink: #f4f2e8;
      --safe-line: rgba(217, 63, 11, 0.72);
      --sans: "Inter", "Adwaita Sans", "Liberation Sans", ui-sans-serif, system-ui, sans-serif;
      --mono: "IBM Plex Mono", "JetBrainsMono NF", "Adwaita Mono", ui-monospace, monospace;
      --ease: cubic-bezier(0.22, 1, 0.36, 1);
    }

    html[data-theme="mono-dark"] {
      --bg: #0b0e14;
      --surface: #121722;
      --surface-alt: #181f2d;
      --ink: #f4f2e8;
      --muted: #98a3b3;
      --accent: #f4f2e8;
      --accent-ink: #0b0e14;
      --mark-primary: #f4f2e8;
      --mark-alt-bg: #f4f2e8;
      --mark-alt-ink: #11151b;
      --border: rgba(244, 242, 232, 0.16);
      --border-strong: rgba(244, 242, 232, 0.46);
      --motif-color: #f4f2e8;
    }

    html[data-theme="cobalt-light"] {
      --bg: #f4f2e8;
      --surface: #faf8f1;
      --surface-alt: #ebe8db;
      --ink: #11151b;
      --muted: #2d5d92;
      --accent: #0755b5;
      --accent-ink: #f4f2e8;
      --mark-primary: #0755b5;
      --mark-alt-bg: #0755b5;
      --mark-alt-ink: #f4f2e8;
      --border: rgba(7, 85, 181, 0.22);
      --border-strong: rgba(7, 85, 181, 0.65);
      --motif-color: #0755b5;
    }

    html[data-theme="cobalt-dark"] {
      --bg: #0b0e14;
      --surface: #121722;
      --surface-alt: #182030;
      --ink: #f4f2e8;
      --muted: #8fb4df;
      --accent: #559bff;
      --accent-ink: #0b0e14;
      --mark-primary: #559bff;
      --mark-alt-bg: #0755b5;
      --mark-alt-ink: #f4f2e8;
      --border: rgba(85, 155, 255, 0.24);
      --border-strong: rgba(85, 155, 255, 0.68);
      --motif-color: #559bff;
    }

    *, *::before, *::after { box-sizing: border-box; }
    ::selection { background: var(--accent); color: var(--accent-ink); }

    body {
      margin: 0;
      background: var(--bg);
      color: var(--ink);
      font-family: var(--sans);
      font-size: 14px;
      line-height: 1.5;
      padding-bottom: 108px;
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
    button:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }

    /* Top utility bar */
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

    .brand-stub {
      display: flex;
      align-items: center;
      gap: 12px;
      min-width: 0;
    }
    .brand-stub svg { width: 24px; height: 24px; color: var(--mark-primary); flex-shrink: 0; }
    .brand-title { font-weight: 700; font-size: 15px; letter-spacing: -0.02em; }
    .brand-sub { font-family: var(--mono); font-size: 11px; color: var(--muted); white-space: nowrap; }

    .toolbar-groups {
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
      padding: 6px 11px;
      font-size: 12px;
      font-weight: 500;
      white-space: nowrap;
    }
    .seg button:last-child { border-right: 0; }
    .seg button[aria-pressed="true"] {
      background: var(--accent);
      color: var(--accent-ink);
    }

    .pill-btn {
      border-radius: 9999px;
      padding: 6px 13px;
      font-size: 12px;
      font-weight: 600;
      background: var(--surface);
    }
    .pill-btn.primary {
      background: var(--accent);
      color: var(--accent-ink);
      border-color: var(--accent);
    }

    /* Main container */
    main {
      max-width: 1420px;
      margin: 0 auto;
      padding: 28px 24px 40px;
    }

    .intro {
      display: grid;
      grid-template-columns: minmax(0, 1.4fr) minmax(0, 1fr);
      gap: 24px;
      padding-bottom: 24px;
      border-bottom: 1px solid var(--border);
      margin-bottom: 32px;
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
    .intro p {
      margin: 0;
      color: var(--muted);
      max-width: 62ch;
      font-size: 14px;
    }
    .intro-meta {
      border-left: 1px solid var(--border);
      padding-left: 20px;
      display: grid;
      gap: 6px;
      font-size: 12px;
    }
    .intro-meta div { display: flex; justify-content: space-between; gap: 12px; }
    .intro-meta span:first-child { font-family: var(--mono); color: var(--muted); }
    .intro-meta strong { font-weight: 600; text-align: right; }

    /* Family sections */
    .family { margin-bottom: 48px; }
    .family-head {
      display: flex;
      align-items: baseline;
      justify-content: space-between;
      gap: 16px;
      padding-bottom: 12px;
      border-bottom: 1px solid var(--border-strong);
      margin-bottom: 0;
    }
    .family-head h2 {
      margin: 0;
      font-size: 20px;
      letter-spacing: -0.02em;
      font-weight: 700;
    }
    .family-head .family-note {
      font-family: var(--mono);
      font-size: 11px;
      color: var(--muted);
    }

    /* Architectural 3-col grid with shared crisp borders */
    .mark-grid {
      display: grid;
      grid-template-columns: repeat(3, minmax(0, 1fr));
      border-left: 1px solid var(--border);
    }

    .mark-card {
      border-right: 1px solid var(--border);
      border-bottom: 1px solid var(--border);
      background: var(--surface);
      display: flex;
      flex-direction: column;
      transition: background 140ms var(--ease);
    }
    .mark-card.is-selected {
      background: var(--surface-alt);
      box-shadow: inset 0 0 0 2px var(--accent);
    }

    .card-top {
      display: flex;
      justify-content: space-between;
      align-items: center;
      padding: 12px 16px;
      border-bottom: 1px solid var(--border);
      font-family: var(--mono);
      font-size: 11px;
    }
    .card-id { font-weight: 700; letter-spacing: 0.04em; }
    .card-actions { display: flex; gap: 6px; align-items: center; }
    .star-btn {
      border-radius: 9999px;
      padding: 2px 9px;
      font-size: 11px;
      font-family: var(--mono);
    }
    .star-btn[aria-pressed="true"] {
      background: var(--accent);
      color: var(--accent-ink);
      border-color: var(--accent);
    }

    .card-stage {
      display: grid;
      place-items: center;
      padding: 36px 24px 28px;
      cursor: pointer;
      position: relative;
      background: var(--bg);
      border-bottom: 1px solid var(--border);
    }
    .card-stage svg.hero-mark {
      width: 132px;
      height: 132px;
      color: var(--mark-primary);
      display: block;
      transition: transform 200ms var(--ease);
    }
    .card-stage:hover svg.hero-mark { transform: scale(1.04); }
    .stage-grid-toggle .card-stage,
    .stage-grid-toggle .zoom-box,
    .stage-grid-toggle .cmp-row.grid-target,
    .stage-grid-toggle .hero-sim {
      background-image:
        linear-gradient(to right, rgba(127,127,127,0.16) 1px, transparent 1px),
        linear-gradient(to bottom, rgba(127,127,127,0.16) 1px, transparent 1px);
      background-size: 16.5px 16.5px;
      background-position: center;
    }

    /* Quick How-to-Pick guide & live combo strip */
    .guide-wrap {
      border: 1px solid var(--border);
      background: var(--surface);
      margin-bottom: 36px;
    }
    .guide-steps {
      display: grid;
      grid-template-columns: repeat(3, minmax(0, 1fr));
      border-bottom: 1px solid var(--border);
    }
    .guide-step {
      padding: 16px 18px;
      border-right: 1px solid var(--border);
      display: flex;
      flex-direction: column;
      gap: 6px;
    }
    .guide-step:last-child { border-right: 0; }
    .guide-step-head {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 8px;
    }
    .guide-step-title {
      font-weight: 700;
      font-size: 13px;
      letter-spacing: -0.01em;
    }
    .guide-badge {
      font-family: var(--mono);
      font-size: 10px;
      padding: 2px 7px;
      border: 1px solid var(--border-strong);
      color: var(--ink);
      white-space: nowrap;
    }
    .guide-badge.opt {
      color: var(--muted);
      border-color: var(--border);
    }
    .guide-step p {
      margin: 0;
      font-size: 12px;
      color: var(--muted);
      line-height: 1.45;
    }
    .guide-jump {
      align-self: flex-start;
      margin-top: auto;
      padding: 3px 0;
      font-family: var(--mono);
      font-size: 11px;
      font-weight: 600;
      color: var(--ink);
      border: 0;
      border-bottom: 1px solid var(--border-strong);
    }
    .guide-jump:hover { border-bottom-color: var(--accent); color: var(--accent); }
    .combo-bar {
      padding: 12px 18px;
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      justify-content: space-between;
      gap: 14px;
      background: var(--bg);
    }
    .combo-summary {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: 14px;
      min-width: 0;
    }
    .combo-lockup {
      display: inline-flex;
      align-items: center;
      gap: 9px;
      padding: 6px 12px;
      border: 1px solid var(--border);
      background: var(--surface);
      color: var(--mark-primary);
    }
    .combo-lockup svg.cm { width: 22px; height: 22px; flex-shrink: 0; }
    .combo-lockup svg.cw { height: 13px; width: auto; flex-shrink: 0; }
    .combo-kv {
      font-family: var(--mono);
      font-size: 11px;
      color: var(--muted);
    }
    .combo-kv strong { color: var(--ink); font-weight: 600; }
    .combo-actions {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: 8px;
    }
    #section-marks, #section-wordmarks, #section-motifs {
      scroll-margin-top: 88px;
    }
    .req-pill {
      display: inline-block;
      font-family: var(--mono);
      font-size: 10px;
      font-weight: 600;
      padding: 2px 7px;
      margin-left: 8px;
      vertical-align: middle;
      border: 1px solid var(--border-strong);
      letter-spacing: 0.03em;
    }
    .req-pill.opt { color: var(--muted); border-color: var(--border); }
    .section-desc {
      margin: 6px 0 12px;
      font-size: 13px;
      color: var(--muted);
      max-width: 78ch;
    }

    .size-strip {
      display: grid;
      grid-template-columns: 1fr 1fr;
      border-bottom: 1px solid var(--border);
    }
    .size-cell {
      padding: 10px 14px;
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 10px;
    }
    .size-cell.primary { background: var(--surface); color: var(--mark-primary); border-right: 1px solid var(--border); }
    .size-cell.inverse { background: var(--mark-alt-bg); color: var(--mark-alt-ink); }
    .size-row { display: flex; align-items: center; gap: 10px; }
    .size-label { font-family: var(--mono); font-size: 10px; opacity: 0.7; }

    .card-body {
      padding: 16px;
      display: flex;
      flex-direction: column;
      gap: 8px;
      flex: 1;
    }
    .card-title-row {
      display: flex;
      align-items: baseline;
      justify-content: space-between;
      gap: 10px;
    }
    .card-title { margin: 0; font-size: 17px; font-weight: 700; letter-spacing: -0.02em; }
    .ref-tag { font-family: var(--mono); font-size: 10px; color: var(--muted); }
    .card-copy { margin: 0; font-size: 12.5px; color: var(--muted); line-height: 1.48; }
    .card-why {
      margin: 0;
      padding-top: 8px;
      border-top: 1px solid var(--border);
      font-size: 12px;
      line-height: 1.42;
      color: var(--ink);
    }
    .card-foot {
      padding: 10px 16px;
      border-top: 1px solid var(--border);
      display: flex;
      justify-content: space-between;
      align-items: center;
      gap: 8px;
      margin-top: auto;
    }
    .card-lockup-mini {
      display: flex;
      align-items: center;
      gap: 8px;
      color: var(--mark-primary);
      min-width: 0;
    }
    .card-lockup-mini svg.mini-m { width: 20px; height: 20px; flex-shrink: 0; }
    .card-lockup-mini svg.mini-w { height: 12px; width: auto; }
    .inspect-btn {
      padding: 4px 10px;
      font-family: var(--mono);
      font-size: 11px;
      font-weight: 600;
      background: var(--bg);
    }

    /* Wordmarks & Motifs & Moodboard sections */
    .split-3 {
      display: grid;
      grid-template-columns: repeat(3, minmax(0, 1fr));
      border-left: 1px solid var(--border);
    }
    .wm-card {
      border-right: 1px solid var(--border);
      border-bottom: 1px solid var(--border);
      background: var(--surface);
      padding: 20px;
      display: flex;
      flex-direction: column;
      gap: 14px;
      cursor: pointer;
      transition: background 140ms var(--ease), box-shadow 140ms var(--ease);
    }
    .wm-card:hover { background: var(--surface-alt); box-shadow: inset 0 0 0 1px var(--border-strong); }
    .wm-card:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
    .wm-card.is-active { box-shadow: inset 0 0 0 2px var(--accent); background: var(--surface-alt); }
    .wm-preview-box {
      padding: 28px 18px;
      display: grid;
      place-items: center;
      background: var(--bg);
      border: 1px solid var(--border);
      color: var(--mark-primary);
    }
    .wm-preview-box svg { width: 100%; max-width: 260px; height: auto; display: block; }
    .wm-paired {
      padding: 14px 16px;
      background: var(--mark-alt-bg);
      color: var(--mark-alt-ink);
      display: flex;
      align-items: center;
      justify-content: center;
      gap: 12px;
    }
    .wm-paired svg.pm { width: 26px; height: 26px; flex-shrink: 0; }
    .wm-paired svg.pw { height: 16px; width: auto; }

    .motif-card {
      border-right: 1px solid var(--border);
      border-bottom: 1px solid var(--border);
      background: var(--surface);
      cursor: pointer;
      display: flex;
      flex-direction: column;
      transition: background 140ms var(--ease), box-shadow 140ms var(--ease);
    }
    .motif-card:hover { background: var(--surface-alt); box-shadow: inset 0 0 0 1px var(--border-strong); }
    .motif-card:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
    .motif-card.is-active { box-shadow: inset 0 0 0 2px var(--accent); background: var(--surface-alt); }
    .motif-canvas {
      background: var(--bg);
      color: var(--motif-color);
      border-bottom: 1px solid var(--border);
      overflow: hidden;
      aspect-ratio: 600 / 320;
    }
    .motif-canvas svg { width: 100%; height: 100%; display: block; }
    .motif-meta { padding: 14px 16px; }
    .motif-meta h3 { margin: 0 0 4px; font-size: 14px; font-weight: 700; }
    .motif-meta p { margin: 0; font-size: 12px; color: var(--muted); }

    .ref-grid {
      display: grid;
      grid-template-columns: repeat(4, minmax(0, 1fr));
      border-left: 1px solid var(--border);
    }
    .ref-card {
      border-right: 1px solid var(--border);
      border-bottom: 1px solid var(--border);
      background: var(--surface);
      display: flex;
      flex-direction: column;
    }
    .ref-img-wrap {
      aspect-ratio: 4 / 3;
      background: var(--bg);
      border-bottom: 1px solid var(--border);
      overflow: hidden;
    }
    .ref-img-wrap img { width: 100%; height: 100%; object-fit: cover; display: block; }
    .ref-caption { padding: 10px 12px; font-size: 12px; }
    .ref-caption strong { display: block; margin-bottom: 2px; }
    .ref-caption span { color: var(--muted); font-size: 11px; }

    /* Spotlight view */
    .spot-head {
      display: grid;
      grid-template-columns: minmax(0, 1fr) auto;
      gap: 20px;
      align-items: center;
      padding: 20px 24px;
      border: 1px solid var(--border);
      background: var(--surface);
      margin-bottom: 24px;
    }
    .spot-head h2 { margin: 0 0 4px; font-size: 28px; letter-spacing: -0.03em; }
    .spot-head p { margin: 0; color: var(--muted); max-width: 68ch; }
    .spot-picker {
      display: flex;
      flex-wrap: wrap;
      gap: 4px;
      margin-bottom: 20px;
    }
    .spot-picker button {
      padding: 5px 10px;
      font-family: var(--mono);
      font-size: 11px;
      background: var(--surface);
    }
    .spot-picker button[aria-pressed="true"] {
      background: var(--accent);
      color: var(--accent-ink);
      border-color: var(--accent);
    }

    .spot-grid {
      display: grid;
      grid-template-columns: repeat(12, minmax(0, 1fr));
      gap: 16px;
    }
    .panel {
      border: 1px solid var(--border);
      background: var(--surface);
      display: flex;
      flex-direction: column;
      min-width: 0;
    }
    .panel-head {
      padding: 10px 14px;
      border-bottom: 1px solid var(--border);
      display: flex;
      justify-content: space-between;
      align-items: center;
      font-family: var(--mono);
      font-size: 11px;
      color: var(--muted);
    }
    .panel-head strong { color: var(--ink); font-weight: 600; }
    .panel-body { padding: 20px; flex: 1; }
    .col-12 { grid-column: span 12; }
    .col-8 { grid-column: span 8; }
    .col-6 { grid-column: span 6; }
    .col-4 { grid-column: span 4; }

    /* Hero lockup banner */
    .hero-sim {
      position: relative;
      overflow: hidden;
      min-height: 290px;
      padding: 40px 44px;
      display: flex;
      flex-direction: column;
      justify-content: center;
      gap: 20px;
      border-bottom: 1px solid var(--border);
    }
    .hero-sim.light { background: #f4f2e8; color: #11151b; }
    .hero-sim.dark { background: #0b0e14; color: #f4f2e8; }
    .hero-sim .motif-bg {
      position: absolute;
      right: -40px;
      bottom: -20px;
      width: 68%;
      opacity: 0.14;
      pointer-events: none;
    }
    .hero-sim.cobalt-accent .motif-bg { color: #0755b5; opacity: 0.22; }
    .hero-sim.dark.cobalt-accent .motif-bg { color: #559bff; opacity: 0.25; }
    .hero-lockup {
      display: flex;
      align-items: center;
      gap: 22px;
      position: relative;
      z-index: 1;
    }
    .hero-lockup svg.hm { width: 76px; height: 76px; flex-shrink: 0; }
    .hero-lockup svg.hw { height: 42px; width: auto; }
    .hero-tagline {
      margin: 0;
      font-size: 18px;
      font-weight: 500;
      letter-spacing: -0.015em;
      position: relative;
      z-index: 1;
      opacity: 0.85;
    }

    /* Browser favicon strip */
    .tab-sim {
      display: flex;
      flex-direction: column;
      gap: 12px;
    }
    .browser-bar {
      display: flex;
      align-items: center;
      gap: 6px;
      padding: 8px 10px 0;
      border: 1px solid var(--border);
    }
    .browser-bar.light { background: #e6e3d8; color: #11151b; }
    .browser-bar.dark { background: #070a0f; color: #f4f2e8; }
    .browser-tab {
      display: inline-flex;
      align-items: center;
      gap: 8px;
      padding: 7px 14px;
      font-size: 12px;
      font-weight: 500;
      border-top: 1px solid var(--border);
      border-left: 1px solid var(--border);
      border-right: 1px solid var(--border);
    }
    .browser-bar.light .browser-tab { background: #f4f2e8; }
    .browser-bar.dark .browser-tab { background: #121722; }
    .browser-tab svg { width: 16px; height: 16px; display: block; }
    .scale-ladder {
      display: flex;
      flex-wrap: wrap;
      align-items: flex-end;
      gap: 18px;
      padding-top: 8px;
    }
    .scale-item { display: flex; flex-direction: column; align-items: center; gap: 6px; }
    .scale-item span { font-family: var(--mono); font-size: 10px; color: var(--muted); }
    .zoom-box {
      border: 1px dashed var(--border-strong);
      padding: 10px;
      display: grid;
      place-items: center;
      background: var(--bg);
      color: var(--mark-primary);
    }

    /* Navbar sims */
    .nav-stack { display: grid; gap: 10px; }
    .nav-sim {
      display: flex;
      align-items: center;
      justify-content: space-between;
      padding: 14px 20px;
      border: 1px solid var(--border);
      gap: 16px;
    }
    .nav-sim.light { background: #f4f2e8; color: #11151b; }
    .nav-sim.dark { background: #0b0e14; color: #f4f2e8; }
    .nav-sim.cobalt { background: #0755b5; color: #f4f2e8; border-color: #0755b5; }
    .nav-brand { display: flex; align-items: center; gap: 10px; }
    .nav-brand svg.nm, .nm { width: 26px; height: 26px; flex-shrink: 0; }
    .nav-brand svg.nw, .nw { height: 14px; width: auto; flex-shrink: 0; }
    .nav-links { display: flex; gap: 16px; font-size: 12px; opacity: 0.85; font-weight: 500; }

    /* Stacked square lockup & README */
    .stacked-pair { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; }
    .stacked-tile {
      aspect-ratio: 1 / 1;
      display: flex;
      flex-direction: column;
      align-items: center;
      justify-content: center;
      gap: 16px;
      border: 1px solid var(--border);
      padding: 20px;
    }
    .stacked-tile.light { background: #f4f2e8; color: #11151b; }
    .stacked-tile.dark { background: #0b0e14; color: #f4f2e8; }
    .stacked-tile svg.sm { width: 64px; height: 64px; }
    .stacked-tile svg.sw { height: 18px; width: auto; }

    .readme-mock {
      border: 1px solid var(--border);
      padding: 24px;
      text-align: center;
      display: flex;
      flex-direction: column;
      align-items: center;
      gap: 10px;
    }
    .readme-mock.light { background: #ffffff; color: #1f2328; border-color: #d0d7de; }
    .readme-mock.dark { background: #0d1117; color: #e6edf3; border-color: #30363d; }
    .readme-row { display: flex; align-items: center; gap: 14px; }
    .readme-row svg.rm { width: 42px; height: 42px; }
    .readme-row svg.rw { height: 24px; width: auto; }
    .readme-mock p { margin: 0; font-size: 13px; opacity: 0.82; }

    /* Android adaptive icons */
    .android-row {
      display: grid;
      grid-template-columns: repeat(4, minmax(0, 1fr));
      gap: 16px;
      align-items: center;
      justify-items: center;
    }
    .android-cell { display: flex; flex-direction: column; align-items: center; gap: 8px; }
    .android-cell span { font-family: var(--mono); font-size: 10px; color: var(--muted); text-align: center; }
    .icon-frame {
      width: 108px;
      height: 108px;
      display: grid;
      place-items: center;
      position: relative;
      overflow: hidden;
      border: 1px solid var(--border);
    }
    .icon-frame.circle { border-radius: 9999px; }
    .icon-frame.squircle { border-radius: 28%; }
    .icon-frame.roundrect { border-radius: 20px; }
    .icon-frame.mono-themed { border-radius: 9999px; background: #d6e3f8; color: #112a4a; }
    .icon-frame svg { width: 52px; height: 52px; display: block; position: relative; z-index: 1; }
    .safe-zone-ring {
      display: none;
      position: absolute;
      width: 66px;
      height: 66px;
      border: 1px dashed var(--safe-line);
      border-radius: 9999px;
      z-index: 2;
      pointer-events: none;
    }
    .show-safe .safe-zone-ring { display: block; }

    /* OG card */
    .og-card {
      aspect-ratio: 1200 / 630;
      position: relative;
      overflow: hidden;
      padding: 36px 40px;
      display: flex;
      flex-direction: column;
      justify-content: space-between;
      border: 1px solid var(--border);
    }
    .og-card.light { background: #f4f2e8; color: #11151b; }
    .og-card.dark { background: #0b0e14; color: #f4f2e8; }
    .og-card .motif-bg {
      position: absolute;
      right: -20px;
      top: 0;
      width: 72%;
      height: 100%;
      opacity: 0.17;
      pointer-events: none;
    }
    .og-top { display: flex; align-items: center; gap: 14px; position: relative; z-index: 1; }
    .og-top svg.om { width: 48px; height: 48px; }
    .og-top svg.ow { height: 26px; width: auto; }
    .og-bottom { position: relative; z-index: 1; max-width: 88%; }
    .og-bottom h3 { margin: 0 0 6px; font-size: clamp(18px, 2.2vw, 28px); letter-spacing: -0.025em; line-height: 1.1; }
    .og-bottom code { font-family: var(--mono); font-size: 11px; opacity: 0.72; }

    /* Compare grid */
    .compare-grid {
      display: grid;
      grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
      border-left: 1px solid var(--border);
      border-top: 1px solid var(--border);
    }
    .compare-col {
      border-right: 1px solid var(--border);
      border-bottom: 1px solid var(--border);
      background: var(--surface);
      display: flex;
      flex-direction: column;
    }
    .cmp-row {
      padding: 16px;
      border-bottom: 1px solid var(--border);
      display: flex;
      flex-direction: column;
      align-items: center;
      gap: 8px;
    }
    .cmp-row.dark { background: #0b0e14; color: #f4f2e8; }
    .cmp-row.light { background: #f4f2e8; color: #11151b; }
    .cmp-row.cobalt { background: #0755b5; color: #f4f2e8; }
    .cmp-row small { font-family: var(--mono); font-size: 10px; opacity: 0.72; }

    /* Floating bottom switcher bar */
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
    .switcher-bar .sw-label {
      font-family: var(--mono);
      font-size: 11px;
      padding: 0 10px;
      white-space: nowrap;
    }
    .switcher-bar .copy-pick {
      background: #f4f2e8;
      color: #11151b;
      border-color: #f4f2e8;
    }

    .toast {
      position: fixed;
      bottom: 72px;
      left: 50%;
      transform: translateX(-50%);
      background: #0755b5;
      color: #f4f2e8;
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

    /* Copy / Share Pick modal */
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
      display: flex;
      flex-direction: column;
    }
    .modal-head {
      padding: 14px 18px;
      border-bottom: 1px solid var(--border);
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 12px;
    }
    .modal-head h3 { margin: 0; font-size: 16px; letter-spacing: -0.02em; }
    .modal-body { padding: 18px; display: grid; gap: 12px; }
    .modal-body p { margin: 0; font-size: 12.5px; color: var(--muted); }
    .modal-textarea {
      width: 100%;
      min-height: 92px;
      padding: 12px;
      font-family: var(--mono);
      font-size: 12px;
      line-height: 1.5;
      color: var(--ink);
      background: var(--bg);
      border: 1px solid var(--border-strong);
      resize: vertical;
    }
    .modal-foot {
      padding: 12px 18px;
      border-top: 1px solid var(--border);
      display: flex;
      justify-content: flex-end;
      gap: 8px;
      flex-wrap: wrap;
    }

    .hidden { display: none !important; }

    @media (max-width: 1080px) {
      .mark-grid, .split-3, .guide-steps { grid-template-columns: repeat(2, minmax(0, 1fr)); }
      .guide-step:nth-child(2) { border-right: 0; }
      .guide-step:nth-child(3) { grid-column: span 2; border-top: 1px solid var(--border); }
      .ref-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
      .col-8, .col-6, .col-4 { grid-column: span 12; }
      .intro { grid-template-columns: 1fr; }
      .intro-meta { border-left: 0; border-top: 1px solid var(--border); padding-left: 0; padding-top: 12px; }
    }
    @media (max-width: 680px) {
      .mark-grid, .split-3, .ref-grid, .guide-steps { grid-template-columns: 1fr; }
      .guide-step { border-right: 0; border-bottom: 1px solid var(--border); }
      .guide-step:last-child { border-bottom: 0; grid-column: auto; border-top: 0; }
      .android-row { grid-template-columns: repeat(2, minmax(0, 1fr)); }
      .hero-sim { padding: 24px 20px; }
      .hero-lockup { flex-direction: column; align-items: flex-start; gap: 12px; }
    }
  </style>
</head>
<body>
  <header class="topbar">
    <div class="brand-stub">
      <div id="topbar-mark"></div>
      <div>
        <div class="brand-title">Lomus Brand Mark Studio</div>
        <div class="brand-sub">Prototype · Wayfinder #151 · 12 Marks · 3 Wordmarks · 3 Motifs</div>
      </div>
    </div>
    <div class="toolbar-groups">
      <div class="seg" role="group" aria-label="View mode">
        <button data-view="gallery" aria-pressed="true">Gallery</button>
        <button data-view="spotlight" aria-pressed="false">Spotlight Lab</button>
        <button data-view="compare" aria-pressed="false">Compare</button>
      </div>
      <div class="seg" role="group" aria-label="Polarity and color">
        <button data-theme="mono-light" aria-pressed="true">Mono Light</button>
        <button data-theme="mono-dark" aria-pressed="false">Mono Dark</button>
        <button data-theme="cobalt-light" aria-pressed="false">Cobalt Light</button>
        <button data-theme="cobalt-dark" aria-pressed="false">Cobalt Dark</button>
      </div>
      <button type="button" class="pill-btn" id="grid-toggle" aria-pressed="false" title="Toggle construction grid overlay (G)">Grid</button>
    </div>
  </header>

  <main>
    <section id="view-gallery"></section>
    <section id="view-spotlight" class="hidden"></section>
    <section id="view-compare" class="hidden"></section>
  </main>

  <nav class="switcher-bar" aria-label="Prototype switcher">
    <button type="button" id="prev-mark" title="Previous concept (←)">←</button>
    <span class="sw-label" id="sw-label">1A · Pinch L</span>
    <button type="button" id="next-mark" title="Next concept (→)">→</button>
    <button type="button" id="cycle-wm" title="Cycle custom vector wordmark (W)">WM: LUVI-Cut</button>
    <button type="button" id="cycle-motif" title="Cycle optional brand motif (M)">Motif: Phase S-Stream</button>
    <button type="button" id="open-pick-modal" title="View or manually copy your pick text">Summary</button>
    <button type="button" id="copy-pick" class="copy-pick" title="Copy pick summary to clipboard">Copy Pick (1)</button>
  </nav>
  <div class="toast" id="toast" role="status" aria-live="polite">Copied pick to clipboard</div>

  <div class="modal-backdrop hidden" id="pick-modal" role="dialog" aria-modal="true" aria-labelledby="pick-modal-title">
    <div class="modal-card">
      <div class="modal-head">
        <h3 id="pick-modal-title">Your Brand Pick Summary</h3>
        <button type="button" class="pill-btn" id="close-pick-modal" aria-label="Close">Close</button>
      </div>
      <div class="modal-body">
        <p id="pick-modal-hint">Select and copy this line, then paste it back in chat to finalize or refine.</p>
        <textarea class="modal-textarea" id="pick-textarea" readonly aria-label="Brand pick summary"></textarea>
      </div>
      <div class="modal-foot">
        <button type="button" class="pill-btn" id="copy-url-btn">Copy Share URL</button>
        <button type="button" class="pill-btn primary" id="modal-copy-btn">Copy Pick Text</button>
      </div>
    </div>
  </div>

  <script>
    const DATA = __ASSETS_JSON__;
    const TAGLINE = "Your music, bit-exact across every device.";

    const state = {
      view: "gallery",
      theme: "mono-light",
      markId: "1a",
      wmId: "luvi",
      motifId: "stream",
      showGrid: false,
      showSafeZone: true,
      shortlist: new Set(),
    };

    function readUrl() {
      const p = new URLSearchParams(location.search);
      if (["gallery", "spotlight", "compare"].includes(p.get("view"))) state.view = p.get("view");
      if (["mono-light", "mono-dark", "cobalt-light", "cobalt-dark"].includes(p.get("theme"))) state.theme = p.get("theme");
      if (DATA.marks.some(m => m.id === p.get("mark"))) state.markId = p.get("mark");
      if (DATA.wordmarks.some(w => w.id === p.get("wm"))) state.wmId = p.get("wm");
      if (p.get("motif") === "none" || DATA.motifs.some(m => m.id === p.get("motif"))) state.motifId = p.get("motif");
      if (p.get("short")) p.get("short").split(",").filter(id => DATA.marks.some(m => m.id === id)).forEach(id => state.shortlist.add(id));
    }

    function writeUrl() {
      const p = new URLSearchParams();
      p.set("view", state.view);
      p.set("theme", state.theme);
      p.set("mark", state.markId);
      p.set("wm", state.wmId);
      p.set("motif", state.motifId);
      if (state.shortlist.size) p.set("short", [...state.shortlist].join(","));
      try {
        history.replaceState(null, "", `?${p.toString()}`);
      } catch {
        // Ignore in sandboxed/srcdoc viewers where replaceState is blocked.
      }
    }

    const NO_MOTIF = { id: "none", name: "None (clean background)", viewBox: "0 0 600 320", svg: "" };
    const getMark = (id = state.markId) => DATA.marks.find(m => m.id === id) || DATA.marks[0];
    const getWm = (id = state.wmId) => DATA.wordmarks.find(w => w.id === id) || DATA.wordmarks[0];
    const getMotif = (id = state.motifId) => id === "none" ? NO_MOTIF : (DATA.motifs.find(m => m.id === id) || DATA.motifs[0]);
    const shortWmName = (wm) => wm.name.split(" ")[0];
    const shortMotifName = (mt) => mt.id === "none" ? "None" : mt.name;

    const markSvg = (mark, cls = "", size = null) =>
      `<svg class="${cls}" viewBox="0 0 100 100" fill="currentColor" ${size ? `width="${size}" height="${size}"` : ""} aria-hidden="true">${mark.svg}</svg>`;

    const wmSvg = (wm, cls = "") =>
      `<svg class="${cls}" viewBox="${wm.viewBox}" fill="currentColor" aria-label="${wm.label}">${wm.svg}</svg>`;

    const motifSvg = (motif, cls = "") =>
      motif.id === "none" ? "" : `<svg class="${cls}" viewBox="${motif.viewBox}" preserveAspectRatio="xMidYMid slice" aria-hidden="true">${motif.svg}</svg>`;

    function isCobalt() { return state.theme.startsWith("cobalt"); }

    function showToast(msg) {
      const toast = document.getElementById("toast");
      toast.textContent = msg;
      toast.classList.add("show");
      clearTimeout(showToast._t);
      showToast._t = setTimeout(() => toast.classList.remove("show"), 2000);
    }

    function toggleShortlist(id) {
      if (state.shortlist.has(id)) state.shortlist.delete(id);
      else state.shortlist.add(id);
      render();
    }

    function setView(view) {
      state.view = view;
      render();
      window.scrollTo({ top: 0, behavior: "auto" });
    }

    function buildPickSummary() {
      const picks = state.shortlist.size ? [...state.shortlist] : [state.markId];
      const names = picks.map(id => {
        const x = getMark(id);
        return `${x.id.toUpperCase()} (${x.name})`;
      }).join(", ");
      const motifLabel = state.motifId === "none" ? "None (clean background)" : getMotif().name;
      return `Lomus #151 Brand Pick — Marks: ${names} | Wordmark: ${getWm().name} | Motif: ${motifLabel} | Last viewed polarity: ${state.theme}`;
    }

    async function copyText(txt) {
      try {
        if (navigator.clipboard && navigator.clipboard.writeText) {
          await navigator.clipboard.writeText(txt);
          return true;
        }
      } catch {
        // Fall through to execCommand fallback.
      }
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

    function openPickModal(hint = "Select and copy this line, then paste it back in chat to finalize or refine.") {
      const modal = document.getElementById("pick-modal");
      const ta = document.getElementById("pick-textarea");
      document.getElementById("pick-modal-hint").textContent = hint;
      ta.value = buildPickSummary();
      modal.classList.remove("hidden");
      clearTimeout(openPickModal._t);
      openPickModal._t = setTimeout(() => { ta.focus(); ta.select(); }, 20);
    }

    function closePickModal() {
      clearTimeout(openPickModal._t);
      const ta = document.getElementById("pick-textarea");
      if (document.activeElement === ta) ta.blur();
      document.getElementById("pick-modal").classList.add("hidden");
    }

    function renderGallery() {
      const activeMark = getMark();
      const wm = getWm();
      const motif = getMotif();
      const families = [1, 2, 3, 4].map(f => ({
        id: f,
        marks: DATA.marks.filter(m => m.family === f),
      }));

      const html = `
        <div class="intro">
          <div>
            <h1>Sculptural Hi-Fi marks built to survive 16px.</h1>
            <p>
              Twelve single-ink SVG concepts across four Lomus-native families — judged pure monochrome first,
              paired with three custom vector wordmarks and three optional Soundaura-inspired stream motifs.
              Click any mark to open the real-size lab (favicons, navbar, hero, README, Android adaptive icon masks).
            </p>
          </div>
          <div class="intro-meta">
            <div><span>Canonical tagline</span><strong>“${TAGLINE}”</strong></div>
            <div><span>Palette anchor</span><strong>#F4F2E8 / #0B0E14 / #0755B5</strong></div>
            <div><span>Banned clichés</span><strong>0 notes · 0 headphones · 0 clouds</strong></div>
            <div><span>Keyboard</span><strong>← → marks · W wordmark · M motif · T theme · G grid</strong></div>
          </div>
        </div>

        <section class="guide-wrap" aria-label="How to pick">
          <div class="guide-steps">
            <div class="guide-step">
              <div class="guide-step-head">
                <span class="guide-step-title">1. Pick a Logo Mark (Icon)</span>
                <span class="guide-badge">REQUIRED</span>
              </div>
              <p>The standalone symbol (<code>1A–4C</code>) used for favicons, Android app icons, and paired lockups. Star 1–4 favorites to compare them head-to-head, or click any symbol to inspect it in Spotlight Lab.</p>
              <button type="button" class="guide-jump" data-scroll="#section-marks">Jump to marks ↓</button>
            </div>
            <div class="guide-step">
              <div class="guide-step-head">
                <span class="guide-step-title">2. Pick a Wordmark (Logo Text)</span>
                <span class="guide-badge">FOR LOCKUPS</span>
              </div>
              <p>Custom-drawn vector “LOMUS” lettering — <strong>separate from the icon mark</strong>. You pick both and mix-and-match freely: the wordmark pairs beside your chosen icon on the website navbar, hero, README, and OG cards.</p>
              <button type="button" class="guide-jump" data-scroll="#section-wordmarks">Jump to wordmarks ↓</button>
            </div>
            <div class="guide-step">
              <div class="guide-step-head">
                <span class="guide-step-title">3. Pick a Brand Motif (Pattern)</span>
                <span class="guide-badge opt">OPTIONAL</span>
              </div>
              <p>Subtle sweeping line art placed <strong>behind</strong> hero banners, OG social cards, and marketing headers — never inside app icons or favicons. Pick one, or choose “None” for a clean plain background.</p>
              <button type="button" class="guide-jump" data-scroll="#section-motifs">Jump to motifs ↓</button>
            </div>
          </div>
          <div class="combo-bar">
            <div class="combo-summary">
              <div class="combo-lockup" title="Live preview of your selected mark + wordmark lockup">
                ${markSvg(activeMark, "cm")}
                ${wmSvg(wm, "cw")}
              </div>
              <span class="combo-kv">Active: <strong>${activeMark.id.toUpperCase()} ${activeMark.name}</strong></span>
              <span class="combo-kv">Wordmark: <strong>${wm.name}</strong></span>
              <span class="combo-kv">Motif: <strong>${motif.id === "none" ? "None" : motif.name}</strong></span>
              <span class="combo-kv">Shortlist: <strong>${state.shortlist.size}</strong></span>
            </div>
            <div class="combo-actions">
              <button type="button" class="pill-btn" data-open="${activeMark.id}">Open Spotlight →</button>
              <button type="button" class="pill-btn primary" data-copy-trigger="1">Copy Pick</button>
            </div>
          </div>
        </section>

        <div id="section-marks"></div>
        ${families.map(f => `
          <section class="family">
            <div class="family-head">
              <h2>Family ${f.id} — ${f.marks[0].familyName}</h2>
              <span class="family-note">${f.marks[0].familyNote}</span>
            </div>
            <div class="mark-grid">
              ${f.marks.map(m => {
                const starred = state.shortlist.has(m.id);
                const selected = state.markId === m.id;
                return `
                  <article class="mark-card ${selected ? "is-selected" : ""}" data-card-mark="${m.id}">
                    <div class="card-top">
                      <span class="card-id">${m.id.toUpperCase()}</span>
                      <div class="card-actions">
                        <button type="button" class="star-btn" data-star="${m.id}" aria-pressed="${starred}">${starred ? "★ Shortlisted" : "☆ Shortlist"}</button>
                      </div>
                    </div>
                    <div class="card-stage" data-open="${m.id}" role="button" tabindex="0" title="Open ${m.name} in Spotlight Lab">
                      ${markSvg(m, "hero-mark")}
                    </div>
                    <div class="size-strip">
                      <div class="size-cell primary">
                        <div class="size-row">
                          ${markSvg(m, "", 16)}
                          ${markSvg(m, "", 32)}
                        </div>
                        <span class="size-label">16 · 32</span>
                      </div>
                      <div class="size-cell inverse">
                        <div class="size-row">
                          ${markSvg(m, "", 16)}
                          ${markSvg(m, "", 32)}
                        </div>
                        <span class="size-label">INV</span>
                      </div>
                    </div>
                    <div class="card-body">
                      <div class="card-title-row">
                        <h3 class="card-title">${m.name}</h3>
                        <span class="ref-tag">ref: ${m.ref.replace(/^\d+-/, "").replace(/\.\w+$/, "")}</span>
                      </div>
                      <p class="card-copy">${m.concept}</p>
                      <p class="card-why">${m.why}</p>
                    </div>
                    <div class="card-foot">
                      <div class="card-lockup-mini">
                        ${markSvg(m, "mini-m")}
                        ${wmSvg(wm, "mini-w")}
                      </div>
                      <button type="button" class="inspect-btn" data-open="${m.id}">Inspect →</button>
                    </div>
                  </article>
                `;
              }).join("")}
            </div>
          </section>
        `).join("")}

        <section class="family" id="section-wordmarks">
          <div class="family-head">
            <h2>Custom Vector Wordmarks <span class="req-pill">REQUIRED FOR LOCKUPS</span></h2>
            <span class="family-note">Click any wordmark card to pair it globally with every icon</span>
          </div>
          <p class="section-desc">
            A <strong>wordmark</strong> is the custom-drawn “LOMUS” text logo (pure SVG paths — zero font dependency). It is <strong>separate from the icon mark</strong> above: pick one wordmark to sit beside your chosen icon in navbars, hero banners, the GitHub README, and OG cards.
          </p>
          <div class="split-3">
            ${DATA.wordmarks.map(w => `
              <div class="wm-card ${state.wmId === w.id ? "is-active" : ""}" data-wm="${w.id}" role="button" tabindex="0" aria-pressed="${state.wmId === w.id}">
                <div style="display:flex;justify-content:space-between;align-items:baseline;">
                  <strong>${w.name}</strong>
                  <span class="ref-tag">${state.wmId === w.id ? "✓ ACTIVE" : "CLICK TO SELECT"}</span>
                </div>
                <div class="wm-preview-box">${wmSvg(w)}</div>
                <div class="wm-paired">
                  ${markSvg(activeMark, "pm")}
                  ${wmSvg(w, "pw")}
                </div>
                <p class="card-copy">${w.note}</p>
              </div>
            `).join("")}
          </div>
        </section>

        <section class="family" id="section-motifs">
          <div class="family-head">
            <h2>Brand Graphic Motifs <span class="req-pill opt">OPTIONAL</span></h2>
            <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap;">
              <span class="family-note">Background art behind Heroes &amp; OG cards</span>
              <button type="button" class="star-btn" data-motif="none" aria-pressed="${state.motifId === "none"}">${state.motifId === "none" ? "✓ None selected" : "Use none"}</button>
            </div>
          </div>
          <p class="section-desc">
            Motifs are decorative background textures (inspired by Soundaura’s sweeping lines) used softly behind website hero sections and social cards — <strong>not</strong> inside the app icon or favicon. Click one to preview it in Spotlight Lab, or click <strong>Use none</strong> if you prefer clean flat surfaces.
          </p>
          <div class="split-3">
            ${DATA.motifs.map(mt => `
              <div class="motif-card ${state.motifId === mt.id ? "is-active" : ""}" data-motif="${mt.id}" role="button" tabindex="0" aria-pressed="${state.motifId === mt.id}">
                <div class="motif-canvas">${motifSvg(mt)}</div>
                <div class="motif-meta">
                  <h3>${mt.name} ${state.motifId === mt.id ? "· ✓ Active" : ""}</h3>
                  <p>${mt.note}</p>
                </div>
              </div>
            `).join("")}
          </div>
        </section>

        <section class="family">
          <div class="family-head">
            <h2>Owner Reference Moodboard</h2>
            <span class="family-note">Visual taste anchors from #150</span>
          </div>
          <div class="ref-grid">
            <div class="ref-card"><div class="ref-img-wrap"><img src="refs/01-soundaura.jpg" alt="Soundaura reference" /></div><div class="ref-caption"><strong>Soundaura (#1 favorite)</strong><span>Bold rounded letterplay, pinch joint, parallel wave motif</span></div></div>
            <div class="ref-card"><div class="ref-img-wrap"><img src="refs/04-folded-l.jpg" alt="Folded L reference" /></div><div class="ref-caption"><strong>Folded Tilted L (#2 favorite)</strong><span>Forward slant, solid mass + crisp hollow loop</span></div></div>
            <div class="ref-card"><div class="ref-img-wrap"><img src="refs/03-luvi-wordmark.jpg" alt="LUVI wordmark reference" /></div><div class="ref-caption"><strong>LUVI Wordmark (Text favorite)</strong><span>Heavy rounded caps, slanted L cut, dark grid glow</span></div></div>
            <div class="ref-card"><div class="ref-img-wrap"><img src="refs/02-monochrome-grid.png" alt="Monochrome 6-mark reference" /></div><div class="ref-caption"><strong>6-Mark Taste Atlas</strong><span>S-river, 3 parallel tracks, stepped curves, pinch cross</span></div></div>
          </div>
        </section>
      `;
      document.getElementById("view-gallery").innerHTML = html;
    }

    function renderSpotlight() {
      const m = getMark();
      const wm = getWm();
      const motif = getMotif();
      const cobaltClass = isCobalt() ? "cobalt-accent" : "";
      const starred = state.shortlist.has(m.id);
      const androidAccent = isCobalt() ? m.androidBg : "#11151b";

      const html = `
        <div class="spot-picker" aria-label="Pick concept">
          ${DATA.marks.map(x => `<button data-mark="${x.id}" aria-pressed="${x.id === m.id}">${x.id.toUpperCase()} ${x.name}</button>`).join("")}
        </div>

        <div class="spot-head">
          <div>
            <h2>${m.id.toUpperCase()} — ${m.name}</h2>
            <p>${m.concept} <strong>${m.why}</strong></p>
          </div>
          <div style="display:flex;gap:8px;flex-wrap:wrap;">
            <button class="pill-btn ${starred ? "primary" : ""}" data-star="${m.id}">${starred ? "★ Shortlisted" : "☆ Shortlist"}</button>
            <button class="pill-btn" data-view="gallery">← All 12</button>
          </div>
        </div>

        <div class="spot-grid">
          <div class="panel col-12">
            <div class="panel-head">
              <strong>Hero Lockup — Flagship Showcase (Light &amp; Dark)</strong>
              <span>Motif: ${motif.name} · Wordmark: ${wm.name}</span>
            </div>
            <div class="hero-sim light ${cobaltClass}">
              <div class="motif-bg">${motifSvg(motif)}</div>
              <div class="hero-lockup" style="color:${isCobalt() ? "#0755b5" : "#11151b"}">
                ${markSvg(m, "hm")}
                <span style="color:#11151b">${wmSvg(wm, "hw")}</span>
              </div>
              <p class="hero-tagline">${TAGLINE}</p>
            </div>
            <div class="hero-sim dark ${cobaltClass}">
              <div class="motif-bg">${motifSvg(motif)}</div>
              <div class="hero-lockup" style="color:${isCobalt() ? "#559bff" : "#f4f2e8"}">
                ${markSvg(m, "hm")}
                <span style="color:#f4f2e8">${wmSvg(wm, "hw")}</span>
              </div>
              <p class="hero-tagline">${TAGLINE}</p>
            </div>
          </div>

          <div class="panel col-6">
            <div class="panel-head"><strong>Favicon &amp; Scale Ladder</strong><span>Real 16px + 32px tab stress test</span></div>
            <div class="panel-body tab-sim">
              <div class="browser-bar light">
                <div class="browser-tab">${markSvg(m, "", 16)}<span>Lomus — Bit-Exact Music Sync</span></div>
                <span style="font-size:11px;opacity:0.5;padding:0 8px;">Docs</span>
              </div>
              <div class="browser-bar dark">
                <div class="browser-tab">${markSvg(m, "", 16)}<span>Lomus — Bit-Exact Music Sync</span></div>
                <span style="font-size:11px;opacity:0.5;padding:0 8px;">Docs</span>
              </div>
              <div class="scale-ladder">
                ${[16, 24, 32, 48, 84].map(px => `
                  <div class="scale-item">
                    <div class="zoom-box">${markSvg(m, "", px)}</div>
                    <span>${px}px</span>
                  </div>
                `).join("")}
              </div>
            </div>
          </div>

          <div class="panel col-6">
            <div class="panel-head"><strong>Website Navbar Lockup</strong><span>Light · Dark · Cobalt inversion</span></div>
            <div class="panel-body nav-stack">
              <div class="nav-sim light">
                <div class="nav-brand">
                  <span style="color:${isCobalt() ? "#0755b5" : "#11151b"};display:flex;">${markSvg(m, "nm")}</span>
                  ${wmSvg(wm, "nw")}
                </div>
                <div class="nav-links"><span>Features</span><span>Docs</span><span>GitHub</span></div>
              </div>
              <div class="nav-sim dark">
                <div class="nav-brand">
                  <span style="color:${isCobalt() ? "#559bff" : "#f4f2e8"};display:flex;">${markSvg(m, "nm")}</span>
                  ${wmSvg(wm, "nw")}
                </div>
                <div class="nav-links"><span>Features</span><span>Docs</span><span>GitHub</span></div>
              </div>
              <div class="nav-sim cobalt">
                <div class="nav-brand">
                  ${markSvg(m, "nm")}
                  ${wmSvg(wm, "nw")}
                </div>
                <div class="nav-links"><span>Features</span><span>Docs</span><span>GitHub</span></div>
              </div>
            </div>
          </div>

          <div class="panel col-6">
            <div class="panel-head">
              <strong>Android Adaptive Icon (108dp / 66dp safe zone)</strong>
              <button class="star-btn" id="safe-toggle" aria-pressed="${state.showSafeZone}">Safe zone</button>
            </div>
            <div class="panel-body ${state.showSafeZone ? "show-safe" : ""}">
              <div class="android-row">
                <div class="android-cell">
                  <div class="icon-frame circle" style="background:${androidAccent};color:#f4f2e8">
                    ${markSvg(m)}<span class="safe-zone-ring"></span>
                  </div>
                  <span>Circle</span>
                </div>
                <div class="android-cell">
                  <div class="icon-frame squircle" style="background:#f4f2e8;color:${isCobalt() ? "#0755b5" : "#11151b"}">
                    ${markSvg(m)}<span class="safe-zone-ring"></span>
                  </div>
                  <span>Squircle</span>
                </div>
                <div class="android-cell">
                  <div class="icon-frame roundrect" style="background:#0b0e14;color:#f4f2e8">
                    ${markSvg(m)}<span class="safe-zone-ring"></span>
                  </div>
                  <span>Rounded Sq</span>
                </div>
                <div class="android-cell">
                  <div class="icon-frame mono-themed">
                    ${markSvg(m)}<span class="safe-zone-ring"></span>
                  </div>
                  <span>API 33+ Mono</span>
                </div>
              </div>
            </div>
          </div>

          <div class="panel col-6">
            <div class="panel-head"><strong>Stacked Square Lockup &amp; Org Avatar</strong><span>1:1 light &amp; dark polarity</span></div>
            <div class="panel-body">
              <div class="stacked-pair">
                <div class="stacked-tile light">
                  <span style="color:${isCobalt() ? "#0755b5" : "#11151b"};display:flex;">${markSvg(m, "sm")}</span>
                  ${wmSvg(wm, "sw")}
                </div>
                <div class="stacked-tile dark">
                  <span style="color:${isCobalt() ? "#559bff" : "#f4f2e8"};display:flex;">${markSvg(m, "sm")}</span>
                  ${wmSvg(wm, "sw")}
                </div>
              </div>
            </div>
          </div>

          <div class="panel col-6">
            <div class="panel-head"><strong>GitHub README Header (&lt;picture&gt; Light / Dark)</strong><span>Repo preview</span></div>
            <div class="panel-body" style="display:grid;gap:12px;">
              <div class="readme-mock light">
                <div class="readme-row">
                  <span style="color:${isCobalt() ? "#0755b5" : "#11151b"};display:flex;">${markSvg(m, "rm")}</span>
                  ${wmSvg(wm, "rw")}
                </div>
                <p>${TAGLINE}</p>
              </div>
              <div class="readme-mock dark">
                <div class="readme-row">
                  <span style="color:${isCobalt() ? "#559bff" : "#f4f2e8"};display:flex;">${markSvg(m, "rm")}</span>
                  ${wmSvg(wm, "rw")}
                </div>
                <p>${TAGLINE}</p>
              </div>
            </div>
          </div>

          <div class="panel col-6">
            <div class="panel-head"><strong>Social / OG Card (1200×630 ratio)</strong><span>Motif: ${motif.name}</span></div>
            <div class="panel-body" style="display:grid;gap:12px;">
              <div class="og-card dark">
                <div class="motif-bg" style="color:${isCobalt() ? "#559bff" : "#f4f2e8"}">${motifSvg(motif)}</div>
                <div class="og-top">
                  <span style="color:${isCobalt() ? "#559bff" : "#f4f2e8"};display:flex;">${markSvg(m, "om")}</span>
                  ${wmSvg(wm, "ow")}
                </div>
                <div class="og-bottom">
                  <h3>${TAGLINE}</h3>
                  <code>github.com/Owaisshaikh11/lomus · open source · linux · windows · android</code>
                </div>
              </div>
            </div>
          </div>
        </div>
      `;
      document.getElementById("view-spotlight").innerHTML = html;
    }

    function renderCompare() {
      const defaults = ["1a", "2a", "3b", "4a"];
      const usingDefaults = state.shortlist.size < 2;
      const ids = usingDefaults
        ? [...new Set([...state.shortlist, ...defaults])].slice(0, 4)
        : [...state.shortlist].slice(0, 4);
      const wm = getWm();

      const html = `
        <div class="spot-head">
          <div>
            <h2>Side-by-Side Showdown</h2>
            <p>${usingDefaults
              ? (state.shortlist.size === 1
                ? `Showing your starred mark (${ids[0].toUpperCase()}) alongside standout picks from the other families. Star 1–3 more marks in Gallery to compare only your shortlist.`
                : "Showing 1 standout pick from each family (1A, 2A, 3B, 4A). Star 2–4 marks in the Gallery to compare your exact shortlist here.")
              : `Comparing your ${ids.length} shortlisted marks head-to-head across real surfaces.`}</p>
          </div>
          <button type="button" class="pill-btn" data-view="gallery">← Edit Shortlist</button>
        </div>

        <div class="compare-grid">
          ${ids.map(id => {
            const m = getMark(id);
            const starred = state.shortlist.has(m.id);
            return `
              <div class="compare-col">
                <div class="card-top">
                  <span class="card-id">${m.id.toUpperCase()} · ${m.name}</span>
                  <div class="card-actions">
                    <button type="button" class="star-btn" data-star="${m.id}" aria-pressed="${starred}">${starred ? "★" : "☆"}</button>
                    <button type="button" class="inspect-btn" data-open="${m.id}">Lab</button>
                  </div>
                </div>
                <div class="cmp-row light grid-target">
                  <span style="color:${isCobalt() ? "#0755b5" : "#11151b"};display:flex;">${markSvg(m, "", 96)}</span>
                  <small>Hero Light</small>
                </div>
                <div class="cmp-row dark grid-target">
                  <span style="color:${isCobalt() ? "#559bff" : "#f4f2e8"};display:flex;">${markSvg(m, "", 96)}</span>
                  <small>Hero Dark</small>
                </div>
                <div class="cmp-row light" style="flex-direction:row;justify-content:center;gap:14px;">
                  ${markSvg(m, "", 16)} ${markSvg(m, "", 32)}
                  <small>16 / 32px</small>
                </div>
                <div class="cmp-row dark" style="flex-direction:row;justify-content:center;gap:10px;">
                  <span style="color:${isCobalt() ? "#559bff" : "#f4f2e8"};display:flex;">${markSvg(m, "", 24)}</span>
                  ${wmSvg(wm, "nw")}
                </div>
                <div class="cmp-row cobalt" style="flex-direction:row;justify-content:center;gap:10px;">
                  ${markSvg(m, "", 24)}
                  ${wmSvg(wm, "nw")}
                </div>
                <div class="cmp-row light">
                  <div class="icon-frame circle" style="width:76px;height:76px;background:${isCobalt() ? m.androidBg : "#11151b"};color:#f4f2e8;">
                    ${markSvg(m, "", 38)}
                  </div>
                  <small>Android Circle</small>
                </div>
              </div>
            `;
          }).join("")}
        </div>
      `;
      document.getElementById("view-compare").innerHTML = html;
    }

    function render() {
      document.documentElement.dataset.theme = state.theme;
      document.body.classList.toggle("stage-grid-toggle", state.showGrid);

      document.querySelectorAll("button[data-view]").forEach(btn => {
        if (btn.closest(".seg")) btn.setAttribute("aria-pressed", String(btn.dataset.view === state.view));
      });
      document.querySelectorAll("button[data-theme]").forEach(btn => {
        btn.setAttribute("aria-pressed", String(btn.dataset.theme === state.theme));
      });
      document.getElementById("grid-toggle").setAttribute("aria-pressed", String(state.showGrid));

      document.getElementById("view-gallery").classList.toggle("hidden", state.view !== "gallery");
      document.getElementById("view-spotlight").classList.toggle("hidden", state.view !== "spotlight");
      document.getElementById("view-compare").classList.toggle("hidden", state.view !== "compare");

      const m = getMark();
      const wm = getWm();
      const motif = getMotif();
      document.getElementById("topbar-mark").innerHTML = markSvg(m, "", 24);
      document.getElementById("sw-label").textContent = `${m.id.toUpperCase()} · ${m.name}`;
      document.getElementById("cycle-wm").textContent = `WM: ${shortWmName(wm)}`;
      document.getElementById("cycle-motif").textContent = `Motif: ${shortMotifName(motif)}`;
      document.getElementById("copy-pick").textContent = `Copy Pick (${state.shortlist.size || 1})`;

      if (state.view === "gallery") renderGallery();
      else if (state.view === "spotlight") renderSpotlight();
      else renderCompare();

      writeUrl();
    }

    function stepMark(delta) {
      const idx = DATA.marks.findIndex(m => m.id === state.markId);
      state.markId = DATA.marks[(idx + delta + DATA.marks.length) % DATA.marks.length].id;
      render();
      if (state.view === "gallery") {
        const card = document.querySelector(`[data-card-mark="${state.markId}"]`);
        if (card) card.scrollIntoView({ behavior: "smooth", block: "nearest" });
      }
    }

    function cycleWm() {
      const idx = DATA.wordmarks.findIndex(w => w.id === state.wmId);
      state.wmId = DATA.wordmarks[(idx + 1) % DATA.wordmarks.length].id;
      render();
      showToast(`Wordmark: ${getWm().name}`);
    }

    function cycleMotif() {
      const order = [...DATA.motifs.map(m => m.id), "none"];
      state.motifId = order[(order.indexOf(state.motifId) + 1) % order.length];
      render();
      showToast(`Motif: ${getMotif().name}`);
    }

    function cycleTheme() {
      const order = ["mono-light", "mono-dark", "cobalt-light", "cobalt-dark"];
      state.theme = order[(order.indexOf(state.theme) + 1) % order.length];
      render();
    }

    async function copyPick() {
      const txt = buildPickSummary();
      const ok = await copyText(txt);
      if (ok) {
        showToast("Copied pick summary to clipboard");
      } else {
        openPickModal("Your browser blocked automatic clipboard access — press Ctrl/Cmd+C to copy your pick below.");
      }
    }

    document.addEventListener("click", (e) => {
      if (e.target.id === "pick-modal") { closePickModal(); return; }
      if (e.target.closest("#close-pick-modal")) { closePickModal(); return; }
      if (e.target.closest("#open-pick-modal")) { openPickModal(); return; }
      if (e.target.closest("#modal-copy-btn")) {
        const ta = document.getElementById("pick-textarea");
        ta.focus();
        ta.select();
        copyText(ta.value).then(ok => showToast(ok ? "Copied pick summary to clipboard" : "Text selected — press Ctrl/Cmd+C"));
        return;
      }
      if (e.target.closest("#copy-url-btn")) {
        copyText(location.href).then(ok => showToast(ok ? "Copied share URL to clipboard" : "Could not access clipboard"));
        return;
      }
      const scrollBtn = e.target.closest("[data-scroll]");
      if (scrollBtn) {
        const target = document.querySelector(scrollBtn.dataset.scroll);
        if (target) target.scrollIntoView({ behavior: "smooth", block: "start" });
        return;
      }
      if (e.target.closest("[data-copy-trigger]")) { copyPick(); return; }
      const starBtn = e.target.closest("button[data-star]");
      if (starBtn) { toggleShortlist(starBtn.dataset.star); return; }
      const openBtn = e.target.closest("[data-open]");
      if (openBtn) {
        state.markId = openBtn.dataset.open;
        setView("spotlight");
        return;
      }
      const viewBtn = e.target.closest("button[data-view]");
      if (viewBtn) { setView(viewBtn.dataset.view); return; }
      const themeBtn = e.target.closest("button[data-theme]");
      if (themeBtn) { state.theme = themeBtn.dataset.theme; render(); return; }
      const markBtn = e.target.closest("button[data-mark]");
      if (markBtn) { state.markId = markBtn.dataset.mark; render(); return; }
      const wmBtn = e.target.closest("[data-wm]");
      if (wmBtn) {
        state.wmId = wmBtn.dataset.wm;
        render();
        showToast(`Wordmark: ${getWm().name}`);
        return;
      }
      const motifBtn = e.target.closest("[data-motif]");
      if (motifBtn) {
        state.motifId = motifBtn.dataset.motif;
        render();
        showToast(`Motif: ${getMotif().name}`);
        return;
      }
      if (e.target.closest("#grid-toggle")) {
        state.showGrid = !state.showGrid;
        render();
        showToast(state.showGrid ? "Construction grid ON" : "Construction grid OFF");
        return;
      }
      if (e.target.closest("#safe-toggle")) { state.showSafeZone = !state.showSafeZone; render(); return; }
      if (e.target.closest("#prev-mark")) { stepMark(-1); return; }
      if (e.target.closest("#next-mark")) { stepMark(1); return; }
      if (e.target.closest("#cycle-wm")) { cycleWm(); return; }
      if (e.target.closest("#cycle-motif")) { cycleMotif(); return; }
      if (e.target.closest("#copy-pick")) { copyPick(); return; }
    });

    document.addEventListener("keydown", (e) => {
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      const modalOpen = !document.getElementById("pick-modal").classList.contains("hidden");
      if (e.key === "Escape") {
        if (modalOpen) { closePickModal(); return; }
        if (state.view !== "gallery") { setView("gallery"); return; }
      }
      if (modalOpen) return;
      if (["INPUT", "TEXTAREA", "SELECT"].includes(document.activeElement?.tagName) || document.activeElement?.isContentEditable) return;
      if ((e.key === "Enter" || e.key === " ") && document.activeElement?.matches("[data-open], [data-wm], [data-motif]")) {
        e.preventDefault();
        document.activeElement.click();
        return;
      }
      if (e.key === "ArrowLeft") { stepMark(-1); }
      else if (e.key === "ArrowRight") { stepMark(1); }
      else if (e.key === "w" || e.key === "W") { cycleWm(); }
      else if (e.key === "m" || e.key === "M") { cycleMotif(); }
      else if (e.key === "t" || e.key === "T") { cycleTheme(); }
      else if (e.key === "g" || e.key === "G") {
        state.showGrid = !state.showGrid;
        render();
        showToast(state.showGrid ? "Construction grid ON" : "Construction grid OFF");
      }
    });

    readUrl();
    render();
  </script>
</body>
</html>
"""


def main() -> None:
    out = ROOT / "index.html"
    out.write_text(HTML.replace("__ASSETS_JSON__", json.dumps(ASSETS)))
    print(f"Wrote {out} ({out.stat().st_size // 1024} KB)")


if __name__ == "__main__":
    main()
