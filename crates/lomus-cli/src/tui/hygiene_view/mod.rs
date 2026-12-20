mod format;
mod modals;
mod panels;
mod render;

pub use modals::render_consolidate_modal;
pub use render::{HygieneViewRenderCtx, render_hygiene_view};

use crate::tui::state::{HygieneTab, LibraryData, ModalKind, TrackEditField};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use format::{
    build_consolidation_preview, conflict_subject, first_missing_editor_target,
    ordered_missing_tag_tracks, select_ignore_pair,
};
use lomus_core::{
    ConflictKind, ConflictResolution, ConsolidateDuplicatesResponse, DuplicateIgnoreResponse,
    ResolveConflictResponse,
};
use uuid::Uuid;

pub(super) const HYGIENE_TABS: [HygieneTab; 4] = [
    HygieneTab::Conflicts,
    HygieneTab::Duplicates,
    HygieneTab::MissingTags,
    HygieneTab::Trash,
];

pub fn next_hygiene_tab(tab: HygieneTab) -> HygieneTab {
    let idx = HYGIENE_TABS.iter().position(|t| *t == tab).unwrap_or(0);
    HYGIENE_TABS[(idx + 1) % HYGIENE_TABS.len()]
}

pub fn prev_hygiene_tab(tab: HygieneTab) -> HygieneTab {
    let idx = HYGIENE_TABS.iter().position(|t| *t == tab).unwrap_or(0);
    HYGIENE_TABS[(idx + HYGIENE_TABS.len() - 1) % HYGIENE_TABS.len()]
}

/// Active focus region inside View `3` (`Hygiene`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HygieneFocus {
    #[default]
    Queue,
    Detail,
}

impl HygieneFocus {
    pub fn toggle(self) -> Self {
        match self {
            Self::Queue => Self::Detail,
            Self::Detail => Self::Queue,
        }
    }
}

/// Action returned by [`HygieneViewWorkflow`] for [`super::app::TuiApp`] to execute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HygieneViewAction {
    None,
    Status(String),
    Error(String),
    OpenModal(ModalKind),
    ResolveConflict {
        conflict_id: Uuid,
        action: ConflictResolution,
        label: String,
    },
    ConsolidateDuplicates {
        kept_track_id: Uuid,
        dropped_track_ids: Vec<Uuid>,
        label: String,
    },
    IgnoreDuplicatePair {
        track_a_id: Uuid,
        track_b_id: Uuid,
        label: String,
    },
    JumpToTrackEditor {
        track_id: Uuid,
        field: Option<TrackEditField>,
        focus_cover_art: bool,
    },
    /// Delegate key press to View `4`'s shared Trash handler.
    ForwardToTrash,
}

/// Owns View `3` (`Hygiene`) sub-tab, queue/detail cursor, stable selection IDs, busy, and error state.
#[derive(Debug, Clone, Default)]
pub struct HygieneViewWorkflow {
    pub active_tab: HygieneTab,
    pub focus: HygieneFocus,
    pub conflict_cursor: usize,
    pub dup_group_cursor: usize,
    pub dup_keep_cursor: usize,
    pub missing_cursor: usize,
    selected_conflict_id: Option<Uuid>,
    selected_dup_group_track_id: Option<Uuid>,
    selected_dup_keep_track_id: Option<Uuid>,
    selected_missing_track_id: Option<Uuid>,
    pub busy_label: Option<String>,
    pub busy_req_id: Option<u64>,
    pub last_error: Option<String>,
    pub last_notice: Option<String>,
}

impl HygieneViewWorkflow {
    pub fn set_tab(&mut self, tab: HygieneTab) {
        self.active_tab = tab;
        self.focus = HygieneFocus::Queue;
    }

    pub fn start_busy(&mut self, request_id: u64, label: impl Into<String>) {
        self.busy_req_id = Some(request_id);
        self.busy_label = Some(label.into());
        self.last_error = None;
    }

    pub fn clear_busy(&mut self) {
        self.busy_req_id = None;
        self.busy_label = None;
    }

