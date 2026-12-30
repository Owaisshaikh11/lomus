/**
 * Shared chrome controller (`/` + `/docs`).
 * Strict boundary: zero GSAP, zero Lenis, zero keyboard shortcuts (no Shift+M!).
 * Keeps `/docs` JS bundle tiny (< 3 KB min+gzip).
 */
import { MOTION_CONFIG, type MotionMode, type ThemeMode } from './motionConfig';

const THEME_KEY = 'lomus-theme';
const MOTION_KEY = 'lomus-motion';
const SESSION_OVERRIDE_KEY = 'lomus-motion-override';

let vtRunId = 0;
let waveRaf = 0;
let waveAmp = 0;
let syncTimer = 0;

export function triggerFooterSync(message: string): void {
  const shell = document.getElementById('footerDatumShell');
  const colophon = document.getElementById('colophon');
  const textEl = document.getElementById('footerSyncText');
  if (!shell || !textEl) return;
  textEl.textContent = message;
  shell.classList.add('is-synced');
  colophon?.classList.add('is-synced');
  window.clearTimeout(syncTimer);
  syncTimer = window.setTimeout(() => {
    shell.classList.remove('is-synced');
    colophon?.classList.remove('is-synced');
  }, MOTION_CONFIG.chrome.syncDotHoldMs);
}

function root(): HTMLElement {
  return document.documentElement;
}

function getTheme(): ThemeMode {
  return root().dataset.theme === 'dark' ? 'dark' : 'light';
}

function getMotion(): MotionMode {
  return root().dataset.motion === 'reduced' ? 'reduced' : 'full';
}

function isReduced(): boolean {
  return getMotion() === 'reduced';
}

function ensureVtLayer(): HTMLElement {
  let layer = document.getElementById('vtOverlayLayer');
  if (!layer) {
    layer = document.createElement('div');
    layer.id = 'vtOverlayLayer';
    layer.setAttribute('aria-hidden', 'true');
    document.body.appendChild(layer);
  }
  return layer;
}

function spawnSeamEdges(): void {
  const layer = ensureVtLayer();
  const vh = window.innerHeight || 800;
  const top = document.createElement('div');
  const bot = document.createElement('div');
  top.className = 'vt-seam-edge';
  bot.className = 'vt-seam-edge';
  layer.append(top, bot);

  const opts: KeyframeAnimationOptions = {
    duration: MOTION_CONFIG.chrome.seamTransitionMs,
    easing: MOTION_CONFIG.ease.settle,
    fill: 'forwards',
  };
  top.animate(
    [
      { transform: 'translateY(0)', opacity: 1 },
      { transform: `translateY(${-vh / 2}px)`, opacity: 0.2 },
    ],
    opts,
  );
  bot.animate(
    [
      { transform: 'translateY(0)', opacity: 1 },
      { transform: `translateY(${vh / 2}px)`, opacity: 0.2 },
    ],
    opts,
  );
  const run = vtRunId;
  window.setTimeout(() => {
    if (run === vtRunId && layer) layer.innerHTML = '';
  }, MOTION_CONFIG.chrome.seamOverlayClearMs);
}

function syncThemeButtons(theme: ThemeMode): void {
  const pressed = theme === 'dark' ? 'true' : 'false';
  document.querySelectorAll<HTMLButtonElement>('[data-theme-toggle]').forEach((btn) => {
    btn.setAttribute('aria-pressed', pressed);
    btn.setAttribute('aria-label', `Switch to ${theme === 'dark' ? 'light' : 'dark'} theme`);
  });
}

function commitTheme(next: ThemeMode): void {
  root().dataset.theme = next;
  root().dataset.surface = next;
  try {
    localStorage.setItem(THEME_KEY, next);
    localStorage.setItem('starlight-theme', next);
  } catch {
    /* ignore storage errors */
  }
  syncThemeButtons(next);
  document.dispatchEvent(new CustomEvent('lomus:themechange', { detail: { theme: next } }));
}

