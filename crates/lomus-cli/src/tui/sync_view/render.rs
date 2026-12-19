use super::{
    DeviceLanStatus, FleetRefreshState, HygieneJumpTarget, LanServeStatus, SyncViewFocus,
    SyncViewWorkflow, format_bytes_short, format_pending_fs_op_path, format_relative_age,
    sync_mode_consequence, sync_mode_label,
};
use crate::tui::state::{Breakpoint, LibraryData};
use crate::tui::sync_progress::SyncLiveState;
use crate::tui::text::{sanitize_terminal_text, truncate_end_graphemes, truncate_middle_graphemes};
use crate::tui::theme::{Theme, glyphs};
use chrono::Utc;
use lomus_core::{DeviceInfo, SyncMode};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Padding, Paragraph, Wrap};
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

    let banner_h = banner_line_count(workflow, data, max_w) as u16;
    let device_count = workflow.fleet.as_ref().map_or(0, |f| f.devices.len());
    let cards_h = cards_section_height(device_count, bp, compact);
    let sync_card_h: u16 = if show_sync_card {
        if compact { 5 } else { 7 }
    } else {
        0
    };
    let controls_h: u16 = if compact { 6 } else { 5 };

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

    render_fleet_banner(frame, chunks[0], workflow, data, utc_now, max_w, theme);
    render_device_cards(frame, chunks[1], workflow, data, bp, utc_now, theme);
    render_controls_strip(
        frame,
        chunks[2],
        workflow,
        data,
        sync_in_flight,
        compact,
        theme,
    );

    let bottom_idx = if show_sync_card {
        render_sync_progress_box(frame, chunks[3], sync_progress, compact, now, theme);
        4
    } else {
        3
    };

    render_bottom_section(frame, chunks[bottom_idx], workflow, data, bp, theme);
}

fn banner_line_count(workflow: &SyncViewWorkflow, data: &LibraryData, _max_w: usize) -> usize {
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

fn cards_section_height(device_count: usize, bp: Breakpoint, compact: bool) -> u16 {
    if device_count == 0 {
        return 4;
    }
    match bp {
        Breakpoint::Wide => 6,
        Breakpoint::Medium => {
            if device_count <= 2 {
                6
            } else {
                10
            }
        }
        Breakpoint::Narrow | Breakpoint::TooSmall => {
            let per_card = if compact { 4 } else { 5 };
            ((device_count as u16) * per_card).min(12)
        }
    }
}

fn render_fleet_banner(
    frame: &mut Frame<'_>,
    area: Rect,
    workflow: &SyncViewWorkflow,
    data: &LibraryData,
    utc_now: chrono::DateTime<Utc>,
    max_w: usize,
    theme: Theme,
) {
    let summary = workflow.issue_summary(data);
    let last_check = workflow
        .fleet
        .as_ref()
        .map(|f| format_relative_age(f.fetched_at, utc_now))
        .unwrap_or_else(|| "pending".to_string());

    let mut lines = Vec::new();
    if summary.total_issues == 0 {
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
            parts.push(format!("{} pending_fs_ops", summary.pending_fs_ops_count));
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
                    format!(
                        "Control plane unreachable: {}",
                        truncate_end_graphemes(
                            &sanitize_terminal_text(err),
                            max_w.saturating_sub(30)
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

fn render_device_cards(
    frame: &mut Frame<'_>,
    area: Rect,
    workflow: &SyncViewWorkflow,
    data: &LibraryData,
    bp: Breakpoint,
    utc_now: chrono::DateTime<Utc>,
    theme: Theme,
) {
    let Some(fleet) = &workflow.fleet else {
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(theme.pane_border(false).0)
            .border_style(theme.pane_border(false).1)
            .title(Line::from(Span::styled(" FLEET DEVICES ", theme.ink_muted)));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let msg = match &workflow.refresh_state {
            FleetRefreshState::Loading => {
                format!("{} Loading Devices from control plane…", glyphs::SYNCING)
            }
            FleetRefreshState::Error(_) => format!(
                "{} No cached fleet snapshot — press r to retry (local seq {})",
                glyphs::ERR,
                data.last_pulled_seq
            ),
            FleetRefreshState::Idle => format!(
                "{} Press r to refresh fleet Devices · local seq {}",
                glyphs::LOCAL_ONLY,
                data.last_pulled_seq
            ),
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(msg, theme.ink_secondary)))
                .wrap(Wrap { trim: false }),
            inner,
        );
        return;
    };

    if fleet.devices.is_empty() {
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(theme.pane_border(false).0)
            .border_style(theme.pane_border(false).1)
            .title(Line::from(Span::styled(" FLEET DEVICES ", theme.ink_muted)));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "No registered Devices returned by control plane.",
                theme.ink_muted,
            ))),
            inner,
        );
        return;
    }

    let catalog_seq = workflow.catalog_seq(data);
    let cards: Vec<&DeviceInfo> = fleet.devices.iter().collect();

    let card_ctx = DeviceCardCtx {
        catalog_seq,
        workflow,
        data,
        utc_now,
        theme,
    };

    if bp == Breakpoint::Wide || (bp == Breakpoint::Medium && cards.len() <= 2) {
        let constraints: Vec<Constraint> = cards
            .iter()
            .map(|_| Constraint::Ratio(1, cards.len().max(1) as u32))
            .collect();
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints(constraints)
            .split(area);
        for (idx, dev) in cards.iter().enumerate() {
            render_single_device_card(frame, cols[idx], dev, &card_ctx);
        }
    } else if bp == Breakpoint::Medium {
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
            .split(area);
        let top = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
            .split(rows[0]);
        render_single_device_card(frame, top[0], cards[0], &card_ctx);
        render_single_device_card(frame, top[1], cards[1], &card_ctx);
        if let Some(third) = cards.get(2) {
            render_single_device_card(frame, rows[1], third, &card_ctx);
        }
    } else {
        let visible = cards.len().min(3);
        let constraints: Vec<Constraint> = (0..visible)
            .map(|_| Constraint::Ratio(1, visible.max(1) as u32))
            .collect();
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints(constraints)
            .split(area);
        for (idx, dev) in cards.iter().take(visible).enumerate() {
            render_single_device_card(frame, rows[idx], dev, &card_ctx);
        }
    }
}

