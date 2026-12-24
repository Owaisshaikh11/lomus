#!/usr/bin/env python3
"""
Mathematical SVG generator for Lomus brand mark prototypes (#151) — V2.
Produces 12 single-ink currentColor marks across 4 concept families,
3 hand-crafted vector wordmarks, and 3 parallel-stream brand motifs.
"""

from __future__ import annotations

import json
import math
from pathlib import Path

Point = tuple[float, float]


def _fmt(v: float) -> str:
    s = f"{v:.2f}".rstrip("0").rstrip(".")
    return "0" if s == "-0" else s


def rounded_poly(pts: list[Point], radii: float | list[float], closed: bool = True) -> str:
    """Build an SVG path with exact circular arc fillets at every vertex."""
    n = len(pts)
    r_list = [float(radii)] * n if isinstance(radii, (int, float)) else [float(r) for r in radii]

    def sub(a: Point, b: Point) -> Point:
        return (a[0] - b[0], a[1] - b[1])

    def add(a: Point, b: Point) -> Point:
        return (a[0] + b[0], a[1] + b[1])

    def mul(a: Point, s: float) -> Point:
        return (a[0] * s, a[1] * s)

    def length(a: Point) -> float:
        return math.hypot(a[0], a[1])

    def norm(a: Point) -> Point:
        l = length(a)
        return (a[0] / l, a[1] / l) if l > 1e-9 else (0.0, 0.0)

    def corner(i: int) -> tuple[Point, Point, float, int]:
        a, b, c = pts[(i - 1) % n], pts[i], pts[(i + 1) % n]
        v_in, v_out = sub(b, a), sub(c, b)
        l_in, l_out = length(v_in), length(v_out)
        u1, u2 = norm(sub(a, b)), norm(sub(c, b))
        dot = max(-1.0, min(1.0, u1[0] * u2[0] + u1[1] * u2[1]))
        theta = math.acos(dot)
        r = r_list[i]
        if r <= 1e-4 or theta < 1e-3 or abs(math.pi - theta) < 1e-3:
            return b, b, 0.0, 0
        d = r / math.tan(theta / 2.0)
        d_max = min(l_in, l_out) * 0.495
        if d > d_max:
            d = d_max
            r = d * math.tan(theta / 2.0)
        t1, t2 = add(b, mul(u1, d)), add(b, mul(u2, d))
        cross = v_in[0] * v_out[1] - v_in[1] * v_out[0]
        return t1, t2, r, (1 if cross > 0 else 0)

    segs: list[str] = []
    start, end = (0, n) if closed else (1, n - 1)
    if not closed:
        segs.append(f"M {_fmt(pts[0][0])} {_fmt(pts[0][1])}")
    for i in range(start, end):
        t1, t2, r, sweep = corner(i)
        segs.append(f"{'M' if (i == 0 and closed) else 'L'} {_fmt(t1[0])} {_fmt(t1[1])}")
        if r > 1e-3:
            segs.append(f"A {_fmt(r)} {_fmt(r)} 0 0 {sweep} {_fmt(t2[0])} {_fmt(t2[1])}")
    segs.append("Z" if closed else f"L {_fmt(pts[-1][0])} {_fmt(pts[-1][1])}")
    return " ".join(segs)


def polyline_open(pts: list[Point], radii: float | list[float]) -> str:
    return rounded_poly(pts, radii, closed=False)


# ---------------------------------------------------------------------------
# FAMILY 1 — Bit-Exact Stream (Soundaura x 6-mark S-channel)
# ---------------------------------------------------------------------------

def mark_1a_pinch_l() -> str:
    """
    Pinch L V2 (Signature Soundaura tribute):
    Bold rounded L stem flowing smoothly into a low, wide Soundaura wave shoulder
    that drops vertically to kiss the detached right foot at tangent pinch (60, 62).
    """
    m1 = (
        "M 19 13 "
        "L 27 13 "
        "A 8 8 0 0 1 35 21 "
        "L 35 46 "
        "C 35 55 40 57 44.5 52 "
        "C 48 48.2 51.2 46.5 55 46.5 "
        "A 5 5 0 0 1 60 51.5 "
        "L 60 62 "
        "A 26 26 0 0 1 34 88 "
        "L 24 88 "
        "A 13 13 0 0 1 11 75 "
        "L 11 21 "
        "A 8 8 0 0 1 19 13 Z"
    )
    m2 = (
        "M 60 62 "
        "L 82 62 "
        "A 7 7 0 0 1 89 69 "
        "L 89 81 "
        "A 7 7 0 0 1 82 88 "
        "L 67 88 "
        "A 7 7 0 0 1 60 81 "
        "L 60 62 Z"
    )
    return f'<path d="{m1}"/><path d="{m2}"/>'


