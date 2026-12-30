/**
 * Single-engine `/` motion runtime (ADR 0011 + #154 + #166).
 * Strict boundary: imported ONLY from `web/src/pages/index.astro` (zero bytes on `/docs/`).
 * - GSAP 3.15.1 (core + ScrollTrigger ONLY) + Lenis 1.3.32
 * - Single gsap.ticker loop (lagSmoothing(0)), zero internal rAF in conduitEngine or ditherButtons
 * - Zero layout reads inside scroll/ticker hot paths (cached in measureAll)
 * - Full lenis.destroy() + ScrollTrigger revert on STILL / <1024px / h<600px
 */

import gsap from 'gsap';
import { ScrollTrigger } from 'gsap/ScrollTrigger';
import Lenis from 'lenis';
import { createConduitEngine, type ConduitEngine } from './conduitEngine';
import { observeButtons } from './heroGeometry';
import { createHeroScrollController, type HeroScrollController } from './heroScroll';
import { createHiwScrollController, type HiwScrollController } from './hiwScroll';
import { MOTION_CONFIG } from './motionConfig';
import { initPatchBay } from './patchBay';
import { initRoughScrollPrompt, type RoughScrollPromptController } from './roughScrollPrompt';
import { createSpineConduit, type SpineConduitController } from './spineConduit';
import type { SyncMode, SyncRelayController } from './syncRelay';
import type { FooterM1Controller } from './footerM1';

gsap.registerPlugin(ScrollTrigger);

const SCROLL_KEYS = new Set(['ArrowDown', 'ArrowUp', 'PageDown', 'PageUp', ' ', 'Spacebar']);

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

const clamp = (n: number, lo: number, hi: number): number => (n < lo ? lo : n > hi ? hi : n);
const root = (): HTMLElement => document.documentElement;
const isReduced = (): boolean => root().dataset.motion === 'reduced';
const getTheme = (): 'light' | 'dark' => (root().dataset.theme === 'dark' ? 'dark' : 'light');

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
let hiwScroll: HiwScrollController | null = null;
let spineConduit: SpineConduitController | null = null;
let syncRelay: SyncRelayController | null = null;
let footerM1: FooterM1Controller | null = null;
let promptCtrl: RoughScrollPromptController | null = null;
let initialized = false;

let cachedHeaderH = 49;
let cachedMaxScroll = 1;
let cachedRailTravel = 0;
let cachedSections: CachedSection[] = [];
let cachedTuiTop = 0;
let cachedTuiTravel = 0;
let tuiPinned = false;
let activeTuiIdx = 0;
let pendingSyncMode: SyncMode = 'auto';

let heroPinned = false;
let heroProgress = 0;
let activeBand = '01 TOP';

let lastHeroP = -1;
let lastBandKey = '';
let lastHeaderMode = '';
let lastVernierPx = '';
let lastMobileScale = '';

let lastScrollY = 0;
let lastScrollDir = 1;
let lastUserScrollAt = 0;
let isPointerDown = false;
let manualJumpUntil = 0;

const domRefs = () => ({
  heroWrap: document.getElementById('top'),
  header: document.querySelector<HTMLElement>('.lm-header'),
  navBandCode: document.getElementById('navBandCode'),
  navBandLabel: document.getElementById('navBandLabel'),
  ticks: Array.from(document.querySelectorAll<HTMLElement>('.lm-tick')),
  vernier: document.getElementById('navVernier'),
  rail: document.querySelector<HTMLElement>('.lm-rail'),
  mobileBar: document.getElementById('navMobileProgress'),
});

let dom = domRefs();

