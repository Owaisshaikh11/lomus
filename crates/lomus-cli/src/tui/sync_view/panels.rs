use super::render::SyncViewRenderCtx;
use super::{
    DeviceLanStatus, FleetRefreshState, HygieneJumpTarget, SyncViewFocus, SyncViewWorkflow,
    format_bytes_short, format_pending_fs_op_path_truncated, format_relative_age,
};
use crate::tui::state::{Breakpoint, LibraryData};
use crate::tui::text::{display_width, sanitize_terminal_text, truncate_end_graphemes};
use crate::tui::theme::{DevicePlatform, Theme, glyphs};
use chrono::Utc;
use lomus_core::DeviceInfo;
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Padding, Paragraph, Wrap};

pub(super) fn cards_section_height(device_count: usize, bp: Breakpoint, compact: bool) -> u16 {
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
            let overflow_row = u16::from(device_count > 3);
            ((device_count as u16).min(3) * per_card).min(12) + overflow_row
        }
    }
}

pub(super) fn render_device_cards(
    frame: &mut Frame<'_>,
    area: Rect,
    ctx: &SyncViewRenderCtx<'_>,
    utc_now: chrono::DateTime<Utc>,
) {
    let SyncViewRenderCtx {
        workflow,
        data,
        bp,
        theme,
        ..
    } = *ctx;

    let Some(fleet) = &workflow.fleet else {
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
        render_empty_devices_block(frame, area, msg, theme.ink_secondary, theme);
        return;
    };

    if fleet.devices.is_empty() {
        render_empty_devices_block(
            frame,
            area,
            "No registered Devices returned by control plane.".to_string(),
            theme.ink_muted,
            theme,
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
        if cards.len() == 3 {
            render_single_device_card(frame, rows[1], cards[2], &card_ctx);
        } else {
            let bottom = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
                .split(rows[1]);
            render_single_device_card(frame, bottom[0], cards[2], &card_ctx);
            if cards.len() == 4 {
                render_single_device_card(frame, bottom[1], cards[3], &card_ctx);
            } else {
                let hidden = cards.len() - 3;
                render_overflow_devices_card(frame, bottom[1], hidden, theme);
            }
        }
    } else {
        let visible = cards.len().min(3);
        let hidden = cards.len().saturating_sub(visible);
        let mut constraints: Vec<Constraint> = (0..visible)
            .map(|_| Constraint::Ratio(1, visible.max(1) as u32))
            .collect();
        let card_area = if hidden > 0 && area.height > 2 {
            let split = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Min(1), Constraint::Length(1)])
                .split(area);
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    format!("… +{hidden} more registered Device(s)"),
                    theme.ink_muted,
                ))),
                split[1],
            );
            split[0]
        } else {
            area
        };
        if constraints.is_empty() {
            constraints.push(Constraint::Min(1));
        }
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints(constraints)
            .split(card_area);
        for (idx, dev) in cards.iter().take(visible).enumerate() {
            render_single_device_card(frame, rows[idx], dev, &card_ctx);
        }
    }
}

fn render_empty_devices_block(
    frame: &mut Frame<'_>,
    area: Rect,
    msg: String,
    style: Style,
    theme: Theme,
) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(theme.pane_border(false).0)
        .border_style(theme.pane_border(false).1)
        .title(Line::from(Span::styled(" FLEET DEVICES ", theme.ink_muted)));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(msg, style))).wrap(Wrap { trim: false }),
        inner,
    );
}