    /// Reconciles cursors against the latest `LibraryData`, preserving stable domain IDs across refreshes.
    pub fn clamp_cursors(&mut self, data: &LibraryData) {
        let h = &data.hygiene_summary;

        // Conflicts: preserve selected conflict_id if still present.
        if let Some(id) = self.selected_conflict_id
            && let Some(pos) = h
                .unresolved_conflicts
                .iter()
                .position(|c| c.conflict_id == id)
        {
            self.conflict_cursor = pos;
        }
        clamp_index(&mut self.conflict_cursor, h.unresolved_conflicts.len());
        self.selected_conflict_id = h
            .unresolved_conflicts
            .get(self.conflict_cursor)
            .map(|c| c.conflict_id);

        // Duplicate groups: preserve group by anchor track_id and keep Track by track_id.
        if let Some(anchor) = self.selected_dup_group_track_id
            && let Some(pos) = h
                .duplicate_groups
                .iter()
                .position(|g| g.tracks.iter().any(|t| t.track_id == anchor))
        {
            self.dup_group_cursor = pos;
        }
        clamp_index(&mut self.dup_group_cursor, h.duplicate_groups.len());
        if let Some(group) = h.duplicate_groups.get(self.dup_group_cursor) {
            if let Some(keep_id) = self.selected_dup_keep_track_id
                && let Some(pos) = group.tracks.iter().position(|t| t.track_id == keep_id)
            {
                self.dup_keep_cursor = pos;
            }
            clamp_index(&mut self.dup_keep_cursor, group.tracks.len());
            self.selected_dup_group_track_id = group.tracks.first().map(|t| t.track_id);
            self.selected_dup_keep_track_id =
                group.tracks.get(self.dup_keep_cursor).map(|t| t.track_id);
        } else {
            self.dup_keep_cursor = 0;
            self.selected_dup_group_track_id = None;
            self.selected_dup_keep_track_id = None;
        }

        // Missing Tags: preserve selected track_id across refreshes.
        let ordered = ordered_missing_tag_tracks(data);
        if let Some(id) = self.selected_missing_track_id
            && let Some(pos) = ordered.iter().position(|t| t.track_id == id)
        {
            self.missing_cursor = pos;
        }
        clamp_index(&mut self.missing_cursor, ordered.len());
        self.selected_missing_track_id = ordered.get(self.missing_cursor).map(|t| t.track_id);
    }

    fn sync_selection_ids(&mut self, data: &LibraryData) {
        let h = &data.hygiene_summary;
        self.selected_conflict_id = h
            .unresolved_conflicts
            .get(self.conflict_cursor)
            .map(|c| c.conflict_id);
        if let Some(group) = h.duplicate_groups.get(self.dup_group_cursor) {
            self.selected_dup_group_track_id = group.tracks.first().map(|t| t.track_id);
            self.selected_dup_keep_track_id =
                group.tracks.get(self.dup_keep_cursor).map(|t| t.track_id);
        } else {
            self.selected_dup_group_track_id = None;
            self.selected_dup_keep_track_id = None;
        }
        let ordered = ordered_missing_tag_tracks(data);
        self.selected_missing_track_id = ordered.get(self.missing_cursor).map(|t| t.track_id);
    }

