/* =====================================================================
   CONDUIT ENGINE — EXACT 6×3 GRAPH, PATH BUILDER & C1/C2/C3 IDLE MODES
   Models M4_LAYOUT's exact thick 11px centerlines in viewBox="0 0 600 300".
   Zero off-track drift, cumulative ±90° CSS detents, pinch tile 9 immutable.
   ===================================================================== */

import { SVG_NS, M4_LAYOUT, WHISPER_SEG_SPECS } from "./geometry.js";

const COLS = 6;
const ROWS = 3;
const TILE_COUNT = COLS * ROWS;
const PINCH_IDX = 9;
const DESKTOP_EMPTY = new Set([3, 4, 5, 10, 11]);
const DIRS = ["N", "E", "S", "W"];
const OPP = { N: "S", S: "N", E: "W", W: "E" };
const DELTA = { N: [0, -1], E: [1, 0], S: [0, 1], W: [-1, 0] };
const PORT_LOCAL = { N: [50, 0], E: [100, 50], S: [50, 100], W: [0, 50] };

/* Exact point inside tile 9's rounded r=6 elbow (on thick centerline, inside r=5 dot at 50,50) */
const PINCH_MID_LOCAL = [
  44 + 6 * Math.SQRT1_2, // 48.242640687...
  56 - 6 * Math.SQRT1_2  // 51.757359312...
];
const PINCH_NODE_WORLD = { x: 350, y: 150 };

/* Base unrotated (rotDeg = 0) thick 11px centerline segments per tile type */
const BASE_SEGMENTS = {
  se: [{ ports: ["E", "S"], kind: "arc", cx: 100, cy: 100 }],
  sw: [{ ports: ["W", "S"], kind: "arc", cx: 0, cy: 100 }],
  ne: [{ ports: ["E", "N"], kind: "arc", cx: 100, cy: 0 }],
  nw: [{ ports: ["W", "N"], kind: "arc", cx: 0, cy: 0 }],
  h: [{ ports: ["W", "E"], kind: "line" }],
  v: [{ ports: ["N", "S"], kind: "line" }],
  dual: [
    { ports: ["W", "N"], kind: "arc", cx: 0, cy: 0 },
    { ports: ["E", "S"], kind: "arc", cx: 100, cy: 100 }
  ],
  dual2: [
    { ports: ["W", "S"], kind: "arc", cx: 0, cy: 100 },
    { ports: ["E", "N"], kind: "arc", cx: 100, cy: 0 }
  ],
  pinch: [{ ports: ["W", "S"], kind: "pinch" }]
};

const normSteps = (deg) => ((Math.round(deg / 90) % 4) + 4) % 4;

function rotPointCW([x, y], steps) {
  let px = x;
  let py = y;
  for (let i = 0; i < steps; i++) {
    const nx = 100 - py;
    py = px;
    px = nx;
  }
  return [px, py];
}

function rotDirCW(dir, steps) {
  return DIRS[(DIRS.indexOf(dir) + steps) % 4];
}

function tileOrigin(idx) {
  return [(idx % COLS) * 100, Math.floor(idx / COLS) * 100];
}

function portWorld(idx, dir) {
  const [ox, oy] = tileOrigin(idx);
  const [lx, ly] = PORT_LOCAL[dir];
  return [ox + lx, oy + ly];
}

function neighborOf(idx, dir) {
  const col = idx % COLS;
  const row = Math.floor(idx / COLS);
  const [dc, dr] = DELTA[dir];
  const nc = col + dc;
  const nr = row + dr;
  if (nc < 0 || nc >= COLS || nr < 0 || nr >= ROWS) return -1;
  return nr * COLS + nc;
}

/* Exact SVG arc sweep-flag in y-down coordinates */
function arcSweepFlag(x0, y0, x1, y1, cx, cy) {
  const cross = (x0 - cx) * (y1 - cy) - (y0 - cy) * (x1 - cx);
  return cross > 0 ? 1 : 0;
}

const fmt = (n) => Number(n.toFixed(3));

function getTileSegments(idx, rotDeg) {
  const item = M4_LAYOUT[idx];
  const steps = idx === PINCH_IDX ? 0 : normSteps(rotDeg);
  const [ox, oy] = tileOrigin(idx);
  return BASE_SEGMENTS[item.t].map((seg, segIdx) => {
    const p0 = rotDirCW(seg.ports[0], steps);
    const p1 = rotDirCW(seg.ports[1], steps);
    const center = seg.kind === "arc" ? rotPointCW([seg.cx, seg.cy], steps) : null;
    return {
      idx,
      segIdx,
      kind: seg.kind,
      ports: [p0, p1],
      cx: center ? ox + center[0] : 0,
      cy: center ? oy + center[1] : 0,
      ox,
      oy
    };
  });
}

