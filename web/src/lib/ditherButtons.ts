/**
 * In-place Bayer 4x4 pixel-fluid button canvas engine for Band 2 (#how-it-works).
 * Zero sliding mask sheet, zero layout reads during scroll, zero separate rAF loop.
 * Draws exact device-pixel-snapped square cells with aligned source-atop / destination-over
 * label inversion (#f4f2e8 ink <-> #0755b5 cobalt).
 */

import { MOTION_CONFIG } from './motionConfig';

const COBALT = '#0755b5';
const INK = '#f4f2e8';
const ROWS = 8;

const BAYER4: readonly (readonly number[])[] = [
  [0, 8, 2, 10],
  [12, 4, 14, 6],
  [3, 11, 1, 9],
  [15, 7, 13, 5],
];

type LetterSpacingCanvasCtx = CanvasRenderingContext2D & {
  letterSpacing?: string;
};

interface ButtonMetrics {
  btn: HTMLElement;
  base: HTMLElement | null;
  canvas: HTMLCanvasElement;
  ctx: LetterSpacingCanvasCtx | null;
  label: string;
  font: string;
  letterSpacingPx: number;
  width: number;
  height: number;
  cw: number;
  ch: number;
  dpr: number;
  cols: number;
  cellW: number;
  cellH: number;
  scrollFill: number;
  hoverProgress: number;
  hoverTarget: number;
  lastDrawnFill: number;
  ready: boolean;
}

export interface DitherButtonsController {
  measure: () => void;
  setScrollFills: (fills: readonly number[]) => void;
  tickHover: (dtSec: number) => void;
  getScrollFills: () => number[];
  destroy: () => void;
}

const clamp = (n: number, lo: number, hi: number): number => (n < lo ? lo : n > hi ? hi : n);
const easeOutCubic = (t: number): number => 1 - Math.pow(1 - t, 3);

function parseLetterSpacing(value: string): number {
  if (!value || value === 'normal') return 0;
  const parsed = Number.parseFloat(value);
  return Number.isFinite(parsed) ? parsed : 0;
}

function drawButton(m: ButtonMetrics, displayFill: number): void {
  const { ctx, cw, ch, dpr, cols, cellW, cellH } = m;
  if (!ctx || !m.ready || cw <= 0 || ch <= 0) return;

  ctx.globalCompositeOperation = 'source-over';
  ctx.clearRect(0, 0, cw, ch);

  if (displayFill >= 0.999) {
    ctx.fillStyle = INK;
    ctx.fillRect(0, 0, cw, ch);
  } else if (displayFill > 0.001) {
    const spread = 2.6;
    const frontCol = displayFill * (cols + spread) - spread * 0.5;
    const halfSpread = spread * 0.5;
    const midRow = (ROWS - 1) / 2;

    ctx.fillStyle = INK;
    for (let r = 0; r < ROWS; r++) {
      const y0 = Math.round(r * cellH * dpr);
      const y1 = r === ROWS - 1 ? ch : Math.round((r + 1) * cellH * dpr);
      const fh = y1 - y0;
      if (fh <= 0) continue;

      const rowLead = (1 - Math.abs(r - midRow) / midRow) * 0.22;
      const bayerRow = BAYER4[r & 3];

      for (let c = 0; c < cols; c++) {
        const x0 = Math.round(c * cellW * dpr);
        const x1 = Math.min(cw, Math.round((c + 1) * cellW * dpr));
        const fw = x1 - x0;
        if (fw <= 0) continue;

        const dist = frontCol + rowLead * spread - c;
        if (dist >= halfSpread) {
          ctx.fillRect(x0, y0, fw, fh);
        } else if (dist > -halfSpread) {
          const norm = (dist + halfSpread) / spread;
          if (norm > (bayerRow[c & 3] + 0.5) / 16) {
            ctx.fillRect(x0, y0, fw, fh);
          }
        }
      }
    }
  }

  ctx.font = m.font;
  ctx.textAlign = 'center';
  ctx.textBaseline = 'middle';
  if ('letterSpacing' in ctx) {
    ctx.letterSpacing = `${(m.letterSpacingPx * dpr).toFixed(2)}px`;
  }

  const tx = cw / 2;
  const ty = Math.round(ch / 2 + 0.5 * dpr);

  if (displayFill > 0.001) {
    ctx.globalCompositeOperation = 'source-atop';
    ctx.fillStyle = COBALT;
    ctx.fillText(m.label, tx, ty);
  }

  ctx.globalCompositeOperation = 'destination-over';
  ctx.fillStyle = INK;
  ctx.fillText(m.label, tx, ty);
  ctx.globalCompositeOperation = 'source-over';
}