fn render_overflow_devices_card(frame: &mut Frame<'_>, area: Rect, hidden: usize, theme: Theme) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(theme.pane_border(false).0)
        .border_style(theme.pane_border(false).1)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(
            format!(" +{hidden} MORE "),
            theme.ink_muted,
        )));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            format!("+{hidden} more registered Device(s)"),
            theme.ink_secondary,
        )))
        .wrap(Wrap { trim: false }),
        inner,
    );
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
    let platform_icon = DevicePlatform::resolve(&dev.platform, is_self).icon(theme.nerd_fonts);
    let max_title = (area.width as usize).saturating_sub(4);
    let plain_title = format!(
        " {} ({}){} ",
        sanitize_terminal_text(&dev.name),
        sanitize_terminal_text(&dev.platform),
        marker
    );
    let with_icon = format!(
        " {platform_icon} {} ({}){} ",
        sanitize_terminal_text(&dev.name),
        sanitize_terminal_text(&dev.platform),
        marker
    );
    let title = if display_width(&with_icon) <= max_title {
        with_icon
    } else {
        plain_title
    };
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
                truncate_end_graphemes(
                    &format!("seq {} · in sync", dev.last_pulled_seq),
                    max_w.saturating_sub(2),
                ),
                theme.status_synced,
            ),
        ])
    } else {
        Line::from(vec![
            Span::styled(format!("{} ", glyphs::WARN), theme.status_warning),
            Span::styled(
                truncate_end_graphemes(
                    &format!("seq {} · lag +{lag}", dev.last_pulled_seq),
                    max_w.saturating_sub(2),
                ),
                theme.status_warning,
            ),
        ])
    };

    let blob_line = if dev.pending_blob_deliveries == 0 {
        Line::from(vec![
            Span::styled(format!("{} ", glyphs::SYNCED), theme.status_synced),
            Span::styled(
                truncate_end_graphemes("Zero pending blobs", max_w.saturating_sub(2)),
                theme.ink_secondary,
            ),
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
                truncate_end_graphemes(
                    &format!("{} pending blobs{bytes}", dev.pending_blob_deliveries),
                    max_w.saturating_sub(2),
                ),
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

pub(super) fn render_bottom_section(
    frame: &mut Frame<'_>,
    area: Rect,
    ctx: &SyncViewRenderCtx<'_>,
) {
    let SyncViewRenderCtx {
        workflow,
        data,
        bp,
        theme,
        ..
    } = *ctx;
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
            theme.focused_row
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
    let op_word = if count == 1 { "op" } else { "ops" };
    let header_text = format!(
        "{count} deferred file {op_word} — Enter to {}",
        if workflow.fs_ops_expanded {
            "collapse"
        } else {
            "expand"
        }
    );
    let mut lines = vec![Line::from(vec![
        Span::styled(format!("{caret} "), theme.status_warning),
        Span::styled(
            truncate_end_graphemes(&header_text, max_w.saturating_sub(2)),
            if focused {
                theme.focused_row
            } else {
                theme.status_warning
            },
        ),
    ])];

    let max_h = inner.height as usize;
    if workflow.fs_ops_expanded {
        // Reserve row 0 for header and the last row for the automatic retry notice when height >= 2.
        let body_rows = max_h.saturating_sub(if max_h >= 2 { 2 } else { 1 });
        let ops = &data.pending_fs_ops;
        let start = workflow.fs_ops_scroll.min(ops.len().saturating_sub(1));
        let mut used = 0usize;
        let mut shown = 0usize;

        for op in ops.iter().skip(start) {
            let need = if body_rows - used >= 2 { 2 } else { 1 };
            if used + need > body_rows {
                break;
            }
            let prefix = format!("{:?} · ", op.op_kind);
            let suffix = format!(" (attempts:{})", op.attempts);
            let budget = max_w
                .saturating_sub(display_width(&prefix) + display_width(&suffix))
                .max(1);
            let path = sanitize_terminal_text(&format_pending_fs_op_path_truncated(op, budget));
            let head = format!("{prefix}{path}{suffix}");
            lines.push(Line::from(Span::styled(head, theme.ink_primary)));
            used += 1;
            if need == 2 {
                let err = op
                    .last_error
                    .as_deref()
                    .map(sanitize_terminal_text)
                    .unwrap_or_else(|| "locked by external player".to_string());
                lines.push(Line::from(Span::styled(
                    truncate_end_graphemes(&format!("  ↳ {err}"), max_w),
                    theme.ink_muted,
                )));
                used += 1;
            }
            shown += 1;
        }

        if max_h >= 2 {
            let remaining = ops.len().saturating_sub(start + shown);
            let footer = if remaining > 0 || start > 0 {
                format!("Auto-retried on next sync · +{remaining} more (j/k scroll)")
            } else {
                "Automatically retried on next sync.".to_string()
            };
            lines.push(Line::from(Span::styled(
                truncate_end_graphemes(&footer, max_w),
                theme.ink_muted,
            )));
        }
    } else {
        lines.push(Line::from(Span::styled(
            truncate_end_graphemes(
                "Files locked by an external player; retried automatically on next sync.",
                max_w,
            ),
            theme.ink_muted,
        )));
    }

    lines.truncate(max_h);
    frame.render_widget(Paragraph::new(lines), inner);
}
