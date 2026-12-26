/* =====================================================================
   PLAYWRIGHT CAPTURE & AUDIT SUITE — LOCKED #159 HERO (C2)
   Serves prototypes/web-site/ on port 4175, captures into
   captures/159-hero-c2/, and asserts:
   - 0 console errors, 0 page errors, 0 horizontal overflow
   - 7/7 loaded fonts, h1Count === 1, opacity === "1" LCP
   - 04C steady-scroll peak < 100
   - ?bar=0 datum rail alignment === ["center","center","center"]
   - Minimal throwaway bar (zero variant buttons) & Band-2 stub marker
   - Exact C2 idle invariants: rotatedTiles === [8, 15], tile2Rotated === false,
     c2MidRotateFlashPaths === 0, maxGapSeen === 0, maxTrackDeviationPx < 0.01,
     hiddenCellViolation === false
   - Zoom keyframes + 640×480 close-up crops (Dark & Light) & Band-2 opacity >= 0.98
   ===================================================================== */

import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const OUT_DIR = path.join(__dirname, "captures", "159-hero-c2");
fs.rmSync(OUT_DIR, { recursive: true, force: true });
fs.mkdirSync(OUT_DIR, { recursive: true });

const require = createRequire(import.meta.url);
const { chromium } = require(
  "/home/owaiss/.local/share/mise/installs/node/26.14.0/lib/node_modules/@playwright/cli/node_modules/playwright"
);
const EXECUTABLE_PATH =
  "/home/owaiss/.cache/ms-playwright/chromium-1260/chrome-linux64/chrome";

const PORT = 4175;
const MIME = {
  ".html": "text/html; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".js": "application/javascript; charset=utf-8",
  ".mjs": "application/javascript; charset=utf-8",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".json": "application/json"
};

const DESKTOP_EMPTY = [3, 4, 5, 10, 11];

function startServer() {
  return new Promise((resolve) => {
    const server = http.createServer((req, res) => {
      const urlPath = (req.url || "/").split("?")[0];
      const rel = urlPath === "/" ? "index.html" : urlPath.replace(/^\/+/, "");
      const filePath = path.join(__dirname, rel);
      if (!filePath.startsWith(__dirname) || !fs.existsSync(filePath)) {
        res.writeHead(404);
        res.end("Not found");
        return;
      }
      const ext = path.extname(filePath);
      res.writeHead(200, { "Content-Type": MIME[ext] || "application/octet-stream" });
      fs.createReadStream(filePath).pipe(res);
    });
    server.listen(PORT, "127.0.0.1", () => {
      resolve({ server, baseUrl: `http://127.0.0.1:${PORT}` });
    });
  });
}

async function waitSettle(page, ms = 1200) {
  await page.evaluate(() => document.fonts.ready);
  await page.waitForTimeout(ms);
}

async function waitForDbg(page, pred, timeoutMs = 14000, stepMs = 45) {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    const dbg = await page.evaluate(() => window.__lomusHeroDebug);
    if (pred(dbg)) return dbg;
    await page.waitForTimeout(stepMs);
  }
  return page.evaluate(() => window.__lomusHeroDebug);
}

async function getH1PaintInfo(page) {
  return page.evaluate(() => {
    const h1s = document.querySelectorAll("h1");
    const h1 = h1s[0];
    if (!h1) return { found: false, h1Count: 0 };
    const cs = getComputedStyle(h1);
    return {
      found: true,
      h1Count: h1s.length,
      tag: h1.tagName,
      fontFamily: cs.fontFamily,
      fontSize: cs.fontSize,
      opacity: cs.opacity
    };
  });
}

async function checkBarClearance(page) {
  return page.evaluate(() => {
    const bar = document.getElementById("protoBar");
    const counter = document.getElementById("variantCounter");
    if (!bar || !counter) return { ok: true, gapPx: 999 };
    const br = bar.getBoundingClientRect();
    const cr = counter.getBoundingClientRect();
    return {
      ok: br.right + 8 <= cr.left || br.top >= cr.bottom || cr.top >= br.bottom,
      gapPx: Number((cr.left - br.right).toFixed(1))
    };
  });
}

