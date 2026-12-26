/* =====================================================================
   LOMUS HERO LAB — VARIANT C POLISH RUNTIME (#159)
   - Modes: C1 (Live Switchyard), C2 (Antiphonal Relay), C3 (Dual-Stream Sync)
   - Shared Deliverable 1: Subpixel-exact SVG rounded-rect pinch-block portal
     expanding smoothly from the zooming rx="6" pinch block into #0755b5 Band 2
   - Preserves locked Variant C t=0 composition, 02B-1, 02E, 05D-0, and 04C
   ===================================================================== */

import {
  M4_LAYOUT,
  DIVIDER_02B1_SVG,
  m4TileSVG,
  buildBtn05D0,
  observeButtons
} from "./geometry.js";
import { createConduitEngine } from "./conduit-engine.js";

const html = document.documentElement;
const heroMount = document.getElementById("hero-mount");
const vtOverlayLayer = document.getElementById("vtOverlayLayer");

const VARIANTS = ["C1", "C2", "C3"];
const COPY = {
  pitch:
    "Local-first music sync for Linux and Windows—verified by audio-stream SHA-256 over LAN P2P or temporary R2 staging. MIT open source.",
  platforms: "Linux · Windows · Android Planned",
  meta: "MIT · v0.1.0"
};

/* Interactive 3-state Band 2 proof states (deterministic audio hash never changes) */
const PROOF_STATES = {
  rename: {
    label: "Rename folder",
    cmd: "$ mv ~/Music/01_Flac ~/Music/Archive_2026",
    lines: `event     folder renamed (metadata only)
path_old  ~/Music/01_Flac/04_drift.flac
path_new  ~/Music/Archive_2026/04_drift.flac

audio_id  flac-md5:9f4c2a7b...e18b  UNCHANGED
result    0 bytes re-uploaded · path delta only`
  },
  id3: {
    label: "Rewrite ID3",
    cmd: "$ lomus tag --artist \"Nora Vale\" 04_drift.flac",
    lines: `event     Vorbis/ID3 tags rewritten in place
tag_diff  artist: "Unknown" -> "Nora Vale"
file_sha  changed (container header updated)

audio_id  flac-md5:9f4c2a7b...e18b  UNCHANGED
result    0 bytes re-uploaded · tag delta only`
  },
  move: {
    label: "Move drive",
    cmd: "$ rsync -a ~/Music/ /mnt/nvme/Library/",
    lines: `event     moved across filesystem boundary
inode     1842901 -> 904412 (new mount)
mtime     updated on destination volume

audio_id  flac-md5:9f4c2a7b...e18b  UNCHANGED
result    0 bytes re-uploaded · verified locally`
  }
};

/* 04C Balanced preset */
const PRESET_04C = {
  windowMs: 1800,
  burstVel: 1900,
  minBurstDelta: 150,
  reversalMinDelta: 65,
  pointsPerBurst: 30,
  pointsPerReversal: 38,
  singleGlideCap: 68,
  threshold: 100
};

function normalizeVariant(v) {
  const up = String(v || "C1").toUpperCase();
  if (up === "C") return "C1";
  return VARIANTS.includes(up) ? up : "C1";
}

const state = {
  variant: normalizeVariant(html.getAttribute("data-variant")),
  surface: html.getAttribute("data-surface") === "light" ? "light" : "dark",
  motion: html.getAttribute("data-motion") === "reduced" ? "reduced" : "full",
  barVisible: html.getAttribute("data-bar") !== "0",
  proofKey: "rename",
  transitionRunId: 0,
  scrollProgress: 0,
  dividerUnfolded: false
};

/* Cached layout metrics (zero forced reflow inside scroll loop) */
const metrics = {
  pinned: false,
  wrapTop: 0,
  travelPx: 0,
  stageW: 1440,
  stageH: 851,
  pinch: { cx: 878, cy: 309, w: 62, h: 52, rx: 14 }
};

let dom = {};
let conduitEngine = null;
let dividerRunId = 0;
let dividerTimers = [];
let vtTimers = [];

const detector = {
  lastY: 0,
  lastT: 0,
  lastDir: 0,
  anchorY: 0,
  segDelta: 0,
  lastBurstT: 0,
  bursts: [],
  reversals: [],
  score: 0
};

const isReduced = () => state.motion === "reduced";
const clamp = (n, lo, hi) => (n < lo ? lo : n > hi ? hi : n);
const easeOutQuad = (t) => 1 - (1 - t) * (1 - t);
const easeOutCubic = (t) => 1 - Math.pow(1 - t, 3);
const easeInOutCubic = (t) =>
  t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2;

/* =====================================================================
   BAND 2 — SOLID COBALT SHIELD (#0755b5) STUB + 1-CLICK PROOF TOGGLE
   ===================================================================== */