/* Exact SVG path command for traversing one segment from entryDir -> exitDir */
function segmentSvgCmd(seg, entryDir, exitDir, { includeMove = false } = {}) {
  const [sx, sy] = portWorld(seg.idx, entryDir);
  const [ex, ey] = portWorld(seg.idx, exitDir);
  const lead = includeMove ? `M ${fmt(sx)} ${fmt(sy)} ` : "";

  if (seg.kind === "line") {
    return `${lead}L ${fmt(ex)} ${fmt(ey)}`;
  }
  if (seg.kind === "arc") {
    const sweep = arcSweepFlag(sx, sy, ex, ey, seg.cx, seg.cy);
    return `${lead}A 50 50 0 0 ${sweep} ${fmt(ex)} ${fmt(ey)}`;
  }
  /* Pinch L-tile (immutable 0°: W <-> S via r=6 elbow) */
  if (entryDir === "W" && exitDir === "S") {
    return `${lead}L ${fmt(seg.ox + 44)} ${fmt(seg.oy + 50)} A 6 6 0 0 1 ${fmt(seg.ox + 50)} ${fmt(seg.oy + 56)} L ${fmt(ex)} ${fmt(ey)}`;
  }
  return `${lead}L ${fmt(seg.ox + 50)} ${fmt(seg.oy + 56)} A 6 6 0 0 0 ${fmt(seg.ox + 44)} ${fmt(seg.oy + 50)} L ${fmt(ex)} ${fmt(ey)}`;
}

/* Exact SVG path command for a half-pinch leg entering tile 9 and stopping at pinchMid */
function halfPinchCmd(entryDir) {
  const [ox, oy] = tileOrigin(PINCH_IDX);
  const [mx, my] = [ox + PINCH_MID_LOCAL[0], oy + PINCH_MID_LOCAL[1]];
  if (entryDir === "W") {
    return `L ${fmt(ox + 44)} ${fmt(oy + 50)} A 6 6 0 0 1 ${fmt(mx)} ${fmt(my)}`;
  }
  return `L ${fmt(ox + 50)} ${fmt(oy + 56)} A 6 6 0 0 0 ${fmt(mx)} ${fmt(my)}`;
}

function buildRouteSpec(id, steps, { stopAtPinchMid = false } = {}) {
  /* Each step: { idx, entry, exit, segIdx? } */
  const parts = [];
  const segDetails = [];
  const kissPoints = [];
  let maxGap = 0;
  let prevEnd = null;

  for (let i = 0; i < steps.length; i++) {
    const st = steps[i];
    const segs = getTileSegments(st.idx, st.rotDeg);
    const seg = segs.find(
      (s) =>
        (s.ports[0] === st.entry && s.ports[1] === st.exit) ||
        (s.ports[1] === st.entry && s.ports[0] === st.exit)
    );
    if (!seg) return null;

    const [sx, sy] = portWorld(st.idx, st.entry);
    const isFinalPinch = stopAtPinchMid && i === steps.length - 1 && st.idx === PINCH_IDX;
    const [ex, ey] = isFinalPinch
      ? [seg.ox + PINCH_MID_LOCAL[0], seg.oy + PINCH_MID_LOCAL[1]]
      : portWorld(st.idx, st.exit);

    if (prevEnd) {
      const gap = Math.hypot(prevEnd[0] - sx, prevEnd[1] - sy);
      if (gap > maxGap) maxGap = gap;
    }

    const cmd = isFinalPinch
      ? (i === 0 ? `M ${fmt(sx)} ${fmt(sy)} ` : "") + halfPinchCmd(st.entry)
      : segmentSvgCmd(seg, st.entry, st.exit, { includeMove: i === 0 });
    parts.push(cmd);

    const tileType = M4_LAYOUT[st.idx].t;
    if (tileType === "dual" || tileType === "dual2" || st.idx === PINCH_IDX) {
      const [ox, oy] = tileOrigin(st.idx);
      kissPoints.push({ x: ox + 50, y: oy + 50, isPinch: st.idx === PINCH_IDX, stepIndex: i });
    }

    segDetails.push({ idx: st.idx, entry: st.entry, exit: isFinalPinch ? "MID" : st.exit, start: [sx, sy], end: [ex, ey] });
    prevEnd = [ex, ey];
  }

  return {
    id,
    d: parts.join(" "),
    tileIndices: steps.map((s) => s.idx),
    steps: segDetails,
    kissPoints,
    maxGap: Number(maxGap.toFixed(4)),
    signature: steps.map((s) => `${s.idx}:${s.entry}>${s.exit}`).join("|")
  };
}

function isTraversable(idx, desktopMode) {
  if (idx < 0 || idx >= TILE_COUNT) return false;
  return desktopMode ? !DESKTOP_EMPTY.has(idx) : true;
}

function buildAdjacency(rotations, desktopMode) {
  const portToSeg = new Map();
  for (let idx = 0; idx < TILE_COUNT; idx++) {
    if (!isTraversable(idx, desktopMode)) continue;
    const segs = getTileSegments(idx, rotations[idx]);
    segs.forEach((seg) => {
      portToSeg.set(`${idx}:${seg.ports[0]}`, seg);
      portToSeg.set(`${idx}:${seg.ports[1]}`, seg);
    });
  }
  return portToSeg;
}

/* Walk a connected undirected component strictly forward until boundary/wall/repeat */
function traceFrom(startIdx, entryDir, rotations, desktopMode, adj, maxSteps = 20) {
  const steps = [];
  const usedUndirected = new Set();
  let curIdx = startIdx;
  let curEntry = entryDir;

  for (let step = 0; step < maxSteps; step++) {
    const seg = adj.get(`${curIdx}:${curEntry}`);
    if (!seg) break;
    const edgeKey = `${seg.idx}#${seg.segIdx}`;
    if (usedUndirected.has(edgeKey)) break;
    usedUndirected.add(edgeKey);

    const exitDir = seg.ports[0] === curEntry ? seg.ports[1] : seg.ports[0];
    steps.push({ idx: curIdx, entry: curEntry, exit: exitDir, rotDeg: rotations[curIdx] });

    const nextIdx = neighborOf(curIdx, exitDir);
    if (!isTraversable(nextIdx, desktopMode)) break;
    const nextEntry = OPP[exitDir];
    if (!adj.has(`${nextIdx}:${nextEntry}`)) break;
    curIdx = nextIdx;
    curEntry = nextEntry;
  }
  return steps;
}

