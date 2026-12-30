/**
 * 04C Rough-Scroll Prompt + ACK-1 (`z: 88`, bottom-right above 03A).
 * Balanced preset driven strictly from raw unobstructed `wheel` / `touch` deltas
 * (never masked by Lenis inertia — ADR 0011 Rule 4).
 * Verbatim #158 copy: "Prefer less motion? Keep the page still."
 * Undo writes sessionStorage["lomus-motion-override"] = "full".
 */

import { PROMPT_04C_COPY } from '../data/copy';
import { applyMotion, triggerFooterSync } from './chrome';
import { MOTION_CONFIG } from './motionConfig';

const SESSION_SHOWN_KEY = 'lomus-04c-shown';
const SESSION_OVERRIDE_KEY = 'lomus-motion-override';

export interface RoughScrollPromptController {
  mount: (ack?: boolean) => void;
  close: () => void;
  isOpen: () => boolean;
}

export function initRoughScrollPrompt(isReduced: () => boolean): RoughScrollPromptController {
  const root = document.getElementById('livePromptRoot');
  const cfg = MOTION_CONFIG.roughScroll;
  const params = new URLSearchParams(window.location.search);
  const forcedPreview = params.get('prompt') === '1';

  let timerRaf = 0;
  let paused = false;
  let remaining = 0;
  let total: number = cfg.promptAutoDismissMs;
  let lastTs = 0;
  let open = false;
  let sessionCount = 0;

  try {
    sessionCount = Number(sessionStorage.getItem(SESSION_SHOWN_KEY) || '0');
  } catch {
    sessionCount = 0;
  }

  function close(): void {
    cancelAnimationFrame(timerRaf);
    timerRaf = 0;
    open = false;
    const card = root?.querySelector<HTMLElement>('.lp-04c');
    if (!root || !card) return;
    card.classList.add('is-exiting');
    window.setTimeout(
      () => {
        if (!open && root) root.innerHTML = '';
      },
      isReduced() ? 10 : 300,
    );
  }

  function mount(ack = false): void {
    if (!root) return;
    if (!ack && !forcedPreview && (isReduced() || sessionCount >= cfg.maxPromptsPerSession)) return;
    cancelAnimationFrame(timerRaf);
    open = true;
    paused = false;
    total = ack ? cfg.ackHoldMs : cfg.promptAutoDismissMs;
    remaining = total;
    lastTs = performance.now();

    if (!ack && !forcedPreview) {
      sessionCount += 1;
      try {
        sessionStorage.setItem(SESSION_SHOWN_KEY, String(sessionCount));
      } catch {
        /* ignore */
      }
    }

    root.innerHTML = !ack
      ? `<aside class="lp-04c" role="status" aria-live="polite" data-prompt-code="04C"><span class="lp-sub">${PROMPT_04C_COPY.eyebrow}</span><p class="lp-copy">${PROMPT_04C_COPY.body}</p><div class="lp-actions"><button type="button" class="lp-go" data-prompt-toggle aria-label="Turn on reduced motion (Go still)"><svg viewBox="0 0 58 18" aria-hidden="true"><path d="M 1 9 H 57" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="square" vector-effect="non-scaling-stroke"/></svg><span>${PROMPT_04C_COPY.goLabel}</span></button><button type="button" class="lp-dismiss" data-prompt-dismiss aria-label="Keep moving and dismiss">${PROMPT_04C_COPY.dismissLabel}</button></div><div class="lp-progress" aria-hidden="true"><i id="lpBar"></i></div></aside>`
      : `<aside class="lp-04c is-ack" role="status" aria-live="polite" data-prompt-code="04C"><div class="lp-ack-row"><div class="lp-ack-left"><svg class="lp-ack-wave" viewBox="0 0 58 18" aria-hidden="true"><path d="M 1 9 H 57" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="square" vector-effect="non-scaling-stroke"/></svg><span class="lp-ack-msg">${PROMPT_04C_COPY.ackMsg}</span></div><button type="button" class="lp-undo" data-prompt-undo aria-label="Undo reduced motion and restore full motion">${PROMPT_04C_COPY.undoLabel}</button></div><div class="lp-progress" aria-hidden="true"><i id="lpBar"></i></div></aside>`;

    const card = root.querySelector<HTMLElement>('.lp-04c');
    if (!card) return;
    card.addEventListener('mouseenter', () => {
      paused = true;
    });
    card.addEventListener('mouseleave', () => {
      paused = false;
      lastTs = performance.now();
    });
    card.addEventListener('focusin', () => {
      paused = true;
    });
    card.addEventListener('focusout', (e) => {
      if (!card.contains(e.relatedTarget as Node | null)) {
        paused = false;
        lastTs = performance.now();
      }
    });

    card.querySelector('[data-prompt-toggle]')?.addEventListener('click', () => {
      applyMotion('reduced', true);
      triggerFooterSync(PROMPT_04C_COPY.syncStill);
      mount(true);
    });
    card.querySelector('[data-prompt-dismiss]')?.addEventListener('click', close);
    card.querySelector('[data-prompt-undo]')?.addEventListener('click', () => {
      try {
        sessionStorage.setItem(SESSION_OVERRIDE_KEY, 'full');
      } catch {
        /* ignore */
      }
      applyMotion('full', false);
      triggerFooterSync(PROMPT_04C_COPY.syncRestored);
      close();
    });

    if (!forcedPreview || ack) {
      const step = (now: number) => {
        if (!open) return;
        const dt = Math.max(0, Math.min(80, now - lastTs));
        lastTs = now;
        if (!paused) remaining -= dt;
        const bar = document.getElementById('lpBar');
        if (bar) bar.style.transform = `scaleX(${Math.max(0, remaining / total).toFixed(4)})`;
        if (remaining <= 0) {
          close();
          return;
        }
        timerRaf = requestAnimationFrame(step);
      };
      timerRaf = requestAnimationFrame(step);
    }
  }

  // Raw unobstructed wheel/touch heuristic (Balanced preset)
  let bursts: number[] = [];
  let lastDir = 0;
  let lastFlipAt = 0;
  let flipCount = 0;
  let touchLastY = 0;
  let touchLastTs = 0;

  function recordInput(deltaY: number, now: number): void {
    if (open || isReduced() || sessionCount >= cfg.maxPromptsPerSession) return;
    const absD = Math.abs(deltaY);
    if (absD < 12) return;
    const dir = deltaY > 0 ? 1 : -1;

    if (lastDir !== 0 && dir !== lastDir) {
      if (now - lastFlipAt <= cfg.directionFlipWindowMs) {
        flipCount += 1;
      } else {
        flipCount = 1;
      }
      lastFlipAt = now;
    }
    lastDir = dir;

    bursts = bursts.filter((ts) => now - ts <= cfg.windowMs);
    if (absD >= 180) {
      // Accumulate energy across rapid wheel spikes
      const weight = absD >= cfg.wheelSpikePx ? 2 : 1;
      for (let i = 0; i < weight; i++) bursts.push(now);
    }
    if (bursts.length >= cfg.requiredBurstCount || flipCount >= cfg.requiredBurstCount) {
      bursts = [];
      flipCount = 0;
      mount(false);
    }
  }

  window.addEventListener('wheel', (e) => recordInput(e.deltaY, performance.now()), {
    passive: true,
  });
  window.addEventListener(
    'touchstart',
    (e) => {
      if (e.touches.length) {
        touchLastY = e.touches[0].clientY;
        touchLastTs = performance.now();
      }
    },
    { passive: true },
  );
  window.addEventListener(
    'touchmove',
    (e) => {
      if (!e.touches.length) return;
      const now = performance.now();
      const y = e.touches[0].clientY;
      const dy = touchLastY - y;
      const dt = Math.max(8, now - touchLastTs);
      touchLastY = y;
      touchLastTs = now;
      // Scale touch delta into comparable wheel px velocity
      if (Math.abs(dy) > 8) recordInput((dy / dt) * 60, now);
    },
    { passive: true },
  );

  if (forcedPreview) mount(false);

  return {
    mount,
    close,
    isOpen: () => open,
  };
}