def mark_1b_mirror_stream() -> str:
    """
    Mirror Stream V2 (6-mark top-middle x Bit-Exact Parity):
    Chunky rounded L base separated by an exact 11-unit concentric negative-space
    river from its sculpted corner complement.
    """
    bl = (
        "M 19 12 "
        "L 30 12 "
        "A 8 8 0 0 1 38 20 "
        "L 38 37 "
        "A 22 22 0 0 0 60 59 "
        "L 80 59 "
        "A 8 8 0 0 1 88 67 "
        "L 88 80 "
        "A 8 8 0 0 1 80 88 "
        "L 24 88 "
        "A 12 12 0 0 1 12 76 "
        "L 12 19 "
        "A 7 7 0 0 1 19 12 Z"
    )
    tr = (
        "M 57 12 "
        "L 66 12 "
        "A 22 22 0 0 1 88 34 "
        "L 88 40 "
        "A 8 8 0 0 1 80 48 "
        "L 60 48 "
        "A 11 11 0 0 1 49 37 "
        "L 49 20 "
        "A 8 8 0 0 1 57 12 Z"
    )
    return f'<path d="{bl}"/><path d="{tr}"/>'


def mark_1c_split_foot() -> str:
    """
    Split Foot V2 (6-mark bottom-left stepped arches x Soundaura):
    Two stepped bold rounded wave-blocks with an exact parallel 10-unit concentric
    curved river carving through the L base — crisp architectural rhythm.
    """
    p1 = (
        "M 20 12 "
        "L 32 12 "
        "A 8 8 0 0 1 40 20 "
        "L 40 26 "
        "A 14 14 0 0 0 54 40 "
        "L 68 40 "
        "A 7 7 0 0 1 75 47 "
        "L 75 48 "
        "A 7 7 0 0 1 68 55 "
        "L 40 55 "
        "A 28 28 0 0 1 12 27 "
        "L 12 20 "
        "A 8 8 0 0 1 20 12 Z"
    )
    # Exact concentric offset R = 28 + 10 = 38 centered at (40, 27)
    # At x=12: y = 27 + sqrt(38^2 - 28^2) = 52.69
    p2 = (
        "M 12 52.69 "
        "A 38 38 0 0 0 40 65 "
        "L 81 65 "
        "A 7 7 0 0 1 88 72 "
        "L 88 81 "
        "A 7 7 0 0 1 81 88 "
        "L 24 88 "
        "A 12 12 0 0 1 12 76 Z"
    )
    return f'<path d="{p1}"/><path d="{p2}"/>'


# ---------------------------------------------------------------------------
# FAMILY 2 — Tri-Device Phase Ribbon (3 equal parallel tracks)
# ---------------------------------------------------------------------------

def mark_2a_phase_l() -> str:
    """
    Phase L (Tri-Device Parallel Corner):
    Three identical-weight (9.5u) concentric rounded L tracks sweeping around C=(58.4,43)
    with staggered harmonic terminal lengths — Linux, Windows, Android in phase.
    """
    cx, cy = 58.4, 43.0
    sw, gap, r_inner = 9.5, 6.2, 12.6
    pitch = sw + gap
    paths = []
    for r, top_y, right_x in [
        (r_inner + 2 * pitch, 12.5, 89.5),
        (r_inner + 1 * pitch, 18.5, 83.5),
        (r_inner + 0 * pitch, 25.5, 76.5),
    ]:
        x, y = cx - r, cy + r
        d = f"M {_fmt(x)} {_fmt(top_y)} L {_fmt(x)} {_fmt(cy)} A {_fmt(r)} {_fmt(r)} 0 0 0 {_fmt(cx)} {_fmt(y)} L {_fmt(right_x)} {_fmt(y)}"
        paths.append(
            f'<path d="{d}" fill="none" stroke="currentColor" stroke-width="{_fmt(sw)}" stroke-linecap="butt"/>'
        )
    return "".join(paths)