    pub fn handle_key(&mut self, key: KeyEvent, data: &LibraryData) -> HygieneViewAction {
        if key.kind == KeyEventKind::Release {
            return HygieneViewAction::None;
        }
        let is_repeat = key.kind == KeyEventKind::Repeat;
        self.clamp_cursors(data);

        // Sub-tab switching never locks, even while an async hygiene op is in flight.
        match key.code {
            KeyCode::Char('[') if !is_repeat => {
                self.set_tab(prev_hygiene_tab(self.active_tab));
                return HygieneViewAction::None;
            }
            KeyCode::Char(']') if !is_repeat => {
                self.set_tab(next_hygiene_tab(self.active_tab));
                return HygieneViewAction::None;
            }
            KeyCode::Esc if !is_repeat => {
                if self.last_error.is_some() {
                    self.last_error = None;
                    return HygieneViewAction::None;
                }
                if self.focus == HygieneFocus::Detail {
                    self.focus = HygieneFocus::Queue;
                }
                return HygieneViewAction::None;
            }
            _ => {}
        }

        if self.active_tab == HygieneTab::Trash {
            return HygieneViewAction::ForwardToTrash;
        }

        match key.code {
            KeyCode::Tab | KeyCode::BackTab => {
                self.focus = self.focus.toggle();
                return HygieneViewAction::None;
            }
            KeyCode::Char('l') | KeyCode::Right if self.focus == HygieneFocus::Queue => {
                self.focus = HygieneFocus::Detail;
                return HygieneViewAction::None;
            }
            KeyCode::Char('h') | KeyCode::Left if self.focus == HygieneFocus::Detail => {
                self.focus = HygieneFocus::Queue;
                return HygieneViewAction::None;
            }
            _ => {}
        }

        let action = match self.active_tab {
            HygieneTab::Conflicts => self.handle_conflicts_key(key, data),
            HygieneTab::Duplicates => self.handle_duplicates_key(key, data),
            HygieneTab::MissingTags => self.handle_missing_tags_key(key, data),
            HygieneTab::Trash => HygieneViewAction::ForwardToTrash,
        };
        self.sync_selection_ids(data);
        action
    }

    fn handle_conflicts_key(&mut self, key: KeyEvent, data: &LibraryData) -> HygieneViewAction {
        let is_repeat = key.kind == KeyEventKind::Repeat;
        let len = data.hygiene_summary.unresolved_conflicts.len();
        if move_cursor(&mut self.conflict_cursor, len, key.code) {
            return HygieneViewAction::None;
        }
        match key.code {
            KeyCode::Enter if !is_repeat && self.focus == HygieneFocus::Queue => {
                self.focus = HygieneFocus::Detail;
                HygieneViewAction::None
            }
            KeyCode::Char('a') if !is_repeat => {
                self.request_conflict_resolution(data, ConflictResolution::AcceptWinner)
            }
            KeyCode::Char('r') if !is_repeat => {
                self.request_conflict_resolution(data, ConflictResolution::RevertToOverwritten)
            }
            _ => HygieneViewAction::None,
        }
    }

    fn request_conflict_resolution(
        &mut self,
        data: &LibraryData,
        action: ConflictResolution,
    ) -> HygieneViewAction {
        let Some(conflict) = data
            .hygiene_summary
            .unresolved_conflicts
            .get(self.conflict_cursor)
        else {
            return HygieneViewAction::Status("No unresolved Sync Conflicts.".to_string());
        };
        if self.busy_req_id.is_some() {
            return HygieneViewAction::Status("Another Hygiene action is in progress.".to_string());
        }
        if action == ConflictResolution::RevertToOverwritten
            && conflict.conflict_kind == ConflictKind::Resurrection
        {
            let msg = "Resurrection conflicts cannot revert — Accept Winner or recover via Trash."
                .to_string();
            self.last_error = Some(msg.clone());
            return HygieneViewAction::Error(msg);
        }
        let label = format!(
            "{} ({})",
            conflict_subject(conflict, data),
            conflict.field_name
        );
        HygieneViewAction::ResolveConflict {
            conflict_id: conflict.conflict_id,
            action,
            label,
        }
    }

