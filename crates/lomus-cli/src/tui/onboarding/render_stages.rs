use super::super::help::centered_rect;
use super::super::state::Breakpoint;
use super::super::sync_progress::SyncLiveState;
use super::super::text::{
    display_width, sanitize_terminal_text, truncate_end_graphemes, truncate_middle_graphemes,
};
use super::super::theme::{Theme, glyphs};
use super::render::render_compact_header;
use super::state::{LibraryRootProbe, OnboardingState, ReadySyncStatus};
use lomus_core::SeedReconcileSummary;
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Padding, Paragraph, Wrap};
use std::time::Instant;

pub(super) fn render_stage_post_init(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &OnboardingState,
    bp: Breakpoint,
    theme: Theme,
) {
    let top_pad: u16 = if area.height >= 26 { 1 } else { 0 };
    let header_area = Rect {
        x: area.x,
        y: area.y + top_pad,
        width: area.width,
        height: area.height.saturating_sub(top_pad),
    };
    let header_h = render_compact_header(
        frame,
        header_area,
        "Catalog initialized · Add another Device",
        theme,
    );
    let body_y = header_area.y + header_h + 1;
    if body_y >= area.y + area.height {
        return;
    }

    let content_w = match bp {
        Breakpoint::Wide => area.width.saturating_sub(6).min(88),
        Breakpoint::Medium => area.width.saturating_sub(4).min(76),
        Breakpoint::Narrow => area.width.saturating_sub(2),
        Breakpoint::TooSmall => return,
    };
    let content_x = area.x + area.width.saturating_sub(content_w) / 2;
    let avail_h = (area.y + area.height).saturating_sub(body_y);

    let init_line = format!(
        "First Device initialized · TLS identity saved to {}",
        state.credential_storage_label
    );
    let mut top_lines = vec![
        Line::from(vec![
            Span::styled(format!("{} ", glyphs::SYNCED), theme.status_synced),
            Span::styled(
                truncate_end_graphemes(&init_line, content_w.saturating_sub(2) as usize),
                theme.ink_primary,
            ),
        ]),
        Line::default(),
    ];

    let choices = [
        (
            "Pair another Device now",
            "Generate a one-time QR code for your Android phone or second laptop",
        ),
        ("Continue to Library & Sync", ""),
    ];
    for (idx, (title, desc)) in choices.iter().enumerate() {
        let selected = state.gate_choice == idx;
        top_lines.push(Line::from(vec![
            Span::styled(
                if selected {
                    format!("{} ", glyphs::FOCUS)
                } else {
                    "  ".to_string()
                },
                if selected {
                    theme.accent
                } else {
                    theme.ink_muted
                },
            ),
            Span::styled(
                (*title).to_string(),
                if selected {
                    theme.accent_soft
                } else {
                    theme.ink_primary
                },
            ),
        ]));
        if !desc.is_empty() && avail_h >= 10 {
            top_lines.push(Line::from(vec![
                Span::raw("  "),
                Span::styled(
                    truncate_end_graphemes(desc, content_w.saturating_sub(2) as usize),
                    theme.ink_muted,
                ),
            ]));
        }
    }

    if state.mint_in_flight {
        top_lines.push(Line::default());
        top_lines.push(Line::from(vec![
            Span::styled(format!("{} ", glyphs::SYNCING), theme.info),
            Span::styled("Minting single-use pairing code…", theme.info),
        ]));
    } else if let Some(err) = &state.inline_error {
        top_lines.push(Line::default());
        top_lines.push(Line::from(vec![
            Span::styled(format!("{} ", glyphs::ERR), theme.status_error),
            Span::styled(
                truncate_end_graphemes(
                    &sanitize_terminal_text(err),
                    content_w.saturating_sub(3) as usize,
                ),
                theme.status_error,
            ),
        ]));
    }

    let top_h = (top_lines.len() as u16).min(avail_h);
    frame.render_widget(
        Paragraph::new(top_lines),
        Rect {
            x: content_x,
            y: body_y,
            width: content_w,
            height: top_h,
        },
    );

    let Some(qr) = &state.qr else {
        return;
    };

    let qr_y = body_y + top_h + 1;
    if qr_y >= area.y + area.height {
        return;
    }
    let qr_h = (area.y + area.height).saturating_sub(qr_y);

    let remaining_secs = (qr.expires_at - state.qr_now).num_seconds();
    let expiry_line = if remaining_secs <= 0 {
        Line::from(vec![
            Span::styled(format!("{} ", glyphs::ERR), theme.status_error),
            Span::styled(
                "Expired · press Enter to mint a new code",
                theme.status_error,
            ),
        ])
    } else {
        let mm = remaining_secs / 60;
        let ss = remaining_secs % 60;
        Line::from(vec![
            Span::styled(format!("{} ", glyphs::SYNCING), theme.info),
            Span::styled(format!("{mm:02}:{ss:02} remaining"), theme.ink_primary),
        ])
    };

    let copy_label = if qr.copied {
        format!("{} Copied URI", glyphs::CHECK_ON)
    } else {
        "[c] Copy URI".to_string()
    };

    let qr_w = qr
        .qr_lines
        .iter()
        .map(|l| display_width(l))
        .max()
        .unwrap_or(0) as u16;

    if bp != Breakpoint::Narrow && content_w >= qr_w + 28 && qr_h >= 6 {
        let [left_qr, right_meta] = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(qr_w + 2), Constraint::Min(24)])
            .areas(Rect {
                x: content_x,
                y: qr_y,
                width: content_w,
                height: qr_h,
            });
        let qr_para_lines: Vec<Line<'_>> = qr
            .qr_lines
            .iter()
            .map(|l| Line::from(Span::styled(l.as_str(), theme.ink_primary)))
            .collect();
        frame.render_widget(Paragraph::new(qr_para_lines), left_qr);

        let meta_w = right_meta.width as usize;
        let meta_lines = vec![
            Line::from(vec![
                Span::styled("Pairing Code  ", theme.ink_muted),
                Span::styled(sanitize_terminal_text(&qr.code), theme.accent_soft),
            ]),
            Line::from(vec![
                Span::styled("Pair URI      ", theme.ink_muted),
                Span::styled(
                    truncate_end_graphemes(&qr.uri, meta_w.saturating_sub(14)),
                    theme.ink_secondary,
                ),
            ]),
            Line::from(vec![
                Span::styled("Expiry        ", theme.ink_muted),
                expiry_line.spans[0].clone(),
                expiry_line.spans[1].clone(),
            ]),
            Line::default(),
            Line::from(vec![
                Span::styled(
                    copy_label,
                    if qr.copied {
                        theme.status_synced
                    } else {
                        theme.info
                    },
                ),
                Span::raw("   "),
                Span::styled("[Enter] Continue to Library & Sync", theme.accent_soft),
            ]),
        ];
        frame.render_widget(Paragraph::new(meta_lines), right_meta);
    } else {
        let mut stacked = vec![
            Line::from(vec![
                Span::styled("Code: ", theme.ink_muted),
                Span::styled(sanitize_terminal_text(&qr.code), theme.accent_soft),
                Span::raw("  "),
                expiry_line.spans[0].clone(),
                expiry_line.spans[1].clone(),
            ]),
            Line::from(Span::styled(
                truncate_end_graphemes(&qr.uri, content_w as usize),
                theme.ink_secondary,
            )),
            Line::from(vec![
                Span::styled(
                    copy_label,
                    if qr.copied {
                        theme.status_synced
                    } else {
                        theme.info
                    },
                ),
                Span::raw("  "),
                Span::styled("[Enter] Continue", theme.accent_soft),
            ]),
        ];
        if qr_h > stacked.len() as u16 + 2 {
            for line in &qr.qr_lines {
                stacked.push(Line::from(Span::styled(
                    truncate_end_graphemes(line, content_w as usize),
                    theme.ink_primary,
                )));
            }
        }
        frame.render_widget(
            Paragraph::new(stacked),
            Rect {
                x: content_x,
                y: qr_y,
                width: content_w,
                height: qr_h,
            },
        );
    }
}

