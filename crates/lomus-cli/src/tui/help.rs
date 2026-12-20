use super::onboarding::OnboardingStage;
use super::state::{ActiveView, InputMode, LibraryPane};
use super::theme::{Theme, glyphs};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Padding, Paragraph, Wrap};

/// Builds the context-first Help lines prioritizing the current view and focus.
pub fn help_lines(
    view: ActiveView,
    pane: LibraryPane,
    batch_active: bool,
    mode: &InputMode,
    theme: Theme,
) -> Vec<Line<'static>> {
    help_lines_with_onboarding(view, pane, batch_active, None, mode, theme)
}

/// Builds context-first Help lines including active Onboarding stage when present.
pub fn help_lines_with_onboarding(
    view: ActiveView,
    pane: LibraryPane,
    batch_active: bool,
    onboarding_stage: Option<OnboardingStage>,
    mode: &InputMode,
    theme: Theme,
) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let section = |title: &'static str| -> Line<'static> {
        Line::from(vec![
            Span::styled(format!("{} ", glyphs::ALL_TRACKS), theme.accent),
            Span::styled(title, theme.accent_soft),
        ])
    };
    let row = |key: &'static str, desc: &'static str| -> Line<'static> {
        Line::from(vec![
            Span::styled(format!("  {key:<16}"), theme.keycap),
            Span::styled(desc, theme.ink_primary),
        ])
    };

    // 1. Current context first.
    if let Some(stage) = onboarding_stage {
        match stage {
            OnboardingStage::Welcome => {
                lines.push(section("ONBOARDING — WELCOME (STAGE 1)"));
                lines.push(row("1 / 2 / ↑ / ↓", "Choose Initialize or Pair Device"));
                lines.push(row("Enter", "Open connection form (or skip animation)"));
                lines.push(row(
                    "Space / Esc",
                    "Skip intro animation (or return to Library)",
                ));
                lines.push(row("l", "Return to Library (when launched via --welcome)"));
            }
            OnboardingStage::Form => {
                lines.push(section("ONBOARDING — CONNECTION FORM (STAGE 2)"));
                lines.push(row("Tab / BackTab / j / k", "Move between form fields"));
                lines.push(row("Enter", "Edit focused field or submit action"));
                lines.push(row("Esc", "Done editing field, or return to Welcome"));
                lines.push(row("Ctrl+R / v", "Show or hide secret / pairing code"));
                lines.push(row("Ctrl+O / b", "Browse for Library Root directory"));
                lines.push(row("← / → / Space", "Toggle Platform (linux / windows)"));
            }
            OnboardingStage::PostInitGate => {
                lines.push(section("ONBOARDING — PAIR ANOTHER DEVICE (STAGE 3)"));
                lines.push(row("↑ / ↓ / j / k", "Choose Pair now or Continue"));
                lines.push(row("Enter", "Mint QR code or proceed to Device Ready"));
                lines.push(row("c", "Copy minted lomus://pair URI to clipboard"));
                lines.push(row("Esc", "Return to Stage 1 Welcome"));
            }
            OnboardingStage::DeviceReady => {
                lines.push(section("ONBOARDING — DEVICE READY (STAGE 4)"));
                lines.push(row("Enter", "Plan Seed Reconciliation / run First Sync"));
                lines.push(row(
                    "b",
                    "Send active First Sync to background & open Library",
                ));
                lines.push(row("l", "Open Library View (1)"));
                lines.push(row("q", "Cancel sync cleanly (confirms) or quit"));
            }
        }
        lines.push(Line::default());
        lines.push(row("? / Esc / q", "Close Help overlay"));
        return lines;
    }

    match view {
        ActiveView::Library => {
            if batch_active {
                lines.push(section("BATCH EDITOR (CURRENT CONTEXT)"));
                lines.push(row(
                    "Space / Enter",
                    "Toggle Playlist membership or edit shared tag",
                ));
                lines.push(row("a", "Apply pending batch changes to selected Tracks"));
                lines.push(row(
                    "Delete / d",
                    "Move selected Tracks to .lomus/trash/ (confirms)",
                ));
                lines.push(row("c", "Clear selection and discard batch edits"));
                lines.push(Line::default());
            } else {
                match pane {
                    LibraryPane::Playlists => {
                        lines.push(section("LIBRARY — PLAYLISTS PANE (FOCUSED)"));
                        lines.push(row(
                            "j/k / Up/Down",
                            "Move Playlist cursor (All Tracks + alphabetical)",
                        ));
                        lines.push(row("Enter / l / Tab", "Focus matching Tracks"));
                        lines.push(row("n", "Create new Playlist (live 64B preview)"));
                        lines.push(row("r", "Rename focused custom Playlist"));
                        lines.push(row(
                            "d",
                            "Move Playlist to Trash (orphan check, Cancel default)",
                        ));
                        lines.push(Line::default());
                    }
                    LibraryPane::Tracks => {
                        lines.push(section("LIBRARY — TRACKS PANE (FOCUSED)"));
                        lines.push(row("j/k / Up/Down", "Move Track cursor"));
                        lines.push(row("PgUp / PgDn", "Scroll Tracks by page"));
                        lines.push(row("Ctrl+D / Ctrl+U", "Scroll half-page down / up"));
                        lines.push(row("g / Home / G / End", "Jump to top / bottom Track"));
                        lines.push(row("Space", "Toggle Track in Batch selection"));
                        lines.push(row("b", "Open Morphing Batch Editor"));
                        lines.push(row("/", "Filter Tracks (Enter keep, Esc clear)"));
                        lines.push(row(
                            "Enter / e / i",
                            "Inspect/edit Track metadata or open Inspector",
                        ));
                        lines.push(row("o / f", "Open in External Player / Show in Folder"));
                        lines.push(Line::default());
                    }
                    LibraryPane::Inspector => {
                        lines.push(section("LIBRARY — TRACK INSPECTOR (FOCUSED)"));
                        lines.push(row(
                            "j/k / Up/Down",
                            "Navigate memberships, fields, Cover Art, and handoffs",
                        ));
                        lines.push(row(
                            "Space / Enter",
                            "Toggle checkbox, edit field, or trigger action",
                        ));
                        lines.push(row("1–5 / 0 / ←→", "Set or clear Rating while editing"));
                        lines.push(row("o / f", "Open in External Player / Show in Folder"));
                        lines.push(row("h / BackTab", "Return focus to Tracks pane"));
                        lines.push(Line::default());
                    }
                }
            }

            if !batch_active {
                lines.push(section("LIBRARY — PLAYLISTS & FILTER SHORTCUTS"));
                lines.push(row("n / r / d", "New / Rename / Move Playlist to Trash"));
                lines.push(row("p", "Open Playlist Switcher drawer (Narrow layout)"));
                lines.push(row("/", "Live filter across Filename, Tags, and Playlists"));
                lines.push(Line::default());
            }
        }
        ActiveView::SyncAndServe => {
            lines.push(section("SYNC & LAN SERVE VIEW (2)"));
            lines.push(row(
                "m / ← / →",
                "Cycle Sync Mode (Auto / Local-Only / Cloud-Only)",
            ));
            lines.push(row("s", "Start non-blocking Catalog + Blob sync"));
            lines.push(row("L", "Toggle embedded HTTPS + mDNS LAN P2P server"));
            lines.push(row("r", "Refresh fleet Devices & LAN reachability"));
            lines.push(row(
                "Tab / j / k",
                "Move focus across Controls, Jump Links, deferred file ops",
            ));
            lines.push(row(
                "Enter / Space",
                "Jump to View 3 Hygiene tab or toggle deferred file ops",
            ));
            lines.push(row("1..4", "Switch top-level view"));
            lines.push(Line::default());
        }
        ActiveView::Hygiene => {
            lines.push(section("HYGIENE VIEW (3)"));
            lines.push(row(
                "[ / ]",
                "Switch sub-tabs: Conflicts / Duplicates / Missing Tags / Trash",
            ));
            lines.push(row(
                "Tab / h / l",
                "Switch focus between queue and detail pane",
            ));
            lines.push(row("j / k / ↑ / ↓", "Move selection in active pane"));
            lines.push(row(
                "a / r",
                "Conflicts: Accept Winner / Revert Overwritten Value",
            ));
            lines.push(row("J / K", "Duplicates: Choose Track to keep in cluster"));
            lines.push(row(
                "c",
                "Duplicates: Consolidate & Keep Selected (with confirm)",
            ));
            lines.push(row("n", "Duplicates: Mark pair Not a Duplicate (synced)"));
            lines.push(row(
                "Enter",
                "Missing Tags: Jump to View 1 Track editor on missing field",
            ));
            lines.push(row(
                "r / D",
                "Trash: Restore to Playlist(s) / Purge Now (with confirm)",
            ));
            lines.push(row("s", "Trigger Sync"));
            lines.push(row("1..4", "Switch top-level view"));
            lines.push(Line::default());
        }
        ActiveView::DevicesAndTrash => {
            lines.push(section("DEVICES & TRASH VIEW (4)"));
            lines.push(row(
                "Tab / h / l / [ ]",
                "Switch between Paired Devices and .lomus/trash/",
            ));
            lines.push(row("j / k / ↑ / ↓", "Move selection in active pane"));
            lines.push(row(
                "p",
                "Mint single-use pairing code & display terminal QR",
            ));
            lines.push(row(
                "x",
                "Revoke selected paired Device (with confirmation)",
            ));
            lines.push(row(
                "R",
                "Scan & preview USB/SSD Seed Reconciliation before mutating",
            ));
            lines.push(row("f", "Refresh paired Devices roster"));
            lines.push(row(
                "r",
                "Restore selected .lomus/trash/ Track to Playlist(s)",
            ));
            lines.push(row(
                "D",
                "Purge selected .lomus/trash/ file now (with confirmation)",
            ));
            lines.push(row("s", "Run Catalog sync in-place"));
            lines.push(row("1..4", "Switch top-level view"));
            lines.push(Line::default());
        }
    }

    // 2. Navigation & Mode Grammar.
    lines.push(section("INPUT MODE GRAMMAR"));
    let mode_label = match mode {
        InputMode::Browse => "Active mode: Browse (navigation & shortcuts live)",
        InputMode::Filter => "Active mode: Filter (typing filters live; Enter keep, Esc clear)",
        InputMode::EditField(_) | InputMode::EditTrackField(_) | InputMode::OnboardingEdit(_) => {
            "Active mode: EditField (Enter save/stage, Tab next, Esc cancel)"
        }
        InputMode::ModalOverlay(_) => "Active mode: ModalOverlay (Esc closes dialog)",
    };
    lines.push(Line::from(Span::styled(
        format!("  {mode_label}"),
        theme.ink_secondary,
    )));
    lines.push(row("Tab / BackTab", "Cycle visible panes in Browse mode"));
    lines.push(row("h / l", "Move focus left / right between panes"));
    lines.push(Line::default());

    // 3. Global Shell.
    lines.push(section("GLOBAL SHELL & SYNC"));
    lines.push(row(
        "1 / 2 / 3 / 4",
        "Switch between Library, Sync, Hygiene, Devices",
    ));
    lines.push(row("s", "Trigger background Catalog sync"));
    lines.push(row("? / Esc / q", "Toggle / close this Help overlay"));
    lines.push(row("q / Ctrl+C", "Quit cleanly and restore terminal"));

    lines
}

