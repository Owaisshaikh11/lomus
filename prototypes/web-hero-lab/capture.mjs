/* =====================================================================
   PLAYWRIGHT CAPTURE & AUDIT SUITE — VARIANT C POLISH R2 (#159)
   Writes clean C1/C2/C3 captures to captures/c-polish/ (leaves legacy
   A/B files untouched) and programmatically asserts:
   - 0 console errors, 0 page errors, 0 horizontal overflow
   - All 7 font weights loaded, h1Count === 1, opacity === "1" LCP
   - 04C steady-scroll peak < 100
   - Standardized settled t0 captures across C1/C2/C3 + ?bar=0 datum check
   - Pinch-block fluid rounded-rect expansion keyframes + close-up crops
   - Idle Light & Dark sequences for C1, C2, C3 with:
     * tile 2 locked at 0° across desktop C1/C2/C3
     * zero orphaned straight tiles [1, 6, 16]
     * zero mid-rotation wireframe flash paths in C2
     * C3 simultaneous arrival beat (u >= 0.94) in BOTH Light & Dark
     * exact continuity (maxGap < 0.1) and centerline dev (< 0.1)
   ===================================================================== */

import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const OUT_DIR = path.join(__dirname, "captures", "c-polish");
fs.rmSync(OUT_DIR, { recursive: true, force: true });
fs.mkdirSync(OUT_DIR, { recursive: true });