    fn handle_duplicates_key(&mut self, key: KeyEvent, data: &LibraryData) -> HygieneViewAction {
        let is_repeat = key.kind == KeyEventKind::Repeat;
        let groups = &data.hygiene_summary.duplicate_groups;
        if self.focus == HygieneFocus::Detail {
            let len = groups
                .get(self.dup_group_cursor)
                .map_or(0, |g| g.tracks.len());
            if move_cursor(&mut self.dup_keep_cursor, len, key.code) {
                return HygieneViewAction::None;
            }
        } else {
            let prev = self.dup_group_cursor;
            if move_cursor(&mut self.dup_group_cursor, groups.len(), key.code) {
                if self.dup_group_cursor != prev {
                    self.dup_keep_cursor = 0;
                }
                return HygieneViewAction::None;
            }
        }

        match key.code {
            KeyCode::Char('J') => {
                if let Some(g) = groups.get(self.dup_group_cursor)
                    && !g.tracks.is_empty()
                {
                    self.dup_keep_cursor = (self.dup_keep_cursor + 1) % g.tracks.len();
                }
                HygieneViewAction::None
            }
            KeyCode::Char('K') => {
                if let Some(g) = groups.get(self.dup_group_cursor)
                    && !g.tracks.is_empty()
                {
                    self.dup_keep_cursor =
                        (self.dup_keep_cursor + g.tracks.len() - 1) % g.tracks.len();
                }
                HygieneViewAction::None
            }
            KeyCode::Enter if !is_repeat && self.focus == HygieneFocus::Queue => {
                self.focus = HygieneFocus::Detail;
                HygieneViewAction::None
            }
            KeyCode::Char('c') if !is_repeat => {
                let Some(group) = groups.get(self.dup_group_cursor) else {
                    return HygieneViewAction::Status("No near-duplicates detected.".to_string());
                };
                if self.busy_req_id.is_some() {
                    return HygieneViewAction::Status(
                        "Another Hygiene action is in progress.".to_string(),
                    );
                }
                let Some(preview) = build_consolidation_preview(group, self.dup_keep_cursor, data)
                else {
                    return HygieneViewAction::Status(
                        "Need at least two Tracks to consolidate.".to_string(),
                    );
                };
                HygieneViewAction::OpenModal(ModalKind::ConfirmConsolidateDuplicates {
                    kept_track_id: preview.kept_track_id,
                    kept_filename: preview.kept_filename,
                    dropped_track_ids: preview.dropped_track_ids,
                    dropped_filenames: preview.dropped_filenames,
                    merged_playlist_count: preview.merged_playlist_count,
                    backfill_fields: preview.backfill_fields,
                    confirm_focused: false, // Safety-critical default: Cancel focused
                })
            }
            KeyCode::Char('n') if !is_repeat => {
                let Some(group) = groups.get(self.dup_group_cursor) else {
                    return HygieneViewAction::Status("No near-duplicates detected.".to_string());
                };
                if self.busy_req_id.is_some() {
                    return HygieneViewAction::Status(
                        "Another Hygiene action is in progress.".to_string(),
                    );
                }
                let Some((track_a, track_b)) = select_ignore_pair(group, self.dup_keep_cursor)
                else {
                    return HygieneViewAction::Status(
                        "Need at least two Tracks to ignore.".to_string(),
                    );
                };
                let label = format!(
                    "{} ↔ {}",
                    track_a.canonical_filename, track_b.canonical_filename
                );
                HygieneViewAction::IgnoreDuplicatePair {
                    track_a_id: track_a.track_id,
                    track_b_id: track_b.track_id,
                    label,
                }
            }
            _ => HygieneViewAction::None,
        }
    }

    fn handle_missing_tags_key(&mut self, key: KeyEvent, data: &LibraryData) -> HygieneViewAction {
        let is_repeat = key.kind == KeyEventKind::Repeat;
        let ordered = ordered_missing_tag_tracks(data);
        if move_cursor(&mut self.missing_cursor, ordered.len(), key.code) {
            return HygieneViewAction::None;
        }
        match key.code {
            KeyCode::Enter if !is_repeat => {
                let Some(item) = ordered.get(self.missing_cursor) else {
                    return HygieneViewAction::Status(
                        "All Tracks have core and extended metadata.".to_string(),
                    );
                };
                let (field, focus_cover_art) = first_missing_editor_target(item);
                HygieneViewAction::JumpToTrackEditor {
                    track_id: item.track_id,
                    field,
                    focus_cover_art,
                }
            }
            _ => HygieneViewAction::None,
        }
    }

