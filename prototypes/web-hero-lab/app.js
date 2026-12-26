/* =====================================================================
   LOMUS HERO LAB — RUNTIME ENGINE (R2 POLISH)
   - Decoupled 3-stage scroll engine (exit 0–0.28 · shield 0.14–0.64 ·
     Band 2 content 0.64–0.96) — zero mid-scroll text slicing/collisions
   - Variant C bold zoom (1.0 -> 4.8) anchored at pinch cobalt block center
   - Band 2 interactive 3-state proof toggle (Rename / Rewrite ID3 / Move)
   - 01A+01F timer-safe lifecycle + 01F LT/DK 02E View Transition + 04C
   ===================================================================== */

import {
  SVG_NS,
  TRI_DEVICE_CONDUIT_SVG,
  M4_LAYOUT,
  AMBIENT_KISS_NODES,
  DIVIDER_02B1_SVG,
  m4TileSVG,
  buildAmbientSvgHTML,
  buildBtn05D0,
  observeButtons
} from "./geometry.js";

const html = document.documentElement;
const heroMount = document.getElementById("hero-mount");
const vtOverlayLayer = document.getElementById("vtOverlayLayer");

const VARIANTS = ["A", "B", "C"];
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
  const up = String(v || "A").toUpperCase();
  return VARIANTS.includes(up) ? up : "A";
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
  blockRect: { top: 0, right: 0, bottom: 0, left: 0 }
};

let dom = {};
let heroRunId = 0;
let heroTimers = [];
let vtTimers = [];
let heroPhase = "idle";
let ambientStart = 0;
let ambientTotalLen = 0;
let ambientKissSamples = [];
let lastAmbientCycle = -1;
const kissWaves = [];
let ambientPrefix = "amb";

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
   BAND 2 — SOLID COBALT SHIELD + 1-CLICK PROOF TOGGLE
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
   VARIANT MARKUP BUILDERS
   ===================================================================== */
function buildCellsHTML(layout = M4_LAYOUT) {
  return layout
    .map(
      (item, idx) =>
        `<div class="m4-cell" data-tile-idx="${idx}">${m4TileSVG(item.t, item.a)}</div>`
    )
    .join("");
}

function buildVariantA() {
  return `
  <section class="hero-pin-wrap" data-variant="A" id="heroPinWrap">
    <div class="hero-sticky" id="heroSticky">
      <div class="varA-hero-layer" id="varAHero">
        <div class="varA-masthead" id="varAMasthead">
          <div class="varA-masthead-inner" id="varAMastheadInner">
            <div class="varA-title-zone">
              <h1 class="hero-h1 varA-h1">
                <span>Your music, bit-exact</span>
                <span class="line-indent">across every device.</span>
              </h1>
            </div>

            <aside class="varA-rail" aria-label="Overview and actions">
              <div class="varA-rail-top">
                <p class="hero-pitch">${COPY.pitch}</p>
                <div class="hero-ctas hero-ctas--stacked">
                  ${buildBtn05D0("Install Lomus", { href: "#install", variant: "primary" })}
                  ${buildBtn05D0("Read docs", { href: "#docs", variant: "secondary" })}
                </div>
              </div>
              <div class="varA-rail-bottom">
                <div class="hero-platforms">${COPY.platforms}</div>
                <div class="varA-rail-counter">
                  <span class="hero-datum">${COPY.meta}</span>
                  <span class="font-pixel" id="variantCounter" style="font-size:1rem;color:var(--lomus-cobalt);">00%</span>
                </div>
              </div>
            </aside>
          </div>
        </div>

        <div class="varA-floor" aria-hidden="true">
          <div class="varA-shutter varA-shutter--left" id="varAShutterL">
            <div class="varA-matrix-wrap">
              <div class="m4-grid" id="heroGrid">
                ${buildCellsHTML()}
                ${buildAmbientSvgHTML("amb", false)}
              </div>
            </div>
          </div>
          <div class="varA-shutter varA-shutter--right" id="varAShutterR">
            <div class="varA-matrix-wrap varA-matrix-wrap--right">
              <div class="m4-grid" id="heroGridMirror">${buildCellsHTML()}</div>
            </div>
          </div>
        </div>
      </div>

      ${buildBand2HTML()}
    </div>
  </section>`;
}

