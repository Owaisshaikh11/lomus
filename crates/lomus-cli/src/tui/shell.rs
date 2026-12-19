use super::help::{HelpRenderCtx, render_help_overlay};
use super::library::{LibraryWorkflow, render_library_view};
use super::onboarding::{render_cancel_sync_modal, render_seed_reconcile_modal};
use super::state::{
    ActiveView, Breakpoint, HygieneTab, InputMode, LibraryData, LibraryPane, ModalKind, Notice,
    NoticeSeverity,
};
use super::sync_progress::SyncLiveState;
use super::sync_view::{SyncViewRenderCtx, SyncViewWorkflow, render_sync_view};
use super::text::{display_width, truncate_end_graphemes};
use super::theme::{Theme, glyphs};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Padding, Paragraph, Wrap};
use std::time::Instant;

/// Sync + notification banner snapshot displayed in the App Shell header/footer.
pub struct ShellRenderState<'a> {
    pub active_view: ActiveView,
    pub hygiene_tab: HygieneTab,
    pub data: &'a LibraryData,
    pub mode: &'a InputMode,
    pub theme: Theme,
    pub library: &'a LibraryWorkflow,
    pub sync_view: &'a SyncViewWorkflow,
    pub sync_in_flight: bool,
    pub sync_progress: Option<&'a SyncLiveState>,
    pub notice: Option<&'a Notice>,
}

/// Renders the entire Desktop TUI frame (App Shell + Active View + Help/Modals).
pub fn render_app_frame(frame: &mut Frame<'_>, state: &ShellRenderState<'_>) {
    let area = frame.area();
    if area.width == 0 || area.height == 0 {
        return;
    }

    let bp = Breakpoint::from_size(area.width, area.height);
    if bp == Breakpoint::TooSmall {
        render_too_small_guard(frame, area, state.theme);
        return;
    }

    let now = Instant::now();
    let banner = active_notice_banner(state.data, state.notice);
    let priority_banner = banner
        .is_some_and(|(_, sev)| matches!(sev, NoticeSeverity::Error | NoticeSeverity::Warning));
    let show_live_strip = state.sync_in_flight && !priority_banner;
    let show_strip_row = show_live_strip || banner.is_some();

    let mut constraints = vec![Constraint::Length(1)];
    if show_strip_row {
        constraints.push(Constraint::Length(1));
    }
    constraints.push(Constraint::Min(3));
    constraints.push(Constraint::Length(1));

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(area);

    let mut idx = 0usize;
    render_top_bar(
        frame,
        chunks[idx],
        &TopBarCtx {
            active: state.active_view,
            data: state.data,
            sync_in_flight: state.sync_in_flight,
            sync_progress: state.sync_progress,
            lan_serve_port: state.sync_view.serve_status.port(),
            bp,
            now,
            theme: state.theme,
        },
    );
    idx += 1;

    if show_live_strip {
        render_live_progress_strip(frame, chunks[idx], state.sync_progress, now, state.theme);
        idx += 1;
    } else if let Some((text, severity)) = banner {
        render_notice_strip(frame, chunks[idx], text, severity, state.theme);
        idx += 1;
    }

    let body_area = chunks[idx];
    let footer_area = chunks[idx + 1];

    match state.active_view {
        ActiveView::Library => render_library_view(
            frame,
            body_area,
            state.library,
            state.data,
            bp,
            state.mode,
            state.theme,
        ),
        ActiveView::SyncAndServe => render_sync_view(
            frame,
            body_area,
            &SyncViewRenderCtx {
                workflow: state.sync_view,
                data: state.data,
                sync_in_flight: state.sync_in_flight,
                sync_progress: state.sync_progress,
                bp,
                now,
                theme: state.theme,
            },
        ),
        ActiveView::Hygiene => render_hygiene_placeholder_view(
            frame,
            body_area,
            state.data,
            state.hygiene_tab,
            state.theme,
        ),
        ActiveView::DevicesAndTrash => {
            render_devices_placeholder_view(frame, body_area, state.data, state.theme)
        }
    }

    render_footer(
        frame,
        footer_area,
        state.active_view,
        state.library.focus(),
        state.mode,
        state.library.is_batch_mode(),
        state.theme,
    );

    match state.mode {
        InputMode::ModalOverlay(ModalKind::Help { scroll }) => {
            render_help_overlay(
                frame,
                area,
                &HelpRenderCtx {
                    scroll: *scroll,
                    view: state.active_view,
                    pane: state.library.focus(),
                    batch_active: state.library.is_batch_mode(),
                    onboarding_stage: None,
                    mode: state.mode,
                    theme: state.theme,
                },
            );
        }
        InputMode::ModalOverlay(ModalKind::ConfirmSeedReconcile {
            summary,
            confirm_focused,
        }) => {
            render_seed_reconcile_modal(frame, area, summary, *confirm_focused, state.theme);
        }
        InputMode::ModalOverlay(ModalKind::ConfirmCancelSync { confirm_focused }) => {
            render_cancel_sync_modal(
                frame,
                area,
                state
                    .sync_progress
                    .and_then(|p| p.active_phase.map(|ph| ph.label())),
                *confirm_focused,
                state.theme,
            );
        }
        _ => {}
    }
}

