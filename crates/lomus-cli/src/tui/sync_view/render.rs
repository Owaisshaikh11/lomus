use super::panels::{cards_section_height, render_bottom_section, render_device_cards};
use super::{
    FleetRefreshState, LanServeStatus, SyncViewFocus, SyncViewWorkflow, format_relative_age,
    sync_mode_consequence, sync_mode_label,
};
use crate::tui::state::{Breakpoint, LibraryData};
use crate::tui::sync_progress::SyncLiveState;
use crate::tui::text::{display_width, sanitize_terminal_text, truncate_end_graphemes};
use crate::tui::theme::{Theme, glyphs};
use chrono::Utc;
use lomus_core::SyncMode;
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Padding, Paragraph};
use std::time::Instant;

/// Borrowed inputs required to render View `2` (`Sync & LAN Serve`).
pub struct SyncViewRenderCtx<'a> {
    pub workflow: &'a SyncViewWorkflow,
    pub data: &'a LibraryData,
    pub sync_in_flight: bool,
    pub sync_progress: Option<&'a SyncLiveState>,
    pub bp: Breakpoint,
    pub now: Instant,
    pub theme: Theme,
}

/// Renders View `2` (`Sync & LAN Serve`): fleet banner, device cards, controls, jump links, and `pending_fs_ops`.
pub fn render_sync_view(frame: &mut Frame<'_>, area: Rect, ctx: &SyncViewRenderCtx<'_>) {
    let SyncViewRenderCtx {
        workflow,
        data,
        sync_in_flight,
        sync_progress,
        bp,
        now,
        theme,
    } = *ctx;

    let outer = Block::default()
        .borders(Borders::ALL)
        .border_type(theme.pane_border(false).0)
        .border_style(theme.pane_border(false).1)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(
            " SYNC & LAN SERVE (View 2) ",
            theme.accent,
        )));

    let inner = outer.inner(area);
    frame.render_widget(outer, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let show_sync_card = sync_in_flight || sync_progress.is_some();
    let max_w = inner.width as usize;
    let compact = bp == Breakpoint::Narrow || inner.height < 22;
    let utc_now = Utc::now();

    let banner_h = banner_line_count(workflow, data) as u16;
    let device_count = workflow.fleet.as_ref().map_or(0, |f| f.devices.len());
    let controls_h: u16 = if compact { 6 } else { 5 };
    let cards_cap = inner
        .height
        .saturating_sub(banner_h.min(3) + controls_h + 6);
    let cards_h = cards_section_height(device_count, bp, compact).min(cards_cap);

    // Precompute live transfer lines so the card fits the full checklist without clipping when space allows.
    let sync_card_inner_w = inner.width.saturating_sub(4) as usize;
    let sync_card_lines = if show_sync_card {
        Some(build_sync_progress_lines(
            sync_progress,
            sync_card_inner_w,
            compact,
            now,
            theme,
        ))
    } else {
        None
    };
    let sync_card_h: u16 = match &sync_card_lines {
        Some(lines) => {
            let desired = (lines.len() as u16).saturating_add(2);
            let min_h = if compact { 5 } else { 7 };
            let max_h = inner
                .height
                .saturating_sub(banner_h.min(3) + cards_h + controls_h + 6)
                .max(min_h);
            desired.clamp(min_h, max_h)
        }
        None => 0,
    };

    let mut constraints = vec![
        Constraint::Length(banner_h.min(3)),
        Constraint::Length(cards_h),
        Constraint::Length(controls_h),
    ];
    if show_sync_card {
        constraints.push(Constraint::Length(sync_card_h));
    }
    constraints.push(Constraint::Min(6));

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(inner);

    render_fleet_banner(frame, chunks[0], ctx, utc_now, max_w);
    render_device_cards(frame, chunks[1], ctx, utc_now);
    render_controls_strip(frame, chunks[2], ctx, compact);

    let bottom_idx = if let Some(lines) = sync_card_lines {
        render_sync_progress_box(frame, chunks[3], lines, theme);
        4
    } else {
        3
    };

    render_bottom_section(frame, chunks[bottom_idx], ctx);
}

fn banner_line_count(workflow: &SyncViewWorkflow, data: &LibraryData) -> usize {
    let mut lines = 1;
    if !data.initialized
        || matches!(
            workflow.refresh_state,
            FleetRefreshState::Loading | FleetRefreshState::Error(_)
        )
    {
        lines += 1;
    }
    lines
}

