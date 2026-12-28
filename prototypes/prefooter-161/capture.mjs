/* =====================================================================
   PLAYWRIGHT CAPTURE MATRIX & TELEMETRY — WAYFINDER #161
   Serves prototypes/prefooter-161/ locally on an ephemeral port, captures:
   - 3 variants × 2 themes × 3 viewports × 5 scroll keyframes (clean=1)
   - 04C clearance shots (prompt=1&clean=1) on d1440 & m390 at 50% & 100%
   - 18 horizontal 5-up contact sheets (_strip.png) stitched in-browser canvas
   - telemetry.json with fonts, errors, overflow, bbox overlap, contrast checks
   ===================================================================== */

import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const OUT_DIR =
  "/home/owaiss/.gemini/antigravity-cli/brain/d6da921f-02a5-4548-97b9-03c9531145df/scratch/proto-161/round2";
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

const VARIANTS = ["patchbay", "cantilever", "specimen"];
const THEMES = ["dark", "light"];
const VIEWPORTS = [
  { key: "d1440", width: 1440, height: 900 },
  { key: "t768", width: 768, height: 1024 },
  { key: "m390", width: 390, height: 844 }
];
const KEYFRAMES = [0, 25, 50, 75, 100];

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

function rectsOverlap(a, b) {
  if (!a || !b) return { overlaps: false, areaPx: 0 };
  const xOverlap = Math.max(0, Math.min(a.right, b.right) - Math.max(a.left, b.left));
  const yOverlap = Math.max(0, Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top));
  const area = Math.round(xOverlap * yOverlap);
  return { overlaps: area > 0, areaPx: area, xPx: Math.round(xOverlap), yPx: Math.round(yOverlap) };
}

function parseRgb(str) {
  const m = (str || "").match(/rgba?\((\d+),\s*(\d+),\s*(\d+)/);
  if (!m) return null;
  return [Number(m[1]), Number(m[2]), Number(m[3])];
}

function relLum([r, g, b]) {
  const f = (c) => {
    const s = c / 255;
    return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
  };
  return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b);
}

function contrastRatio(fg, bg) {
  const a = parseRgb(fg);
  const b = parseRgb(bg);
  if (!a || !b) return null;
  const l1 = relLum(a);
  const l2 = relLum(b);
  return Number(((Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05)).toFixed(2));
}

async function waitRafTicks(page, count = 4) {
  await page.evaluate(async (n) => {
    for (let i = 0; i < n; i++) {
      await new Promise((r) => requestAnimationFrame(r));
    }
  }, count);
}

async function stitchStrip(page, pngBuffers, outPath, label) {
  const dataUrls = pngBuffers.map((b) => "data:image/png;base64," + b.toString("base64"));
  const resultUrl = await page.evaluate(async ({ urls, title }) => {
    const imgs = await Promise.all(
      urls.map(
        (u) =>
          new Promise((res, rej) => {
            const img = new Image();
            img.onload = () => res(img);
            img.onerror = rej;
            img.src = u;
          })
      )
    );
    const pad = 14;
    const headerH = 34;
    const thumbW = 360;
    const scale = thumbW / imgs[0].width;
    const thumbH = Math.round(imgs[0].height * scale);
    const cw = pad + imgs.length * (thumbW + pad);
    const ch = headerH + thumbH + pad + 20;
    const canvas = document.createElement("canvas");
    canvas.width = cw;
    canvas.height = ch;
    const ctx = canvas.getContext("2d");
    ctx.fillStyle = "#11151b";
    ctx.fillRect(0, 0, cw, ch);
    ctx.fillStyle = "#f4f2e8";
    ctx.font = "500 13px monospace";
    ctx.fillText(title, pad, 22);
    const labels = ["00%", "25%", "50%", "75%", "100%"];
    imgs.forEach((img, i) => {
      const x = pad + i * (thumbW + pad);
      ctx.drawImage(img, x, headerH, thumbW, thumbH);
      ctx.strokeStyle = "rgba(244,242,232,0.28)";
      ctx.strokeRect(x + 0.5, headerH + 0.5, thumbW - 1, thumbH - 1);
      ctx.fillStyle = "#98a3b3";
      ctx.font = "500 11px monospace";
      ctx.fillText(labels[i], x + 4, headerH + thumbH + 14);
    });
    return canvas.toDataURL("image/png");
  }, { urls: dataUrls, title: label });
  const base64 = resultUrl.replace(/^data:image\/png;base64,/, "");
  fs.writeFileSync(outPath, Buffer.from(base64, "base64"));
}