struct DeviceCardCtx<'a> {
    catalog_seq: i64,
    workflow: &'a SyncViewWorkflow,
    data: &'a LibraryData,
    utc_now: chrono::DateTime<Utc>,
    theme: Theme,
}

fn render_single_device_card(
    frame: &mut Frame<'_>,
    area: Rect,
    dev: &DeviceInfo,
    ctx: &DeviceCardCtx<'_>,
) {
    let DeviceCardCtx {
        catalog_seq,
        workflow,
        data,
        utc_now,
        theme,
    } = *ctx;
    let is_self = Some(dev.device_id) == data.device_id;
    let marker = if is_self { " (this device)" } else { "" };
    let max_title = (area.width as usize).saturating_sub(4);
    let title = format!(
        " {} ({}){} ",
        sanitize_terminal_text(&dev.name),
        sanitize_terminal_text(&dev.platform),
        marker
    );
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(theme.pane_border(false).0)
        .border_style(if is_self {
            theme.accent_soft
        } else {
            theme.pane_border(false).1
        })
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(
            truncate_end_graphemes(&title, max_title),
            if is_self {
                theme.accent
            } else {
                theme.ink_primary
            },
        )));

    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let max_w = inner.width as usize;
    let last_sync = dev
        .last_sync_at
        .map(|ts| format_relative_age(ts, utc_now))
        .unwrap_or_else(|| "never".to_string());
    let lag = catalog_seq.saturating_sub(dev.last_pulled_seq);

    let seq_line = if lag == 0 {
        Line::from(vec![
            Span::styled(format!("{} ", glyphs::SYNCED), theme.status_synced),
            Span::styled(
                format!("seq {} · in sync", dev.last_pulled_seq),
                theme.status_synced,
            ),
        ])
    } else {
        Line::from(vec![
            Span::styled(format!("{} ", glyphs::WARN), theme.status_warning),
            Span::styled(
                format!("seq {} · lag +{lag}", dev.last_pulled_seq),
                theme.status_warning,
            ),
        ])
    };

    let blob_line = if dev.pending_blob_deliveries == 0 {
        Line::from(vec![
            Span::styled(format!("{} ", glyphs::SYNCED), theme.status_synced),
            Span::styled("Zero pending blobs", theme.ink_secondary),
        ])
    } else {
        let bytes = if dev.pending_blob_bytes > 0 {
            format!(" · {}", format_bytes_short(dev.pending_blob_bytes))
        } else {
            String::new()
        };
        Line::from(vec![
            Span::styled(format!("{} ", glyphs::SYNCING), theme.info),
            Span::styled(
                format!("{} pending blobs{bytes}", dev.pending_blob_deliveries),
                theme.info,
            ),
        ])
    };

    let lan_line = match workflow.device_lan_status(dev, data.device_id) {
        DeviceLanStatus::Serving(addr) => Line::from(vec![
            Span::styled(format!("{} ", glyphs::SYNCED), theme.status_synced),
            Span::styled(
                truncate_end_graphemes(&format!("Serving {addr}"), max_w.saturating_sub(2)),
                theme.status_synced,
            ),
        ]),
        DeviceLanStatus::Mdns => Line::from(vec![
            Span::styled(format!("{} ", glyphs::SYNCED), theme.status_synced),
            Span::styled("LAN mDNS", theme.status_synced),
        ]),
        DeviceLanStatus::Tailscale => Line::from(vec![
            Span::styled(format!("{} ", glyphs::SYNCED), theme.info),
            Span::styled("LAN Tailscale", theme.info),
        ]),
        DeviceLanStatus::Static => Line::from(vec![
            Span::styled(format!("{} ", glyphs::SYNCED), theme.info),
            Span::styled("LAN Direct", theme.info),
        ]),
        DeviceLanStatus::OfflineR2Ready => Line::from(vec![
            Span::styled(format!("{} ", glyphs::LOCAL_ONLY), theme.ink_muted),
            Span::styled("Offline / R2 ready", theme.ink_muted),
        ]),
    };

    let mut lines = vec![
        Line::from(vec![
            Span::styled("Last sync: ", theme.ink_muted),
            Span::styled(last_sync, theme.ink_primary),
        ]),
        seq_line,
        blob_line,
        lan_line,
    ];
    lines.truncate(inner.height as usize);
    frame.render_widget(Paragraph::new(lines), inner);
}