function renderProofTerminal(key) {
  const spec = PROOF_STATES[key] || PROOF_STATES.rename;
  return `<span class="term-cmd">${spec.cmd}</span>\n${spec.lines}`;
}

function buildBand2HTML() {
  const tabsHTML = Object.entries(PROOF_STATES)
    .map(
      ([k, v]) =>
        `<button type="button" role="tab" class="proof-tab" data-proof-tab="${k}" aria-selected="${String(
          k === state.proofKey
        )}">${v.label}</button>`
    )
    .join("");

  return `
  <section class="band-2-layer" id="band-2-layer" aria-label="Bit-exact audio identity">
    <div class="band-2 cobalt-surface" id="band-2">
      <div class="band-2-content" id="band2Content">
        <div class="band-2-seam">
          ${DIVIDER_02B1_SVG}
          <span class="band-2-ver">v0.1.0 · MIT</span>
        </div>

        <div class="band-2-grid">
          <div id="docs">
            <h2 class="band-2-h2">Identity lives in the audio stream, not the filename.</h2>
            <p class="band-2-lead">
              Change folders, rewrite tags, or move drives—Lomus matches every track by deterministic audio hash.
            </p>

            <dl class="band-2-strip">
              <div class="strip-item">
                <dt>Identity</dt>
                <dd>FLAC MD5 / decoded PCM SHA-256</dd>
              </div>
              <div class="strip-item">
                <dt>Transfer</dt>
                <dd>LAN P2P direct + temporary R2 staging</dd>
              </div>
              <div class="strip-item">
                <dt>Conflicts</dt>
                <dd>Newest edit wins, queued for review</dd>
              </div>
            </dl>
          </div>

          <div class="proof-panel" id="install">
            <div class="proof-tabs" role="tablist" aria-label="Test file mutation against audio identity">
              ${tabsHTML}
            </div>
            <div class="term-offset-wrap">
              <div class="term-hatch-plane" aria-hidden="true"></div>
              <div class="term-frame">
                <div class="term-head">
                  <span class="term-dots" aria-hidden="true">
                    <span class="term-dot"></span>
                    <span class="term-dot"></span>
                    <span class="term-dot"></span>
                  </span>
                  <span>lomus-cli · proof</span>
                </div>
                <pre class="term-body" id="proofTermBody">${renderProofTerminal(state.proofKey)}</pre>
              </div>
            </div>
          </div>
        </div>

        <div class="band-2-foot">
          <span>30-day .lomus/trash/ safety net</span>
          <span>No filename lock-in</span>
        </div>
      </div>
    </div>
  </section>`;
}

/* =====================================================================
   VARIANT C MARKUP (ALL 18 tiles + ONE semantic <h1> using CSS subgrid)
   ===================================================================== */
function buildVariantCGridHTML() {
  const emptyDesktop = new Set([3, 4, 5, 10, 11]);
  const tiles = M4_LAYOUT.map((item, idx) => {
    const row = Math.floor(idx / 6) + 1;
    const col = (idx % 6) + 1;
    const cls = emptyDesktop.has(idx) ? "m4-cell varC-desktop-empty" : "m4-cell";
    return `<div class="${cls}" data-tile-idx="${idx}" style="--c:${col};--r:${row};">${m4TileSVG(
      item.t,
      item.a
    )}</div>`;
  }).join("");

  return `${tiles}
    <h1 class="varC-h1" id="varCH1">
      <span class="varC-ko varC-ko--top">Your music, <br />bit-exact</span>
      <span class="varC-ko varC-ko--mid">across every <br />device.</span>
    </h1>`;
}

function buildVariantC() {
  return `
  <section class="hero-pin-wrap" data-variant="${state.variant}" id="heroPinWrap">
    <div class="hero-sticky" id="heroSticky">
      <div class="varC-hero-layer">
        <div class="varC-matrix-band">
          <div class="varC-plate-zoom" id="varCPlateZoom">
            <div class="varC-grid" id="heroGrid">
              ${buildVariantCGridHTML()}
              <svg class="m4-ambient-svg" id="amb-svg" viewBox="0 0 600 300" aria-hidden="true"></svg>
            </div>
          </div>
        </div>

        <div class="varC-datum-rail" id="varCDatumRail">
          <div class="varC-datum-cell">
            <p class="hero-pitch">${COPY.pitch}</p>
          </div>
          <div class="varC-datum-cell varC-datum-center">
            <span class="hero-datum">${COPY.meta}</span>
            <span class="font-pixel" id="variantCounter" style="font-size:1.2rem;color:var(--lomus-cobalt);">00%</span>
          </div>
          <div class="varC-datum-cell">
            <div class="hero-ctas">
              ${buildBtn05D0("Install Lomus", { href: "#install", variant: "primary" })}
              ${buildBtn05D0("Read docs", { href: "#docs", variant: "secondary" })}
            </div>
            <div class="hero-platforms">${COPY.platforms}</div>
          </div>
        </div>
      </div>

      <svg class="varC-portal-svg" id="varCPortalSvg" viewBox="0 0 1440 851" aria-hidden="true">
        <rect id="varCPortalRect" x="0" y="0" width="0" height="0" rx="0" ry="0" fill="#559bff" />
      </svg>
      ${buildBand2HTML()}
    </div>
  </section>`;
}