def mark_2b_s_sync() -> str:
    """
    S-Sync (6-mark top-right x Tri-Device Lockstep):
    Three equal S-curve ribbons stacked in phase lockstep with stepped right-hand
    terminals building forward L momentum across the canvas.
    """
    def s_ribbon(x0: float, x_mid: float, x1: float, y_top: float, y_bot: float, span: float = 36.0) -> str:
        xa, xb = x_mid - span / 2.0, x_mid + span / 2.0
        return (
            f"M {_fmt(x0)} {_fmt(y_top)} L {_fmt(xa)} {_fmt(y_top)} "
            f"C {_fmt(xa + span * 0.55)} {_fmt(y_top)} {_fmt(xb - span * 0.55)} {_fmt(y_bot)} {_fmt(xb)} {_fmt(y_bot)} "
            f"L {_fmt(x1)} {_fmt(y_bot)}"
        )

    sw = 10.2
    paths = []
    for x0, x1, y1, y2 in [(13, 67, 20, 36), (13, 77, 42, 58), (13, 88, 64, 80)]:
        d = s_ribbon(x0, 48, x1, y1, y2)
        paths.append(
            f'<path d="{d}" fill="none" stroke="currentColor" stroke-width="{_fmt(sw)}" stroke-linecap="butt"/>'
        )
    return "".join(paths)


def mark_2c_concentric_l() -> str:
    """
    Concentric L (Mass-dominant Tri-Groove Block):
    Architectural rounded L sliced by two razor-clean concentric phase grooves into
    three flush bands — 67% solid ink for effortless 16px favicon punch.
    """
    cx, cy, sw = 60.0, 40.0, 11.0
    paths = []
    for r in (42.0, 26.0, 10.0):
        r_out, r_in = r + sw / 2.0, max(2.0, r - sw / 2.0)
        d = (
            f"M {_fmt(cx - r_out)} 12 L {_fmt(cx - r_in)} 12 L {_fmt(cx - r_in)} {_fmt(cy)} "
            f"A {_fmt(r_in)} {_fmt(r_in)} 0 0 0 {_fmt(cx)} {_fmt(cy + r_in)} "
            f"L 88 {_fmt(cy + r_in)} L 88 {_fmt(cy + r_out)} L {_fmt(cx)} {_fmt(cy + r_out)} "
            f"A {_fmt(r_out)} {_fmt(r_out)} 0 0 1 {_fmt(cx - r_out)} {_fmt(cy)} Z"
        )
        paths.append(f'<path d="{d}"/>')
    return "".join(paths)


# ---------------------------------------------------------------------------
# FAMILY 3 — Folded Tonearm / Track L (Owner's #2 Favorite: slanted solid + hollow)
# ---------------------------------------------------------------------------

def mark_3a_cantilever() -> str:
    """
    Cantilever V2 (Direct evolution of owner's favorite tilted folded L):
    Exact 1:2 forward slant, larger balanced footprint (x=9..92, y=18..82),
    spacious hollow folded loop (height 20u, wall 6.0u), crisp diagonal slit.
    """
    outer_k = rounded_poly(
        [
            (9, 18),   # arm TL
            (30, 18),  # arm TR
            (46, 50),  # arm meets tray roof (dx=16, dy=32 -> k=0.5)
            (76, 50),  # tray TR
            (92, 82),  # tray BR (dx=16, dy=32 -> k=0.5)
            (44, 82),  # base fold BL
            (22, 62),  # heel knee
        ],
        [4.5, 4.5, 1.5, 4.5, 6.5, 7.5, 10.5],
    )
    hole_k = rounded_poly(
        [(45.5, 56), (72.5, 56), (82.5, 76), (55.5, 76)],
        [3.2, 3.2, 3.2, 3.2],
    )
    nose_k = rounded_poly(
        [(45.5, 32), (61.5, 32), (77.5, 52.5), (55.5, 52.5)],
        [4.0, 4.5, 2.0, 0],
    )
    return f'<path fill-rule="evenodd" d="{outer_k} {hole_k}"/><path d="{nose_k}"/>'


def mark_3b_tonearm_lock() -> str:
    """
    Tonearm Lock V2 (Favicon-proof sleek slanted L + hollow horizontal track):
    Taller forward-leaning solid arm + extended horizontal stadium hollow loop
    so it reads unmistakably as a dynamic L (never lowercase 'b').
    """
    outer_3b = (
        "M 15 14 "
        "L 26.5 14 "
        "A 5.5 5.5 0 0 1 31.3 16.8 "
        "L 51.4 54 "
        "L 75 54 "
        "A 16 16 0 0 1 75 86 "
        "L 44 86 "
        "A 15 15 0 0 1 30.8 78.1 "
        "L 10.2 21.6 "
        "A 5.5 5.5 0 0 1 15 14 Z"
    )
    hole_3b = (
        "M 56.8 61.2 "
        "L 75 61.2 "
        "A 8.8 8.8 0 0 1 75 78.8 "
        "L 56.8 78.8 "
        "A 8.8 8.8 0 0 1 56.8 61.2 Z"
    )
    return f'<path fill-rule="evenodd" d="{outer_3b} {hole_3b}"/>'