function enumerateRoutes(rotations, desktopMode) {
  const adj = buildAdjacency(rotations, desktopMode);
  const candidates = [];
  const seen = new Set();

  for (let idx = 0; idx < TILE_COUNT; idx++) {
    if (!isTraversable(idx, desktopMode)) continue;
    for (const dir of DIRS) {
      const seg = adj.get(`${idx}:${dir}`);
      if (!seg) continue;
      const nIdx = neighborOf(idx, dir);
      const isTerminalStart = !isTraversable(nIdx, desktopMode) || !adj.has(`${nIdx}:${OPP[dir]}`);
      if (!isTerminalStart) continue;
      const steps = traceFrom(idx, dir, rotations, desktopMode, adj);
      if (steps.length < 2) continue;
      const sig = steps.map((s) => `${s.idx}:${s.entry}>${s.exit}`).join("|");
      if (!seen.has(sig)) {
        seen.add(sig);
        candidates.push(buildRouteSpec("live", steps));
      }
    }
  }

  /* Also detect closed loops (no terminal start!) */
  for (let idx = 0; idx < TILE_COUNT; idx++) {
    if (!isTraversable(idx, desktopMode)) continue;
    for (const seg of getTileSegments(idx, rotations[idx])) {
      const steps = traceFrom(idx, seg.ports[0], rotations, desktopMode, adj);
      if (steps.length >= 4) {
        const first = steps[0];
        const last = steps[steps.length - 1];
        const isClosed = neighborOf(last.idx, last.exit) === first.idx && OPP[last.exit] === first.entry;
        if (isClosed) {
          const sig = `loop:${steps.map((s) => s.idx).sort((a, b) => a - b).join(",")}`;
          if (!seen.has(sig)) {
            seen.add(sig);
            candidates.push(buildRouteSpec("loop", steps));
          }
        }
      }
    }
  }

  return candidates.filter(Boolean);
}

function pickBestRoute(routes, prevSig) {
  if (!routes.length) return null;
  let best = null;
  let bestScore = -Infinity;
  for (const r of routes) {
    const uniqueTiles = new Set(r.tileIndices).size;
    const touchesPinch = r.tileIndices.includes(PINCH_IDX);
    const samePenalty = r.signature === prevSig ? 5.5 : 0;
    const score = r.tileIndices.length * 1.15 + uniqueTiles * 0.4 + (touchesPinch ? 2.6 : 0) - samePenalty;
    if (score > bestScore) {
      bestScore = score;
      best = r;
    }
  }
  return best;
}

/* Effective rotation difference check so h/v 180° flips aren't treated as changes */
function isVisualChange(idx, deltaDeg) {
  const t = M4_LAYOUT[idx].t;
  if (idx === PINCH_IDX) return false;
  if (t === "h" || t === "v" || t === "dual" || t === "dual2") return normSteps(deltaDeg) % 2 !== 0;
  return normSteps(deltaDeg) !== 0;
}

/* Straight chassis tiles whose interior ends must never be severed by a neighbor click */
function hasOrphanedStraightTile(rotations, desktopMode) {
  const adj = buildAdjacency(rotations, desktopMode);
  for (let idx = 0; idx < TILE_COUNT; idx++) {
    if (!isTraversable(idx, desktopMode)) continue;
    const t = M4_LAYOUT[idx].t;
    if (t !== "h" && t !== "v") continue;
    const seg = getTileSegments(idx, rotations[idx])[0];
    for (const dir of seg.ports) {
      const nIdx = neighborOf(idx, dir);
      if (nIdx >= 0 && isTraversable(nIdx, desktopMode) && !adj.has(`${nIdx}:${OPP[dir]}`)) {
        return true;
      }
    }
  }
  return false;
}

/* Deterministic pseudo-random shuffle biased lightly for organic switchyard variety.
   On desktop, tile 2 stays locked at 0° beside "Your music, bit-exact" and straight
   chassis tiles [1, 6, 16] are never severed into blunt interior dead-ends. */