pub(super) fn render_stage_ready(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &OnboardingState,
    sync_status: &ReadySyncStatus,
    sync_progress: Option<&SyncLiveState>,
    bp: Breakpoint,
    theme: Theme,
) {
    let top_pad: u16 = if area.height >= 26 { 1 } else { 0 };
    let header_area = Rect {
        x: area.x,
        y: area.y + top_pad,
        width: area.width,
        height: area.height.saturating_sub(top_pad),
    };
    let header_h = render_compact_header(frame, header_area, "Device ready", theme);
    let body_y = header_area.y + header_h + 1;
    if body_y >= area.y + area.height {
        return;
    }

    let content_w = match bp {
        Breakpoint::Wide | Breakpoint::Medium => area.width.saturating_sub(6).min(78),
        Breakpoint::Narrow => area.width.saturating_sub(2),
        Breakpoint::TooSmall => return,
    };
    let content_x = area.x + area.width.saturating_sub(content_w) / 2;
    let avail_h = (area.y + area.height).saturating_sub(body_y);
    let body_rect = Rect {
        x: content_x,
        y: body_y,
        width: content_w,
        height: avail_h,
    };

    if !matches!(sync_status, ReadySyncStatus::Idle) {
        render_stage_ready_sync_card(
            frame,
            body_rect,
            state,
            sync_status,
            sync_progress,
            bp,
            theme,
        );
        return;
    }

    let max_w = content_w as usize;
    let probe_note = state
        .library_probe
        .as_ref()
        .map(LibraryRootProbe::summary_note)
        .unwrap_or_else(|| "Directory checked".to_string());

    let catalog_label = if state.catalog_seq > 0 {
        format!(
            "remote seq {} · Seed Reconciliation pending",
            state.catalog_seq
        )
    } else {
        "seq 0 · Seed Reconciliation pending".to_string()
    };

    let mut lines = vec![
        Line::from(vec![
            Span::styled(format!("{} ", glyphs::SYNCED), theme.status_synced),
            Span::styled(
                truncate_end_graphemes(
                    &format!("Device ready · {} checked", state.library_root),
                    max_w.saturating_sub(3),
                ),
                theme.ink_primary,
            ),
        ]),
        Line::default(),
        Line::from(vec![
            Span::styled("Device        ", theme.ink_muted),
            Span::styled(
                truncate_end_graphemes(
                    &format!("{} ({})", state.device_name, state.platform.as_str()),
                    max_w.saturating_sub(14),
                ),
                theme.ink_primary,
            ),
        ]),
        Line::from(vec![
            Span::styled("Library Root  ", theme.ink_muted),
            Span::styled(
                truncate_middle_graphemes(&state.library_root, max_w.saturating_sub(14)),
                theme.ink_primary,
            ),
        ]),
        Line::from(vec![
            Span::styled("Detected      ", theme.ink_muted),
            Span::styled(
                truncate_end_graphemes(&probe_note, max_w.saturating_sub(14)),
                theme.ink_secondary,
            ),
        ]),
        Line::from(vec![
            Span::styled("Catalog       ", theme.ink_muted),
            Span::styled(
                truncate_end_graphemes(&catalog_label, max_w.saturating_sub(14)),
                theme.ink_secondary,
            ),
        ]),
        Line::default(),
    ];

    let actions = [
        "[Enter] Run First Sync / Seed Reconciliation",
        "[l] Open Library (View 1)",
    ];
    for (idx, label) in actions.iter().enumerate() {
        let selected = state.ready_choice == idx;
        lines.push(Line::from(vec![
            Span::styled(
                if selected {
                    format!("{} ", glyphs::FOCUS)
                } else {
                    "  ".to_string()
                },
                if selected {
                    theme.accent
                } else {
                    theme.ink_muted
                },
            ),
            Span::styled(
                truncate_end_graphemes(label, max_w.saturating_sub(2)),
                if selected {
                    theme.accent_soft
                } else {
                    theme.ink_primary
                },
            ),
        ]));
    }

    if let Some(note) = &state.inline_error {
        lines.push(Line::default());
        lines.push(Line::from(vec![
            Span::styled(format!("{} ", glyphs::WARN), theme.status_warning),
            Span::styled(
                truncate_end_graphemes(&sanitize_terminal_text(note), max_w.saturating_sub(3)),
                theme.status_warning,
            ),
        ]));
    }

    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), body_rect);
}