def mark_3c_ribbon_fold() -> str:
    """
    Ribbon Fold V2 (Slanted Origami L / Subtle Lifted Sleeve):
    Relaxed ~10-degree forward lift angle, wide balanced footprint, razor-parallel
    hollow fold channel — dynamic L + flat Playlist folder.
    """
    outer_3c = rounded_poly(
        [
            (10, 18),
            (30, 18),
            (43, 55),
            (85, 47),
            (91, 76),
            (30, 87.7),
        ],
        [4.5, 4.5, 2.0, 4.5, 5.5, 8.0],
    )
    hole_3c = rounded_poly(
        [(46.5, 62.5), (79.5, 56.2), (82.4, 70.0), (49.4, 76.3)],
        [2.8, 2.8, 2.8, 2.8],
    )
    return f'<path fill-rule="evenodd" d="{outer_3c} {hole_3c}"/>'


# ---------------------------------------------------------------------------
# FAMILY 4 — Wildcard Sculptural Monogram (LO / Wave Pinch / Monoline Pulse)
# ---------------------------------------------------------------------------

def mark_4a_lo_groove() -> str:
    """
    LO Groove V2 (Sculptural L cradling a hovering O ring):
    Monumental bold rounded L supporting a circular O disc inside its upper-right
    pocket with an exact 10-unit negative-space channel — zero 'b' ambiguity.
    """
    l_shape = (
        "M 19 12 "
        "L 27 12 "
        "A 7 7 0 0 1 34 19 "
        "L 34 56 "
        "A 10 10 0 0 0 44 66 "
        "L 81 66 "
        "A 7 7 0 0 1 88 73 "
        "L 88 81 "
        "A 7 7 0 0 1 81 88 "
        "L 26 88 "
        "A 14 14 0 0 1 12 74 "
        "L 12 19 "
        "A 7 7 0 0 1 19 12 Z"
    )
    cx, cy, ro, ri = 66.0, 34.0, 22.0, 8.8
    o_outer = (
        f"M {_fmt(cx - ro)} {_fmt(cy)} "
        f"A {_fmt(ro)} {_fmt(ro)} 0 1 0 {_fmt(cx + ro)} {_fmt(cy)} "
        f"A {_fmt(ro)} {_fmt(ro)} 0 1 0 {_fmt(cx - ro)} {_fmt(cy)} Z"
    )
    o_inner = (
        f"M {_fmt(cx - ri)} {_fmt(cy)} "
        f"A {_fmt(ri)} {_fmt(ri)} 0 1 1 {_fmt(cx + ri)} {_fmt(cy)} "
        f"A {_fmt(ri)} {_fmt(ri)} 0 1 1 {_fmt(cx - ri)} {_fmt(cy)} Z"
    )
    return f'<path d="{l_shape}"/><path fill-rule="evenodd" d="{o_outer} {o_inner}"/>'


def mark_4b_wave_pinch() -> str:
    """
    Wave Pinch V2 (6-mark bottom-right x Asymmetric L Matrix):
    Tight 10-unit flowing negative-space star parting three heavy L-anchored corner
    lobes from one balanced top-right Catalog node.
    """
    tl = (
        "M 20 12 L 37 12 A 8 8 0 0 1 45 20 L 45 23 "
        "A 22 22 0 0 1 23 45 L 20 45 A 8 8 0 0 1 12 37 L 12 20 A 8 8 0 0 1 20 12 Z"
    )
    bl = (
        "M 20 55 L 23 55 A 22 22 0 0 1 45 77 L 45 80 "
        "A 8 8 0 0 1 37 88 L 20 88 A 8 8 0 0 1 12 80 L 12 63 A 8 8 0 0 1 20 55 Z"
    )
    br = (
        "M 77 55 L 80 55 A 8 8 0 0 1 88 63 L 88 80 "
        "A 8 8 0 0 1 80 88 L 63 88 A 8 8 0 0 1 55 80 L 55 77 A 22 22 0 0 1 77 55 Z"
    )
    tr_dot = "M 71.5 14.5 A 14 14 0 1 1 71.49 14.5 Z"
    return f'<path d="{tl}"/><path d="{bl}"/><path d="{br}"/><path d="{tr_dot}"/>'


