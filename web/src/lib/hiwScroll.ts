/**
 * Band 2 (#how-it-works) horizontal drafting reel controller.
 * Owns pinning, pure linear track scrub, directional near-frame rest detent,
 * slide text/parallax clip-path choreography, SVG drafting welds, and
 * in-place Bayer 4x4 pixel-fluid jump buttons.
 *
 * Invariants:
 * - Zero opacity dimming on #f4f2e8 text (uses clip-path + integer translate3d).
 * - Zero double-damping (scrub: true; Lenis handles smooth inertia).
 * - 100% deterministic forward and reverse scrub.
 * - Full inline style/attribute cleanup on destroy() for STILL / <1024px / h<600px.
 */

import gsap from 'gsap';
import { ScrollTrigger } from 'gsap/ScrollTrigger';
import type Lenis from 'lenis';
import { createDitherButtons, type DitherButtonsController } from './ditherButtons';
import { MOTION_CONFIG } from './motionConfig';

export const HIW_SLIDE_COUNT = 4;
const HIW_ANCHORS: readonly number[] = [0, 1 / 3, 2 / 3, 1];
const HIW_SWITCH_POINTS: readonly number[] = [1 / 6, 3 / 6, 5 / 6];
const HIW_RANGES: readonly (readonly [number, number])[] = [
  [0, 1 / 3],
  [1 / 3, 2 / 3],
  [2 / 3, 0.99],
  [0.84, 0.99],
];

interface HiwSlideCache {
  rule: HTMLElement | null;
  num: HTMLElement | null;
  title: HTMLElement | null;
  desc: HTMLElement | null;
  art: HTMLElement | null;
  drawEls: SVGGeometryElement[];
  parts: Record<string, Element>;
}

export interface HiwScrollDeps {
  isReduced: () => boolean;
  shouldPin: () => boolean;
  getHeaderH: () => number;
  getLenis: () => Lenis | null;
  getIsPointerDown: () => boolean;
  getLastUserScrollAt: () => number;
  getLastScrollDir: () => number;
  getManualJumpUntil: () => number;
  setManualJumpUntil: (untilMs: number) => void;
}

export interface HiwDebugSnapshot {
  band2Pinned: boolean;
  band2Start: number;
  band2End: number;
  band2Progress: number;
  hiwAnchors: number[];
  jumpFills: string[];
  jumpFillValues: number[];
  hiwSnapActive: boolean;
  activeSlide: number;
}

export interface HiwScrollController {
  build: () => void;
  destroy: () => void;
  measure: () => void;
  tick: (dtSec: number) => void;
  onLenisScroll: (scrollY: number, velocity: number) => void;
  clearSnapTimers: () => void;
  jumpToSlide: (index: number) => void;
  getDebug: () => HiwDebugSnapshot;
}

const clamp = (n: number, lo: number, hi: number): number => (n < lo ? lo : n > hi ? hi : n);
const easeOutCubic = (t: number): number => 1 - Math.pow(1 - t, 3);

function setTranslate3d(el: HTMLElement | null | undefined, x: number, y: number): void {
  if (!el) return;
  el.style.transform =
    x === 0 && y === 0 ? 'translate3d(0px, 0px, 0px)' : `translate3d(${x}px, ${y}px, 0px)`;
}

function setClipBottomPct(el: HTMLElement | null | undefined, pct: number): void {
  if (!el) return;
  el.style.clipPath = pct <= 0 ? 'none' : `inset(0 0 ${pct}% 0)`;
}

function setClipRightPct(el: HTMLElement | null | undefined, pct: number): void {
  if (!el) return;
  el.style.clipPath = pct <= 0 ? 'none' : `inset(0 ${pct}% 0 0)`;
}

function setScaleX(el: HTMLElement | null | undefined, scale: number): void {
  if (!el) return;
  el.style.transform = scale >= 0.999 ? 'scaleX(1)' : `scaleX(${Math.max(0, scale).toFixed(4)})`;
}

function setDashOffset(el: Element | null | undefined, offset: number): void {
  if (!(el instanceof SVGElement)) return;
  el.style.strokeDashoffset = offset <= 0.05 ? '0' : offset >= 99.95 ? '100' : offset.toFixed(1);
}