fn render_controls_strip(
    frame: &mut Frame<'_>,
    area: Rect,
    workflow: &SyncViewWorkflow,
    data: &LibraryData,
    sync_in_flight: bool,
    compact: bool,
    theme: Theme,
) {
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
    let mut mode_spans = vec![Span::styled("Sync Mode (m/←→): ", theme.ink_muted)];
    for (idx, mode) in [SyncMode::Auto, SyncMode::LocalOnly, SyncMode::CloudOnly]
        .into_iter()
        .enumerate()
    {
        if idx > 0 {
            mode_spans.push(Span::styled(" │ ", theme.ink_muted));
        }
        let active = mode == data.sync_mode;
        let label = if active {
            format!("{} [{}]", glyphs::FOCUS, sync_mode_label(mode))
        } else {
            sync_mode_label(mode).to_string()
        };
        let style = if active {
            theme
                .accent
                .add_modifier(Modifier::BOLD | Modifier::REVERSED)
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
        LanServeStatus::Active { local_addr, .. } => {
            let fp = workflow.serve_status.short_fingerprint().unwrap_or("");
            Span::styled(
                format!("{} [L] Stop LAN · {local_addr} · tls:{fp}", glyphs::SYNCED),
                theme.status_synced.add_modifier(Modifier::BOLD),
            )
        }
    };

    let mut lines = vec![Line::from(mode_spans)];
    lines.push(Line::from(Span::styled(
        truncate_end_graphemes(sync_mode_consequence(data.sync_mode), max_w),
        theme.ink_muted,
    )));
    if compact {
        lines.push(Line::from(sync_btn));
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

fn render_sync_progress_box(
    frame: &mut Frame<'_>,
    area: Rect,
    sync_progress: Option<&SyncLiveState>,
    compact: bool,
    now: Instant,
    theme: Theme,
) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(theme.pane_border(false).0)
        .border_style(theme.info)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(" LIVE TRANSFER ", theme.info)));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let lines = if let Some(prog) = sync_progress {
        prog.render_status_card_lines(inner.width as usize, compact, now, theme)
    } else {
        vec![Line::from(vec![
            Span::styled(format!("{} ", glyphs::SYNCING), theme.info),
            Span::styled("Sync in progress…", theme.info),
        ])]
    };
    frame.render_widget(Paragraph::new(lines), inner);
}

fn render_bottom_section(
    frame: &mut Frame<'_>,
    area: Rect,
    workflow: &SyncViewWorkflow,
    data: &LibraryData,
    bp: Breakpoint,
    theme: Theme,
) {
    if bp == Breakpoint::Wide {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(46), Constraint::Percentage(54)])
            .split(area);
        render_jump_links(frame, cols[0], workflow, data, theme);
        render_pending_fs_ops(frame, cols[1], workflow, data, theme);
    } else {
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(6), Constraint::Min(4)])
            .split(area);
        render_jump_links(frame, rows[0], workflow, data, theme);
        render_pending_fs_ops(frame, rows[1], workflow, data, theme);
    }
}

