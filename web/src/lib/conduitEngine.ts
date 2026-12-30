/**
 * Conduit Engine — Locked Hero C2 (Antiphonal Relay).
 * Port of ae10689:prototypes/web-site/conduit-engine.js.
 * NO internal requestAnimationFrame loop — driven solely via tick(now) from gsap.ticker.
 */

import { MOTION_CONFIG } from './motionConfig';
import { M4_LAYOUT, SVG_NS, WHISPER_SEG_SPECS, type M4TileType } from './heroGeometry';

const COLS = 6;
const ROWS = 3;
const TILE_COUNT = COLS * ROWS;
const PINCH_IDX = 9;
const DIRS = ['N', 'E', 'S', 'W'] as const;
type Dir = (typeof DIRS)[number];
const PORT_LOCAL: Record<Dir, readonly [number, number]> = {
  N: [50, 0],
  E: [100, 50],
  S: [50, 100],
  W: [0, 50],
};

interface BaseSegment {
  readonly ports: readonly [Dir, Dir];
  readonly kind: 'arc' | 'line' | 'pinch';
  readonly cx?: number;
  readonly cy?: number;
}

const BASE_SEGMENTS: Record<M4TileType, readonly BaseSegment[]> = {
  se: [{ ports: ['E', 'S'], kind: 'arc', cx: 100, cy: 100 }],
  sw: [{ ports: ['W', 'S'], kind: 'arc', cx: 0, cy: 100 }],
  ne: [{ ports: ['E', 'N'], kind: 'arc', cx: 100, cy: 0 }],
  nw: [{ ports: ['W', 'N'], kind: 'arc', cx: 0, cy: 0 }],
  h: [{ ports: ['W', 'E'], kind: 'line' }],
  v: [{ ports: ['N', 'S'], kind: 'line' }],
  dual: [
    { ports: ['W', 'N'], kind: 'arc', cx: 0, cy: 0 },
    { ports: ['E', 'S'], kind: 'arc', cx: 100, cy: 100 },
  ],
  dual2: [
    { ports: ['W', 'S'], kind: 'arc', cx: 0, cy: 100 },
    { ports: ['E', 'N'], kind: 'arc', cx: 100, cy: 0 },
  ],
  pinch: [{ ports: ['W', 'S'], kind: 'pinch' }],
};

interface StepInput {
  readonly idx: number;
  readonly entry: Dir;
  readonly exit: Dir;
  readonly rotDeg: number;
}

interface SegDetail {
  readonly idx: number;
  readonly entry: Dir;
  readonly exit: Dir;
  readonly start: readonly [number, number];
  readonly end: readonly [number, number];
}

interface KissPoint {
  readonly x: number;
  readonly y: number;
  readonly isPinch: boolean;
  readonly stepIndex: number;
}

interface KissSample extends KissPoint {
  readonly u: number;
  fired: boolean;
}

interface RouteSpec {
  readonly id: string;
  readonly d: string;
  readonly tileIndices: readonly number[];
  readonly steps: readonly SegDetail[];
  readonly kissPoints: readonly KissPoint[];
  readonly maxGap: number;
}

interface StateDef {
  readonly name: string;
  readonly targetMod: Partial<Record<number, number>>;
  readonly routeSteps: (r: readonly number[]) => StepInput[];
}

interface KissWave {
  readonly el: SVGCircleElement;
  readonly start: number;
  readonly dur: number;
  readonly maxR: number;
}

interface StreamNodes {
  readonly id: string;
  readonly pathEl: SVGPathElement;
  readonly grp: SVGGElement;
  readonly segs: SVGPathElement[];
  readonly head: SVGCircleElement;
  spec: RouteSpec | null;
  totalLen: number;
  kissSamples: KissSample[];
  duration: number;
  currentU: number;
  currentPoint: { x: number; y: number } | null;
  done: boolean;
}

