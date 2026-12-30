/**
 * 03C-1 · Braided Conduit Spine + A2 3-Socket Manifold Dock (Band 7 Cobalt 2/2).
 * Port of 83665d4:prototypes/runout-final-162/spine.js — ZERO internal rAF loop.
 * Driven strictly via `tick(now, scrollState)` from motion.ts's single gsap.ticker,
 * consuming Lenis's smoothed scroll/velocity directly (NO redundant 0.10 lerp / NO double-damping).
 */

import type { MotionScrollState } from './motion';

const SVG_NS = 'http://www.w3.org/2000/svg';
const VB_W = 220;
const LANE_X = [58, 110, 162] as const;
const CYCLE_H = 300;
const EXIT_MAP = { lnx: 'win', win: 'lnx', and: 'and' } as const;

type LaneId = 'lnx' | 'win' | 'and';

const PAL = {
  casing: '#0755b5',
  strand: '#f4f2e8',
  guide: 'rgba(244,242,232,0.22)',
  nodeOffStroke: 'rgba(244,242,232,0.72)',
  nodeOffDot: 'rgba(244,242,232,0.85)',
} as const;

interface SpineNode {
  x: number;
  y: number;
  thresh: number;
}

interface KissRing {
  idx: number;
  start: number;
  dur: number;
}

function el(tag: string, attrs: Record<string, string | number> = {}): SVGElement {
  const node = document.createElementNS(SVG_NS, tag);
  for (const [k, v] of Object.entries(attrs)) node.setAttribute(k, String(v));
  return node;
}

function cycleSegment(kind: LaneId, y0: number, ch: number): string {
  const s = ch / CYCLE_H;
  const f = (dy: number) => (y0 + dy * s).toFixed(1);
  if (kind === 'lnx') {
    return `V ${f(42)} C 58 ${f(76)}, 110 ${f(76)}, 110 ${f(110)} V ${f(142)} C 110 ${f(176)}, 162 ${f(176)}, 162 ${f(210)} V ${f(242)} C 162 ${f(272)}, 110 ${f(272)}, 110 ${f(CYCLE_H)}`;
  }
  if (kind === 'win') {
    return `V ${f(42)} C 110 ${f(76)}, 162 ${f(76)}, 162 ${f(110)} V ${f(142)} C 162 ${f(176)}, 58 ${f(176)}, 58 ${f(210)} V ${f(242)} C 58 ${f(272)}, 58 ${f(272)}, 58 ${f(CYCLE_H)}`;
  }
  return `V ${f(42)} C 162 ${f(76)}, 58 ${f(76)}, 58 ${f(110)} V ${f(142)} C 58 ${f(176)}, 110 ${f(176)}, 110 ${f(210)} V ${f(242)} C 110 ${f(272)}, 162 ${f(272)}, 162 ${f(CYCLE_H)}`;
}

function buildTiledPaths(cycleCount: number, topLead: number, endY: number, cycleH: number) {
  const track: Record<LaneId, LaneId> = { lnx: 'lnx', win: 'win', and: 'and' };
  const d: Record<LaneId, string> = {
    lnx: `M ${LANE_X[0]} -6 V ${topLead}`,
    win: `M ${LANE_X[1]} -6 V ${topLead}`,
    and: `M ${LANE_X[2]} -6 V ${topLead}`,
  };
  const nodes: SpineNode[] = [];
  const s = cycleH / CYCLE_H;
  for (let c = 0; c < cycleCount; c++) {
    const y0 = topLead + c * cycleH;
    for (const lane of ['lnx', 'win', 'and'] as const) {
      d[lane] += ' ' + cycleSegment(track[lane], y0, cycleH);
      track[lane] = EXIT_MAP[track[lane]];
    }
    const base = y0 / Math.max(1, endY);
    const span = cycleH / Math.max(1, endY);
    nodes.push(
      { x: 110, y: +(y0 + 76 * s).toFixed(1), thresh: Math.min(0.92, base + span * 0.28) },
      { x: 110, y: +(y0 + 176 * s).toFixed(1), thresh: Math.min(0.94, base + span * 0.56) },
      { x: 136, y: +(y0 + 271 * s).toFixed(1), thresh: Math.min(0.96, base + span * 0.84) },
    );
  }
  d.lnx += ` V ${endY}`;
  d.win += ` V ${endY}`;
  d.and += ` V ${endY}`;
  return { d, nodes };
}

export interface SpineConduitController {
  rebuild: () => void;
  updateConnectors: () => void;
  tick: (now: number, state: MotionScrollState) => void;
  destroy: () => void;
}

