/* =====================================================================
   VERBATIM LOMUS SVG GEOMETRY & MOTIFS
   Copied directly from:
   - lomus-brand-mark/svg/marks/1a-pinch-l.svg
   - lomus-brand-mark/svg/motifs/conduit-tri-device-conduit.svg
   - lomus-web-motifs/tangent-motion-final.html (m4TileSVG, M4_LAYOUT,
     #ambientPath, 02B-1 Dual-Ear Pinch Unfold, 05D-0 NOTCH_SVG)
   ===================================================================== */

export const SVG_NS = "http://www.w3.org/2000/svg";

/* 1a-pinch-l.svg (verbatim) */
export const MARK_1A_SVG = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" fill="currentColor" aria-hidden="true"><path d="M 19 13 L 27 13 A 8 8 0 0 1 35 21 L 35 46 C 35 55 40 57 44.5 52 C 48 48.2 51.2 46.5 55 46.5 A 5 5 0 0 1 60 51.5 L 60 62 A 26 26 0 0 1 34 88 L 24 88 A 13 13 0 0 1 11 75 L 11 21 A 8 8 0 0 1 19 13 Z"/><path d="M 60 62 L 82 62 A 7 7 0 0 1 89 69 L 89 81 A 7 7 0 0 1 82 88 L 67 88 A 7 7 0 0 1 60 81 L 60 62 Z"/></svg>`;

/* conduit-tri-device-conduit.svg (verbatim geometry, crisp architectural stroke weights) */
export const TRI_DEVICE_CONDUIT_SVG = `<svg class="varB-tri-conduit" xmlns="http://www.w3.org/2000/svg" viewBox="0 0 600 320" fill="none" aria-hidden="true"><path d="M 318.0 0 L 318.0 20.0 A 62.0 62.0 0 0 0 380.0 82.0 L 600 82.0" fill="none" stroke="currentColor" stroke-width="2.0" opacity="0.42"/><path d="M 294.0 0 L 294.0 20.0 A 86.0 86.0 0 0 0 380.0 106.0 L 600 106.0" fill="none" stroke="currentColor" stroke-width="2.0" opacity="0.42"/><path d="M 270.0 0 L 270.0 20.0 A 110.0 110.0 0 0 0 380.0 130.0 L 600 130.0" fill="none" stroke="currentColor" stroke-width="11.0" opacity="0.85"/><path d="M 246.0 0 L 246.0 20.0 A 134.0 134.0 0 0 0 380.0 154.0 L 600 154.0" fill="none" stroke="currentColor" stroke-width="2.0" opacity="0.42"/><path d="M 222.0 0 L 222.0 20.0 A 158.0 158.0 0 0 0 380.0 178.0 L 600 178.0" fill="none" stroke="currentColor" stroke-width="2.0" opacity="0.42"/><path d="M 198.0 0 L 198.0 20.0 A 182.0 182.0 0 0 0 380.0 202.0 L 600 202.0" fill="none" stroke="currentColor" stroke-width="11.0" opacity="0.85"/><path d="M 174.0 0 L 174.0 20.0 A 206.0 206.0 0 0 0 380.0 226.0 L 600 226.0" fill="none" stroke="currentColor" stroke-width="2.0" opacity="0.42"/><path d="M 150.0 0 L 150.0 20.0 A 230.0 230.0 0 0 0 380.0 250.0 L 600 250.0" fill="none" stroke="currentColor" stroke-width="2.0" opacity="0.42"/><path d="M 126.0 0 L 126.0 20.0 A 254.0 254.0 0 0 0 380.0 274.0 L 600 274.0" fill="none" stroke="currentColor" stroke-width="11.0" opacity="0.85"/><path d="M 102.0 0 L 102.0 20.0 A 278.0 278.0 0 0 0 380.0 298.0 L 600 298.0" fill="none" stroke="currentColor" stroke-width="2.0" opacity="0.42"/><path d="M 78.0 0 L 78.0 20.0 A 302.0 302.0 0 0 0 380.0 322.0 L 600 322.0" fill="none" stroke="currentColor" stroke-width="2.0" opacity="0.42"/></svg>`;

