/**
 * Single-engine `/` motion runtime (ADR 0011 + #154 + #166).
 * Strict boundary: imported ONLY from `web/src/pages/index.astro` (zero bytes on `/docs/`).
 * - GSAP 3.15.1 (core + ScrollTrigger ONLY) + Lenis 1.3.32
 * - Single gsap.ticker loop (lagSmoothing(0)), zero internal rAF in conduitEngine
 * - Zero layout reads inside scroll/ticker hot paths (cached in measureAll)
 * - Full lenis.destroy() + ScrollTrigger revert on STILL / <1024px / h<600px
 */

import gsap from 'gsap';
import { ScrollTrigger } from 'gsap/ScrollTrigger';
import Lenis from 'lenis';
import { createConduitEngine, type ConduitEngine } from './conduitEngine';
import { observeButtons } from './heroGeometry';
import { createHeroScrollController, type HeroScrollController } from './heroScroll';
import { MOTION_CONFIG } from './motionConfig';

gsap.registerPlugin(ScrollTrigger);

const SLIDE_COUNT = 4;
const B2_DWELL = MOTION_CONFIG.band2.dwellUnits;
const B2_TRAVEL = MOTION_CONFIG.band2.travelUnits;
const B2_EXIT = MOTION_CONFIG.band2.exitDwellUnits;
const B2_STEP = B2_DWELL + B2_TRAVEL;
const B2_TOTAL = (SLIDE_COUNT - 1) * B2_STEP + B2_EXIT;
const HIW_ANCHORS = [0, 1, 2, 3].map((i) => (i * B2_STEP) / B2_TOTAL);
// Flip active counter/underline as the incoming slide lands and the preceding dither fill completes.
const HIW_SWITCH_POINTS = [1, 2, 3].map((i) => Math.max(0, HIW_ANCHORS[i] - 0.015));
const HIW_RANGES: readonly [number, number][] = [
  [0, HIW_ANCHORS[1]],
  [HIW_ANCHORS[1], HIW_ANCHORS[2]],
  [HIW_ANCHORS[2], HIW_ANCHORS[3]],
  [HIW_ANCHORS[3], 1],
];

const SCROLL_KEYS = new Set(['ArrowDown', 'ArrowUp', 'PageDown', 'PageUp', ' ', 'Spacebar']);

interface CachedSection {
  top: number;
  bottom: number;
  polarity: string;
  code: string;
  label: string;
}

interface HiwSlideCache {
  num: HTMLElement | null;
  copy: HTMLElement | null;
  drawEls: SVGGeometryElement[];
  parts: Record<string, Element>;
}

export interface MotionScrollState {
  scroll: number;
  velocity: number;
  progress: number;
  maxScroll: number;
  isLenisActive: boolean;
}

const clamp = (n: number, lo: number, hi: number) => (n < lo ? lo : n > hi ? hi : n);
const easeOutCubic = (t: number) => 1 - Math.pow(1 - t, 3);
const root = () => document.documentElement;
const isReduced = () => root().dataset.motion === 'reduced';
const getTheme = () => (root().dataset.theme === 'dark' ? 'dark' : 'light');

function shouldPin(): boolean {
  return (
    !isReduced() &&
    window.innerWidth >= MOTION_CONFIG.pins.minViewportWidth &&
    window.innerHeight >= MOTION_CONFIG.pins.minViewportHeight
  );
}

let lenis: Lenis | null = null;
let conduitEngine: ConduitEngine | null = null;
let heroScroll: HeroScrollController | null = null;
let hiwTimeline: gsap.core.Timeline | null = null;
let hiwMainSt: ScrollTrigger | null = null;
let hiwSlides: HiwSlideCache[] = [];
let initialized = false;

let cachedHeaderH = 49;
let cachedMaxScroll = 1;
let cachedRailTravel = 0;
let cachedSections: CachedSection[] = [];
let cachedJumpBtnWidths: number[] = [];

let heroPinned = false;
let band2Pinned = false;
let heroProgress = 0;
let band2Progress = 0;
let activeSlide = 0;
let activeBand = '01 TOP';

let lastHeroP = -1;
let lastBandKey = '';
let lastHeaderMode = '';
let lastVernierPx = '';
let lastMobileScale = '';
let lastHiwSlide = -1;
let lastJumpDitherX: string[] = ['', '', '', ''];

