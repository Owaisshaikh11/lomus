/* =====================================================================
   03C-1 · BRAIDED CONDUIT SPINE ENGINE (Modular, Isotropic, Zero-Stretch)
   Exact locked curves from tangent-motion-final.html / LOCKED_MOTION_SPEC.md
   viewBox width = 220, height computed uniformly from ResizeObserver (H/W * 220)
   so strokes & arcs NEVER distort (zero preserveAspectRatio="none").
   Supports optional horizontal polarity clip-path split (Variant B seam flip!).
   ===================================================================== */

const SVG_NS = "http://www.w3.org/2000/svg";

// Exact locked 220×300 braid cycle relative to origin y0
const CYCLE_H = 300;
const LANE_X = [58, 110, 162];

function cycleSegment(kind, y0) {
  const y1 = y0 + 42;
  const y2 = y0 + 76;
  const y3 = y0 + 110;
  const y4 = y0 + 142;
  const y5 = y0 + 176;
  const y6 = y0 + 210;
  const y7 = y0 + 242;
  const y8 = y0 + 272;
  const y9 = y0 + 300;
  if (kind === "lnx") {
    return `V ${y1} C 58 ${y2}, 110 ${y2}, 110 ${y3} V ${y4} C 110 ${y5}, 162 ${y5}, 162 ${y6} V ${y7} C 162 ${y8}, 110 ${y8}, 110 ${y9}`;
  }
  if (kind === "win") {
    return `V ${y1} C 110 ${y2}, 162 ${y2}, 162 ${y3} V ${y4} C 162 ${y5}, 58 ${y5}, 58 ${y6} V ${y7} C 58 ${y8}, 58 ${y8}, 58 ${y9}`;
  }
  return `V ${y1} C 162 ${y2}, 58 ${y2}, 58 ${y3} V ${y4} C 58 ${y5}, 110 ${y5}, 110 ${y6} V ${y7} C 110 ${y8}, 162 ${y8}, 162 ${y9}`;
}

const EXIT_MAP = {
  lnx: "win", // 58 -> 110
  win: "lnx", // 110 -> 58
  and: "and"  // 162 -> 162
};

function buildTiledPaths(vbH, cycleCount, topLead) {
  // Track each logical strand continuously across G1-matched 300-unit cycles
  const trackKind = { lnx: "lnx", win: "win", and: "and" };
  const d = {
    lnx: `M ${LANE_X[0]} 0 V ${topLead}`,
    win: `M ${LANE_X[1]} 0 V ${topLead}`,
    and: `M ${LANE_X[2]} 0 V ${topLead}`
  };
  const nodes = [];
  for (let c = 0; c < cycleCount; c++) {
    const y0 = topLead + c * CYCLE_H;
    for (const strand of ["lnx", "win", "and"]) {
      d[strand] += " " + cycleSegment(trackKind[strand], y0);
      trackKind[strand] = EXIT_MAP[trackKind[strand]];
    }
    const base = y0 / vbH;
    const span = CYCLE_H / vbH;
    nodes.push(
      { x: 110, y: y0 + 76, thresh: Math.min(0.95, base + span * 0.28) },
      { x: 110, y: y0 + 176, thresh: Math.min(0.97, base + span * 0.56) },
      { x: 136, y: y0 + 271, thresh: Math.min(0.99, base + span * 0.84) }
    );
  }
  const endY = topLead + cycleCount * CYCLE_H;
  if (vbH > endY + 0.5) {
    d.lnx += ` V ${vbH}`;
    d.win += ` V ${vbH}`;
    d.and += ` V ${vbH}`;
  }
  return { d, nodes };
}

function el(tag, attrs = {}) {
  const node = document.createElementNS(SVG_NS, tag);
  for (const [k, v] of Object.entries(attrs)) {
    node.setAttribute(k, String(v));
  }
  return node;
}