pub(super) fn render_too_small_guard(frame: &mut Frame<'_>, area: Rect, theme: Theme) {
    let y_pad = area.height.saturating_sub(2) / 2;
    let msg = vec![
        Line::from(Span::styled(
            "Terminal too small (min 40×12)",
            theme.status_warning,
        )),
        Line::from(Span::styled("Resize or press q to quit", theme.ink_muted)),
    ];
    let rect = Rect {
        x: area.x,
        y: area.y + y_pad,
        width: area.width,
        height: area.height.saturating_sub(y_pad).min(3),
    };
    frame.render_widget(
        Paragraph::new(msg)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: false }),
        rect,
    );
}

fn active_notice_banner<'a>(
    data: &'a LibraryData,
    notice: Option<&'a Notice>,
) -> Option<(&'a str, NoticeSeverity)> {
    if let Some(n) = notice
        && matches!(n.severity, NoticeSeverity::Error | NoticeSeverity::Warning)
    {
        return Some((n.text.as_str(), n.severity));
    }
    if !data.initialized {
        return Some((
            "Device not initialized — run lomus init or lomus pair",
            NoticeSeverity::Warning,
        ));
    }
    if data.pending_fs_ops_count > 0 {
        return Some((
            "Deferred file operation pending (locked externally) — close player and press s to sync",
            NoticeSeverity::Warning,
        ));
    }
    notice.map(|n| (n.text.as_str(), n.severity))
}

struct TopBarCtx<'a> {
    active: ActiveView,
    data: &'a LibraryData,
    sync_in_flight: bool,
    sync_progress: Option<&'a SyncLiveState>,
    lan_serve_port: Option<u16>,
    bp: Breakpoint,
    now: Instant,
    theme: Theme,
}

fn render_top_bar(frame: &mut Frame<'_>, area: Rect, ctx: &TopBarCtx<'_>) {
    let TopBarCtx {
        active,
        data,
        sync_in_flight,
        sync_progress,
        lan_serve_port,
        bp,
        now,
        theme,
    } = *ctx;
    let mut left_spans = vec![Span::styled(
        format!(" {} LOMUS  ", glyphs::ALL_TRACKS),
        theme.accent,
    )];

    let hygiene_count = data.hygiene_issue_count();
    for view in [
        ActiveView::Library,
        ActiveView::SyncAndServe,
        ActiveView::Hygiene,
        ActiveView::DevicesAndTrash,
    ] {
        let style = if view == active {
            theme.tab_active
        } else {
            theme.ink_secondary
        };
        left_spans.push(Span::styled(view.label(bp, hygiene_count), style));
        left_spans.push(Span::raw(if bp == Breakpoint::Narrow { " " } else { "  " }));
    }

    let (status_glyph, status_style, status_text) = if !data.initialized {
        (
            glyphs::LOCAL_ONLY,
            theme.status_warning,
            "Uninitialized".to_string(),
        )
    } else if sync_in_flight {
        if let Some(prog) = sync_progress {
            (
                prog.spinner_glyph(),
                if prog.cancelling {
                    theme.status_warning
                } else {
                    theme.info
                },
                prog.top_bar_label(bp, now),
            )
        } else {
            (glyphs::SYNCING, theme.info, "Syncing…".to_string())
        }
    } else if data.pending_fs_ops_count > 0 {
        (
            glyphs::WARN,
            theme.status_warning,
            format!("{} Pending FS", data.pending_fs_ops_count),
        )
    } else if data.pending_outbox_count > 0 {
        (
            glyphs::SYNCING,
            theme.accent_soft,
            format!(
                "{} Outbox · Seq {}",
                data.pending_outbox_count, data.last_pulled_seq
            ),
        )
    } else if bp == Breakpoint::Narrow {
        (
            glyphs::SYNCED,
            theme.status_synced,
            format!("Seq {}", data.last_pulled_seq),
        )
    } else {
        (
            glyphs::SYNCED,
            theme.status_synced,
            format!("Synced · Seq {}", data.last_pulled_seq),
        )
    };

    let lan_pill = lan_serve_port.map(|port| format!("LAN {} :{port}  ", glyphs::SYNCED));
    let right_text = format!(
        "{}{status_glyph} {status_text} ",
        lan_pill.as_deref().unwrap_or("")
    );
    let right_width = (display_width(&right_text) as u16).min(area.width.saturating_sub(10));

    let bar = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(10), Constraint::Length(right_width)])
        .split(area);

    let mut right_spans = Vec::new();
    if let Some(pill) = lan_pill {
        right_spans.push(Span::styled(pill, theme.status_synced));
    }
    right_spans.push(Span::styled(format!("{status_glyph} "), status_style));
    right_spans.push(Span::styled(format!("{status_text} "), status_style));

    frame.render_widget(Paragraph::new(Line::from(left_spans)), bar[0]);
    frame.render_widget(
        Paragraph::new(Line::from(right_spans)).alignment(Alignment::Right),
        bar[1],
    );
}