let lastScrollY = 0;
let lastScrollDir = 1;
let lastUserScrollAt = 0;
let isPointerDown = false;
let isSnapping = false;
let manualJumpUntil = 0;
let snapTimer = 0;
let snapSafetyTimer = 0;

const domRefs = () => ({
  heroWrap: document.getElementById('top'),
  hiwBand: document.getElementById('how-it-works'),
  hiwPin: document.getElementById('hiwReelPin'),
  hiwViewport: document.querySelector<HTMLElement>('#hiwReelPin .hiw-viewport'),
  hiwTrack: document.getElementById('hiwTrack'),
  hiwCounter: document.getElementById('hiwCounter'),
  hiwJumpBtns: Array.from(
    document.querySelectorAll<HTMLElement>('#hiwInstrumentBar [data-hiw-jump]'),
  ),
  hiwJumpFills: Array.from(
    document.querySelectorAll<HTMLElement>('#hiwInstrumentBar .hiw-jump-fill'),
  ),
  header: document.querySelector<HTMLElement>('.lm-header'),
  navBandCode: document.getElementById('navBandCode'),
  navBandLabel: document.getElementById('navBandLabel'),
  ticks: Array.from(document.querySelectorAll<HTMLElement>('.lm-tick')),
  vernier: document.getElementById('navVernier'),
  rail: document.querySelector<HTMLElement>('.lm-rail'),
  mobileBar: document.getElementById('navMobileProgress'),
});

let dom = domRefs();

function clearSnapTimers(): void {
  window.clearTimeout(snapTimer);
  snapTimer = 0;
  window.clearTimeout(snapSafetyTimer);
  snapSafetyTimer = 0;
  isSnapping = false;
}

function setSvgRotate(el: Element | null | undefined, deg: number, cx: number, cy: number): void {
  if (el instanceof SVGElement) {
    el.setAttribute('transform', `rotate(${deg.toFixed(1)} ${cx} ${cy})`);
  }
}

function setTransform(el: Element | null | undefined, value: string): void {
  if (el instanceof HTMLElement || el instanceof SVGElement) {
    el.style.transform = value;
  }
}

function setDrawEls(drawEls: SVGGeometryElement[], dashOffset: number): void {
  const val = dashOffset <= 0.05 ? '0' : dashOffset >= 99.95 ? '100' : dashOffset.toFixed(1);
  for (let i = 0; i < drawEls.length; i++) {
    drawEls[i].style.strokeDashoffset = val;
  }
}

function updateSlideChoreography(p: number): void {
  if (!band2Pinned || hiwSlides.length < SLIDE_COUNT) return;
  const u = p * B2_TOTAL;

  // Slide 01 · SCAN
  {
    const s = hiwSlides[0];
    const exit = clamp((u - B2_DWELL) / B2_TRAVEL, 0, 1);
    const vinylT = clamp(u / B2_DWELL, 0, 1);
    setTransform(s.parts['folder-0'], `translate3d(0, ${Math.round(-12 * exit)}px, 0)`);
    setTransform(s.parts['folder-1'], 'translate3d(0, 0, 0)');
    setTransform(s.parts['folder-2'], `translate3d(0, ${Math.round(12 * exit)}px, 0)`);
    setSvgRotate(s.parts['vinyl'], -18 + 18 * vinylT, 390, 310);
    setDrawEls(s.drawEls, 0);
  }

  // Slide 02 · AUDIO
  {
    const s = hiwSlides[1];
    const arrive = clamp((u - B2_DWELL) / B2_TRAVEL, 0, 1);
    const dwell = clamp((u - B2_STEP) / B2_DWELL, 0, 1);
    const travelOut = clamp((u - (B2_STEP + B2_DWELL)) / B2_TRAVEL, 0, 1);
    const eArr = easeOutCubic(arrive);
    setTransform(s.num, `translate3d(${Math.round(22 * (1 - eArr))}px, 0, 0)`);
    setTransform(s.copy, `translate3d(0, ${Math.round(14 * (1 - eArr))}px, 0)`);
    setDrawEls(s.drawEls, 100 * (1 - clamp((arrive - 0.15) / 0.75, 0, 1)));
    const shift = Math.round(-20 + 40 * (0.5 * dwell + 0.5 * travelOut));
    setTransform(s.parts['bracket-top'], `translate3d(${shift}px, 0, 0)`);
    setTransform(s.parts['bracket-bot'], `translate3d(${-shift}px, 0, 0)`);
  }

  // Slide 03 · ATOMIC
  {
    const s = hiwSlides[2];
    const arrive = clamp((u - (B2_STEP + B2_DWELL)) / B2_TRAVEL, 0, 1);
    const dwell = clamp((u - 2 * B2_STEP) / B2_DWELL, 0, 1);
    const eArr = easeOutCubic(arrive);
    const eDw = easeOutCubic(dwell);
    setTransform(s.num, `translate3d(${Math.round(22 * (1 - eArr))}px, 0, 0)`);
    setTransform(s.copy, `translate3d(0, ${Math.round(14 * (1 - eArr))}px, 0)`);
    setDrawEls(s.drawEls, 100 * (1 - clamp((arrive - 0.15) / 0.85, 0, 1)));
    setTransform(s.parts['staged'], `translate3d(${Math.round(18 * eDw)}px, 0, 0)`);
    setSvgRotate(s.parts['fulcrum'], -45 + 45 * eDw, 296, 126);
    setTransform(s.parts['trash'], `translate3d(0, ${Math.round(10 * (1 - eDw))}px, 0)`);
  }

  // Slide 04 · HYGIENE
  {
    const s = hiwSlides[3];
    const arrive = clamp((u - (2 * B2_STEP + B2_DWELL)) / B2_TRAVEL, 0, 1);
    const dwell = clamp((u - 3 * B2_STEP) / B2_EXIT, 0, 1);
    const eArr = easeOutCubic(arrive);
    const eDw = easeOutCubic(dwell);
    setTransform(s.num, `translate3d(${Math.round(22 * (1 - eArr))}px, 0, 0)`);
    setTransform(s.copy, `translate3d(0, ${Math.round(14 * (1 - eArr))}px, 0)`);
    setDrawEls(s.drawEls, 100 * (1 - clamp((arrive - 0.1) / 0.85, 0, 1)));
    setTransform(s.parts['winner-label'], `translate3d(${Math.round(-10 * (1 - eDw))}px, 0, 0)`);
    setTransform(s.parts['revert'], `translate3d(0, ${Math.round(14 * (1 - eDw))}px, 0)`);
  }
}

