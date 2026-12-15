use super::state::Breakpoint;
use super::theme::Theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use std::f32::consts::{PI, TAU};
use std::sync::OnceLock;

/// Total duration of the per-line staggered Monoton Braille sweep animation (`1650ms`).
pub const WORDMARK_ANIM_MS: u64 = 1650;

/// Phase delay between consecutive parallel Monoton strokes (`lane` `0..=max_lane`).
const LANE_PHASE_STEP: f32 = 0.14;

const BRAILLE_BITS: [[u8; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordmarkMode {
    Braille,
    HalfBlock,
}

#[derive(Debug, Clone, Copy)]
pub struct WordmarkSpec {
    pub mode: WordmarkMode,
    pub cols: u16,
    pub rows: u16,
}

impl WordmarkSpec {
    pub fn for_breakpoint(bp: Breakpoint) -> Option<Self> {
        match bp {
            Breakpoint::Wide => Some(Self {
                mode: WordmarkMode::Braille,
                cols: 84,
                rows: 11,
            }),
            Breakpoint::Medium => Some(Self {
                mode: WordmarkMode::Braille,
                cols: 64,
                rows: 9,
            }),
            Breakpoint::Narrow => Some(Self {
                mode: WordmarkMode::HalfBlock,
                cols: 48,
                rows: 3,
            }),
            Breakpoint::TooSmall => None,
        }
    }
}

struct Stroke {
    lane: u8,
    pts: Vec<[f32; 2]>,
}

pub struct WordmarkRaster {
    pub spec: WordmarkSpec,
    sub_w: usize,
    max_lane: u8,
    active: Vec<bool>,
    lane: Vec<u8>,
    progress: Vec<f32>,
}

static WIDE_RASTER: OnceLock<WordmarkRaster> = OnceLock::new();
static MEDIUM_RASTER: OnceLock<WordmarkRaster> = OnceLock::new();
static NARROW_RASTER: OnceLock<WordmarkRaster> = OnceLock::new();

pub fn cached_raster(bp: Breakpoint) -> Option<&'static WordmarkRaster> {
    match bp {
        Breakpoint::Wide => Some(WIDE_RASTER.get_or_init(|| {
            compute_raster(WordmarkSpec::for_breakpoint(Breakpoint::Wide).expect("wide spec"))
        })),
        Breakpoint::Medium => Some(MEDIUM_RASTER.get_or_init(|| {
            compute_raster(WordmarkSpec::for_breakpoint(Breakpoint::Medium).expect("medium spec"))
        })),
        Breakpoint::Narrow => Some(NARROW_RASTER.get_or_init(|| {
            compute_raster(WordmarkSpec::for_breakpoint(Breakpoint::Narrow).expect("narrow spec"))
        })),
        Breakpoint::TooSmall => None,
    }
}

fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

fn dist_to_segment(px: f32, py: f32, a: [f32; 2], b: [f32; 2]) -> f32 {
    let vx = b[0] - a[0];
    let vy = b[1] - a[1];
    let wx = px - a[0];
    let wy = py - a[1];
    let len2 = vx * vx + vy * vy;
    let t = if len2 > 0.0 {
        ((wx * vx + wy * vy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dx = px - (a[0] + t * vx);
    let dy = py - (a[1] + t * vy);
    dx.hypot(dy)
}

fn dist_to_polyline(px: f32, py: f32, pts: &[[f32; 2]]) -> f32 {
    let mut min_d = f32::INFINITY;
    for win in pts.windows(2) {
        let d = dist_to_segment(px, py, win[0], win[1]);
        if d < min_d {
            min_d = d;
        }
    }
    min_d
}

fn sample_arc(cx: f32, cy: f32, rx: f32, ry: f32, a0: f32, a1: f32, steps: usize) -> Vec<[f32; 2]> {
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let a = a0 + (a1 - a0) * (i as f32 / steps as f32);
        pts.push([cx + rx * a.cos(), cy + ry * a.sin()]);
    }
    pts
}

fn sample_cubic(
    p0: [f32; 2],
    p1: [f32; 2],
    p2: [f32; 2],
    p3: [f32; 2],
    steps: usize,
) -> Vec<[f32; 2]> {
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let u = 1.0 - t;
        let uu = u * u;
        let tt = t * t;
        pts.push([
            uu * u * p0[0] + 3.0 * uu * t * p1[0] + 3.0 * u * tt * p2[0] + tt * t * p3[0],
            uu * u * p0[1] + 3.0 * uu * t * p1[1] + 3.0 * u * tt * p2[1] + tt * t * p3[1],
        ]);
    }
    pts
}

fn offset_polyline(pts: &[[f32; 2]], d: f32) -> Vec<[f32; 2]> {
    let mut out = Vec::with_capacity(pts.len());
    for i in 0..pts.len() {
        let prev = pts[i.saturating_sub(1)];
        let next = pts[(i + 1).min(pts.len().saturating_sub(1))];
        let mut tx = next[0] - prev[0];
        let mut ty = next[1] - prev[1];
        let len = tx.hypot(ty);
        if len > 0.0 {
            tx /= len;
            ty /= len;
        } else {
            tx = 1.0;
            ty = 0.0;
        }
        out.push([pts[i][0] - ty * d, pts[i][1] + tx * d]);
    }
    out
}

fn build_monoton_strokes(sub_w: f32) -> Vec<Stroke> {
    let sx: f32 = sub_w / 168.0;
    let sy: f32 = if sub_w <= 60.0 {
        6.0 / 44.0
    } else if sub_w >= 150.0 {
        1.0
    } else {
        36.0 / 44.0
    };
    let is_narrow = sub_w <= 60.0;
    let lanes: usize = if is_narrow {
        1
    } else if sub_w >= 150.0 {
        4
    } else {
        3
    };
    let pitch: f32 = if is_narrow {
        0.0
    } else if sub_w >= 150.0 {
        2.15
    } else {
        2.05
    };

    let mut strokes = Vec::new();

    let l_x0 = if is_narrow {
        2.5
    } else {
        (2.5 * sx).round() + 0.5
    };
    let l_y_base = if is_narrow {
        5.2
    } else {
        (40.0 * sy).round() + 0.5
    };
    let l_y_top = if is_narrow {
        0.8
    } else {
        (3.0 * sy).round() + 0.5
    };
    let l_x_end = 24.8 * sx;
    for k in 0..lanes {
        let off = k as f32 * pitch;
        strokes.push(Stroke {
            lane: k as u8,
            pts: vec![
                [l_x0 + off, l_y_top],
                [l_x0 + off, l_y_base - off],
                [l_x_end, l_y_base - off],
            ],
        });
    }

    // o: concentric ellipses
    let o_cx = 41.5 * sx;
    let o_cy = if is_narrow { 3.5 } else { 26.5 * sy };
    for k in 0..lanes {
        let off = k as f32 * pitch;
        let rx = 13.8 * sx - off;
        let ry = (if is_narrow { 1.8 } else { 14.0 * sy }) - off;
        strokes.push(Stroke {
            lane: k as u8,
            pts: sample_arc(o_cx, o_cy, rx, ry, 0.0, TAU, 68),
        });
    }

    // m: concentric twin arches
    let m_l = if is_narrow {
        61.0 * sx
    } else {
        (61.0 * sx).round() + 0.5
    };
    let half_span = (lanes as f32 - 1.0) * 0.5 * pitch;
    let m_span = 22.0 * sx;
    let m_m = m_l + m_span;
    let m_r = m_l + 2.0 * m_span;
    let r1_outer = (m_m + half_span - m_l) / 2.0;
    let acy_fixed = if is_narrow { 3.0 } else { 12.5 * sy + r1_outer };

    for k in 0..lanes {
        let off = k as f32 * pitch;
        let x1 = m_l + off;
        let x_mid_r = m_m + half_span - off;
        let r1 = (x_mid_r - x1) / 2.0;
        let acx1 = (x1 + x_mid_r) / 2.0;
        let mut pts1 = vec![[x1, l_y_base], [x1, acy_fixed]];
        pts1.extend(sample_arc(
            acx1,
            acy_fixed,
            r1,
            if is_narrow { 1.4 } else { r1 },
            PI,
            TAU,
            34,
        ));
        pts1.push([x_mid_r, l_y_base]);
        strokes.push(Stroke {
            lane: k as u8,
            pts: pts1,
        });

        let x_mid_l = m_m - half_span + off;
        let x2 = m_r - off;
        let r2 = (x2 - x_mid_l) / 2.0;
        let acx2 = (x_mid_l + x2) / 2.0;
        let a0 = PI + if is_narrow { 0.0 } else { 0.32 };
        let mut pts2 = sample_arc(
            acx2,
            acy_fixed,
            r2,
            if is_narrow { 1.4 } else { r2 },
            a0,
            TAU,
            32,
        );
        pts2.push([x2, l_y_base]);
        strokes.push(Stroke {
            lane: k as u8,
            pts: pts2,
        });
    }

    // u: concentric U-curves + right descending stem
    let u_l = if is_narrow {
        114.0 * sx
    } else {
        (114.0 * sx).round() + 0.5
    };
    let u_r = if is_narrow {
        u_l + 26.5 * sx
    } else {
        (140.0 * sx).round() + 0.5
    };
    let u_top = if is_narrow { 1.7 } else { 12.5 * sy };
    let r_u_outer = (u_r - u_l) / 2.0;
    let u_cy_fixed = if is_narrow { 3.5 } else { l_y_base - r_u_outer };
    for k in 0..lanes {
        let off = k as f32 * pitch;
        let lx = u_l + off;
        let rx = u_r - off;
        let r = (rx - lx) / 2.0;
        let mut pts = vec![[lx, u_top], [lx, u_cy_fixed]];
        pts.extend(sample_arc(
            (lx + rx) / 2.0,
            u_cy_fixed,
            r,
            if is_narrow { 1.7 } else { r },
            PI,
            0.0,
            34,
        ));
        pts.push([rx, u_top]);
        strokes.push(Stroke { lane: k as u8, pts });
    }

    // s: offset S-curve
    let mut s_spine = sample_cubic(
        [164.0 * sx, 16.5 * sy],
        [158.5 * sx, 14.5 * sy],
        [150.0 * sx, 15.5 * sy],
        [150.0 * sx, 20.5 * sy],
        22,
    );
    let c2 = sample_cubic(
        [150.0 * sx, 20.5 * sy],
        [149.5 * sx, 26.0 * sy],
        [164.0 * sx, 26.5 * sy],
        [164.0 * sx, 32.0 * sy],
        22,
    );
    s_spine.extend_from_slice(&c2[1..]);
    let c3 = sample_cubic(
        [164.0 * sx, 32.0 * sy],
        [164.0 * sx, 37.5 * sy],
        [154.5 * sx, 38.5 * sy],
        [148.0 * sx, 36.0 * sy],
        22,
    );
    s_spine.extend_from_slice(&c3[1..]);
    for k in 0..lanes {
        let off = (k as f32 - (lanes as f32 - 1.0) * 0.5) * pitch;
        strokes.push(Stroke {
            lane: k as u8,
            pts: offset_polyline(&s_spine, off),
        });
    }

    strokes
}

fn compute_raster(spec: WordmarkSpec) -> WordmarkRaster {
    let sub_w = match spec.mode {
        WordmarkMode::Braille => spec.cols as usize * 2,
        WordmarkMode::HalfBlock => spec.cols as usize,
    };
    let sub_h = match spec.mode {
        WordmarkMode::Braille => spec.rows as usize * 4,
        WordmarkMode::HalfBlock => spec.rows as usize * 2,
    };
    let total = sub_w * sub_h;
    let mut active = vec![false; total];
    let mut lane = vec![0u8; total];
    let mut progress = vec![0.0f32; total];

    let strokes = build_monoton_strokes(sub_w as f32);
    let max_lane = strokes.iter().map(|s| s.lane).max().unwrap_or(0);
    let tol = if spec.mode == WordmarkMode::HalfBlock {
        0.56
    } else if sub_w >= 150 {
        0.52
    } else {
        0.50
    };

    for y in 0..sub_h {
        let py = y as f32 + 0.5;
        for x in 0..sub_w {
            let px = x as f32 + 0.5;
            let mut best_d = f32::INFINITY;
            let mut best_lane = 0u8;
            for stroke in &strokes {
                let d = dist_to_polyline(px, py, &stroke.pts);
                if d <= tol && d < best_d {
                    best_d = d;
                    best_lane = stroke.lane;
                }
            }
            if best_d <= tol {
                let idx = y * sub_w + x;
                active[idx] = true;
                lane[idx] = best_lane;
                progress[idx] = px / sub_w as f32;
            }
        }
    }

    WordmarkRaster {
        spec,
        sub_w,
        max_lane,
        active,
        lane,
        progress,
    }
}

fn lane_style(lane: u8, has_tip: bool, theme: Theme) -> Style {
    if theme.no_color {
        return if has_tip {
            Style::default()
                .fg(Color::Reset)
                .bg(Color::Reset)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::Reset).bg(Color::Reset)
        };
    }

    if has_tip {
        return Style::default()
            .fg(Color::Cyan)
            .bg(Color::Reset)
            .add_modifier(Modifier::BOLD);
    }

    match lane {
        0 => Style::default().fg(Color::Blue).bg(Color::Reset),
        1 => Style::default().fg(Color::LightBlue).bg(Color::Reset),
        2 => Style::default().fg(Color::Cyan).bg(Color::Reset),
        _ => Style::default()
            .fg(Color::Reset)
            .bg(Color::Reset)
            .add_modifier(Modifier::BOLD),
    }
}

/// Renders the cached `Monoton` wordmark centered horizontally inside `area` at `raw_t` (`0.0..=1.0`).
pub fn render_wordmark(
    raster: &WordmarkRaster,
    area: Rect,
    buf: &mut Buffer,
    raw_t: f32,
    theme: Theme,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }

    let is_static = raw_t >= 1.0;
    let eased = ease_out_cubic(raw_t);
    let rows = raster.spec.rows.min(area.height);
    let cols = raster.spec.cols;
    let offset_x = area.x + area.width.saturating_sub(cols) / 2;
    let clip_start_col = if cols > area.width {
        (cols - area.width) / 2
    } else {
        0
    };
    let visible_cols = cols.min(area.width);

    for r in 0..rows {
        let y = area.y + r;
        for vc in 0..visible_cols {
            let c = clip_start_col + vc;
            let x = offset_x + vc;

            let (ch, style) = match raster.spec.mode {
                WordmarkMode::Braille => {
                    let mut bits = 0u8;
                    let mut has_tip = false;
                    let mut top_lane = 0u8;
                    let lane_span = (1.0 - f32::from(raster.max_lane) * LANE_PHASE_STEP).max(0.25);

                    for (dy, bit_row) in BRAILLE_BITS.iter().enumerate() {
                        let sy = r as usize * 4 + dy;
                        for (dx, &bit) in bit_row.iter().enumerate() {
                            let sx = c as usize * 2 + dx;
                            let idx = sy * raster.sub_w + sx;
                            if !raster.active[idx] {
                                continue;
                            }
                            let lane = raster.lane[idx];
                            let phase = f32::from(lane) * LANE_PHASE_STEP;
                            let t_lane = if is_static {
                                1.0
                            } else {
                                ease_out_cubic(((raw_t - phase) / lane_span).clamp(0.0, 1.0))
                            };
                            let prog = raster.progress[idx];
                            if prog <= t_lane {
                                bits |= bit;
                                if !is_static && t_lane < 1.0 && prog >= t_lane - 0.08 {
                                    has_tip = true;
                                }
                                if lane > top_lane {
                                    top_lane = lane;
                                }
                            }
                        }
                    }

                    if bits == 0 {
                        continue;
                    }
                    let ch = char::from_u32(0x2800 + bits as u32).unwrap_or(' ');
                    (ch, lane_style(top_lane, has_tip, theme))
                }
                WordmarkMode::HalfBlock => {
                    let sy0 = r as usize * 2;
                    let sy1 = sy0 + 1;
                    let idx0 = sy0 * raster.sub_w + c as usize;
                    let idx1 = sy1 * raster.sub_w + c as usize;
                    let top = raster.active[idx0] && (is_static || raster.progress[idx0] <= eased);
                    let bot = raster.active[idx1] && (is_static || raster.progress[idx1] <= eased);
                    let ch = match (top, bot) {
                        (true, true) => '█',
                        (true, false) => '▀',
                        (false, true) => '▄',
                        (false, false) => continue,
                    };
                    let max_prog = (if top { raster.progress[idx0] } else { 0.0 }).max(if bot {
                        raster.progress[idx1]
                    } else {
                        0.0
                    });
                    let has_tip = !is_static && max_prog >= eased - 0.08;
                    (ch, lane_style(1, has_tip, theme))
                }
            };

            if let Some(cell) = buf.cell_mut((x, y)) {
                let mut tmp = [0u8; 4];
                cell.set_symbol(ch.encode_utf8(&mut tmp));
                cell.set_style(style);
            }
        }
    }
}
