/**
 * Hero C2 scroll math, rounded portal aperture, Band 2 Cobalt opener choreography,
 * and unrotated-cell pinch measurement. Zero layout reads inside apply().
 */

import { PINCH_BLOCK_SPEC } from './heroGeometry';
import { MOTION_CONFIG } from './motionConfig';

export interface HeroPinchMetrics {
  cx: number;
  cy: number;
  w: number;
  h: number;
  rx: number;
}

export interface HeroScrollDom {
  heroWrap: HTMLElement | null;
  heroSticky: HTMLElement | null;
  matrixBand: HTMLElement | null;
  heroGrid: HTMLElement | null;
  nonPinchCells: HTMLElement[];
  pinchCell: HTMLElement | null;
  pinchNonBlockEls: Element[];
  plateZoom: HTMLElement | null;
  varCH1: HTMLElement | null;
  varCDatumRail: HTMLElement | null;
  portalSvg: SVGSVGElement | null;
  portalRect: SVGRectElement | null;
  pinchBlock: Element | null;
  heroScrollPct: HTMLElement | null;
  band2Layer: HTMLElement | null;
  band2Content: HTMLElement | null;
  b2H2: HTMLElement | null;
  b2Lead: HTMLElement | null;
  b2StripRule: HTMLElement | null;
  b2IndexItems: HTMLElement[];
}

export interface HeroScrollController {
  measure: (scrollY: number, headerH: number, pinned: boolean) => void;
  apply: (p: number, pinned: boolean) => void;
  clear: () => void;
  getMetrics: () => {
    heroTop: number;
    heroTravel: number;
    stageW: number;
    stageH: number;
    pinch: HeroPinchMetrics;
  };
}

const B2_ITEM_STARTS = [0.72, 0.75, 0.775, 0.795] as const;
const B2_ITEM_DURATION = 0.13;

const clamp = (n: number, lo: number, hi: number) => (n < lo ? lo : n > hi ? hi : n);
const easeOutQuad = (t: number) => 1 - (1 - t) * (1 - t);
const easeOutCubic = (t: number) => 1 - Math.pow(1 - t, 3);
const easeInOutCubic = (t: number) => (t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2);

const formatOpacity = (v: number) => (v >= 0.999 ? '1' : v <= 0.001 ? '0' : v.toFixed(3));
const formatRise = (px: number) =>
  Math.abs(px) <= 0.05 ? 'translate3d(0, 0, 0)' : `translate3d(0, ${px.toFixed(1)}px, 0)`;

