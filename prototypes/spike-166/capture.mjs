import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const { chromium } = require(
  '/home/owaiss/.local/share/mise/installs/node/26.14.0/lib/node_modules/@playwright/cli/node_modules/playwright',
);

const EXECUTABLE_PATH = '/home/owaiss/.cache/ms-playwright/chromium-1260/chrome-linux64/chrome';
const ROOT_DIR = path.resolve(import.meta.dirname, '../../web/dist');
const OUT_DIR = path.resolve(import.meta.dirname, 'captures');
const PORT = 4322;

fs.mkdirSync(OUT_DIR, { recursive: true });

const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.avif': 'image/avif',
  '.webp': 'image/webp',
  '.woff2': 'font/woff2',
  '.json': 'application/json',
  '.xml': 'application/xml',
  '.ico': 'image/x-icon',
};

function startServer() {
  return new Promise((resolve) => {
    const server = http.createServer((req, res) => {
      const reqUrl = new URL(req.url || '/', `http://127.0.0.1:${PORT}`);
      let rel = decodeURIComponent(reqUrl.pathname);
      if (rel.endsWith('/')) rel += 'index.html';
      let fp = path.join(ROOT_DIR, rel);
      if (!fs.existsSync(fp) || fs.statSync(fp).isDirectory()) {
        const tryIndex = path.join(ROOT_DIR, rel, 'index.html');
        fp = fs.existsSync(tryIndex) ? tryIndex : path.join(ROOT_DIR, '404.html');
      }
      const ext = path.extname(fp);
      res.writeHead(fp.endsWith('404.html') ? 404 : 200, {
        'Content-Type': MIME[ext] || 'application/octet-stream',
        'Cache-Control': 'no-cache',
      });
      fs.createReadStream(fp).pipe(res);
    });
    server.listen(PORT, '127.0.0.1', () => resolve(server));
  });
}

async function waitFrames(page, n = 4) {
  await page.evaluate(async (count) => {
    for (let i = 0; i < count; i++) {
      await new Promise((r) => requestAnimationFrame(r));
    }
  }, n);
}

async function scrollAndSettle(page, y) {
  await page.evaluate((targetY) => {
    window.scrollTo({ top: targetY, behavior: 'instant' });
  }, y);
  // Wait for Lenis/GSAP ticker frames to settle cleanly
  await waitFrames(page, 6);
  await page.waitForTimeout(260);
  await waitFrames(page, 4);
}

async function checkOverflow(page) {
  return page.evaluate(() => ({
    scrollWidth: document.documentElement.scrollWidth,
    innerWidth: window.innerWidth,
    overflows: document.documentElement.scrollWidth > window.innerWidth + 1,
  }));
}

function parsePx(str) {
  const m = String(str || '').match(/(-?[\d.]+)px/);
  return m ? Number(m[1]) : 0;
}

async function preparePage(browser, { width, height, theme, motion = 'full' }) {
  const ctx = await browser.newContext({
    viewport: { width, height },
    colorScheme: theme,
    reducedMotion: motion === 'reduced' ? 'reduce' : 'no-preference',
  });
  const page = await ctx.newPage();
  const consoleErrors = [];
  const pageErrors = [];
  page.on('console', (msg) => {
    if (msg.type() === 'error') consoleErrors.push(msg.text());
  });
  page.on('pageerror', (err) => pageErrors.push(String(err)));

  await page.addInitScript(
    ({ t, m }) => {
      localStorage.setItem('lomus-theme', t);
      localStorage.setItem('lomus-motion', m);
      window.__firstPaintH1 = null;
      document.addEventListener(
        'DOMContentLoaded',
        () => {
          const h1 = document.getElementById('varCH1');
          window.__firstPaintH1 = h1 ? getComputedStyle(h1).opacity : null;
        },
        { once: true },
      );
    },
    { t: theme, m: motion },
  );

  await page.goto(`http://127.0.0.1:${PORT}/`, { waitUntil: 'networkidle' });
  await page.evaluate(() => document.fonts.ready);
  await waitFrames(page, 6);
  return { ctx, page, consoleErrors, pageErrors };
}

