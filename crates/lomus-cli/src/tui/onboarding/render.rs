use super::super::shell::render_too_small_guard;
use super::super::state::{Breakpoint, InputMode, ModalKind, OnboardingFormField};
use super::super::sync_coordinator::SyncCoordinator;
use super::super::text::{
    display_width, sanitize_terminal_text, truncate_end_graphemes, truncate_middle_graphemes,
};
use super::super::theme::{Theme, glyphs};
use super::super::wordmark::{cached_raster, render_wordmark};
use super::OnboardingWorkflow;
use super::render_stages::{
    render_cancel_sync_modal, render_seed_reconcile_modal, render_stage_post_init,
    render_stage_ready,
};
use super::state::{
    OnboardingMode, OnboardingPlatform, OnboardingStage, OnboardingState, ReadySyncStatus,
};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};

/// Renders the entire Onboarding flow (Stages 1–4 + modals + 1-row footer).
pub fn render_onboarding(
    frame: &mut Frame<'_>,
    workflow: &OnboardingWorkflow,
    sync: &SyncCoordinator,
    mode: &InputMode,
    theme: Theme,
) {
    let area = frame.area();
    if area.width == 0 || area.height == 0 {
        return;
    }

    let bp = Breakpoint::from_size(area.width, area.height);
    if bp == Breakpoint::TooSmall {
        render_too_small_guard(frame, area, theme);
        return;
    }

    let [body_area, footer_area] = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(3), Constraint::Length(1)])
        .areas(area);

    let state = &workflow.state;
    let sync_status = workflow.effective_sync_status(sync);
    let sync_progress = sync.progress();

    match state.stage {
        OnboardingStage::Welcome => render_stage_welcome(frame, body_area, state, bp, theme),
        OnboardingStage::Form => render_stage_form(frame, body_area, state, mode, bp, theme),
        OnboardingStage::PostInitGate => render_stage_post_init(frame, body_area, state, bp, theme),
        OnboardingStage::DeviceReady => render_stage_ready(
            frame,
            body_area,
            state,
            &sync_status,
            sync_progress,
            bp,
            theme,
        ),
    }

    render_onboarding_footer(frame, footer_area, state, &sync_status, mode, bp, theme);

    match mode {
        InputMode::ModalOverlay(ModalKind::ConfirmSeedReconcile {
            summary,
            confirm_focused,
        }) => {
            render_seed_reconcile_modal(frame, area, summary, *confirm_focused, theme);
        }
        InputMode::ModalOverlay(ModalKind::ConfirmCancelSync { confirm_focused }) => {
            render_cancel_sync_modal(
                frame,
                area,
                sync_progress.and_then(|p| p.active_phase.map(|ph| ph.label())),
                *confirm_focused,
                theme,
            );
        }
        _ => {}
    }
}