function buildPaletteLayer({ d, nodes, vbW, vbH, palette, prefix, clipUrl, defs, uid, isMobile }) {
  const g = el("g", { class: `spine-layer spine-layer--${prefix}` });
  if (clipUrl) g.setAttribute("clip-path", `url(#${clipUrl})`);

  // Subtle dashed guide rails underneath progressive strands
  for (const lane of ["lnx", "win", "and"]) {
    g.appendChild(
      el("path", {
        d: d[lane],
        fill: "none",
        stroke: palette.guide,
        "stroke-width": isMobile ? 2.2 : 1.0,
        "stroke-dasharray": "3 5"
      })
    );
  }

  // Per-strand geometric weights & patterns (solid LNX / dashed WIN / dotted AND)
  const scale = isMobile ? 1.55 : 1;
  const laneStyle = {
    lnx: { w: Number((3.8 * scale).toFixed(2)), dash: "", cap: "butt" },
    win: { w: Number((2.6 * scale).toFixed(2)), dash: isMobile ? "14 6" : "10 4", cap: "butt" },
    and: { w: Number((2.0 * scale).toFixed(2)), dash: isMobile ? "2.6 6.5" : "2 4.5", cap: "round" }
  };

  // Physical over/under casing + mask-drawn geometric strokes
  const draws = {};
  const casings = {};
  const maskPaths = {};
  for (const lane of ["and", "win", "lnx"]) {
    const st = laneStyle[lane];
    const maskId = `${uid}-${prefix}-m-${lane}`;
    const mask = el("mask", {
      id: maskId,
      maskUnits: "userSpaceOnUse",
      x: -40,
      y: -20,
      width: vbW + 80,
      height: vbH + 40
    });
    const mPath = el("path", {
      d: d[lane],
      fill: "none",
      stroke: "#ffffff",
      "stroke-width": st.w + 10,
      "stroke-linecap": "butt",
      pathLength: "100",
      "stroke-dasharray": "100",
      "stroke-dashoffset": "0"
    });
    mask.appendChild(mPath);
    defs.appendChild(mask);

    const casing = el("path", {
      d: d[lane],
      fill: "none",
      stroke: palette.casing,
      "stroke-width": st.w + (isMobile ? 4.4 : 3.4),
      "stroke-linecap": "butt",
      pathLength: "100",
      "stroke-dasharray": "100",
      "stroke-dashoffset": "0",
      "data-lane": lane
    });
    const strokeAttrs = {
      d: d[lane],
      fill: "none",
      stroke: lane === "win" ? palette.win : palette.lnx,
      "stroke-width": st.w,
      "stroke-linecap": st.cap,
      mask: `url(#${maskId})`,
      "data-lane": lane,
      class: "spine-draw-path"
    };
    if (st.dash) strokeAttrs["stroke-dasharray"] = st.dash;
    const stroke = el("path", strokeAttrs);

    casings[lane] = casing;
    draws[lane] = stroke;
    maskPaths[lane] = mPath;
    g.appendChild(casing);
    g.appendChild(stroke);
  }

  // 4-segment tapered velocity-boosted travelling packets + lead bead
  const packets = {};
  const beads = {};
  for (const lane of ["lnx", "win", "and"]) {
    const color = lane === "win" ? palette.win : palette.lnx;
    const segs = [];
    for (let si = 0; si < 4; si++) {
      const p = el("path", {
        d: d[lane],
        fill: "none",
        stroke: color,
        "stroke-linecap": "round",
        opacity: "0"
      });
      segs.push(p);
      g.appendChild(p);
    }
    const bead = el("circle", {
      r: isMobile ? "4.6" : "3.4",
      fill: color,
      stroke: palette.casing,
      "stroke-width": isMobile ? "1.6" : "1.1",
      opacity: "0"
    });
    packets[lane] = segs;
    beads[lane] = bead;
    g.appendChild(bead);
  }

  // Crossing nodes + expanding kiss-wake rings
  const nodeR = isMobile ? "10.5" : "8.5";
  const nodeInnerR = isMobile ? "3.8" : "3";
  const nodeEls = [];
  const wakeEls = [];
  for (let i = 0; i < nodes.length; i++) {
    const n = nodes[i];
    const wake = el("circle", {
      cx: n.x,
      cy: n.y,
      r: nodeR,
      fill: "none",
      stroke: palette.wake,
      "stroke-width": isMobile ? "2.2" : "1.5",
      opacity: "0"
    });
    const ng = el("g", { class: "spine-node", "data-idx": i });
    const outer = el("circle", {
      cx: n.x,
      cy: n.y,
      r: nodeR,
      fill: palette.nodeOffFill,
      stroke: palette.nodeOffStroke,
      "stroke-width": isMobile ? "2.1" : "1.5"
    });
    const inner = el("circle", {
      cx: n.x,
      cy: n.y,
      r: nodeInnerR,
      fill: palette.nodeOffDot
    });
    ng.appendChild(outer);
    ng.appendChild(inner);
    g.appendChild(wake);
    g.appendChild(ng);
    wakeEls.push(wake);
    nodeEls.push({ outer, inner });
  }

  return { g, draws, casings, maskPaths, laneStyle, packets, beads, nodeEls, wakeEls, palette };
}