fn render_fleet_banner(
    frame: &mut Frame<'_>,
    area: Rect,
    ctx: &SyncViewRenderCtx<'_>,
    utc_now: chrono::DateTime<Utc>,
    max_w: usize,
) {
    let SyncViewRenderCtx {
        workflow,
        data,
        theme,
        ..
    } = *ctx;
    let summary = workflow.issue_summary(data);
    let mut lines = Vec::new();

    if workflow.fleet.is_none() && summary.total_issues == 0 {
        let (glyph, text, style) = if !data.initialized {
            (
                glyphs::WARN,
                format!("UNINITIALIZED DEVICE · local seq {}", data.last_pulled_seq),
                theme.status_warning,
            )
        } else {
            match &workflow.refresh_state {
                FleetRefreshState::Loading => (
                    glyphs::SYNCING,
                    format!("CHECKING FLEET STATUS · local seq {}", data.last_pulled_seq),
                    theme.info,
                ),
                FleetRefreshState::Error(_) => (
                    glyphs::ERR,
                    format!(
                        "FLEET STATUS UNAVAILABLE · local seq {}",
                        data.last_pulled_seq
                    ),
                    theme.status_error,
                ),
                FleetRefreshState::Idle => (
                    glyphs::LOCAL_ONLY,
                    format!(
                        "FLEET NOT LOADED · press r to refresh · local seq {}",
                        data.last_pulled_seq
                    ),
                    theme.ink_secondary,
                ),
            }
        };
        lines.push(Line::from(vec![
            Span::styled(format!("{glyph} "), style),
            Span::styled(
                truncate_end_graphemes(&sanitize_terminal_text(&text), max_w.saturating_sub(2)),
                style.add_modifier(Modifier::BOLD),
            ),
        ]));
    } else if summary.total_issues == 0 {
        let last_check = workflow
            .fleet
            .as_ref()
            .map(|f| format_relative_age(f.fetched_at, utc_now))
            .unwrap_or_else(|| "pending".to_string());
        let text = format!(
            "ALL DEVICES IN SYNC · Catalog seq {} · Last check {last_check}",
            summary.catalog_seq
        );
        lines.push(Line::from(vec![
            Span::styled(format!("{} ", glyphs::SYNCED), theme.status_synced),
            Span::styled(
                truncate_end_graphemes(&sanitize_terminal_text(&text), max_w.saturating_sub(2)),
                theme.status_synced.add_modifier(Modifier::BOLD),
            ),
        ]));
    } else {
        let mut parts = vec![format!("{} ISSUES", summary.total_issues)];
        for (name, lag) in summary.lagging_devices.iter().take(2) {
            parts.push(format!("{name} lag +{lag}"));
        }
        if summary.conflicts_count > 0 {
            parts.push(format!("{} Sync Conflicts", summary.conflicts_count));
        }
        if summary.pending_fs_ops_count > 0 {
            let suffix = if summary.pending_fs_ops_count == 1 {
                "op"
            } else {
                "ops"
            };
            parts.push(format!(
                "{} deferred file {suffix}",
                summary.pending_fs_ops_count
            ));
        }
        let text = parts.join(" · ");
        lines.push(Line::from(vec![
            Span::styled(format!("{} ", glyphs::WARN), theme.status_warning),
            Span::styled(
                truncate_end_graphemes(&sanitize_terminal_text(&text), max_w.saturating_sub(2)),
                theme.status_warning.add_modifier(Modifier::BOLD),
            ),
        ]));
    }

    if !data.initialized {
        lines.push(Line::from(vec![
            Span::styled(format!("{} ", glyphs::WARN), theme.status_warning),
            Span::styled(
                "Uninitialized Device (run lomus init or lomus pair)",
                theme.status_warning,
            ),
        ]));
    } else {
        match &workflow.refresh_state {
            FleetRefreshState::Loading => {
                lines.push(Line::from(vec![
                    Span::styled(format!("{} ", glyphs::SYNCING), theme.info),
                    Span::styled("Refreshing fleet state…", theme.info),
                ]));
            }
            FleetRefreshState::Error(err) => {
                let msg = if workflow.fleet.is_some() {
                    "Control plane unreachable (using cached state)".to_string()
                } else {
                    let prefix = if max_w < 50 {
                        "Unreachable: "
                    } else {
                        "Control plane unreachable: "
                    };
                    format!(
                        "{prefix}{}",
                        truncate_end_graphemes(
                            &sanitize_terminal_text(err),
                            max_w.saturating_sub(display_width(prefix) + 2)
                        )
                    )
                };
                lines.push(Line::from(vec![
                    Span::styled(format!("{} ", glyphs::ERR), theme.status_error),
                    Span::styled(msg, theme.status_error),
                ]));
            }
            FleetRefreshState::Idle => {}
        }
    }

    frame.render_widget(Paragraph::new(lines), area);
}