fn render_stage_welcome(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &OnboardingState,
    bp: Breakpoint,
    theme: Theme,
) {
    let Some(raster) = cached_raster(bp) else {
        return;
    };
    let wm_h = raster.spec.rows;
    let show_desc = area.height >= wm_h + 10;
    let gap_after_tag: u16 = if area.height >= wm_h + 13 {
        3
    } else if area.height >= wm_h + 10 {
        2
    } else {
        1
    };
    let choice_h: u16 = if show_desc { 5 } else { 2 };
    let total_h = wm_h + 1 + 1 + gap_after_tag + choice_h;
    let top_y = area.y + area.height.saturating_sub(total_h) / 2;

    let wm_area = Rect {
        x: area.x,
        y: top_y,
        width: area.width,
        height: wm_h.min(area.height),
    };
    render_wordmark(
        raster,
        wm_area,
        frame.buffer_mut(),
        state.wordmark_progress(),
        theme,
    );

    let tag_y = wm_area.y + wm_area.height + 1;
    if tag_y < area.y + area.height {
        let tagline = truncate_end_graphemes(
            "Your music, bit-exact across every device.",
            area.width.saturating_sub(2) as usize,
        );
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(tagline, theme.ink_secondary)))
                .alignment(Alignment::Center),
            Rect {
                x: area.x,
                y: tag_y,
                width: area.width,
                height: 1,
            },
        );
    }

    let choices_y = tag_y + 1 + gap_after_tag;
    if choices_y >= area.y + area.height {
        return;
    }

    let col_w = area.width.saturating_sub(4).min(56);
    let col_x = area.x + area.width.saturating_sub(col_w) / 2;
    let choices = [
        (
            "1. Initialize first Device",
            "Set up a new Catalog on your self-hosted server",
        ),
        (
            "2. Pair with an existing Device",
            "Scan or enter a one-time pairing code",
        ),
    ];

    let mut lines = Vec::new();
    for (idx, (title, desc)) in choices.iter().enumerate() {
        if idx > 0 && show_desc {
            lines.push(Line::default());
        }
        let selected = state.welcome_choice == idx;
        let prefix = if selected {
            format!("{} ", glyphs::FOCUS)
        } else {
            "   ".to_string()
        };
        let label = if selected {
            format!(
                " {} ",
                truncate_end_graphemes(title, col_w.saturating_sub(4) as usize)
            )
        } else {
            truncate_end_graphemes(title, col_w.saturating_sub(3) as usize)
        };
        let title_style = if selected {
            theme.focused_row
        } else {
            theme.ink_primary.add_modifier(Modifier::BOLD)
        };
        let prefix_style = if selected {
            theme.accent
        } else {
            theme.ink_muted
        };
        lines.push(Line::from(vec![
            Span::styled(prefix, prefix_style),
            Span::styled(label, title_style),
        ]));
        if show_desc {
            let desc_style = if selected {
                theme.ink_secondary
            } else {
                theme.ink_muted
            };
            lines.push(Line::from(vec![
                Span::raw("   "),
                Span::styled(
                    truncate_end_graphemes(desc, col_w.saturating_sub(3) as usize),
                    desc_style,
                ),
            ]));
        }
    }

    let avail_h = (area.y + area.height).saturating_sub(choices_y);
    frame.render_widget(
        Paragraph::new(lines),
        Rect {
            x: col_x,
            y: choices_y,
            width: col_w,
            height: avail_h,
        },
    );
}

pub(super) fn render_compact_header(
    frame: &mut Frame<'_>,
    area: Rect,
    subtitle: &str,
    theme: Theme,
) -> u16 {
    if area.height == 0 {
        return 0;
    }
    let mut lines = vec![Line::from(Span::styled("L O M U S", theme.accent))];
    if area.height >= 2 {
        let rule_w = area.width.saturating_sub(4).min(23) as usize;
        lines.push(Line::from(Span::styled(
            "─".repeat(rule_w),
            theme.border_quiet,
        )));
    }
    if area.height >= 3 {
        let sub = truncate_end_graphemes(subtitle, area.width.saturating_sub(4) as usize);
        lines.push(Line::from(Span::styled(sub, theme.ink_muted)));
    }
    let used = lines.len() as u16;
    frame.render_widget(
        Paragraph::new(lines).alignment(Alignment::Center),
        Rect {
            x: area.x,
            y: area.y,
            width: area.width,
            height: used,
        },
    );
    used
}

