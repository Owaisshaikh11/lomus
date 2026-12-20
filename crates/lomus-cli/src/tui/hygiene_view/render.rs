use super::panels::{
    render_conflicts_detail, render_conflicts_queue, render_duplicates_detail,
    render_duplicates_queue, render_missing_tags_detail, render_missing_tags_queue, tab_count,
};
use super::{HYGIENE_TABS, HygieneFocus, HygieneViewWorkflow};
use crate::tui::devices_view::{
    DevicesViewWorkflow, TrashPaneCtx, build_trash_views, render_trash_pane,
};
use crate::tui::state::{Breakpoint, HygieneTab, LibraryData};
use crate::tui::text::{sanitize_terminal_text, truncate_end_graphemes};
use crate::tui::theme::{Theme, glyphs};
use chrono::{DateTime, Utc};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

/// Borrowed inputs for rendering View `3` (`Hygiene`).
pub struct HygieneViewRenderCtx<'a> {
    pub workflow: &'a HygieneViewWorkflow,
    pub devices_view: &'a DevicesViewWorkflow,
    pub data: &'a LibraryData,
    pub bp: Breakpoint,
    pub now: DateTime<Utc>,
    pub theme: Theme,
}

/// Renders the View `3` (`Hygiene`) hub: inner sub-tab strip, optional error banner, and active pane(s).
pub fn render_hygiene_view(frame: &mut Frame<'_>, area: Rect, ctx: &HygieneViewRenderCtx<'_>) {
    let HygieneViewRenderCtx {
        workflow,
        devices_view,
        data,
        bp,
        now,
        theme,
    } = *ctx;

    let banners = active_banners(workflow, devices_view);
    let show_narrow_crumb = bp == Breakpoint::Narrow && workflow.active_tab != HygieneTab::Trash;
    let mut constraints = Vec::with_capacity(banners.len() + 3);
    constraints.push(Constraint::Length(1));
    if show_narrow_crumb {
        constraints.push(Constraint::Length(1));
    }
    for _ in &banners {
        constraints.push(Constraint::Length(1));
    }
    constraints.push(Constraint::Min(1));
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(area);

    render_sub_tab_strip(frame, rows[0], workflow, data, theme);
    let mut next_row = 1usize;
    if show_narrow_crumb {
        let q_style = if workflow.focus == HygieneFocus::Queue {
            theme.tab_active
        } else {
            theme.ink_muted
        };
        let d_style = if workflow.focus == HygieneFocus::Detail {
            theme.tab_active
        } else {
            theme.ink_muted
        };
        let crumb = Line::from(vec![
            Span::raw(" "),
            Span::styled(" Queue ", q_style),
            Span::styled(" › ", theme.ink_muted),
            Span::styled(" Detail ", d_style),
            Span::styled("  (Tab)", theme.ink_muted),
        ]);
        frame.render_widget(Paragraph::new(crumb), rows[next_row]);
        next_row += 1;
    }

    for (msg, is_err) in &banners {
        let style = if *is_err {
            theme.status_error
        } else {
            theme.status_warning
        };
        let prefix = if *is_err { glyphs::ERR } else { glyphs::WARN };
        let line =
            truncate_end_graphemes(&format!(" {prefix} {msg}"), rows[next_row].width as usize);
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(line, style))),
            rows[next_row],
        );
        next_row += 1;
    }
    let body_area = rows[next_row];

    if workflow.active_tab == HygieneTab::Trash {
        let entries = build_trash_views(data, now);
        render_trash_pane(
            frame,
            body_area,
            &TrashPaneCtx {
                entries: &entries,
                cursor: devices_view.trash_cursor,
                busy_track: devices_view.trash_busy_track,
                focused: true,
                bp,
                theme,
            },
        );
        return;
    }

    match bp {
        Breakpoint::Narrow => {
            if workflow.focus == HygieneFocus::Queue {
                render_queue(frame, body_area, workflow, data, now, theme);
            } else {
                render_detail(frame, body_area, workflow, data, now, theme);
            }
        }
        Breakpoint::Wide => {
            let cols = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(40), Constraint::Percentage(60)])
                .split(body_area);
            render_queue(frame, cols[0], workflow, data, now, theme);
            render_detail(frame, cols[1], workflow, data, now, theme);
        }
        Breakpoint::Medium | Breakpoint::TooSmall => {
            let cols = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(42), Constraint::Percentage(58)])
                .split(body_area);
            render_queue(frame, cols[0], workflow, data, now, theme);
            render_detail(frame, cols[1], workflow, data, now, theme);
        }
    }
}

fn render_sub_tab_strip(
    frame: &mut Frame<'_>,
    area: Rect,
    workflow: &HygieneViewWorkflow,
    data: &LibraryData,
    theme: Theme,
) {
    let compact = area.width < 68;
    let ultra_compact = area.width < 46;
    let sep = if compact { " " } else { "  " };
    let mut spans: Vec<Span<'_>> = vec![Span::raw(" ")];
    for tab in HYGIENE_TABS {
        let count = tab_count(tab, data);
        let style = if tab == workflow.active_tab {
            theme.tab_active
        } else {
            theme.ink_secondary
        };
        let label = if compact {
            match tab {
                HygieneTab::Conflicts => "Conf",
                HygieneTab::Duplicates => "Dup",
                HygieneTab::MissingTags => "Tags",
                HygieneTab::Trash => "Trash",
            }
        } else {
            tab.label()
        };
        let text = if ultra_compact {
            format!("{label}({count})")
        } else {
            format!("[{label} ({count})]")
        };
        spans.push(Span::styled(text, style));
        spans.push(Span::raw(sep));
    }
    if let Some(ref busy) = workflow.busy_label {
        spans.push(Span::styled(
            format!("{} {}", glyphs::SYNCING, sanitize_terminal_text(busy)),
            theme.status_warning,
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn render_queue(
    frame: &mut Frame<'_>,
    area: Rect,
    workflow: &HygieneViewWorkflow,
    data: &LibraryData,
    now: DateTime<Utc>,
    theme: Theme,
) {
    match workflow.active_tab {
        HygieneTab::Conflicts => render_conflicts_queue(frame, area, workflow, data, now, theme),
        HygieneTab::Duplicates => render_duplicates_queue(frame, area, workflow, data, theme),
        HygieneTab::MissingTags => render_missing_tags_queue(frame, area, workflow, data, theme),
        HygieneTab::Trash => {}
    }
}

fn render_detail(
    frame: &mut Frame<'_>,
    area: Rect,
    workflow: &HygieneViewWorkflow,
    data: &LibraryData,
    now: DateTime<Utc>,
    theme: Theme,
) {
    match workflow.active_tab {
        HygieneTab::Conflicts => render_conflicts_detail(frame, area, workflow, data, now, theme),
        HygieneTab::Duplicates => render_duplicates_detail(frame, area, workflow, data, theme),
        HygieneTab::MissingTags => render_missing_tags_detail(frame, area, workflow, data, theme),
        HygieneTab::Trash => {}
    }
}

fn active_banners(
    workflow: &HygieneViewWorkflow,
    devices_view: &DevicesViewWorkflow,
) -> Vec<(String, bool)> {
    let mut banners = Vec::new();
    if workflow.active_tab == HygieneTab::Trash
        && let Some(ref err) = devices_view.last_error
    {
        banners.push((sanitize_terminal_text(err), true));
    } else if let Some(ref err) = workflow.last_error {
        banners.push((sanitize_terminal_text(err), true));
    }
    banners
}