export function createHeroScrollController(
  dom: HeroScrollDom,
  getTheme: () => 'light' | 'dark',
  _isReduced: () => boolean,
): HeroScrollController {
  let heroTop = 0;
  let heroTravel = 0;
  let stageW = 1440;
  let stageH = 851;
  let pinch: HeroPinchMetrics = { cx: 878, cy: 309, w: 62, h: 52, rx: 14 };

  function getPortalFill(p: number): string {
    const cfg = MOTION_CONFIG.hero;
    if (getTheme() !== 'dark') return '#0755b5';
    const span = Math.max(0.01, cfg.portalDarkColorEnd - cfg.portalStart);
    const cp = easeInOutCubic(clamp((p - cfg.portalStart) / span, 0, 1));
    const r = Math.round(85 + (7 - 85) * cp);
    const g = Math.round(155 + (85 - 155) * cp);
    const b = Math.round(255 + (181 - 255) * cp);
    return `rgb(${r}, ${g}, ${b})`;
  }

  function clear(): void {
    if (dom.band2Layer) {
      dom.band2Layer.style.opacity = '';
      dom.band2Layer.style.transform = '';
      dom.band2Layer.style.pointerEvents = '';
    }
    if (dom.band2Content) {
      dom.band2Content.style.opacity = '';
      dom.band2Content.style.transform = '';
      dom.band2Content.style.pointerEvents = '';
    }
    [dom.b2H2, dom.b2Lead, dom.b2StripRule, ...dom.b2IndexItems].forEach((el) => {
      if (!el) return;
      el.style.opacity = '';
      el.style.transform = '';
    });
    [dom.varCH1, dom.varCDatumRail].forEach((el) => {
      if (!el) return;
      el.style.opacity = '';
      el.style.transform = '';
      el.style.pointerEvents = '';
    });
    if (dom.plateZoom) dom.plateZoom.style.transform = '';
    if (dom.portalSvg) dom.portalSvg.style.opacity = '0';
    if (dom.pinchBlock instanceof SVGElement) dom.pinchBlock.style.opacity = '';
    if (dom.heroGrid) dom.heroGrid.style.setProperty('--varc-grid-alpha', '1');
    if (dom.matrixBand) dom.matrixBand.style.setProperty('--varc-grid-alpha', '1');
    dom.nonPinchCells.forEach((c) => {
      c.style.opacity = '';
    });
    dom.pinchNonBlockEls.forEach((el) => {
      if (el instanceof SVGElement) el.style.opacity = '';
    });
  }

  function measure(scrollY: number, headerH: number, pinned: boolean): void {
    if (!pinned || !dom.heroWrap || !dom.heroSticky) {
      heroTop = 0;
      heroTravel = 0;
      stageW = window.innerWidth;
      stageH = window.innerHeight;
      return;
    }

    const wrapRect = dom.heroWrap.getBoundingClientRect();
    heroTop = Math.max(0, wrapRect.top + scrollY - headerH);

    const prevTransform = dom.plateZoom ? dom.plateZoom.style.transform : '';
    if (dom.plateZoom) dom.plateZoom.style.transform = 'none';

    const stickyRect = dom.heroSticky.getBoundingClientRect();
    stageW = stickyRect.width;
    stageH = stickyRect.height;
    heroTravel = Math.max(0, dom.heroWrap.offsetHeight - dom.heroSticky.offsetHeight);

    if (dom.portalSvg) {
      dom.portalSvg.setAttribute('viewBox', `0 0 ${stageW.toFixed(2)} ${stageH.toFixed(2)}`);
    }
    if (dom.plateZoom && dom.pinchCell) {
      // Compute pinch from the unrotated .m4-cell box + PINCH_BLOCK_SPEC so live conduit
      // rotations on inner <svg> can never corrupt cached portal coordinates or aspect ratio.
      const plateRect = dom.plateZoom.getBoundingClientRect();
      const cellRect = dom.pinchCell.getBoundingClientRect();
      const scaleX = cellRect.width / 100;
      const scaleY = cellRect.height / 100;
      const restW = PINCH_BLOCK_SPEC.width * scaleX;
      const restH = PINCH_BLOCK_SPEC.height * scaleY;
      const cx =
        cellRect.left -
        stickyRect.left +
        (PINCH_BLOCK_SPEC.x + PINCH_BLOCK_SPEC.width / 2) * scaleX;
      const cy =
        cellRect.top - stickyRect.top + (PINCH_BLOCK_SPEC.y + PINCH_BLOCK_SPEC.height / 2) * scaleY;
      const rx = PINCH_BLOCK_SPEC.rx * Math.min(scaleX, scaleY);
      const originRelX = cx - (plateRect.left - stickyRect.left);
      const originRelY = cy - (plateRect.top - stickyRect.top);
      dom.plateZoom.style.transformOrigin = `${originRelX.toFixed(2)}px ${originRelY.toFixed(2)}px`;
      pinch = { cx, cy, w: restW, h: restH, rx };
    }
    if (dom.plateZoom) dom.plateZoom.style.transform = prevTransform;
  }

  function apply(p: number, pinned: boolean): void {
    const cfg = MOTION_CONFIG.hero;
    const pct = Math.round(p * 100);
    if (dom.heroScrollPct) {
      dom.heroScrollPct.textContent = `${pct === 100 ? '100' : String(pct).padStart(2, '0')}%`;
    }

    if (!pinned) {
      clear();
      return;
    }

    const exitP = clamp(p / cfg.exitEnd, 0, 1);
    const exitOp = formatOpacity(1 - easeOutQuad(exitP));
    const exitY = -14 * exitP;
    [dom.varCH1, dom.varCDatumRail].forEach((el) => {
      if (!el) return;
      el.style.opacity = exitOp;
      el.style.transform = formatRise(exitY);
      el.style.pointerEvents = exitP > 0.2 ? 'none' : '';
    });

    const gridAlphaStr = (
      1 - easeOutQuad(clamp((p - cfg.gridFadeStart) / (cfg.gridFadeEnd - cfg.gridFadeStart), 0, 1))
    ).toFixed(3);
    if (dom.heroGrid) dom.heroGrid.style.setProperty('--varc-grid-alpha', gridAlphaStr);
    if (dom.matrixBand) dom.matrixBand.style.setProperty('--varc-grid-alpha', gridAlphaStr);

    const tileAlpha =
      1 - easeOutQuad(clamp((p - cfg.tileFadeStart) / (cfg.tileFadeEnd - cfg.tileFadeStart), 0, 1));
    const tileVal = tileAlpha >= 0.999 ? '' : tileAlpha.toFixed(3);
    dom.nonPinchCells.forEach((c) => {
      c.style.opacity = tileVal;
    });
    // Fade tile 9's L-stroke & dot along with the grid so no severed stubs protrude beside the portal.
    dom.pinchNonBlockEls.forEach((el) => {
      if (el instanceof SVGElement) el.style.opacity = tileVal;
    });

    const zoomP = clamp((p - cfg.zoomStart) / (cfg.zoomEnd - cfg.zoomStart), 0, 1);
    const zoom = 1 + easeInOutCubic(zoomP) * (cfg.zoomMax - 1);
    if (dom.plateZoom) {
      dom.plateZoom.style.transform = `scale(${zoom.toFixed(4)})`;
    }

    const portalActive = p >= cfg.portalStart && p < cfg.portalEnd;
    const band2Ready = p >= cfg.portalEnd;
    if (dom.pinchBlock instanceof SVGElement) {
      if (p >= cfg.portalStart) dom.pinchBlock.style.opacity = '0';
      else if (dom.pinchBlock.style.opacity === '0') dom.pinchBlock.style.opacity = '';
    }

    if (dom.portalSvg && dom.portalRect) {
      if (portalActive) {
        const baseW = pinch.w * zoom;
        const baseH = pinch.h * zoom;
        const baseRx = pinch.rx * zoom;
        const portalT = clamp((p - cfg.portalStart) / (cfg.portalEnd - cfg.portalStart), 0, 1);
        const e = easeInOutCubic(portalT);
        const maxHalfW = Math.max(pinch.cx, stageW - pinch.cx);
        const maxHalfH = Math.max(pinch.cy, stageH - pinch.cy);
        const targetRx = Math.min(stageW, stageH) * 0.16;
        const hw = Math.max(baseW / 2, baseW / 2 + e * (maxHalfW * 1.04 + targetRx - baseW / 2));
        const hh = Math.max(baseH / 2, baseH / 2 + e * (maxHalfH * 1.04 + targetRx - baseH / 2));
        const rx = Math.min(hw, hh, baseRx + e * (targetRx - baseRx));

        dom.portalRect.setAttribute('x', (pinch.cx - hw).toFixed(2));
        dom.portalRect.setAttribute('y', (pinch.cy - hh).toFixed(2));
        dom.portalRect.setAttribute('width', (hw * 2).toFixed(2));
        dom.portalRect.setAttribute('height', (hh * 2).toFixed(2));
        dom.portalRect.setAttribute('rx', rx.toFixed(2));
        dom.portalRect.setAttribute('ry', rx.toFixed(2));
        dom.portalRect.setAttribute('fill', getPortalFill(p));
        dom.portalSvg.style.opacity = '1';
      } else {
        dom.portalSvg.style.opacity = '0';
      }
    }

    // Keep Band 2 parent stationary & opaque once portal finishes; choreograph children inside.
    const interactive = p >= 0.7;
    if (dom.band2Layer) {
      dom.band2Layer.style.opacity = band2Ready ? '1' : '0';
      dom.band2Layer.style.transform = 'translate3d(0, 0, 0)';
      dom.band2Layer.style.pointerEvents = interactive ? 'auto' : 'none';
    }
    if (dom.band2Content) {
      dom.band2Content.style.opacity = '1';
      dom.band2Content.style.transform = 'none';
      dom.band2Content.style.pointerEvents = interactive ? 'auto' : 'none';
    }

    if (dom.b2H2) {
      const t = easeOutCubic(clamp((p - 0.64) / 0.16, 0, 1));
      dom.b2H2.style.opacity = formatOpacity(t);
      dom.b2H2.style.transform = formatRise(22 * (1 - t));
    }
    if (dom.b2StripRule) {
      const t = easeOutCubic(clamp((p - 0.66) / 0.18, 0, 1));
      dom.b2StripRule.style.transform = t >= 0.999 ? 'scaleX(1)' : `scaleX(${t.toFixed(4)})`;
    }
    if (dom.b2Lead) {
      const t = easeOutCubic(clamp((p - 0.68) / 0.14, 0, 1));
      dom.b2Lead.style.opacity = formatOpacity(t);
      dom.b2Lead.style.transform = formatRise(14 * (1 - t));
    }
    for (let i = 0; i < dom.b2IndexItems.length; i++) {
      const start = B2_ITEM_STARTS[i] ?? 0.795;
      const t = easeOutCubic(clamp((p - start) / B2_ITEM_DURATION, 0, 1));
      const item = dom.b2IndexItems[i];
      item.style.opacity = formatOpacity(t);
      item.style.transform = formatRise(16 * (1 - t));
    }
  }

  return {
    measure,
    apply,
    clear,
    getMetrics: () => ({ heroTop, heroTravel, stageW, stageH, pinch }),
  };
}