fn render_stage_form(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &OnboardingState,
    mode: &InputMode,
    bp: Breakpoint,
    theme: Theme,
) {
    let subtitle = match state.mode {
        OnboardingMode::Pair => "Pair with an existing Device",
        OnboardingMode::Init => "Initialize first Device",
    };
    let top_pad: u16 = if area.height >= 26 { 1 } else { 0 };
    let header_area = Rect {
        x: area.x,
        y: area.y + top_pad,
        width: area.width,
        height: area.height.saturating_sub(top_pad),
    };
    let header_h = render_compact_header(frame, header_area, subtitle, theme);
    let form_w = match bp {
        Breakpoint::Wide | Breakpoint::Medium => area.width.saturating_sub(6).min(74),
        Breakpoint::Narrow => area.width.saturating_sub(2),
        Breakpoint::TooSmall => return,
    };

    let show_top_hint = area.height >= 21;
    let top_hint_used: u16 = if show_top_hint {
        let hint_y = header_area.y + header_h + 1;
        if hint_y < area.y + area.height {
            let hint_budget = form_w.saturating_sub(2) as usize;
            let hint = truncate_end_graphemes(stage2_field_hint(state), hint_budget);
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled("ℹ ", theme.info),
                    Span::styled(hint, theme.ink_secondary),
                ]))
                .alignment(Alignment::Center),
                Rect {
                    x: area.x,
                    y: hint_y,
                    width: area.width,
                    height: 1,
                },
            );
            2
        } else {
            0
        }
    } else {
        0
    };

    let after_header_gap: u16 = if area.height >= 22 { 1 } else { 0 };
    let form_y = header_area.y + header_h + top_hint_used + after_header_gap;
    if form_y >= area.y + area.height {
        return;
    }

    let form_x = area.x + area.width.saturating_sub(form_w) / 2;
    let label_w: usize = if form_w >= 54 { 21 } else { 15 };
    let val_w = (form_w as usize).saturating_sub(label_w + 1);
    let draw_all_hairlines = area.height >= 23;
    let sparse_fields = area.height >= 28;

    let active_edit = match mode {
        InputMode::OnboardingEdit(edit) => Some(edit),
        _ => None,
    };

    let mut lines: Vec<Line<'static>> = Vec::new();
    let fields = [
        OnboardingFormField::ServerUrl,
        OnboardingFormField::SecretOrCode,
        OnboardingFormField::DeviceName,
        OnboardingFormField::Platform,
        OnboardingFormField::LibraryRoot,
    ];

    for (field_idx, &field) in fields.iter().enumerate() {
        if sparse_fields && field_idx > 0 {
            lines.push(Line::default());
        }
        let is_focused = state.focused_field == field;
        let is_editing = active_edit.is_some_and(|e| e.field == field);
        let label = match field {
            OnboardingFormField::ServerUrl => "Server URL",
            OnboardingFormField::SecretOrCode => match state.mode {
                OnboardingMode::Pair => "Pairing Code",
                OnboardingMode::Init => "Bootstrap Secret",
            },
            OnboardingFormField::DeviceName => "Device Name",
            OnboardingFormField::Platform => "Platform",
            OnboardingFormField::LibraryRoot => "Library Root",
            _ => "",
        };

        let marker = if is_focused { glyphs::FOCUS } else { " " };
        // Always reserve at least 2 spaces of gutter between label and value column.
        let label_text = truncate_end_graphemes(label, label_w.saturating_sub(4));
        let pad_len = label_w
            .saturating_sub(2 + display_width(&label_text))
            .max(2);
        let label_span = Span::styled(
            format!("{marker} {label_text}{}", " ".repeat(pad_len)),
            if is_focused {
                theme.accent_soft
            } else {
                theme.ink_secondary
            },
        );

        match field {
            OnboardingFormField::Platform => {
                let lin_active = state.platform == OnboardingPlatform::Linux;
                let (lin_glyph, win_glyph) = if lin_active {
                    (glyphs::SYNCED, glyphs::LOCAL_ONLY)
                } else {
                    (glyphs::LOCAL_ONLY, glyphs::SYNCED)
                };
                let lin_style = if lin_active {
                    theme.accent_soft
                } else {
                    theme.ink_muted
                };
                let win_style = if !lin_active {
                    theme.accent_soft
                } else {
                    theme.ink_muted
                };
                lines.push(Line::from(vec![
                    label_span,
                    Span::styled(format!("{lin_glyph} linux"), lin_style),
                    Span::raw("   "),
                    Span::styled(format!("{win_glyph} windows"), win_style),
                    if is_focused && val_w > 24 {
                        Span::styled("  (←/→ toggle)", theme.ink_muted)
                    } else {
                        Span::raw("")
                    },
                ]));
                if draw_all_hairlines || is_focused {
                    lines.push(hairline_row(label_w, val_w, is_focused, theme));
                }
            }
            OnboardingFormField::SecretOrCode => {
                let raw_val = if let Some(edit) = active_edit.filter(|e| e.field == field) {
                    edit.input.value.as_str()
                } else {
                    state.form_field_value(field)
                };
                let toggle_badge = if state.show_secret {
                    "[hide]"
                } else {
                    "[show]"
                };
                let badge_len = toggle_badge.len() + 1;
                let text_budget = val_w.saturating_sub(badge_len);
                let mut row_spans = vec![label_span];
                let used = if raw_val.is_empty() {
                    let placeholder = match state.mode {
                        OnboardingMode::Pair => "6-char code or lomus://pair?...",
                        OnboardingMode::Init => "From server LOMUS_BOOTSTRAP_SECRET",
                    };
                    let ghost_budget = if is_editing {
                        text_budget.saturating_sub(1)
                    } else {
                        text_budget
                    };
                    let ghost = truncate_end_graphemes(placeholder, ghost_budget);
                    let w = display_width(&ghost) + usize::from(is_editing);
                    if is_editing {
                        row_spans.push(Span::styled("▏", theme.accent_soft));
                    }
                    row_spans.push(Span::styled(ghost, theme.ink_muted));
                    w
                } else if state.show_secret {
                    let sanitized = sanitize_terminal_text(raw_val);
                    let mut text =
                        truncate_end_graphemes(&sanitized, text_budget.saturating_sub(1));
                    if is_editing {
                        text.push('▏');
                    }
                    let w = display_width(&text);
                    row_spans.push(Span::styled(text, theme.ink_primary));
                    w
                } else {
                    let char_count = raw_val.chars().count();
                    let masked_len = char_count.min(text_budget.saturating_sub(1));
                    let mut masked = "•".repeat(masked_len);
                    if is_editing {
                        masked.push('▏');
                    }
                    let w = display_width(&masked);
                    row_spans.push(Span::styled(masked, theme.ink_primary));
                    w
                };
                let spacer = val_w.saturating_sub(used + badge_len);
                row_spans.push(Span::raw(" ".repeat(spacer)));
                row_spans.push(Span::styled(format!(" {toggle_badge}"), theme.info));
                lines.push(Line::from(row_spans));
                if draw_all_hairlines || is_focused {
                    lines.push(hairline_row(label_w, val_w, is_focused, theme));
                }
            }
            OnboardingFormField::LibraryRoot => {
                let raw_val = if let Some(edit) = active_edit.filter(|e| e.field == field) {
                    edit.input.value.as_str()
                } else {
                    state.form_field_value(field)
                };
                let browse_badge = if state.browse_in_flight {
                    "[Opening…]"
                } else {
                    "[Browse…]"
                };
                let badge_len = display_width(browse_badge) + 1;
                let text_budget = val_w.saturating_sub(badge_len);
                let sanitized = sanitize_terminal_text(raw_val);
                let mut text = truncate_middle_graphemes(&sanitized, text_budget.saturating_sub(1));
                if is_editing {
                    text.push('▏');
                }
                let used = display_width(&text);
                let spacer = val_w.saturating_sub(used + badge_len);
                lines.push(Line::from(vec![
                    label_span,
                    Span::styled(text, theme.ink_primary),
                    Span::raw(" ".repeat(spacer)),
                    Span::styled(format!(" {browse_badge}"), theme.info),
                ]));
                if draw_all_hairlines || is_focused {
                    lines.push(hairline_row(label_w, val_w, is_focused, theme));
                }
                if let Some(probe) = &state.library_probe {
                    let note = truncate_end_graphemes(&probe.summary_note(), val_w);
                    let note_style = if probe.error.is_some() || (probe.exists && !probe.is_dir) {
                        theme.status_warning
                    } else if probe.exists && probe.is_dir {
                        theme.status_synced
                    } else {
                        theme.ink_muted
                    };
                    lines.push(Line::from(vec![
                        Span::raw(" ".repeat(label_w)),
                        Span::styled(note, note_style),
                    ]));
                }
            }
            _ => {
                let raw_val = if let Some(edit) = active_edit.filter(|e| e.field == field) {
                    edit.input.value.as_str()
                } else {
                    state.form_field_value(field)
                };
                let mut row_spans = vec![label_span];
                if raw_val.is_empty() {
                    let placeholder = match field {
                        OnboardingFormField::ServerUrl => {
                            "e.g. http://127.0.0.1:8080 or https://music.example.com"
                        }
                        OnboardingFormField::DeviceName => "hostname",
                        _ => "",
                    };
                    let ghost_budget = if is_editing {
                        val_w.saturating_sub(1)
                    } else {
                        val_w
                    };
                    let ghost = truncate_end_graphemes(placeholder, ghost_budget);
                    if is_editing {
                        row_spans.push(Span::styled("▏", theme.accent_soft));
                    }
                    row_spans.push(Span::styled(ghost, theme.ink_muted));
                } else {
                    let sanitized = sanitize_terminal_text(raw_val);
                    let mut text = truncate_end_graphemes(&sanitized, val_w.saturating_sub(1));
                    if is_editing {
                        text.push('▏');
                    }
                    row_spans.push(Span::styled(text, theme.ink_primary));
                }
                lines.push(Line::from(row_spans));
                if draw_all_hairlines || is_focused {
                    lines.push(hairline_row(label_w, val_w, is_focused, theme));
                }
            }
        }
    }

    lines.push(Line::default());

    let submit_focused = state.focused_field == OnboardingFormField::Submit;
    let back_focused = state.focused_field == OnboardingFormField::Back;
    let submit_label = match state.mode {
        OnboardingMode::Pair => "Connect & Pair Device",
        OnboardingMode::Init => "Connect & Initialize Device",
    };
    let submit_style = if submit_focused {
        theme.focused_row
    } else {
        theme.accent_soft
    };
    let back_style = if back_focused {
        theme.focused_row
    } else {
        theme.ink_muted
    };
    lines.push(Line::from(vec![
        Span::styled(
            format!(
                "{} {submit_label}",
                if submit_focused { glyphs::FOCUS } else { " " }
            ),
            submit_style,
        ),
        Span::raw("    "),
        Span::styled(
            format!(
                "{} [Esc] Back",
                if back_focused { glyphs::FOCUS } else { " " }
            ),
            back_style,
        ),
    ]));

    if state.connect_in_flight {
        lines.push(Line::from(vec![
            Span::styled(format!("{} ", glyphs::SYNCING), theme.info),
            Span::styled("Connecting · verifying server TLS fingerprint…", theme.info),
        ]));
    } else if let Some(err) = &state.inline_error {
        let clean = truncate_end_graphemes(
            &sanitize_terminal_text(err),
            form_w.saturating_sub(3) as usize,
        );
        lines.push(Line::from(vec![
            Span::styled(format!("{} ", glyphs::ERR), theme.status_error),
            Span::styled(clean, theme.status_error),
        ]));
    }

    let avail_h = (area.y + area.height).saturating_sub(form_y);
    frame.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: false }),
        Rect {
            x: form_x,
            y: form_y,
            width: form_w,
            height: avail_h,
        },
    );
}