function chooseSwitchyardMove(rotations, desktopMode, prevSig, recentTiles, cycleSeed) {
  const locked = new Set([PINCH_IDX]);
  if (desktopMode) {
    locked.add(2); // Keep dual tile beside H1 calm at 0°
    locked.add(0);
    locked.add(1);
    locked.add(6);
    locked.add(12);
    locked.add(16);
    locked.add(17);
  }
  const rotatable = [];
  for (let i = 0; i < TILE_COUNT; i++) {
    if (locked.has(i) || !isTraversable(i, desktopMode)) continue;
    rotatable.push(i);
  }
  const scoredMoves = [];
  const deltas = [90, -90];
  let seed = (cycleSeed * 1103515245 + 12345) >>> 0;
  const rand = () => {
    seed = (seed * 1664525 + 1013904223) >>> 0;
    return seed / 4294967296;
  };

  /* Sample 64 candidate 2- and 3-tile ±90° moves across interior junctions */
  for (let attempt = 0; attempt < 64; attempt++) {
    const count = attempt % 2 === 0 ? 2 : 3;
    const picked = [];
    let guard = 0;
    while (picked.length < count && guard++ < 40) {
      const idx = rotatable[Math.floor(rand() * rotatable.length)];
      if (!picked.includes(idx)) picked.push(idx);
    }
    if (picked.length < 2) continue;

    const moves = picked.map((idx) => ({
      idx,
      delta: deltas[Math.floor(rand() * deltas.length)]
    }));
    if (!moves.every((m) => isVisualChange(m.idx, m.delta))) continue;

    const nextRot = rotations.slice();
    moves.forEach((m) => { nextRot[m.idx] += m.delta; });
    if (hasOrphanedStraightTile(nextRot, desktopMode)) continue;

    const routes = enumerateRoutes(nextRot, desktopMode);
    const best = pickBestRoute(routes, prevSig);
    if (!best || best.tileIndices.length < 4 || best.signature === prevSig) continue;

    const repeatPenalty = moves.reduce((acc, m) => acc + (recentTiles.has(m.idx) ? 2.4 : 0), 0);
    const pinchBonus = best.tileIndices.includes(PINCH_IDX) ? 3.2 : 0;
    const score = best.tileIndices.length * 1.4 + pinchBonus - repeatPenalty + rand() * 0.4;
    scoredMoves.push({ moves, score, route: best });
  }

  if (scoredMoves.length) {
    scoredMoves.sort((a, b) => b.score - a.score);
    return scoredMoves[0].moves;
  }

  /* Guaranteed zero-orphan interior fallback: dual keystones 8 and 15 */
  return [
    { idx: 8, delta: 90 },
    { idx: 15, delta: 90 }
  ];
}

/* Explicit curated step specs for C2 (Antiphonal Relay) and C3 (Dual-Stream Sync) */
function makeStep(idx, entry, exit, rotations) {
  return { idx, entry, exit, rotDeg: rotations[idx] };
}

/* C2 curated states — tile 2 locked at 0°, strictly interior keystones [8, 15], orphanHV = 0 */
const C2_STATE_DEFS = [
  {
    name: "archival-loop",
    targetMod: {},
    routeSteps: (r) => [
      makeStep(2, "N", "W", r),
      makeStep(1, "E", "W", r),
      makeStep(0, "E", "S", r),
      makeStep(6, "N", "S", r),
      makeStep(12, "N", "E", r),
      makeStep(13, "W", "N", r),
      makeStep(7, "S", "E", r),
      makeStep(8, "W", "N", r),
      makeStep(2, "S", "E", r)
    ]
  },
  {
    name: "pinch-meridian",
    targetMod: { 8: 90, 15: 90 },
    routeSteps: (r) => [
      makeStep(2, "N", "W", r),
      makeStep(1, "E", "W", r),
      makeStep(0, "E", "S", r),
      makeStep(6, "N", "S", r),
      makeStep(12, "N", "E", r),
      makeStep(13, "W", "N", r),
      makeStep(7, "S", "E", r),
      makeStep(8, "W", "S", r),
      makeStep(14, "N", "E", r),
      makeStep(15, "W", "N", r),
      makeStep(9, "S", "W", r),
      makeStep(8, "E", "N", r),
      makeStep(2, "S", "E", r)
    ]
  },
  {
    name: "pinch-quartet",
    targetMod: { 15: 90 },
    routeSteps: (r) => [
      makeStep(9, "W", "S", r),
      makeStep(15, "N", "W", r),
      makeStep(14, "E", "N", r),
      makeStep(8, "S", "E", r)
    ]
  }
];

const STREAM_B_CASING_W = [5.4, 6.6, 7.8, 8.8, 9.8];
const STREAM_B_CORE_W = [1.8, 2.8, 3.8, 4.8, 5.8];

function createStreamNodes(svgRoot, id, strokeVar, { headKind = "circle", withCasing = false } = {}) {
  const pathEl = document.createElementNS(SVG_NS, "path");
  pathEl.setAttribute("id", `${id}-path`);
  pathEl.setAttribute("fill", "none");
  pathEl.setAttribute("stroke", "none");

  const grp = document.createElementNS(SVG_NS, "g");
  grp.setAttribute("id", `${id}-whisper-group`);
  grp.setAttribute("opacity", "0");

  const casingSegs = [];
  if (withCasing) {
    /* Separate solid <g class="stream-casing"> layer behind <g class="stream-core">
       so the 5 width steps union into ONE unbroken tapered silhouette with zero pill-joint seams */
    const casingGrp = document.createElementNS(SVG_NS, "g");
    casingGrp.setAttribute("class", "stream-casing");
    WHISPER_SEG_SPECS.forEach((s, i) => {
      const cSeg = document.createElementNS(SVG_NS, "path");
      cSeg.setAttribute("id", `${id}-casing-${i}`);
      cSeg.setAttribute("fill", "none");
      cSeg.setAttribute("stroke", "var(--lomus-bg)");
      cSeg.setAttribute("stroke-width", String(STREAM_B_CASING_W[i]));
      cSeg.setAttribute("stroke-linecap", "round");
      cSeg.dataset.frac = String(s.len);
      cSeg.dataset.alpha = "1";
      casingGrp.appendChild(cSeg);
      casingSegs.push(cSeg);
    });
    grp.appendChild(casingGrp);
  }

  const coreGrp = document.createElementNS(SVG_NS, "g");
  coreGrp.setAttribute("class", "stream-core");
  const segs = WHISPER_SEG_SPECS.map((s, i) => {
    const seg = document.createElementNS(SVG_NS, "path");
    seg.setAttribute("id", `${id}-seg-${i}`);
    seg.setAttribute("fill", "none");
    seg.setAttribute("stroke", strokeVar);
    seg.setAttribute("stroke-width", String(withCasing ? STREAM_B_CORE_W[i] : s.width));
    seg.setAttribute("stroke-linecap", "round");
    seg.dataset.frac = String(s.len);
    seg.dataset.alpha = withCasing ? "1" : String(s.alpha);
    coreGrp.appendChild(seg);
    return seg;
  });
  grp.appendChild(coreGrp);

  let head;
  if (headKind === "rect") {
    /* Solid rounded pinch-rect cap echoing 1a-pinch-l.svg with crisp bg knockout rim */
    head = document.createElementNS(SVG_NS, "rect");
    head.setAttribute("id", `${id}-head`);
    head.setAttribute("x", "-5.8");
    head.setAttribute("y", "-4.6");
    head.setAttribute("width", "11.6");
    head.setAttribute("height", "9.2");
    head.setAttribute("rx", "2.4");
    head.setAttribute("fill", strokeVar);
    head.setAttribute("stroke", "var(--lomus-bg)");
    head.setAttribute("stroke-width", "1.8");
    head.setAttribute("opacity", "0");
  } else {
    head = document.createElementNS(SVG_NS, "circle");
    head.setAttribute("id", `${id}-head`);
    head.setAttribute("r", "5.6");
    head.setAttribute("fill", strokeVar);
    head.setAttribute("stroke", "var(--lomus-bg)");
    head.setAttribute("stroke-width", "1.6");
    head.setAttribute("opacity", "0");
  }

  svgRoot.appendChild(pathEl);
  svgRoot.appendChild(grp);
  svgRoot.appendChild(head);

  return {
    id,
    pathEl,
    grp,
    casingSegs,
    segs,
    head,
    headKind,
    spec: null,
    totalLen: 0,
    kissSamples: [],
    startDelay: 0,
    duration: 2000,
    currentU: 0,
    currentPoint: null,
    done: false
  };
}