function updateHiwUi(p: number): void {
  band2Progress = clamp(p, 0, 1);

  for (let i = 0; i < dom.hiwJumpFills.length; i++) {
    const [r0, r1] = HIW_RANGES[i];
    const fill = clamp((band2Progress - r0) / Math.max(0.001, r1 - r0), 0, 1);
    const btnW = cachedJumpBtnWidths[i] || 90;
    const xPx = `${(-192 + fill * (btnW + 32)).toFixed(1)}px`;
    if (xPx !== lastJumpDitherX[i]) {
      lastJumpDitherX[i] = xPx;
      dom.hiwJumpFills[i].style.setProperty('--dither-x', xPx);
    }
    const btn = dom.hiwJumpBtns[i];
    if (btn) btn.classList.toggle('is-filled', fill >= 0.995);
  }

  let idx = 0;
  for (let i = 0; i < HIW_SWITCH_POINTS.length; i++) {
    if (band2Progress >= HIW_SWITCH_POINTS[i]) idx = i + 1;
  }
  activeSlide = idx;
  if (idx !== lastHiwSlide) {
    lastHiwSlide = idx;
    if (dom.hiwCounter) {
      dom.hiwCounter.textContent = `${String(idx + 1).padStart(2, '0')} / ${String(SLIDE_COUNT).padStart(2, '0')}`;
    }
    dom.hiwJumpBtns.forEach((btn, i) => {
      const active = i === idx;
      btn.classList.toggle('is-active', active);
      if (active) btn.setAttribute('aria-current', 'true');
      else btn.removeAttribute('aria-current');
    });
  }

  updateSlideChoreography(band2Progress);
}