function setSvgTransform(el: Element | null | undefined, value: string): void {
  if (el instanceof SVGElement) el.setAttribute('transform', value);
}

function setOpacity(el: Element | null | undefined, value: string): void {
  if (el instanceof HTMLElement || el instanceof SVGElement) el.style.opacity = value;
}

function setWidthAttr(el: Element | null | undefined, width: number): void {
  if (el instanceof SVGElement) el.setAttribute('width', width.toFixed(1));
}

export function createHiwScrollController(deps: HiwScrollDeps): HiwScrollController {
  let hiwBand: HTMLElement | null = null;
  let hiwPin: HTMLElement | null = null;
  let hiwViewport: HTMLElement | null = null;
  let hiwTrack: HTMLElement | null = null;
  let hiwCounter: HTMLElement | null = null;
  let hiwJumpBtns: HTMLElement[] = [];

  let hiwTimeline: gsap.core.Timeline | null = null;
  let hiwMainSt: ScrollTrigger | null = null;
  let ditherButtons: DitherButtonsController | null = null;
  let hiwSlides: HiwSlideCache[] = [];

  let band2Pinned = false;
  let band2Progress = 0;
  let activeSlide = 0;
  let lastHiwSlide = -1;
  let lastFillValues: number[] = [0, 0, 0, 0];

  let isSnapping = false;
  let snapTimer = 0;
  let snapSafetyTimer = 0;

  function queryDom(): void {
    hiwBand = document.getElementById('how-it-works');
    hiwPin = document.getElementById('hiwReelPin');
    hiwViewport = document.querySelector<HTMLElement>('#hiwReelPin .hiw-viewport');
    hiwTrack = document.getElementById('hiwTrack');
    hiwCounter = document.getElementById('hiwCounter');
    hiwJumpBtns = Array.from(
      document.querySelectorAll<HTMLElement>('#hiwInstrumentBar [data-hiw-jump]'),
    );
  }

  function clearSnapTimers(): void {
    window.clearTimeout(snapTimer);
    snapTimer = 0;
    window.clearTimeout(snapSafetyTimer);
    snapSafetyTimer = 0;
    isSnapping = false;
  }

  function updateSlideChoreography(p: number): void {
    if (!band2Pinned || hiwSlides.length < HIW_SLIDE_COUNT) return;
    const u = p * (HIW_SLIDE_COUNT - 1);

    // Slide text, rule, and art parallax choreography (strictly opacity: 1 on all text)
    for (let i = 0; i < HIW_SLIDE_COUNT; i++) {
      const s = hiwSlides[i];
      const d = u - i;

      if (i === 0 || d > 0) {
        const ex = clamp(d, 0, 1);
        setScaleX(s.rule, 1);
        setTranslate3d(s.num, Math.round(-38 * ex), 0);
        setClipRightPct(s.num, 0);
        setTranslate3d(s.title, Math.round(-22 * ex), 0);
        setClipBottomPct(s.title, 0);
        setTranslate3d(s.desc, Math.round(-14 * ex), 0);
        setClipBottomPct(s.desc, 0);
        setTranslate3d(s.art, Math.round(30 * ex), 0);
      } else {
        const arr = clamp(1 + d, 0, 1);
        const ruleScale = easeOutCubic(clamp((arr - 0.06) / 0.38, 0, 1));
        const numE = easeOutCubic(clamp((arr - 0.04) / 0.38, 0, 1));
        const numX = Math.round(28 * (1 - numE));
        const numClipR = Math.round(100 * (1 - numE));
        const titleE = easeOutCubic(clamp((arr - 0.08) / 0.4, 0, 1));
        const titleY = Math.round(20 * (1 - titleE));
        const titleClip = Math.round(100 * (1 - titleE));
        const descE = easeOutCubic(clamp((arr - 0.16) / 0.4, 0, 1));
        const descY = Math.round(14 * (1 - descE));
        const descClip = Math.round(100 * (1 - descE));
        const artX = Math.round(36 * (1 - easeOutCubic(clamp((arr - 0.08) / 0.72, 0, 1))));

        setScaleX(s.rule, ruleScale);
        setTranslate3d(s.num, numX, 0);
        setClipRightPct(s.num, numClipR);
        setTranslate3d(s.title, 0, titleY);
        setClipBottomPct(s.title, titleClip);
        setTranslate3d(s.desc, 0, descY);
        setClipBottomPct(s.desc, descClip);
        setTranslate3d(s.art, artX, 0);
      }
    }

    // Slide 01 · SCAN — rock-solid folders/vinyl + orthographic scanhead caliper sweep
    {
      const s = hiwSlides[0];
      for (let i = 0; i < s.drawEls.length; i++) setDashOffset(s.drawEls[i], 0);
      const scanT = easeOutCubic(clamp((u - 0.02) / 0.4, 0, 1));
      const scanX = 24 + 182 * scanT;
      let scanOp = 0;
      if (u > 0.01 && u < 0.06) scanOp = (u - 0.01) / 0.05;
      else if (u >= 0.06 && u <= 0.42) scanOp = 1;
      else if (u > 0.42 && u < 0.52) scanOp = 1 - (u - 0.42) / 0.1;
      setSvgTransform(s.parts['scanhead'], `translate(${scanX.toFixed(1)} 0)`);
      setOpacity(
        s.parts['scanhead'],
        scanOp <= 0.005 ? '0' : scanOp >= 0.995 ? '1' : scanOp.toFixed(3),
      );
    }

    // Slide 02 · AUDIO — byte stream draw, lockstep ruler wipe, EOF cap, welded vertical brackets
    {
      const s = hiwSlides[1];
      const streamE = easeOutCubic(clamp((u - 0.22) / 0.66, 0, 1));
      setDashOffset(s.drawEls[0], 100 * (1 - streamE));
      setWidthAttr(s.parts['ruler-wipe'], streamE <= 0.005 ? 0 : 16 + 716 * streamE);
      setOpacity(s.parts['eof-cap'], streamE >= 0.96 ? '1' : '0');

      const bracketDy = 14 * (1 - easeOutCubic(clamp((u - 0.25) / 0.65, 0, 1)));
      setSvgTransform(s.parts['bracket-top'], `translate(0 ${(-bracketDy).toFixed(1)})`);
      setSvgTransform(
        s.parts['drop-top'],
        `translate(0 118) scale(1 ${((52 + bracketDy) / 52).toFixed(4)}) translate(0 -118)`,
      );
      setSvgTransform(s.parts['bracket-bot'], `translate(0 ${bracketDy.toFixed(1)})`);
      setSvgTransform(
        s.parts['drop-bot'],
        `translate(0 142) scale(1 ${((54 + bracketDy) / 54).toFixed(4)}) translate(0 -142)`,
      );
    }

    // Slide 03 · ATOMIC — staged write, rename(2) swap latch, live bar, gated trash chute arrow
    {
      const s = hiwSlides[2];
      const stagedS = easeOutCubic(clamp((u - 1.2) / 0.32, 0, 1));
      setSvgTransform(
        s.parts['staged-bar'],
        `translate(56 0) scale(${Math.max(0.001, stagedS).toFixed(4)} 1) translate(-56 0)`,
      );
      setOpacity(s.parts['staged-bar'], stagedS < 0.005 ? '0' : '1');

      const swapT = clamp((u - 1.48) / 0.24, 0, 1);
      setDashOffset(s.drawEls[0], 100 * (1 - easeOutCubic(swapT)));
      setOpacity(s.parts['swap-arrow'], swapT >= 0.9 ? '1' : '0');

      const dotSc = swapT >= 0.85 ? 0.4 + 0.6 * easeOutCubic(clamp((u - 1.7) / 0.14, 0, 1)) : 0.001;
      setSvgTransform(
        s.parts['fulcrum-dot'],
        `translate(296 126) scale(${dotSc.toFixed(3)}) translate(-296 -126)`,
      );
      setOpacity(s.parts['fulcrum-dot'], swapT >= 0.85 ? '1' : '0');

      const liveL = easeOutCubic(clamp((u - 1.7) / 0.18, 0, 1));
      setSvgTransform(
        s.parts['live-bar'],
        `translate(376 0) scale(${Math.max(0.001, liveL).toFixed(4)} 1) translate(-376 0)`,
      );
      setOpacity(s.parts['live-bar'], liveL < 0.005 ? '0' : '1');

      const chuteC = clamp((u - 1.74) / 0.24, 0, 1);
      setDashOffset(s.drawEls[1], 100 * (1 - easeOutCubic(chuteC)));
      setOpacity(s.parts['trash-arrow'], chuteC >= 0.9 ? '1' : '0');
    }

    // Slide 04 · HYGIENE — converging lanes, tick gates, win cap, winner wipe, non-stretching bypass mask
    {
      const s = hiwSlides[3];
      const ln = easeOutCubic(clamp((u - 2.22) / 0.36, 0, 1));
      setDashOffset(s.drawEls[0], 100 * (1 - ln));
      setDashOffset(s.drawEls[1], 100 * (1 - ln));
      setOpacity(s.parts['tick-t1'], ln >= 0.34 ? '1' : '0');
      setOpacity(s.parts['tick-t2'], ln >= 0.44 ? '1' : '0');

      const w = easeOutCubic(clamp((u - 2.54) / 0.34, 0, 1));
      setDashOffset(s.drawEls[2], 100 * (1 - w));
      setOpacity(s.parts['win-cap'], w >= 0.94 ? '1' : '0');

      const winTextE = easeOutCubic(clamp((u - 2.6) / 0.28, 0, 1));
      setWidthAttr(s.parts['winner-wipe'], 180 * winTextE);

      const b = easeOutCubic(clamp((u - 2.6) / 0.3, 0, 1));
      setDashOffset(s.parts['bypass-mask-path'], 100 * (1 - b));
      setOpacity(s.parts['bypass-arrow'], b >= 0.9 ? '1' : '0');

      const revE = easeOutCubic(clamp((u - 2.74) / 0.22, 0, 1));
      setWidthAttr(s.parts['revert-wipe'], 246 * revE);
    }
  }

  function updateUi(p: number): void {
    band2Progress = clamp(p, 0, 1);

    const fills: number[] = [];
    for (let i = 0; i < HIW_SLIDE_COUNT; i++) {
      const [r0, r1] = HIW_RANGES[i];
      const fill = clamp((band2Progress - r0) / Math.max(0.001, r1 - r0), 0, 1);
      fills.push(fill);
      const btn = hiwJumpBtns[i];
      if (btn) btn.classList.toggle('is-filled', fill >= 0.995);
    }
    lastFillValues = fills.map((n) => Number(n.toFixed(4)));
    ditherButtons?.setScrollFills(fills);

    let idx = 0;
    for (let i = 0; i < HIW_SWITCH_POINTS.length; i++) {
      if (band2Progress >= HIW_SWITCH_POINTS[i]) idx = i + 1;
    }
    activeSlide = idx;
    if (idx !== lastHiwSlide) {
      lastHiwSlide = idx;
      if (hiwCounter) {
        hiwCounter.textContent = `${String(idx + 1).padStart(2, '0')} / ${String(HIW_SLIDE_COUNT).padStart(2, '0')}`;
      }
      hiwJumpBtns.forEach((btn, i) => {
        const active = i === idx;
        btn.classList.toggle('is-active', active);
        if (active) btn.setAttribute('aria-current', 'true');
        else btn.removeAttribute('aria-current');
      });
    }

    updateSlideChoreography(band2Progress);
  }

  function attemptSnap(): void {
    snapTimer = 0;
    const lenis = deps.getLenis();
    if (
      !band2Pinned ||
      !lenis ||
      deps.isReduced() ||
      !hiwMainSt ||
      deps.getIsPointerDown() ||
      isSnapping ||
      Date.now() < deps.getManualJumpUntil()
    ) {
      return;
    }
    if (Math.abs(lenis.velocity) >= MOTION_CONFIG.band2.snapMaxVelocity) {
      snapTimer = window.setTimeout(attemptSnap, 60);
      return;
    }

    const span = Math.max(1, hiwMainSt.end - hiwMainSt.start);
    const p = clamp((lenis.scroll - hiwMainSt.start) / span, 0, 1);
    const dir = deps.getLastScrollDir();
    const radius = MOTION_CONFIG.band2.snapDetentRadius;

    let targetAnchor: number | null = null;
    for (let i = 0; i < HIW_SLIDE_COUNT - 1; i++) {
      const a = HIW_ANCHORS[i];
      const b = HIW_ANCHORS[i + 1];
      if (p >= a && p < b) {
        const frac = (p - a) / (b - a);
        if (dir > 0 && frac >= 1 - radius && frac < 0.996) {
          targetAnchor = b;
        } else if (dir < 0 && frac <= radius && frac > 0.004) {
          targetAnchor = a;
        }
        break;
      }
    }
    if (targetAnchor === null) return;

    const targetY = Math.round(hiwMainSt.start + span * targetAnchor);
    if (Math.abs(targetY - lenis.scroll) < 2) return;

    isSnapping = true;
    window.clearTimeout(snapSafetyTimer);
    snapSafetyTimer = window.setTimeout(
      () => {
        isSnapping = false;
      },
      Math.round(MOTION_CONFIG.band2.snapDurationSec * 1000) + 250,
    );

    lenis.scrollTo(targetY, {
      duration: MOTION_CONFIG.band2.snapDurationSec,
      easing: easeOutCubic,
      lock: false,
      onComplete: () => {
        window.clearTimeout(snapSafetyTimer);
        snapSafetyTimer = 0;
        isSnapping = false;
      },
    });
  }

  function scheduleSnap(): void {
    window.clearTimeout(snapTimer);
    snapTimer = window.setTimeout(attemptSnap, MOTION_CONFIG.band2.snapIdleMs);
  }

  function destroy(): void {
    queryDom();
    clearSnapTimers();
    if (hiwMainSt) {
      hiwMainSt.kill(true);
      hiwMainSt = null;
    }
    if (hiwTimeline) {
      hiwTimeline.kill();
      hiwTimeline = null;
    }
    ScrollTrigger.getAll().forEach((st) => st.kill(true));

    ditherButtons?.destroy();
    ditherButtons = null;

    if (hiwTrack) gsap.set(hiwTrack, { clearProps: 'transform' });
    if (hiwPin) gsap.set(hiwPin, { clearProps: 'all' });
    document
      .querySelectorAll(
        '[data-hiw-part], [data-hiw-num], [data-hiw-title], [data-hiw-desc], [data-hiw-rule], [data-hiw-copy], [data-hiw-art], [data-hiw-draw]',
      )
      .forEach((el) => {
        if (el instanceof SVGElement) el.removeAttribute('transform');
        gsap.set(el, { clearProps: 'transform,clipPath,opacity,strokeDashoffset' });
      });

    const rulerWipe = document.querySelector('[data-hiw-part="ruler-wipe"]');
    if (rulerWipe instanceof SVGElement) rulerWipe.setAttribute('width', '736');
    const winnerWipe = document.querySelector('[data-hiw-part="winner-wipe"]');
    if (winnerWipe instanceof SVGElement) winnerWipe.setAttribute('width', '180');
    const revertWipe = document.querySelector('[data-hiw-part="revert-wipe"]');
    if (revertWipe instanceof SVGElement) revertWipe.setAttribute('width', '246');

    hiwSlides = [];
    band2Pinned = false;
    band2Progress = 0;
    lastHiwSlide = -1;
    lastFillValues = [0, 0, 0, 0];
    if (hiwBand) hiwBand.dataset.hiwPinned = 'false';
    updateUi(0);
  }

  function build(): void {
    destroy();
    queryDom();
    if (!deps.shouldPin() || !hiwPin || !hiwTrack || !hiwViewport) {
      band2Pinned = false;
      if (hiwBand) hiwBand.dataset.hiwPinned = 'false';
      return;
    }

    band2Pinned = true;
    if (hiwBand) hiwBand.dataset.hiwPinned = 'true';

    const pinEl = hiwPin;
    const viewport = hiwViewport;
    const track = hiwTrack;

    hiwSlides = Array.from(track.querySelectorAll<HTMLElement>('.hiw-slide')).map((slide) => {
      const parts: Record<string, Element> = {};
      slide.querySelectorAll('[data-hiw-part]').forEach((el) => {
        const key = el.getAttribute('data-hiw-part');
        if (key) parts[key] = el;
      });
      return {
        rule: slide.querySelector<HTMLElement>('[data-hiw-rule]'),
        num: slide.querySelector<HTMLElement>('[data-hiw-num]'),
        title: slide.querySelector<HTMLElement>('[data-hiw-title]'),
        desc: slide.querySelector<HTMLElement>('[data-hiw-desc]'),
        art: slide.querySelector<HTMLElement>('[data-hiw-art]'),
        drawEls: Array.from(slide.querySelectorAll<SVGGeometryElement>('[data-hiw-draw]')),
        parts,
      };
    });

    ditherButtons = createDitherButtons(hiwJumpBtns, deps.isReduced);

    const totalDist = () => Math.max(1, (HIW_SLIDE_COUNT - 1) * viewport.clientWidth);
    const tl = gsap.timeline({
      scrollTrigger: {
        id: 'hiw-horizontal-reel',
        trigger: pinEl,
        start: () => `top top+=${deps.getHeaderH()}`,
        end: () =>
          `+=${Math.round(window.innerWidth * (MOTION_CONFIG.band2.slideScrollVw / 100) * (HIW_SLIDE_COUNT - 1))}`,
        pin: true,
        scrub: true,
        invalidateOnRefresh: true,
        anticipatePin: 1,
        onUpdate: (self) => updateUi(self.progress),
      },
    });

    tl.to(track, {
      x: () => -totalDist(),
      ease: 'none',
      duration: 1,
    });

    hiwTimeline = tl;
    hiwMainSt = tl.scrollTrigger || null;
  }

  function measure(): void {
    if (!band2Pinned) return;
    ditherButtons?.measure();
    updateUi(band2Progress);
  }

  function tick(dtSec: number): void {
    if (!band2Pinned || deps.isReduced()) return;
    ditherButtons?.tickHover(dtSec);
  }

  function onLenisScroll(scrollY: number, velocity: number): void {
    if (
      band2Pinned &&
      hiwMainSt &&
      !isSnapping &&
      !deps.getIsPointerDown() &&
      Date.now() >= deps.getManualJumpUntil() &&
      Date.now() - deps.getLastUserScrollAt() < 1800 &&
      scrollY > hiwMainSt.start &&
      scrollY < hiwMainSt.end &&
      (Math.abs(velocity) >= MOTION_CONFIG.band2.snapMaxVelocity || snapTimer === 0)
    ) {
      scheduleSnap();
    }
  }

  function jumpToSlide(index: number): void {
    clearSnapTimers();
    const lenis = deps.getLenis();
    const idx = clamp(index, 0, HIW_SLIDE_COUNT - 1);
    deps.setManualJumpUntil(Date.now() + 900);

    if (band2Pinned && hiwMainSt) {
      const y = hiwMainSt.start + (hiwMainSt.end - hiwMainSt.start) * HIW_ANCHORS[idx];
      if (lenis) {
        lenis.scrollTo(y, {
          duration: MOTION_CONFIG.band2.jumpScrollDurationSec,
          easing: easeOutCubic,
        });
      } else {
        window.scrollTo({ top: y, behavior: 'auto' });
      }
      return;
    }

    const slide = document.getElementById(`hiw-slide-${idx}`);
    if (slide) {
      if (lenis) lenis.scrollTo(slide, { offset: -deps.getHeaderH() });
      else slide.scrollIntoView({ behavior: 'auto', block: 'start' });
    }
  }

  function getDebug(): HiwDebugSnapshot {
    const vals = ditherButtons ? ditherButtons.getScrollFills() : lastFillValues;
    return {
      band2Pinned,
      band2Start: hiwMainSt ? Math.round(hiwMainSt.start) : 0,
      band2End: hiwMainSt ? Math.round(hiwMainSt.end) : 0,
      band2Progress: Number(band2Progress.toFixed(4)),
      hiwAnchors: HIW_ANCHORS.map((n) => Number(n.toFixed(5))),
      jumpFills: vals.map((v) => `${Math.round(v * 100)}%`),
      jumpFillValues: vals,
      hiwSnapActive: isSnapping,
      activeSlide,
    };
  }

  return {
    build,
    destroy,
    measure,
    tick,
    onLenisScroll,
    clearSnapTimers,
    jumpToSlide,
    getDebug,
  };
}