/* =====================================================================
   02B-1 DUAL-EAR PINCH UNFOLD
   ===================================================================== */
function clearDividerTimers() {
  dividerTimers.forEach((id) => clearTimeout(id));
  dividerTimers = [];
}

function scheduleDivider(fn, ms, myRun) {
  const id = setTimeout(() => {
    if (myRun === dividerRunId) fn();
  }, ms);
  dividerTimers.push(id);
}

function resetDivider02B1(unfolded = false) {
  const svg = document.getElementById("div-02B-1");
  if (!svg) return;
  const lines = svg.querySelectorAll("[data-l]");
  const earL = svg.querySelector('[data-ear="left"]');
  const earR = svg.querySelector('[data-ear="right"]');
  const hL = svg.querySelector('[data-half="l"]');
  const hR = svg.querySelector('[data-half="r"]');
  const core = svg.querySelector("[data-core]");

  lines.forEach((l) => {
    l.style.transition = "none";
    l.style.strokeDashoffset = unfolded ? "0" : "100";
  });
  earL.style.transition = "none";
  earL.style.transform = unfolded ? "rotate(0deg)" : "rotate(-90deg)";
  earL.style.opacity = unfolded ? "1" : "0";
  earR.style.transition = "none";
  earR.style.transform = unfolded ? "rotate(0deg)" : "rotate(90deg)";
  earR.style.opacity = unfolded ? "1" : "0";
  hL.style.transition = "none";
  hL.style.transform = "translateX(0)";
  hR.style.transition = "none";
  hR.style.transform = "translateX(0)";
  core.style.transition = "none";
  core.style.transform = unfolded ? "scale(1)" : "scale(0.3)";
  core.style.opacity = unfolded ? "1" : "0";
}

function playDivider02B1() {
  if (state.dividerUnfolded) return;
  state.dividerUnfolded = true;
  if (isReduced()) {
    resetDivider02B1(true);
    return;
  }
  const svg = document.getElementById("div-02B-1");
  if (!svg) return;
  const myRun = dividerRunId;
  const lines = svg.querySelectorAll("[data-l]");
  const earL = svg.querySelector('[data-ear="left"]');
  const earR = svg.querySelector('[data-ear="right"]');
  const hL = svg.querySelector('[data-half="l"]');
  const hR = svg.querySelector('[data-half="r"]');
  const core = svg.querySelector("[data-core]");

  scheduleDivider(() => {
    hL.style.transition = "";
    hL.style.transform = "translateX(-1.5px)";
    hR.style.transition = "";
    hR.style.transform = "translateX(1.5px)";
    core.style.transition = "";
    core.style.transform = "scale(1)";
    core.style.opacity = "1";
  }, 40, myRun);

  scheduleDivider(() => {
    lines.forEach((l) => {
      l.style.transition = "";
      l.style.strokeDashoffset = "0";
    });
  }, 120, myRun);

  scheduleDivider(() => {
    earL.style.transition = "";
    earL.style.transform = "rotate(0deg)";
    earL.style.opacity = "1";
    earR.style.transition = "";
    earR.style.transform = "rotate(0deg)";
    earR.style.opacity = "1";
  }, 480, myRun);
}

/* =====================================================================
   LAYOUT MEASUREMENT & FLUID ROUNDED-RECT PINCH-BLOCK EXPANSION
   Single pure SVG <rect> anchored subpixel-identically to the zooming
   pinch block, smoothly morphing color (#559bff -> #0755b5 in Dark) and
   sweeping curved corners cleanly past all 4 viewport corners.
   ===================================================================== */
function cacheDomRefs() {
  dom = {
    wrap: document.getElementById("heroPinWrap"),
    sticky: document.getElementById("heroSticky"),
    band2Layer: document.getElementById("band-2-layer"),
    band2Content: document.getElementById("band2Content"),
    counter: document.getElementById("variantCounter"),
    roScroll: document.getElementById("roScroll"),
    roPin: document.getElementById("roPin"),
    ro04c: document.getElementById("ro04c"),
    heroGrid: document.getElementById("heroGrid"),
    nonPinchCells: Array.from(document.querySelectorAll('#heroGrid .m4-cell:not([data-tile-idx="9"])')),
    plateZoom: document.getElementById("varCPlateZoom"),
    varCH1: document.getElementById("varCH1"),
    varCDatumRail: document.getElementById("varCDatumRail"),
    portalSvg: document.getElementById("varCPortalSvg"),
    portalRect: document.getElementById("varCPortalRect"),
    pinchBlock: document.querySelector("#heroGrid [data-pinch-block]"),
    ambSvg: document.getElementById("amb-svg")
  };
}