fn stage2_field_hint(state: &OnboardingState) -> &'static str {
    match state.focused_field {
        OnboardingFormField::ServerUrl => {
            "Address of your self-hosted lomus-server (or set LOMUS_SERVER_URL)"
        }
        OnboardingFormField::SecretOrCode => match state.mode {
            OnboardingMode::Init => {
                "Admin secret from server LOMUS_BOOTSTRAP_SECRET env (1st device only)"
            }
            OnboardingMode::Pair => "Enter 6-char code or paste a full lomus://pair?... URI",
        },
        OnboardingFormField::DeviceName => "Friendly name shown in your Catalog Devices list",
        OnboardingFormField::Platform => "Host OS platform recorded for this Device",
        OnboardingFormField::LibraryRoot => {
            "Audio folder on disk (stored independently from --data-dir)"
        }
        OnboardingFormField::Submit | OnboardingFormField::Back => match state.mode {
            OnboardingMode::Init => {
                "First-time setup registers this Device using your server bootstrap secret"
            }
            OnboardingMode::Pair => {
                "Pair using a one-time code minted from an already-initialized Device"
            }
        },
    }
}

fn hairline_row(label_w: usize, val_w: usize, focused: bool, theme: Theme) -> Line<'static> {
    let style = if focused {
        theme.accent_soft
    } else {
        theme.border_quiet
    };
    Line::from(vec![
        Span::raw(" ".repeat(label_w)),
        Span::styled("─".repeat(val_w.max(1)), style),
    ])
}