function syncHeaderChrome(scrollY: number): void {
  if (!dom.header) return;
  const probeY = scrollY + cachedHeaderH + 2;
  const hm = heroScroll?.getMetrics();
  const hiwState = hiwScroll?.getDebug();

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
  } else if (
    hiwState?.band2Pinned &&
    scrollY >= hiwState.band2Start &&
    scrollY <= hiwState.band2End
  ) {
    bandIdx = 1;
    localP = 0.2 + 0.8 * hiwState.band2Progress;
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

  const tuiSec = document.getElementById('tui');
  tuiPinned = heroPinned;
  if (tuiSec) {
    tuiSec.dataset.tuiPinned = String(tuiPinned);
    const tr = tuiSec.getBoundingClientRect();
    cachedTuiTop = tr.top + scrollY;
    cachedTuiTravel = Math.max(0, tuiSec.offsetHeight - (window.innerHeight - cachedHeaderH));
  }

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

  hiwScroll?.measure();
  spineConduit?.updateConnectors();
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
  hiwScroll?.onLenisScroll(e.scroll, e.velocity);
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
  hiwScroll?.clearSnapTimers();
  if (!lenis) return;
  lenis.off('scroll', onLenisScroll);
  lenis.destroy();
  lenis = null;
}

function setTuiStep(idx: number): void {
  const tabs = document.querySelectorAll<HTMLButtonElement>('[data-tui-tab]');
  const panels = document.querySelectorAll<HTMLElement>('[data-tui-panel]');
  if (!tabs.length) return;
  const clamped = Math.max(0, Math.min(tabs.length - 1, idx));
  if (clamped === activeTuiIdx && tabs[clamped]?.getAttribute('aria-selected') === 'true') return;
  activeTuiIdx = clamped;
  tabs.forEach((t, i) => t.setAttribute('aria-selected', String(i === clamped)));
  panels.forEach((p, i) => {
    const on = i === clamped;
    p.classList.toggle('is-active', on);
    p.setAttribute('aria-hidden', String(!on));
  });
  const lbl = document.getElementById('tuiPlateLabel');
  const nextLabel = tabs[clamped]?.dataset.tuiLabel;
  if (lbl && nextLabel) lbl.textContent = nextLabel;
  const counter = document.getElementById('tuiStepCounter');
  if (counter) counter.textContent = `0${clamped + 1} / 0${tabs.length}`;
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
  if (tuiPinned && cachedTuiTravel > 0) {
    const localY = scrollY + cachedHeaderH - cachedTuiTop;
    if (localY >= 0 && localY <= cachedTuiTravel + 40) {
      setTuiStep(Math.floor(clamp(localY / cachedTuiTravel, 0, 0.999) * 4));
    }
  }
  footerM1?.updateScroll(scrollY);
  syncHeaderChrome(scrollY);
}

function onTick(timeSec: number, deltaMs = 16.67): void {
  const dtSec = clamp(deltaMs / 1000, 0, 0.05);
  if (lenis) lenis.raf(timeSec * 1000);
  syncVisuals(false);
  hiwScroll?.tick(dtSec);
  const now = performance.now();
  spineConduit?.tick(now, getMotionScrollState());
  if (conduitEngine && !isReduced()) conduitEngine.tick(now);
}