function attemptHiwSnap(): void {
  snapTimer = 0;
  if (
    !band2Pinned ||
    !lenis ||
    isReduced() ||
    !hiwMainSt ||
    isPointerDown ||
    isSnapping ||
    Date.now() < manualJumpUntil
  ) {
    return;
  }
  if (Math.abs(lenis.velocity) >= 1.2) {
    snapTimer = window.setTimeout(attemptHiwSnap, 60);
    return;
  }
  const span = Math.max(1, hiwMainSt.end - hiwMainSt.start);
  const p = clamp((lenis.scroll - hiwMainSt.start) / span, 0, 1);

  // Never yank back once the user has reached Slide 04 / is exiting toward Band 3.
  if (p >= HIW_ANCHORS[SLIDE_COUNT - 1]) return;

  let targetAnchor: number | null = null;
  for (let i = 0; i < SLIDE_COUNT - 1; i++) {
    const a = HIW_ANCHORS[i];
    const b = HIW_ANCHORS[i + 1];
    if (p >= a && p < b) {
      if (Math.abs(p - a) <= 0.004 || Math.abs(p - b) <= 0.004) return;
      const frac = (p - a) / (b - a);
      const bias = MOTION_CONFIG.band2.snapForwardBias;
      if (frac <= 0.12) targetAnchor = a;
      else if (frac >= 0.88) targetAnchor = b;
      else if (lastScrollDir >= 0) targetAnchor = frac >= bias ? b : a;
      else targetAnchor = frac <= 1 - bias ? a : b;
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
    easing: (t) => 1 - Math.pow(1 - t, 3),
    lock: false,
    onComplete: () => {
      window.clearTimeout(snapSafetyTimer);
      snapSafetyTimer = 0;
      isSnapping = false;
    },
  });
}

function scheduleHiwSnap(): void {
  window.clearTimeout(snapTimer);
  snapTimer = window.setTimeout(attemptHiwSnap, MOTION_CONFIG.band2.snapIdleMs);
}

function syncHeaderChrome(scrollY: number): void {
  if (!dom.header) return;
  const probeY = scrollY + cachedHeaderH + 2;
  const hm = heroScroll?.getMetrics();

  let polarity = 'mono';
  let code = '01';
  let label = 'TOP';

  if (
    heroPinned &&
    hm &&
    heroProgress >= MOTION_CONFIG.band2.cobaltFlipHeroProgress &&
    scrollY < hm.heroTop + hm.heroTravel + hm.stageH
  ) {
    polarity = 'cobalt';
    code = '02';
    label = 'HOW';
  } else {
    let matched: CachedSection | null = null;
    for (let i = 0; i < cachedSections.length; i++) {
      const sec = cachedSections[i];
      if (sec.top <= probeY && sec.bottom > probeY) {
        matched = sec;
        break;
      }
    }
    if (!matched && cachedSections.length) {
      matched =
        probeY >= cachedSections[cachedSections.length - 1].top
          ? cachedSections[cachedSections.length - 1]
          : cachedSections[0];
    }
    if (matched) {
      polarity = matched.polarity;
      code = matched.code;
      label = matched.label;
    }
  }

  if (polarity !== lastHeaderMode) {
    lastHeaderMode = polarity;
    dom.header.dataset.hdrMode = polarity;
  }

  const bandKey = `${code} ${label}`;
  if (bandKey !== lastBandKey) {
    lastBandKey = bandKey;
    activeBand = bandKey;
    if (dom.navBandCode) dom.navBandCode.textContent = code;
    if (dom.navBandLabel) dom.navBandLabel.textContent = label;
    const idx = Math.max(0, Number(code) - 1);
    dom.ticks.forEach((t, i) => t.classList.toggle('is-current', i === idx));
  }

  const totalBands = Math.max(1, cachedSections.length - 1);
  let bandIdx = Math.max(0, Number(code) - 1);
  let localP = 0;

  if (heroPinned && hm && hm.heroTravel > 0 && scrollY < hm.heroTop + hm.heroTravel + hm.stageH) {
    const flip = MOTION_CONFIG.band2.cobaltFlipHeroProgress;
    if (heroProgress < flip) {
      bandIdx = 0;
      localP = clamp(heroProgress / Math.max(0.01, flip), 0, 1);
    } else {
      bandIdx = 1;
      localP = clamp(((heroProgress - flip) / Math.max(0.01, 1 - flip)) * 0.2, 0, 0.2);
    }
  } else if (band2Pinned && hiwMainSt && scrollY >= hiwMainSt.start && scrollY <= hiwMainSt.end) {
    bandIdx = 1;
    localP = 0.2 + 0.8 * band2Progress;
  } else {
    const sec = cachedSections[bandIdx];
    if (sec) {
      localP = clamp((probeY - sec.top) / Math.max(1, sec.bottom - sec.top), 0, 1);
    }
  }

  const bandFrac = clamp((bandIdx + localP) / totalBands, 0, 1);
  if (dom.vernier) {
    const px = `${(bandFrac * cachedRailTravel).toFixed(1)}px`;
    if (px !== lastVernierPx) {
      lastVernierPx = px;
      dom.vernier.style.transform = `translateX(${px})`;
    }
  }
  const pageFrac = clamp(scrollY / cachedMaxScroll, 0, 1);
  if (dom.mobileBar) {
    const sc = pageFrac.toFixed(4);
    if (sc !== lastMobileScale) {
      lastMobileScale = sc;
      dom.mobileBar.style.transform = `scaleX(${sc})`;
    }
  }
}

