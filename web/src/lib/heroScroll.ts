/**
 * Hero C2 scroll math, rounded portal aperture, 02B-1 Dual-Ear Pinch Unfold,
 * and cached rest-pinch measurement. Zero layout reads inside apply().
 */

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
  heroGrid: HTMLElement | null;
  nonPinchCells: HTMLElement[];
  plateZoom: HTMLElement | null;
  varCH1: HTMLElement | null;
  varCDatumRail: HTMLElement | null;
  portalSvg: SVGSVGElement | null;
  portalRect: SVGRectElement | null;
  pinchBlock: Element | null;
  heroScrollPct: HTMLElement | null;
  band2Layer: HTMLElement | null;
  band2Content: HTMLElement | null;
}

export interface HeroScrollController {
  measure: (scrollY: number, headerH: number, pinned: boolean) => void;
  apply: (p: number, pinned: boolean) => void;
  clear: () => void;
  resetDivider: (unfolded: boolean) => void;
  getMetrics: () => {
    heroTop: number;
    heroTravel: number;
    stageW: number;
    stageH: number;
    pinch: HeroPinchMetrics;
    dividerUnfolded: boolean;
  };
}

const clamp = (n: number, lo: number, hi: number) => (n < lo ? lo : n > hi ? hi : n);
const easeOutQuad = (t: number) => 1 - (1 - t) * (1 - t);
const easeOutCubic = (t: number) => 1 - Math.pow(1 - t, 3);
const easeInOutCubic = (t: number) => (t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2);

