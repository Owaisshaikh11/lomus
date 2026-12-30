/**
 * Band 5 · 04D+Wheel Tangent Patch Bay (`#install`).
 * 1-hop orthogonal cascade (-d) on click or hover-gated desktop wheel.
 * Zero 04E circles/halos; wheel is strictly scoped inside hovered bay so Lenis/04C stay unobstructed.
 */

export function initPatchBay(isReduced: () => boolean): void {
  const grid = document.getElementById('patchbayGrid');
  const resetBtn = document.getElementById('patchbayReset');
  const turnsEl = document.getElementById('patchbayTurns');
  if (!grid) return;

  const tiles = Array.from(grid.querySelectorAll<HTMLButtonElement>('.patchbay-tile'));
  const rots = tiles.map(() => 0);
  let turns = 0;
  let hovered = false;

  const wheelEnabled = (): boolean =>
    window.matchMedia('(min-width: 1024px)').matches &&
    !isReduced() &&
    !window.matchMedia('(hover: none)').matches;

  const apply = (idx: number, deg: number): void => {
    rots[idx] += deg;
    const svg = tiles[idx]?.querySelector('svg');
    if (svg) svg.style.transform = `rotate(${rots[idx]}deg)`;
  };

  const rotateCascade = (idx: number, deg: number): void => {
    const c = idx % 4;
    const r = Math.floor(idx / 4);
    apply(idx, deg);
    const neighbors = [
      [c - 1, r],
      [c + 1, r],
      [c, r - 1],
      [c, r + 1],
    ];
    for (const [nc, nr] of neighbors) {
      if (nc >= 0 && nc < 4 && nr >= 0 && nr < 3) apply(nr * 4 + nc, -deg);
    }
    turns += 1;
    if (turnsEl) turnsEl.textContent = String(turns).padStart(2, '0');
  };

  grid.addEventListener('pointerenter', () => {
    hovered = true;
  });
  grid.addEventListener('pointerleave', () => {
    hovered = false;
  });

  tiles.forEach((tile, i) => {
    tile.addEventListener('click', () => rotateCascade(i, 90));
    tile.addEventListener(
      'wheel',
      (e) => {
        if (!wheelEnabled() || !hovered || Math.abs(e.deltaY) < 4) return;
        e.preventDefault();
        e.stopPropagation();
        rotateCascade(i, e.deltaY > 0 ? 90 : -90);
      },
      { passive: false },
    );
  });

  resetBtn?.addEventListener('click', () => {
    tiles.forEach((tile, i) => {
      rots[i] = 0;
      const svg = tile.querySelector('svg');
      if (svg) svg.style.transform = 'rotate(0deg)';
    });
    turns = 0;
    if (turnsEl) turnsEl.textContent = '00';
  });
}
