/**
 * Footer M1 · Pressing-Plate Sleeve Reveal — Lazy 2D <canvas> island #2.
 * Port of 83665d4:prototypes/runout-final-162/dither-runout.js + M1 reveal beats.
 * Dynamically imported below the fold; IO-gated 0% CPU offscreen; frozen static in STILL.
 * Optical stamper `INV · 4×4` appears strictly when hovering `1A Pinch-L` mask pixels.
 */

const COBALT = '#0755b5';
const CREAM = '#f4f2e8';
const CELL = 4;
const LOUPE_LABEL = 'INV · 4×4';

const BAYER_4X4 = [
  [0, 8, 2, 10],
  [12, 4, 14, 6],
  [3, 11, 1, 9],
  [15, 7, 13, 5],
] as const;

const PINCH_L_PATH_1 =
  'M 19 13 L 27 13 A 8 8 0 0 1 35 21 L 35 46 C 35 55 40 57 44.5 52 C 48 48.2 51.2 46.5 55 46.5 A 5 5 0 0 1 60 51.5 L 60 62 A 26 26 0 0 1 34 88 L 24 88 A 13 13 0 0 1 11 75 L 11 21 A 8 8 0 0 1 19 13 Z';
const PINCH_L_PATH_2 =
  'M 60 62 L 82 62 A 7 7 0 0 1 89 69 L 89 81 A 7 7 0 0 1 82 88 L 67 88 A 7 7 0 0 1 60 81 L 60 62 Z';

const ARC_START = Math.PI * 0.98;
const ARC_SPAN = Math.PI * 0.58;

const clamp01 = (v: number) => (v < 0 ? 0 : v > 1 ? 1 : v);
const smoothstep = (t: number) => {
  const x = clamp01(t);
  return x * x * (3 - 2 * x);
};
const bayerThresh = (gx: number, gy: number) => (BAYER_4X4[gy & 3][gx & 3] + 0.5) / 16;

export interface FooterM1Controller {
  updateScroll: (scrollY: number) => void;
  getMarkRect: () => {
    left: number;
    top: number;
    right: number;
    bottom: number;
    width: number;
    height: number;
  };
  getGroovesPhase: () => number;
  isLoupeVisible: () => boolean;
  isLoopActive: () => boolean;
  hoverMark: () => void;
  hoverEmpty: () => void;
  clearHover: () => void;
  destroy: () => void;
}