/* Rotate 6×3 row-major layout 90° clockwise into 3 vertical tracks of 6 tiles */
function buildVariantBTracksHTML() {
  const cols = [[], [], []];
  for (let newCol = 0; newCol < 3; newCol++) {
    const origRow = 2 - newCol;
    for (let origCol = 0; origCol < 6; origCol++) {
      const idx = origRow * 6 + origCol;
      const item = M4_LAYOUT[idx];
      cols[newCol].push(
        `<div class="m4-cell" data-tile-idx="${idx}">${m4TileSVG(item.t, item.a)}</div>`
      );
    }
  }
  return cols
    .map(
      (cells, colIdx) =>
        `<div class="varB-track" id="varBTrack${colIdx}">${cells.join("")}</div>`
    )
    .join("");
}

function buildVariantB() {
  return `
  <section class="hero-pin-wrap" data-variant="B" id="heroPinWrap">
    <div class="hero-sticky" id="heroSticky">
      <div class="varB-hero-layer">
        <div class="varB-gutter" aria-hidden="true">
          <div class="varB-ruler"></div>
          <div class="varB-gutter-meta" id="varBGutterMeta">
            <span class="font-pixel" id="variantCounter" style="font-size:0.88rem;color:var(--lomus-cobalt);">00%</span>
          </div>
        </div>

        <div class="varB-folio">
          ${TRI_DEVICE_CONDUIT_SVG}
          <div class="varB-copy" id="varBCopy">
            <h1 class="hero-h1 varB-h1">Your music, bit-exact across every device.</h1>
            <p class="hero-pitch">${COPY.pitch}</p>
            <div class="hero-ctas">
              ${buildBtn05D0("Install Lomus", { href: "#install", variant: "primary" })}
              ${buildBtn05D0("Read docs", { href: "#docs", variant: "secondary" })}
            </div>
            <div class="hero-platforms">
              <span>${COPY.platforms}</span>
              <span aria-hidden="true">·</span>
              <span class="hero-datum">${COPY.meta}</span>
            </div>
          </div>
        </div>

        <div class="varB-tower" id="heroGrid" aria-hidden="true">
          <div class="varB-tower-cols">
            ${buildVariantBTracksHTML()}
          </div>
          ${buildAmbientSvgHTML("amb", true)}
        </div>
      </div>

      <div class="varB-curtain-rule" id="varBCurtainRule" aria-hidden="true"></div>
      ${buildBand2HTML()}
    </div>
  </section>`;
}