/* 05D-0 corner notch (verbatim) */
export const NOTCH_SVG = `<svg class="corner-notch" viewBox="0 0 10 10" fill="none" aria-hidden="true"><path d="M 1 1 L 5 1 A 4 4 0 0 1 9 5 L 9 9" stroke="currentColor" stroke-width="1.6"/></svg>`;

/* 01A+01F exact ambientPath (viewBox="0 0 600 300") */
export const AMBIENT_PATH_D =
  "M 50 100 A 50 50 0 0 1 100 50 L 200 50 A 50 50 0 0 0 250 100 A 50 50 0 0 1 200 150 A 50 50 0 0 0 150 200 A 50 50 0 0 1 100 250 A 50 50 0 0 1 50 200 Z";

/* 5-segment tapered cobalt whisper specs (verbatim) */
export const WHISPER_SEG_SPECS = [
  { len: 0.14, width: 3.5, alpha: 0.18 },
  { len: 0.10, width: 5.5, alpha: 0.34 },
  { len: 0.068, width: 7.5, alpha: 0.56 },
  { len: 0.04, width: 9.5, alpha: 0.80 },
  { len: 0.018, width: 11, alpha: 1.0 }
];

/* Exact tangent pinch nodes along #ambientPath */
export const AMBIENT_KISS_NODES = [
  { x: 200, y: 50 },
  { x: 250, y: 100 },
  { x: 200, y: 150 },
  { x: 150, y: 200 }
];

/* Exact M4_LAYOUT (18 tiles, 6×3, pinch at index 9 = row 2, col 4) */
export const M4_LAYOUT = [
  { t: "se", a: false }, { t: "h", a: false }, { t: "dual", a: true }, { t: "h", a: false }, { t: "sw", a: true }, { t: "se", a: false },
  { t: "v", a: false }, { t: "se", a: true }, { t: "dual", a: false }, { t: "pinch", a: false }, { t: "nw", a: true }, { t: "v", a: false },
  { t: "ne", a: true }, { t: "nw", a: false }, { t: "ne", a: false }, { t: "dual2", a: true }, { t: "h", a: false }, { t: "nw", a: false }
];