function measureLayout() {
  if (!dom.wrap || !dom.sticky) return;
  metrics.pinned = window.innerWidth >= 1024 && !isReduced();

  if (!metrics.pinned) {
    metrics.wrapTop = 0;
    metrics.travelPx = 0;
    metrics.stageW = window.innerWidth;
    metrics.stageH = window.innerHeight;
    if (dom.roPin) dom.roPin.textContent = "0px";
    applyScrollVisuals(0);
    if (!state.dividerUnfolded) resetDivider02B1(true);
    return;
  }

  const headerH = parseFloat(getComputedStyle(html).getPropertyValue("--header-h")) || 49;
  const wrapRect = dom.wrap.getBoundingClientRect();
  metrics.wrapTop = Math.max(0, wrapRect.top + window.scrollY - headerH);

  /* Measure exact rest pinch block rect at zoom = 1 relative to heroSticky */
  const prevTransform = dom.plateZoom ? dom.plateZoom.style.transform : "";
  if (dom.plateZoom) dom.plateZoom.style.transform = "none";

  const stickyRect = dom.sticky.getBoundingClientRect();
  metrics.stageW = stickyRect.width;
  metrics.stageH = stickyRect.height;
  metrics.travelPx = Math.max(0, dom.wrap.offsetHeight - dom.sticky.offsetHeight);

  if (dom.portalSvg) {
    dom.portalSvg.setAttribute("viewBox", `0 0 ${metrics.stageW.toFixed(2)} ${metrics.stageH.toFixed(2)}`);
  }

  if (dom.plateZoom && dom.pinchBlock) {
    const plateRect = dom.plateZoom.getBoundingClientRect();
    const bRect = dom.pinchBlock.getBoundingClientRect();
    const restW = bRect.width;
    const restH = bRect.height;
    const restX = bRect.left - stickyRect.left;
    const restY = bRect.top - stickyRect.top;
    const cx = restX + restW / 2;
    const cy = restY + restH / 2;
    /* viewBox="0 0 100 100", pinch rect width="26" height="22" rx="6" */
    const restRx = (6 / 26) * restW;

    const originRelX = cx - (plateRect.left - stickyRect.left);
    const originRelY = cy - (plateRect.top - stickyRect.top);
    dom.plateZoom.style.transformOrigin = `${originRelX.toFixed(2)}px ${originRelY.toFixed(2)}px`;
    metrics.pinch = { cx, cy, w: restW, h: restH, rx: restRx };
  }

  if (dom.plateZoom) dom.plateZoom.style.transform = prevTransform;
  if (dom.roPin) dom.roPin.textContent = `${Math.round(metrics.travelPx)}px`;
  syncScrollFromWindow();
}

function applyHeroExit(els, exitP) {
  const op = (1 - easeOutQuad(exitP)).toFixed(3);
  const y = (-14 * exitP).toFixed(1);
  els.forEach((el) => {
    if (!el) return;
    el.style.opacity = op;
    el.style.transform = `translate3d(0, ${y}px, 0)`;
    el.style.pointerEvents = exitP > 0.2 ? "none" : "";
  });
}

function getPortalFill(p) {
  if (state.surface !== "dark") return "#0755b5";
  const cp = easeInOutCubic(clamp((p - 0.20) / 0.32, 0, 1));
  const r = Math.round(85 + (7 - 85) * cp);
  const g = Math.round(155 + (85 - 155) * cp);
  const b = Math.round(255 + (181 - 255) * cp);
  return `rgb(${r}, ${g}, ${b})`;
}