fn render_live_progress_strip(
    frame: &mut Frame<'_>,
    area: Rect,
    sync_progress: Option<&SyncLiveState>,
    now: Instant,
    theme: Theme,
) {
    let line = if let Some(prog) = sync_progress {
        prog.render_progress_strip_line(area.width as usize, now, theme)
    } else {
        Line::from(vec![
            Span::styled(format!(" {} ", glyphs::SYNCING), theme.info),
            Span::styled("Syncing Catalog & Library Root…", theme.accent_soft),
        ])
    };
    frame.render_widget(Paragraph::new(line), area);
}

fn render_notice_strip(
    frame: &mut Frame<'_>,
    area: Rect,
    text: &str,
    severity: NoticeSeverity,
    theme: Theme,
) {
    let (glyph, style) = match severity {
        NoticeSeverity::Error => (glyphs::ERR, theme.status_error),
        NoticeSeverity::Warning => (glyphs::WARN, theme.status_warning),
        NoticeSeverity::Info => (glyphs::SYNCED, theme.info),
    };
    let clean = truncate_end_graphemes(text, area.width.saturating_sub(4) as usize);
    let line = Line::from(vec![
        Span::styled(format!(" {glyph} "), style),
        Span::styled(clean, style),
    ]);
    frame.render_widget(Paragraph::new(line), area);
}

fn render_footer(
    frame: &mut Frame<'_>,
    area: Rect,
    view: ActiveView,
    pane: LibraryPane,
    mode: &InputMode,
    batch_active: bool,
    theme: Theme,
) {
    let (context_hints, right_hint) = match mode {
        InputMode::Filter => ("Type to filter · Enter Keep", "Esc Clear"),
        InputMode::EditField(_) => ("Type tag value · Enter Stage · Tab Next", "Esc Cancel"),
        InputMode::EditTrackField(_) => ("Edit field · Enter Save · Tab Next", "Esc Cancel"),
        InputMode::OnboardingEdit(_) => ("Type value · Tab Next Field · Enter Done", "Esc Cancel"),
        InputMode::ModalOverlay(ModalKind::Help { .. }) => {
            ("j/k Scroll · Ctrl+D/U Page", "?/Esc/q Close")
        }
        InputMode::ModalOverlay(ModalKind::CreatePlaylist { .. })
        | InputMode::ModalOverlay(ModalKind::RenamePlaylist { .. }) => ("Enter Save", "Esc Cancel"),
        InputMode::ModalOverlay(ModalKind::ConfirmTombstonePlaylist { .. })
        | InputMode::ModalOverlay(ModalKind::ConfirmBatchTombstone { .. })
        | InputMode::ModalOverlay(ModalKind::ConfirmSeedReconcile { .. })
        | InputMode::ModalOverlay(ModalKind::ConfirmCancelSync { .. }) => {
            ("Tab Switch Button · Enter Confirm", "Esc Cancel")
        }
        InputMode::ModalOverlay(_) => ("Enter Select", "Esc Close"),
        InputMode::Browse => match view {
            ActiveView::Library => {
                let hints = if batch_active && pane == LibraryPane::Inspector {
                    "Space/Enter Toggle · a Apply · d Trash · c Clear · q Quit"
                } else {
                    match pane {
                        LibraryPane::Playlists => {
                            "j/k Nav · n/r/d Playlist · Tab Next · / Filter · s Sync · q Quit"
                        }
                        LibraryPane::Tracks => {
                            "j/k Nav · Space Select · / Filter · b Batch · e Inspect · s Sync · q Quit"
                        }
                        LibraryPane::Inspector => {
                            "j/k Playlist · Enter Toggle · Tab Pane · s Sync · q Quit"
                        }
                    }
                };
                (hints, "? Help")
            }
            ActiveView::SyncAndServe => (
                "m/←→ Sync Mode · s Sync · L Serve LAN · r Refresh · Tab/j/k Nav · Enter Open · q Quit",
                "? Help",
            ),
            ActiveView::Hygiene | ActiveView::DevicesAndTrash => {
                ("1-4 Views · s Sync · q Quit", "? Help")
            }
        },
    };

    let pill = format!(" {} ", mode.footer_pill());
    let right = format!(" {right_hint} ");
    let reserved = super::text::display_width(&pill) + super::text::display_width(&right) + 2;
    let center_budget = (area.width as usize).saturating_sub(reserved);
    let clean = truncate_end_graphemes(context_hints, center_budget);
    let center_pad = center_budget.saturating_sub(super::text::display_width(&clean));

    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::raw(" "),
            Span::styled(pill, theme.batch_badge),
            Span::raw(" "),
            Span::styled(clean, theme.ink_muted),
            Span::raw(" ".repeat(center_pad)),
            Span::styled(right, theme.ink_secondary),
        ])),
        area,
    );
}