function measureAll(): void {
  const scrollY = window.scrollY;
  cachedHeaderH = parseFloat(getComputedStyle(root()).getPropertyValue('--header-h')) || 49;
  cachedMaxScroll = Math.max(1, document.documentElement.scrollHeight - window.innerHeight);
  cachedRailTravel = dom.rail ? Math.max(0, dom.rail.clientWidth - 36 - 2) : 0;
  cachedJumpBtnWidths = dom.hiwJumpBtns.map((btn) => btn.offsetWidth);

  heroPinned = shouldPin();
  root().dataset.heroPinned = String(heroPinned);
  if (dom.heroWrap) dom.heroWrap.dataset.heroPinned = String(heroPinned);

  heroScroll?.measure(scrollY, cachedHeaderH, heroPinned);

  cachedSections = Array.from(
    document.querySelectorAll<HTMLElement>('[data-section-polarity]'),
  ).map((el) => {
    const r = el.getBoundingClientRect();
    return {
      top: r.top + scrollY,
      bottom: r.bottom + scrollY,
      polarity: el.dataset.sectionPolarity || 'mono',
      code: el.dataset.bandCode || '01',
      label: el.dataset.bandLabel || 'TOP',
    };
  });

  if (band2Pinned) {
    lastJumpDitherX = ['', '', '', ''];
    updateHiwUi(band2Progress);
  }
}

function onLenisScroll(e: { scroll: number; velocity: number }): void {
  const delta = e.scroll - lastScrollY;
  if (Math.abs(delta) > 0.25) {
    lastScrollDir = delta > 0 ? 1 : -1;
  } else if (Math.abs(e.velocity) > 0.05) {
    lastScrollDir = e.velocity > 0 ? 1 : -1;
  }
  lastScrollY = e.scroll;

  ScrollTrigger.update();

  // Only magnetically settle user-initiated scrolling; reset debounce only while moving fast
  // so Lenis's long < 1.2 px/frame coast tail doesn't stall the snap for > 1s.
  if (
    band2Pinned &&
    hiwMainSt &&
    !isSnapping &&
    !isPointerDown &&
    Date.now() >= manualJumpUntil &&
    Date.now() - lastUserScrollAt < 1800 &&
    e.scroll > hiwMainSt.start &&
    e.scroll < hiwMainSt.end &&
    (Math.abs(e.velocity) >= 1.2 || snapTimer === 0)
  ) {
    scheduleHiwSnap();
  }
}

function createLenis(): void {
  if (lenis || isReduced()) return;
  lenis = new Lenis({
    lerp: MOTION_CONFIG.lenis.lerp,
    wheelMultiplier: MOTION_CONFIG.lenis.wheelMultiplier,
    touchMultiplier: MOTION_CONFIG.lenis.touchMultiplier,
    smoothWheel: MOTION_CONFIG.lenis.smoothWheel,
    syncTouch: MOTION_CONFIG.lenis.syncTouch,
    autoRaf: false,
  });
  lastScrollY = lenis.scroll;
  lenis.on('scroll', onLenisScroll);
}

function destroyLenis(): void {
  clearSnapTimers();
  if (!lenis) return;
  lenis.off('scroll', onLenisScroll);
  lenis.destroy();
  lenis = null;
}

function destroyHiwPin(): void {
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

  if (dom.hiwTrack) gsap.set(dom.hiwTrack, { clearProps: 'transform' });
  if (dom.hiwPin) gsap.set(dom.hiwPin, { clearProps: 'all' });
  document
    .querySelectorAll('[data-hiw-part], [data-hiw-num], [data-hiw-copy], [data-hiw-draw]')
    .forEach((el) => {
      if (el instanceof SVGElement) el.removeAttribute('transform');
      gsap.set(el, { clearProps: 'transform,opacity,strokeDashoffset' });
    });
  hiwSlides = [];
  band2Pinned = false;
  band2Progress = 0;
  lastHiwSlide = -1;
  lastJumpDitherX = ['', '', '', ''];
  if (dom.hiwBand) dom.hiwBand.dataset.hiwPinned = 'false';
  updateHiwUi(0);
}