/* Variant C: mount ALL 18 tiles + ONE semantic <h1> using CSS subgrid */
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
  <section class="hero-pin-wrap" data-variant="C" id="heroPinWrap">
    <div class="hero-sticky" id="heroSticky">
      <div class="varC-hero-layer">
        <div class="varC-matrix-band">
          <div class="varC-plate-zoom" id="varCPlateZoom">
            <div class="varC-grid" id="heroGrid">
              ${buildVariantCGridHTML()}
              ${buildAmbientSvgHTML("amb", false)}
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

      <div class="varC-portal-frame" id="varCPortalFrame" aria-hidden="true"></div>
      ${buildBand2HTML()}
    </div>
  </section>`;
}

/* =====================================================================
   01A+01F LIFECYCLE
   ===================================================================== */
function stopHeroTimers() {
  heroTimers.forEach((id) => clearTimeout(id));
  heroTimers = [];
}

function scheduleHero(fn, ms, runId) {
  const id = setTimeout(() => {
    if (runId === heroRunId) fn();
  }, ms);
  heroTimers.push(id);
}

function hideAmbientWhisper() {
  const grp = document.getElementById(`${ambientPrefix}-whisper-group`);
  const head = document.getElementById(`${ambientPrefix}-head`);
  if (grp) grp.setAttribute("opacity", "0");
  if (head) head.setAttribute("opacity", "0");
  kissWaves.forEach((w) => w.el.setAttribute("opacity", "0"));
  kissWaves.length = 0;
}

function setupAmbient(prefix = "amb") {
  ambientPrefix = prefix;
  const pAmb = document.getElementById(`${prefix}-path`);
  const kl = document.getElementById(`${prefix}-kiss-layer`);
  if (!pAmb || !kl) {
    ambientTotalLen = 0;
    return;
  }
  ambientTotalLen = pAmb.getTotalLength();
  ambientKissSamples = AMBIENT_KISS_NODES.map((tp) => {
    let bestU = 0;
    let bestD = Infinity;
    for (let i = 0; i <= 240; i++) {
      const u = i / 240;
      const pt = pAmb.getPointAtLength(u * ambientTotalLen);
      const dist = Math.hypot(pt.x - tp.x, pt.y - tp.y);
      if (dist < bestD) {
        bestD = dist;
        bestU = u;
      }
    }
    return { u: bestU, x: tp.x, y: tp.y, fired: false };
  });

  kl.innerHTML = "";
  ambientKissSamples.forEach((ks, i) => {
    const c = document.createElementNS(SVG_NS, "circle");
    c.setAttribute("id", `${prefix}-kiss-${i}`);
    c.setAttribute("cx", String(ks.x));
    c.setAttribute("cy", String(ks.y));
    c.setAttribute("r", "6");
    c.setAttribute("fill", "none");
    c.setAttribute("stroke", "var(--lomus-cobalt)");
    c.setAttribute("stroke-width", "1.5");
    c.setAttribute("opacity", "0");
    kl.appendChild(c);
    ks.el = c;
  });
}

function getHeroTileSvgs() {
  const main = document.querySelectorAll("#heroGrid .m4-cell svg");
  const mirror = document.querySelectorAll("#heroGridMirror .m4-cell svg");
  return { main: Array.from(main), mirror: Array.from(mirror) };
}

function snapHeroLocked() {
  const { main, mirror } = getHeroTileSvgs();
  const baseRot = state.variant === "B" ? 90 : 0;
  [...main, ...mirror].forEach((s) => {
    s.style.transition = "none";
    s.style.transform = `rotate(${baseRot}deg)`;
  });
  hideAmbientWhisper();
  heroPhase = "reduced";
}

function replayHero() {
  heroRunId += 1;
  const runId = heroRunId;
  stopHeroTimers();
  hideAmbientWhisper();
  lastAmbientCycle = -1;

  if (isReduced()) {
    snapHeroLocked();
    return;
  }

  const { main, mirror } = getHeroTileSvgs();
  const baseRot = state.variant === "B" ? 90 : 0;
  heroPhase = "locking";

  const applyInitial = (svgs) => {
    svgs.forEach((s) => {
      const idx = Number(s.parentElement.getAttribute("data-tile-idx") || 0);
      s.style.transition = "none";
      s.style.transform = `rotate(${baseRot + ((idx * 90) % 270) + 90}deg)`;
    });
  };
  applyInitial(main);
  applyInitial(mirror);

  const gridEl = document.getElementById("heroGrid");
  if (gridEl) void gridEl.offsetWidth;

  const scheduleSettle = (svgs) => {
    svgs.forEach((s) => {
      const idx = Number(s.parentElement.getAttribute("data-tile-idx") || 0);
      scheduleHero(
        () => {
          s.style.transition = "transform 460ms var(--ease-settle)";
          s.style.transform = `rotate(${baseRot}deg)`;
        },
        30 + idx * 28,
        runId
      );
    });
  };
  scheduleSettle(main);
  scheduleSettle(mirror);

  const lastSettlesAt = 30 + (M4_LAYOUT.length - 1) * 28 + 460;
  scheduleHero(() => { heroPhase = "locked"; }, lastSettlesAt, runId);
  scheduleHero(() => {
    if (!isReduced()) {
      ambientStart = performance.now();
      lastAmbientCycle = -1;
      heroPhase = "breath";
    }
  }, lastSettlesAt + 280, runId);
}

function updateHeroAmbient(now) {
  if (heroPhase !== "breath" || isReduced() || !ambientTotalLen) return;
  const pAmb = document.getElementById(`${ambientPrefix}-path`);
  const grp = document.getElementById(`${ambientPrefix}-whisper-group`);
  const head = document.getElementById(`${ambientPrefix}-head`);
  if (!pAmb || !grp || !head) return;

  /* Attenuate ambient whisper once scroll starts moving tracks / zooming plate */
  const scrollFade = metrics.pinned ? clamp(1 - state.scrollProgress / 0.14, 0, 1) : 1;
  if (scrollFade <= 0.01) {
    grp.setAttribute("opacity", "0");
    head.setAttribute("opacity", "0");
    return;
  }

  const cycleDur = 5200;
  const activeDur = 2050;
  const totalElapsed = Math.max(0, now - ambientStart);
  const cycleIdx = Math.floor(totalElapsed / cycleDur);
  const elapsed = totalElapsed % cycleDur;

  if (cycleIdx !== lastAmbientCycle) {
    lastAmbientCycle = cycleIdx;
    ambientKissSamples.forEach((ks) => { ks.fired = false; });
  }

  if (elapsed < activeDur) {
    const u = elapsed / activeDur;
    const eased = u < 0.5 ? 2 * u * u : 1 - Math.pow(-2 * u + 2, 2) / 2;
    const env = (u < 0.12 ? u / 0.12 : u > 0.84 ? (1 - u) / 0.16 : 1) * scrollFade;
    const headDist = eased * ambientTotalLen;

    grp.setAttribute("opacity", env.toFixed(3));
    for (let i = 0; i < 5; i++) {
      const seg = document.getElementById(`${ambientPrefix}-seg-${i}`);
      if (!seg) continue;
      const dashLen = Number(seg.dataset.frac) * ambientTotalLen;
      seg.setAttribute("stroke-dasharray", `${dashLen.toFixed(1)} ${ambientTotalLen.toFixed(1)}`);
      seg.setAttribute("stroke-dashoffset", (dashLen - headDist).toFixed(1));
      seg.setAttribute("opacity", Number(seg.dataset.alpha).toFixed(2));
    }

    const pt = pAmb.getPointAtLength(headDist);
    head.setAttribute("cx", pt.x.toFixed(1));
    head.setAttribute("cy", pt.y.toFixed(1));
    head.setAttribute("opacity", (env * 0.94).toFixed(3));

    ambientKissSamples.forEach((ks) => {
      if (!ks.fired && eased >= ks.u) {
        ks.fired = true;
        kissWaves.push({ el: ks.el, start: now });
      }
    });
  } else {
    grp.setAttribute("opacity", "0");
    head.setAttribute("opacity", "0");
  }

  for (let i = kissWaves.length - 1; i >= 0; i--) {
    const kw = kissWaves[i];
    const p = Math.max(0, (now - kw.start) / 620);
    if (p >= 1) {
      kw.el.setAttribute("opacity", "0");
      kissWaves.splice(i, 1);
    } else {
      const e = 1 - Math.pow(1 - p, 3);
      kw.el.setAttribute("r", Math.max(0, 5.5 + e * 21).toFixed(1));
      kw.el.setAttribute("opacity", ((1 - p) * 0.72 * scrollFade).toFixed(3));
    }
  }
}

/* =====================================================================
   02B-1 DUAL-EAR PINCH UNFOLD
   ===================================================================== */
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
  const runId = heroRunId;
  const lines = svg.querySelectorAll("[data-l]");
  const earL = svg.querySelector('[data-ear="left"]');
  const earR = svg.querySelector('[data-ear="right"]');
  const hL = svg.querySelector('[data-half="l"]');
  const hR = svg.querySelector('[data-half="r"]');
  const core = svg.querySelector("[data-core]");

  scheduleHero(() => {
    hL.style.transition = "";
    hL.style.transform = "translateX(-1.5px)";
    hR.style.transition = "";
    hR.style.transform = "translateX(1.5px)";
    core.style.transition = "";
    core.style.transform = "scale(1)";
    core.style.opacity = "1";
  }, 40, runId);

  scheduleHero(() => {
    lines.forEach((l) => {
      l.style.transition = "";
      l.style.strokeDashoffset = "0";
    });
  }, 120, runId);

  scheduleHero(() => {
    earL.style.transition = "";
    earL.style.transform = "rotate(0deg)";
    earL.style.opacity = "1";
    earR.style.transition = "";
    earR.style.transform = "rotate(0deg)";
    earR.style.opacity = "1";
  }, 480, runId);
}

/* =====================================================================
   DECOUPLED 3-STAGE SCROLL ENGINE (ZERO FORCED REFLOW IN LOOP)
   Stage 1 (0.00 -> 0.28): hero copy exits cleanly (-14px, opacity 1->0)
   Stage 2 (0.14 -> 0.64): pure solid #0755b5 shield sweeps/splits/zooms
   Stage 3 (0.64 -> 0.96): Band 2 content rises cleanly into poise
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
    /* Variant A */
    masthead: document.getElementById("varAMasthead"),
    mastheadInner: document.getElementById("varAMastheadInner"),
    shutterL: document.getElementById("varAShutterL"),
    shutterR: document.getElementById("varAShutterR"),
    /* Variant B */
    varBCopy: document.getElementById("varBCopy"),
    varBGutterMeta: document.getElementById("varBGutterMeta"),
    varBTri: document.querySelector(".varB-tri-conduit"),
    tracks: [
      document.getElementById("varBTrack0"),
      document.getElementById("varBTrack1"),
      document.getElementById("varBTrack2")
    ],
    curtainRule: document.getElementById("varBCurtainRule"),
    /* Variant C */
    plateZoom: document.getElementById("varCPlateZoom"),
    varCH1: document.getElementById("varCH1"),
    varCDatumRail: document.getElementById("varCDatumRail"),
    portalFrame: document.getElementById("varCPortalFrame")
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
  metrics.stageH = dom.sticky.offsetHeight || window.innerHeight;
  metrics.stageW = dom.sticky.offsetWidth || window.innerWidth;
  metrics.travelPx = Math.max(0, dom.wrap.offsetHeight - metrics.stageH);

  /* Variant C: cache exact unscaled cobalt rounded block bounds inside stage
     Pinch tile index 9 -> col 3 (x:300..400), row 1 (y:100..200) inside 600×300
     Cobalt block rect x="53" y="18" width="26" height="22" -> (353..379, 118..140) */
  if (state.variant === "C" && dom.plateZoom) {
    const plateW = dom.plateZoom.offsetWidth;
    const plateH = dom.plateZoom.offsetHeight;
    const leftOffset = (metrics.stageW - plateW) / 2;
    const blockLeft = leftOffset + (353 / 600) * plateW;
    const blockTop = (118 / 300) * plateH;
    const blockW = (26 / 600) * plateW;
    const blockH = (22 / 300) * plateH;
    metrics.blockRect = {
      top: Math.max(0, blockTop),
      left: Math.max(0, blockLeft),
      right: Math.max(0, metrics.stageW - (blockLeft + blockW)),
      bottom: Math.max(0, metrics.stageH - (blockTop + blockH))
    };
  }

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

function applyScrollVisuals(p) {
  state.scrollProgress = p;
  const pct = Math.round(p * 100);
  if (dom.counter) dom.counter.textContent = `${pct === 100 ? "100" : String(pct).padStart(2, "0")}%`;
  if (dom.roScroll) dom.roScroll.textContent = `${pct}%`;

  if (!metrics.pinned) {
    if (dom.band2Layer) {
      dom.band2Layer.style.clipPath = "";
      dom.band2Layer.style.transform = "";
      dom.band2Layer.style.opacity = "";
      dom.band2Layer.style.pointerEvents = "auto";
    }
    if (dom.band2Content) {
      dom.band2Content.style.opacity = "";
      dom.band2Content.style.transform = "";
      dom.band2Content.style.pointerEvents = "auto";
    }
    [dom.masthead, dom.mastheadInner, dom.varBCopy, dom.varBGutterMeta, dom.varBTri, dom.varCH1, dom.varCDatumRail].forEach((el) => {
      if (!el) return;
      el.style.opacity = "";
      el.style.transform = "";
      el.style.pointerEvents = "";
    });
    if (dom.shutterL) { dom.shutterL.style.transform = ""; dom.shutterL.style.setProperty("--seam-alpha", "0"); }
    if (dom.shutterR) { dom.shutterR.style.transform = ""; dom.shutterR.style.setProperty("--seam-alpha", "0"); }
    dom.tracks.forEach((tr) => { if (tr) tr.style.transform = ""; });
    if (dom.curtainRule) dom.curtainRule.style.opacity = "0";
    if (dom.plateZoom) dom.plateZoom.style.transform = "";
    if (dom.portalFrame) dom.portalFrame.style.opacity = "0";
    return;
  }

  /* Universal 3-stage timing */
  const exitP = clamp(p / 0.28, 0, 1);
  const shieldP = easeInOutCubic(clamp((p - 0.14) / 0.50, 0, 1));
  const contentP = easeOutCubic(clamp((p - 0.64) / 0.32, 0, 1));

  if (dom.band2Content) {
    dom.band2Content.style.opacity = contentP.toFixed(3);
    dom.band2Content.style.transform = `translate3d(0, ${(18 * (1 - contentP)).toFixed(1)}px, 0)`;
    dom.band2Content.style.pointerEvents = contentP > 0.4 ? "auto" : "none";
  }

  if (state.variant === "A") {
    applyHeroExit([dom.mastheadInner], exitP);
    if (dom.masthead) {
      dom.masthead.style.opacity = (1 - easeOutQuad(clamp((p - 0.14) / 0.38, 0, 1))).toFixed(3);
      dom.masthead.style.transform = `translate3d(0, ${(-shieldP * 100).toFixed(2)}%, 0)`;
      dom.masthead.style.pointerEvents = exitP > 0.2 ? "none" : "auto";
    }
    const seamAlpha = shieldP > 0.01 && shieldP < 0.99 ? "1" : "0";
    if (dom.shutterL) {
      dom.shutterL.style.transform = `translate3d(${(-shieldP * 102).toFixed(2)}%, 0, 0)`;
      dom.shutterL.style.setProperty("--seam-alpha", seamAlpha);
    }
    if (dom.shutterR) {
      dom.shutterR.style.transform = `translate3d(${(shieldP * 102).toFixed(2)}%, 0, 0)`;
      dom.shutterR.style.setProperty("--seam-alpha", seamAlpha);
    }
    if (dom.band2Layer) {
      dom.band2Layer.style.clipPath = "none";
      dom.band2Layer.style.transform = "translate3d(0, 0, 0)";
      dom.band2Layer.style.opacity = "1";
      dom.band2Layer.style.pointerEvents = contentP > 0.4 ? "auto" : "none";
    }
  } else if (state.variant === "B") {
    applyHeroExit([dom.varBCopy, dom.varBGutterMeta, dom.varBTri], exitP);
    const speeds = [0.12, 0.28, 0.46];
    dom.tracks.forEach((tr, i) => {
      if (!tr) return;
      tr.style.transform = `translate3d(0, ${(p * speeds[i] * metrics.stageH).toFixed(1)}px, 0)`;
    });
    const topClip = (1 - shieldP) * 100;
    if (dom.band2Layer) {
      dom.band2Layer.style.zIndex = "3";
      dom.band2Layer.style.clipPath = `inset(${topClip.toFixed(2)}% 0 0 0)`;
      dom.band2Layer.style.transform = "translate3d(0, 0, 0)";
      dom.band2Layer.style.opacity = "1";
      dom.band2Layer.style.pointerEvents = contentP > 0.4 ? "auto" : "none";
    }
    if (dom.curtainRule) {
      dom.curtainRule.style.opacity = shieldP > 0.01 && shieldP < 0.99 ? "1" : "0";
      dom.curtainRule.style.transform = `translate3d(0, ${(-shieldP * metrics.stageH).toFixed(1)}px, 0)`;
    }
  } else if (state.variant === "C") {
    applyHeroExit([dom.varCH1, dom.varCDatumRail], exitP);
    /* Bold zoom 1.0 -> 4.8 anchored squarely at the cobalt block center (61% 43%) */
    const zoomP = clamp((p - 0.16) / 0.48, 0, 1);
    const zoom = 1 + easeInOutCubic(zoomP) * 3.8;
    if (dom.plateZoom) {
      dom.plateZoom.style.transform = `scale(${zoom.toFixed(4)})`;
    }
    /* Solid cobalt portal expands outward from exact cobalt rounded block rect (0.20 -> 0.64) */
    const portalP = easeInOutCubic(clamp((p - 0.20) / 0.44, 0, 1));
    const br = metrics.blockRect;
    const top = (br.top * (1 - portalP)).toFixed(1);
    const right = (br.right * (1 - portalP)).toFixed(1);
    const bottom = (br.bottom * (1 - portalP)).toFixed(1);
    const left = (br.left * (1 - portalP)).toFixed(1);
    const clipVal = `inset(${top}px ${right}px ${bottom}px ${left}px)`;
    const active = p > 0.18;
    if (dom.band2Layer) {
      dom.band2Layer.style.zIndex = "3";
      dom.band2Layer.style.clipPath = clipVal;
      dom.band2Layer.style.transform = "translate3d(0, 0, 0)";
      dom.band2Layer.style.opacity = active ? "1" : "0";
      dom.band2Layer.style.pointerEvents = contentP > 0.4 ? "auto" : "none";
    }
    if (dom.portalFrame) {
      dom.portalFrame.style.clipPath = clipVal;
      dom.portalFrame.style.opacity = active && portalP < 0.99 ? "1" : "0";
    }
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
   MOUNT, PROOF TOGGLE, URL SYNC, 02E THEME TRANSITION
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
  html.setAttribute("data-variant", state.variant);

  stopHeroTimers();
  if (resetScroll) window.scrollTo(0, 0);

  if (state.variant === "A") heroMount.innerHTML = buildVariantA();
  else if (state.variant === "B") heroMount.innerHTML = buildVariantB();
  else heroMount.innerHTML = buildVariantC();

  cacheDomRefs();
  setupAmbient("amb");
  observeButtons(heroMount);
  resetDivider02B1(isReduced());
  syncChromeControls();
  syncURL();
  measureLayout();
  replayHero();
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
  replayHero();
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
  updateHeroAmbient(now);
  if (detector.score > 0 && now - detector.lastT > 160) compute04CScore(now);
  requestAnimationFrame(tick);
}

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