export interface ConduitDebug {
  variant: 'C2';
  phase: string;
  cycleIdx: number;
  subMode: string;
  desktopMode: boolean;
  rotations: number[];
  activePaths: Array<{
    id: string;
    streamId: string;
    tileIndices: readonly number[];
    steps: readonly SegDetail[];
    pointCount: number;
    length: number;
    maxGap: number;
    currentU: number;
    currentPoint: { x: number; y: number } | null;
    d: string;
  }>;
  maxTrackDeviationPx: number;
}

export interface ConduitEngine {
  start: () => void;
  stop: () => void;
  tick: (now: number) => void;
  getDebug: () => ConduitDebug;
}

const normSteps = (deg: number) => ((Math.round(deg / 90) % 4) + 4) % 4;
const fmt = (n: number) => Number(n.toFixed(3));

function rotPointCW([x, y]: readonly [number, number], steps: number): [number, number] {
  let px = x;
  let py = y;
  for (let i = 0; i < steps; i++) {
    const nx = 100 - py;
    py = px;
    px = nx;
  }
  return [px, py];
}

function rotDirCW(dir: Dir, steps: number): Dir {
  return DIRS[(DIRS.indexOf(dir) + steps) % 4];
}

function tileOrigin(idx: number): [number, number] {
  return [(idx % COLS) * 100, Math.floor(idx / COLS) * 100];
}

function portWorld(idx: number, dir: Dir): [number, number] {
  const [ox, oy] = tileOrigin(idx);
  const [lx, ly] = PORT_LOCAL[dir];
  return [ox + lx, oy + ly];
}

function arcSweepFlag(x0: number, y0: number, x1: number, y1: number, cx: number, cy: number) {
  const cross = (x0 - cx) * (y1 - cy) - (y0 - cy) * (x1 - cx);
  return cross > 0 ? 1 : 0;
}

function getTileSegments(idx: number, rotDeg: number) {
  const item = M4_LAYOUT[idx];
  const steps = idx === PINCH_IDX ? 0 : normSteps(rotDeg);
  const [ox, oy] = tileOrigin(idx);
  return BASE_SEGMENTS[item.t].map((seg, segIdx) => {
    const p0 = rotDirCW(seg.ports[0], steps);
    const p1 = rotDirCW(seg.ports[1], steps);
    const center =
      seg.kind === 'arc' && seg.cx !== undefined && seg.cy !== undefined
        ? rotPointCW([seg.cx, seg.cy], steps)
        : null;
    return {
      idx,
      segIdx,
      kind: seg.kind,
      ports: [p0, p1] as const,
      cx: center ? ox + center[0] : 0,
      cy: center ? oy + center[1] : 0,
      ox,
      oy,
    };
  });
}

function segmentSvgCmd(
  seg: ReturnType<typeof getTileSegments>[number],
  entryDir: Dir,
  exitDir: Dir,
  includeMove: boolean,
): string {
  const [sx, sy] = portWorld(seg.idx, entryDir);
  const [ex, ey] = portWorld(seg.idx, exitDir);
  const lead = includeMove ? `M ${fmt(sx)} ${fmt(sy)} ` : '';

  if (seg.kind === 'line') {
    return `${lead}L ${fmt(ex)} ${fmt(ey)}`;
  }
  if (seg.kind === 'arc') {
    const sweep = arcSweepFlag(sx, sy, ex, ey, seg.cx, seg.cy);
    return `${lead}A 50 50 0 0 ${sweep} ${fmt(ex)} ${fmt(ey)}`;
  }
  /* Pinch L-tile (immutable 0°: W <-> S via r=6 elbow) */
  if (entryDir === 'W' && exitDir === 'S') {
    return `${lead}L ${fmt(seg.ox + 44)} ${fmt(seg.oy + 50)} A 6 6 0 0 1 ${fmt(seg.ox + 50)} ${fmt(seg.oy + 56)} L ${fmt(ex)} ${fmt(ey)}`;
  }
  return `${lead}L ${fmt(seg.ox + 50)} ${fmt(seg.oy + 56)} A 6 6 0 0 0 ${fmt(seg.ox + 44)} ${fmt(seg.oy + 50)} L ${fmt(ex)} ${fmt(ey)}`;
}