async function main() {
  const { server, baseUrl } = await startServer();
  const browser = await chromium.launch({
    executablePath: EXECUTABLE_PATH,
    headless: true
  });

  const telemetry = {
    capturedAt: new Date().toISOString(),
    loadedFonts: [],
    consoleErrors: [],
    pageErrors: [],
    forbiddenHits: [],
    combos: [],
    clearance: [],
    contrastSpots: [],
    summary: {}
  };

  const FORBIDDEN_RE = /\b(03C-1|03C|END-OF-REEL|TANGENT KEYSTONES|K-01|K-02|K-03|GPLv3|Shift\+M)\b/gi;

  try {
    const stitchCtx = await browser.newContext({ viewport: { width: 1200, height: 800 } });
    const stitchPage = await stitchCtx.newPage();

    for (const variant of VARIANTS) {
      for (const theme of THEMES) {
        for (const vp of VIEWPORTS) {
          const ctx = await browser.newContext({
            viewport: { width: vp.width, height: vp.height },
            deviceScaleFactor: 1
          });
          const page = await ctx.newPage();
          page.on("console", (msg) => {
            if (msg.type() === "error") {
              telemetry.consoleErrors.push({ combo: `${variant}_${theme}_${vp.key}`, text: msg.text() });
            }
          });
          page.on("pageerror", (err) => {
            telemetry.pageErrors.push({ combo: `${variant}_${theme}_${vp.key}`, text: err.message });
          });

          const url = `${baseUrl}/?v=${variant}&theme=${theme}&motion=live&clean=1`;
          await page.goto(url, { waitUntil: "networkidle" });
          await page.evaluate(() => document.fonts.ready);
          await page.waitForTimeout(300);

          // Collect loaded fonts once
          if (telemetry.loadedFonts.length === 0) {
            telemetry.loadedFonts = await page.evaluate(() =>
              [...document.fonts]
                .filter((f) => f.status === "loaded")
                .map((f) => `${f.family} ${f.weight}`)
                .filter((v, i, a) => a.indexOf(v) === i)
            );
          }

          // Contrast spot checks on desktop
          if (vp.key === "d1440") {
            const spots = await page.evaluate(() => {
              const read = (label, sel, bgSel) => {
                const el = document.querySelector(sel);
                if (!el) return null;
                let bgEl = bgSel ? document.querySelector(bgSel) : el;
                let bg = bgEl ? getComputedStyle(bgEl).backgroundColor : "";
                while (bgEl && (bg === "rgba(0, 0, 0, 0)" || bg === "transparent")) {
                  bgEl = bgEl.parentElement;
                  bg = bgEl ? getComputedStyle(bgEl).backgroundColor : "";
                }
                return { label, fg: getComputedStyle(el).color, bg };
              };
              return [
                read("cta_headline", "#ctaHeading", ".cobalt-surface, .v-specimen"),
                read("cta_desc", ".pb-cta-desc, .cv-cta-desc, .sp-desc", ".cobalt-surface, .v-specimen"),
                read("faq_q", ".faq-q", ".faq-band"),
                read("faq_ans", ".faq-answer", ".faq-band"),
                read("cli_cmd", ".cli-line .t-cmd", ".cli-window"),
                read("cli_str", ".cli-line .t-str", ".cli-window"),
                read("cli_flag", ".cli-line .t-flag", ".cli-window"),
                read("cli_num", ".cli-line .t-num", ".cli-window"),
                read("cli_key", ".cli-line .t-key", ".cli-window"),
                read("cli_meta", ".cli-line .t-meta", ".cli-window"),
                read("footer_link", ".site-footer a:not(.footer-lockup)", ".site-footer")
              ].filter(Boolean);
            });
            for (const s of spots) {
              telemetry.contrastSpots.push({
                combo: `${variant}_${theme}`,
                ...s,
                ratio: contrastRatio(s.fg, s.bg)
              });
            }
          }

          const initDbg = await page.evaluate(() => window.__prefooter161Debug());
          const buffers = [];
          const spineProgressSamples = [];

          for (const pct of KEYFRAMES) {
            const targetY = Math.round((initDbg.maxScroll * pct) / 100);
            await page.evaluate((y) => window.scrollTo({ top: y, behavior: "instant" }), targetY);
            // Allow 0.10 damped lerp + 400ms header polarity transition to progress faithfully
            await page.waitForTimeout(pct === 0 ? 350 : 780);
            await waitRafTicks(page, 12);
            const dbg = await page.evaluate(() => window.__prefooter161Debug());
            spineProgressSamples.push({
              pct,
              progress: dbg.spineProgress,
              target: dbg.spineTarget,
              headerMode: dbg.headerMode,
              scrollY: dbg.scrollY
            });
            const fname = `${variant}_${theme}_${vp.key}_${String(pct).padStart(2, "0")}.png`;
            const buf = await page.screenshot({ path: path.join(OUT_DIR, fname), fullPage: false });
            buffers.push(buf);
          }

          const finalDbg = await page.evaluate(() => window.__prefooter161Debug());
          if (vp.key === "d1440" && theme === "dark") {
            const hits = [...(finalDbg.innerText || "").matchAll(FORBIDDEN_RE)].map((m) => m[0]);
            if (hits.length) {
              telemetry.forbiddenHits.push({ variant, hits: [...new Set(hits)] });
            }
          }

          // Stitch horizontal 5-up contact sheet
          const stripName = `${variant}_${theme}_${vp.key}_strip.png`;
          await stitchStrip(
            stitchPage,
            buffers,
            path.join(OUT_DIR, stripName),
            `${variant.toUpperCase()} · ${theme.toUpperCase()} · ${vp.width}×${vp.height}`
          );

          telemetry.combos.push({
            id: `${variant}_${theme}_${vp.key}`,
            overflow: initDbg.scrollWidth > initDbg.innerWidth,
            scrollWidth: initDbg.scrollWidth,
            innerWidth: initDbg.innerWidth,
            maxScroll: initDbg.maxScroll,
            cliDeadVoidPct: finalDbg.cliDeadVoidPct,
            cvCobaltDeadVoidPct: finalDbg.cvCobaltDeadVoidPct,
            spineRect: initDbg.spineRect,
            spineProgressSamples
          });

          // 04C clearance shots on d1440 and m390 at 100% (plus 50% on d1440)
          if (vp.key === "d1440" || vp.key === "m390") {
            const cUrl = `${baseUrl}/?v=${variant}&theme=${theme}&motion=live&clean=1&prompt=1`;
            await page.goto(cUrl, { waitUntil: "networkidle" });
            await page.evaluate(() => document.fonts.ready);
            await page.waitForTimeout(480); // let 04C unfold finish (380ms)
            const cMax = await page.evaluate(() => window.__prefooter161Debug().maxScroll);
            await page.evaluate((y) => window.scrollTo({ top: y, behavior: "instant" }), cMax);
            await page.waitForTimeout(750);
            await waitRafTicks(page, 8);
            const cDbg = await page.evaluate(() => window.__prefooter161Debug());
            const cName = `${variant}_${theme}_${vp.key}_clearance.png`;
            await page.screenshot({ path: path.join(OUT_DIR, cName), fullPage: false });
            telemetry.clearance.push({
              id: `${variant}_${theme}_${vp.key}`,
              promptRect: cDbg.promptRect,
              spineRect: cDbg.spineRect,
              ctrl03aRect: cDbg.ctrl03aRect,
              lockupRect: cDbg.lockupRect,
              overlapSpine: rectsOverlap(cDbg.promptRect, cDbg.spineRect),
              overlap03A: rectsOverlap(cDbg.promptRect, cDbg.ctrl03aRect),
              overlapLockup: rectsOverlap(cDbg.promptRect, cDbg.lockupRect)
            });

            if (vp.key === "d1440" && theme === "dark") {
              await page.evaluate((y) => window.scrollTo({ top: Math.round(y * 0.5), behavior: "instant" }), cMax);
              await page.waitForTimeout(600);
              await page.screenshot({
                path: path.join(OUT_DIR, `${variant}_${theme}_${vp.key}_clearance_50.png`),
                fullPage: false
              });
            }
          }

          await ctx.close();
        }
      }
    }

    await stitchCtx.close();

    const overflowCount = telemetry.combos.filter((c) => c.overflow).length;
    const overlap03ACount = telemetry.clearance.filter((c) => c.overlap03A.overlaps).length;
    const overlapSpineCount = telemetry.clearance.filter((c) => c.overlapSpine.overlaps).length;
    const overlapLockupCount = telemetry.clearance.filter((c) => c.overlapLockup.overlaps).length;
    const lowContrast = telemetry.contrastSpots.filter((s) => s.ratio !== null && s.ratio < 4.5);
    const desktopDark = telemetry.combos.filter((c) => c.id.endsWith("_dark_d1440"));
    const spineProgressD1440 = Object.fromEntries(
      desktopDark.map((c) => [c.id, c.spineProgressSamples])
    );
    const cliVoidD1440 = Object.fromEntries(
      desktopDark.map((c) => [c.id, { cliDeadVoidPct: c.cliDeadVoidPct, cvCobaltDeadVoidPct: c.cvCobaltDeadVoidPct }])
    );
    const t768HeaderModes = Object.fromEntries(
      telemetry.combos
        .filter((c) => c.id === "cantilever_dark_t768")
        .map((c) => [c.id, c.spineProgressSamples.map((s) => ({ pct: s.pct, headerMode: s.headerMode }))])
    );

    telemetry.summary = {
      combosTotal: telemetry.combos.length,
      overflowCount,
      consoleErrorCount: telemetry.consoleErrors.length,
      pageErrorCount: telemetry.pageErrors.length,
      loadedFontsCount: telemetry.loadedFonts.length,
      clearanceOverlap03A: overlap03ACount,
      clearanceOverlapSpine: overlapSpineCount,
      clearanceOverlapLockup: overlapLockupCount,
      forbiddenHitCount: telemetry.forbiddenHits.length,
      lowContrastSpots: lowContrast,
      cliVoidD1440,
      t768HeaderModes,
      spineProgressD1440
    };

    fs.writeFileSync(path.join(OUT_DIR, "telemetry.json"), JSON.stringify(telemetry, null, 2));
    console.log(JSON.stringify(telemetry.summary, null, 2));
    console.log("Loaded fonts:", telemetry.loadedFonts);
    console.log("Forbidden hits:", telemetry.forbiddenHits);
    console.log("Clearance overlaps vs 03C-1:", telemetry.clearance.filter((c) => c.overlapSpine.overlaps).map((c) => `${c.id}: ${c.overlapSpine.xPx}×${c.overlapSpine.yPx}px`));
    console.log("Clearance overlaps vs 03A:", telemetry.clearance.filter((c) => c.overlap03A.overlaps).map((c) => `${c.id}: ${c.overlap03A.xPx}×${c.overlap03A.yPx}px`));
    console.log("Clearance overlaps vs 1A lockup:", telemetry.clearance.filter((c) => c.overlapLockup.overlaps).map((c) => `${c.id}: ${c.overlapLockup.xPx}×${c.overlapLockup.yPx}px`));
    if (telemetry.consoleErrors.length) console.log("Console errors:", telemetry.consoleErrors);
    if (telemetry.pageErrors.length) console.log("Page errors:", telemetry.pageErrors);
    if (overflowCount) console.log("Overflows:", telemetry.combos.filter((c) => c.overflow));
  } finally {
    await browser.close();
    server.close();
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