function applyScrollVisuals(p) {
  state.scrollProgress = p;
  const pct = Math.round(p * 100);
  if (dom.counter) dom.counter.textContent = `${pct === 100 ? "100" : String(pct).padStart(2, "0")}%`;
  if (dom.roScroll) dom.roScroll.textContent = `${pct}%`;

  if (!metrics.pinned) {
    if (dom.band2Layer) {
      dom.band2Layer.style.opacity = "";
      dom.band2Layer.style.clipPath = "";
      dom.band2Layer.style.transform = "";
      dom.band2Layer.style.pointerEvents = "auto";
    }
    if (dom.band2Content) {
      dom.band2Content.style.opacity = "";
      dom.band2Content.style.transform = "";
      dom.band2Content.style.pointerEvents = "auto";
    }
    [dom.varCH1, dom.varCDatumRail].forEach((el) => {
      if (!el) return;
      el.style.opacity = "";
      el.style.transform = "";
      el.style.pointerEvents = "";
    });
    if (dom.plateZoom) dom.plateZoom.style.transform = "";
    if (dom.portalSvg) dom.portalSvg.style.opacity = "0";
    if (dom.pinchBlock) dom.pinchBlock.style.opacity = "";
    if (dom.heroGrid) dom.heroGrid.style.setProperty("--varc-grid-alpha", "1");
    if (dom.nonPinchCells) dom.nonPinchCells.forEach((c) => { c.style.opacity = ""; });
    return;
  }

  /* Universal 3-stage timing: crisp #f4f2e8 Band 2 ink settles by p=0.74 */
  const exitP = clamp(p / 0.28, 0, 1);
  const contentOp = easeOutCubic(clamp((p - 0.64) / 0.10, 0, 1));
  const contentY = 14 * (1 - easeOutCubic(clamp((p - 0.64) / 0.20, 0, 1)));

  applyHeroExit([dom.varCH1, dom.varCDatumRail], exitP);

  /* Fade grid hairline stubs early (0.14 -> 0.30) and soften non-pinch tiles (0.18 -> 0.42) */
  if (dom.heroGrid) {
    const gridAlpha = 1 - easeOutQuad(clamp((p - 0.14) / 0.16, 0, 1));
    dom.heroGrid.style.setProperty("--varc-grid-alpha", gridAlpha.toFixed(3));
  }
  if (dom.nonPinchCells) {
    const tileAlpha = 1 - easeOutQuad(clamp((p - 0.18) / 0.24, 0, 1));
    const val = tileAlpha >= 0.999 ? "" : tileAlpha.toFixed(3);
    dom.nonPinchCells.forEach((c) => { c.style.opacity = val; });
  }

  /* Bold zoom 1.0 -> 4.8 anchored directly at exact pinch block center */
  const zoomP = clamp((p - 0.16) / 0.48, 0, 1);
  const zoom = 1 + easeInOutCubic(zoomP) * 3.8;
  if (dom.plateZoom) {
    dom.plateZoom.style.transform = `scale(${zoom.toFixed(4)})`;
  }

  /* Single SVG rounded-rect portal handoff (0.20 -> 0.64) */
  const portalActive = p >= 0.20 && p < 0.64;
  const band2Ready = p >= 0.64;

  if (dom.pinchBlock) {
    if (p >= 0.20) dom.pinchBlock.style.opacity = "0";
    else if (dom.pinchBlock.style.opacity === "0") dom.pinchBlock.style.opacity = "";
  }

  if (dom.portalSvg && dom.portalRect) {
    if (portalActive) {
      const pm = metrics.pinch;
      const baseW = pm.w * zoom;
      const baseH = pm.h * zoom;
      const baseRx = pm.rx * zoom;

      const portalT = clamp((p - 0.20) / 0.44, 0, 1);
      const e = easeInOutCubic(portalT);
      const maxHalfW = Math.max(pm.cx, metrics.stageW - pm.cx);
      const maxHalfH = Math.max(pm.cy, metrics.stageH - pm.cy);
      const targetRx = Math.min(metrics.stageW, metrics.stageH) * 0.16;
      const targetHalfW = maxHalfW * 1.04 + targetRx;
      const targetHalfH = maxHalfH * 1.04 + targetRx;

      const hw = Math.max(baseW / 2, baseW / 2 + e * (targetHalfW - baseW / 2));
      const hh = Math.max(baseH / 2, baseH / 2 + e * (targetHalfH - baseH / 2));
      const rx = Math.min(hw, hh, baseRx + e * (targetRx - baseRx));

      dom.portalRect.setAttribute("x", (pm.cx - hw).toFixed(2));
      dom.portalRect.setAttribute("y", (pm.cy - hh).toFixed(2));
      dom.portalRect.setAttribute("width", (hw * 2).toFixed(2));
      dom.portalRect.setAttribute("height", (hh * 2).toFixed(2));
      dom.portalRect.setAttribute("rx", rx.toFixed(2));
      dom.portalRect.setAttribute("ry", rx.toFixed(2));
      dom.portalRect.setAttribute("fill", getPortalFill(p));
      dom.portalSvg.style.opacity = "1";
    } else {
      dom.portalSvg.style.opacity = "0";
    }
  }

  if (dom.band2Layer) {
    dom.band2Layer.style.zIndex = "4";
    dom.band2Layer.style.clipPath = "none";
    dom.band2Layer.style.transform = "translate3d(0, 0, 0)";
    dom.band2Layer.style.opacity = band2Ready ? "1" : "0";
    dom.band2Layer.style.pointerEvents = contentOp > 0.4 ? "auto" : "none";
  }

  if (dom.band2Content) {
    dom.band2Content.style.opacity = contentOp.toFixed(3);
    dom.band2Content.style.transform = `translate3d(0, ${contentY.toFixed(1)}px, 0)`;
    dom.band2Content.style.pointerEvents = contentOp > 0.4 ? "auto" : "none";
  }

  if (p >= 0.66 && !state.dividerUnfolded) {
    playDivider02B1();
  }
}