function buildHiwPin(): void {
  destroyHiwPin();
  if (!shouldPin() || !dom.hiwPin || !dom.hiwTrack || !dom.hiwViewport) {
    band2Pinned = false;
    if (dom.hiwBand) dom.hiwBand.dataset.hiwPinned = 'false';
    return;
  }

  band2Pinned = true;
  if (dom.hiwBand) dom.hiwBand.dataset.hiwPinned = 'true';

  const track = dom.hiwTrack;
  const viewport = dom.hiwViewport;
  const pinEl = dom.hiwPin;

  hiwSlides = Array.from(track.querySelectorAll<HTMLElement>('.hiw-slide')).map((slide) => {
    const parts: Record<string, Element> = {};
    slide.querySelectorAll('[data-hiw-part]').forEach((el) => {
      const key = el.getAttribute('data-hiw-part');
      if (key) parts[key] = el;
    });
    return {
      num: slide.querySelector<HTMLElement>('[data-hiw-num]'),
      copy: slide.querySelector<HTMLElement>('[data-hiw-copy]'),
      drawEls: Array.from(slide.querySelectorAll<SVGGeometryElement>('[data-hiw-draw]')),
      parts,
    };
  });

  const tl = gsap.timeline({
    scrollTrigger: {
      id: 'hiw-horizontal-reel',
      trigger: pinEl,
      start: () => `top top+=${cachedHeaderH}`,
      end: () =>
        `+=${Math.round(window.innerWidth * (MOTION_CONFIG.band2.slideScrollVw / 100) * B2_TOTAL)}`,
      pin: true,
      scrub: true,
      invalidateOnRefresh: true,
      anticipatePin: 1,
      onUpdate: (self) => updateHiwUi(self.progress),
    },
  });

  for (let i = 0; i < SLIDE_COUNT - 1; i++) {
    tl.fromTo(
      track,
      { x: () => -i * viewport.clientWidth },
      {
        x: () => -(i + 1) * viewport.clientWidth,
        duration: B2_TRAVEL,
        ease: 'power2.inOut',
        immediateRender: i === 0,
      },
      i * B2_STEP + B2_DWELL,
    );
  }
  tl.to({}, { duration: B2_EXIT }, (SLIDE_COUNT - 1) * B2_STEP);

  hiwTimeline = tl;
  hiwMainSt = tl.scrollTrigger || null;
}

function syncVisuals(force = false): void {
  const scrollY = lenis ? lenis.scroll : window.scrollY;
  const hm = heroScroll?.getMetrics();
  const p =
    heroPinned && hm && hm.heroTravel > 0 ? clamp((scrollY - hm.heroTop) / hm.heroTravel, 0, 1) : 0;
  heroProgress = p;

  if (force || Math.abs(p - lastHeroP) > 0.0002) {
    lastHeroP = p;
    heroScroll?.apply(p, heroPinned);
  }
  syncHeaderChrome(scrollY);
}

function onTick(timeSec: number): void {
  if (lenis) lenis.raf(timeSec * 1000);
  syncVisuals(false);
  if (conduitEngine && !isReduced()) conduitEngine.tick(performance.now());
}

function rebuildPipeline(): void {
  const pinNow = shouldPin();
  if (isReduced()) {
    destroyLenis();
    destroyHiwPin();
    heroPinned = false;
    root().dataset.heroPinned = 'false';
    if (dom.heroWrap) dom.heroWrap.dataset.heroPinned = 'false';
    heroScroll?.clear();
    conduitEngine?.start();
    measureAll();
    syncVisuals(true);
    return;
  }

  createLenis();
  cachedHeaderH = parseFloat(getComputedStyle(root()).getPropertyValue('--header-h')) || 49;
  if (pinNow) buildHiwPin();
  else destroyHiwPin();
  ScrollTrigger.refresh();
  measureAll();
  conduitEngine?.start();
  syncVisuals(true);
}

function wireUserGestureListeners(): void {
  const markUserGesture = () => {
    lastUserScrollAt = Date.now();
    if (isSnapping) clearSnapTimers();
  };
  window.addEventListener('wheel', markUserGesture, { passive: true });
  window.addEventListener('touchstart', markUserGesture, { passive: true });
  window.addEventListener('touchmove', markUserGesture, { passive: true });
  window.addEventListener('keydown', (e) => {
    if (SCROLL_KEYS.has(e.key)) markUserGesture();
  });
  window.addEventListener(
    'pointerdown',
    () => {
      isPointerDown = true;
      if (isSnapping) clearSnapTimers();
    },
    { passive: true },
  );
  window.addEventListener(
    'pointerup',
    () => {
      isPointerDown = false;
    },
    { passive: true },
  );
  window.addEventListener('pointercancel', () => {
    isPointerDown = false;
  });
}