/* Exact m4TileSVG(type, accent) from tangent-motion-final.html */
export function m4TileSVG(type, accent = false) {
  const main = accent ? "var(--lomus-cobalt)" : "var(--lomus-ink)";
  const sec = accent ? "var(--lomus-ink)" : "var(--lomus-cobalt)";
  const guide = "var(--lomus-guide)";
  if (type === "se") {
    return `<svg viewBox="0 0 100 100" aria-hidden="true">
      <path d="M 100 32 A 68 68 0 0 0 32 100" fill="none" stroke="${guide}" stroke-width="2"/>
      <path d="M 100 68 A 32 32 0 0 0 68 100" fill="none" stroke="${guide}" stroke-width="2"/>
      <path d="M 100 50 A 50 50 0 0 0 50 100" fill="none" stroke="${main}" stroke-width="11"/>
    </svg>`;
  }
  if (type === "sw") {
    return `<svg viewBox="0 0 100 100" aria-hidden="true">
      <path d="M 0 32 A 68 68 0 0 1 68 100" fill="none" stroke="${guide}" stroke-width="2"/>
      <path d="M 0 68 A 32 32 0 0 1 32 100" fill="none" stroke="${guide}" stroke-width="2"/>
      <path d="M 0 50 A 50 50 0 0 1 50 100" fill="none" stroke="${main}" stroke-width="11"/>
    </svg>`;
  }
  if (type === "ne") {
    return `<svg viewBox="0 0 100 100" aria-hidden="true">
      <path d="M 100 32 A 32 32 0 0 1 68 0" fill="none" stroke="${guide}" stroke-width="2"/>
      <path d="M 100 68 A 68 68 0 0 1 32 0" fill="none" stroke="${guide}" stroke-width="2"/>
      <path d="M 100 50 A 50 50 0 0 1 50 0" fill="none" stroke="${main}" stroke-width="11"/>
    </svg>`;
  }
  if (type === "nw") {
    return `<svg viewBox="0 0 100 100" aria-hidden="true">
      <path d="M 0 32 A 32 32 0 0 0 32 0" fill="none" stroke="${guide}" stroke-width="2"/>
      <path d="M 0 68 A 68 68 0 0 0 68 0" fill="none" stroke="${guide}" stroke-width="2"/>
      <path d="M 0 50 A 50 50 0 0 0 50 0" fill="none" stroke="${main}" stroke-width="11"/>
    </svg>`;
  }
  if (type === "dual") {
    return `<svg viewBox="0 0 100 100" aria-hidden="true">
      <path d="M 0 50 A 50 50 0 0 0 50 0" fill="none" stroke="${main}" stroke-width="11"/>
      <path d="M 100 50 A 50 50 0 0 0 50 100" fill="none" stroke="${sec}" stroke-width="11"/>
      <circle cx="50" cy="50" r="4.5" fill="var(--lomus-bg)" stroke="${main}" stroke-width="2"/>
    </svg>`;
  }
  if (type === "dual2") {
    return `<svg viewBox="0 0 100 100" aria-hidden="true">
      <path d="M 0 50 A 50 50 0 0 1 50 100" fill="none" stroke="${main}" stroke-width="11"/>
      <path d="M 100 50 A 50 50 0 0 1 50 0" fill="none" stroke="${sec}" stroke-width="11"/>
      <circle cx="50" cy="50" r="4.5" fill="var(--lomus-bg)" stroke="${main}" stroke-width="2"/>
    </svg>`;
  }
  if (type === "h") {
    return `<svg viewBox="0 0 100 100" aria-hidden="true">
      <line x1="0" y1="32" x2="100" y2="32" stroke="${guide}" stroke-width="2"/>
      <line x1="0" y1="68" x2="100" y2="68" stroke="${guide}" stroke-width="2"/>
      <line x1="0" y1="50" x2="100" y2="50" stroke="${main}" stroke-width="11"/>
    </svg>`;
  }
  if (type === "v") {
    return `<svg viewBox="0 0 100 100" aria-hidden="true">
      <line x1="32" y1="0" x2="32" y2="100" stroke="${guide}" stroke-width="2"/>
      <line x1="68" y1="0" x2="68" y2="100" stroke="${guide}" stroke-width="2"/>
      <line x1="50" y1="0" x2="50" y2="100" stroke="${main}" stroke-width="11"/>
    </svg>`;
  }
  if (type === "pinch") {
    return `<svg viewBox="0 0 100 100" aria-hidden="true">
      <path d="M 0 50 H 44 A 6 6 0 0 1 50 56 V 100" fill="none" stroke="${main}" stroke-width="11"/>
      <path d="M 50 0 V 44 A 6 6 0 0 0 56 50 H 100" fill="none" stroke="${guide}" stroke-width="2"/>
      <rect data-pinch-block x="53" y="18" width="26" height="22" rx="6" fill="var(--lomus-accent-bg)"/>
      <circle data-pinch-node cx="50" cy="50" r="5" fill="var(--lomus-cobalt)"/>
    </svg>`;
  }
  return "";
}

/* Ambient SVG overlay (exact viewBox="0 0 600 300", optional 90deg transform for Variant B) */
export function buildAmbientSvgHTML(idPrefix, rotated90 = false) {
  const segs = WHISPER_SEG_SPECS.map(
    (s, i) =>
      `<path id="${idPrefix}-seg-${i}" d="${AMBIENT_PATH_D}" fill="none" stroke="var(--lomus-cobalt)" stroke-width="${s.width}" stroke-linecap="round" data-frac="${s.len}" data-alpha="${s.alpha}"/>`
  ).join("");
  const viewBox = rotated90 ? "0 0 300 600" : "0 0 600 300";
  const groupTransform = rotated90 ? ` transform="translate(300, 0) rotate(90)"` : "";
  return `<svg class="${rotated90 ? "varB-tower-ambient" : "m4-ambient-svg"}" id="${idPrefix}-svg" viewBox="${viewBox}" aria-hidden="true">
    <g${groupTransform}>
      <path id="${idPrefix}-path" d="${AMBIENT_PATH_D}" fill="none" stroke="none"/>
      <g id="${idPrefix}-kiss-layer"></g>
      <g id="${idPrefix}-whisper-group" opacity="0">${segs}</g>
      <circle id="${idPrefix}-head" cx="50" cy="100" r="5.5" fill="var(--lomus-cobalt)" opacity="0"/>
    </g>
  </svg>`;
}