let scrollRafPending = false;
function syncScrollFromWindow() {
  if (!metrics.pinned || metrics.travelPx <= 0) {
    applyScrollVisuals(0);
    return;
  }
  applyScrollVisuals(clamp((window.scrollY - metrics.wrapTop) / metrics.travelPx, 0, 1));
}

function update04C(now) {
  const y = window.scrollY;
  if (detector.lastT === 0) {
    detector.lastY = y;
    detector.lastT = now;
    detector.anchorY = y;
    return;
  }
  const dy = y - detector.lastY;
  const dt = Math.max(8, now - detector.lastT);
  if (Math.abs(dy) < 1) return;

  const dir = dy > 0 ? 1 : -1;
  const speed = (Math.abs(dy) / dt) * 1000;
  if (detector.lastDir !== 0 && dir !== detector.lastDir) {
    if (Math.abs(detector.lastY - detector.anchorY) >= PRESET_04C.reversalMinDelta) {
      detector.reversals.push({ t: now });
      detector.anchorY = detector.lastY;
    }
    detector.segDelta = 0;
  }
  detector.lastDir = dir;
  detector.segDelta += Math.abs(dy);
  if (speed >= PRESET_04C.burstVel && detector.segDelta >= PRESET_04C.minBurstDelta && now - detector.lastBurstT > 220) {
    detector.bursts.push({ t: now });
    detector.lastBurstT = now;
    detector.segDelta = 0;
  }
  detector.lastY = y;
  detector.lastT = now;
  compute04CScore(now);
}

function compute04CScore(now) {
  const cutoff = now - PRESET_04C.windowMs;
  detector.bursts = detector.bursts.filter((b) => b.t >= cutoff);
  detector.reversals = detector.reversals.filter((r) => r.t >= cutoff);
  let raw =
    detector.bursts.length * PRESET_04C.pointsPerBurst +
    detector.reversals.length * PRESET_04C.pointsPerReversal;
  if (detector.reversals.length === 0) raw = Math.min(raw, PRESET_04C.singleGlideCap);
  detector.score = Math.min(100, raw);
  if (dom.ro04c) dom.ro04c.textContent = String(detector.score);
}

window.addEventListener(
  "scroll",
  () => {
    update04C(performance.now());
    if (!scrollRafPending) {
      scrollRafPending = true;
      requestAnimationFrame(() => {
        scrollRafPending = false;
        syncScrollFromWindow();
      });
    }
  },
  { passive: true }
);

/* =====================================================================
   MOUNT, SWITCHING, URL SYNC, 02E THEME TRANSITION
   ===================================================================== */
function syncURL() {
  const u = new URL(window.location.href);
  u.searchParams.set("variant", state.variant);
  u.searchParams.set("theme", state.surface);
  u.searchParams.set("motion", state.motion);
  u.searchParams.set("bar", state.barVisible ? "1" : "0");
  window.history.replaceState({}, "", u.toString());
}

function syncChromeControls() {
  document.querySelectorAll("[data-set-variant]").forEach((btn) => {
    btn.setAttribute("aria-pressed", String(btn.dataset.setVariant === state.variant));
  });
  const hBtn = document.getElementById("headerThemeBtn");
  const bTheme = document.getElementById("barThemeBtn");
  const bMotion = document.getElementById("barMotionBtn");
  if (hBtn) hBtn.setAttribute("aria-pressed", String(state.surface === "light"));
  if (bTheme) {
    bTheme.textContent = state.surface === "light" ? "LT" : "DK";
    bTheme.setAttribute("aria-pressed", String(state.surface === "light"));
  }
  if (bMotion) {
    bMotion.textContent = state.motion === "reduced" ? "STILL" : "FULL";
    bMotion.setAttribute("aria-pressed", String(state.motion === "reduced"));
  }
}