fn render_controls_strip(
    frame: &mut Frame<'_>,
    area: Rect,
    ctx: &SyncViewRenderCtx<'_>,
    compact: bool,
) {
    let SyncViewRenderCtx {
        workflow,
        data,
        sync_in_flight,
        theme,
        ..
    } = *ctx;
    let focused = workflow.focus == SyncViewFocus::Controls;
    let (border_type, border_style) = theme.pane_border(focused);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(
            " CONTROLS ",
            if focused {
                theme.accent
            } else {
                theme.ink_muted
            },
        )));

    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let max_w = inner.width as usize;
    let ultra_compact = max_w < 36;
    let mode_prefix = if max_w < 52 {
        "Mode: "
    } else {
        "Sync Mode (m/←→): "
    };
    let mut mode_spans = vec![Span::styled(mode_prefix, theme.ink_muted)];
    for (idx, mode) in [SyncMode::Auto, SyncMode::LocalOnly, SyncMode::CloudOnly]
        .into_iter()
        .enumerate()
    {
        if idx > 0 {
            mode_spans.push(Span::styled(
                if max_w < 52 { "│" } else { " │ " },
                theme.ink_muted,
            ));
        }
        let active = mode == data.sync_mode;
        let text = if ultra_compact {
            match mode {
                SyncMode::Auto => "Auto",
                SyncMode::LocalOnly => "Local",
                SyncMode::CloudOnly => "Cloud",
            }
        } else {
            sync_mode_label(mode)
        };
        let label = if active {
            if max_w < 44 {
                format!("[{text}]")
            } else {
                format!("{} [{text}]", glyphs::FOCUS)
            }
        } else {
            text.to_string()
        };
        let style = if active {
            theme.focused_row
        } else {
            theme.ink_secondary
        };
        mode_spans.push(Span::styled(label, style));
    }

    let sync_btn = if sync_in_flight {
        Span::styled(format!("{} Syncing…", glyphs::SYNCING), theme.info)
    } else {
        Span::styled("[s] Sync Now", theme.accent_soft)
    };

    let serve_span = match &workflow.serve_status {
        LanServeStatus::Stopped => Span::styled("[L] Serve on LAN (off)", theme.ink_secondary),
        LanServeStatus::Starting => Span::styled(
            format!("{} Starting LAN serve…", glyphs::SYNCING),
            theme.info,
        ),
        LanServeStatus::Stopping => Span::styled(
            format!("{} Stopping LAN serve…", glyphs::SYNCING),
            theme.status_warning,
        ),
        LanServeStatus::Active(meta) => {
            let fp = workflow.serve_status.short_fingerprint().unwrap_or("");
            let text = if compact {
                format!("{} [L] Stop · {}", glyphs::SYNCED, meta.local_addr)
            } else {
                format!(
                    "{} [L] Stop LAN · {} · tls:{fp}",
                    glyphs::SYNCED,
                    meta.local_addr
                )
            };
            Span::styled(
                truncate_end_graphemes(&text, max_w),
                theme.status_synced.add_modifier(Modifier::BOLD),
            )
        }
    };

    let mut lines = vec![Line::from(mode_spans)];
    lines.push(Line::from(Span::styled(
        truncate_end_graphemes(sync_mode_consequence(data.sync_mode), max_w),
        theme.ink_muted,
    )));
    if compact || max_w < 86 {
        lines.push(Line::from(vec![
            sync_btn,
            Span::styled("   [r] Refresh", theme.ink_muted),
        ]));
        lines.push(Line::from(serve_span));
    } else {
        lines.push(Line::from(vec![
            sync_btn,
            Span::styled("    ", theme.ink_muted),
            serve_span,
            Span::styled("    [r] Refresh", theme.ink_muted),
        ]));
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

fn build_sync_progress_lines(
    sync_progress: Option<&SyncLiveState>,
    inner_w: usize,
    compact: bool,
    now: Instant,
    theme: Theme,
) -> Vec<Line<'static>> {
    if let Some(prog) = sync_progress {
        prog.render_status_card_lines(inner_w, compact, now, theme)
    } else {
        vec![Line::from(vec![
            Span::styled(format!("{} ", glyphs::SYNCING), theme.info),
            Span::styled("Sync in progress…", theme.info),
        ])]
    }
}

fn render_sync_progress_box(
    frame: &mut Frame<'_>,
    area: Rect,
    lines: Vec<Line<'static>>,
    theme: Theme,
) {
    let (border_type, border_style) = theme.pane_border(false);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(" LIVE TRANSFER ", theme.info)));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    frame.render_widget(Paragraph::new(lines), inner);
}
