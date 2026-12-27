/* LOMUS #160 — Minimal Wireframe Interactions (Bands 2, 3, 4, 5; Band 6 is 0 JS) */
(function () {
  const qs = (s, r = document) => r.querySelector(s);
  const qsa = (s, r = document) => Array.from(r.querySelectorAll(s));
  const isPinned = () => window.innerWidth >= 1024 && window.innerHeight >= 600 &&
    document.documentElement.getAttribute("data-motion") !== "reduced";

  /* Band 2 · 4 pillar rows + isometric plate highlight (keyed by data-iso-plate) */
  const b2Rows = qsa("[data-pillar-step]");
  const b2Plates = qsa("[data-iso-plate]");
  const b2Counter = qs("#wfB2Counter"), b2Label = qs("#wfB2Label"), b2Wrap = qs("#wf-band2-wrap");
  function setB2Step(idx) {
    const i = Math.max(0, Math.min(b2Rows.length - 1, idx));
    b2Rows.forEach((r, n) => r.setAttribute("aria-selected", String(n === i)));
    b2Plates.forEach((p) => p.setAttribute("data-active", String(Number(p.dataset.isoPlate) === i)));
    if (b2Counter) b2Counter.textContent = `0${i + 1} / 04`;
    if (b2Label && b2Rows[i]) b2Label.textContent = b2Rows[i].dataset.pillarLabel || "";
  }
  b2Rows.forEach((r, i) => r.addEventListener("click", () => setB2Step(i)));

  /* Band 3 · Sync Mode segmented switcher */
  const MODES = {
    auto: { lan: true, r2: true, lbl: "auto", msg: "LAN P2P direct first; falls back to R2 Stage (ack-deleted · 7d TTL) when peers are off-network." },
    local: { lan: true, r2: false, lbl: "local-only", msg: "LAN P2P only (HTTPS/1.1 + mDNS + Range). R2 Stage disabled; zero bytes leave your subnet." },
    cloud: { lan: false, r2: true, lbl: "cloud-only", msg: "R2 Stage only (ack-deleted · 7d TTL). Direct mDNS discovery bypassed for routed networks." }
  };
  const syncBtns = qsa("[data-sync-mode]"), syncReadout = qs("#wfSyncReadout");
  function setSyncMode(mode) {
    const s = MODES[mode] || MODES.auto;
    syncBtns.forEach((b) => b.setAttribute("aria-selected", String(b.dataset.syncMode === mode)));
    qsa('[data-branch="lan"]').forEach((el) => el.setAttribute("data-active", String(s.lan)));
    qsa('[data-branch="r2"]').forEach((el) => el.setAttribute("data-active", String(s.r2)));
    if (syncReadout) syncReadout.innerHTML = `<b>ACTIVE PATH · ${s.lbl}</b> — ${s.msg}`;
  }
  syncBtns.forEach((b) => b.addEventListener("click", () => setSyncMode(b.dataset.syncMode)));

  /* Band 4 · TUI capture slot switcher + live dimensions readout */
  const b4Steps = qsa("[data-tui-step]"), b4Wrap = qs("#wf-band4-wrap");
  const b4Counter = qs("#wfB4Counter"), b4Title = qs("#wfB4Title"), b4Desc = qs("#wfB4Desc");
  const b4SlotView = qs("#wfSlotView"), b4SlotEl = qs("#wfTuiSlot"), b4SlotDims = qs("#wfSlotDims");
  function setB4Step(idx) {
    const i = Math.max(0, Math.min(b4Steps.length - 1, idx)), el = b4Steps[i];
    b4Steps.forEach((s, n) => s.setAttribute("aria-selected", String(n === i)));
    if (b4Counter) b4Counter.textContent = `0${i + 1} / 04`;
    if (el) {
      if (b4Title) b4Title.textContent = el.dataset.tuiTitle || "";
      if (b4Desc) b4Desc.textContent = el.dataset.tuiDesc || "";
      if (b4SlotView) b4SlotView.textContent = `[${i + 1}] ${el.dataset.tuiTitle || ""}`;
    }
  }
  b4Steps.forEach((s, i) => s.addEventListener("click", () => setB4Step(i)));
  if (b4SlotEl && b4SlotDims && typeof ResizeObserver !== "undefined") {
    new ResizeObserver(([e]) => {
      b4SlotDims.textContent = `aspect 16:10 · ${Math.round(e.contentRect.width)}×${Math.round(e.contentRect.height)}px slot`;
    }).observe(b4SlotEl);
  }

  /* Passive scroll observer for Band 2 & Band 4 sticky steps */
  let raf = false;
  function syncSticky() {
    raf = false;
    if (!isPinned()) return;
    const hh = parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--header-h")) || 49;
    const step = (wrap, count, fn) => {
      if (!wrap) return;
      const r = wrap.getBoundingClientRect(), travel = wrap.offsetHeight - (window.innerHeight - hh);
      if (travel <= 0 || r.top > window.innerHeight || r.bottom < 0) return;
      fn(Math.floor(Math.max(0, Math.min(0.999, (hh - r.top) / travel)) * count));
    };
    step(b2Wrap, 4, setB2Step);
    step(b4Wrap, 4, setB4Step);
  }
  window.addEventListener("scroll", () => { if (!raf) { raf = true; requestAnimationFrame(syncSticky); } }, { passive: true });

  /* Band 5 · OS switcher (Linux / Windows) + synchronous-feedback Copy button */
  const CMDS = {
    linux: "curl -fsSL https://github.com/Owaisshaikh11/lomus/releases/latest/download/install.sh | sh",
    windows: "irm https://github.com/Owaisshaikh11/lomus/releases/latest/download/install.ps1 | iex"
  };
  const osBtns = qsa("[data-os]"), cmdEl = qs("#wfCmdCode"), copyBtn = qs("#wfCmdCopy");
  osBtns.forEach((b) => b.addEventListener("click", () => {
    osBtns.forEach((x) => x.setAttribute("aria-selected", String(x === b)));
    if (cmdEl) cmdEl.textContent = CMDS[b.dataset.os] || CMDS.linux;
    if (copyBtn) { copyBtn.textContent = "COPY"; copyBtn.dataset.copied = "false"; }
  }));
  if (copyBtn && cmdEl) copyBtn.addEventListener("click", () => {
    copyBtn.textContent = "COPIED";
    copyBtn.dataset.copied = "true";
    try { navigator.clipboard.writeText(cmdEl.textContent.trim()).catch(() => {}); } catch {}
    setTimeout(() => { copyBtn.textContent = "COPY"; copyBtn.dataset.copied = "false"; }, 1600);
  });

  /* Band 5 · Off-axis 4×3 04D+Wheel Patch Bay (desktop hover-gated wheel + click) */
  const isBayWheelEnabled = () =>
    window.matchMedia("(min-width: 1024px)").matches &&
    document.documentElement.getAttribute("data-motion") !== "reduced" &&
    (!window.matchMedia("(hover: none)").matches);
  const bayGrid = qs("#wfBayGrid"), tiles = qsa(".wf-bay-tile"), rots = tiles.map(() => 0);
  const rotate = (idx, d) => {
    const c = idx % 4, r = Math.floor(idx / 4);
    const apply = (i, a) => { rots[i] += a; const s = tiles[i]?.querySelector("svg"); if (s) s.style.transform = `rotate(${rots[i]}deg)`; };
    apply(idx, d);
    [[c - 1, r], [c + 1, r], [c, r - 1], [c, r + 1]].forEach(([nc, nr]) => {
      if (nc >= 0 && nc < 4 && nr >= 0 && nr < 3) apply(nr * 4 + nc, -d);
    });
  };
  let hovered = false;
  if (bayGrid) {
    bayGrid.addEventListener("pointerenter", () => { hovered = true; });
    bayGrid.addEventListener("pointerleave", () => { hovered = false; });
    tiles.forEach((t, i) => {
      t.addEventListener("click", () => rotate(i, 90));
      t.addEventListener("wheel", (e) => {
        if (!isBayWheelEnabled() || !hovered || Math.abs(e.deltaY) < 4) return;
        e.preventDefault(); rotate(i, e.deltaY > 0 ? 90 : -90);
      }, { passive: false });
    });
  }
  qs("#wfBayReset")?.addEventListener("click", () => tiles.forEach((t, i) => {
    rots[i] = 0; const s = t.querySelector("svg"); if (s) s.style.transform = "rotate(0deg)";
  }));

  window.__WF_160__ = { setB2Step, setSyncMode, setB4Step, isBayWheelEnabled };
})();