export function mountFooterM1(opts: { isReduced: () => boolean }): FooterM1Controller | null {
  const footer = document.getElementById('colophon');
  const canvas = document.getElementById('ftDitherCanvas') as HTMLCanvasElement | null;
  if (!footer || !canvas) return null;

  const ctx = canvas.getContext('2d');
  if (!ctx) return null;

  const hitCanvas = document.createElement('canvas');
  const hitCtx = hitCanvas.getContext('2d');
  const path1 = typeof Path2D !== 'undefined' ? new Path2D(PINCH_L_PATH_1) : null;
  const path2 = typeof Path2D !== 'undefined' ? new Path2D(PINCH_L_PATH_2) : null;

  const gutter = document.getElementById('ftSeamGutter');
  const wiper = document.getElementById('ftSeamWiper');
  const headL = document.getElementById('ftSeamHeadL');
  const headR = document.getElementById('ftSeamHeadR');
  const lip = document.getElementById('ftShutterLip');
  const stage = document.getElementById('ftStage');
  const wm = document.getElementById('ftWordmark');
  const hr = document.getElementById('ftHorizonRule');
  const db = footer.querySelector<HTMLElement>('.lm-datum-bar');
  const spineCol = document.getElementById('spineCol');

  let pointer: { x: number; y: number } | null = null;
  let hoveringMark = false;
  let footerP = 1;
  let groovesPhase = 0;
  let inView = false;
  let rafId = 0;
  let lastTs = 0;
  let destroyed = false;
  let maskData: Uint8ClampedArray | null = null;
  let gridW = 0;
  let gridH = 0;
  let maskKey = '';
  let markGeo = { ox: 0, oy: 0, size: 280 };
  let lastW = 120;
  let lastH = 120;

  function computeMarkGeometry(w: number, h: number, vw: number) {
    if (vw >= 1024) {
      const topClear = 52;
      const botLimit = h - 186;
      const maxSizeH = Math.floor((botLimit - topClear) / 0.75);
      const wmRect = wm?.getBoundingClientRect();
      const cr = canvas!.getBoundingClientRect();
      const wmRight = wmRect && wmRect.width > 1 ? wmRect.right - cr.left : w * 0.54;
      const rightEdge = w - 56;
      const maxSizeW = Math.floor((rightEdge - (wmRight + 56)) / 0.78);
      const size = Math.max(180, Math.min(388, maxSizeH, maxSizeW > 180 ? maxSizeW : maxSizeH));
      return { ox: rightEdge - size * 0.89, oy: topClear - size * 0.13, size };
    }
    if (vw >= 640) {
      const size = Math.max(
        200,
        Math.min(268, Math.floor((h - 140) / 0.75), Math.floor((w * 0.42) / 0.78)),
      );
      return { ox: w - 36 - size * 0.89, oy: 40 - size * 0.13, size };
    }
    const size = Math.max(
      170,
      Math.min(198, Math.floor((h - 148) / 0.75), Math.floor((w - 56) / 0.78)),
    );
    return { ox: w - 20 - size * 0.89, oy: 30 - size * 0.13, size };
  }

  function buildReliefMask(
    gw: number,
    gh: number,
    geo: { ox: number; oy: number; size: number },
  ): void {
    const off = document.createElement('canvas');
    off.width = gw;
    off.height = gh;
    const mctx = off.getContext('2d', { willReadFrequently: true });
    if (!mctx || !path1 || !path2) return;
    mctx.fillStyle = '#000000';
    mctx.fillRect(0, 0, gw, gh);
    mctx.save();
    mctx.translate(geo.ox / CELL, geo.oy / CELL);
    mctx.scale(geo.size / CELL / 100, geo.size / CELL / 100);
    mctx.fillStyle = '#f2f2f2';
    mctx.fill(path1);
    mctx.fillStyle = '#b4b4b4';
    mctx.fill(path2);
    mctx.strokeStyle = '#000000';
    mctx.lineWidth = 2.6;
    mctx.beginPath();
    mctx.moveTo(60, 61);
    mctx.lineTo(60, 88);
    mctx.stroke();
    mctx.strokeStyle = '#cfcfcf';
    mctx.lineWidth = 1.6;
    mctx.stroke(path1);
    mctx.restore();
    maskData = mctx.getImageData(0, 0, gw, gh).data;
  }

  function isPointOnMark(x: number | null, y: number | null): boolean {
    const { ox, oy, size } = markGeo;
    if (x == null || y == null || size <= 0 || !maskData) return false;
    if (
      x < ox + size * 0.11 - 3 ||
      x > ox + size * 0.89 + 3 ||
      y < oy + size * 0.13 - 3 ||
      y > oy + size * 0.88 + 3
    ) {
      return false;
    }
    for (const [dx, dy] of [
      [0, 0],
      [2, 0],
      [-2, 0],
      [0, 2],
      [0, -2],
    ] as const) {
      const gx = Math.floor((x + dx) / CELL);
      const gy = Math.floor((y + dy) / CELL);
      if (gx >= 0 && gx < gridW && gy >= 0 && gy < gridH && maskData[(gy * gridW + gx) * 4] > 40) {
        return true;
      }
    }
    if (hitCtx && path1 && path2) {
      const mx = ((x - ox) * 100) / size;
      const my = ((y - oy) * 100) / size;
      if (hitCtx.isPointInPath(path1, mx, my) || hitCtx.isPointInPath(path2, mx, my)) return true;
    }
    return false;
  }

  function drawGroovesAndHalo(w: number, h: number, vw: number, resolvedP: number): void {
    const isMobile = vw < 640;
    const cx = w * 0.92;
    const cy = h * 1.12;
    const minR = Math.hypot(w * 0.16, h * 0.24);
    const maxR = Math.hypot(w * 0.9, h * 1.1);
    const count = isMobile ? 5 : 7;
    const phase = opts.isReduced() ? 0 : groovesPhase;
    const a1 = opts.isReduced()
      ? ARC_START + ARC_SPAN
      : ARC_START + ARC_SPAN * (0.28 + 0.72 * smoothstep((resolvedP - 0.1) / 0.76));

    ctx!.save();
    ctx!.strokeStyle = CREAM;
    ctx!.lineWidth = 1;
    for (let i = 0; i < count; i++) {
      const r = minR + (i / Math.max(1, count - 1)) * (maxR - minR);
      ctx!.setLineDash(i % 2 === 1 ? [44, 14] : []);
      ctx!.lineDashOffset = -phase * (8.5 + i * 0.9);
      ctx!.beginPath();
      ctx!.arc(cx, cy, r, ARC_START, a1);
      ctx!.stroke();
    }
    ctx!.setLineDash([]);
    ctx!.lineDashOffset = 0;
    for (const deg of [214, 240]) {
      const rad = (deg * Math.PI) / 180;
      const ri = minR + (maxR - minR) * 0.76;
      const ro = ri + (isMobile ? 16 : 24);
      ctx!.beginPath();
      ctx!.moveTo(cx + Math.cos(rad) * ri, cy + Math.sin(rad) * ri);
      ctx!.lineTo(cx + Math.cos(rad) * ro, cy + Math.sin(rad) * ro);
      ctx!.stroke();
    }
    ctx!.restore();

    if (path1 && path2) {
      ctx!.save();
      ctx!.translate(markGeo.ox, markGeo.oy);
      ctx!.scale(markGeo.size / 100, markGeo.size / 100);
      ctx!.fillStyle = COBALT;
      ctx!.strokeStyle = COBALT;
      ctx!.lineWidth = (5.5 * 2 * 100) / Math.max(1, markGeo.size);
      ctx!.lineJoin = 'round';
      ctx!.lineCap = 'round';
      ctx!.fill(path1);
      ctx!.fill(path2);
      ctx!.stroke(path1);
      ctx!.stroke(path2);
      ctx!.restore();
    }
  }

  function render(): void {
    const rect = canvas!.getBoundingClientRect();
    const w = Math.max(120, Math.round(rect.width));
    const h = Math.max(120, Math.round(rect.height));
    const gw = Math.ceil(w / CELL);
    const gh = Math.ceil(h / CELL);
    const dpr = Math.min(2, window.devicePixelRatio || 1);
    const vw = window.innerWidth || w;

    if (canvas!.width !== Math.round(w * dpr) || canvas!.height !== Math.round(h * dpr)) {
      canvas!.width = Math.round(w * dpr);
      canvas!.height = Math.round(h * dpr);
    }
    const geo = computeMarkGeometry(w, h, vw);
    markGeo = geo;
    const nextKey = `${gw}x${gh}:${Math.round(geo.ox)}_${Math.round(geo.oy)}_${Math.round(geo.size)}`;
    if (nextKey !== maskKey || !maskData) {
      gridW = gw;
      gridH = gh;
      maskKey = nextKey;
      buildReliefMask(gw, gh, geo);
    }
    lastW = w;
    lastH = h;

    ctx!.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx!.fillStyle = COBALT;
    ctx!.fillRect(0, 0, w, h);

    const resolvedP = opts.isReduced() ? 1 : clamp01(footerP);
    drawGroovesAndHalo(w, h, vw, resolvedP);

    if (!maskData) return;
    const settled = opts.isReduced() || resolvedP >= 0.999;
    const gain = settled ? 1 : resolvedP < 0.28 ? 0 : smoothstep((resolvedP - 0.28) / 0.58);
    const showLoupe = hoveringMark && pointer != null;
    const loupeR = w < 420 ? 9 : 14;
    const lMinC = showLoupe
      ? Math.max(0, Math.min(gw - (loupeR * 2 + 1), Math.floor(pointer!.x / CELL) - loupeR))
      : -999;
    const lMinR = showLoupe
      ? Math.max(0, Math.min(gh - (loupeR * 2 + 1), Math.floor(pointer!.y / CELL) - loupeR))
      : -999;
    const lMaxC = lMinC + loupeR * 2;
    const lMaxR = lMinR + loupeR * 2;

    const cellOn = (gx: number, gy: number) => {
      const lum = maskData![(gy * gw + gx) * 4] / 255;
      return lum > 0 && lum * gain > bayerThresh(gx, gy);
    };

    ctx!.fillStyle = CREAM;
    const pxFill = CELL - 1;
    for (let gy = 0; gy < gh; gy++) {
      for (let gx = 0; gx < gw; gx++) {
        if (showLoupe && gx >= lMinC && gx <= lMaxC && gy >= lMinR && gy <= lMaxR) continue;
        if (cellOn(gx, gy)) ctx!.fillRect(gx * CELL, gy * CELL, pxFill, pxFill);
      }
    }

    if (!showLoupe) return;
    const lx = lMinC * CELL;
    const ly = lMinR * CELL;
    const lw = (loupeR * 2 + 1) * CELL;
    const lh = (loupeR * 2 + 1) * CELL;
    ctx!.fillStyle = COBALT;
    ctx!.fillRect(lx, ly, lw, lh);
    ctx!.fillStyle = CREAM;
    for (let gy = lMinR; gy <= lMaxR; gy++) {
      for (let gx = lMinC; gx <= lMaxC; gx++) {
        if (!cellOn(gx, gy)) ctx!.fillRect(gx * CELL, gy * CELL, pxFill, pxFill);
      }
    }

    const fx = lx + 0.5;
    const fy = ly + 0.5;
    const fw = lw - 1;
    const fh = lh - 1;
    const midX = Math.floor(lx + lw / 2) + 0.5;
    const midY = Math.floor(ly + lh / 2) + 0.5;
    const ext = 6;
    ctx!.strokeStyle = CREAM;
    ctx!.lineWidth = 1;
    ctx!.strokeRect(fx, fy, fw, fh);
    ctx!.beginPath();
    ctx!.moveTo(midX, fy - ext);
    ctx!.lineTo(midX, fy);
    ctx!.moveTo(midX, fy + fh);
    ctx!.lineTo(midX, fy + fh + ext);
    ctx!.moveTo(fx - ext, midY);
    ctx!.lineTo(fx, midY);
    ctx!.moveTo(fx + fw, midY);
    ctx!.lineTo(fx + fw + ext, midY);
    ctx!.moveTo(fx - ext, fy);
    ctx!.lineTo(fx, fy);
    ctx!.moveTo(fx + fw, fy);
    ctx!.lineTo(fx + fw + ext, fy);
    ctx!.moveTo(fx - ext, fy + fh);
    ctx!.lineTo(fx, fy + fh);
    ctx!.moveTo(fx + fw, fy + fh);
    ctx!.lineTo(fx + fw + ext, fy + fh);
    ctx!.stroke();

    ctx!.font = '400 9.5px "Geist Pixel", "Geist Mono", monospace';
    const tagW = Math.ceil(ctx!.measureText(LOUPE_LABEL).width) + 12;
    const tagH = 16;
    const moat = 4;
    const gap = 11;
    const hitsIn = (bx: number, by: number) => {
      let hits = 0;
      const c0 = Math.floor((bx - moat) / CELL);
      const c1 = Math.ceil((bx + tagW + moat) / CELL);
      const r0 = Math.floor((by - moat) / CELL);
      const r1 = Math.ceil((by + tagH + moat) / CELL);
      for (let r = r0; r <= r1; r++) {
        if (r < 0 || r >= gh) continue;
        for (let c = c0; c <= c1; c++) {
          if (c >= 0 && c < gw && maskData![(r * gw + c) * 4] > 40) hits++;
        }
      }
      return hits;
    };
    const cands = [
      { x: Math.max(6, Math.min(w - tagW - 6, lx)), y: ly - tagH - gap, ok: ly - tagH - gap >= 6 },
      { x: lx - tagW - gap, y: Math.max(6, Math.min(h - tagH - 6, ly)), ok: lx - tagW - gap >= 6 },
      {
        x: Math.max(6, Math.min(w - tagW - 6, lx)),
        y: ly + lh + gap,
        ok: ly + lh + gap <= h - tagH - 6,
      },
      {
        x: lx + lw + gap,
        y: Math.max(6, Math.min(h - tagH - 6, ly)),
        ok: lx + lw + gap <= w - tagW - 6,
      },
    ].filter((c) => c.ok);
    let best = cands[0] || {
      x: Math.max(6, Math.min(w - tagW - 6, lx)),
      y: Math.max(6, Math.min(h - tagH - 6, ly - tagH - gap)),
    };
    let bestHits = Infinity;
    for (const c of cands) {
      const hits = hitsIn(c.x, c.y);
      if (hits < bestHits) {
        bestHits = hits;
        best = c;
      }
    }
    const tx = Math.round(best.x);
    const ty = Math.round(best.y);
    ctx!.fillStyle = COBALT;
    ctx!.fillRect(tx - moat, ty - moat, tagW + moat * 2, tagH + moat * 2);
    ctx!.strokeStyle = CREAM;
    ctx!.strokeRect(tx + 0.5, ty + 0.5, tagW - 1, tagH - 1);
    ctx!.fillStyle = CREAM;
    ctx!.textAlign = 'left';
    ctx!.textBaseline = 'middle';
    ctx!.fillText(LOUPE_LABEL, tx + 6, ty + tagH * 0.5 + 0.5);
  }

  function applyEntrance(p: number): void {
    const reduced = opts.isReduced();
    footerP = reduced ? 1 : clamp01(p);
    const settled = reduced || footerP >= 0.999;
    const showTransient = !reduced && footerP < 0.99;
    const stageH = stage?.clientHeight || 580;
    const gutterW = gutter?.clientWidth || window.innerWidth || 1440;
    const spineAxisX = spineCol ? spineCol.getBoundingClientRect().width * 0.5 : 140;

    const b1 = smoothstep(footerP / 0.42);
    const b2 = smoothstep((footerP - 0.1) / 0.76);
    const b3 = smoothstep((footerP - 0.48) / 0.46);
    if (wiper) wiper.style.transform = settled ? 'scaleX(1)' : `scaleX(${b1.toFixed(4)})`;
    if (headL && headR) {
      if (showTransient && b1 < 0.999) {
        headL.style.opacity = '1';
        headR.style.opacity = '1';
        headL.style.transform = `translateX(${Math.max(0, Math.round(spineAxisX * (1 - b1) - 2.5))}px)`;
        headR.style.transform = `translateX(${Math.min(gutterW - 5, Math.round(spineAxisX + (gutterW - spineAxisX) * b1 - 2.5))}px)`;
      } else {
        headL.style.opacity = '0';
        headR.style.opacity = '0';
      }
    }
    if (stage)
      stage.style.clipPath = settled ? 'none' : `inset(0 0 ${((1 - b2) * 100).toFixed(2)}% 0)`;
    if (lip) {
      if (showTransient && b2 > 0.005) {
        lip.style.transform = `translateY(${Math.max(0, Math.round(b2 * stageH - 1))}px)`;
        lip.style.opacity = footerP > 0.92 ? ((0.99 - footerP) / 0.07).toFixed(2) : '1';
      } else {
        lip.style.opacity = '0';
        lip.style.transform = 'translateY(0)';
      }
    }
    if (wm) wm.style.transform = settled ? 'none' : `translateY(${((1 - b3) * 52).toFixed(1)}px)`;
    if (hr) hr.style.transform = settled ? 'none' : `scaleX(${b3.toFixed(4)})`;
    if (db) db.style.transform = settled ? 'none' : `translateY(${((1 - b3) * 14).toFixed(1)}px)`;
    render();
  }

  function updateScroll(_scrollY: number): void {
    if (opts.isReduced()) {
      applyEntrance(1);
      return;
    }
    const r = footer!.getBoundingClientRect();
    const vh = window.innerHeight || 900;
    const p = clamp01((vh - r.top) / Math.max(1, r.height * 0.8));
    if (Math.abs(p - footerP) > 0.001) applyEntrance(p);
  }

  function stopLoop(): void {
    if (rafId) {
      cancelAnimationFrame(rafId);
      rafId = 0;
    }
    lastTs = 0;
  }

  function tick(ts: number): void {
    if (destroyed || !inView || opts.isReduced()) {
      stopLoop();
      return;
    }
    const dt = lastTs ? Math.max(0.001, Math.min(0.05, (ts - lastTs) / 1000)) : 0.016;
    lastTs = ts;
    groovesPhase += dt;
    render();
    rafId = requestAnimationFrame(tick);
  }

  function syncLoop(): void {
    if (opts.isReduced()) {
      groovesPhase = 0;
      stopLoop();
      applyEntrance(1);
      return;
    }
    if (inView && !rafId && !destroyed) {
      lastTs = 0;
      rafId = requestAnimationFrame(tick);
    } else if (!inView) {
      stopLoop();
    }
  }

  function handlePointer(x: number | null, y: number | null): void {
    const prev = hoveringMark;
    if (x != null && y != null && isPointOnMark(x, y)) {
      pointer = { x, y };
      hoveringMark = true;
      render();
    } else {
      pointer = null;
      hoveringMark = false;
      if (prev) render();
    }
  }

  const onMove = (e: PointerEvent) => {
    const r = canvas.getBoundingClientRect();
    handlePointer(e.clientX - r.left, e.clientY - r.top);
  };
  const onLeave = () => handlePointer(null, null);
  canvas.addEventListener('pointermove', onMove);
  canvas.addEventListener('pointerleave', onLeave);

  const io = new IntersectionObserver(
    (entries) => {
      inView = entries.some((en) => en.isIntersecting);
      syncLoop();
    },
    { threshold: 0.02 },
  );
  io.observe(canvas);

  const onMotion = () => syncLoop();
  const onResize = () => updateScroll(window.scrollY);
  document.addEventListener('lomus:motionchange', onMotion);
  window.addEventListener('resize', onResize, { passive: true });
  updateScroll(window.scrollY);

  return {
    updateScroll,
    getMarkRect: () => {
      const cr = canvas.getBoundingClientRect();
      return {
        left: cr.left + markGeo.ox + markGeo.size * 0.11,
        top: cr.top + markGeo.oy + markGeo.size * 0.13,
        right: cr.left + markGeo.ox + markGeo.size * 0.89,
        bottom: cr.top + markGeo.oy + markGeo.size * 0.88,
        width: markGeo.size * 0.78,
        height: markGeo.size * 0.75,
      };
    },
    getGroovesPhase: () => Number(groovesPhase.toFixed(4)),
    isLoupeVisible: () => hoveringMark && pointer != null,
    isLoopActive: () => rafId !== 0,
    hoverMark: () =>
      handlePointer(markGeo.ox + markGeo.size * 0.34, markGeo.oy + markGeo.size * 0.5),
    hoverEmpty: () => handlePointer(lastW * 0.35, lastH * 0.28),
    clearHover: () => handlePointer(null, null),
    destroy() {
      destroyed = true;
      stopLoop();
      io.disconnect();
      canvas.removeEventListener('pointermove', onMove);
      canvas.removeEventListener('pointerleave', onLeave);
      document.removeEventListener('lomus:motionchange', onMotion);
      window.removeEventListener('resize', onResize);
    },
  };
}
