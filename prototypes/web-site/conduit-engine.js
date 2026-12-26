/* =====================================================================
   CONDUIT ENGINE — LOCKED #159 C2 (ANTIPHONAL RELAY)
   Models M4_LAYOUT's exact thick 11px centerlines in viewBox="0 0 600 300".
   Curated 3-state interior patchbay progression (archival-loop ->
   pinch-meridian -> pinch-quartet) on keystones [8, 15]. Tile 2 and pinch
   tile 9 stay immutable at 0°. Post-settle landed-node rings only.
   ===================================================================== */

import { SVG_NS, M4_LAYOUT, WHISPER_SEG_SPECS } from "./geometry.js";

const COLS = 6;
const ROWS = 3;
const TILE_COUNT = COLS * ROWS;
const PINCH_IDX = 9;
const DIRS = ["N", "E", "S", "W"];
const PORT_LOCAL = { N: [50, 0], E: [100, 50], S: [50, 100], W: [0, 50] };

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
const fmt = (n) => Number(n.toFixed(3));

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

/* Exact SVG arc sweep-flag in y-down coordinates */
function arcSweepFlag(x0, y0, x1, y1, cx, cy) {
  const cross = (x0 - cx) * (y1 - cy) - (y0 - cy) * (x1 - cx);
  return cross > 0 ? 1 : 0;
}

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

function buildRouteSpec(id, steps) {
  const parts = [];
  const segDetails = [];
  const kissPoints = [];
  let maxGap = 0;
  let prevEnd = null;

  for (let i = 0; i < steps.length; i++) {
    const st = steps[i];
    const seg = getTileSegments(st.idx, st.rotDeg).find(
      (s) =>
        (s.ports[0] === st.entry && s.ports[1] === st.exit) ||
        (s.ports[1] === st.entry && s.ports[0] === st.exit)
    );
    if (!seg) return null;

    const [sx, sy] = portWorld(st.idx, st.entry);
    const [ex, ey] = portWorld(st.idx, st.exit);

    if (prevEnd) {
      const gap = Math.hypot(prevEnd[0] - sx, prevEnd[1] - sy);
      if (gap > maxGap) maxGap = gap;
    }

    parts.push(segmentSvgCmd(seg, st.entry, st.exit, { includeMove: i === 0 }));

    const tileType = M4_LAYOUT[st.idx].t;
    if (tileType === "dual" || tileType === "dual2" || st.idx === PINCH_IDX) {
      const [ox, oy] = tileOrigin(st.idx);
      kissPoints.push({ x: ox + 50, y: oy + 50, isPinch: st.idx === PINCH_IDX, stepIndex: i });
    }

    segDetails.push({ idx: st.idx, entry: st.entry, exit: st.exit, start: [sx, sy], end: [ex, ey] });
    prevEnd = [ex, ey];
  }

  return {
    id,
    d: parts.join(" "),
    tileIndices: steps.map((s) => s.idx),
    steps: segDetails,
    kissPoints,
    maxGap: Number(maxGap.toFixed(4))
  };
}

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

function createStreamNodes(svgRoot, id) {
  const pathEl = document.createElementNS(SVG_NS, "path");
  pathEl.setAttribute("id", `${id}-path`);
  pathEl.setAttribute("fill", "none");
  pathEl.setAttribute("stroke", "none");

  const grp = document.createElementNS(SVG_NS, "g");
  grp.setAttribute("id", `${id}-whisper-group`);
  grp.setAttribute("opacity", "0");

  const coreGrp = document.createElementNS(SVG_NS, "g");
  coreGrp.setAttribute("class", "stream-core");
  const segs = WHISPER_SEG_SPECS.map((s, i) => {
    const seg = document.createElementNS(SVG_NS, "path");
    seg.setAttribute("id", `${id}-seg-${i}`);
    seg.setAttribute("fill", "none");
    seg.setAttribute("stroke", "var(--lomus-cobalt)");
    seg.setAttribute("stroke-width", String(s.width));
    seg.setAttribute("stroke-linecap", "round");
    seg.dataset.frac = String(s.len);
    seg.dataset.alpha = String(s.alpha);
    coreGrp.appendChild(seg);
    return seg;
  });
  grp.appendChild(coreGrp);

  const head = document.createElementNS(SVG_NS, "circle");
  head.setAttribute("id", `${id}-head`);
  head.setAttribute("r", "5.6");
  head.setAttribute("fill", "var(--lomus-cobalt)");
  head.setAttribute("stroke", "var(--lomus-bg)");
  head.setAttribute("stroke-width", "1.6");
  head.setAttribute("opacity", "0");

  svgRoot.appendChild(pathEl);
  svgRoot.appendChild(grp);
  svgRoot.appendChild(head);

  return {
    id,
    pathEl,
    grp,
    segs,
    head,
    spec: null,
    totalLen: 0,
    kissSamples: [],
    duration: 2200,
    currentU: 0,
    currentPoint: null,
    done: false
  };
}