export function applyTheme(next: ThemeMode): void {
  if (next === getTheme()) return;
  const run = ++vtRunId;
  const layer = document.getElementById('vtOverlayLayer');
  if (layer) layer.innerHTML = '';

  // Reduced motion: 0ms instant snap, zero view transition, zero seam overlay
  if (isReduced()) {
    commitTheme(next);
    return;
  }

  const doc = document as Document & {
    startViewTransition?: (cb: () => void) => {
      ready: Promise<void>;
      finished: Promise<void>;
    };
  };

  if (typeof doc.startViewTransition === 'function') {
    const vt = doc.startViewTransition(() => commitTheme(next));
    vt.ready
      .then(() => {
        if (run !== vtRunId) return;
        document.documentElement.animate({ clipPath: ['inset(50% 0 50% 0)', 'inset(0 0 0 0)'] }, {
          duration: MOTION_CONFIG.chrome.seamTransitionMs,
          easing: MOTION_CONFIG.ease.settle,
          pseudoElement: '::view-transition-new(root)',
        } as KeyframeAnimationOptions);
        spawnSeamEdges();
      })
      .catch(() => {
        /* fallback gracefully */
      });
    vt.finished.finally(() => {
      if (run === vtRunId && layer) layer.innerHTML = '';
    });
    window.setTimeout(() => {
      if (run === vtRunId && layer) layer.innerHTML = '';
    }, MOTION_CONFIG.chrome.seamSafetyClearMs);
  } else {
    commitTheme(next);
    spawnSeamEdges();
  }
}

function syncMotionUi(mode: MotionMode): void {
  const reduced = mode === 'reduced';
  document.querySelectorAll<HTMLButtonElement>('[data-motion-toggle]').forEach((btn) => {
    btn.setAttribute('aria-pressed', String(reduced));
    btn.setAttribute(
      'aria-label',
      reduced
        ? 'Motion is still. Click to enable live motion.'
        : 'Motion is live. Click to keep page still.',
    );
  });
  document.querySelectorAll<HTMLElement>('[data-wave-cue]').forEach((el) => {
    el.textContent = reduced ? 'MOTION · STILL' : 'MOTION · LIVE';
  });
  if (reduced) {
    waveAmp = 0;
    document.querySelectorAll<SVGPathElement>('[data-wave-path]').forEach((path) => {
      path.setAttribute('d', 'M 1 9 H 57');
    });
  }
}

export function applyMotion(next: MotionMode, persist = true): void {
  root().dataset.motion = next;
  if (persist) {
    try {
      sessionStorage.removeItem(SESSION_OVERRIDE_KEY);
      localStorage.setItem(MOTION_KEY, next);
    } catch {
      /* ignore storage errors */
    }
  }
  syncMotionUi(next);
  if (next === 'full') startWaveLoop();
  document.dispatchEvent(new CustomEvent('lomus:motionchange', { detail: { motion: next } }));
}

function buildWavePath(t: number, amp: number): string {
  const { waveCycles } = MOTION_CONFIG.chrome;
  const parts: string[] = [];
  for (let x = 1; x <= 57; x += 2) {
    const norm = (x - 1) / 56;
    const y = 9 + Math.sin(norm * Math.PI * waveCycles - t) * amp * Math.sin(norm * Math.PI);
    parts.push(`${x === 1 ? 'M' : 'L'} ${x} ${y.toFixed(2)}`);
  }
  return parts.join(' ');
}

function tickWave(now: number): void {
  waveRaf = 0;
  const paths = document.querySelectorAll<SVGPathElement>('[data-wave-path]');
  if (!paths.length) return;
  const target = isReduced() ? 0 : MOTION_CONFIG.chrome.waveAmplitude;
  waveAmp += (target - waveAmp) * MOTION_CONFIG.chrome.waveLerp;
  if (Math.abs(waveAmp) < 0.04 && target === 0) {
    waveAmp = 0;
    paths.forEach((p) => p.setAttribute('d', 'M 1 9 H 57'));
    return;
  }
  const phase = (now / 1000) * MOTION_CONFIG.chrome.waveSpeed;
  const d = buildWavePath(phase, waveAmp);
  paths.forEach((p) => p.setAttribute('d', d));
  waveRaf = requestAnimationFrame(tickWave);
}

function startWaveLoop(): void {
  if (waveRaf || isReduced()) return;
  waveRaf = requestAnimationFrame(tickWave);
}