fn render_stage_ready_sync_card(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &OnboardingState,
    sync_status: &ReadySyncStatus,
    sync_progress: Option<&SyncLiveState>,
    bp: Breakpoint,
    theme: Theme,
) {
    let title = match sync_status {
        ReadySyncStatus::Syncing => " FIRST-RUN SYNC ",
        ReadySyncStatus::Done(_) => " SYNC COMPLETE ",
        ReadySyncStatus::Error(_) => " SYNC INTERRUPTED ",
        ReadySyncStatus::Idle => " FIRST-RUN SYNC ",
    };
    let (border_type, border_style) = theme.pane_border(true);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Span::styled(title, theme.accent));

    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let max_w = inner.width as usize;
    let compact = bp == Breakpoint::Narrow || inner.height < 14;
    let now = Instant::now();
    let mut lines = if let Some(progress) = sync_progress {
        progress.render_status_card_lines(max_w, compact, now, theme)
    } else {
        vec![Line::from(vec![
            Span::styled(format!("{} ", glyphs::SYNCING), theme.info),
            Span::styled("Synchronizing Catalog & Library Root…", theme.info),
        ])]
    };

    lines.push(Line::default());
    match sync_status {
        ReadySyncStatus::Syncing => {
            lines.push(Line::from(vec![
                Span::styled(format!("{} ", glyphs::FOCUS), theme.accent),
                Span::styled("[b] Run in Background & Open Library", theme.accent_soft),
                Span::styled("   ", theme.ink_muted),
                Span::styled("[q] Cancel & Quit", theme.ink_secondary),
            ]));
        }
        ReadySyncStatus::Done(msg) => {
            let clean_msg = truncate_end_graphemes(&sanitize_terminal_text(msg), max_w);
            if sync_progress.is_none() {
                lines.push(Line::from(Span::styled(clean_msg, theme.status_synced)));
            }
            let probe_summary = state
                .library_probe
                .as_ref()
                .map(LibraryRootProbe::summary_note)
                .unwrap_or_else(|| format!("Catalog seq {}", state.catalog_seq));
            lines.push(Line::from(Span::styled(
                truncate_end_graphemes(
                    &format!("Catalog seq {} · {}", state.catalog_seq, probe_summary),
                    max_w,
                ),
                theme.ink_secondary,
            )));
            lines.push(Line::default());
            lines.push(Line::from(vec![
                Span::styled(format!("{} ", glyphs::FOCUS), theme.accent),
                Span::styled("[Enter] Open Library (View 1)", theme.accent_soft),
            ]));
        }
        ReadySyncStatus::Error(err) => {
            if sync_progress.is_none() {
                lines.push(Line::from(vec![
                    Span::styled(format!("{} ", glyphs::ERR), theme.status_error),
                    Span::styled(
                        truncate_end_graphemes(
                            &sanitize_terminal_text(err),
                            max_w.saturating_sub(3),
                        ),
                        theme.status_error,
                    ),
                ]));
            }
            lines.push(Line::from(Span::styled(
                truncate_end_graphemes(
                    "Any tracks already scanned to local Catalog are preserved.",
                    max_w,
                ),
                theme.ink_muted,
            )));
            lines.push(Line::default());
            lines.push(Line::from(vec![
                Span::styled(format!("{} ", glyphs::FOCUS), theme.accent),
                Span::styled("[Enter] Retry Sync", theme.accent_soft),
                Span::styled("   ", theme.ink_muted),
                Span::styled("[l] Open Library anyway", theme.ink_primary),
            ]));
        }
        ReadySyncStatus::Idle => {}
    }

    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