def mark_4c_monoline_pulse() -> str:
    """
    Monoline Pulse V2 (Continuous single-stroke L + acoustic pulse):
    One unbroken bold rounded stroke descending as an L stem, gliding along the
    baseline, rising into a crisp open audio crest, and exiting cleanly right.
    """
    d = (
        "M 15 17 "
        "L 15 62 "
        "A 18 18 0 0 0 33 80 "
        "L 38 80 "
        "C 49 80 48 34 59 34 "
        "C 70 34 69 80 80 80 "
        "L 86 80"
    )
    return (
        f'<path d="{d}" fill="none" stroke="currentColor" '
        f'stroke-width="10.8" stroke-linecap="round" stroke-linejoin="round"/>'
    )


# ---------------------------------------------------------------------------
# HAND-CRAFTED VECTOR WORDMARKS (Zero font dependency!)
# ---------------------------------------------------------------------------

def wordmark_luvi() -> str:
    """LUVI-inspired sculpted uppercase 'LOMUS' — pure paths, zero clipPath/defs."""
    sw = 11.5
    # Compute flush horizontal top cut at y=8.25 for forward-slanted '/' spine of L!
    # Centerline from (28, 8.25) -> (11.5, 66) -> (46, 66); half-stroke = 5.75.
    # For a crisp flat top cut at y=8.25, shift centerline start & end with a filled polygon
    # on the slanted left leg meeting the bottom rounded heel cleanly!
    dx, dy = 11.5 - 28.0, 66.0 - 8.25  # (-16.5, 57.75)
    L_len = math.hypot(dx, dy)
    nx, ny = -dy / L_len * (sw / 2.0), dx / L_len * (sw / 2.0)  # perpendicular (pointing left-up)
    # Wait: inward normal pointing right-down = (-nx, -ny)
    # Intersection of line (P + s*(dx,dy)) with y=8.25:
    def hit_y(px: float, py: float, target_y: float) -> Point:
        s = (target_y - py) / dy
        return (px + s * dx, target_y)

    # Outer edge runs left side (shifted by +nx, +ny? check nx < 0!).
    # dx=-16.5, dy=57.75 -> -dy = -57.75 < 0 (LEFT), dx = -16.5 < 0 (UP) -> yes outer-left!
    tl_out = hit_y(28.0 + nx, 8.25 + ny, 8.25)
    tl_in = hit_y(28.0 - nx, 8.25 - ny, 8.25)
    # Where outer-left hits bottom y=71.75:
    bl_out = hit_y(28.0 + nx, 8.25 + ny, 71.75)
    # Where inner-right hits inner shelf y=60.25:
    bl_in = hit_y(28.0 - nx, 8.25 - ny, 60.25)
    L_filled = rounded_poly(
        [tl_out, tl_in, bl_in, (47.0, 60.25), (47.0, 71.75), bl_out],
        [0, 0, 5.5, 0, 0, 14.5],
    )
    O = rounded_poly([(61, 14), (107, 14), (107, 66), (61, 66)], 23)
    M = (
        "M 127 71.75 L 127 24 "
        "A 10 10 0 0 1 145.3 18.4 "
        "L 158 39.5 L 170.7 18.4 "
        "A 10 10 0 0 1 189 24 L 189 71.75"
    )
    U = "M 209 8.25 L 209 44 A 22 22 0 0 0 253 44 L 253 8.25"
    S = (
        "M 314 23 A 11 9 0 0 0 303 14 L 289 14 "
        "A 13 13 0 0 0 289 40 L 304 40 "
        "A 13 13 0 0 1 304 66 L 288 66 A 11 9 0 0 1 277 57"
    )
    return (
        f'<path d="{L_filled}" fill="currentColor"/>'
        f'<g fill="none" stroke="currentColor" stroke-width="{sw}" '
        f'stroke-linecap="butt" stroke-linejoin="round">'
        f'<path d="{O}"/><path d="{M}"/><path d="{U}"/><path d="{S}"/>'
        f"</g>"
    )


def wordmark_chamfer() -> str:
    """Chamfered Hi-Fi uppercase 'LOMUS' (Braun/Nagra 45-degree corner cuts)."""
    sw = 11.2
    L = "M 14 8.4 L 14 55 L 25 66 L 52 66"
    O = "M 83 14 L 103 14 L 116 27 L 116 53 L 103 66 L 83 66 L 70 53 L 70 27 Z"
    M = "M 138 71.6 L 138 14 L 150 14 L 169 45 L 188 14 L 200 14 L 200 71.6"
    U = "M 222 8.4 L 222 53 L 235 66 L 255 66 L 268 53 L 268 8.4"
    S = "M 334 27 L 321 14 L 301 14 L 290 25 L 290 31 L 299 40 L 325 40 L 334 49 L 334 55 L 323 66 L 301 66 L 288 53"
    return (
        f'<g fill="none" stroke="currentColor" stroke-width="{sw}" '
        f'stroke-linecap="butt" stroke-linejoin="miter" stroke-miterlimit="3">'
        f'<path d="{L}"/><path d="{O}"/><path d="{M}"/><path d="{U}"/><path d="{S}"/>'
        f"</g>"
    )