export function createHeroScrollController(
  dom: HeroScrollDom,
  getTheme: () => 'light' | 'dark',
  isReduced: () => boolean,
): HeroScrollController {
  let heroTop = 0;
  let heroTravel = 0;
  let stageW = 1440;
  let stageH = 851;
  let pinch: HeroPinchMetrics = { cx: 878, cy: 309, w: 62, h: 52, rx: 14 };
  let dividerUnfolded = false;
  let dividerRunId = 0;
  let dividerTimers: number[] = [];

  function clearDividerTimers(): void {
    dividerTimers.forEach((id) => window.clearTimeout(id));
    dividerTimers = [];
  }

  function scheduleDivider(fn: () => void, ms: number, myRun: number): void {
    const id = window.setTimeout(() => {
      if (myRun === dividerRunId) fn();
    }, ms);
    dividerTimers.push(id);
  }

  function resetDivider(unfolded: boolean): void {
    dividerRunId += 1;
    clearDividerTimers();
    dividerUnfolded = unfolded;
    const svg = document.getElementById('div-02B-1');
    if (!svg) return;
    const lines = svg.querySelectorAll<SVGLineElement>('[data-l]');
    const earL = svg.querySelector<SVGGElement>('[data-ear="left"]');
    const earR = svg.querySelector<SVGGElement>('[data-ear="right"]');
    const hL = svg.querySelector<SVGPathElement>('[data-half="l"]');
    const hR = svg.querySelector<SVGPathElement>('[data-half="r"]');
    const core = svg.querySelector<SVGCircleElement>('[data-core]');

    lines.forEach((l) => {
      l.style.transition = 'none';
      l.style.strokeDashoffset = unfolded ? '0' : '100';
    });
    if (earL) {
      earL.style.transition = 'none';
      earL.style.transform = unfolded ? 'rotate(0deg)' : 'rotate(-90deg)';
      earL.style.opacity = unfolded ? '1' : '0';
    }
    if (earR) {
      earR.style.transition = 'none';
      earR.style.transform = unfolded ? 'rotate(0deg)' : 'rotate(90deg)';
      earR.style.opacity = unfolded ? '1' : '0';
    }
    if (hL) {
      hL.style.transition = 'none';
      hL.style.transform = 'translateX(0)';
    }
    if (hR) {
      hR.style.transition = 'none';
      hR.style.transform = 'translateX(0)';
    }
    if (core) {
      core.style.transition = 'none';
      core.style.transform = unfolded ? 'scale(1)' : 'scale(0.3)';
      core.style.opacity = unfolded ? '1' : '0';
    }
  }

  function playDivider(): void {
    if (dividerUnfolded) return;
    dividerUnfolded = true;
    if (isReduced()) {
      resetDivider(true);
      return;
    }
    const svg = document.getElementById('div-02B-1');
    if (!svg) return;
    const myRun = dividerRunId;
    const lines = svg.querySelectorAll<SVGLineElement>('[data-l]');
    const earL = svg.querySelector<SVGGElement>('[data-ear="left"]');
    const earR = svg.querySelector<SVGGElement>('[data-ear="right"]');
    const hL = svg.querySelector<SVGPathElement>('[data-half="l"]');
    const hR = svg.querySelector<SVGPathElement>('[data-half="r"]');
    const core = svg.querySelector<SVGCircleElement>('[data-core]');

    scheduleDivider(
      () => {
        if (hL) {
          hL.style.transition = '';
          hL.style.transform = 'translateX(-1.5px)';
        }
        if (hR) {
          hR.style.transition = '';
          hR.style.transform = 'translateX(1.5px)';
        }
        if (core) {
          core.style.transition = '';
          core.style.transform = 'scale(1)';
          core.style.opacity = '1';
        }
      },
      40,
      myRun,
    );

    scheduleDivider(
      () => {
        lines.forEach((l) => {
          l.style.transition = '';
          l.style.strokeDashoffset = '0';
        });
      },
      120,
      myRun,
    );

    scheduleDivider(
      () => {
        if (earL) {
          earL.style.transition = '';
          earL.style.transform = 'rotate(0deg)';
          earL.style.opacity = '1';
        }
        if (earR) {
          earR.style.transition = '';
          earR.style.transform = 'rotate(0deg)';
          earR.style.opacity = '1';
        }
      },
      480,
      myRun,
    );
  }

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
    dom.nonPinchCells.forEach((c) => {
      c.style.opacity = '';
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
    if (dom.plateZoom && dom.pinchBlock) {
      const plateRect = dom.plateZoom.getBoundingClientRect();
      const bRect = dom.pinchBlock.getBoundingClientRect();
      const restW = bRect.width;
      const restH = bRect.height;
      const cx = bRect.left - stickyRect.left + restW / 2;
      const cy = bRect.top - stickyRect.top + restH / 2;
      const originRelX = cx - (plateRect.left - stickyRect.left);
      const originRelY = cy - (plateRect.top - stickyRect.top);
      dom.plateZoom.style.transformOrigin = `${originRelX.toFixed(2)}px ${originRelY.toFixed(2)}px`;
      pinch = { cx, cy, w: restW, h: restH, rx: (6 / 26) * restW };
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
    const exitOp = (1 - easeOutQuad(exitP)).toFixed(3);
    const exitY = (-14 * exitP).toFixed(1);
    [dom.varCH1, dom.varCDatumRail].forEach((el) => {
      if (!el) return;
      el.style.opacity = exitOp;
      el.style.transform = `translate3d(0, ${exitY}px, 0)`;
      el.style.pointerEvents = exitP > 0.2 ? 'none' : '';
    });

    if (dom.heroGrid) {
      const gridAlpha =
        1 -
        easeOutQuad(clamp((p - cfg.gridFadeStart) / (cfg.gridFadeEnd - cfg.gridFadeStart), 0, 1));
      dom.heroGrid.style.setProperty('--varc-grid-alpha', gridAlpha.toFixed(3));
    }
    const tileAlpha =
      1 - easeOutQuad(clamp((p - cfg.tileFadeStart) / (cfg.tileFadeEnd - cfg.tileFadeStart), 0, 1));
    const tileVal = tileAlpha >= 0.999 ? '' : tileAlpha.toFixed(3);
    dom.nonPinchCells.forEach((c) => {
      c.style.opacity = tileVal;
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

    const contentOp = easeOutCubic(
      clamp((p - cfg.band2RevealStart) / (cfg.band2OpacityEnd - cfg.band2RevealStart), 0, 1),
    );
    const contentY =
      14 *
      (1 -
        easeOutCubic(
          clamp((p - cfg.band2RevealStart) / (cfg.band2SlideEnd - cfg.band2RevealStart), 0, 1),
        ));

    if (dom.band2Layer) {
      dom.band2Layer.style.opacity = band2Ready ? '1' : '0';
      dom.band2Layer.style.transform = 'translate3d(0, 0, 0)';
      dom.band2Layer.style.pointerEvents = contentOp > 0.4 ? 'auto' : 'none';
    }
    if (dom.band2Content) {
      dom.band2Content.style.opacity = contentOp.toFixed(3);
      dom.band2Content.style.transform = `translate3d(0, ${contentY.toFixed(1)}px, 0)`;
      dom.band2Content.style.pointerEvents = contentOp > 0.4 ? 'auto' : 'none';
    }

    if (p >= cfg.seamUnfoldAt && !dividerUnfolded) {
      playDivider();
    }
  }

  return {
    measure,
    apply,
    clear,
    resetDivider,
    getMetrics: () => ({ heroTop, heroTravel, stageW, stageH, pinch, dividerUnfolded }),
  };
}