export function createConduitEngine({ svgEl, getGridTiles, getPinchBlockEl, isReduced, getScrollProgress, isPinned }) {
  let variant = "C1";
  let desktopMode = window.innerWidth >= 1024;
  let phase = "idle"; // locking | hold | travel | rotate | reduced
  let cycleIdx = 0;
  let c2StateIdx = 0;
  let c3Mode = "split"; // split | converge
  let runId = 0;
  let timers = [];
  let rotations = new Array(TILE_COUNT).fill(0);
  let lastRouteSig = "";
  let recentTiles = new Set();
  let phaseStart = 0;
  let convergedPulseAt = 0;

  /* Layers inside #amb-svg */
  const guideFlashLayer = document.createElementNS(SVG_NS, "g");
  guideFlashLayer.setAttribute("class", "conduit-flash-layer");
  const kissLayer = document.createElementNS(SVG_NS, "g");
  kissLayer.setAttribute("class", "conduit-kiss-layer");
  svgEl.innerHTML = "";
  svgEl.appendChild(guideFlashLayer);
  svgEl.appendChild(kissLayer);

  const streamA = createStreamNodes(svgEl, "amb-a", "var(--lomus-cobalt)", { headKind: "circle" });
  const streamB = createStreamNodes(svgEl, "amb-b", "var(--lomus-ink)", { headKind: "rect", withCasing: true });
  const streams = [streamA, streamB];
  const kissWaves = [];
  const guideFlashes = [];

  function clearTimers() {
    timers.forEach((id) => clearTimeout(id));
    timers = [];
  }

  function schedule(fn, ms, myRun) {
    const id = setTimeout(() => {
      if (myRun === runId) fn();
    }, ms);
    timers.push(id);
  }

  function hideStream(st) {
    st.grp.setAttribute("opacity", "0");
    st.head.setAttribute("opacity", "0");
    st.currentPoint = null;
  }

  function clearTransientEffects() {
    kissWaves.length = 0;
    guideFlashes.length = 0;
    kissLayer.innerHTML = "";
    guideFlashLayer.innerHTML = "";
    const pb = getPinchBlockEl();
    if (pb) pb.style.opacity = getScrollProgress() >= 0.2 ? "0" : "";
    convergedPulseAt = 0;
  }

  function applyTileRotations(indices, { instant = false, staggerMs = 0 } = {}) {
    const tileSvgs = getGridTiles();
    const myRun = runId;
    indices.forEach((idx, order) => {
      const svg = tileSvgs[idx];
      if (!svg) return;
      const apply = () => {
        svg.style.transition = instant ? "none" : "transform 480ms var(--ease-settle)";
        svg.style.transform = `rotate(${rotations[idx]}deg)`;
      };
      if (instant || staggerMs === 0) apply();
      else schedule(apply, order * staggerMs, myRun);
    });
  }

  function emitKiss(x, y, now, { isPinch = false } = {}) {
    const c = document.createElementNS(SVG_NS, "circle");
    c.setAttribute("cx", String(fmt(x)));
    c.setAttribute("cy", String(fmt(y)));
    c.setAttribute("r", "5.5");
    c.setAttribute("fill", "none");
    c.setAttribute("stroke", "var(--lomus-cobalt)");
    c.setAttribute("stroke-width", isPinch ? "1.8" : "1.4");
    c.setAttribute("opacity", "0.75");
    kissLayer.appendChild(c);
    kissWaves.push({ el: c, start: now, dur: isPinch ? 640 : 540, maxR: isPinch ? 22 : 17 });
  }

  function emitLandedNodeRing(idx, now) {
    const [ox, oy] = tileOrigin(idx);
    emitKiss(ox + 50, oy + 50, now, { isPinch: false });
  }

  function loadStreamSpec(st, spec, { duration, delay = 0 } = {}) {
    if (!spec) {
      st.spec = null;
      st.totalLen = 0;
      hideStream(st);
      return;
    }
    st.spec = spec;
    st.pathEl.setAttribute("d", spec.d);
    st.casingSegs.forEach((el) => el.setAttribute("d", spec.d));
    st.segs.forEach((el) => el.setAttribute("d", spec.d));
    st.totalLen = st.pathEl.getTotalLength();
    st.duration = duration;
    st.startDelay = delay;
    st.currentU = 0;
    st.done = false;
    st.currentPoint = null;

    /* Precompute normalized u position for every kiss node along this route */
    const samples = 200;
    st.kissSamples = spec.kissPoints.map((kp) => {
      let bestU = 0;
      let bestD = Infinity;
      for (let i = 0; i <= samples; i++) {
        const u = i / samples;
        const pt = st.pathEl.getPointAtLength(u * st.totalLen);
        const d = Math.hypot(pt.x - kp.x, pt.y - kp.y);
        if (d < bestD) { bestD = d; bestU = u; }
      }
      return { ...kp, u: bestU, fired: false };
    });
  }

  function computeDeltaToMod(currentDeg, targetModDeg) {
    const cur = ((Math.round(currentDeg / 90) % 2) + 2) % 2;
    const tgt = ((Math.round(targetModDeg / 90) % 2) + 2) % 2;
    return cur !== tgt ? 90 : 0;
  }

  function beginTravelPhase(myRun) {
    if (isReduced() || myRun !== runId) return;
    desktopMode = window.innerWidth >= 1024;
    const now = performance.now();
    phaseStart = now;
    phase = "travel";

    if (variant === "C1") {
      const routes = enumerateRoutes(rotations, desktopMode);
      const chosen = pickBestRoute(routes, lastRouteSig);
      if (chosen) {
        lastRouteSig = chosen.signature;
        loadStreamSpec(streamA, chosen, { duration: 1000 });
        const speed = 225; // SVG units / s
        streamA.duration = Math.max(1500, (streamA.totalLen / speed) * 1000);
      }
      loadStreamSpec(streamB, null, { duration: 0 });
    } else if (variant === "C2") {
      const def = C2_STATE_DEFS[c2StateIdx];
      const spec = buildRouteSpec(def.name, def.routeSteps(rotations));
      if (spec) {
        lastRouteSig = spec.signature;
        loadStreamSpec(streamA, spec, { duration: 1000 });
        const speed = 190; // Composed museum cadence
        streamA.duration = Math.max(2200, (streamA.totalLen / speed) * 1000);
      }
      loadStreamSpec(streamB, null, { duration: 0 });
    } else {
      /* C3: Dual-Stream Sync (Cobalt + Ink/Steel) */
      const speed = 192;
      if (c3Mode === "split") {
        const specA = buildRouteSpec("split-cobalt", [
          makeStep(2, "N", "W", rotations),
          makeStep(1, "E", "W", rotations),
          makeStep(0, "E", "S", rotations),
          makeStep(6, "N", "S", rotations),
          makeStep(12, "N", "E", rotations),
          makeStep(13, "W", "N", rotations),
          makeStep(7, "S", "E", rotations),
          makeStep(8, "W", "N", rotations),
          makeStep(2, "S", "E", rotations)
        ]);
        const specB = buildRouteSpec("split-steel", [
          makeStep(17, "N", "W", rotations),
          makeStep(16, "E", "W", rotations),
          makeStep(15, "E", "N", rotations),
          makeStep(9, "S", "W", rotations),
          makeStep(8, "E", "S", rotations),
          makeStep(14, "N", "E", rotations),
          makeStep(15, "W", "S", rotations)
        ]);
        loadStreamSpec(streamA, specA, { duration: 1000 });
        loadStreamSpec(streamB, specB, { duration: 1000 });
        streamA.duration = (streamA.totalLen / speed) * 1000;
        streamB.duration = (streamB.totalLen / speed) * 1000;
        streamA.startDelay = 0;
        streamB.startDelay = Math.max(0, (streamA.duration - streamB.duration) * 0.4);
      } else {
        /* Convergent Lock (tile 2 locked at 0°): mirror corners [13, 14] click inward */
        const specA = buildRouteSpec(
          "converge-cobalt",
          [
            makeStep(2, "E", "S", rotations),
            makeStep(8, "N", "W", rotations),
            makeStep(7, "E", "S", rotations),
            makeStep(13, "N", "E", rotations),
            makeStep(14, "W", "N", rotations),
            makeStep(8, "S", "E", rotations),
            makeStep(9, "W", "S", rotations)
          ],
          { stopAtPinchMid: true }
        );
        const specB = buildRouteSpec(
          "converge-ink",
          [
            makeStep(17, "N", "W", rotations),
            makeStep(16, "E", "W", rotations),
            makeStep(15, "E", "N", rotations),
            makeStep(9, "S", "W", rotations)
          ],
          { stopAtPinchMid: true }
        );
        loadStreamSpec(streamA, specA, { duration: 1000 });
        loadStreamSpec(streamB, specB, { duration: 1000 });
        const durA = (streamA.totalLen / speed) * 1000;
        const durB = (streamB.totalLen / speed) * 1000;
        const arrivalAt = Math.max(durA, durB);
        streamA.duration = durA;
        streamB.duration = durB;
        streamA.startDelay = arrivalAt - durA;
        streamB.startDelay = arrivalAt - durB;
      }
    }
  }

  function beginHoldThenRotate(myRun) {
    if (isReduced() || myRun !== runId) return;
    phase = "hold";
    hideStream(streamA);
    hideStream(streamB);

    const holdMs = variant === "C3" && c3Mode === "converge" ? 720 : 620;
    schedule(() => {
      if (isReduced() || myRun !== runId) return;
      phase = "rotate";
      desktopMode = window.innerWidth >= 1024;
      const moved = [];

      if (variant === "C1") {
        const moveList = chooseSwitchyardMove(rotations, desktopMode, lastRouteSig, recentTiles, cycleIdx + 1);
        recentTiles = new Set(moveList.map((m) => m.idx));
        moveList.forEach((m) => {
          rotations[m.idx] += m.delta;
          moved.push(m.idx);
        });
        applyTileRotations(moved, { staggerMs: 60 });
      } else if (variant === "C2") {
        c2StateIdx = (c2StateIdx + 1) % C2_STATE_DEFS.length;
        const nextDef = C2_STATE_DEFS[c2StateIdx];
        [8, 15].forEach((idx) => {
          const target = nextDef.targetMod[idx] || 0;
          const delta = computeDeltaToMod(rotations[idx], target);
          if (delta !== 0) {
            rotations[idx] += delta;
            moved.push(idx);
          }
        });
        applyTileRotations(moved, { staggerMs: 0 });
        /* Confirm settled junction nodes ONLY after the 480ms rotation lands (zero mid-turn X overlap) */
        schedule(() => {
          const landedNow = performance.now();
          moved.forEach((idx) => emitLandedNodeRing(idx, landedNow));
        }, 500, myRun);
      } else {
        /* C3: tile 2 stays locked at 0°; mirror corners [13, 14] click inward (+90/-90) then back */
        c3Mode = c3Mode === "split" ? "converge" : "split";
        const delta13 = c3Mode === "converge" ? 90 : -90;
        const delta14 = c3Mode === "converge" ? -90 : 90;
        rotations[13] += delta13;
        rotations[14] += delta14;
        moved.push(13, 14);
        applyTileRotations(moved, { staggerMs: 0 });
      }

      cycleIdx += 1;
      const settleWait = 480 + moved.length * (variant === "C1" ? 60 : 0) + 160;
      schedule(() => beginTravelPhase(myRun), settleWait, myRun);
    }, holdMs, myRun);
  }

  function start(nextVariant) {
    variant = nextVariant;
    runId += 1;
    const myRun = runId;
    clearTimers();
    clearTransientEffects();
    hideStream(streamA);
    hideStream(streamB);

    cycleIdx = 0;
    c2StateIdx = 0;
    c3Mode = "split";
    lastRouteSig = "";
    recentTiles.clear();
    rotations = new Array(TILE_COUNT).fill(0);

    if (isReduced()) {
      applyTileRotations([...Array(TILE_COUNT).keys()], { instant: true });
      phase = "reduced";
      return;
    }

    /* Locked 01A initial 90° lock-in entrance */
    phase = "locking";
    const tileSvgs = getGridTiles();
    tileSvgs.forEach((svg, idx) => {
      svg.style.transition = "none";
      svg.style.transform = `rotate(${((idx * 90) % 270) + 90}deg)`;
    });
    void svgEl.getBoundingClientRect();

    tileSvgs.forEach((svg, idx) => {
      schedule(
        () => {
          svg.style.transition = "transform 460ms var(--ease-settle)";
          svg.style.transform = "rotate(0deg)";
        },
        30 + idx * 24,
        myRun
      );
    });

    const lockEndMs = 30 + (TILE_COUNT - 1) * 24 + 460 + 180;
    schedule(() => beginTravelPhase(myRun), lockEndMs, myRun);
  }

  function stop() {
    runId += 1;
    clearTimers();
    clearTransientEffects();
    hideStream(streamA);
    hideStream(streamB);
  }

  function updateStreamFrame(st, now, scrollFade) {
    if (!st.spec || !st.totalLen) return true;
    const elapsed = now - phaseStart - st.startDelay;
    if (elapsed < 0) {
      hideStream(st);
      return false;
    }
    const u = Math.min(1, elapsed / st.duration);
    st.currentU = u;

    if (elapsed >= st.duration) {
      if (!st.done) {
        st.done = true;
        if (variant === "C3" && c3Mode === "converge" && st === streamA) {
          emitKiss(PINCH_NODE_WORLD.x, PINCH_NODE_WORLD.y, now, { isPinch: true });
          convergedPulseAt = now;
        }
      }
      hideStream(st);
      return true;
    }

    const headDist = u * st.totalLen;
    const isConverge = variant === "C3" && c3Mode === "converge";
    const env = (u < 0.1 ? u / 0.1 : !isConverge && u > 0.88 ? (1 - u) / 0.12 : 1) * scrollFade;
    const baseAlpha = st === streamB ? 1 : 1;
    st.grp.setAttribute("opacity", (env * baseAlpha).toFixed(3));

    for (let i = 0; i < st.segs.length; i++) {
      const seg = st.segs[i];
      const dashLen = Number(seg.dataset.frac) * st.totalLen;
      const dash = `${dashLen.toFixed(1)} ${st.totalLen.toFixed(1)}`;
      const offset = (dashLen - headDist).toFixed(1);
      seg.setAttribute("stroke-dasharray", dash);
      seg.setAttribute("stroke-dashoffset", offset);
      seg.setAttribute("opacity", Number(seg.dataset.alpha).toFixed(2));
      const cSeg = st.casingSegs[i];
      if (cSeg) {
        cSeg.setAttribute("stroke-dasharray", dash);
        cSeg.setAttribute("stroke-dashoffset", offset);
        cSeg.setAttribute("opacity", Number(cSeg.dataset.alpha).toFixed(2));
      }
    }

    const pt = st.pathEl.getPointAtLength(headDist);
    st.currentPoint = { x: Number(pt.x.toFixed(2)), y: Number(pt.y.toFixed(2)) };
    if (st.headKind === "rect") {
      const p0 = st.pathEl.getPointAtLength(Math.max(0, headDist - 1.5));
      const p1 = st.pathEl.getPointAtLength(Math.min(st.totalLen, headDist + 1.5));
      const angleDeg = (Math.atan2(p1.y - p0.y, p1.x - p0.x) * 180) / Math.PI;
      st.head.setAttribute("transform", `translate(${pt.x.toFixed(2)} ${pt.y.toFixed(2)}) rotate(${angleDeg.toFixed(1)})`);
    } else {
      st.head.setAttribute("cx", pt.x.toFixed(2));
      st.head.setAttribute("cy", pt.y.toFixed(2));
    }
    st.head.setAttribute("opacity", (env * 0.98).toFixed(3));

    /* Emit crisp subtle kiss rings only at actual dual/pinch crossings */
    if (!(variant === "C3" && c3Mode === "converge")) {
      st.kissSamples.forEach((ks) => {
        if (!ks.fired && u >= ks.u) {
          ks.fired = true;
          emitKiss(ks.x, ks.y, now, { isPinch: ks.isPinch });
        }
      });
    }

    return false;
  }

  function tick(now) {
    if (isReduced()) return;
    const scrollFade = isPinned() ? Math.max(0, Math.min(1, 1 - getScrollProgress() / 0.14)) : 1;

    if (scrollFade <= 0.01) {
      hideStream(streamA);
      hideStream(streamB);
    } else if (phase === "travel") {
      const aDone = updateStreamFrame(streamA, now, scrollFade);
      const bDone = variant === "C3" ? updateStreamFrame(streamB, now, scrollFade) : true;
      if (aDone && bDone) {
        beginHoldThenRotate(runId);
      }
    }

    /* Update kiss ripples */
    for (let i = kissWaves.length - 1; i >= 0; i--) {
      const kw = kissWaves[i];
      const p = (now - kw.start) / kw.dur;
      if (p >= 1 || scrollFade <= 0.01) {
        kw.el.remove();
        kissWaves.splice(i, 1);
      } else {
        const e = 1 - Math.pow(1 - p, 3);
        kw.el.setAttribute("r", (5.5 + e * (kw.maxR - 5.5)).toFixed(1));
        kw.el.setAttribute("opacity", ((1 - p) * 0.72 * scrollFade).toFixed(3));
      }
    }

    /* Update C2 armed junction guide flashes */
    for (let i = guideFlashes.length - 1; i >= 0; i--) {
      const gf = guideFlashes[i];
      const p = (now - gf.start) / gf.dur;
      if (p >= 1 || scrollFade <= 0.01) {
        gf.el.remove();
        guideFlashes.splice(i, 1);
      } else {
        gf.el.setAttribute("opacity", ((1 - p) * 0.65 * scrollFade).toFixed(3));
      }
    }

    /* Subtle C3 pinch-block opacity settle on simultaneous convergence (zero glow/shadow/bounce) */
    const pb = getPinchBlockEl();
    if (pb && convergedPulseAt > 0) {
      const dp = (now - convergedPulseAt) / 260;
      if (dp >= 1) {
        pb.style.opacity = getScrollProgress() >= 0.2 ? "0" : "";
        convergedPulseAt = 0;
      } else if (getScrollProgress() < 0.2) {
        const dip = Math.sin(dp * Math.PI) * 0.22;
        pb.style.opacity = (1 - dip).toFixed(3);
      }
    }
  }

  function getDebug() {
    const activePaths = [];
    let maxTrackDeviationPx = 0;

    streams.forEach((st) => {
      if (!st.spec || !st.totalLen) return;
      if (st.currentPoint) {
        const expected = st.pathEl.getPointAtLength(st.currentU * st.totalLen);
        const dev = Math.hypot(expected.x - st.currentPoint.x, expected.y - st.currentPoint.y);
        if (dev > maxTrackDeviationPx) maxTrackDeviationPx = dev;
      }
      activePaths.push({
        id: st.spec.id,
        streamId: st.id,
        tileIndices: st.spec.tileIndices,
        steps: st.spec.steps,
        pointCount: st.spec.steps.length + 1,
        length: Number(st.totalLen.toFixed(2)),
        maxGap: st.spec.maxGap,
        currentU: Number(st.currentU.toFixed(4)),
        currentPoint: st.currentPoint,
        d: st.spec.d
      });
    });

    return {
      variant,
      phase,
      cycleIdx,
      subMode: variant === "C2" ? C2_STATE_DEFS[c2StateIdx].name : variant === "C3" ? c3Mode : "switchyard",
      desktopMode,
      rotations: rotations.slice(),
      activePaths,
      maxTrackDeviationPx: Number(maxTrackDeviationPx.toFixed(4))
    };
  }

  return { start, stop, tick, getDebug };
}