def wordmark_soundaura() -> str:
    """Soundaura-inspired tight geometric lowercase 'lomus'."""
    sw = 11.4
    l_ch = "M 14 7 L 14 67.7"
    o_ch = "M 37 45 A 17 17 0 1 0 71 45 A 17 17 0 1 0 37 45 Z"
    m_ch = (
        "M 92 67.7 L 92 22.3 "
        "M 92 43.5 A 16.5 16 0 0 1 125 43.5 L 125 67.7 "
        "M 125 43.5 A 16.5 16 0 0 1 158 43.5 L 158 67.7"
    )
    u_ch = "M 180 22.3 L 180 46 A 17 16 0 0 0 214 46 L 214 22.3 M 214 46 L 214 67.7"
    s_ch = (
        "M 266 34.5 A 12 7 0 0 0 254 28 L 246 28 "
        "A 9.5 8.5 0 0 0 246 45 L 257 45 "
        "A 9.5 8.5 0 0 1 257 62 L 246 62 A 12 7 0 0 1 234 55.5"
    )
    return (
        f'<g fill="none" stroke="currentColor" stroke-width="{sw}" '
        f'stroke-linecap="butt" stroke-linejoin="round">'
        f'<path d="{l_ch}"/><path d="{o_ch}"/><path d="{m_ch}"/><path d="{u_ch}"/><path d="{s_ch}"/>'
        f"</g>"
    )


# ---------------------------------------------------------------------------
# 3 BRAND GRAPHIC MOTIFS (Soundaura-inspired parallel stream ribbons)
# ---------------------------------------------------------------------------

def motif_phase_s_stream() -> str:
    lines = []
    for i in range(9):
        y1, y2 = 152 + i * 18, 24 + i * 18
        sw, op = (7.2, "1") if i in (0, 4, 8) else (4.2, "0.38")
        d = f"M 0 {y1} L 185 {y1} C 315 {y1} 285 {y2} 415 {y2} L 600 {y2}"
        lines.append(f'<path d="{d}" fill="none" stroke="currentColor" stroke-width="{sw}" opacity="{op}"/>')
    return "".join(lines)


def motif_tri_device_conduit() -> str:
    lines = []
    cx, cy = 380.0, 20.0
    for i in range(11):
        r = 62.0 + i * 24.0
        sw, op = (11.0, "1") if i in (2, 5, 8) else (2.0, "0.26")
        d = f"M {cx - r} 0 L {cx - r} {cy} A {r} {r} 0 0 0 {cx} {cy + r} L 600 {cy + r}"
        lines.append(f'<path d="{d}" fill="none" stroke="currentColor" stroke-width="{sw}" opacity="{op}"/>')
    return "".join(lines)


def motif_groove_horizon() -> str:
    lines = []
    for i in range(7):
        y1 = 80 + i * 32
        y2 = y1 - 36
        sw, op = (10.0, "1") if i in (1, 3, 5) else (3.5, "0.32")
        xa = 150 + i * 26
        xb = xa + 120
        d = f"M 0 {y1} L {xa} {y1} C {xa + 64} {y1} {xb - 64} {y2} {xb} {y2} L 600 {y2}"
        lines.append(f'<path d="{d}" fill="none" stroke="currentColor" stroke-width="{sw}" opacity="{op}"/>')
    return "".join(lines)


# ---------------------------------------------------------------------------
# Assemble dataset
# ---------------------------------------------------------------------------