/* 02B-1 · Dual-Ear Pinch Unfold divider (verbatim viewBox="0 0 480 64") */
export const DIVIDER_02B1_SVG = `<svg class="hairline-conduit" id="div-02B-1" viewBox="0 0 480 64" fill="none" aria-hidden="true">
  <line class="hc-draw" data-l x1="240" y1="32" x2="28" y2="32" stroke="var(--lomus-border-strong)" stroke-width="1.5" pathLength="100" stroke-dasharray="100" stroke-dashoffset="0"/>
  <line class="hc-draw" data-l x1="240" y1="32" x2="452" y2="32" stroke="var(--lomus-border-strong)" stroke-width="1.5" pathLength="100" stroke-dasharray="100" stroke-dashoffset="0"/>
  <g class="hc-ear-pivot" data-ear="left" style="transform-origin: 28px 32px; transform: rotate(0deg);">
    <path d="M 28 32 A 16 16 0 0 1 12 16" stroke="var(--lomus-cobalt)" stroke-width="2" stroke-linecap="square"/>
    <circle cx="12" cy="16" r="2.5" fill="var(--lomus-cobalt)"/>
  </g>
  <g class="hc-ear-pivot" data-ear="right" style="transform-origin: 452px 32px; transform: rotate(0deg);">
    <path d="M 452 32 A 16 16 0 0 1 468 48" stroke="var(--lomus-cobalt)" stroke-width="2" stroke-linecap="square"/>
    <circle cx="468" cy="48" r="2.5" fill="var(--lomus-cobalt)"/>
  </g>
  <path class="hc-node" data-half="l" d="M 239 25 A 7 7 0 0 0 239 39 Z" fill="var(--lomus-accent-bg)"/>
  <path class="hc-node" data-half="r" d="M 241 25 A 7 7 0 0 1 241 39 Z" fill="var(--lomus-accent-bg)"/>
  <circle class="hc-node" data-core cx="240" cy="32" r="2.2" fill="var(--lomus-bg)"/>
</svg>`;

/* 05D-0 button helper (returns <a> or <button> with pixel-exact viewBox hook) */
export function buildBtn05D0(label, { href = null, variant = "primary", id = "" } = {}) {
  const tag = href ? "a" : "button";
  const attrs = href
    ? `href="${href}"`
    : `type="button"`;
  const idAttr = id ? ` id="${id}"` : "";
  return `<${tag}${idAttr} ${attrs} class="lm-btn lm-btn--${variant} btn-d0" data-btn-sys="05D-0">
    <svg class="perim" viewBox="0 0 100 40" aria-hidden="true">
      <rect class="perim-stroke" data-perim-rect x="0.9" y="0.9" width="98" height="38" pathLength="100"/>
    </svg>
    ${NOTCH_SVG}<span class="lbl">${label}</span>
  </${tag}>`;
}

/* Pixel-exact ResizeObserver sync for all 05D-0 buttons */
export function syncButtonGeometry(btn) {
  const w = Math.max(20, Math.round(btn.offsetWidth) + 2);
  const h = Math.max(20, Math.round(btn.offsetHeight) + 2);
  const svg = btn.querySelector("svg.perim");
  if (!svg) return;
  svg.setAttribute("viewBox", `0 0 ${w} ${h}`);
  const ins = 0.9;
  const rect = svg.querySelector("[data-perim-rect]");
  if (rect) {
    rect.setAttribute("x", String(ins));
    rect.setAttribute("y", String(ins));
    rect.setAttribute("width", String(Math.max(1, w - ins * 2)));
    rect.setAttribute("height", String(Math.max(1, h - ins * 2)));
  }
}

let buttonRO = null;
export function observeButtons(root = document) {
  if (!buttonRO && typeof ResizeObserver !== "undefined") {
    buttonRO = new ResizeObserver((entries) => {
      for (const entry of entries) {
        syncButtonGeometry(entry.target);
      }
    });
  }
  root.querySelectorAll('[data-btn-sys="05D-0"]').forEach((btn) => {
    syncButtonGeometry(btn);
    if (buttonRO) buttonRO.observe(btn);
  });
}