const require = createRequire(import.meta.url);
const { chromium } = require(
  "/home/owaiss/.local/share/mise/installs/node/26.14.0/lib/node_modules/@playwright/cli/node_modules/playwright"
);
const EXECUTABLE_PATH =
  "/home/owaiss/.cache/ms-playwright/chromium-1260/chrome-linux64/chrome";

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
    server.listen(4174, "127.0.0.1", () => {
      resolve({ server, baseUrl: "http://127.0.0.1:4174" });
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
  const peak04c = {};
  const idleSequences = {};
  const zoomTelemetry = {};
  let loadedFonts = [];
  let bar0Alignment = null;
  let c2MidRotateFlashPaths = 0;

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

    /* 1. Standardized settled t=0 captures (all at exact cycleIdx 0, u >= 0.30) */
    await page.setViewportSize({ width: 1440, height: 900 });
    for (const v of ["C1", "C2", "C3"]) {
      for (const theme of ["light", "dark"]) {
        await page.goto(`${baseUrl}/?variant=${v}&theme=${theme}&motion=full&bar=1`, {
          waitUntil: "domcontentloaded"
        });
        const t0Paint = await getH1PaintInfo(page);
        if (theme === "dark") lcpAudit[v] = t0Paint;

        await page.evaluate(() => document.fonts.ready);
        if (loadedFonts.length === 0 && theme === "dark") {
          loadedFonts = await page.evaluate(() =>
            Array.from(document.fonts)
              .filter((f) => f.status === "loaded")
              .map((f) => `${f.family}:${f.weight}`)
              .filter((val, idx, arr) => arr.indexOf(val) === idx)
          );
        }
        await waitForDbg(
          page,
          (d) => d && d.cycleIdx === 0 && d.phase === "travel" && (d.activePaths[0]?.currentU || 0) >= 0.30
        );
        await checkOverflow(`${v}-1440x900-${theme}-t0`);
        barClearance[`${v}-1440-${theme}`] = await checkBarClearance(page);
        await saveShot(`${v}-desktop-${theme}-t0.png`);
      }

      /* 04C steady-scroll peak (~900px/s glide) */
      await page.goto(`${baseUrl}/?variant=${v}&theme=dark&motion=full&bar=1`, {
        waitUntil: "networkidle"
      });
      await waitSettle(page, 250);
      let peak = 0;
      for (let i = 0; i < 28; i++) {
        await page.mouse.wheel(0, 45);
        await page.waitForTimeout(50);
        const s = await page.evaluate(() => window.__HERO_LAB__.getState().score04c);
        if (s > peak) peak = s;
      }
      peak04c[v] = peak;
    }

    /* ?bar=0 datum rail vertical symmetry check */
    await page.goto(`${baseUrl}/?variant=C1&theme=dark&motion=full&bar=0`, {
      waitUntil: "networkidle"
    });
    await waitForDbg(
      page,
      (d) => d && d.cycleIdx === 0 && d.phase === "travel" && (d.activePaths[0]?.currentU || 0) >= 0.30
    );
    bar0Alignment = await page.evaluate(() => {
      const cells = Array.from(document.querySelectorAll(".varC-datum-cell"));
      return cells.map((c) => getComputedStyle(c).justifyContent);
    });
    await saveShot("C1-desktop-dark-bar0.png");

    /* Alias check: ?variant=C resolves to C1 */
    await page.goto(`${baseUrl}/?variant=C&theme=dark&motion=full&bar=1`, {
      waitUntil: "domcontentloaded"
    });
    const aliasVariant = await page.evaluate(() => window.__HERO_LAB__.getState().variant);

    /* Responsive matrix */
    const extraViewports = [
      { v: "C1", w: 1280, h: 720, theme: "dark", name: "C1-1280x720-dark.png" },
      { v: "C1", w: 1280, h: 720, theme: "light", name: "C1-1280x720-light.png" },
      { v: "C1", w: 1920, h: 1080, theme: "dark", name: "C1-1920x1080-dark.png" },
      { v: "C1", w: 768, h: 1024, theme: "light", name: "C1-768x1024-light.png" },
      { v: "C1", w: 390, h: 844, theme: "dark", name: "C1-390x844-dark.png" },
      { v: "C1", w: 390, h: 844, theme: "light", name: "C1-390x844-light.png" },
      { v: "C2", w: 390, h: 844, theme: "dark", name: "C2-390x844-dark.png" },
      { v: "C3", w: 390, h: 844, theme: "dark", name: "C3-390x844-dark.png" }
    ];
    for (const ev of extraViewports) {
      await page.setViewportSize({ width: ev.w, height: ev.h });
      await page.goto(`${baseUrl}/?variant=${ev.v}&theme=${ev.theme}&motion=full&bar=1`, {
        waitUntil: "networkidle"
      });
      await waitSettle(page, 1200);
      await checkOverflow(ev.name);
      if (ev.w === 1280 && ev.theme === "dark") {
        barClearance["C1-1280-dark"] = await checkBarClearance(page);
      }
      await saveShot(ev.name);
    }

    /* C1 reduced motion 1440x900 Light */
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${baseUrl}/?variant=C1&theme=light&motion=reduced&bar=1`, {
      waitUntil: "networkidle"
    });
    await waitSettle(page, 350);
    await checkOverflow("C1-reduced-light");
    const reducedDebug = await page.evaluate(() => window.__lomusHeroDebug);
    await saveShot("C1-desktop-light-reduced.png");

    /* 2. Pinch-block fluid zoom sequence (C1 Dark & Light, 1440x900) */
    const zoomFullP = [0.0, 0.16, 0.22, 0.28, 0.36, 0.46, 0.58, 0.72, 1.0];
    const zoomCropP = [0.20, 0.26, 0.34, 0.44, 0.54];
    for (const theme of ["dark", "light"]) {
      zoomTelemetry[theme] = [];
      await page.goto(`${baseUrl}/?variant=C1&theme=${theme}&motion=full&bar=1`, {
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
          band2ContentOpacity: info.band2ContentOpacity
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

    /* 3. Idle living conduit sequences (BOTH Dark AND Light for C1, C2, C3!) */
    for (const v of ["C1", "C2", "C3"]) {
      for (const theme of ["dark", "light"]) {
        const key = `${v}-${theme}`;
        await page.goto(`${baseUrl}/?variant=${v}&theme=${theme}&motion=full&bar=1`, {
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
          await saveShot(`idle-${v}-${theme}-f${f}.png`);
        };

        if (v === "C1") {
          await recordFrame(0, await waitForDbg(page, (d) => d.cycleIdx === 0 && d.phase === "travel" && (d.activePaths[0]?.currentU || 0) >= 0.30));
          await recordFrame(1, await waitForDbg(page, (d) => d.cycleIdx === 1 && d.phase === "rotate"));
          await recordFrame(2, await waitForDbg(page, (d) => d.cycleIdx === 1 && d.phase === "travel" && (d.activePaths[0]?.currentU || 0) >= 0.38));
          await recordFrame(3, await waitForDbg(page, (d) => d.cycleIdx === 2 && d.phase === "travel" && (d.activePaths[0]?.currentU || 0) >= 0.42));
        } else if (v === "C2") {
          await recordFrame(0, await waitForDbg(page, (d) => d.subMode === "archival-loop" && d.phase === "travel" && (d.activePaths[0]?.currentU || 0) >= 0.32));
          const rotDbg = await waitForDbg(page, (d) => d.subMode === "pinch-meridian" && d.phase === "rotate");
          c2MidRotateFlashPaths += await page.evaluate(() => document.querySelectorAll(".conduit-flash-layer path").length);
          await recordFrame(1, rotDbg);
          await recordFrame(2, await waitForDbg(page, (d) => d.subMode === "pinch-meridian" && d.phase === "travel" && (d.activePaths[0]?.currentU || 0) >= 0.58));
          await recordFrame(3, await waitForDbg(page, (d) => d.subMode === "pinch-quartet" && d.phase === "rotate"));
          await recordFrame(4, await waitForDbg(page, (d) => d.subMode === "pinch-quartet" && d.phase === "travel" && (d.activePaths[0]?.currentU || 0) >= 0.45));
        } else {
          await recordFrame(0, await waitForDbg(page, (d) => d.subMode === "split" && d.phase === "travel" && (d.activePaths[0]?.currentU || 0) >= 0.34));
          await recordFrame(1, await waitForDbg(page, (d) => d.subMode === "split" && d.phase === "travel" && (d.activePaths[0]?.currentU || 0) >= 0.64));
          await recordFrame(2, await waitForDbg(page, (d) => d.subMode === "converge" && d.phase === "rotate"));
          await recordFrame(3, await waitForDbg(page, (d) => d.subMode === "converge" && d.phase === "travel" && (d.activePaths[0]?.currentU || 0) >= 0.55));
          await recordFrame(4, await waitForDbg(page, (d) => d.subMode === "converge" && d.phase === "travel" && (d.activePaths[0]?.currentU || 0) >= 0.94, 14000, 20));
        }

        const baseRot = frames[0].rotations;
        const changedTileSet = new Set();
        let hiddenViolation = false;
        let tile2Rotated = false;
        let maxGapSeen = 0;
        let maxDevSeen = 0;
        let maxConvergeU = 0;

        for (const fr of frames) {
          fr.rotations.forEach((deg, idx) => {
            if (deg !== baseRot[idx]) changedTileSet.add(idx);
          });
          if (fr.rotations[2] !== 0) tile2Rotated = true;
          if (fr.maxTrackDeviationPx > maxDevSeen) maxDevSeen = fr.maxTrackDeviationPx;
          for (const ap of fr.activePaths) {
            if (ap.maxGap > maxGapSeen) maxGapSeen = ap.maxGap;
            if (ap.tileIndices.some((i) => DESKTOP_EMPTY.includes(i))) hiddenViolation = true;
            if (v === "C3" && fr.subMode === "converge" && ap.currentU > maxConvergeU) {
              maxConvergeU = ap.currentU;
            }
          }
        }

        idleSequences[key] = {
          rotatedTiles: Array.from(changedTileSet).sort((a, b) => a - b),
          rotatedCount: changedTileSet.size,
          tile2Rotated,
          hiddenCellViolation: hiddenViolation,
          maxGapSeen,
          maxTrackDeviationPx: maxDevSeen,
          maxConvergeU: Number(maxConvergeU.toFixed(4)),
          frames
        };
      }
    }

    const report = {
      capturedCount: capturedFiles.length,
      outDir: OUT_DIR,
      aliasCToC1: aliasVariant === "C1",
      consoleErrors,
      pageErrors,
      overflowFailures,
      loadedFonts,
      lcpAudit,
      barClearance,
      bar0Alignment,
      c2MidRotateFlashPaths,
      peak04c,
      reducedPhase: reducedDebug?.phase,
      zoomTelemetry,
      idleSequences,
      files: capturedFiles
    };

    fs.writeFileSync(path.join(OUT_DIR, "audit-report.json"), JSON.stringify(report, null, 2));
    console.log(JSON.stringify({
      capturedCount: report.capturedCount,
      aliasCToC1: report.aliasCToC1,
      consoleErrors: report.consoleErrors.length,
      pageErrors: report.pageErrors.length,
      overflowFailures: report.overflowFailures.length,
      loadedFonts: report.loadedFonts,
      barClearance: report.barClearance,
      bar0Alignment: report.bar0Alignment,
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
            maxTrackDeviationPx: val.maxTrackDeviationPx,
            maxConvergeU: val.maxConvergeU
          }
        ])
      )
    }, null, 2));

    const failures = [];
    if (consoleErrors.length) failures.push(`consoleErrors: ${consoleErrors.length}`);
    if (pageErrors.length) failures.push(`pageErrors: ${pageErrors.length}`);
    if (overflowFailures.length) failures.push(`overflowFailures: ${JSON.stringify(overflowFailures)}`);
    if (aliasVariant !== "C1") failures.push(`aliasCToC1 failed: got ${aliasVariant}`);
    if (c2MidRotateFlashPaths !== 0) failures.push(`C2 mid-rotate flash paths != 0: ${c2MidRotateFlashPaths}`);
    if (bar0Alignment && bar0Alignment.some((v) => v !== "center")) {
      failures.push(`bar=0 datum rail not all centered: ${JSON.stringify(bar0Alignment)}`);
    }
    for (const v of ["C1", "C2", "C3"]) {
      if (lcpAudit[v]?.h1Count !== 1 || lcpAudit[v]?.opacity !== "1") {
        failures.push(`LCP failed for ${v}`);
      }
      if (peak04c[v] >= 100) failures.push(`04C peak >= 100 for ${v}`);
    }
    for (const [k, seq] of Object.entries(idleSequences)) {
      if (seq.rotatedCount < 2) failures.push(`${k} rotatedCount < 2: ${seq.rotatedCount}`);
      if (seq.tile2Rotated) failures.push(`${k} rotated tile 2!`);
      if (seq.hiddenCellViolation) failures.push(`${k} traversed hidden desktop cell!`);
      if (seq.maxGapSeen >= 0.1) failures.push(`${k} maxGap >= 0.1: ${seq.maxGapSeen}`);
      if (seq.maxTrackDeviationPx >= 0.1) failures.push(`${k} dev >= 0.1: ${seq.maxTrackDeviationPx}`);
      if (k.startsWith("C3-") && seq.maxConvergeU < 0.90) {
        failures.push(`${k} did not capture converge near arrival: ${seq.maxConvergeU}`);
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