MARKS = [
    {
        "id": "1a", "family": 1, "familyName": "Bit-Exact Stream", "familyNote": "Soundaura × 6-mark S-channel",
        "name": "Pinch L",
        "concept": "Bold rounded L stem flowing into a low sculpted wave shoulder that kisses the detached right foot at a single razor-sharp tangent pinch.",
        "why": "Closest spiritual heir to Soundaura: chunky rounded warmth colliding with a crisp tangent node that encodes L + audio pulse.",
        "ref": "01-soundaura.jpg", "androidBg": "#0755b5", "svg": mark_1a_pinch_l(),
    },
    {
        "id": "1b", "family": 1, "familyName": "Bit-Exact Stream", "familyNote": "Soundaura × 6-mark S-channel",
        "name": "Mirror Stream",
        "concept": "Chunky L base separated by an exact 11-unit concentric negative-space river from its sculpted corner complement — twin Devices holding identical state.",
        "why": "Rock-solid square silhouette makes this the strongest 16px favicon and Android adaptive icon anchor in Family 1.",
        "ref": "02-monochrome-grid.png", "androidBg": "#0d121a", "svg": mark_1b_mirror_stream(),
    },
    {
        "id": "1c", "family": 1, "familyName": "Bit-Exact Stream", "familyNote": "Soundaura × 6-mark S-channel",
        "name": "Split Foot",
        "concept": "Two stepped, rounded wave arches slicing cleanly along an exact concentric 10-unit curve — grounded L split by a flowing audio channel.",
        "why": "High kinetic warmth from the stacked curved blocks in the 6-mark grid while staying unmistakably an L from hero down to nav icon.",
        "ref": "02-monochrome-grid.png", "androidBg": "#0755b5", "svg": mark_1c_split_foot(),
    },
    {
        "id": "2a", "family": 2, "familyName": "Tri-Device Phase Ribbon", "familyNote": "3 equal tracks: Linux · Windows · Android",
        "name": "Phase L",
        "concept": "Three identical-weight concentric rounded L tracks curving around a single geometric origin with staggered harmonic terminal lengths.",
        "why": "Abstract, crisp expression of Lomus's three equal Devices moving in bit-exact lockstep with zero device-icon clichés.",
        "ref": "01-soundaura.jpg", "androidBg": "#0d121a", "svg": mark_2a_phase_l(),
    },
    {
        "id": "2b", "family": 2, "familyName": "Tri-Device Phase Ribbon", "familyNote": "3 equal tracks: Linux · Windows · Android",
        "name": "S-Sync",
        "concept": "Three equal S-curve ribbons stacked in phase lockstep with stepped right-hand terminals building forward L momentum across the canvas.",
        "why": "Directly evolves the 6-mark top-right staggered ribbon language into a signature audio-sync waveform with crisp flat architectural cuts.",
        "ref": "02-monochrome-grid.png", "androidBg": "#0755b5", "svg": mark_2b_s_sync(),
    },
    {
        "id": "2c", "family": 2, "familyName": "Tri-Device Phase Ribbon", "familyNote": "3 equal tracks: Linux · Windows · Android",
        "name": "Concentric L",
        "concept": "Mass-dominant architectural L block carved by two razor-clean concentric phase grooves — 67% solid ink for effortless tiny-size punch.",
        "why": "Reads like vintage Braun / Dieter Rams speaker hardware meets vinyl grooves. Unbeatable crispness at 16px and Android monochrome icons.",
        "ref": "01-soundaura.jpg", "androidBg": "#0d121a", "svg": mark_2c_concentric_l(),
    },
    {
        "id": "3a", "family": 3, "familyName": "Folded Tonearm / Track L", "familyNote": "Owner favorite slanted solid + hollow L",
        "name": "Cantilever",
        "concept": "Exact 1:2 forward-slanted solid arm folding into a spacious hollow folded loop, capped by a notched sleeve lip / turntable headshell.",
        "why": "Faithfully re-engineers the exact tension you loved in the tilted folded L — solid mass vs. hollow interior — in pure flat Lomus geometry.",
        "ref": "04-folded-l.jpg", "androidBg": "#0d121a", "svg": mark_3a_cantilever(),
    },
    {
        "id": "3b", "family": 3, "familyName": "Folded Tonearm / Track L", "familyNote": "Owner favorite slanted solid + hollow L",
        "name": "Tonearm Lock",
        "concept": "Tall forward-leaning solid arm pivoting cleanly into an elongated horizontal stadium hollow loop — tonearm resting on a flat Playlist track.",
        "why": "Distills Cantilever down to its boldest possible silhouette: generous hollow interior, sleek horizontal L stance, zero small tabs.",
        "ref": "04-folded-l.jpg", "androidBg": "#0755b5", "svg": mark_3b_tonearm_lock(),
    },
    {
        "id": "3c", "family": 3, "familyName": "Folded Tonearm / Track L", "familyNote": "Owner favorite slanted solid + hollow L",
        "name": "Ribbon Fold",
        "concept": "Dynamic slanted L stem folding cleanly into a subtly lifted (~10°) hollow sleeve wing — flat Playlist folder opening or rising audio crest.",
        "why": "Most kinetic and distinctive silhouette of Family 3; stands out instantly in a sea of flat square developer logos.",
        "ref": "04-folded-l.jpg", "androidBg": "#0d121a", "svg": mark_3c_ribbon_fold(),
    },
    {
        "id": "4a", "family": 4, "familyName": "Wildcard Sculptural Monogram", "familyNote": "Clever L+O / asymmetric cross / single pulse",
        "name": "LO Groove",
        "concept": "Bold rounded L cradling a circular O disc cleanly inside its upper-right pocket with an exact 10-unit negative-space channel — zero 'b' trap.",
        "why": "Encodes two letters of Lomus at once with Bauhaus album-sleeve poise, equally crisp in favicon, README, and Android circle mask.",
        "ref": "01-soundaura.jpg", "androidBg": "#0755b5", "svg": mark_4a_lo_groove(),
    },
    {
        "id": "4b", "family": 4, "familyName": "Wildcard Sculptural Monogram", "familyNote": "Clever L+O / asymmetric cross / single pulse",
        "name": "Wave Pinch",
        "concept": "Three heavy rounded corner lobes anchored in an unmistakable L around a flowing 10-unit star void, plus a detached top-right Catalog node.",
        "why": "Reinvents the 6-mark bottom-right pinch cross specifically for Lomus's topology: 3 equal Devices orbiting one clean hub.",
        "ref": "02-monochrome-grid.png", "androidBg": "#0d121a", "svg": mark_4b_wave_pinch(),
    },
    {
        "id": "4c", "family": 4, "familyName": "Wildcard Sculptural Monogram", "familyNote": "Clever L+O / asymmetric cross / single pulse",
        "name": "Monoline Pulse",
        "concept": "One unbroken constant-weight rounded stroke descending as an L stem, rising into a single crisp audio crest, and exiting cleanly rightward.",
        "why": "Turns the 6-mark continuous ribbon into an unmistakable signal-flow L — warm, kinetic, zero trapped spiral.",
        "ref": "02-monochrome-grid.png", "androidBg": "#0755b5", "svg": mark_4c_monoline_pulse(),
    },
]

