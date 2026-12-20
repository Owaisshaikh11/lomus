mod conflicts;
mod duplicates;
mod missing_tags;

pub(super) use conflicts::{render_conflicts_detail, render_conflicts_queue};
pub(super) use duplicates::{render_duplicates_detail, render_duplicates_queue};
pub(super) use missing_tags::{render_missing_tags_detail, render_missing_tags_queue};

use crate::tui::state::{HygieneTab, LibraryData};
use crate::tui::theme::Theme;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Padding};

/// Renders a standard View `3` bordered pane and returns its inner content area.
pub(super) fn render_pane_frame(
    frame: &mut Frame<'_>,
    area: Rect,
    title: String,
    focused: bool,
    theme: Theme,
) -> Rect {
    let (border_type, border_style) = theme.pane_border(focused);
    let title_style = if focused {
        theme.accent
    } else {
        theme.ink_secondary
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Line::from(Span::styled(title, title_style)));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    inner
}

pub(super) fn tab_count(tab: HygieneTab, data: &LibraryData) -> usize {
    let h = &data.hygiene_summary;
    match tab {
        HygieneTab::Conflicts => h.unresolved_conflicts.len(),
        HygieneTab::Duplicates => h.duplicate_groups.len(),
        HygieneTab::MissingTags => {
            h.missing_tags.missing_core_tags.len() + h.missing_tags.incomplete_metadata.len()
        }
        HygieneTab::Trash => h.trash_entries.len(),
    }
}