async function captureDesktopSuite(browser, theme, metrics) {
  const { ctx, page, consoleErrors, pageErrors } = await preparePage(browser, {
    width: 1440,
    height: 900,
    theme,
    motion: 'full',
  });

  // Hero 0ms check, H1 count, removed markup audit & unrotated pinch aspect assertion
  const initialChecks = await page.evaluate(() => {
    const h1s = document.querySelectorAll('h1');
    const wrap = document.getElementById('top');
    const dbg = window.__motionDebug;
    const removedSelectors = [
      '#div-02B-1',
      '.b2-open-seam',
      '.b2-open-foot',
      '.hiw-progress-rail',
      '#hiwProgressFill',
      '.hiw-jump-fill',
    ];
    const removedMarkup = Object.fromEntries(
      removedSelectors.map((sel) => [sel, document.querySelectorAll(sel).length]),
    );
    return {
      h1Count: h1s.length,
      h1OpacityAt0ms: window.__firstPaintH1,
      heroWrapHeightPx: wrap ? Math.round(wrap.offsetHeight) : 0,
      heroWrapHeightVh: wrap ? Number(((wrap.offsetHeight / window.innerHeight) * 100).toFixed(1)) : 0,
      removedMarkup,
      hiwJumpCanvasCount: document.querySelectorAll('.hiw-jump-canvas').length,
      pinchAspectValid: Boolean(dbg?.pinch && dbg.pinch.w > dbg.pinch.h),
      dbg,
    };
  });

  // Capture idle conduit samples after 01A entrance settles into active travel
  await page.waitForTimeout(1200);
  await waitFrames(page, 5);
  const idleConduitSamples = [];
  for (let i = 0; i < 6; i++) {
    await page.waitForTimeout(220);
    const snap = await page.evaluate(() => window.__lomusHeroDebug);
    idleConduitSamples.push({
      phase: snap?.phase,
      subMode: snap?.subMode,
      rotations: snap?.rotations,
      maxTrackDeviationPx: snap?.maxTrackDeviationPx,
      activePaths: (snap?.activePaths || []).map((p) => ({
        id: p.id,
        maxGap: p.maxGap,
        tileIndices: p.tileIndices,
        currentU: p.currentU,
      })),
    });
  }

  const hiddenSet = new Set([3, 4, 5, 10, 11]);
  const rotatedTiles = new Set();
  let maxGap = 0;
  let maxTrackDeviationPx = 0;
  let hiddenCellViolation = false;
  let tile2Rotated = false;
  let pinch9Rotated = false;

  for (const s of idleConduitSamples) {
    if (s.rotations) {
      if (s.rotations[2] !== 0) tile2Rotated = true;
      if (s.rotations[9] !== 0) pinch9Rotated = true;
      s.rotations.forEach((deg, idx) => {
        if (deg !== 0) rotatedTiles.add(idx);
      });
    }
    if ((s.maxTrackDeviationPx || 0) > maxTrackDeviationPx) {
      maxTrackDeviationPx = s.maxTrackDeviationPx;
    }
    for (const p of s.activePaths) {
      if (p.maxGap > maxGap) maxGap = p.maxGap;
      for (const ti of p.tileIndices) {
        if (hiddenSet.has(ti)) hiddenCellViolation = true;
      }
    }
  }

  const heroInfo = await page.evaluate(() => {
    const d = window.__motionDebug;
    return {
      heroTop: d.heroTop,
      heroTravel: d.heroTravel,
      band2Start: d.band2Start,
      band2End: d.band2End,
      hiwAnchors: d.hiwAnchors,
    };
  });

  // Hero portal zero-jump audit across portal handoff & expansion (dark only)
  let portalAudit = null;
  if (theme === 'dark') {
    const auditStops = [0.0, 0.16, 0.2, 0.24, 0.3, 0.35, 0.45, 0.55, 0.64];
    const samples = [];
    for (const p of auditStops) {
      const y = Math.round(heroInfo.heroTop + heroInfo.heroTravel * p);
      await scrollAndSettle(page, y);
      const row = await page.evaluate((targetP) => {
        const sticky = document.getElementById('heroSticky');
        const stickyRect = sticky ? sticky.getBoundingClientRect() : { left: 0, top: 0 };
        const block = document.querySelector('#heroGrid [data-pinch-block]');
        const pr = document.getElementById('varCPortalRect');
        const dbg = window.__motionDebug;
        let liveBlockCenter = null;
        if (block) {
          const br = block.getBoundingClientRect();
          liveBlockCenter = {
            x: Number((br.left - stickyRect.left + br.width / 2).toFixed(2)),
            y: Number((br.top - stickyRect.top + br.height / 2).toFixed(2)),
            w: Number(br.width.toFixed(2)),
            h: Number(br.height.toFixed(2)),
          };
        }
        let portalRectCenter = null;
        let portalW = 0;
        let portalH = 0;
        if (pr && dbg.portalOpacity === '1') {
          const px = Number(pr.getAttribute('x') || 0);
          const py = Number(pr.getAttribute('y') || 0);
          portalW = Number(Number(pr.getAttribute('width') || 0).toFixed(2));
          portalH = Number(Number(pr.getAttribute('height') || 0).toFixed(2));
          portalRectCenter = {
            x: Number((px + portalW / 2).toFixed(2)),
            y: Number((py + portalH / 2).toFixed(2)),
          };
        }
        const deltaX =
          liveBlockCenter && portalRectCenter
            ? Number((portalRectCenter.x - liveBlockCenter.x).toFixed(2))
            : null;
        const deltaY =
          liveBlockCenter && portalRectCenter
            ? Number((portalRectCenter.y - liveBlockCenter.y).toFixed(2))
            : null;
        return {
          p: targetP,
          liveBlockCenter,
          portalRectCenter,
          deltaX,
          deltaY,
          portalW,
          portalH,
        };
      }, p);
      samples.push(row);

      // Save tight portal handoff crop at p = 0.24
      if (p === 0.24) {
        const clipBox = await page.evaluate(() => {
          const sticky = document.getElementById('heroSticky');
          const pr = document.getElementById('varCPortalRect');
          if (!sticky || !pr) return null;
          const sr = sticky.getBoundingClientRect();
          const px = sr.left + Number(pr.getAttribute('x') || 0);
          const py = sr.top + Number(pr.getAttribute('y') || 0);
          const pw = Number(pr.getAttribute('width') || 0);
          const ph = Number(pr.getAttribute('height') || 0);
          const pad = 120;
          const x = Math.max(0, px - pad);
          const y = Math.max(0, py - pad);
          return {
            x,
            y,
            width: Math.min(window.innerWidth - x, pw + pad * 2),
            height: Math.min(window.innerHeight - y, ph + pad * 2),
          };
        });
        if (clipBox) {
          await page.screenshot({
            path: path.join(OUT_DIR, 'portal-handoff-crop-dark.png'),
            clip: clipBox,
          });
        }
      }
    }
    const handoff20 = samples.find((s) => s.p === 0.2);
    const handoff24 = samples.find((s) => s.p === 0.24);
    const handoffOk = Boolean(
      handoff20 &&
        handoff24 &&
        handoff20.deltaX !== null &&
        Math.abs(handoff20.deltaX) <= 1.5 &&
        Math.abs(handoff20.deltaY) <= 1.5 &&
        Math.abs(handoff24.deltaX) <= 1.5 &&
        Math.abs(handoff24.deltaY) <= 1.5,
    );
    portalAudit = { handoffOk, samples };
  }

  // Hero keyframes
  const heroStops =
    theme === 'dark' ? [0, 0.2, 0.25, 0.35, 0.45, 0.5, 0.75, 1.0] : [0, 0.25, 0.35, 0.5, 0.75, 1.0];
  const headerModes = {};
  const vernierPositions = {};

  for (const p of heroStops) {
    const y = Math.round(heroInfo.heroTop + heroInfo.heroTravel * p);
    await scrollAndSettle(page, y);
    const label = String(Math.round(p * 100)).padStart(3, '0');
    await page.screenshot({ path: path.join(OUT_DIR, `${theme}-hero-${label}.png`) });
    const snap = await page.evaluate(() => {
      const v = document.getElementById('navVernier');
      const rail = document.querySelector('.lm-rail');
      const hdr = document.querySelector('.lm-header');
      const idxEl = document.querySelector('.lm-index');
      return {
        mode: window.__motionDebug.headerMode,
        band: window.__motionDebug.activeBand,
        heroP: window.__motionDebug.scrollProgress,
        vernier: v ? v.style.transform : '',
        railTravel: rail ? Math.max(0, rail.clientWidth - 38) : 0,
        headerBg: hdr ? getComputedStyle(hdr).backgroundColor : '',
        headerColor: hdr ? getComputedStyle(hdr).color : '',
        headerTransition: hdr ? getComputedStyle(hdr).transitionDuration : '',
        indexColor: idxEl ? getComputedStyle(idxEl).color : '',
      };
    });
    headerModes[`hero-${label}`] = snap;
    vernierPositions[`hero-${label}`] = snap.vernier;
  }

  // Close-up crops: hero-zoom-035 + hero H1 descender crop
  await scrollAndSettle(page, Math.round(heroInfo.heroTop + heroInfo.heroTravel * 0.35));
  await page.screenshot({ path: path.join(OUT_DIR, `hero-zoom-035-${theme}.png`) });

  await scrollAndSettle(page, 0);
  const h1Box = await page.locator('#varCH1').boundingBox();
  if (h1Box) {
    await page.screenshot({
      path: path.join(OUT_DIR, `hero-h1-crop-${theme}.png`),
      clip: {
        x: Math.max(0, h1Box.x - 16),
        y: Math.max(0, h1Box.y - 16),
        width: Math.min(1440 - Math.max(0, h1Box.x - 16), h1Box.width + 32),
        height: Math.min(900 - Math.max(0, h1Box.y - 16), h1Box.height + 32),
      },
    });
  }

  // Band 2 horizontal reel keyframes 000, 025, 050, 075, 100
  const b2Stops = [0, 0.25, 0.5, 0.75, 1.0];
  const b2Snapshots = {};
  for (const p of b2Stops) {
    const y = Math.round(heroInfo.band2Start + (heroInfo.band2End - heroInfo.band2Start) * p);
    await scrollAndSettle(page, y);
    const label = String(Math.round(p * 100)).padStart(3, '0');
    await page.screenshot({ path: path.join(OUT_DIR, `${theme}-b2-${label}.png`) });
    b2Snapshots[`b2-${label}`] = await page.evaluate(() => {
      const v = document.getElementById('navVernier');
      const rail = document.querySelector('.lm-rail');
      const travel = rail ? Math.max(1, rail.clientWidth - 38) : 1;
      const m = (v?.style.transform || '').match(/translateX\(([-\d.]+)px\)/);
      const px = m ? Number(m[1]) : 0;
      return {
        band2Progress: window.__motionDebug.band2Progress,
        activeSlide: window.__motionDebug.activeSlide,
        counterText: document.getElementById('hiwCounter')?.textContent?.trim() || '',
        jumpFills: window.__motionDebug.jumpFills,
        headerMode: window.__motionDebug.headerMode,
        activeBand: window.__motionDebug.activeBand,
        vernier: v?.style.transform || '',
        vernierFrac: Number((px / travel).toFixed(4)),
      };
    });
  }

  // Dark-only: exact anchored slides s0..s3, Bayer 4x4 dither crops, reverse drain, magnetic snap
  let ditherDrainAudit = null;
  let magneticSnapAudit = null;
  if (theme === 'dark') {
    const anchors = heroInfo.hiwAnchors || [0, 1 / 3, 2 / 3, 1];
    for (let i = 0; i < anchors.length; i++) {
      const y = Math.round(heroInfo.band2Start + (heroInfo.band2End - heroInfo.band2Start) * anchors[i]);
      await scrollAndSettle(page, y);
      await page.screenshot({ path: path.join(OUT_DIR, `dark-b2-s${i}.png`) });
    }

    // Mid-transition keyframes to verify parallax, clip-path reveals, scanhead, ruler wipe & masks
    const transStops = [0.12, 0.42, 0.55, 0.78, 0.92];
    for (const p of transStops) {
      const y = Math.round(heroInfo.band2Start + (heroInfo.band2End - heroInfo.band2Start) * p);
      await scrollAndSettle(page, y);
      const label = String(Math.round(p * 100)).padStart(3, '0');
      await page.screenshot({ path: path.join(OUT_DIR, `dark-b2-trans-${label}.png`) });
    }

    const ditherStops = [0, 0.14, 0.24, 0.333, 0.5, 0.667, 0.8, 0.91, 1.0];
    for (const p of ditherStops) {
      const y = Math.round(heroInfo.band2Start + (heroInfo.band2End - heroInfo.band2Start) * p);
      await scrollAndSettle(page, y);
      const barBox = await page.locator('#hiwInstrumentBar').boundingBox();
      if (barBox) {
        const label = String(Math.round(p * 100)).padStart(2, '0');
        await page.screenshot({
          path: path.join(OUT_DIR, `dither-crop-${label}.png`),
          clip: {
            x: Math.max(0, barBox.x),
            y: Math.max(0, barBox.y),
            width: Math.min(1440 - Math.max(0, barBox.x), barBox.width),
            height: Math.min(900 - Math.max(0, barBox.y), barBox.height),
          },
        });
      }
    }

    // Hover pixel-fluid crystallization check on 03 ATOMIC while anchored at Slide 01
    await scrollAndSettle(page, heroInfo.band2Start);
    const barBoxHover = await page.locator('#hiwInstrumentBar').boundingBox();
    const atomicBtnBox = await page.locator('#hiwInstrumentBar [data-hiw-jump="2"]').boundingBox();
    if (barBoxHover && atomicBtnBox) {
      const clip = {
        x: Math.max(0, barBoxHover.x),
        y: Math.max(0, barBoxHover.y),
        width: Math.min(1440 - Math.max(0, barBoxHover.x), barBoxHover.width),
        height: Math.min(900 - Math.max(0, barBoxHover.y), barBoxHover.height),
      };
      await page.mouse.move(atomicBtnBox.x + atomicBtnBox.width / 2, atomicBtnBox.y + atomicBtnBox.height / 2);
      await page.waitForTimeout(160);
      await waitFrames(page, 1);
      await page.screenshot({ path: path.join(OUT_DIR, 'dither-hover-crop.png'), clip });
      await page.waitForTimeout(320);
      await waitFrames(page, 1);
      await page.screenshot({ path: path.join(OUT_DIR, 'dither-hover-settled.png'), clip });
      await page.mouse.move(720, 450);
      await page.waitForTimeout(320);
    }

    // Reverse scroll drain check: forward 0 -> 0.62, then reverse 0.62 -> 0.12
    const drainStops = [0, 0.12, 0.22, 0.36, 0.48, 0.62];
    const forwardFills = {};
    for (const p of drainStops) {
      const y = Math.round(heroInfo.band2Start + (heroInfo.band2End - heroInfo.band2Start) * p);
      await scrollAndSettle(page, y);
      forwardFills[p] = await page.evaluate(() => window.__motionDebug.jumpFillValues);
    }
    const reverseStops = [0.62, 0.48, 0.36, 0.22, 0.12];
    const reverseFills = {};
    let drainMatches = true;
    const drainDiffs = {};
    for (const p of reverseStops) {
      const y = Math.round(heroInfo.band2Start + (heroInfo.band2End - heroInfo.band2Start) * p);
      await scrollAndSettle(page, y);
      const cur = await page.evaluate(() => window.__motionDebug.jumpFillValues);
      reverseFills[p] = cur;
      const diffs = cur.map((val, idx) =>
        Number(Math.abs(val - forwardFills[p][idx]).toFixed(4)),
      );
      drainDiffs[p] = diffs;
      if (diffs.some((d) => d > 0.005)) drainMatches = false;
    }
    ditherDrainAudit = { drainMatches, forwardFills, reverseFills, drainDiffs };

    // Directional rest detent audit:
    // 1) Small forward nudge (frac ~ 0.18..0.30) must stay put (zero hair-trigger snap or bounce-back)
    await scrollAndSettle(page, heroInfo.band2Start);
    await page.mouse.move(720, 450);
    let midFreeP = 0;
    for (let step = 0; step < 8; step++) {
      await page.mouse.wheel(0, 75);
      await page.waitForTimeout(160);
      await waitFrames(page, 2);
      midFreeP = await page.evaluate(() => window.__motionDebug.band2Progress);
      if (midFreeP >= 0.06) break;
    }
    await page.waitForTimeout(900);
    await waitFrames(page, 6);
    const freeSnapState = await page.evaluate(() => ({
      settledProgress: window.__motionDebug.band2Progress,
      activeSlide: window.__motionDebug.activeSlide,
      hiwSnapActive: window.__motionDebug.hiwSnapActive,
    }));
    const freeScrollOk =
      midFreeP >= 0.05 &&
      midFreeP <= 0.16 &&
      Math.abs(freeSnapState.settledProgress - midFreeP) <= 0.06 &&
      freeSnapState.settledProgress > 0.025 &&
      freeSnapState.settledProgress < 0.28;

    // 2) Near-frame forward scroll (frac >= 0.86) must cushion smoothly to anchors[1]
    const span = Math.max(1, heroInfo.band2End - heroInfo.band2Start);
    await scrollAndSettle(page, heroInfo.band2Start + Math.round(span * 0.265));
    await page.mouse.move(720, 450);
    let nearP = 0;
    for (let step = 0; step < 8; step++) {
      await page.mouse.wheel(0, 55);
      await page.waitForTimeout(120);
      await waitFrames(page, 2);
      nearP = await page.evaluate(() => window.__motionDebug.band2Progress);
      if (nearP >= 0.295) break;
    }
    await page.waitForTimeout(900);
    await waitFrames(page, 6);
    const nearSnapState = await page.evaluate(() => ({
      settledProgress: window.__motionDebug.band2Progress,
      anchors: window.__motionDebug.hiwAnchors,
      activeSlide: window.__motionDebug.activeSlide,
      hiwSnapActive: window.__motionDebug.hiwSnapActive,
    }));
    const anchor1 = nearSnapState.anchors[1] || 1 / 3;
    const nearFrameSettleOk =
      nearP >= 0.287 && Math.abs(nearSnapState.settledProgress - anchor1) <= 0.015;

    magneticSnapAudit = {
      freeScrollTest: {
        wheelStoppedAt: midFreeP,
        ...freeSnapState,
        freeScrollOk,
      },
      nearFrameTest: {
        wheelStoppedAt: nearP,
        ...nearSnapState,
        nearFrameSettleOk,
      },
      freeScrollOk,
      nearFrameSettleOk,
      ok: freeScrollOk && nearFrameSettleOk,
    };
  }

  // Ink audit while anchored at end of Band 2 so all arriving copy is at opacity: 1
  await scrollAndSettle(page, heroInfo.band2End);
  const inkAudit = await page.evaluate(() => {
    const els = document.querySelectorAll(
      '.hiw-slide-num, .hiw-slide-title, .hiw-slide-desc, .b2-open-h2, .b2-open-lead, .b2-index-num, .b2-index-tag, .b2-index-title, .hiw-counter',
    );
    const bad = [];
    els.forEach((el) => {
      const cs = getComputedStyle(el);
      if (cs.color !== 'rgb(244, 242, 232)' || cs.opacity !== '1') {
        bad.push({ text: (el.textContent || '').slice(0, 24), color: cs.color, opacity: cs.opacity });
      }
    });
    return { checked: els.length, bad };
  });

  // Check Band 3 polarity flip (mono)
  const syncTop = await page.evaluate(() => {
    const el = document.getElementById('sync');
    return el ? Math.max(0, Math.round(el.getBoundingClientRect().top + window.scrollY - 49)) : 0;
  });
  await scrollAndSettle(page, syncTop + 40);
  const band3Header = await page.evaluate(() => ({
    headerMode: window.__motionDebug.headerMode,
    activeBand: window.__motionDebug.activeBand,
    vernier: document.getElementById('navVernier')?.style.transform || '',
  }));

  const overflow = await checkOverflow(page);

  // LIVE -> STILL -> LIVE + applyTheme() never fires .is-synced (run on dark only)
  let toggleLifecycle = null;
  if (theme === 'dark') {
    await scrollAndSettle(page, 0);
    const beforeStill = await page.evaluate(() => ({
      lenisActive: window.__motionDebug.lenisActive,
      htmlHasLenis: window.__motionDebug.htmlHasLenis,
      pinSpacerCount: window.__motionDebug.pinSpacerCount,
    }));

    // Theme toggle must never set .is-synced
    await page.click('#headerThemeBtn');
    await page.waitForTimeout(600);
    const themeSyncCheck = await page.evaluate(() =>
      Boolean(document.getElementById('footerDatumShell')?.classList.contains('is-synced')),
    );
    await page.click('#headerThemeBtn');
    await page.waitForTimeout(600);

    // Toggle 03A LIVE -> STILL
    await page.click('#footerMotionBtn');
    await page.waitForTimeout(250);
    await waitFrames(page, 4);
    const duringStill = await page.evaluate(() => ({
      motion: document.documentElement.dataset.motion,
      lenisActive: window.__motionDebug.lenisActive,
      htmlHasLenis: window.__motionDebug.htmlHasLenis,
      pinSpacerCount: window.__motionDebug.pinSpacerCount,
      hiwTrackTransform: document.getElementById('hiwTrack')?.style.transform || '',
      plateZoomTransform: document.getElementById('varCPlateZoom')?.style.transform || '',
    }));

    await page.evaluate(() => window.scrollTo({ top: 0, behavior: 'instant' }));
    await waitFrames(page, 4);
    await page.screenshot({ path: path.join(OUT_DIR, 'still-dark-hero.png') });
    await page.evaluate(() => {
      document.getElementById('how-it-works')?.scrollIntoView({ behavior: 'instant', block: 'start' });
    });
    await waitFrames(page, 4);
    await page.screenshot({ path: path.join(OUT_DIR, 'still-dark-b2.png') });

    // Toggle 03A STILL -> LIVE
    await page.click('#footerMotionBtn');
    await page.waitForTimeout(250);
    await waitFrames(page, 4);
    const afterLive = await page.evaluate(() => ({
      motion: document.documentElement.dataset.motion,
      lenisActive: window.__motionDebug.lenisActive,
      htmlHasLenis: window.__motionDebug.htmlHasLenis,
      pinSpacerCount: window.__motionDebug.pinSpacerCount,
    }));

    toggleLifecycle = { beforeStill, duringStill, afterLive, themeTriggeredSyncDot: themeSyncCheck };
  } else {
    // Light STILL screenshot of Band 2
    await page.click('#footerMotionBtn');
    await page.waitForTimeout(220);
    await page.evaluate(() => {
      document.getElementById('how-it-works')?.scrollIntoView({ behavior: 'instant' });
    });
    await waitFrames(page, 4);
    await page.screenshot({ path: path.join(OUT_DIR, 'still-light-b2.png') });
  }

  metrics.desktop[theme] = {
    consoleErrors,
    pageErrors,
    overflow,
    initialChecks,
    conduit: {
      tile2Rotated,
      pinch9Rotated,
      maxGap,
      maxTrackDeviationPx,
      hiddenCellViolation,
      rotatedTiles: [...rotatedTiles],
      samplesCount: idleConduitSamples.length,
    },
    ...(portalAudit ? { portalAudit } : {}),
    headerModes,
    vernierPositions,
    b2Snapshots,
    ...(ditherDrainAudit ? { ditherDrainAudit } : {}),
    ...(magneticSnapAudit ? { magneticSnapAudit } : {}),
    band3Header,
    inkAudit,
    ...(toggleLifecycle ? { toggleLifecycle } : {}),
  };

  await ctx.close();
}

