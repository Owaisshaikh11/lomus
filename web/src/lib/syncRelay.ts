/**
 * Band 3 · Archival Hi-Fi Relay Schematic (`#sync`) — Lazy 2D <canvas> island #1.
 * Dynamically imported below the fold; DPR <= 2; IntersectionObserver-paused (0% CPU offscreen).
 * Renders tangent-rounded routing buses, mechanical switch arms, tapered cobalt signal packets
 * (same DNA as Hero C2 whisper segments), and junction kiss rings.
 */

export type SyncMode = 'auto' | 'local-only' | 'cloud-only';

interface Pt {
  x: number;
  y: number;
}

interface PacketSpec {
  pts: Pt[];
  color: string;
  alpha: number;
  u: number;
  stepIdx: number;
}

interface KissRing {
  x: number;
  y: number;
  start: number;
  dur: number;
}

interface Palette {
  bg: string;
  ink: string;
  muted: string;
  cobalt: string;
  border: string;
  guide: string;
}

const clamp01 = (v: number) => (v < 0 ? 0 : v > 1 ? 1 : v);

function readPalette(): Palette {
  const dark = document.documentElement.dataset.theme === 'dark';
  return dark
    ? {
        bg: '#121722',
        ink: '#f4f2e8',
        muted: '#98a3b3',
        cobalt: '#559bff',
        border: 'rgba(244, 242, 232, 0.36)',
        guide: 'rgba(244, 242, 232, 0.10)',
      }
    : {
        bg: '#faf8f1',
        ink: '#11151b',
        muted: '#505863',
        cobalt: '#0755b5',
        border: 'rgba(17, 21, 27, 0.32)',
        guide: 'rgba(17, 21, 27, 0.08)',
      };
}

function traceRoundedPolyline(ctx: CanvasRenderingContext2D, pts: Pt[], r = 12): void {
  if (pts.length < 2) return;
  ctx.beginPath();
  ctx.moveTo(pts[0].x, pts[0].y);
  for (let i = 1; i < pts.length - 1; i++) {
    const prev = pts[i - 1];
    const curr = pts[i];
    const next = pts[i + 1];
    const d1 = Math.hypot(curr.x - prev.x, curr.y - prev.y);
    const d2 = Math.hypot(next.x - curr.x, next.y - curr.y);
    const cr = Math.min(r, d1 * 0.45, d2 * 0.45);
    ctx.arcTo(curr.x, curr.y, next.x, next.y, cr);
  }
  const last = pts[pts.length - 1];
  ctx.lineTo(last.x, last.y);
}

function samplePolyline(pts: Pt[], u: number): { x: number; y: number; len: number } {
  const segLens: number[] = [];
  let total = 0;
  for (let i = 1; i < pts.length; i++) {
    const l = Math.hypot(pts[i].x - pts[i - 1].x, pts[i].y - pts[i - 1].y);
    segLens.push(l);
    total += l;
  }
  if (total <= 0) return { x: pts[0].x, y: pts[0].y, len: 0 };
  const target = clamp01(u) * total;
  let acc = 0;
  for (let i = 0; i < segLens.length; i++) {
    if (acc + segLens[i] >= target || i === segLens.length - 1) {
      const local = segLens[i] > 0 ? (target - acc) / segLens[i] : 0;
      return {
        x: pts[i].x + (pts[i + 1].x - pts[i].x) * local,
        y: pts[i].y + (pts[i + 1].y - pts[i].y) * local,
        len: total,
      };
    }
    acc += segLens[i];
  }
  return { x: pts[pts.length - 1].x, y: pts[pts.length - 1].y, len: total };
}

function drawTaperedPacket(
  ctx: CanvasRenderingContext2D,
  pts: Pt[],
  u: number,
  pal: Palette,
  alpha: number,
): void {
  const segs = [
    { span: 0.14, w: 2.2, a: 0.24 },
    { span: 0.095, w: 3.1, a: 0.48 },
    { span: 0.055, w: 4.0, a: 0.78 },
    { span: 0.022, w: 4.8, a: 0.96 },
  ];
  ctx.save();
  ctx.lineCap = 'round';
  ctx.strokeStyle = pal.cobalt;
  for (const s of segs) {
    const u0 = Math.max(0, u - s.span);
    if (u <= u0) continue;
    ctx.globalAlpha = s.a * alpha;
    ctx.lineWidth = s.w;
    ctx.beginPath();
    const samples = 10;
    for (let k = 0; k <= samples; k++) {
      const pt = samplePolyline(pts, u0 + ((u - u0) * k) / samples);
      if (k === 0) ctx.moveTo(pt.x, pt.y);
      else ctx.lineTo(pt.x, pt.y);
    }
    ctx.stroke();
  }
  const head = samplePolyline(pts, u);
  ctx.globalAlpha = alpha;
  ctx.fillStyle = pal.cobalt;
  ctx.strokeStyle = pal.bg;
  ctx.lineWidth = 1.6;
  ctx.beginPath();
  ctx.arc(head.x, head.y, 4.4, 0, Math.PI * 2);
  ctx.fill();
  ctx.stroke();
  ctx.restore();
}