pub(crate) fn render_seed_reconcile_modal(
    frame: &mut Frame<'_>,
    area: Rect,
    summary: &SeedReconcileSummary,
    confirm_focused: bool,
    theme: Theme,
) {
    let popup_w = area
        .width
        .saturating_sub(4)
        .min(72)
        .max(area.width.saturating_sub(2).min(36));
    let popup_h = area
        .height
        .saturating_sub(4)
        .min(22)
        .max(area.height.saturating_sub(2).min(12));
    let popup = centered_rect(area, popup_w, popup_h);
    frame.render_widget(Clear, popup);

    let (border_type, border_style) = theme.pane_border(true);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Span::styled(
            " Confirm Seed Reconciliation ",
            theme.status_warning,
        ));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let mut lines = vec![
        Line::from(Span::styled(
            format!(
                "Catalog seq {} matches existing Library Root files:",
                summary.catalog_seq
            ),
            theme.ink_primary,
        )),
        Line::default(),
        Line::from(format!(
            "  Matched Tracks (zero download):  {}",
            summary.matched_tracks
        )),
        Line::from(format!(
            "  Playlist Membership alignments:  +{} / -{}",
            summary.membership_additions, summary.membership_removals
        )),
        Line::from(format!(
            "  Canonical Filename alignments:   {}",
            summary.filename_alignments
        )),
        Line::from(format!(
            "  Embedded tag alignments:         {}",
            summary.tag_alignments
        )),
        Line::from(vec![
            Span::styled("  Tombstoned -> .lomus/trash/:     ", theme.status_warning),
            Span::styled(summary.tombstoned_files.to_string(), theme.status_warning),
        ]),
        Line::from(format!(
            "  Unknown files (untouched):       {}",
            summary.unknown_files
        )),
    ];

    for path in summary.tombstoned_paths.iter().take(2) {
        lines.push(Line::from(Span::styled(
            truncate_middle_graphemes(&format!("    trash: {path}"), inner.width as usize),
            theme.ink_muted,
        )));
    }

    let footer_h = 2.min(inner.height);
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(footer_h)])
        .split(inner);
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), chunks[0]);

    let cancel_style = if !confirm_focused {
        theme.focused_row
    } else {
        theme.ink_secondary
    };
    let apply_style = if confirm_focused {
        theme.focused_row
    } else {
        theme.status_warning
    };
    let (apply_label, gap) = if inner.width < 38 {
        (" [Apply] ", " ")
    } else {
        (" [Apply Reconciliation] ", "   ")
    };
    let hint = if inner.width < 46 {
        "Tab/←/→ choose · Enter ok · Esc cancel"
    } else {
        "Tab/Left/Right choose · Enter confirm · Esc cancel"
    };
    let footer = vec![
        Line::from(vec![
            Span::styled(" [Cancel] ", cancel_style),
            Span::raw(gap),
            Span::styled(apply_label, apply_style),
        ]),
        Line::from(Span::styled(
            truncate_end_graphemes(hint, inner.width as usize),
            theme.ink_muted,
        )),
    ];
    frame.render_widget(Paragraph::new(footer), chunks[1]);
}