async function captureResponsive(browser, name, { width, height, theme, filePrefix }) {
  const { ctx, page, consoleErrors, pageErrors } = await preparePage(browser, {
    width,
    height,
    theme,
    motion: 'full',
  });

  const info = await page.evaluate(() => {
    const brand = document.querySelector('.lm-brand');
    const datum = document.getElementById('varCDatumRail');
    const datumRect = datum ? datum.getBoundingClientRect() : null;
    const audioText = document.querySelector('.hiw-schematic--panoramic text');
    return {
      h1Count: document.querySelectorAll('h1').length,
      h1OpacityAt0ms: window.__firstPaintH1,
      heroPinned: window.__motionDebug.heroPinned,
      band2Pinned: window.__motionDebug.band2Pinned,
      pinSpacerCount: window.__motionDebug.pinSpacerCount,
      brandBorderRightWidth: brand ? getComputedStyle(brand).borderRightWidth : '',
      datumBottomPx: datumRect ? Math.round(datumRect.bottom) : null,
      viewportHeight: window.innerHeight,
      audioSvgTextHidden: audioText ? getComputedStyle(audioText).display === 'none' : null,
    };
  });

  await page.waitForTimeout(1050);
  await waitFrames(page, 5);
  await page.screenshot({ path: path.join(OUT_DIR, `${filePrefix}-hero.png`) });
  await page.evaluate(() => {
    document.getElementById('how-it-works')?.scrollIntoView({ behavior: 'instant', block: 'start' });
  });
  await waitFrames(page, 4);
  await page.screenshot({ path: path.join(OUT_DIR, `${filePrefix}-b2.png`) });
  const overflow = await checkOverflow(page);

  await ctx.close();
  return { name, consoleErrors, pageErrors, overflow, ...info };
}