function buildRouteSpec(id: string, steps: readonly StepInput[]): RouteSpec | null {
  const parts: string[] = [];
  const segDetails: SegDetail[] = [];
  const kissPoints: KissPoint[] = [];
  let maxGap = 0;
  let prevEnd: readonly [number, number] | null = null;

  for (let i = 0; i < steps.length; i++) {
    const st = steps[i];
    const seg = getTileSegments(st.idx, st.rotDeg).find(
      (s) =>
        (s.ports[0] === st.entry && s.ports[1] === st.exit) ||
        (s.ports[1] === st.entry && s.ports[0] === st.exit),
    );
    if (!seg) return null;

    const [sx, sy] = portWorld(st.idx, st.entry);
    const [ex, ey] = portWorld(st.idx, st.exit);

    if (prevEnd) {
      const gap = Math.hypot(prevEnd[0] - sx, prevEnd[1] - sy);
      if (gap > maxGap) maxGap = gap;
    }

    parts.push(segmentSvgCmd(seg, st.entry, st.exit, i === 0));

    const tileType = M4_LAYOUT[st.idx].t;
    if (tileType === 'dual' || tileType === 'dual2' || st.idx === PINCH_IDX) {
      const [ox, oy] = tileOrigin(st.idx);
      kissPoints.push({ x: ox + 50, y: oy + 50, isPinch: st.idx === PINCH_IDX, stepIndex: i });
    }

    segDetails.push({
      idx: st.idx,
      entry: st.entry,
      exit: st.exit,
      start: [sx, sy],
      end: [ex, ey],
    });
    prevEnd = [ex, ey];
  }

  return {
    id,
    d: parts.join(' '),
    tileIndices: steps.map((s) => s.idx),
    steps: segDetails,
    kissPoints,
    maxGap: Number(maxGap.toFixed(4)),
  };
}

const makeStep = (idx: number, entry: Dir, exit: Dir, rotations: readonly number[]): StepInput => ({
  idx,
  entry,
  exit,
  rotDeg: rotations[idx],
});

/* C2 curated 3-state progression — strictly interior keystones [8, 15], tile 2 & pinch 9 locked at 0° */
const C2_STATE_DEFS: readonly StateDef[] = [
  {
    name: 'archival-loop',
    targetMod: {},
    routeSteps: (r) => [
      makeStep(2, 'N', 'W', r),
      makeStep(1, 'E', 'W', r),
      makeStep(0, 'E', 'S', r),
      makeStep(6, 'N', 'S', r),
      makeStep(12, 'N', 'E', r),
      makeStep(13, 'W', 'N', r),
      makeStep(7, 'S', 'E', r),
      makeStep(8, 'W', 'N', r),
      makeStep(2, 'S', 'E', r),
    ],
  },
  {
    name: 'pinch-meridian',
    targetMod: { 8: 90, 15: 90 },
    routeSteps: (r) => [
      makeStep(2, 'N', 'W', r),
      makeStep(1, 'E', 'W', r),
      makeStep(0, 'E', 'S', r),
      makeStep(6, 'N', 'S', r),
      makeStep(12, 'N', 'E', r),
      makeStep(13, 'W', 'N', r),
      makeStep(7, 'S', 'E', r),
      makeStep(8, 'W', 'S', r),
      makeStep(14, 'N', 'E', r),
      makeStep(15, 'W', 'N', r),
      makeStep(9, 'S', 'W', r),
      makeStep(8, 'E', 'N', r),
      makeStep(2, 'S', 'E', r),
    ],
  },
  {
    name: 'pinch-quartet',
    targetMod: { 15: 90 },
    routeSteps: (r) => [
      makeStep(9, 'W', 'S', r),
      makeStep(15, 'N', 'W', r),
      makeStep(14, 'E', 'N', r),
      makeStep(8, 'S', 'E', r),
    ],
  },
];