async function main() {
  const { server, baseUrl } = await startServer();
  const browser = await chromium.launch({
    executablePath: EXECUTABLE_PATH,
    headless: true
  });

  const consoleErrors = [];
  const pageErrors = [];
  const capturedFiles = [];
  const overflowFailures = [];
  const barClearance = {};
  const lcpAudit = {};
  const zoomTelemetry = {};
  const idleSequences = {};
  const bar0Alignment = {};
  const pinHeights = {};
  let loadedFonts = [];
  let c2MidRotateFlashPaths = 0;
  let peak04c = 0;
  let variantBtnCount = -1;
  let band2StubPresent = false;
  let reducedPhase = null;
  let guardrails = {};

  try {
    const ctx = await browser.newContext({
      viewport: { width: 1440, height: 900 },
      deviceScaleFactor: 1
    });
    const page = await ctx.newPage();

    page.on("console", (msg) => {
      if (msg.type() === "error") consoleErrors.push(msg.text());
    });
    page.on("pageerror", (err) => {
      pageErrors.push(err.message);
    });

    const saveShot = async (filename, clip = null) => {
      const fullPath = path.join(OUT_DIR, filename);
      const opts = { path: fullPath, fullPage: false };
      if (clip) opts.clip = clip;
      await page.screenshot(opts);
      capturedFiles.push(filename);
    };

    const checkOverflow = async (label) => {
      const res = await page.evaluate(() => ({
        scrollWidth: document.documentElement.scrollWidth,
        innerWidth: window.innerWidth
      }));
      if (res.scrollWidth > res.innerWidth) {
        overflowFailures.push({ label, ...res });
      }
      return res;
    };

    /* 1. Desktop 1440×900 Light & Dark t0 captures + ?bar=0 */
    await page.setViewportSize({ width: 1440, height: 900 });
    for (const theme of ["light", "dark"]) {
      await page.goto(`${baseUrl}/?theme=${theme}&motion=full&bar=1`, {
        waitUntil: "domcontentloaded"
      });
      lcpAudit[theme] = await getH1PaintInfo(page);
      await page.evaluate(() => document.fonts.ready);
      if (theme === "dark") {
        loadedFonts = await page.evaluate(() =>
          Array.from(document.fonts)
            .filter((f) => f.status === "loaded")
            .map((f) => `${f.family}:${f.weight}`)
            .filter((val, idx, arr) => arr.indexOf(val) === idx)
        );
        const domChecks = await page.evaluate(() => {
          const text = document.body.innerText;
          return {
            variantBtnCount: document.querySelectorAll("[data-set-variant]").length,
            band2StubPresent: document.querySelector("[data-band2-stub]") !== null,
            pinHeightVh: window.__HERO_LAB__.getState().pinHeightVh,
            hasMIT: text.includes("MIT"),
            hasSHA256: text.includes("SHA-256"),
            hasTempR2: text.includes("temporary R2 staging"),
            hasAndroidPlanned: text.includes("Android Planned"),
            hasTitleLomus: text.includes("Lomus") && !/\bLOMUS\b/.test(text.replace(/LOMUS/g, (m) => m)),
            hasShiftM: /Shift\+M/i.test(document.documentElement.outerHTML)
          };
        });
        variantBtnCount = domChecks.variantBtnCount;
        band2StubPresent = domChecks.band2StubPresent;
        pinHeights["1440x900"] = domChecks.pinHeightVh;
        guardrails = {
          hasMIT: domChecks.hasMIT,
          hasSHA256: domChecks.hasSHA256,
          hasTempR2: domChecks.hasTempR2,
          hasAndroidPlanned: domChecks.hasAndroidPlanned,
          hasShiftM: domChecks.hasShiftM
        };
      }
      await waitForDbg(
        page,
        (d) => d && d.cycleIdx === 0 && d.phase === "travel" && (d.activePaths[0]?.currentU || 0) >= 0.30
      );
      await checkOverflow(`desktop-${theme}-t0`);
      barClearance[`1440-${theme}`] = await checkBarClearance(page);
      await saveShot(`desktop-${theme}-t0.png`);

      /* ?bar=0 datum rail vertical symmetry check */
      await page.goto(`${baseUrl}/?theme=${theme}&motion=full&bar=0`, {
        waitUntil: "networkidle"
      });
      await waitForDbg(
        page,
        (d) => d && d.cycleIdx === 0 && d.phase === "travel" && (d.activePaths[0]?.currentU || 0) >= 0.30
      );
      bar0Alignment[theme] = await page.evaluate(() =>
        Array.from(document.querySelectorAll(".varC-datum-cell")).map(
          (c) => getComputedStyle(c).justifyContent
        )
      );
      await saveShot(`desktop-${theme}-bar0.png`);
    }

    /* 04C steady-scroll peak (~900px/s glide) */
    await page.goto(`${baseUrl}/?theme=dark&motion=full&bar=1`, { waitUntil: "networkidle" });
    await waitSettle(page, 250);
    for (let i = 0; i < 28; i++) {
      await page.mouse.wheel(0, 45);
      await page.waitForTimeout(50);
      const s = await page.evaluate(() => window.__HERO_LAB__.getState().score04c);
      if (s > peak04c) peak04c = s;
    }

    /* 2. Responsive matrix */
    const extraViewports = [
      { w: 1280, h: 720, theme: "dark", name: "1280x720-dark.png" },
      { w: 1280, h: 720, theme: "light", name: "1280x720-light.png" },
      { w: 1920, h: 1080, theme: "dark", name: "1920x1080-dark.png" },
      { w: 768, h: 1024, theme: "light", name: "768x1024-light.png" },
      { w: 390, h: 844, theme: "dark", name: "390x844-dark.png" },
      { w: 390, h: 844, theme: "light", name: "390x844-light.png" }
    ];
    for (const ev of extraViewports) {
      await page.setViewportSize({ width: ev.w, height: ev.h });
      await page.goto(`${baseUrl}/?theme=${ev.theme}&motion=full&bar=1`, {
        waitUntil: "networkidle"
      });
      await waitSettle(page, 1200);
      await checkOverflow(ev.name);
      if (ev.w === 1280 && ev.theme === "dark") {
        barClearance["1280-dark"] = await checkBarClearance(page);
      }
      await saveShot(ev.name);
    }

    /* Short desktop pin height check (1280x560 -> 120vh) */
    await page.setViewportSize({ width: 1280, height: 560 });
    await page.goto(`${baseUrl}/?theme=dark&motion=full&bar=1`, { waitUntil: "domcontentloaded" });
    pinHeights["1280x560"] = await page.evaluate(() => window.__HERO_LAB__.getState().pinHeightVh);

    /* Reduced motion 1440×900 Light */
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${baseUrl}/?theme=light&motion=reduced&bar=1`, {
      waitUntil: "networkidle"
    });
    await waitSettle(page, 350);
    await checkOverflow("desktop-light-reduced");
    reducedPhase = await page.evaluate(() => window.__lomusHeroDebug?.phase || null);
    await saveShot("desktop-light-reduced.png");

    /* 3. Zoom keyframes + 640×480 close-up crops (Dark & Light) */
    const zoomFullP = [0.0, 0.22, 0.26, 0.28, 0.34, 0.44, 0.58, 0.72, 1.0];
    const zoomCropP = [0.22, 0.26, 0.28, 0.34, 0.44, 0.58];
    for (const theme of ["dark", "light"]) {
      zoomTelemetry[theme] = [];
      await page.goto(`${baseUrl}/?theme=${theme}&motion=full&bar=1`, {
        waitUntil: "networkidle"
      });
      await waitSettle(page, 1150);

      for (const p of zoomFullP) {
        await page.evaluate((frac) => window.__HERO_LAB__.scrollToProgress(frac), p);
        await page.waitForTimeout(p >= 0.72 ? 320 : 120);
        const info = await page.evaluate(() => ({
          dbg: window.__lomusHeroDebug,
          band2ContentOpacity: document.getElementById("band2Content")?.style.opacity || ""
        }));
        zoomTelemetry[theme].push({
          p,
          portalOpacity: info.dbg.portalOpacity,
          portalRect: info.dbg.portalRect,
          band2ContentOpacity: Number(info.band2ContentOpacity || 0)
        });
        const tag = String(Math.round(p * 100)).padStart(3, "0");
        await saveShot(`zoom-${theme}-p${tag}.png`);
      }

      const pinchCenter = await page.evaluate(() => {
        const d = window.__lomusHeroDebug.pinch;
        return { x: d.cx, y: d.cy + 49 };
      });
      const cropClip = {
        x: Math.max(0, Math.round(pinchCenter.x - 320)),
        y: Math.max(0, Math.round(pinchCenter.y - 240)),
        width: 640,
        height: 480
      };
      for (const p of zoomCropP) {
        await page.evaluate((frac) => window.__HERO_LAB__.scrollToProgress(frac), p);
        await page.waitForTimeout(110);
        const tag = String(Math.round(p * 100)).padStart(3, "0");
        await saveShot(`zoom-crop-${theme}-p${tag}.png`, cropClip);
      }
    }

    /* 4. C2 idle multi-frame sequences (f0..f4 Dark & Light) */
    for (const theme of ["dark", "light"]) {
      await page.goto(`${baseUrl}/?theme=${theme}&motion=full&bar=1`, {
        waitUntil: "networkidle"
      });
      await page.evaluate(() => document.fonts.ready);

      const frames = [];
      const recordFrame = async (f, dbg) => {
        frames.push({
          frame: f,
          phase: dbg.phase,
          cycleIdx: dbg.cycleIdx,
          subMode: dbg.subMode,
          rotations: dbg.rotations,
          maxTrackDeviationPx: dbg.maxTrackDeviationPx,
          activePaths: dbg.activePaths.map((ap) => ({
            id: ap.id,
            tileIndices: ap.tileIndices,
            pointCount: ap.pointCount,
            length: ap.length,
            maxGap: ap.maxGap,
            currentU: ap.currentU,
            currentPoint: ap.currentPoint
          }))
        });
        await saveShot(`idle-${theme}-f${f}.png`);
      };

      await recordFrame(0, await waitForDbg(page, (d) => d.subMode === "archival-loop" && d.phase === "travel" && (d.activePaths[0]?.currentU || 0) >= 0.32));
      const rotDbg = await waitForDbg(page, (d) => d.subMode === "pinch-meridian" && d.phase === "rotate");
      c2MidRotateFlashPaths += await page.evaluate(() => document.querySelectorAll(".conduit-flash-layer path").length);
      await recordFrame(1, rotDbg);
      await recordFrame(2, await waitForDbg(page, (d) => d.subMode === "pinch-meridian" && d.phase === "travel" && (d.activePaths[0]?.currentU || 0) >= 0.58));
      await recordFrame(3, await waitForDbg(page, (d) => d.subMode === "pinch-quartet" && d.phase === "rotate"));
      await recordFrame(4, await waitForDbg(page, (d) => d.subMode === "pinch-quartet" && d.phase === "travel" && (d.activePaths[0]?.currentU || 0) >= 0.45));

      const baseRot = frames[0].rotations;
      const changedTileSet = new Set();
      let hiddenViolation = false;
      let tile2Rotated = false;
      let maxGapSeen = 0;
      let maxDevSeen = 0;

      for (const fr of frames) {
        fr.rotations.forEach((deg, idx) => {
          if (deg !== baseRot[idx]) changedTileSet.add(idx);
        });
        if (fr.rotations[2] !== 0) tile2Rotated = true;
        if (fr.maxTrackDeviationPx > maxDevSeen) maxDevSeen = fr.maxTrackDeviationPx;
        for (const ap of fr.activePaths) {
          if (ap.maxGap > maxGapSeen) maxGapSeen = ap.maxGap;
          if (ap.tileIndices.some((i) => DESKTOP_EMPTY.includes(i))) hiddenViolation = true;
        }
      }

      idleSequences[theme] = {
        rotatedTiles: Array.from(changedTileSet).sort((a, b) => a - b),
        tile2Rotated,
        hiddenCellViolation: hiddenViolation,
        maxGapSeen,
        maxTrackDeviationPx: maxDevSeen,
        frames
      };
    }

    const report = {
      capturedCount: capturedFiles.length,
      outDir: OUT_DIR,
      consoleErrors,
      pageErrors,
      overflowFailures,
      loadedFonts,
      lcpAudit,
      barClearance,
      bar0Alignment,
      pinHeights,
      variantBtnCount,
      band2StubPresent,
      guardrails,
      c2MidRotateFlashPaths,
      peak04c,
      reducedPhase,
      zoomTelemetry,
      idleSequences,
      files: capturedFiles
    };

    fs.writeFileSync(path.join(OUT_DIR, "audit-report.json"), JSON.stringify(report, null, 2));
    console.log(JSON.stringify({
      capturedCount: report.capturedCount,
      consoleErrors: report.consoleErrors.length,
      pageErrors: report.pageErrors.length,
      overflowFailures: report.overflowFailures.length,
      loadedFonts: report.loadedFonts,
      lcpAudit: report.lcpAudit,
      barClearance: report.barClearance,
      bar0Alignment: report.bar0Alignment,
      pinHeights: report.pinHeights,
      variantBtnCount: report.variantBtnCount,
      band2StubPresent: report.band2StubPresent,
      guardrails: report.guardrails,
      c2MidRotateFlashPaths: report.c2MidRotateFlashPaths,
      peak04c: report.peak04c,
      reducedPhase: report.reducedPhase,
      zoomP072OpDark: report.zoomTelemetry.dark.find((z) => z.p === 0.72)?.band2ContentOpacity,
      zoomP072OpLight: report.zoomTelemetry.light.find((z) => z.p === 0.72)?.band2ContentOpacity,
      idleSummary: Object.fromEntries(
        Object.entries(idleSequences).map(([k, val]) => [
          k,
          {
            rotatedTiles: val.rotatedTiles,
            tile2Rotated: val.tile2Rotated,
            hiddenCellViolation: val.hiddenCellViolation,
            maxGapSeen: val.maxGapSeen,
            maxTrackDeviationPx: val.maxTrackDeviationPx
          }
        ])
      )
    }, null, 2));

    const failures = [];
    if (consoleErrors.length) failures.push(`consoleErrors: ${consoleErrors.length}`);
    if (pageErrors.length) failures.push(`pageErrors: ${pageErrors.length}`);
    if (overflowFailures.length) failures.push(`overflowFailures: ${JSON.stringify(overflowFailures)}`);
    if (loadedFonts.length !== 7) failures.push(`loadedFonts !== 7: ${loadedFonts.length}`);
    if (variantBtnCount !== 0) failures.push(`variantBtnCount !== 0: ${variantBtnCount}`);
    if (!band2StubPresent) failures.push("data-band2-stub missing");
    if (guardrails.hasShiftM) failures.push("Shift+M found in DOM");
    if (!guardrails.hasMIT || !guardrails.hasSHA256 || !guardrails.hasTempR2 || !guardrails.hasAndroidPlanned) {
      failures.push(`#152 guardrail copy missing: ${JSON.stringify(guardrails)}`);
    }
    if (c2MidRotateFlashPaths !== 0) failures.push(`c2MidRotateFlashPaths != 0: ${c2MidRotateFlashPaths}`);
    if (peak04c >= 100) failures.push(`peak04c >= 100: ${peak04c}`);
    for (const theme of ["light", "dark"]) {
      if (lcpAudit[theme]?.h1Count !== 1 || lcpAudit[theme]?.opacity !== "1") {
        failures.push(`LCP failed for ${theme}`);
      }
      if (!bar0Alignment[theme] || bar0Alignment[theme].some((v) => v !== "center")) {
        failures.push(`bar=0 datum rail not centered (${theme}): ${JSON.stringify(bar0Alignment[theme])}`);
      }
      const p72 = zoomTelemetry[theme].find((z) => z.p === 0.72)?.band2ContentOpacity ?? 0;
      if (p72 < 0.98) failures.push(`band2ContentOpacity < 0.98 at p=0.72 (${theme}): ${p72}`);
      const seq = idleSequences[theme];
      if (JSON.stringify(seq.rotatedTiles) !== "[8,15]") {
        failures.push(`${theme} rotatedTiles !== [8,15]: ${JSON.stringify(seq.rotatedTiles)}`);
      }
      if (seq.tile2Rotated) failures.push(`${theme} rotated tile 2!`);
      if (seq.hiddenCellViolation) failures.push(`${theme} traversed hidden desktop cell!`);
      if (seq.maxGapSeen !== 0) failures.push(`${theme} maxGapSeen !== 0: ${seq.maxGapSeen}`);
      if (seq.maxTrackDeviationPx >= 0.01) {
        failures.push(`${theme} maxTrackDeviationPx >= 0.01: ${seq.maxTrackDeviationPx}`);
      }
    }
    if (failures.length) {
      console.error("ASSERTION FAILURES:", failures);
      process.exitCode = 1;
    }
  } finally {
    await browser.close();
    server.close();
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