export interface SyncRelayController {
  setMode: (mode: SyncMode) => void;
  getMode: () => SyncMode;
  isLoopActive: () => boolean;
  destroy: () => void;
}

export function mountSyncRelay(opts: { isReduced: () => boolean }): SyncRelayController | null {
  const stage = document.getElementById('relayStage');
  const canvas = document.getElementById('relayCanvas') as HTMLCanvasElement | null;
  if (!stage || !canvas) return null;

  const ctx = canvas.getContext('2d');
  if (!ctx) return null;

  const lanNode = stage.querySelector<HTMLElement>('[data-relay-node="lan"]');
  const cloudNode = stage.querySelector<HTMLElement>('[data-relay-node="cloud"]');
  const stepItems = Array.from(document.querySelectorAll<HTMLElement>('[data-relay-step]'));

  let mode: SyncMode = 'auto';
  let switchAngle = -1; // -1 = LAN, +1 = Cloud (smooth mechanical snap)
  let targetSwitchAngle = -1;
  let inView = false;
  let rafId = 0;
  let lastTs = 0;
  let phase = 0.12;
  let lastPulseStep = -1;
  let destroyed = false;
  const kissRings: KissRing[] = [];
  let pal = readPalette();

  function syncDomStates(): void {
    stage!.dataset.syncMode = mode;
    if (mode === 'auto') {
      lanNode?.setAttribute('data-branch-state', 'active');
      lanNode?.setAttribute('data-active', 'true');
      cloudNode?.setAttribute('data-branch-state', 'fallback');
      cloudNode?.setAttribute('data-active', 'true');
      targetSwitchAngle = -1;
    } else if (mode === 'local-only') {
      lanNode?.setAttribute('data-branch-state', 'active');
      lanNode?.setAttribute('data-active', 'true');
      cloudNode?.setAttribute('data-branch-state', 'bypassed');
      cloudNode?.setAttribute('data-active', 'false');
      targetSwitchAngle = -1;
    } else {
      lanNode?.setAttribute('data-branch-state', 'bypassed');
      lanNode?.setAttribute('data-active', 'false');
      cloudNode?.setAttribute('data-branch-state', 'active');
      cloudNode?.setAttribute('data-active', 'true');
      targetSwitchAngle = 1;
    }
    if (opts.isReduced()) switchAngle = targetSwitchAngle;
  }

  function buildGeometry(w: number, h: number) {
    const vertical = w < 960;
    if (!vertical) {
      const src = { x: w * 0.095, y: h * 0.5 };
      const hash = { x: w * 0.275, y: h * 0.5 };
      const splitX = w * 0.385;
      const lan = { x: w * 0.5375, y: h * 0.25 };
      const cloud = { x: w * 0.5375, y: h * 0.75 };
      const joinX = w * 0.69;
      const merge = { x: w * 0.77, y: h * 0.5 };
      const write = { x: w * 0.915, y: h * 0.5 };
      return {
        vertical,
        splitPt: { x: splitX, y: h * 0.5 },
        joinPt: { x: joinX, y: h * 0.5 },
        trunk: [src, hash, { x: splitX, y: h * 0.5 }],
        lanBranch: [
          { x: splitX, y: h * 0.5 },
          { x: splitX, y: lan.y },
          lan,
          { x: joinX, y: lan.y },
          { x: joinX, y: h * 0.5 },
        ],
        cloudBranch: [
          { x: splitX, y: h * 0.5 },
          { x: splitX, y: cloud.y },
          cloud,
          { x: joinX, y: cloud.y },
          { x: joinX, y: h * 0.5 },
        ],
        tail: [{ x: joinX, y: h * 0.5 }, merge, write],
        fullLan: [
          src,
          hash,
          { x: splitX, y: h * 0.5 },
          { x: splitX, y: lan.y },
          lan,
          { x: joinX, y: lan.y },
          { x: joinX, y: h * 0.5 },
          merge,
          write,
        ],
        fullCloud: [
          src,
          hash,
          { x: splitX, y: h * 0.5 },
          { x: splitX, y: cloud.y },
          cloud,
          { x: joinX, y: cloud.y },
          { x: joinX, y: h * 0.5 },
          merge,
          write,
        ],
        juncs: [hash, { x: splitX, y: h * 0.5 }, { x: joinX, y: h * 0.5 }, merge],
      };
    }
    const cx = w * 0.5;
    const src = { x: cx, y: h * 0.095 };
    const hash = { x: cx, y: h * 0.27 };
    const splitY = h * 0.365;
    const lanX = w * 0.25;
    const cloudX = w * 0.75;
    const midY = h * 0.5;
    const joinY = h * 0.635;
    const merge = { x: cx, y: h * 0.73 };
    const write = { x: cx, y: h * 0.905 };
    return {
      vertical,
      splitPt: { x: cx, y: splitY },
      joinPt: { x: cx, y: joinY },
      trunk: [src, hash, { x: cx, y: splitY }],
      lanBranch: [
        { x: cx, y: splitY },
        { x: lanX, y: splitY },
        { x: lanX, y: midY },
        { x: lanX, y: joinY },
        { x: cx, y: joinY },
      ],
      cloudBranch: [
        { x: cx, y: splitY },
        { x: cloudX, y: splitY },
        { x: cloudX, y: midY },
        { x: cloudX, y: joinY },
        { x: cx, y: joinY },
      ],
      tail: [{ x: cx, y: joinY }, merge, write],
      fullLan: [
        src,
        hash,
        { x: cx, y: splitY },
        { x: lanX, y: splitY },
        { x: lanX, y: midY },
        { x: lanX, y: joinY },
        { x: cx, y: joinY },
        merge,
        write,
      ],
      fullCloud: [
        src,
        hash,
        { x: cx, y: splitY },
        { x: cloudX, y: splitY },
        { x: cloudX, y: midY },
        { x: cloudX, y: joinY },
        { x: cx, y: joinY },
        merge,
        write,
      ],
      juncs: [hash, { x: cx, y: splitY }, { x: cx, y: joinY }, merge],
    };
  }

  function updateStepRail(u: number): void {
    const idx = opts.isReduced() ? -1 : u < 0.22 ? 0 : u < 0.58 ? 1 : u < 0.8 ? 2 : 3;
    if (idx === lastPulseStep) return;
    lastPulseStep = idx;
    stepItems.forEach((el, i) =>
      el.classList.toggle('is-lit', i === idx || (opts.isReduced() && i === 0)),
    );
  }

  function render(now: number): void {
    const r = canvas!.getBoundingClientRect();
    const w = Math.max(120, Math.round(r.width));
    const h = Math.max(120, Math.round(r.height));
    const dpr = Math.min(2, window.devicePixelRatio || 1);
    if (canvas!.width !== Math.round(w * dpr) || canvas!.height !== Math.round(h * dpr)) {
      canvas!.width = Math.round(w * dpr);
      canvas!.height = Math.round(h * dpr);
    }

    ctx!.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx!.clearRect(0, 0, w, h);

    const g = buildGeometry(w, h);
    const radius = g.vertical ? 10 : 14;

    // Subtle blueprint coordinate ticks (never clutter)
    ctx!.save();
    ctx!.strokeStyle = pal.guide;
    ctx!.lineWidth = 1;
    const tickStep = g.vertical ? 44 : 56;
    for (let x = tickStep; x < w; x += tickStep) {
      ctx!.beginPath();
      ctx!.moveTo(Math.round(x) + 0.5, 0);
      ctx!.lineTo(Math.round(x) + 0.5, 8);
      ctx!.moveTo(Math.round(x) + 0.5, h - 8);
      ctx!.lineTo(Math.round(x) + 0.5, h);
      ctx!.stroke();
    }
    ctx!.restore();

    const lanActive = mode !== 'cloud-only';
    const cloudActive = mode === 'cloud-only';
    const cloudFallback = mode === 'auto';

    // Draw inactive/dashed branches first so active cobalt bus rides cleanly on top
    const drawBranch = (pts: Pt[], active: boolean, dashed: boolean) => {
      ctx!.save();
      traceRoundedPolyline(ctx!, pts, radius);
      ctx!.strokeStyle = active ? pal.cobalt : pal.border;
      ctx!.lineWidth = active ? 2 : 1.15;
      ctx!.setLineDash(dashed ? [4, 4] : []);
      ctx!.lineJoin = 'round';
      ctx!.stroke();
      ctx!.restore();
    };

    drawBranch(g.trunk, true, false);
    drawBranch(g.tail, true, false);
    if (!lanActive) drawBranch(g.lanBranch, false, true);
    if (!cloudActive) {
      if (cloudFallback) {
        ctx!.save();
        traceRoundedPolyline(ctx!, g.cloudBranch, radius);
        ctx!.strokeStyle = pal.cobalt;
        ctx!.globalAlpha = 0.55;
        ctx!.lineWidth = 1.4;
        ctx!.setLineDash([2, 4]);
        ctx!.lineCap = 'round';
        ctx!.stroke();
        ctx!.restore();
      } else {
        drawBranch(g.cloudBranch, false, true);
      }
    }
    if (lanActive) drawBranch(g.lanBranch, true, false);
    if (cloudActive) drawBranch(g.cloudBranch, true, false);

    // Calibrated hi-fi rotary relay switch with 3 tick detents at splitPt & joinPt
    const drawRelayArm = (pt: Pt, flipped: boolean) => {
      const ringR = g.vertical ? 9 : 11;
      const len = g.vertical ? 19 : 24;
      const angle = g.vertical
        ? Math.PI / 2 + switchAngle * 0.56 * (flipped ? -1 : 1)
        : switchAngle * 0.58 * (flipped ? -1 : 1);
      const ax = pt.x + Math.cos(angle) * (flipped ? -len : len);
      const ay = pt.y + Math.sin(angle) * (flipped ? -len : len);
      ctx!.save();
      // Detent ticks (-1, 0, +1)
      ctx!.strokeStyle = pal.border;
      ctx!.lineWidth = 1;
      for (const dt of [-0.58, 0, 0.58]) {
        const ta = g.vertical ? Math.PI / 2 + dt * (flipped ? -1 : 1) : dt * (flipped ? -1 : 1);
        const dir = flipped ? -1 : 1;
        ctx!.beginPath();
        ctx!.moveTo(
          pt.x + Math.cos(ta) * (ringR + 2) * dir,
          pt.y + Math.sin(ta) * (ringR + 2) * dir,
        );
        ctx!.lineTo(
          pt.x + Math.cos(ta) * (ringR + 7) * dir,
          pt.y + Math.sin(ta) * (ringR + 7) * dir,
        );
        ctx!.stroke();
      }
      ctx!.fillStyle = pal.bg;
      ctx!.strokeStyle = pal.cobalt;
      ctx!.lineWidth = 1.6;
      ctx!.beginPath();
      ctx!.arc(pt.x, pt.y, ringR, 0, Math.PI * 2);
      ctx!.fill();
      ctx!.stroke();
      ctx!.beginPath();
      ctx!.moveTo(pt.x, pt.y);
      ctx!.lineTo(ax, ay);
      ctx!.lineWidth = 2.5;
      ctx!.lineCap = 'round';
      ctx!.stroke();
      ctx!.fillStyle = pal.cobalt;
      ctx!.beginPath();
      ctx!.arc(pt.x, pt.y, 2.5, 0, Math.PI * 2);
      ctx!.fill();
      ctx!.restore();
    };
    drawRelayArm(g.splitPt, false);
    drawRelayArm(g.joinPt, true);

    // Subtle hairline datum ticks at zone edges (zero stray dots on bypassed exit corners)
    if (!opts.isReduced()) {
      const packets: PacketSpec[] = [];
      if (mode === 'auto' || mode === 'local-only') {
        packets.push({ pts: g.fullLan, color: pal.cobalt, alpha: 1, u: phase, stepIdx: 0 });
      }
      if (mode === 'cloud-only') {
        packets.push({ pts: g.fullCloud, color: pal.cobalt, alpha: 1, u: phase, stepIdx: 1 });
      }
      for (const pk of packets) {
        // Gracefully fade packet when passing through the rotary switch collar (u ~ 0.30..0.34 / 0.69..0.73)
        const nearSplit = Math.abs(pk.u - 0.31) < 0.04 ? Math.abs(pk.u - 0.31) / 0.04 : 1;
        const nearJoin = Math.abs(pk.u - 0.71) < 0.04 ? Math.abs(pk.u - 0.71) / 0.04 : 1;
        const env =
          (pk.u < 0.08 ? pk.u / 0.08 : pk.u > 0.92 ? (1 - pk.u) / 0.08 : 1) *
          Math.max(0.2, Math.min(nearSplit, nearJoin));
        drawTaperedPacket(ctx!, pk.pts, pk.u, pal, env * pk.alpha);
      }
      updateStepRail(phase);
    } else {
      updateStepRail(0);
    }

    // Expanding junction kiss rings
    for (let i = kissRings.length - 1; i >= 0; i--) {
      const kr = kissRings[i];
      const p = (now - kr.start) / kr.dur;
      if (p >= 1 || opts.isReduced()) {
        kissRings.splice(i, 1);
      } else {
        const e = 1 - Math.pow(1 - p, 3);
        ctx!.save();
        ctx!.strokeStyle = pal.cobalt;
        ctx!.lineWidth = 1.25;
        ctx!.globalAlpha = (1 - p) * 0.72;
        ctx!.beginPath();
        ctx!.arc(kr.x, kr.y, 6 + e * 18, 0, Math.PI * 2);
        ctx!.stroke();
        ctx!.restore();
      }
    }
  }

  function stopLoop(): void {
    if (rafId) {
      cancelAnimationFrame(rafId);
      rafId = 0;
    }
    lastTs = 0;
  }

  function tick(now: number): void {
    if (destroyed || !inView || opts.isReduced()) {
      stopLoop();
      render(now);
      return;
    }
    const dt = lastTs ? Math.min(0.05, Math.max(0.001, (now - lastTs) / 1000)) : 0.016;
    lastTs = now;
    const prevPhase = phase;
    phase = (phase + dt * 0.24) % 1;
    switchAngle += (targetSwitchAngle - switchAngle) * Math.min(1, dt * 12);

    // Emit subtle kiss ring when packet crosses splitPt or joinPt
    const r = canvas!.getBoundingClientRect();
    const g = buildGeometry(Math.max(120, r.width), Math.max(120, r.height));
    if (prevPhase < 0.31 && phase >= 0.31)
      kissRings.push({ x: g.splitPt.x, y: g.splitPt.y, start: now, dur: 520 });
    if (prevPhase < 0.71 && phase >= 0.71)
      kissRings.push({ x: g.joinPt.x, y: g.joinPt.y, start: now, dur: 520 });

    render(now);
    rafId = requestAnimationFrame(tick);
  }

  function syncLoop(): void {
    if (opts.isReduced() || !inView || destroyed) {
      stopLoop();
      render(performance.now());
      return;
    }
    if (!rafId) {
      lastTs = 0;
      rafId = requestAnimationFrame(tick);
    }
  }

  const io = new IntersectionObserver(
    (entries) => {
      inView = entries.some((e) => e.isIntersecting);
      syncLoop();
    },
    { threshold: 0.02 },
  );
  io.observe(stage);

  const onTheme = () => {
    pal = readPalette();
    render(performance.now());
  };
  const onMotion = () => {
    syncDomStates();
    syncLoop();
  };
  const onResize = () => render(performance.now());

  document.addEventListener('lomus:themechange', onTheme);
  document.addEventListener('lomus:motionchange', onMotion);
  window.addEventListener('resize', onResize, { passive: true });

  syncDomStates();
  render(performance.now());

  return {
    setMode(next: SyncMode) {
      if (next === mode) return;
      mode = next;
      syncDomStates();
      const r = canvas.getBoundingClientRect();
      const g = buildGeometry(Math.max(120, r.width), Math.max(120, r.height));
      if (!opts.isReduced()) {
        kissRings.push({ x: g.splitPt.x, y: g.splitPt.y, start: performance.now(), dur: 480 });
      }
      render(performance.now());
    },
    getMode: () => mode,
    isLoopActive: () => rafId !== 0,
    destroy() {
      destroyed = true;
      stopLoop();
      io.disconnect();
      document.removeEventListener('lomus:themechange', onTheme);
      document.removeEventListener('lomus:motionchange', onMotion);
      window.removeEventListener('resize', onResize);
    },
  };
}