function mountVariant(v, { resetScroll = false } = {}) {
  state.variant = normalizeVariant(v);
  state.dividerUnfolded = false;
  dividerRunId += 1;
  clearDividerTimers();
  html.setAttribute("data-variant", state.variant);

  if (conduitEngine) conduitEngine.stop();
  if (resetScroll) window.scrollTo(0, 0);

  if (!dom.wrap) {
    heroMount.innerHTML = buildVariantC();
    cacheDomRefs();
    observeButtons(heroMount);
    conduitEngine = createConduitEngine({
      svgEl: dom.ambSvg,
      getGridTiles: () => {
        const list = [];
        document.querySelectorAll("#heroGrid .m4-cell").forEach((cell) => {
          const idx = Number(cell.getAttribute("data-tile-idx"));
          list[idx] = cell.querySelector("svg");
        });
        return list;
      },
      getPinchBlockEl: () => dom.pinchBlock,
      isReduced,
      getScrollProgress: () => state.scrollProgress,
      isPinned: () => metrics.pinned
    });
  } else {
    dom.wrap.setAttribute("data-variant", state.variant);
  }

  resetDivider02B1(isReduced());
  syncChromeControls();
  syncURL();
  measureLayout();
  conduitEngine.start(state.variant);
}

function clearVtOverlays() {
  vtTimers.forEach((id) => clearTimeout(id));
  vtTimers = [];
  if (vtOverlayLayer) vtOverlayLayer.innerHTML = "";
}

function applySurfaceDirect(nextSurface) {
  state.surface = nextSurface;
  html.setAttribute("data-surface", nextSurface);
  syncChromeControls();
  syncURL();
  applyScrollVisuals(state.scrollProgress);
}

function toggleSurface() {
  const nextSurface = state.surface === "dark" ? "light" : "dark";
  state.transitionRunId += 1;
  const runId = state.transitionRunId;
  clearVtOverlays();

  if (isReduced()) { applySurfaceDirect(nextSurface); return; }

  const vh = window.innerHeight;
  const runEdges = () => {
    const topEdge = document.createElement("div");
    const botEdge = document.createElement("div");
    topEdge.className = "vt-seam-edge";
    botEdge.className = "vt-seam-edge";
    topEdge.style.top = "50%";
    botEdge.style.top = "50%";
    vtOverlayLayer.appendChild(topEdge);
    vtOverlayLayer.appendChild(botEdge);
    topEdge.animate(
      [{ transform: "translateY(0)", opacity: 1 }, { transform: `translateY(${-vh / 2}px)`, opacity: 0.2 }],
      { duration: 480, easing: "cubic-bezier(0.22, 1, 0.36, 1)", fill: "forwards" }
    );
    botEdge.animate(
      [{ transform: "translateY(0)", opacity: 1 }, { transform: `translateY(${vh / 2}px)`, opacity: 0.2 }],
      { duration: 480, easing: "cubic-bezier(0.22, 1, 0.36, 1)", fill: "forwards" }
    );
  };

  if (typeof document.startViewTransition !== "function") {
    applySurfaceDirect(nextSurface);
    runEdges();
    vtTimers.push(setTimeout(() => { if (runId === state.transitionRunId) clearVtOverlays(); }, 540));
    return;
  }

  let vt;
  try {
    vt = document.startViewTransition(() => applySurfaceDirect(nextSurface));
  } catch {
    applySurfaceDirect(nextSurface);
    return;
  }

  vt.ready.then(() => {
    if (runId !== state.transitionRunId) return;
    runEdges();
    document.documentElement.animate(
      [{ clipPath: "inset(50% 0 50% 0)" }, { clipPath: "inset(0 0 0 0)" }],
      { duration: 480, easing: "cubic-bezier(0.22, 1, 0.36, 1)", pseudoElement: "::view-transition-new(root)" }
    );
  }).catch(() => {});

  vt.finished.finally(() => { if (runId === state.transitionRunId) clearVtOverlays(); });
  vtTimers.push(setTimeout(() => { if (runId === state.transitionRunId) clearVtOverlays(); }, 620));
}

function setMotion(nextMotion) {
  state.motion = nextMotion === "reduced" ? "reduced" : "full";
  html.setAttribute("data-motion", state.motion);
  syncChromeControls();
  syncURL();
  measureLayout();
  if (conduitEngine) conduitEngine.start(state.variant);
}

/* Delegated click handler: Band 2 proof tabs + #install/#docs/#top anchors */
document.addEventListener("click", (e) => {
  const tab = e.target.closest("[data-proof-tab]");
  if (tab) {
    state.proofKey = tab.dataset.proofTab;
    document.querySelectorAll("[data-proof-tab]").forEach((t) => {
      t.setAttribute("aria-selected", String(t === tab));
    });
    const body = document.getElementById("proofTermBody");
    if (body) body.innerHTML = renderProofTerminal(state.proofKey);
    return;
  }

  const link = e.target.closest('a[href="#install"], a[href="#docs"], a[href="#top"]');
  if (!link) return;
  const href = link.getAttribute("href");
  if (href === "#top") {
    e.preventDefault();
    window.scrollTo({ top: 0, behavior: isReduced() ? "auto" : "smooth" });
    return;
  }
  if (metrics.pinned && metrics.travelPx > 0) {
    e.preventDefault();
    window.scrollTo({ top: metrics.wrapTop + metrics.travelPx, behavior: isReduced() ? "auto" : "smooth" });
  } else {
    const band2 = document.getElementById("band-2");
    if (band2) {
      e.preventDefault();
      band2.scrollIntoView({ behavior: isReduced() ? "auto" : "smooth", block: "start" });
    }
  }
});