fn render_onboarding_footer(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &OnboardingState,
    sync_status: &ReadySyncStatus,
    mode: &InputMode,
    bp: Breakpoint,
    theme: Theme,
) {
    let show_mode_pill = state.stage == OnboardingStage::Form || !matches!(mode, InputMode::Browse);
    let pill = if show_mode_pill {
        format!(" {} ", mode.footer_pill())
    } else {
        String::new()
    };
    let (hints, right) = match state.stage {
        OnboardingStage::Welcome => {
            let h = if bp == Breakpoint::Narrow {
                "1–2 select · Enter continue"
            } else {
                "1–2 / ↑↓ select · Enter continue · q quit"
            };
            let r = if state.replayed_from_initialized {
                "l Library · ? Help"
            } else {
                "? Help"
            };
            (h, r)
        }
        OnboardingStage::Form => match mode {
            InputMode::OnboardingEdit(_) => (
                "Type value · Tab Next · Ctrl+R Show · Ctrl+O Browse",
                "Esc Done",
            ),
            _ => (
                "Tab/j/k Move · Enter Edit/Connect · v Show · b Browse",
                "Esc Back",
            ),
        },
        OnboardingStage::PostInitGate => ("↑↓ select · Enter confirm · c copy URI", "Esc Back"),
        OnboardingStage::DeviceReady => match sync_status {
            ReadySyncStatus::Syncing => ("b Run in Background & Open Library · ? Help", "q Cancel"),
            ReadySyncStatus::Done(_) => ("Enter Open Library · l Library · ? Help", "q Quit"),
            ReadySyncStatus::Error(_) => ("Enter Retry Sync · l Open Library · ? Help", "q Quit"),
            ReadySyncStatus::Idle => ("Enter Seed Reconciliation · l Open Library", "q Quit"),
        },
    };

    let right_str = format!(" {right} ");
    let pill_gap = if pill.is_empty() { 1 } else { 2 };
    let reserved = display_width(&pill) + display_width(&right_str) + pill_gap;
    let center_budget = (area.width as usize).saturating_sub(reserved);
    let center = truncate_end_graphemes(hints, center_budget);
    let center_pad = center_budget.saturating_sub(display_width(&center));

    let mut spans = Vec::new();
    if !pill.is_empty() {
        spans.push(Span::styled(pill, theme.batch_badge));
        spans.push(Span::raw(" "));
    } else {
        spans.push(Span::raw(" "));
    }
    spans.push(Span::styled(center, theme.ink_muted));
    spans.push(Span::raw(" ".repeat(center_pad)));
    spans.push(Span::styled(right_str, theme.keycap));
    let line = Line::from(spans);
    frame.render_widget(Paragraph::new(line), area);
}