export function createDitherButtons(
  buttons: HTMLElement[],
  reduced: () => boolean,
): DitherButtonsController {
  const canHover = () =>
    !reduced() && typeof window !== 'undefined' && window.matchMedia('(hover: hover)').matches;

  const items: ButtonMetrics[] = [];
  const listeners: Array<() => void> = [];

  for (let i = 0; i < buttons.length; i++) {
    const btn = buttons[i];
    const canvas = btn.querySelector<HTMLCanvasElement>('.hiw-jump-canvas');
    if (!canvas) continue;
    const base = btn.querySelector<HTMLElement>('.hiw-jump-base');
    const ctx = canvas.getContext('2d') as LetterSpacingCanvasCtx | null;

    const item: ButtonMetrics = {
      btn,
      base,
      canvas,
      ctx,
      label: (base?.textContent ?? btn.textContent ?? '').trim(),
      font: '500 11px monospace',
      letterSpacingPx: 0,
      width: 0,
      height: 0,
      cw: 0,
      ch: 0,
      dpr: 1,
      cols: 1,
      cellW: 4,
      cellH: 4,
      scrollFill: 0,
      hoverProgress: 0,
      hoverTarget: 0,
      lastDrawnFill: -1,
      ready: false,
    };
    items.push(item);

    const onEnter = () => {
      if (canHover()) item.hoverTarget = 1;
    };
    const onLeave = () => {
      item.hoverTarget = 0;
    };
    btn.addEventListener('pointerenter', onEnter);
    btn.addEventListener('pointerleave', onLeave);
    btn.addEventListener('pointercancel', onLeave);
    listeners.push(() => {
      btn.removeEventListener('pointerenter', onEnter);
      btn.removeEventListener('pointerleave', onLeave);
      btn.removeEventListener('pointercancel', onLeave);
    });
  }

  function renderItem(m: ButtonMetrics, force = false): void {
    const hoverFill = reduced() ? 0 : easeOutCubic(m.hoverProgress);
    const displayFill = clamp(Math.max(m.scrollFill, hoverFill), 0, 1);
    if (!force && Math.abs(displayFill - m.lastDrawnFill) < 0.0005) return;
    m.lastDrawnFill = displayFill;
    drawButton(m, displayFill);
  }

  function measure(): void {
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    for (let i = 0; i < items.length; i++) {
      const m = items[i];
      const w = m.btn.clientWidth;
      const h = m.btn.clientHeight;
      if (w <= 0 || h <= 0 || !m.ctx) {
        m.ready = false;
        m.btn.classList.remove('is-canvas-ready');
        continue;
      }

      const refEl = m.base ?? m.btn;
      const cs = getComputedStyle(refEl);
      const rawText = (refEl.textContent ?? '').trim();
      const label = cs.textTransform === 'uppercase' ? rawText.toUpperCase() : rawText;
      const fontSizePx = Number.parseFloat(cs.fontSize) || 11.2;
      const scaledFontPx = (fontSizePx * dpr).toFixed(2);
      const fontWeight = cs.fontWeight || '500';
      const fontFamily = cs.fontFamily || 'monospace';

      m.label = label;
      m.font = `${fontWeight} ${scaledFontPx}px ${fontFamily}`;
      m.letterSpacingPx = parseLetterSpacing(cs.letterSpacing);
      m.width = w;
      m.height = h;
      m.dpr = dpr;
      m.cw = Math.round(w * dpr);
      m.ch = Math.round(h * dpr);
      m.cellH = h / ROWS;
      m.cellW = m.cellH;
      m.cols = Math.max(1, Math.ceil(w / m.cellW));

      if (m.canvas.width !== m.cw) m.canvas.width = m.cw;
      if (m.canvas.height !== m.ch) m.canvas.height = m.ch;

      m.ready = true;
      m.lastDrawnFill = -1;
      m.btn.classList.add('is-canvas-ready');
      renderItem(m, true);
    }
  }

  function setScrollFills(fills: readonly number[]): void {
    for (let i = 0; i < items.length; i++) {
      const m = items[i];
      m.scrollFill = clamp(fills[i] ?? 0, 0, 1);
      if (m.ready) renderItem(m, false);
    }
  }

  function tickHover(dtSec: number): void {
    if (reduced()) {
      for (let i = 0; i < items.length; i++) {
        const m = items[i];
        if (m.hoverProgress !== 0 || m.hoverTarget !== 0) {
          m.hoverTarget = 0;
          m.hoverProgress = 0;
          if (m.ready) renderItem(m, false);
        }
      }
      return;
    }

    const duration = Math.max(0.05, MOTION_CONFIG.band2.hoverFillDurationSec);
    const step = clamp(dtSec / duration, 0, 1);
    if (step <= 0) return;

    for (let i = 0; i < items.length; i++) {
      const m = items[i];
      if (!m.ready) continue;
      if (m.hoverProgress === m.hoverTarget) continue;

      if (m.hoverTarget > m.hoverProgress) {
        m.hoverProgress = Math.min(m.hoverTarget, m.hoverProgress + step);
      } else {
        m.hoverProgress = Math.max(m.hoverTarget, m.hoverProgress - step);
      }
      renderItem(m, false);
    }
  }

  function getScrollFills(): number[] {
    return items.map((m) => Number(m.scrollFill.toFixed(4)));
  }

  function destroy(): void {
    for (let i = 0; i < listeners.length; i++) {
      listeners[i]();
    }
    listeners.length = 0;

    for (let i = 0; i < items.length; i++) {
      const m = items[i];
      m.ready = false;
      m.hoverTarget = 0;
      m.hoverProgress = 0;
      m.lastDrawnFill = -1;
      m.btn.classList.remove('is-canvas-ready');
      if (m.ctx && m.cw > 0 && m.ch > 0) {
        m.ctx.globalCompositeOperation = 'source-over';
        m.ctx.clearRect(0, 0, m.cw, m.ch);
      }
    }
  }

  return {
    measure,
    setScrollFills,
    tickHover,
    getScrollFills,
    destroy,
  };
}