fn render_hygiene_placeholder_view(
    frame: &mut Frame<'_>,
    area: Rect,
    data: &LibraryData,
    active_tab: HygieneTab,
    theme: Theme,
) {
    let (border_type, border_style) = theme.pane_border(true);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::uniform(1))
        .title(Line::from(Span::styled(" HYGIENE (View 3) ", theme.accent)));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let h = &data.hygiene_summary;
    let tab_spans: Vec<Span<'_>> = [
        (HygieneTab::Conflicts, h.unresolved_conflicts.len()),
        (HygieneTab::Duplicates, h.duplicate_groups.len()),
        (
            HygieneTab::MissingTags,
            h.missing_tags.missing_core_tags.len() + h.missing_tags.incomplete_metadata.len(),
        ),
        (HygieneTab::Trash, h.trash_entries.len()),
    ]
    .into_iter()
    .flat_map(|(tab, count)| {
        let style = if tab == active_tab {
            theme.tab_active
        } else {
            theme.ink_secondary
        };
        vec![
            Span::styled(format!("[{} ({count})]", tab.label()), style),
            Span::raw("  "),
        ]
    })
    .collect();
    let lines = vec![
        Line::from(tab_spans),
        Line::default(),
        Line::from(Span::styled(
            format!(
                "Active tab: {} — Local Catalog Hygiene Audit",
                active_tab.label()
            ),
            theme.accent_soft,
        )),
        Line::default(),
        Line::from(format!("Duplicate Groups:    {}", h.duplicate_groups.len())),
        Line::from(format!(
            "Missing Core Tags:   {}",
            h.missing_tags.missing_core_tags.len()
        )),
        Line::from(format!(
            "Incomplete Metadata: {}",
            h.missing_tags.incomplete_metadata.len()
        )),
        Line::from(format!(
            "Open Sync Conflicts: {}",
            h.unresolved_conflicts.len()
        )),
        Line::from(format!("Local Trash Entries: {}", h.trash_entries.len())),
        Line::default(),
        Line::from(Span::styled(
            "Interactive consolidation & conflict resolution arrive in an upcoming view ticket.",
            theme.ink_muted,
        )),
    ];
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn render_devices_placeholder_view(
    frame: &mut Frame<'_>,
    area: Rect,
    data: &LibraryData,
    theme: Theme,
) {
    let (border_type, border_style) = theme.pane_border(true);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::uniform(1))
        .title(Line::from(Span::styled(
            " DEVICES & TRASH (View 4) ",
            theme.accent,
        )));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let lines = vec![
        Line::from(Span::styled(
            "This Device & Quarantine Summary",
            theme.accent_soft,
        )),
        Line::default(),
        Line::from(format!(
            "Device ID:    {}",
            data.device_id
                .map(|id| id.to_string())
                .unwrap_or_else(|| "Uninitialized".to_string())
        )),
        Line::from(format!(
            "Library Root: {}",
            data.library_root
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "—".to_string())
        )),
        Line::from(format!("Local Trash:  {} Track(s)", data.local_trash_count)),
        Line::default(),
        Line::from(Span::styled(
            "Fleet device pairing, TLS rotation & trash restore UI arrive in an upcoming view ticket.",
            theme.ink_muted,
        )),
    ];
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}