function wireAnchors(): void {
  document.addEventListener('click', (e) => {
    const targetEl = e.target as Element | null;
    if (!targetEl) return;

    const jumpBtn = targetEl.closest<HTMLElement>('[data-hiw-jump]');
    if (jumpBtn) {
      e.preventDefault();
      clearSnapTimers();
      manualJumpUntil = Date.now() + 900;
      const idx = clamp(Number(jumpBtn.dataset.hiwJump || '0'), 0, SLIDE_COUNT - 1);
      if (band2Pinned && hiwMainSt) {
        const y = hiwMainSt.start + (hiwMainSt.end - hiwMainSt.start) * HIW_ANCHORS[idx];
        if (lenis) lenis.scrollTo(y);
        else window.scrollTo({ top: y, behavior: 'auto' });
      } else {
        const slide = document.getElementById(`hiw-slide-${idx}`);
        if (slide) {
          if (lenis) lenis.scrollTo(slide, { offset: -cachedHeaderH });
          else slide.scrollIntoView({ behavior: 'auto', block: 'start' });
        }
      }
      return;
    }

    const link = targetEl.closest<HTMLAnchorElement>(
      'a[href="#top"], a[href="#how-it-works"], a[href="#sync"], a[href="#tui"], a[href="#install"], a[href="#faq"], a[href="#get-lomus"]',
    );
    const href = link?.getAttribute('href');
    if (!href) return;

    e.preventDefault();
    clearSnapTimers();
    manualJumpUntil = Date.now() + 900;
    if (href === '#top') {
      if (lenis) lenis.scrollTo(0);
      else window.scrollTo({ top: 0, behavior: 'auto' });
      return;
    }
    const hm = heroScroll?.getMetrics();
    if (href === '#how-it-works' && heroPinned && hm && hm.heroTravel > 0) {
      const y = hm.heroTop + hm.heroTravel;
      if (lenis) lenis.scrollTo(y);
      else window.scrollTo({ top: y, behavior: 'auto' });
      return;
    }
    const sec = document.querySelector<HTMLElement>(href);
    if (!sec) return;
    if (lenis) lenis.scrollTo(sec, { offset: -cachedHeaderH });
    else {
      const y = Math.max(0, sec.getBoundingClientRect().top + window.scrollY - cachedHeaderH);
      window.scrollTo({ top: y, behavior: 'auto' });
    }
  });
}

export function getMotionScrollState(): MotionScrollState {
  const scroll = lenis ? lenis.scroll : window.scrollY;
  return {
    scroll,
    velocity: lenis ? lenis.velocity : 0,
    progress: clamp(scroll / cachedMaxScroll, 0, 1),
    maxScroll: cachedMaxScroll,
    isLenisActive: lenis !== null,
  };
}

function getTelemetrySnapshot() {
  const hm = heroScroll?.getMetrics();
  const portalSvg = document.getElementById('varCPortalSvg');
  const portalRect = document.getElementById('varCPortalRect');
  return {
    lenisActive: lenis !== null,
    htmlHasLenis: root().classList.contains('lenis'),
    scrollProgress: Number(heroProgress.toFixed(4)),
    heroPinned,
    heroTop: hm ? Math.round(hm.heroTop) : 0,
    heroTravel: hm ? Math.round(hm.heroTravel) : 0,
    band2Pinned,
    band2Start: hiwMainSt ? Math.round(hiwMainSt.start) : 0,
    band2End: hiwMainSt ? Math.round(hiwMainSt.end) : 0,
    band2Progress: Number(band2Progress.toFixed(4)),
    hiwAnchors: HIW_ANCHORS.map((n) => Number(n.toFixed(5))),
    jumpFills: dom.hiwJumpFills.map((el) => el.style.getPropertyValue('--dither-x') || '-192px'),
    hiwSnapActive: isSnapping,
    activeSlide,
    activeBand,
    headerMode: dom.header?.dataset.hdrMode || 'mono',
    pinSpacerCount: document.querySelectorAll('.pin-spacer').length,
    motionState: getMotionScrollState(),
    conduit: conduitEngine ? conduitEngine.getDebug() : null,
    pinch: hm ? { ...hm.pinch } : null,
    portalOpacity: portalSvg ? portalSvg.style.opacity : '0',
    portalRect: portalRect
      ? {
          x: Number(portalRect.getAttribute('x') || 0),
          y: Number(portalRect.getAttribute('y') || 0),
          width: Number(portalRect.getAttribute('width') || 0),
          height: Number(portalRect.getAttribute('height') || 0),
          rx: Number(portalRect.getAttribute('rx') || 0),
          fill: portalRect.getAttribute('fill'),
        }
      : null,
  };
}

