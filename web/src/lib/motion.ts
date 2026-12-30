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

interface CachedSection {
  top: number;
  bottom: number;
  polarity: string;
  code: string;
  label: string;
}

export interface MotionScrollState {
  scroll: number;
  velocity: number;
  progress: number;
  maxScroll: number;
  isLenisActive: boolean;
}

const clamp = (n: number, lo: number, hi: number) => (n < lo ? lo : n > hi ? hi : n);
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
let hiwTween: gsap.core.Tween | null = null;
let hiwMainSt: ScrollTrigger | null = null;
let hiwChildTriggers: ScrollTrigger[] = [];
let initialized = false;

let cachedHeaderH = 49;
let cachedMaxScroll = 1;
let cachedRailTravel = 0;
let cachedSections: CachedSection[] = [];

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
let lastHiwScale = '';

const domRefs = () => ({
  heroWrap: document.getElementById('top'),
  hiwBand: document.getElementById('how-it-works'),
  hiwPin: document.getElementById('hiwReelPin'),
  hiwViewport: document.querySelector<HTMLElement>('#hiwReelPin .hiw-viewport'),
  hiwTrack: document.getElementById('hiwTrack'),
  hiwCounter: document.getElementById('hiwCounter'),
  hiwProgressFill: document.getElementById('hiwProgressFill'),
  hiwJumpBtns: Array.from(
    document.querySelectorAll<HTMLElement>('#hiwInstrumentBar [data-hiw-jump]'),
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

function updateHiwUi(p: number): void {
  band2Progress = clamp(p, 0, 1);
  const scaleStr = band2Progress.toFixed(4);
  if (dom.hiwProgressFill && scaleStr !== lastHiwScale) {
    lastHiwScale = scaleStr;
    dom.hiwProgressFill.style.transform = `scaleX(${scaleStr})`;
  }
  const idx = Math.min(SLIDE_COUNT - 1, Math.max(0, Math.floor(band2Progress * SLIDE_COUNT)));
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
}

function onLenisScroll(): void {
  ScrollTrigger.update();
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
  lenis.on('scroll', onLenisScroll);
}

function destroyLenis(): void {
  if (!lenis) return;
  lenis.off('scroll', onLenisScroll);
  lenis.destroy();
  lenis = null;
}

function destroyHiwPin(): void {
  hiwChildTriggers.forEach((st) => st.kill(true));
  hiwChildTriggers = [];
  if (hiwMainSt) {
    hiwMainSt.kill(true);
    hiwMainSt = null;
  }
  if (hiwTween) {
    hiwTween.kill();
    hiwTween = null;
  }
  ScrollTrigger.getAll().forEach((st) => st.kill(true));

  if (dom.hiwTrack) gsap.set(dom.hiwTrack, { clearProps: 'transform' });
  if (dom.hiwPin) gsap.set(dom.hiwPin, { clearProps: 'all' });
  document.querySelectorAll('[data-hiw-parallax], [data-hiw-draw]').forEach((el) => {
    gsap.set(el, { clearProps: 'transform,strokeDashoffset' });
  });
  band2Pinned = false;
  band2Progress = 0;
  lastHiwSlide = -1;
  lastHiwScale = '';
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

  hiwTween = gsap.to(track, {
    x: () => -Math.max(0, track.scrollWidth - viewport.clientWidth),
    ease: 'none',
    scrollTrigger: {
      id: 'hiw-horizontal-reel',
      trigger: pinEl,
      start: () => `top top+=${cachedHeaderH}`,
      end: () =>
        `+=${Math.round(window.innerWidth * (MOTION_CONFIG.pins.band2SlideScrollVw / 100) * (SLIDE_COUNT - 1))}`,
      pin: true,
      scrub: true,
      invalidateOnRefresh: true,
      anticipatePin: 1,
      onUpdate: (self) => updateHiwUi(self.progress),
    },
  });
  hiwMainSt = hiwTween.scrollTrigger || null;

  Array.from(track.querySelectorAll<HTMLElement>('.hiw-slide')).forEach((slide, idx) => {
    slide.querySelectorAll<SVGGElement>('[data-hiw-parallax]').forEach((grp) => {
      const delta = Number(grp.dataset.hiwParallax || '18');
      const tw = gsap.fromTo(
        grp,
        { x: -delta },
        {
          x: delta,
          ease: 'none',
          scrollTrigger: {
            trigger: slide,
            containerAnimation: hiwTween!,
            start: idx === 0 ? 'left left' : 'left right',
            end: 'right left',
            scrub: true,
          },
        },
      );
      if (tw.scrollTrigger) hiwChildTriggers.push(tw.scrollTrigger);
    });

    if (idx > 0) {
      slide.querySelectorAll<SVGGeometryElement>('[data-hiw-draw]').forEach((el) => {
        const tw = gsap.fromTo(
          el,
          { strokeDashoffset: 100 },
          {
            strokeDashoffset: 0,
            ease: 'none',
            scrollTrigger: {
              trigger: slide,
              containerAnimation: hiwTween!,
              start: 'left 92%',
              end: 'left 35%',
              scrub: true,
            },
          },
        );
        if (tw.scrollTrigger) hiwChildTriggers.push(tw.scrollTrigger);
      });
    }
  });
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
    heroScroll?.resetDivider(true);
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
  heroScroll?.resetDivider(!heroPinned || heroProgress >= MOTION_CONFIG.hero.seamUnfoldAt);
  conduitEngine?.start();
  syncVisuals(true);
}

function wireAnchors(): void {
  document.addEventListener('click', (e) => {
    const targetEl = e.target as Element | null;
    if (!targetEl) return;

    const jumpBtn = targetEl.closest<HTMLElement>('[data-hiw-jump]');
    if (jumpBtn) {
      e.preventDefault();
      const idx = clamp(Number(jumpBtn.dataset.hiwJump || '0'), 0, SLIDE_COUNT - 1);
      if (band2Pinned && hiwMainSt) {
        const y = hiwMainSt.start + (hiwMainSt.end - hiwMainSt.start) * (idx / (SLIDE_COUNT - 1));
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
    activeSlide,
    activeBand,
    headerMode: dom.header?.dataset.hdrMode || 'mono',
    dividerUnfolded: hm?.dividerUnfolded ?? false,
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
      heroGrid: document.getElementById('heroGrid'),
      nonPinchCells: Array.from(
        document.querySelectorAll<HTMLElement>('#heroGrid .m4-cell:not([data-tile-idx="9"])'),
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