document.getElementById("headerThemeBtn").addEventListener("click", toggleSurface);
document.getElementById("barThemeBtn").addEventListener("click", toggleSurface);
document.getElementById("barMotionBtn").addEventListener("click", () => {
  setMotion(state.motion === "full" ? "reduced" : "full");
});

document.querySelectorAll("[data-set-variant]").forEach((btn) => {
  btn.addEventListener("click", () => {
    if (btn.dataset.setVariant !== state.variant) {
      mountVariant(btn.dataset.setVariant, { resetScroll: true });
    }
  });
});

document.getElementById("barCollapseBtn").addEventListener("click", (e) => {
  const bar = document.getElementById("protoBar");
  const collapsed = bar.classList.toggle("is-collapsed");
  e.currentTarget.textContent = collapsed ? "+" : "−";
  e.currentTarget.setAttribute("aria-label", collapsed ? "Expand prototype bar" : "Collapse prototype bar");
});

window.addEventListener("keydown", (e) => {
  const tag = (e.target && e.target.tagName) || "";
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || e.target.isContentEditable) return;
  if (e.metaKey || e.ctrlKey || e.altKey) return;
  if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
    const idx = VARIANTS.indexOf(state.variant);
    mountVariant(VARIANTS[(idx + (e.key === "ArrowRight" ? 1 : -1) + VARIANTS.length) % VARIANTS.length], { resetScroll: true });
  }
});

const mqReduced = window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)");
if (mqReduced && !new URLSearchParams(window.location.search).has("motion")) {
  mqReduced.addEventListener("change", (ev) => setMotion(ev.matches ? "reduced" : "full"));
}

let resizeTimer = null;
window.addEventListener("resize", () => {
  clearTimeout(resizeTimer);
  resizeTimer = setTimeout(measureLayout, 60);
});

function tick(now) {
  if (conduitEngine) conduitEngine.tick(now);
  if (detector.score > 0 && now - detector.lastT > 160) compute04CScore(now);
  requestAnimationFrame(tick);
}

/* Read-only debug telemetry hook for Playwright track/rotation verification */
Object.defineProperty(window, "__lomusHeroDebug", {
  get: () => {
    const dbg = conduitEngine ? conduitEngine.getDebug() : null;
    if (!dbg) return null;
    return {
      ...dbg,
      scrollProgress: Number(state.scrollProgress.toFixed(4)),
      pinch: { ...metrics.pinch },
      portalOpacity: dom.portalSvg ? dom.portalSvg.style.opacity : "0",
      portalRect: dom.portalRect
        ? {
            x: Number(dom.portalRect.getAttribute("x") || 0),
            y: Number(dom.portalRect.getAttribute("y") || 0),
            width: Number(dom.portalRect.getAttribute("width") || 0),
            height: Number(dom.portalRect.getAttribute("height") || 0),
            rx: Number(dom.portalRect.getAttribute("rx") || 0),
            fill: dom.portalRect.getAttribute("fill")
          }
        : null
    };
  }
});

window.__HERO_LAB__ = {
  getState: () => ({
    variant: state.variant,
    surface: state.surface,
    motion: state.motion,
    proofKey: state.proofKey,
    pinned: metrics.pinned,
    travelPx: Math.round(metrics.travelPx),
    pinHeightVh: dom.wrap ? Number(((dom.wrap.offsetHeight / window.innerHeight) * 100).toFixed(1)) : 0,
    scrollProgress: Number(state.scrollProgress.toFixed(4)),
    score04c: detector.score
  }),
  scrollToProgress: (p) => {
    const clamped = clamp(p, 0, 1);
    if (metrics.pinned && metrics.travelPx > 0) {
      window.scrollTo(0, metrics.wrapTop + metrics.travelPx * clamped);
      syncScrollFromWindow();
    } else if (clamped >= 1) {
      const band2 = document.getElementById("band-2");
      if (band2) band2.scrollIntoView({ behavior: "instant", block: "start" });
    } else {
      window.scrollTo(0, 0);
    }
  }
};

mountVariant(state.variant, { resetScroll: false });
requestAnimationFrame(tick);