/// Context passed to [`render_help_overlay`].
pub struct HelpRenderCtx<'a> {
    pub scroll: u16,
    pub view: ActiveView,
    pub pane: LibraryPane,
    pub batch_active: bool,
    pub onboarding_stage: Option<OnboardingStage>,
    pub mode: &'a InputMode,
    pub theme: Theme,
}

/// Renders the centered, scrollable `?` Help overlay.
pub fn render_help_overlay(frame: &mut Frame<'_>, area: Rect, ctx: &HelpRenderCtx<'_>) {
    let popup_w = area
        .width
        .saturating_sub(4)
        .min(78)
        .max(area.width.saturating_sub(2).min(36));
    let popup_h = area
        .height
        .saturating_sub(4)
        .min(26)
        .max(area.height.saturating_sub(2).min(10));
    let popup = centered_rect(area, popup_w, popup_h);

    frame.render_widget(Clear, popup);

    let (border_type, border_style) = ctx.theme.pane_border(true);
    let title_spans = if popup_w < 60 {
        vec![
            Span::styled(" Help ", ctx.theme.accent),
            Span::styled("(↑/↓ · ?/Esc) ", ctx.theme.ink_muted),
        ]
    } else {
        vec![
            Span::styled(" Keybindings & Help ", ctx.theme.accent),
            Span::styled(
                "(↑/↓/Ctrl+D/U scroll · ?/Esc/q close) ",
                ctx.theme.ink_muted,
            ),
        ]
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Line::from(title_spans));

    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let lines = help_lines_with_onboarding(
        ctx.view,
        ctx.pane,
        ctx.batch_active,
        ctx.onboarding_stage,
        ctx.mode,
        ctx.theme,
    );
    let total_rows = estimate_wrapped_rows(&lines, inner.width as usize);
    let max_scroll = total_rows.saturating_sub(inner.height as usize) as u16;
    let clamped_scroll = ctx.scroll.min(max_scroll);

    let para = Paragraph::new(lines)
        .wrap(Wrap { trim: false })
        .scroll((clamped_scroll, 0));
    frame.render_widget(para, inner);
}

