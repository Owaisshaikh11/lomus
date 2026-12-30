/**
 * Verbatim locked Hero C2 geometry & motif helpers (port of ae10689:prototypes/web-site/geometry.js).
 * Preserves exact M4_LAYOUT, m4TileSVG, 02B-1 Dual-Ear Pinch Unfold, and 05D-0 ResizeObserver sync.
 */

export const SVG_NS = 'http://www.w3.org/2000/svg';

export type M4TileType = 'se' | 'sw' | 'ne' | 'nw' | 'dual' | 'dual2' | 'h' | 'v' | 'pinch';

export interface M4TileSpec {
  readonly t: M4TileType;
  readonly a: boolean;
}

/* 05D-0 corner notch (verbatim) */
export const NOTCH_SVG = `<svg class="corner-notch" viewBox="0 0 10 10" fill="none" aria-hidden="true"><path d="M 1 1 L 5 1 A 4 4 0 0 1 9 5 L 9 9" stroke="currentColor" stroke-width="1.6"/></svg>`;

/* 5-segment tapered cobalt whisper specs (verbatim) */
export const WHISPER_SEG_SPECS = [
  { len: 0.14, width: 3.5, alpha: 0.18 },
  { len: 0.1, width: 5.5, alpha: 0.34 },
  { len: 0.068, width: 7.5, alpha: 0.56 },
  { len: 0.04, width: 9.5, alpha: 0.8 },
  { len: 0.018, width: 11, alpha: 1.0 },
] as const;

/* Single source of truth for the Tile 9 pinch block (SVG + scroll portal handoff) */
export const PINCH_BLOCK_SPEC = { x: 53, y: 18, width: 26, height: 22, rx: 6 } as const;

/* Exact M4_LAYOUT (18 tiles, 6×3, pinch at index 9 = row 2, col 4) */
export const M4_LAYOUT: readonly M4TileSpec[] = [
  { t: 'se', a: false },
  { t: 'h', a: false },
  { t: 'dual', a: true },
  { t: 'h', a: false },
  { t: 'sw', a: true },
  { t: 'se', a: false },
  { t: 'v', a: false },
  { t: 'se', a: true },
  { t: 'dual', a: false },
  { t: 'pinch', a: false },
  { t: 'nw', a: true },
  { t: 'v', a: false },
  { t: 'ne', a: true },
  { t: 'nw', a: false },
  { t: 'ne', a: false },
  { t: 'dual2', a: true },
  { t: 'h', a: false },
  { t: 'nw', a: false },
];

/* Slots hidden on desktop >=1024px to carve out the stepped knock-out aperture */
export const DESKTOP_EMPTY_SLOTS = new Set<number>([3, 4, 5, 10, 11]);

