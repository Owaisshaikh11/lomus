/* =====================================================================
   PLAYWRIGHT CAPTURE & AUDIT SUITE — LOMUS WEB HERO LAB (#159)
   Serves prototypes/web-hero-lab/ over ephemeral 127.0.0.1 HTTP server
   and captures Light/Dark, Desktop/Tablet/Mobile, and 0/25/50/75/100%
   scroll keyframes with JSON audit output.
   ===================================================================== */

import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const OUT_DIR = path.join(__dirname, "captures");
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
    server.listen(0, "127.0.0.1", () => {
      const addr = server.address();
      resolve({ server, baseUrl: `http://127.0.0.1:${addr.port}` });
    });
  });
}

async function waitSettle(page, ms = 1400) {
  await page.evaluate(() => document.fonts.ready);
  await page.waitForTimeout(ms);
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

async function main() {
  const { server, baseUrl } = await startServer();
  const browser = await chromium.launch({
    executablePath: EXECUTABLE_PATH,
    headless: true
  });

  const consoleErrors = [];
  const pageErrors = [];
  const capturedFiles = [];
  const variantAudit = {};
  const overflowFailures = [];
  let loadedFonts = [];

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

    const saveShot = async (filename) => {
      const fullPath = path.join(OUT_DIR, filename);
      await page.screenshot({ path: fullPath, fullPage: false });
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

    for (const v of ["A", "B", "C"]) {
      variantAudit[v] = {};

      /* Desktop 1440x900 Light + Dark with 0/25/50/75/100% keyframes */
      await page.setViewportSize({ width: 1440, height: 900 });
      for (const theme of ["light", "dark"]) {
        await page.goto(`${baseUrl}/?variant=${v}&theme=${theme}&motion=full&bar=1`, {
          waitUntil: "domcontentloaded"
        });

        /* Immediate t=0ms LCP visibility check (before entrance settle) */
        const t0Paint = await getH1PaintInfo(page);
        if (theme === "dark") {
          variantAudit[v].desktopLcpT0 = t0Paint;
        }

        await waitSettle(page, 1450);

        if (theme === "dark" && loadedFonts.length === 0) {
          loadedFonts = await page.evaluate(() =>
            Array.from(document.fonts)
              .filter((f) => f.status === "loaded")
              .map((f) => `${f.family}:${f.weight}`)
              .filter((val, idx, arr) => arr.indexOf(val) === idx)
          );
        }

        const labState = await page.evaluate(() => window.__HERO_LAB__.getState());
        const ov = await checkOverflow(`var${v}-desktop-${theme}-000`);
        if (theme === "dark") {
          variantAudit[v].desktop1440 = { ...labState, overflow: ov };
        }

        /* 0% frame */
        await saveShot(`var${v}-desktop-${theme}-000.png`);

        /* 25%, 50%, 75%, 100% scroll keyframes */
        for (const pct of [25, 50, 75, 100]) {
          await page.evaluate((frac) => window.__HERO_LAB__.scrollToProgress(frac), pct / 100);
          await page.waitForTimeout(pct === 100 ? 820 : 120);
          await checkOverflow(`var${v}-desktop-${theme}-${String(pct).padStart(3, "0")}`);
          await saveShot(`var${v}-desktop-${theme}-${String(pct).padStart(3, "0")}.png`);
        }
      }

      /* Simulated casual steady wheel glide (~900px/s) for 04C peak check */
      await page.goto(`${baseUrl}/?variant=${v}&theme=dark&motion=full&bar=1`, {
        waitUntil: "networkidle"
      });
      await waitSettle(page, 300);
      let peak04c = 0;
      const stepPx = 45; // 45px per 50ms => 900 px/s steady glide
      for (let i = 0; i < 28; i++) {
        await page.mouse.wheel(0, stepPx);
        await page.waitForTimeout(50);
        const s = await page.evaluate(() => window.__HERO_LAB__.getState().score04c);
        if (s > peak04c) peak04c = s;
      }
      variantAudit[v].simulatedSteady900Peak04C = peak04c;

      /* Extra desktop sanity sizes */
      for (const [w, h] of [
        [1280, 720],
        [1920, 1080]
      ]) {
        await page.setViewportSize({ width: w, height: h });
        await page.goto(`${baseUrl}/?variant=${v}&theme=dark&motion=full&bar=1`, {
          waitUntil: "networkidle"
        });
        await waitSettle(page, 1300);
        await checkOverflow(`var${v}-${w}x${h}-dark-000`);
        if (w === 1280) {
          variantAudit[v].desktop1280PinVh = await page.evaluate(
            () => window.__HERO_LAB__.getState().pinHeightVh
          );
        }
        await saveShot(`var${v}-${w}x${h}-dark-000.png`);
      }

      /* Tablet 768x1024 */
      await page.setViewportSize({ width: 768, height: 1024 });
      for (const theme of ["light", "dark"]) {
        await page.goto(`${baseUrl}/?variant=${v}&theme=${theme}&motion=full&bar=0`, {
          waitUntil: "networkidle"
        });
        await waitSettle(page, 1300);
        await checkOverflow(`var${v}-tablet-${theme}-000`);
        await saveShot(`var${v}-tablet-${theme}-000.png`);
        if (theme === "dark") {
          variantAudit[v].tabletPinVh = await page.evaluate(
            () => window.__HERO_LAB__.getState().pinHeightVh
          );
          await page.evaluate(() => window.__HERO_LAB__.scrollToProgress(1));
          await page.waitForTimeout(260);
          await saveShot(`var${v}-tablet-dark-100.png`);
        }
      }

      /* Mobile 390x844 */
      await page.setViewportSize({ width: 390, height: 844 });
      for (const theme of ["light", "dark"]) {
        await page.goto(`${baseUrl}/?variant=${v}&theme=${theme}&motion=full&bar=0`, {
          waitUntil: "networkidle"
        });
        await waitSettle(page, 1300);
        await checkOverflow(`var${v}-mobile-${theme}-000`);
        await saveShot(`var${v}-mobile-${theme}-000.png`);
        if (theme === "dark") {
          variantAudit[v].mobilePinVh = await page.evaluate(
            () => window.__HERO_LAB__.getState().pinHeightVh
          );
          await page.evaluate(() => window.__HERO_LAB__.scrollToProgress(1));
          await page.waitForTimeout(260);
          await saveShot(`var${v}-mobile-dark-100.png`);
        }
      }
    }

    /* Reduced-motion sanity captures across all 3 variants (Light) */
    const reducedStates = {};
    await page.setViewportSize({ width: 1440, height: 900 });
    for (const v of ["A", "B", "C"]) {
      await page.goto(`${baseUrl}/?variant=${v}&theme=light&motion=reduced&bar=1`, {
        waitUntil: "networkidle"
      });
      await waitSettle(page, 400);
      reducedStates[v] = await page.evaluate(() => window.__HERO_LAB__.getState());
      await checkOverflow(`var${v}-desktop-light-reduced-000`);
      await saveShot(`var${v}-desktop-light-reduced-000.png`);
    }

    /* Interactive Band 2 proof toggle verification screenshot (Variant C dark @ 100%) */
    await page.goto(`${baseUrl}/?variant=C&theme=dark&motion=full&bar=1`, {
      waitUntil: "networkidle"
    });
    await waitSettle(page, 500);
    await page.evaluate(() => window.__HERO_LAB__.scrollToProgress(1));
    await page.waitForTimeout(820);
    await page.click('[data-proof-tab="id3"]');
    await page.waitForTimeout(200);
    const proofToggleVerified = await page.evaluate(() => ({
      activeKey: window.__HERO_LAB__.getState().proofKey,
      hasTagDiff: document.getElementById("proofTermBody")?.textContent.includes("Vorbis/ID3 tags rewritten") ?? false,
      hashUnchanged: document.getElementById("proofTermBody")?.textContent.includes("UNCHANGED") ?? false
    }));
    await saveShot("varC-band2-proof-toggle.png");

    const h1AssertionsPass = ["A", "B", "C"].every(
      (v) => variantAudit[v].desktopLcpT0?.h1Count === 1 && variantAudit[v].desktopLcpT0?.tag === "H1"
    );

    const report = {
      capturedCount: capturedFiles.length,
      h1AssertionsPass,
      consoleErrors,
      pageErrors,
      overflowFailures,
      loadedFonts,
      reducedStates,
      proofToggleVerified,
      variants: variantAudit,
      files: capturedFiles
    };
    console.log(JSON.stringify(report, null, 2));
  } finally {
    await browser.close();
    server.close();
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