export function initMotion(): void {
  if (initialized) return;
  initialized = true;

  root().dataset.scrollDriver = 'motion';
  dom = domRefs();
  observeButtons(document);

  heroScroll = createHeroScrollController(
    {
      heroWrap: document.getElementById('top'),
      heroSticky: document.getElementById('heroSticky'),
      matrixBand: document.getElementById('varCMatrixBand'),
      heroGrid: document.getElementById('heroGrid'),
      nonPinchCells: Array.from(
        document.querySelectorAll<HTMLElement>('#heroGrid .m4-cell:not([data-tile-idx="9"])'),
      ),
      pinchCell: document.querySelector<HTMLElement>('#heroGrid .m4-cell[data-tile-idx="9"]'),
      pinchNonBlockEls: Array.from(
        document.querySelectorAll(
          '#heroGrid .m4-cell[data-tile-idx="9"] svg > :not([data-pinch-block])',
        ),
      ),
      plateZoom: document.getElementById('varCPlateZoom'),
      varCH1: document.getElementById('varCH1'),
      varCDatumRail: document.getElementById('varCDatumRail'),
      portalSvg: document.getElementById('varCPortalSvg') as SVGSVGElement | null,
      portalRect: document.getElementById('varCPortalRect') as SVGRectElement | null,
      pinchBlock: document.querySelector('#heroGrid [data-pinch-block]'),
      heroScrollPct: document.getElementById('heroScrollPct'),
      band2Layer: document.getElementById('band-2-layer'),
      band2Content: document.getElementById('band2Content'),
      b2H2: document.getElementById('b2H2'),
      b2Lead: document.getElementById('b2Lead'),
      b2StripRule: document.getElementById('b2StripRule'),
      b2IndexItems: Array.from(
        document.querySelectorAll<HTMLElement>('#band2Content .b2-index-item'),
      ),
    },
    getTheme,
    isReduced,
  );

  const ambSvg = document.getElementById('amb-svg') as SVGSVGElement | null;
  if (ambSvg) {
    conduitEngine = createConduitEngine({
      svgEl: ambSvg,
      getGridTiles: () => {
        const list: Array<SVGSVGElement | null> = [];
        document.querySelectorAll<HTMLElement>('#heroGrid .m4-cell').forEach((cell) => {
          list[Number(cell.getAttribute('data-tile-idx'))] = cell.querySelector('svg');
        });
        return list;
      },
      isReduced,
      getScrollProgress: () => heroProgress,
      isPinned: () => heroPinned,
    });
  }

  Object.defineProperty(window, '__motionDebug', {
    configurable: true,
    get: () => getTelemetrySnapshot(),
  });
  Object.defineProperty(window, '__lomusHeroDebug', {
    configurable: true,
    get: () => {
      const snap = getTelemetrySnapshot();
      return { ...(snap.conduit || {}), ...snap };
    },
  });

  wireUserGestureListeners();
  wireAnchors();
  gsap.ticker.lagSmoothing(0);
  gsap.ticker.add(onTick);

  ScrollTrigger.addEventListener('refresh', () => {
    measureAll();
    syncVisuals(true);
  });
  document.addEventListener('lomus:themechange', () => heroScroll?.apply(heroProgress, heroPinned));
  document.addEventListener('lomus:motionchange', () => rebuildPipeline());

  let resizeTimer = 0;
  let lastPinEligible = shouldPin();
  window.addEventListener('resize', () => {
    window.clearTimeout(resizeTimer);
    resizeTimer = window.setTimeout(() => {
      const nextEligible = shouldPin();
      if (nextEligible !== lastPinEligible) {
        lastPinEligible = nextEligible;
        rebuildPipeline();
      } else {
        ScrollTrigger.refresh();
        measureAll();
        syncVisuals(true);
      }
    }, 80);
  });

  rebuildPipeline();
}