export function createBraidedSpine(hostEl, options = {}) {
  const mode = options.mode || "cobalt"; // "cobalt" | "mono" | "split"
  const getSplitPx = options.getSplitPx || null; // for Variant B polarity horizon
  const isReduced = options.isReduced || (() => false);
  const uid = `sp-${Math.random().toString(36).slice(2, 8)}`;

  let svg = null;
  let layers = [];
  let nodes = [];
  let pathLengths = { lnx: 300, win: 300, and: 300 };
  let refPaths = {};
  let activeLane = null;

  let scrubTarget = 0.65;
  let scrubCurrent = 0.65;
  let scrubVel = 0;
  let nodeLit = [];
  let kissRings = []; // { start, dur, idx }
  let rafId = null;
  let lastTs = 0;
  let destroyed = false;
  let resizeObs = null;

  function paletteSet() {
    const isLight = document.documentElement.getAttribute("data-surface") === "light";
    const monoBg = isLight ? "#f4f2e8" : "#0b0e14";
    const monoInk = isLight ? "#11151b" : "#f4f2e8";
    const monoCobalt = isLight ? "#0755b5" : "#559bff";
    const monoMuted = isLight ? "#505863" : "#98a3b3";
    const monoGuide = isLight ? "rgba(17,21,27,0.22)" : "rgba(244,242,232,0.22)";
    const monoBorderStrong = isLight ? "rgba(17,21,27,0.44)" : "rgba(244,242,232,0.46)";

    const cobaltPal = {
      casing: "#0755b5",
      lnx: "#f4f2e8",
      win: "#f4f2e8",
      guide: "rgba(244,242,232,0.22)",
      wake: "#f4f2e8",
      nodeOffFill: "#0755b5",
      nodeOffStroke: "rgba(244,242,232,0.72)",
      nodeOffDot: "rgba(244,242,232,0.85)",
      nodeOnFill: "#f4f2e8",
      nodeOnStroke: "#f4f2e8",
      nodeOnDot: "#0755b5"
    };

    const monoPal = {
      casing: monoBg,
      lnx: monoCobalt,
      win: monoInk,
      guide: monoGuide,
      wake: monoCobalt,
      nodeOffFill: monoBg,
      nodeOffStroke: monoBorderStrong,
      nodeOffDot: monoMuted,
      nodeOnFill: monoCobalt,
      nodeOnStroke: monoCobalt,
      nodeOnDot: monoBg
    };

    return { cobaltPal, monoPal };
  }

  function rebuild() {
    if (destroyed) return;
    const rect = hostEl.getBoundingClientRect();
    const w = Math.max(40, rect.width || 220);
    const h = Math.max(120, rect.height || 520);
    const isMobile = (window.innerWidth || 1440) < 640;
    // Uniform isotropic viewBox (width always 220, height scaled cleanly!)
    const vbW = 220;
    const vbH = Math.max(300, Number(((h / w) * vbW).toFixed(1)));
    const maxCycles = Math.max(1, Math.floor((vbH - 8) / CYCLE_H));
    // Mobile < 640px caps to <= 2 centered hero braid cycles flanked by straight rails
    const cycleCount = isMobile ? Math.min(maxCycles, 2) : Math.min(maxCycles, 14);
    const usedH = cycleCount * CYCLE_H;
    let topLead = Math.max(0, Math.round((vbH - usedH) / 2));

    let splitVbY = null;
    if (mode === "split") {
      const splitPx = getSplitPx ? getSplitPx() : h * 0.32;
      splitVbY = Math.max(0, Math.min(vbH, (splitPx / h) * vbH));
      // Align seam cleanly at straight vertical bus midpoint (y0 + 126) between Node 1 (y0+76) and Node 2 (y0+176)
      const desiredLead = Math.round(splitVbY - 126);
      topLead = Math.max(0, Math.min(Math.max(0, vbH - usedH), desiredLead));
    }

    const built = buildTiledPaths(vbH, cycleCount, topLead);
    nodes = built.nodes;
    nodeLit = nodes.map(() => false);
    kissRings = [];

    const nextSvg = el("svg", {
      viewBox: `0 0 ${vbW} ${vbH}`,
      preserveAspectRatio: "xMidYMid meet",
      "aria-hidden": "true",
      class: "spine-03c1-svg"
    });
    const defs = el("defs");
    nextSvg.appendChild(defs);

    const { cobaltPal, monoPal } = paletteSet();
    layers = [];

    if (mode === "split") {
      const topId = `${uid}-top`;
      const botId = `${uid}-bot`;
      const cTop = el("clipPath", { id: topId });
      cTop.appendChild(el("rect", { x: -40, y: -10, width: vbW + 80, height: splitVbY + 10 }));
      const cBot = el("clipPath", { id: botId });
      cBot.appendChild(el("rect", { x: -40, y: splitVbY, width: vbW + 80, height: vbH - splitVbY + 20 }));
      defs.appendChild(cTop);
      defs.appendChild(cBot);

      const lTop = buildPaletteLayer({ d: built.d, nodes, vbW, vbH, palette: cobaltPal, prefix: "top", clipUrl: topId, defs, uid, isMobile });
      const lBot = buildPaletteLayer({ d: built.d, nodes, vbW, vbH, palette: monoPal, prefix: "bot", clipUrl: botId, defs, uid, isMobile });
      nextSvg.appendChild(lTop.g);
      nextSvg.appendChild(lBot.g);
      layers.push(lTop, lBot);
    } else if (mode === "cobalt") {
      const l = buildPaletteLayer({ d: built.d, nodes, vbW, vbH, palette: cobaltPal, prefix: "cobalt", defs, uid, isMobile });
      nextSvg.appendChild(l.g);
      layers.push(l);
    } else {
      const l = buildPaletteLayer({ d: built.d, nodes, vbW, vbH, palette: monoPal, prefix: "mono", defs, uid, isMobile });
      nextSvg.appendChild(l.g);
      layers.push(l);
    }

    hostEl.innerHTML = "";
    hostEl.appendChild(nextSvg);
    svg = nextSvg;

    // Measure exact lengths for packets
    refPaths = layers[0].draws;
    for (const lane of ["lnx", "win", "and"]) {
      try {
        pathLengths[lane] = refPaths[lane].getTotalLength() || 300;
      } catch {
        pathLengths[lane] = 300;
      }
    }

    // Initialize progress immediately from current scroll
    updateTargetFromScroll();
    scrubCurrent = isReduced() ? 1 : scrubTarget;
    renderFrame(scrubCurrent, 0, performance.now());
  }

  function updateTargetFromScroll() {
    const vh = window.innerHeight || 900;
    const maxScroll = Math.max(0, document.documentElement.scrollHeight - vh);
    if (maxScroll <= 0 || window.scrollY >= maxScroll - 4) {
      scrubTarget = 1;
      hostEl.dataset.spineTarget = "1.000";
      return;
    }
    const scrollFrac = Math.max(0, Math.min(1, window.scrollY / maxScroll));
    // Smooth monotonic sweep calibrated per variant (no hard floor stall, no early burnout)
    const startP = mode === "cobalt" ? 0.18 : mode === "split" ? 0.14 : 0.22;
    scrubTarget = Math.min(1, startP + scrollFrac * (1 - startP));
    hostEl.dataset.spineTarget = scrubTarget.toFixed(3);
  }

  function applyLaneEmphasis() {
    for (const layer of layers) {
      for (const lane of ["lnx", "win", "and"]) {
        const isDim = activeLane && activeLane !== lane;
        const opacity = isDim ? "0.22" : "1";
        layer.draws[lane].style.opacity = opacity;
        const baseW = layer.laneStyle[lane].w;
        layer.draws[lane].setAttribute("stroke-width", !isDim && activeLane === lane ? String((baseW + 1.2).toFixed(2)) : String(baseW));
      }
    }
  }

  function renderFrame(progress, vel, now) {
    if (!svg || !layers.length) return;
    const reduced = isReduced();
    const pDraw = reduced ? 1 : progress;
    const dash = (100 - pDraw * 100).toFixed(2);
    const tSec = now / 1000;
    const speedBoost = 1 + Math.min(2.6, Math.abs(vel) * 28);

    const laneDefs = [
      { id: "lnx", speed: 0.25, phase: 0.0, baseLen: 0.14 },
      { id: "win", speed: 0.19, phase: 0.34, baseLen: 0.12 },
      { id: "and", speed: 0.15, phase: 0.68, baseLen: 0.10 }
    ];

    for (const layer of layers) {
      const pal = layer.palette;
      for (const lane of ["lnx", "win", "and"]) {
        layer.maskPaths[lane].setAttribute("stroke-dashoffset", dash);
        layer.casings[lane].setAttribute("stroke-dashoffset", dash);
      }

      // Nodes
      for (let i = 0; i < nodes.length; i++) {
        const lit = pDraw >= nodes[i].thresh;
        const ne = layer.nodeEls[i];
        ne.outer.setAttribute("fill", lit ? pal.nodeOnFill : pal.nodeOffFill);
        ne.outer.setAttribute("stroke", lit ? pal.nodeOnStroke : pal.nodeOffStroke);
        ne.inner.setAttribute("fill", lit ? pal.nodeOnDot : pal.nodeOffDot);
      }

      // Travelling tapered packets + lead bead
      for (const ld of laneDefs) {
        const total = pathLengths[ld.id];
        const drawnLen = pDraw * total;
        const segs = layer.packets[ld.id];
        const bead = layer.beads[ld.id];
        const isDim = activeLane && activeLane !== ld.id;

        if (pDraw < 0.04 || reduced || isDim) {
          for (let si = 0; si < 4; si++) segs[si].setAttribute("opacity", "0");
          bead.setAttribute("opacity", "0");
          continue;
        }

        const spanU = (ld.phase + tSec * ld.speed) % 1;
        const headPos = Math.min(drawnLen, spanU * drawnLen);
        const tailScale = Math.min(2.4, 1 + (speedBoost - 1) * 0.55);
        const segSpecs = [
          { f: 1.0, w: 3.0, a: 0.22 },
          { f: 0.68, w: 4.0, a: 0.45 },
          { f: 0.40, w: 4.8, a: 0.72 },
          { f: 0.18, w: 5.5, a: 0.96 }
        ];
        const fade = Math.min(1, headPos / 22) * Math.min(1, (drawnLen - headPos) / 14 + 0.18);
        for (let si = 0; si < 4; si++) {
          const s = segSpecs[si];
          const len = Math.min(headPos, total * ld.baseLen * tailScale * s.f);
          segs[si].setAttribute("stroke-width", String(s.w));
          segs[si].setAttribute("stroke-dasharray", `${len.toFixed(1)} ${total.toFixed(1)}`);
          segs[si].setAttribute("stroke-dashoffset", (len - headPos).toFixed(1));
          segs[si].setAttribute("opacity", (s.a * fade).toFixed(2));
        }
        try {
          const pt = refPaths[ld.id].getPointAtLength(headPos);
          bead.setAttribute("cx", pt.x.toFixed(1));
          bead.setAttribute("cy", pt.y.toFixed(1));
          bead.setAttribute("opacity", Math.min(1, fade + 0.12).toFixed(2));
        } catch {
          bead.setAttribute("opacity", "0");
        }
      }
    }

    // Detect crossing node rising edges -> 540ms cubic ease-out kiss wakes
    if (!reduced) {
      for (let i = 0; i < nodes.length; i++) {
        const lit = pDraw >= nodes[i].thresh;
        if (lit !== nodeLit[i]) {
          nodeLit[i] = lit;
          if (lit) kissRings.push({ idx: i, start: now, dur: 540 });
        }
      }
      for (let k = kissRings.length - 1; k >= 0; k--) {
        const kr = kissRings[k];
        const p = Math.max(0, (now - kr.start) / kr.dur);
        if (p >= 1) {
          for (const layer of layers) layer.wakeEls[kr.idx]?.setAttribute("opacity", "0");
          kissRings.splice(k, 1);
        } else {
          const e = 1 - Math.pow(1 - p, 3);
          const r = (8.5 + e * 17).toFixed(1);
          const op = ((1 - p) * 0.78).toFixed(3);
          for (const layer of layers) {
            const wEl = layer.wakeEls[kr.idx];
            if (wEl) {
              wEl.setAttribute("r", r);
              wEl.setAttribute("opacity", op);
            }
          }
        }
      }
    } else {
      for (const layer of layers) {
        for (const wEl of layer.wakeEls) wEl.setAttribute("opacity", "0");
      }
    }

    hostEl.dataset.spineProgress = pDraw.toFixed(3);
  }

  function tick(ts) {
    if (destroyed) return;
    const dt = lastTs ? Math.max(0.001, Math.min(0.05, (ts - lastTs) / 1000)) : 0.016;
    lastTs = ts;

    updateTargetFromScroll();
    if (isReduced()) {
      scrubCurrent = 1;
      scrubVel = 0;
    } else {
      const diff = scrubTarget - scrubCurrent;
      const step = diff * 0.10;
      scrubCurrent += step;
      scrubVel = scrubVel * 0.88 + (step / dt) * 0.016;
    }
    renderFrame(scrubCurrent, scrubVel, ts);
    rafId = requestAnimationFrame(tick);
  }

  // Initial build + ResizeObserver + fonts.ready recompute
  rebuild();
  if (document.fonts && document.fonts.ready) {
    document.fonts.ready.then(() => {
      if (!destroyed) rebuild();
    });
  }
  if (typeof ResizeObserver !== "undefined") {
    let roTimer = null;
    resizeObs = new ResizeObserver(() => {
      clearTimeout(roTimer);
      roTimer = setTimeout(rebuild, 40);
    });
    resizeObs.observe(hostEl);
  }

  const onScroll = () => updateTargetFromScroll();
  window.addEventListener("scroll", onScroll, { passive: true });
  rafId = requestAnimationFrame(tick);

  return {
    rebuild,
    setActiveLane(lane) {
      activeLane = lane || null;
      applyLaneEmphasis();
      renderFrame(scrubCurrent, scrubVel, performance.now());
    },
    destroy() {
      destroyed = true;
      if (rafId !== null) cancelAnimationFrame(rafId);
      window.removeEventListener("scroll", onScroll);
      if (resizeObs) resizeObs.disconnect();
    }
  };
}