function createStreamNodes(svgRoot: SVGSVGElement, id: string): StreamNodes {
  const pathEl = document.createElementNS(SVG_NS, 'path');
  pathEl.setAttribute('id', `${id}-path`);
  pathEl.setAttribute('fill', 'none');
  pathEl.setAttribute('stroke', 'none');

  const grp = document.createElementNS(SVG_NS, 'g');
  grp.setAttribute('id', `${id}-whisper-group`);
  grp.setAttribute('opacity', '0');

  const coreGrp = document.createElementNS(SVG_NS, 'g');
  coreGrp.setAttribute('class', 'stream-core');
  const segs = WHISPER_SEG_SPECS.map((s, i) => {
    const seg = document.createElementNS(SVG_NS, 'path');
    seg.setAttribute('id', `${id}-seg-${i}`);
    seg.setAttribute('fill', 'none');
    seg.setAttribute('stroke', 'var(--lomus-cobalt)');
    seg.setAttribute('stroke-width', String(s.width));
    seg.setAttribute('stroke-linecap', 'round');
    seg.dataset.frac = String(s.len);
    seg.dataset.alpha = String(s.alpha);
    coreGrp.appendChild(seg);
    return seg;
  });
  grp.appendChild(coreGrp);

  const head = document.createElementNS(SVG_NS, 'circle');
  head.setAttribute('id', `${id}-head`);
  head.setAttribute('r', '5.6');
  head.setAttribute('fill', 'var(--lomus-cobalt)');
  head.setAttribute('stroke', 'var(--lomus-bg)');
  head.setAttribute('stroke-width', '1.6');
  head.setAttribute('opacity', '0');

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
    duration: MOTION_CONFIG.hero.conduitMinDurationMs,
    currentU: 0,
    currentPoint: null,
    done: false,
  };
}

function computeDeltaToMod(currentDeg: number, targetModDeg: number): number {
  const cur = ((Math.round(currentDeg / 90) % 2) + 2) % 2;
  const tgt = ((Math.round(targetModDeg / 90) % 2) + 2) % 2;
  return cur !== tgt ? 90 : 0;
}