WORDMARKS = [
    {
        "id": "luvi", "name": "LUVI-Cut Uppercase", "label": "LOMUS", "ref": "03-luvi-wordmark.jpg",
        "viewBox": "0 0 330 80",
        "note": "Heavy uniform stroke, flush-cut forward-slanted L spine, rounded stadium O/U/S counters, sculptural M.",
        "svg": wordmark_luvi(),
    },
    {
        "id": "chamfer", "name": "Chamfered Hi-Fi", "label": "LOMUS", "ref": "03-luvi-wordmark.jpg",
        "viewBox": "0 0 350 80",
        "note": "45-degree Braun/Nagra industrial corner cuts with tightened L–O kerning — razor-sharp beside Phase L or Cantilever.",
        "svg": wordmark_chamfer(),
    },
    {
        "id": "soundaura", "name": "Tight Lowercase", "label": "lomus", "ref": "01-soundaura.jpg",
        "viewBox": "0 0 280 80",
        "note": "Warm circular geometric lowercase echoing Soundaura's approachable confidence and crisp horizontal cuts.",
        "svg": wordmark_soundaura(),
    },
]

MOTIFS = [
    {
        "id": "stream", "name": "Phase S-Stream", "viewBox": "0 0 600 320",
        "note": "9 equidistant parallel ribbons bending along a lossless S-curve — ideal for Hero backdrops & OG cards.",
        "svg": motif_phase_s_stream(),
    },
    {
        "id": "conduit", "name": "Tri-Device Conduit", "viewBox": "0 0 600 320",
        "note": "3 bold primary device tracks flanked by fine concentric guide rails — ideal for /docs headers & README banners.",
        "svg": motif_tri_device_conduit(),
    },
    {
        "id": "horizon", "name": "Groove Horizon", "viewBox": "0 0 600 320",
        "note": "Staggered parallel audio-stream bands climbing across the canvas with crisp alternating weight.",
        "svg": motif_groove_horizon(),
    },
]


def main() -> None:
    out = Path(__file__).parent / "assets.json"
    out.write_text(json.dumps({"marks": MARKS, "wordmarks": WORDMARKS, "motifs": MOTIFS}, indent=2))
    print(f"Wrote {out} ({len(MARKS)} marks, {len(WORDMARKS)} wordmarks, {len(MOTIFS)} motifs)")


if __name__ == "__main__":
    main()