export function createSpineConduit(isReduced: () => boolean): SpineConduitController | null {
  const hostEl = document.getElementById('spineHost');
  const rootEl = document.getElementById('patchbayRoot');
  const spineCol = document.getElementById('spineCol');
  const linesSvg = document.getElementById('pbDatumLines');
  const tapsSvg = document.getElementById('pbDatumTaps');
  if (!hostEl) return null;

  const uid = `sp-${Math.random().toString(36).slice(2, 7)}`;
  let maskPaths: Record<LaneId, SVGElement> | null = null;
  let casings: Record<LaneId, SVGElement> | null = null;
  let refPaths: Record<LaneId, SVGPathElement> | null = null;
  let packets: Record<LaneId, SVGElement[]> | null = null;
  let beads: Record<LaneId, SVGElement> | null = null;
  let nodeEls: Array<{ outer: SVGElement; inner: SVGElement }> = [];
  let wakeEls: SVGElement[] = [];
  let capEls: Array<{ outer: SVGElement; inner: SVGElement }> = [];
  let nodes: SpineNode[] = [];
  let nodeLit: boolean[] = [];
  let kissRings: KissRing[] = [];
  let pathLengths: Record<LaneId, number> = { lnx: 300, win: 300, and: 300 };
  let isMobileState = false;
  let isTabletState = false;
  let cachedFootRatio = 1;
  let lastPDraw = -1;
  let destroyed = false;

  function updateConnectors(): void {
    if (!rootEl || !spineCol || !linesSvg || !tapsSvg) return;
    const rootRect = rootEl.getBoundingClientRect();
    const spineRect = spineCol.getBoundingClientRect();
    if (rootRect.width < 1 || spineRect.width < 1) return;

    const seamTick = document.getElementById('ftSeamTick');
    if (seamTick) seamTick.style.left = `${Math.floor(spineRect.width * 0.5)}px`;
    const gutter = document.getElementById('ftSeamGutter');
    if (gutter) {
      const sw = spineRect.width;
      const s0 = gutter.querySelector<HTMLElement>('[data-socket-idx="0"]');
      const s2 = gutter.querySelector<HTMLElement>('[data-socket-idx="2"]');
      if (s0) s0.style.left = `${Math.floor((LANE_X[0] / VB_W) * sw)}px`;
      if (s2) s2.style.left = `${Math.floor((LANE_X[2] / VB_W) * sw)}px`;
    }

    const spineRight = +(spineRect.right - rootRect.left).toFixed(1);
    const tickLen = window.innerWidth < 640 ? 6 : 10;
    const rail = document.getElementById('pbKeystoneRail');
    linesSvg.setAttribute(
      'viewBox',
      `0 0 ${Math.round(rootRect.width)} ${Math.round(rootRect.height)}`,
    );
    tapsSvg.setAttribute(
      'viewBox',
      `0 0 ${Math.round(rootRect.width)} ${Math.round(rootRect.height)}`,
    );
    linesSvg.innerHTML = '';
    tapsSvg.innerHTML = '';
    if (rail) {
      const rr = rail.getBoundingClientRect();
      const y = Math.floor(rr.top - rootRect.top) + 0.5;
      linesSvg.appendChild(
        el('line', {
          x1: spineRight,
          y1: y,
          x2: +(spineRight + tickLen).toFixed(1),
          y2: y,
          stroke: 'rgba(244,242,232,0.58)',
          'stroke-width': 1,
          'shape-rendering': 'crispEdges',
        }),
      );
      tapsSvg.appendChild(
        el('rect', {
          x: spineRight,
          y: +(y - 1.5).toFixed(1),
          width: 3,
          height: 3,
          fill: '#f4f2e8',
        }),
      );
    }

    const vh = window.innerHeight || 900;
    const maxScroll = Math.max(1, document.documentElement.scrollHeight - vh);
    const docFoot = Math.max(
      1,
      window.scrollY + hostEl!.getBoundingClientRect().bottom - vh * 0.72,
    );
    cachedFootRatio = Math.min(1, docFoot / maxScroll);
  }

  function rebuild(): void {
    if (destroyed) return;
    const rect = hostEl!.getBoundingClientRect();
    const w = Math.max(40, rect.width || 280);
    const h = Math.max(120, rect.height || 640);
    const vw = window.innerWidth || 1440;
    const isMobile = vw < 640;
    const isTablet = vw >= 640 && vw < 1024;
    isMobileState = isMobile;
    isTabletState = isTablet;

    const vbH = Math.max(300, Number(((h / w) * VB_W).toFixed(2)));
    const pxToVb = VB_W / w;
    const reservePx = isMobile ? 22 : isTablet ? 28 : 32;
    const termReserveVb = reservePx * pxToVb;
    const clearAboveVb = (isMobile ? 7 : 10) * pxToVb;
    const ringR = isMobile ? 11.5 : isTablet ? 7.8 : 7.2;
    const capY = Math.max(30, vbH - clearAboveVb - ringR);
    const endY = capY - ringR;
    const usableH = Math.max(CYCLE_H, vbH - termReserveVb - 12);
    const cycleCount = isMobile ? 1 : Math.min(Math.max(1, Math.floor(usableH / CYCLE_H)), 14);
    const effCycleH = isMobile
      ? Math.max(CYCLE_H, Math.round(Math.min(usableH * 0.88, usableH - 40)))
      : CYCLE_H;
    const topLead = Math.max(0, Math.round((vbH - termReserveVb - cycleCount * effCycleH) / 2));

    const built = buildTiledPaths(cycleCount, topLead, endY, effCycleH);
    nodes = built.nodes;
    nodeLit = nodes.map(() => false);
    kissRings = [];

    const svg = el('svg', {
      viewBox: `0 0 ${VB_W} ${vbH}`,
      preserveAspectRatio: 'xMidYMid slice',
      'aria-hidden': 'true',
      'data-spine-mode': 'terminate',
    });
    const defs = el('defs');
    svg.appendChild(defs);
    const g = el('g');

    const guideW = isMobile ? 2.4 : isTablet ? 1.05 : 1.0;
    for (const lane of ['lnx', 'win', 'and'] as const) {
      g.appendChild(
        el('path', {
          d: built.d[lane],
          fill: 'none',
          stroke: PAL.guide,
          'stroke-width': guideW,
          'stroke-dasharray': '3 5',
        }),
      );
    }

    const scale = isMobile ? 1.85 : isTablet ? 1.04 : 1;
    const styles: Record<LaneId, { w: number; dash: string; cap: string }> = {
      lnx: { w: +(3.8 * scale).toFixed(2), dash: '', cap: 'butt' },
      win: { w: +(2.6 * scale).toFixed(2), dash: isMobile ? '14 6' : '10 4', cap: 'butt' },
      and: { w: +(2.0 * scale).toFixed(2), dash: isMobile ? '2.8 6.8' : '2 4.5', cap: 'round' },
    };

    maskPaths = {} as Record<LaneId, SVGElement>;
    casings = {} as Record<LaneId, SVGElement>;
    refPaths = {} as Record<LaneId, SVGPathElement>;
    for (const lane of ['and', 'win', 'lnx'] as const) {
      const st = styles[lane];
      const maskId = `${uid}-m-${lane}`;
      const mask = el('mask', {
        id: maskId,
        maskUnits: 'userSpaceOnUse',
        x: -40,
        y: -20,
        width: VB_W + 80,
        height: vbH + 40,
      });
      const mp = el('path', {
        d: built.d[lane],
        fill: 'none',
        stroke: '#ffffff',
        'stroke-width': st.w + 10,
        pathLength: 100,
        'stroke-dasharray': 100,
        'stroke-dashoffset': 0,
      });
      mask.appendChild(mp);
      defs.appendChild(mask);

      const casing = el('path', {
        d: built.d[lane],
        fill: 'none',
        stroke: PAL.casing,
        'stroke-width': st.w + (isMobile ? 4.8 : isTablet ? 2.6 : 3.4),
        pathLength: 100,
        'stroke-dasharray': 100,
        'stroke-dashoffset': 0,
      });
      const drawAttrs: Record<string, string | number> = {
        d: built.d[lane],
        fill: 'none',
        stroke: PAL.strand,
        'stroke-width': st.w,
        'stroke-linecap': st.cap,
        mask: `url(#${maskId})`,
      };
      if (st.dash) drawAttrs['stroke-dasharray'] = st.dash;
      const draw = el('path', drawAttrs) as SVGPathElement;

      maskPaths[lane] = mp;
      casings[lane] = casing;
      refPaths[lane] = draw;
      g.append(casing, draw);
    }

    packets = {} as Record<LaneId, SVGElement[]>;
    beads = {} as Record<LaneId, SVGElement>;
    for (const lane of ['lnx', 'win', 'and'] as const) {
      const segs = Array.from({ length: 4 }, () => {
        const p = el('path', {
          d: built.d[lane],
          fill: 'none',
          stroke: PAL.strand,
          'stroke-linecap': 'round',
          opacity: 0,
        });
        g.appendChild(p);
        return p;
      });
      const bead = el('circle', {
        r: isMobile ? 5.2 : isTablet ? 4.0 : 3.4,
        fill: PAL.strand,
        stroke: PAL.casing,
        'stroke-width': isMobile ? 1.8 : 1.1,
        opacity: 0,
      });
      packets[lane] = segs;
      beads[lane] = bead;
      g.appendChild(bead);
    }

    const nodeR = isMobile ? 11.5 : isTablet ? 8.2 : 8.5;
    const nodeInnerR = isMobile ? 4.2 : isTablet ? 2.8 : 3;
    nodeEls = [];
    wakeEls = [];
    for (const n of nodes) {
      const wake = el('circle', {
        cx: n.x,
        cy: n.y,
        r: nodeR,
        fill: 'none',
        stroke: PAL.strand,
        'stroke-width': 1,
        'vector-effect': 'non-scaling-stroke',
        opacity: 0,
      });
      const outer = el('circle', {
        cx: n.x,
        cy: n.y,
        r: nodeR,
        fill: PAL.casing,
        stroke: PAL.nodeOffStroke,
        'stroke-width': isMobile ? 1.6 : 1.2,
        'vector-effect': 'non-scaling-stroke',
      });
      const inner = el('circle', { cx: n.x, cy: n.y, r: nodeInnerR, fill: PAL.nodeOffDot });
      g.append(wake, outer, inner);
      wakeEls.push(wake);
      nodeEls.push({ outer, inner });
    }
    svg.appendChild(g);

    const tg = el('g', { 'data-spine-terminus': '1' });
    tg.appendChild(
      el('rect', { x: 0, y: capY, width: VB_W, height: Math.max(0, vbH - capY), fill: PAL.casing }),
    );
    const barStub = isMobile ? 10 : 14;
    tg.appendChild(
      el('line', {
        x1: LANE_X[0] - barStub,
        y1: capY,
        x2: LANE_X[2] + barStub,
        y2: capY,
        stroke: PAL.nodeOffStroke,
        'stroke-width': isMobile ? 1.4 : 1.1,
        'vector-effect': 'non-scaling-stroke',
      }),
    );
    capEls = LANE_X.map((x) => {
      const outer = el('circle', {
        cx: x,
        cy: capY,
        r: ringR,
        fill: PAL.casing,
        stroke: PAL.nodeOffStroke,
        'stroke-width': isMobile ? 1.5 : 1.25,
        'vector-effect': 'non-scaling-stroke',
      });
      const inner = el('circle', {
        cx: x,
        cy: capY,
        r: isMobile ? 4.0 : isTablet ? 2.6 : 2.5,
        fill: PAL.nodeOffDot,
      });
      tg.append(outer, inner);
      return { outer, inner };
    });
    svg.appendChild(tg);

    hostEl!.innerHTML = '';
    hostEl!.appendChild(svg);
    hostEl!.dataset.spineCycles = String(cycleCount);
    hostEl!.dataset.spineMode = 'terminate';

    for (const lane of ['lnx', 'win', 'and'] as const) {
      try {
        pathLengths[lane] = refPaths[lane].getTotalLength() || 300;
      } catch {
        pathLengths[lane] = 300;
      }
    }
    lastPDraw = -1;
    updateConnectors();
  }

  function tick(now: number, state: MotionScrollState): void {
    if (destroyed || !maskPaths || !casings || !refPaths || !packets || !beads) return;
    const reduced = isReduced();
    // Direct feed from Lenis scroll/velocity (no redundant 0.10 lerp / zero double-damping)
    const normFrac = Math.min(1, Math.max(0, state.progress / Math.max(0.01, cachedFootRatio)));
    const pDraw = reduced
      ? 1
      : state.scroll >= state.maxScroll - 4
        ? 1
        : Math.min(1, 0.22 + normFrac * 0.78);

    if (Math.abs(pDraw - lastPDraw) > 0.0005) {
      lastPDraw = pDraw;
      const dash = (100 - pDraw * 100).toFixed(2);
      for (const lane of ['lnx', 'win', 'and'] as const) {
        maskPaths[lane].setAttribute('stroke-dashoffset', dash);
        casings[lane].setAttribute('stroke-dashoffset', dash);
      }
      for (let i = 0; i < nodes.length; i++) {
        const lit = pDraw >= nodes[i].thresh;
        nodeEls[i].outer.setAttribute('fill', lit ? PAL.strand : PAL.casing);
        nodeEls[i].outer.setAttribute('stroke', lit ? PAL.strand : PAL.nodeOffStroke);
        nodeEls[i].inner.setAttribute('fill', lit ? PAL.casing : PAL.nodeOffDot);
      }
      const capLit = pDraw >= 0.96;
      for (const c of capEls) {
        c.outer.setAttribute('fill', capLit ? PAL.strand : PAL.casing);
        c.outer.setAttribute('stroke', capLit ? PAL.strand : PAL.nodeOffStroke);
        c.inner.setAttribute('fill', capLit ? PAL.casing : PAL.nodeOffDot);
      }
      hostEl!.dataset.spineProgress = pDraw.toFixed(3);
    }

    const tSec = now / 1000;
    const speedBoost = 1 + Math.min(2.4, Math.abs(state.velocity) * 0.16);
    const laneDefs: Array<{ id: LaneId; speed: number; phase: number; baseLen: number }> = [
      { id: 'lnx', speed: 0.25, phase: 0.0, baseLen: 0.14 },
      { id: 'win', speed: 0.19, phase: 0.34, baseLen: 0.12 },
      { id: 'and', speed: 0.15, phase: 0.68, baseLen: 0.1 },
    ];
    const segSpecs = [
      { f: 1.0, w: 3.0, a: 0.22 },
      { f: 0.68, w: 4.0, a: 0.45 },
      { f: 0.4, w: 4.8, a: 0.72 },
      { f: 0.18, w: 5.5, a: 0.96 },
    ];
    for (const ld of laneDefs) {
      const total = pathLengths[ld.id];
      const drawnLen = pDraw * total;
      const segs = packets[ld.id];
      const bead = beads[ld.id];
      if (pDraw < 0.04 || reduced) {
        segs.forEach((s) => s.setAttribute('opacity', '0'));
        bead.setAttribute('opacity', '0');
        continue;
      }
      const headPos = Math.min(drawnLen, ((ld.phase + tSec * ld.speed) % 1) * drawnLen);
      const tailScale = Math.min(2.2, 1 + (speedBoost - 1) * 0.5);
      const fade = Math.min(1, headPos / 22) * Math.min(1, (drawnLen - headPos) / 14 + 0.18);
      for (let si = 0; si < 4; si++) {
        const s = segSpecs[si];
        const len = Math.min(headPos, total * ld.baseLen * tailScale * s.f);
        segs[si].setAttribute('stroke-width', String(s.w));
        segs[si].setAttribute('stroke-dasharray', `${len.toFixed(1)} ${total.toFixed(1)}`);
        segs[si].setAttribute('stroke-dashoffset', (len - headPos).toFixed(1));
        segs[si].setAttribute('opacity', (s.a * fade).toFixed(2));
      }
      try {
        const pt = refPaths[ld.id].getPointAtLength(headPos);
        bead.setAttribute('cx', pt.x.toFixed(1));
        bead.setAttribute('cy', pt.y.toFixed(1));
        bead.setAttribute('opacity', Math.min(1, fade + 0.12).toFixed(2));
      } catch {
        bead.setAttribute('opacity', '0');
      }
    }

    if (!reduced) {
      for (let i = 0; i < nodes.length; i++) {
        const lit = pDraw >= nodes[i].thresh;
        if (lit !== nodeLit[i]) {
          nodeLit[i] = lit;
          if (lit) kissRings.push({ idx: i, start: now, dur: 540 });
        }
      }
      for (let k = kissRings.length - 1; k >= 0; k--) {
        const kr = kissRings[k];
        const p = Math.max(0, (now - kr.start) / kr.dur);
        if (p >= 1) {
          wakeEls[kr.idx]?.setAttribute('opacity', '0');
          kissRings.splice(k, 1);
        } else {
          const e = 1 - Math.pow(1 - p, 3);
          const baseR = isMobileState ? 11.5 : isTabletState ? 8.2 : 8.5;
          const maxExpand = isMobileState ? 7.5 : isTabletState ? 9.5 : 15;
          wakeEls[kr.idx]?.setAttribute('r', (baseR + e * maxExpand).toFixed(1));
          wakeEls[kr.idx]?.setAttribute('opacity', ((1 - p) * 0.92).toFixed(3));
        }
      }
    } else {
      wakeEls.forEach((w) => w.setAttribute('opacity', '0'));
    }
  }

  let roTimer = 0;
  const ro = new ResizeObserver(() => {
    window.clearTimeout(roTimer);
    roTimer = window.setTimeout(rebuild, 60);
  });
  ro.observe(hostEl);
  rebuild();

  return {
    rebuild,
    updateConnectors,
    tick,
    destroy() {
      destroyed = true;
      window.clearTimeout(roTimer);
      ro.disconnect();
    },
  };
}