function initDrawer(): void {
  const btn = document.querySelector<HTMLButtonElement>('[data-menu-toggle]');
  const drawer = document.querySelector<HTMLElement>('[data-mobile-drawer]');
  const backdrop = document.querySelector<HTMLElement>('[data-drawer-backdrop]');
  const glyph = btn?.querySelector<HTMLElement>('[data-menu-glyph]');
  const label = btn?.querySelector<HTMLElement>('[data-menu-label]');
  if (!btn || !drawer || !backdrop) return;

  const setOpen = (open: boolean) => {
    btn.setAttribute('aria-expanded', String(open));
    drawer.hidden = !open;
    backdrop.hidden = !open;
    if (glyph) glyph.textContent = open ? '×' : '=';
    if (label) label.textContent = open ? 'CLOSE' : 'MENU';
    if (open) {
      const hdrMode = document.querySelector<HTMLElement>('.lm-header')?.dataset.hdrMode;
      if (hdrMode) drawer.dataset.hdrMode = hdrMode;
    }
  };

  btn.addEventListener('click', () => setOpen(btn.getAttribute('aria-expanded') !== 'true'));
  backdrop.addEventListener('click', () => setOpen(false));
  drawer.querySelectorAll('a').forEach((a) => a.addEventListener('click', () => setOpen(false)));
  window.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && !drawer.hidden) {
      setOpen(false);
      btn.focus();
    }
  });
  window.addEventListener('resize', () => {
    if (window.innerWidth >= 768 && !drawer.hidden) setOpen(false);
  });
}

function initScrollChrome(): void {
  const header = document.querySelector<HTMLElement>('.lm-header');
  if (!header) return;
  const sections = Array.from(document.querySelectorAll<HTMLElement>('[data-section-polarity]'));
  const codeEl = document.getElementById('navBandCode');
  const labelEl = document.getElementById('navBandLabel');
  const ticks = Array.from(document.querySelectorAll<HTMLElement>('.lm-tick'));
  const vernier = document.getElementById('navVernier');
  const rail = document.querySelector<HTMLElement>('.lm-rail');
  const mobileBar = document.getElementById('navMobileProgress');

  const update = () => {
    const hdrBottom = header.getBoundingClientRect().bottom + 2;
    let active: HTMLElement | null = null;
    for (const sec of sections) {
      const r = sec.getBoundingClientRect();
      if (r.top <= hdrBottom && r.bottom > hdrBottom) {
        active = sec;
        break;
      }
    }
    if (!active && sections.length) active = sections[0];
    if (active) {
      const pol = active.dataset.sectionPolarity || 'mono';
      header.dataset.hdrMode = pol;
      const code = active.dataset.bandCode;
      const lbl = active.dataset.bandLabel;
      if (codeEl && code) codeEl.textContent = code;
      if (labelEl && lbl) labelEl.textContent = lbl;
      const idx = Math.max(0, Number(code || '1') - 1);
      ticks.forEach((t, i) => t.classList.toggle('is-current', i === idx));
    }

    const maxScroll = Math.max(1, document.documentElement.scrollHeight - window.innerHeight);
    const frac = Math.max(0, Math.min(1, window.scrollY / maxScroll));
    if (vernier && rail) {
      const travel = Math.max(0, rail.clientWidth - 38);
      vernier.style.transform = `translateX(${(frac * travel).toFixed(1)}px)`;
    }
    if (mobileBar) {
      mobileBar.style.transform = `scaleX(${frac.toFixed(4)})`;
    }
  };

  let ticking = false;
  const onScroll = () => {
    if (ticking) return;
    ticking = true;
    requestAnimationFrame(() => {
      update();
      ticking = false;
    });
  };
  window.addEventListener('scroll', onScroll, { passive: true });
  window.addEventListener('resize', onScroll, { passive: true });
  update();
}

export function initChrome(): void {
  syncThemeButtons(getTheme());
  syncMotionUi(getMotion());

  document.querySelectorAll<HTMLButtonElement>('[data-theme-toggle]').forEach((btn) => {
    btn.addEventListener('click', () => applyTheme(getTheme() === 'dark' ? 'light' : 'dark'));
  });

  // 03A footer control — strictly click-only, zero keyboard shortcut (no Shift+M)
  document.querySelectorAll<HTMLButtonElement>('[data-motion-toggle]').forEach((btn) => {
    btn.addEventListener('click', () =>
      applyMotion(getMotion() === 'reduced' ? 'full' : 'reduced'),
    );
  });

  // Live OS prefers-reduced-motion listener when no manual preference is saved
  const mq = window.matchMedia('(prefers-reduced-motion: reduce)');
  mq.addEventListener('change', (e) => {
    try {
      if (sessionStorage.getItem(SESSION_OVERRIDE_KEY) === 'full') return;
      if (localStorage.getItem(MOTION_KEY)) return;
    } catch {
      /* ignore */
    }
    applyMotion(e.matches ? 'reduced' : 'full', false);
  });

  initDrawer();
  // On `/` motion.ts owns scroll-driven header polarity, Vernier & progress with zero layout reads per tick.
  if (root().dataset.scrollDriver !== 'motion') {
    initScrollChrome();
  }
  startWaveLoop();
}