    pub fn handle_modal_key(&mut self, modal: &mut ModalKind, key: KeyEvent) -> HygieneViewAction {
        if key.kind == KeyEventKind::Release {
            return HygieneViewAction::None;
        }
        let is_repeat = key.kind == KeyEventKind::Repeat;
        let ModalKind::ConfirmConsolidateDuplicates {
            kept_track_id,
            kept_filename,
            dropped_track_ids,
            confirm_focused,
            ..
        } = modal
        else {
            return HygieneViewAction::None;
        };

        match key.code {
            KeyCode::Esc if !is_repeat => {
                HygieneViewAction::Status("Consolidation cancelled".into())
            }
            KeyCode::Tab
            | KeyCode::BackTab
            | KeyCode::Left
            | KeyCode::Right
            | KeyCode::Char('h')
            | KeyCode::Char('l') => {
                *confirm_focused = !*confirm_focused;
                HygieneViewAction::None
            }
            KeyCode::Enter if !is_repeat => {
                if !*confirm_focused {
                    HygieneViewAction::Status("Consolidation cancelled".into())
                } else {
                    HygieneViewAction::ConsolidateDuplicates {
                        kept_track_id: *kept_track_id,
                        dropped_track_ids: dropped_track_ids.clone(),
                        label: kept_filename.clone(),
                    }
                }
            }
            _ => HygieneViewAction::None,
        }
    }

    pub fn on_conflict_resolved(
        &mut self,
        label: &str,
        action: ConflictResolution,
        result: Result<ResolveConflictResponse, String>,
    ) -> (bool, String) {
        self.clear_busy();
        match result {
            Ok(_) => {
                let verb = match action {
                    ConflictResolution::AcceptWinner => "Accepted winner for",
                    ConflictResolution::RevertToOverwritten => "Reverted overwritten value for",
                };
                let msg = format!("{verb} {label}");
                self.last_error = None;
                self.last_notice = Some(msg.clone());
                (true, msg)
            }
            Err(err) => {
                let msg = format!("Failed resolving {label}: {err}");
                self.last_error = Some(msg.clone());
                (false, msg)
            }
        }
    }

    pub fn on_duplicates_consolidated(
        &mut self,
        label: &str,
        result: Result<ConsolidateDuplicatesResponse, String>,
    ) -> (bool, String) {
        self.clear_busy();
        match result {
            Ok(res) => {
                let mut parts = vec![format!(
                    "Consolidated into {label} ({} dropped)",
                    res.tombstoned_track_ids.len()
                )];
                if !res.merged_playlist_ids.is_empty() {
                    parts.push(format!(
                        "{} Playlists merged",
                        res.merged_playlist_ids.len()
                    ));
                }
                if !res.backfilled_fields.is_empty() {
                    parts.push(format!("filled {}", res.backfilled_fields.join(", ")));
                }
                let msg = parts.join(" · ");
                self.dup_keep_cursor = 0;
                self.selected_dup_keep_track_id = None;
                self.last_error = None;
                self.last_notice = Some(msg.clone());
                (true, msg)
            }
            Err(err) => {
                let msg = format!("Failed consolidating {label}: {err}");
                self.last_error = Some(msg.clone());
                (false, msg)
            }
        }
    }

    pub fn on_duplicate_pair_ignored(
        &mut self,
        label: &str,
        result: Result<DuplicateIgnoreResponse, String>,
    ) -> (bool, String) {
        self.clear_busy();
        match result {
            Ok(_) => {
                let msg = format!("Marked not a duplicate: {label}");
                self.dup_keep_cursor = 0;
                self.selected_dup_keep_track_id = None;
                self.last_error = None;
                self.last_notice = Some(msg.clone());
                (true, msg)
            }
            Err(err) => {
                let msg = format!("Failed saving duplicate ignore: {err}");
                self.last_error = Some(msg.clone());
                (false, msg)
            }
        }
    }
}

fn move_cursor(cursor: &mut usize, len: usize, code: KeyCode) -> bool {
    match code {
        KeyCode::Char('j') | KeyCode::Down => {
            if len > 0 {
                *cursor = (*cursor + 1).min(len - 1);
            }
            true
        }
        KeyCode::Char('k') | KeyCode::Up => {
            *cursor = cursor.saturating_sub(1);
            true
        }
        KeyCode::Char('g') | KeyCode::Home => {
            *cursor = 0;
            true
        }
        KeyCode::Char('G') | KeyCode::End => {
            *cursor = len.saturating_sub(1);
            true
        }
        _ => false,
    }
}

fn clamp_index(cursor: &mut usize, len: usize) {
    if len == 0 {
        *cursor = 0;
    } else if *cursor >= len {
        *cursor = len - 1;
    }
}