function rebuildPipeline(): void {
  const pinNow = shouldPin();
  if (isReduced()) {
    destroyLenis();
    hiwScroll?.destroy();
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
  if (pinNow) hiwScroll?.build();
  else hiwScroll?.destroy();
  ScrollTrigger.refresh();
  measureAll();
  conduitEngine?.start();
  syncVisuals(true);
}

function wireUserGestureListeners(): void {
  const markUserGesture = () => {
    lastUserScrollAt = Date.now();
    hiwScroll?.clearSnapTimers();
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
      hiwScroll?.clearSnapTimers();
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
      hiwScroll?.jumpToSlide(Number(jumpBtn.dataset.hiwJump || '0'));
      return;
    }

    const link = targetEl.closest<HTMLAnchorElement>(
      'a[href="#top"], a[href="#how-it-works"], a[href="#sync"], a[href="#tui"], a[href="#install"], a[href="#faq"], a[href="#get-lomus"]',
    );
    const href = link?.getAttribute('href');
    if (!href) return;

    e.preventDefault();
    hiwScroll?.clearSnapTimers();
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
  const hiw = hiwScroll?.getDebug();
  const portalSvg = document.getElementById('varCPortalSvg');
  const portalRect = document.getElementById('varCPortalRect');
  return {
    lenisActive: lenis !== null,
    htmlHasLenis: root().classList.contains('lenis'),
    scrollProgress: Number(heroProgress.toFixed(4)),
    heroPinned,
    heroTop: hm ? Math.round(hm.heroTop) : 0,
    heroTravel: hm ? Math.round(hm.heroTravel) : 0,
    band2Pinned: hiw?.band2Pinned ?? false,
    band2Start: hiw?.band2Start ?? 0,
    band2End: hiw?.band2End ?? 0,
    band2Progress: hiw?.band2Progress ?? 0,
    hiwAnchors: hiw?.hiwAnchors ?? [0, 1 / 3, 2 / 3, 1],
    jumpFills: hiw?.jumpFills ?? ['0%', '0%', '0%', '0%'],
    jumpFillValues: hiw?.jumpFillValues ?? [0, 0, 0, 0],
    hiwSnapActive: hiw?.hiwSnapActive ?? false,
    activeSlide: hiw?.activeSlide ?? 0,
    activeBand,
    headerMode: dom.header?.dataset.hdrMode || 'mono',
    pinSpacerCount: document.querySelectorAll('.pin-spacer').length,
    tuiPinned,
    activeTuiIdx,
    syncRelayLoaded: syncRelay !== null,
    syncRelayActive: syncRelay?.isLoopActive() ?? false,
    syncMode: syncRelay?.getMode() ?? pendingSyncMode,
    footerM1Loaded: footerM1 !== null,
    footerM1LoopActive: footerM1?.isLoopActive() ?? false,
    footerM1GroovesPhase: footerM1?.getGroovesPhase() ?? 0,
    footerM1LoupeVisible: footerM1?.isLoupeVisible() ?? false,
    prompt04cOpen: promptCtrl?.isOpen() ?? false,
    spineCycles: document.getElementById('spineHost')?.dataset.spineCycles ?? '0',
    spineProgress: document.getElementById('spineHost')?.dataset.spineProgress ?? '0',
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

function wireLowerBandControls(): void {
  // Band 3 mode tabs (works before and after lazy canvas chunk loads)
  const syncTabs = document.querySelectorAll<HTMLButtonElement>('[data-sync-tab]');
  const syncPanels = document.querySelectorAll<HTMLElement>('[data-sync-panel]');
  syncTabs.forEach((tab) => {
    tab.addEventListener('click', () => {
      const id = (tab.dataset.syncTab || 'auto') as SyncMode;
      pendingSyncMode = id;
      syncTabs.forEach((t) => t.setAttribute('aria-selected', String(t === tab)));
      syncPanels.forEach((p) => {
        p.hidden = p.dataset.syncPanel !== id;
      });
      syncRelay?.setMode(id);
    });
  });

  // Band 4 TUI click-to-jump (scrolls smoothly when pinned, swaps directly when unpinned)
  document.querySelectorAll<HTMLButtonElement>('[data-tui-tab]').forEach((tab) => {
    tab.addEventListener('click', () => {
      const idx = Number(tab.dataset.tuiIdx || '0');
      setTuiStep(idx);
      if (tuiPinned && cachedTuiTravel > 0) {
        const y = cachedTuiTop - cachedHeaderH + ((idx + 0.5) / 4) * cachedTuiTravel;
        if (lenis) lenis.scrollTo(y);
        else window.scrollTo({ top: y, behavior: 'auto' });
      }
    });
  });

  // Band 5 OS install tabs (sole installation section on /)
  const osTabs = document.querySelectorAll<HTMLButtonElement>('[data-os-tab]');
  const osPanels = document.querySelectorAll<HTMLElement>('[data-os-panel]');
  osTabs.forEach((tab) => {
    tab.addEventListener('click', () => {
      const id = tab.dataset.osTab || 'linux';
      osTabs.forEach((t) => t.setAttribute('aria-selected', String(t === tab)));
      osPanels.forEach((p) => {
        p.hidden = p.dataset.osPanel !== id;
      });
    });
  });

  // Band 7 Day-2 CLI preview tabs (zero duplicated install commands)
  const cliTabs = document.querySelectorAll<HTMLButtonElement>('[data-cli-tab]');
  const cliPanels = document.querySelectorAll<HTMLElement>('[data-cli-panel]');
  const cliCopyBtn = document.getElementById('cliCopyBtn');
  const cliMap: Record<string, string> = {
    sync: 'lomus sync --yes',
    devices: 'lomus devices list',
    update: 'lomus update --check',
  };
  cliTabs.forEach((tab) => {
    tab.addEventListener('click', () => {
      const id = tab.dataset.cliTab || 'sync';
      cliTabs.forEach((t) => t.setAttribute('aria-selected', String(t === tab)));
      cliPanels.forEach((p) => {
        p.hidden = p.dataset.cliPanel !== id;
      });
      if (cliCopyBtn && cliMap[id]) {
        cliCopyBtn.setAttribute('data-copy', cliMap[id]);
        cliCopyBtn.dataset.copied = 'false';
        cliCopyBtn.textContent = 'Copy';
      }
    });
  });

  // Shared copy feedback
  document.querySelectorAll<HTMLButtonElement>('[data-copy]').forEach((btn) => {
    btn.addEventListener('click', async () => {
      const text = btn.getAttribute('data-copy') || '';
      const orig = btn.textContent || 'COPY';
      try {
        await navigator.clipboard.writeText(text);
        btn.dataset.copied = 'true';
        btn.textContent = orig === 'Copy' ? 'Copied' : 'COPIED';
        window.setTimeout(() => {
          btn.dataset.copied = 'false';
          btn.textContent = orig;
        }, 1600);
      } catch {
        btn.dataset.copied = 'false';
      }
    });
  });
}

function wireLazyCanvasIslands(): void {
  const syncEl = document.getElementById('sync');
  if (syncEl) {
    const ioSync = new IntersectionObserver(
      (entries) => {
        if (!entries.some((e) => e.isIntersecting)) return;
        ioSync.disconnect();
        import('./syncRelay').then(({ mountSyncRelay }) => {
          syncRelay = mountSyncRelay({ isReduced });
          if (syncRelay && pendingSyncMode !== 'auto') syncRelay.setMode(pendingSyncMode);
        });
      },
      { rootMargin: '250px 0px' },
    );
    ioSync.observe(syncEl);
  }

  const footerEl = document.getElementById('colophon');
  if (footerEl) {
    const ioFooter = new IntersectionObserver(
      (entries) => {
        if (!entries.some((e) => e.isIntersecting)) return;
        ioFooter.disconnect();
        import('./footerM1').then(({ mountFooterM1 }) => {
          footerM1 = mountFooterM1({ isReduced });
          footerM1?.updateScroll(lenis ? lenis.scroll : window.scrollY);
          // Expose mark hover helpers for automated visual verification
          Object.defineProperty(window, '__lomusFooterM1', {
            configurable: true,
            get: () => footerM1,
          });
        });
      },
      { rootMargin: '320px 0px' },
    );
    ioFooter.observe(footerEl);
  }
}

export function initMotion(): void {
  if (initialized) return;
  initialized = true;

  root().dataset.scrollDriver = 'motion';
  dom = domRefs();
  observeButtons(document);
  wireLowerBandControls();
  initPatchBay(isReduced);
  spineConduit = createSpineConduit(isReduced);
  promptCtrl = initRoughScrollPrompt(isReduced);
  wireLazyCanvasIslands();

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

  hiwScroll = createHiwScrollController({
    isReduced,
    shouldPin,
    getHeaderH: () => cachedHeaderH,
    getLenis: () => lenis,
    getIsPointerDown: () => isPointerDown,
    getLastUserScrollAt: () => lastUserScrollAt,
    getLastScrollDir: () => lastScrollDir,
    getManualJumpUntil: () => manualJumpUntil,
    setManualJumpUntil: (untilMs) => {
      manualJumpUntil = untilMs;
    },
  });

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