export function createConduitEngine(opts: {
  svgEl: SVGSVGElement;
  getGridTiles: () => Array<SVGSVGElement | null>;
  isReduced: () => boolean;
  getScrollProgress: () => number;
  isPinned: () => boolean;
}): ConduitEngine {
  const { svgEl, getGridTiles, isReduced, getScrollProgress, isPinned } = opts;
  const cfg = MOTION_CONFIG.hero;

  let desktopMode = window.innerWidth >= MOTION_CONFIG.pins.minViewportWidth;
  let phase = 'idle'; // locking | hold | travel | rotate | reduced
  let cycleIdx = 0;
  let c2StateIdx = 0;
  let runId = 0;
  let timers: number[] = [];
  let rotations = new Array<number>(TILE_COUNT).fill(0);
  let phaseStart = 0;

  const kissLayer = document.createElementNS(SVG_NS, 'g');
  kissLayer.setAttribute('class', 'conduit-kiss-layer');
  svgEl.innerHTML = '';
  svgEl.appendChild(kissLayer);

  const streamA = createStreamNodes(svgEl, 'amb-a');
  const kissWaves: KissWave[] = [];

  function clearTimers(): void {
    timers.forEach((id) => window.clearTimeout(id));
    timers = [];
  }

  function schedule(fn: () => void, ms: number, myRun: number): void {
    const id = window.setTimeout(() => {
      if (myRun === runId) fn();
    }, ms);
    timers.push(id);
  }

  function hideStream(): void {
    streamA.grp.setAttribute('opacity', '0');
    streamA.head.setAttribute('opacity', '0');
    streamA.currentPoint = null;
  }

  function clearTransientEffects(): void {
    kissWaves.length = 0;
    kissLayer.innerHTML = '';
  }

  function applyTileRotations(indices: readonly number[], instant = false): void {
    const tileSvgs = getGridTiles();
    indices.forEach((idx) => {
      const svg = tileSvgs[idx];
      if (!svg) return;
      svg.style.transition = instant
        ? 'none'
        : `transform ${cfg.conduitRotateMs}ms var(--ease-settle)`;
      svg.style.transform = `rotate(${rotations[idx]}deg)`;
    });
  }

  function emitKiss(x: number, y: number, now: number, isPinch = false): void {
    const c = document.createElementNS(SVG_NS, 'circle');
    c.setAttribute('cx', String(fmt(x)));
    c.setAttribute('cy', String(fmt(y)));
    c.setAttribute('r', '5.5');
    c.setAttribute('fill', 'none');
    c.setAttribute('stroke', 'var(--lomus-cobalt)');
    c.setAttribute('stroke-width', isPinch ? '1.8' : '1.4');
    c.setAttribute('opacity', '0.75');
    kissLayer.appendChild(c);
    kissWaves.push({ el: c, start: now, dur: isPinch ? 640 : 540, maxR: isPinch ? 22 : 17 });
  }

  function emitLandedNodeRing(idx: number, now: number): void {
    const [ox, oy] = tileOrigin(idx);
    emitKiss(ox + 50, oy + 50, now, false);
  }

  function loadStreamSpec(spec: RouteSpec | null): void {
    if (!spec) {
      streamA.spec = null;
      streamA.totalLen = 0;
      hideStream();
      return;
    }
    streamA.spec = spec;
    streamA.pathEl.setAttribute('d', spec.d);
    streamA.segs.forEach((el) => el.setAttribute('d', spec.d));
    streamA.totalLen = streamA.pathEl.getTotalLength();
    streamA.duration = Math.max(
      cfg.conduitMinDurationMs,
      (streamA.totalLen / cfg.conduitSpeedUnitsPerSec) * 1000,
    );
    streamA.currentU = 0;
    streamA.done = false;
    streamA.currentPoint = null;

    const samples = 200;
    streamA.kissSamples = spec.kissPoints.map((kp) => {
      let bestU = 0;
      let bestD = Infinity;
      for (let i = 0; i <= samples; i++) {
        const u = i / samples;
        const pt = streamA.pathEl.getPointAtLength(u * streamA.totalLen);
        const d = Math.hypot(pt.x - kp.x, pt.y - kp.y);
        if (d < bestD) {
          bestD = d;
          bestU = u;
        }
      }
      return { ...kp, u: bestU, fired: false };
    });
  }

  function beginTravelPhase(myRun: number): void {
    if (isReduced() || myRun !== runId) return;
    desktopMode = window.innerWidth >= MOTION_CONFIG.pins.minViewportWidth;
    phaseStart = performance.now();
    phase = 'travel';
    const def = C2_STATE_DEFS[c2StateIdx];
    loadStreamSpec(buildRouteSpec(def.name, def.routeSteps(rotations)));
  }

  function beginHoldThenRotate(myRun: number): void {
    if (isReduced() || myRun !== runId) return;
    phase = 'hold';
    hideStream();

    schedule(
      () => {
        if (isReduced() || myRun !== runId) return;
        phase = 'rotate';
        desktopMode = window.innerWidth >= MOTION_CONFIG.pins.minViewportWidth;
        const moved: number[] = [];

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

        /* Post-settle landed junction rings only (+500ms, zero mid-turn flash paths) */
        schedule(
          () => {
            const landedNow = performance.now();
            moved.forEach((idx) => emitLandedNodeRing(idx, landedNow));
          },
          cfg.conduitRotateMs + 20,
          myRun,
        );

        cycleIdx += 1;
        schedule(
          () => beginTravelPhase(myRun),
          cfg.conduitRotateMs + cfg.conduitPostRotateBufferMs,
          myRun,
        );
      },
      cfg.conduitHoldMs,
      myRun,
    );
  }

  function start(): void {
    runId += 1;
    const myRun = runId;
    clearTimers();
    clearTransientEffects();
    hideStream();

    cycleIdx = 0;
    c2StateIdx = 0;
    rotations = new Array<number>(TILE_COUNT).fill(0);

    if (isReduced()) {
      applyTileRotations(
        Array.from({ length: TILE_COUNT }, (_, i) => i),
        true,
      );
      phase = 'reduced';
      return;
    }

    /* Locked 01A initial 90° lock-in entrance */
    phase = 'locking';
    const tileSvgs = getGridTiles();
    tileSvgs.forEach((svg, idx) => {
      if (!svg) return;
      svg.style.transition = 'none';
      svg.style.transform = `rotate(${((idx * 90) % 270) + 90}deg)`;
    });
    void svgEl.getBoundingClientRect();

    tileSvgs.forEach((svg, idx) => {
      if (!svg) return;
      schedule(
        () => {
          svg.style.transition = `transform ${cfg.conduitLockDurationMs}ms var(--ease-settle)`;
          svg.style.transform = 'rotate(0deg)';
        },
        30 + idx * cfg.conduitLockStaggerMs,
        myRun,
      );
    });

    const lockEndMs =
      30 + (TILE_COUNT - 1) * cfg.conduitLockStaggerMs + cfg.conduitLockDurationMs + 180;
    schedule(() => beginTravelPhase(myRun), lockEndMs, myRun);
  }

  function stop(): void {
    runId += 1;
    clearTimers();
    clearTransientEffects();
    hideStream();
  }

  function updateStreamFrame(now: number, scrollFade: number): boolean {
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
    streamA.grp.setAttribute('opacity', env.toFixed(3));

    for (let i = 0; i < streamA.segs.length; i++) {
      const seg = streamA.segs[i];
      const dashLen = Number(seg.dataset.frac) * streamA.totalLen;
      seg.setAttribute('stroke-dasharray', `${dashLen.toFixed(1)} ${streamA.totalLen.toFixed(1)}`);
      seg.setAttribute('stroke-dashoffset', (dashLen - headDist).toFixed(1));
      seg.setAttribute('opacity', Number(seg.dataset.alpha).toFixed(2));
    }

    const pt = streamA.pathEl.getPointAtLength(headDist);
    streamA.currentPoint = { x: Number(pt.x.toFixed(2)), y: Number(pt.y.toFixed(2)) };
    streamA.head.setAttribute('cx', pt.x.toFixed(2));
    streamA.head.setAttribute('cy', pt.y.toFixed(2));
    streamA.head.setAttribute('opacity', (env * 0.98).toFixed(3));

    streamA.kissSamples.forEach((ks) => {
      if (!ks.fired && u >= ks.u) {
        ks.fired = true;
        emitKiss(ks.x, ks.y, now, ks.isPinch);
      }
    });

    return false;
  }

  function tick(now: number): void {
    if (isReduced()) return;
    const scrollFade = isPinned()
      ? Math.max(0, Math.min(1, 1 - getScrollProgress() / cfg.idleFadeEnd))
      : 1;

    if (scrollFade <= 0.01) {
      hideStream();
    } else if (phase === 'travel' && updateStreamFrame(now, scrollFade)) {
      beginHoldThenRotate(runId);
    }

    for (let i = kissWaves.length - 1; i >= 0; i--) {
      const kw = kissWaves[i];
      const p = (now - kw.start) / kw.dur;
      if (p >= 1 || scrollFade <= 0.01) {
        kw.el.remove();
        kissWaves.splice(i, 1);
      } else {
        const e = 1 - Math.pow(1 - p, 3);
        kw.el.setAttribute('r', (5.5 + e * (kw.maxR - 5.5)).toFixed(1));
        kw.el.setAttribute('opacity', ((1 - p) * 0.72 * scrollFade).toFixed(3));
      }
    }
  }

  function getDebug(): ConduitDebug {
    const activePaths: ConduitDebug['activePaths'] = [];
    let maxTrackDeviationPx = 0;

    if (streamA.spec && streamA.totalLen) {
      if (streamA.currentPoint) {
        const expected = streamA.pathEl.getPointAtLength(streamA.currentU * streamA.totalLen);
        const dev = Math.hypot(
          expected.x - streamA.currentPoint.x,
          expected.y - streamA.currentPoint.y,
        );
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
        d: streamA.spec.d,
      });
    }

    return {
      variant: 'C2',
      phase,
      cycleIdx,
      subMode: C2_STATE_DEFS[c2StateIdx].name,
      desktopMode,
      rotations: rotations.slice(),
      activePaths,
      maxTrackDeviationPx: Number(maxTrackDeviationPx.toFixed(4)),
    };
  }

  return { start, stop, tick, getDebug };
}