const server = await startServer();
const browser = await chromium.launch({
  executablePath: EXECUTABLE_PATH,
  args: ['--no-sandbox', '--disable-dev-shm-usage'],
});

const metrics = {
  timestamp: new Date().toISOString(),
  desktop: {},
  responsive: [],
};

try {
  await captureDesktopSuite(browser, 'light', metrics);
  await captureDesktopSuite(browser, 'dark', metrics);

  metrics.responsive.push(
    await captureResponsive(browser, 'tablet-light', {
      width: 768,
      height: 1024,
      theme: 'light',
      filePrefix: 'tablet-light',
    }),
  );
  metrics.responsive.push(
    await captureResponsive(browser, 'tablet-dark', {
      width: 768,
      height: 1024,
      theme: 'dark',
      filePrefix: 'tablet-dark',
    }),
  );
  metrics.responsive.push(
    await captureResponsive(browser, 'mobile-light', {
      width: 390,
      height: 844,
      theme: 'light',
      filePrefix: 'mobile-light',
    }),
  );
  metrics.responsive.push(
    await captureResponsive(browser, 'mobile-dark', {
      width: 390,
      height: 844,
      theme: 'dark',
      filePrefix: 'mobile-dark',
    }),
  );
  metrics.responsive.push(
    await captureResponsive(browser, 'short-dark', {
      width: 1280,
      height: 560,
      theme: 'dark',
      filePrefix: 'short-dark',
    }),
  );

  const files = fs
    .readdirSync(OUT_DIR)
    .filter((f) => f.endsWith('.png'))
    .sort();
  metrics.captureFiles = files;

  fs.writeFileSync(path.join(OUT_DIR, 'metrics.json'), JSON.stringify(metrics, null, 2));
  console.log(`Captured ${files.length} PNGs + metrics.json`);
} finally {
  await browser.close();
  server.close();
}