fn estimate_wrapped_rows(lines: &[Line<'_>], width: usize) -> usize {
    if width == 0 {
        return lines.len();
    }
    lines
        .iter()
        .map(|line| {
            let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
            if text.is_empty() {
                return 1;
            }
            let mut rows = 1usize;
            let mut col = 0usize;
            for segment in text.split_inclusive(' ') {
                let seg_w = crate::tui::text::display_width(segment);
                if col == 0 {
                    if seg_w > width {
                        rows += seg_w.div_ceil(width) - 1;
                        col = seg_w % width;
                    } else {
                        col = seg_w;
                    }
                } else if col + seg_w <= width {
                    col += seg_w;
                } else {
                    let trimmed_w = crate::tui::text::display_width(segment.trim_end());
                    if trimmed_w <= width && col + trimmed_w <= width {
                        col += trimmed_w;
                    } else {
                        rows += 1;
                        if seg_w > width {
                            rows += seg_w.div_ceil(width) - 1;
                            col = seg_w % width;
                        } else {
                            col = seg_w;
                        }
                    }
                }
            }
            rows
        })
        .sum()
}

pub fn centered_rect(area: Rect, width: u16, height: u16) -> Rect {
    let w = width.min(area.width);
    let h = height.min(area.height);
    let horiz = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Length(area.width.saturating_sub(w) / 2),
            Constraint::Length(w),
            Constraint::Min(0),
        ])
        .split(area);
    let vert = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(area.height.saturating_sub(h) / 2),
            Constraint::Length(h),
            Constraint::Min(0),
        ])
        .split(horiz[1]);
    vert[1]
}
