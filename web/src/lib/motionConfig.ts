/**
 * Centralized tunable motion & choreography constants for Slices 1–4 (#155 / #165).
 * Tune feel in one place during Slice 4 (#168) without hunting through components.
 */
export const MOTION_CONFIG = {
  // Easing curves (zero bouncy springs — #152)
  ease: {
    settle: 'cubic-bezier(0.22, 1, 0.36, 1)',
    roll: 'cubic-bezier(0.32, 0, 0.16, 1)',
    trace: 'cubic-bezier(0.65, 0, 0.35, 1)',
  },

  // Slice 1 locked chrome durations (ms)
  chrome: {
    themeToggleMs: 300,
    headerPolarityMs: 400,
    seamTransitionMs: 480,
    seamOverlayClearMs: 540,
    seamSafetyClearMs: 700,
    waveLerp: 0.08,
    waveAmplitude: 4.2,
    waveSpeed: 3.2,
    waveCycles: 3.5,
    syncDotHoldMs: 3200,
  },

  // Slice 2: Lenis + GSAP ticker & pins (strictly `/` only)
  lenis: {
    lerp: 0.095,
    wheelMultiplier: 1.0,
    touchMultiplier: 1.2,
    smoothWheel: true,
    syncTouch: false,
  },
  pins: {
    minViewportWidth: 1024,
    minViewportHeight: 600,
    heroDesktopVh: 214.6,
    heroTabletVh: 120,
    heroMobileVh: 0,
    maxDesktopPins: 3,
  },

  // Slice 3: 03C-1 conduit, 04D+Wheel, 04C Balanced heuristic, ACK-1, M1 footer
  conduit: {
    desktopWidth: 280,
    tabletWidth: 132,
    mobileWidth: 52,
    strandDamping: 0.11,
  },
  roughScroll: {
    preset: 'balanced' as const,
    wheelSpikePx: 900,
    windowMs: 650,
    requiredBurstCount: 3,
    directionFlipWindowMs: 420,
    promptAutoDismissMs: 9000,
    ackHoldMs: 2800,
    maxPromptsPerSession: 1,
  },
  footerM1: {
    bayerCellPx: 4,
    latheDriftRate: 0.008,
  },
} as const;

export type MotionMode = 'full' | 'reduced';
export type ThemeMode = 'light' | 'dark';