function computeDeltaToMod(currentDeg, targetModDeg) {
  const cur = ((Math.round(currentDeg / 90) % 2) + 2) % 2;
  const tgt = ((Math.round(targetModDeg / 90) % 2) + 2) % 2;
  return cur !== tgt ? 90 : 0;
}

export function createConduitEngine({ svgEl, getGridTiles, isReduced, getScrollProgress, isPinned }) {
  let desktopMode = window.innerWidth >= 1024;
  let phase = "idle"; // locking | hold | travel | rotate | reduced
  let cycleIdx = 0;
  let c2StateIdx = 0;
  let runId = 0;
  let timers = [];
  let rotations = new Array(TILE_COUNT).fill(0);
  let phaseStart = 0;

  /* Layers inside #amb-svg (zero flash layer — post-settle rings only) */
  const kissLayer = document.createElementNS(SVG_NS, "g");
  kissLayer.setAttribute("class", "conduit-kiss-layer");
  svgEl.innerHTML = "";
  svgEl.appendChild(kissLayer);

  const streamA = createStreamNodes(svgEl, "amb-a");
  const kissWaves = [];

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

  function hideStream() {
    streamA.grp.setAttribute("opacity", "0");
    streamA.head.setAttribute("opacity", "0");
    streamA.currentPoint = null;
  }

  function clearTransientEffects() {
    kissWaves.length = 0;
    kissLayer.innerHTML = "";
  }

  function applyTileRotations(indices, { instant = false } = {}) {
    const tileSvgs = getGridTiles();
    indices.forEach((idx) => {
      const svg = tileSvgs[idx];
      if (!svg) return;
      svg.style.transition = instant ? "none" : "transform 480ms var(--ease-settle)";
      svg.style.transform = `rotate(${rotations[idx]}deg)`;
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

  function loadStreamSpec(spec) {
    if (!spec) {
      streamA.spec = null;
      streamA.totalLen = 0;
      hideStream();
      return;
    }
    streamA.spec = spec;
    streamA.pathEl.setAttribute("d", spec.d);
    streamA.segs.forEach((el) => el.setAttribute("d", spec.d));
    streamA.totalLen = streamA.pathEl.getTotalLength();
    streamA.duration = Math.max(2200, (streamA.totalLen / 190) * 1000); // Composed museum cadence
    streamA.currentU = 0;
    streamA.done = false;
    streamA.currentPoint = null;

    /* Precompute normalized u position for every kiss node along this route */
    const samples = 200;
    streamA.kissSamples = spec.kissPoints.map((kp) => {
      let bestU = 0;
      let bestD = Infinity;
      for (let i = 0; i <= samples; i++) {
        const u = i / samples;
        const pt = streamA.pathEl.getPointAtLength(u * streamA.totalLen);
        const d = Math.hypot(pt.x - kp.x, pt.y - kp.y);
        if (d < bestD) { bestD = d; bestU = u; }
      }
      return { ...kp, u: bestU, fired: false };
    });
  }

  function beginTravelPhase(myRun) {
    if (isReduced() || myRun !== runId) return;
    desktopMode = window.innerWidth >= 1024;
    phaseStart = performance.now();
    phase = "travel";
    const def = C2_STATE_DEFS[c2StateIdx];
    loadStreamSpec(buildRouteSpec(def.name, def.routeSteps(rotations)));
  }

  function beginHoldThenRotate(myRun) {
    if (isReduced() || myRun !== runId) return;
    phase = "hold";
    hideStream();

    schedule(() => {
      if (isReduced() || myRun !== runId) return;
      phase = "rotate";
      desktopMode = window.innerWidth >= 1024;
      const moved = [];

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
      applyTileRotations(moved);

      /* Confirm settled junction nodes ONLY after the 480ms rotation lands (zero mid-turn X overlap) */
      schedule(() => {
        const landedNow = performance.now();
        moved.forEach((idx) => emitLandedNodeRing(idx, landedNow));
      }, 500, myRun);

      cycleIdx += 1;
      schedule(() => beginTravelPhase(myRun), 480 + 160, myRun);
    }, 620, myRun);
  }

  function start() {
    runId += 1;
    const myRun = runId;
    clearTimers();
    clearTransientEffects();
    hideStream();

    cycleIdx = 0;
    c2StateIdx = 0;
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
    hideStream();
  }

  function updateStreamFrame(now, scrollFade) {
    if (!streamA.spec || !streamA.totalLen) return true;
    const elapsed = now - phaseStart;
    if (elapsed < 0) {
      hideStream();
      return false;
    }
    const u = Math.min(1, elapsed / streamA.duration);
    streamA.currentU = u;

    if (elapsed >= streamA.duration) {
      streamA.done = true;
      hideStream();
      return true;
    }

    const headDist = u * streamA.totalLen;
    const env = (u < 0.1 ? u / 0.1 : u > 0.88 ? (1 - u) / 0.12 : 1) * scrollFade;
    streamA.grp.setAttribute("opacity", env.toFixed(3));

    for (let i = 0; i < streamA.segs.length; i++) {
      const seg = streamA.segs[i];
      const dashLen = Number(seg.dataset.frac) * streamA.totalLen;
      seg.setAttribute("stroke-dasharray", `${dashLen.toFixed(1)} ${streamA.totalLen.toFixed(1)}`);
      seg.setAttribute("stroke-dashoffset", (dashLen - headDist).toFixed(1));
      seg.setAttribute("opacity", Number(seg.dataset.alpha).toFixed(2));
    }

    const pt = streamA.pathEl.getPointAtLength(headDist);
    streamA.currentPoint = { x: Number(pt.x.toFixed(2)), y: Number(pt.y.toFixed(2)) };
    streamA.head.setAttribute("cx", pt.x.toFixed(2));
    streamA.head.setAttribute("cy", pt.y.toFixed(2));
    streamA.head.setAttribute("opacity", (env * 0.98).toFixed(3));

    /* Emit crisp subtle kiss rings only at actual dual/pinch crossings */
    streamA.kissSamples.forEach((ks) => {
      if (!ks.fired && u >= ks.u) {
        ks.fired = true;
        emitKiss(ks.x, ks.y, now, { isPinch: ks.isPinch });
      }
    });

    return false;
  }

  function tick(now) {
    if (isReduced()) return;
    const scrollFade = isPinned() ? Math.max(0, Math.min(1, 1 - getScrollProgress() / 0.14)) : 1;

    if (scrollFade <= 0.01) {
      hideStream();
    } else if (phase === "travel" && updateStreamFrame(now, scrollFade)) {
      beginHoldThenRotate(runId);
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
  }

  function getDebug() {
    const activePaths = [];
    let maxTrackDeviationPx = 0;

    if (streamA.spec && streamA.totalLen) {
      if (streamA.currentPoint) {
        const expected = streamA.pathEl.getPointAtLength(streamA.currentU * streamA.totalLen);
        const dev = Math.hypot(expected.x - streamA.currentPoint.x, expected.y - streamA.currentPoint.y);
        if (dev > maxTrackDeviationPx) maxTrackDeviationPx = dev;
      }
      activePaths.push({
        id: streamA.spec.id,
        streamId: streamA.id,
        tileIndices: streamA.spec.tileIndices,
        steps: streamA.spec.steps,
        pointCount: streamA.spec.steps.length + 1,
        length: Number(streamA.totalLen.toFixed(2)),
        maxGap: streamA.spec.maxGap,
        currentU: Number(streamA.currentU.toFixed(4)),
        currentPoint: streamA.currentPoint,
        d: streamA.spec.d
      });
    }

    return {
      variant: "C2",
      phase,
      cycleIdx,
      subMode: C2_STATE_DEFS[c2StateIdx].name,
      desktopMode,
      rotations: rotations.slice(),
      activePaths,
      maxTrackDeviationPx: Number(maxTrackDeviationPx.toFixed(4))
    };
  }

  return { start, stop, tick, getDebug };
}