fn render_jump_links(
    frame: &mut Frame<'_>,
    area: Rect,
    workflow: &SyncViewWorkflow,
    data: &LibraryData,
    theme: Theme,
) {
    let focused = workflow.focus == SyncViewFocus::JumpLinks;
    let (border_type, border_style) = theme.pane_border(focused);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(
            " HYGIENE JUMP LINKS (Enter → View 3) ",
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

    let mut lines = Vec::with_capacity(HygieneJumpTarget::ALL.len());
    for (idx, target) in HygieneJumpTarget::ALL.into_iter().enumerate() {
        let selected = focused && workflow.selected_jump == idx;
        let count = target.count(&data.hygiene_summary);
        let prefix = if selected {
            format!("{} ", glyphs::FOCUS)
        } else {
            "  ".to_string()
        };
        let style = if selected {
            theme
                .accent
                .add_modifier(Modifier::BOLD | Modifier::REVERSED)
        } else if count > 0 {
            theme.status_warning
        } else {
            theme.ink_secondary
        };
        lines.push(Line::from(vec![
            Span::styled(
                prefix,
                if selected {
                    theme.accent
                } else {
                    theme.ink_muted
                },
            ),
            Span::styled(format!("{} ({count})", target.label()), style),
        ]));
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

fn render_pending_fs_ops(
    frame: &mut Frame<'_>,
    area: Rect,
    workflow: &SyncViewWorkflow,
    data: &LibraryData,
    theme: Theme,
) {
    let focused = workflow.focus == SyncViewFocus::PendingFsOps;
    let (border_type, border_style) = theme.pane_border(focused);
    let count = data.pending_fs_ops_count.max(data.pending_fs_ops.len());
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(
            format!(" PENDING FS OPS ({count}) "),
            if focused {
                theme.accent
            } else if count > 0 {
                theme.status_warning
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
    if count == 0 {
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(vec![
                    Span::styled(format!("{} ", glyphs::SYNCED), theme.status_synced),
                    Span::styled("No player-locked file deferrals.", theme.ink_secondary),
                ]),
                Line::from(Span::styled(
                    format!(
                        "Outbox: {} · Server: {}",
                        data.pending_outbox_count,
                        truncate_end_graphemes(
                            &sanitize_terminal_text(data.server_url.as_deref().unwrap_or("—")),
                            max_w.saturating_sub(20),
                        )
                    ),
                    theme.ink_muted,
                )),
            ]),
            inner,
        );
        return;
    }

    let caret = if workflow.fs_ops_expanded {
        "▾"
    } else {
        "▸"
    };
    let mut lines = vec![Line::from(vec![
        Span::styled(format!("{caret} "), theme.status_warning),
        Span::styled(
            format!(
                "{count} deferred file op(s) — Enter to {}",
                if workflow.fs_ops_expanded {
                    "collapse"
                } else {
                    "expand"
                }
            ),
            if focused {
                theme
                    .accent
                    .add_modifier(Modifier::BOLD | Modifier::REVERSED)
            } else {
                theme.status_warning
            },
        ),
    ])];

    if workflow.fs_ops_expanded {
        for op in &data.pending_fs_ops {
            let path = sanitize_terminal_text(&format_pending_fs_op_path(op));
            let err = op
                .last_error
                .as_deref()
                .map(sanitize_terminal_text)
                .unwrap_or_else(|| "locked by external player".to_string());
            let head = format!(
                "{:?} · {} (attempts:{})",
                op.op_kind,
                truncate_middle_graphemes(&path, max_w.saturating_sub(24).max(16)),
                op.attempts,
            );
            lines.push(Line::from(Span::styled(
                truncate_end_graphemes(&head, max_w),
                theme.ink_primary,
            )));
            lines.push(Line::from(Span::styled(
                truncate_end_graphemes(&format!("  ↳ {err}"), max_w),
                theme.ink_muted,
            )));
        }
        lines.push(Line::from(Span::styled(
            "Automatically retried on next sync.",
            theme.ink_muted,
        )));
    } else {
        lines.push(Line::from(Span::styled(
            "Files locked by an external player; retried automatically on next sync.",
            theme.ink_muted,
        )));
    }

    lines.truncate(inner.height as usize);
    frame.render_widget(Paragraph::new(lines), inner);
}