pub(crate) fn render_cancel_sync_modal(
    frame: &mut Frame<'_>,
    area: Rect,
    active_phase: Option<&str>,
    confirm_focused: bool,
    theme: Theme,
) {
    let popup_w = area
        .width
        .saturating_sub(4)
        .min(62)
        .max(area.width.saturating_sub(2).min(36));
    let popup_h = area
        .height
        .saturating_sub(4)
        .min(11)
        .max(area.height.saturating_sub(2).min(8));
    let popup = centered_rect(area, popup_w, popup_h);
    frame.render_widget(Clear, popup);

    let (border_type, border_style) = theme.pane_border(true);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Span::styled(" Sync in Progress ", theme.status_warning));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let phase_text = active_phase.unwrap_or("Synchronizing Catalog & Library Root");
    let (keep_label, gap) = if inner.width < 38 {
        (" [Keep] ", " ")
    } else {
        (" [Keep Syncing] ", "   ")
    };
    let hint = if inner.width < 46 {
        "Tab/←/→ choose · Enter ok · Esc cancel"
    } else {
        "Tab/Left/Right choose · Enter confirm · Esc cancel"
    };
    let lines = vec![
        Line::from(Span::styled(
            truncate_end_graphemes(&format!("Active phase: {phase_text}"), inner.width as usize),
            theme.ink_primary,
        )),
        Line::from(Span::styled(
            "Cancel cleanly after the current file/transfer and quit?",
            theme.ink_secondary,
        )),
        Line::default(),
        Line::from(vec![
            Span::styled(
                keep_label,
                if !confirm_focused {
                    theme.focused_row
                } else {
                    theme.ink_secondary
                },
            ),
            Span::raw(gap),
            Span::styled(
                " [Cancel & Quit] ",
                if confirm_focused {
                    theme.focused_row
                } else {
                    theme.status_warning
                },
            ),
        ]),
        Line::from(Span::styled(
            truncate_end_graphemes(hint, inner.width as usize),
            theme.ink_muted,
        )),
    ];

    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}