/* Exact m4TileSVG(type, accent) from lock/159 */
export function m4TileSVG(type: M4TileType, accent = false): string {
  const main = accent ? 'var(--lomus-cobalt)' : 'var(--lomus-ink)';
  const sec = accent ? 'var(--lomus-ink)' : 'var(--lomus-cobalt)';
  const guide = 'var(--lomus-guide)';

  if (type === 'se') {
    return `<svg viewBox="0 0 100 100" aria-hidden="true">
      <path d="M 100 32 A 68 68 0 0 0 32 100" fill="none" stroke="${guide}" stroke-width="2"/>
      <path d="M 100 68 A 32 32 0 0 0 68 100" fill="none" stroke="${guide}" stroke-width="2"/>
      <path d="M 100 50 A 50 50 0 0 0 50 100" fill="none" stroke="${main}" stroke-width="11"/>
    </svg>`;
  }
  if (type === 'sw') {
    return `<svg viewBox="0 0 100 100" aria-hidden="true">
      <path d="M 0 32 A 68 68 0 0 1 68 100" fill="none" stroke="${guide}" stroke-width="2"/>
      <path d="M 0 68 A 32 32 0 0 1 32 100" fill="none" stroke="${guide}" stroke-width="2"/>
      <path d="M 0 50 A 50 50 0 0 1 50 100" fill="none" stroke="${main}" stroke-width="11"/>
    </svg>`;
  }
  if (type === 'ne') {
    return `<svg viewBox="0 0 100 100" aria-hidden="true">
      <path d="M 100 32 A 32 32 0 0 1 68 0" fill="none" stroke="${guide}" stroke-width="2"/>
      <path d="M 100 68 A 68 68 0 0 1 32 0" fill="none" stroke="${guide}" stroke-width="2"/>
      <path d="M 100 50 A 50 50 0 0 1 50 0" fill="none" stroke="${main}" stroke-width="11"/>
    </svg>`;
  }
  if (type === 'nw') {
    return `<svg viewBox="0 0 100 100" aria-hidden="true">
      <path d="M 0 32 A 32 32 0 0 0 32 0" fill="none" stroke="${guide}" stroke-width="2"/>
      <path d="M 0 68 A 68 68 0 0 0 68 0" fill="none" stroke="${guide}" stroke-width="2"/>
      <path d="M 0 50 A 50 50 0 0 0 50 0" fill="none" stroke="${main}" stroke-width="11"/>
    </svg>`;
  }
  if (type === 'dual') {
    return `<svg viewBox="0 0 100 100" aria-hidden="true">
      <path d="M 0 50 A 50 50 0 0 0 50 0" fill="none" stroke="${main}" stroke-width="11"/>
      <path d="M 100 50 A 50 50 0 0 0 50 100" fill="none" stroke="${sec}" stroke-width="11"/>
      <circle cx="50" cy="50" r="4.5" fill="var(--lomus-bg)" stroke="${main}" stroke-width="2"/>
    </svg>`;
  }
  if (type === 'dual2') {
    return `<svg viewBox="0 0 100 100" aria-hidden="true">
      <path d="M 0 50 A 50 50 0 0 1 50 100" fill="none" stroke="${main}" stroke-width="11"/>
      <path d="M 100 50 A 50 50 0 0 1 50 0" fill="none" stroke="${sec}" stroke-width="11"/>
      <circle cx="50" cy="50" r="4.5" fill="var(--lomus-bg)" stroke="${main}" stroke-width="2"/>
    </svg>`;
  }
  if (type === 'h') {
    return `<svg viewBox="0 0 100 100" aria-hidden="true">
      <line x1="0" y1="32" x2="100" y2="32" stroke="${guide}" stroke-width="2"/>
      <line x1="0" y1="68" x2="100" y2="68" stroke="${guide}" stroke-width="2"/>
      <line x1="0" y1="50" x2="100" y2="50" stroke="${main}" stroke-width="11"/>
    </svg>`;
  }
  if (type === 'v') {
    return `<svg viewBox="0 0 100 100" aria-hidden="true">
      <line x1="32" y1="0" x2="32" y2="100" stroke="${guide}" stroke-width="2"/>
      <line x1="68" y1="0" x2="68" y2="100" stroke="${guide}" stroke-width="2"/>
      <line x1="50" y1="0" x2="50" y2="100" stroke="${main}" stroke-width="11"/>
    </svg>`;
  }
  return `<svg viewBox="0 0 100 100" aria-hidden="true">
    <path d="M 0 50 H 44 A 6 6 0 0 1 50 56 V 100" fill="none" stroke="${main}" stroke-width="11"/>
    <path d="M 50 0 V 44 A 6 6 0 0 0 56 50 H 100" fill="none" stroke="${guide}" stroke-width="2"/>
    <rect data-pinch-block x="${PINCH_BLOCK_SPEC.x}" y="${PINCH_BLOCK_SPEC.y}" width="${PINCH_BLOCK_SPEC.width}" height="${PINCH_BLOCK_SPEC.height}" rx="${PINCH_BLOCK_SPEC.rx}" fill="var(--lomus-accent-bg)"/>
    <circle data-pinch-node cx="50" cy="50" r="5" fill="var(--lomus-cobalt)"/>
  </svg>`;
}

/* 02B-1 · Dual-Ear Pinch Unfold divider (verbatim viewBox="0 0 480 64") — SOLE instance on `/` */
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

/* Pixel-exact ResizeObserver sync for all 05D-0 buttons */
export function syncButtonGeometry(btn: HTMLElement): void {
  const w = Math.max(20, Math.round(btn.offsetWidth) + 2);
  const h = Math.max(20, Math.round(btn.offsetHeight) + 2);
  const svg = btn.querySelector<SVGSVGElement>('svg.perim');
  if (!svg) return;
  svg.setAttribute('viewBox', `0 0 ${w} ${h}`);
  const ins = 0.9;
  const rect = svg.querySelector<SVGRectElement>('[data-perim-rect]');
  if (rect) {
    rect.setAttribute('x', String(ins));
    rect.setAttribute('y', String(ins));
    rect.setAttribute('width', String(Math.max(1, w - ins * 2)));
    rect.setAttribute('height', String(Math.max(1, h - ins * 2)));
  }
}

let buttonRO: ResizeObserver | null = null;

export function observeButtons(root: ParentNode = document): () => void {
  if (!buttonRO && typeof ResizeObserver !== 'undefined') {
    buttonRO = new ResizeObserver((entries) => {
      for (const entry of entries) {
        if (entry.target instanceof HTMLElement) {
          syncButtonGeometry(entry.target);
        }
      }
    });
  }
  const nodes = root.querySelectorAll<HTMLElement>('[data-btn-sys="05D-0"]');
  nodes.forEach((btn) => {
    syncButtonGeometry(btn);
    buttonRO?.observe(btn);
  });
  return () => {
    nodes.forEach((btn) => buttonRO?.unobserve(btn));
  };
}
