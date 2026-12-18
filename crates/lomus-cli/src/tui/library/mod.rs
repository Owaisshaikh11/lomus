pub mod batch;
mod keys;
mod modals;
pub mod render;
pub mod track_editor;

pub use render::render_library_view;

use super::app::TuiBackend;
use super::state::{
    BatchEditorState, Breakpoint, InputMode, LibraryData, LibraryPane, Notice, PlaylistFilterItem,
    TextInput, TrackRow,
};
use batch::batch_action_rows;
use std::collections::HashSet;
use track_editor::track_inspector_rows;
use uuid::Uuid;

/// Side-effect requested by [`LibraryWorkflow`] for [`super::app::TuiApp`] to execute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibraryAction {
    None,
    ReloadLibrary,
    OpenHelp,
    PickCoverArt { track_id: Uuid },
    OpenInPlayer { local_paths: Vec<String> },
    ShowInFolder { local_paths: Vec<String> },
}

/// Shared host references passed into [`LibraryWorkflow`] key and modal handlers.
pub(crate) struct LibraryCtx<'a> {
    pub data: &'a LibraryData,
    pub mode: &'a mut InputMode,
    pub backend: &'a TuiBackend,
    pub notice: &'a mut Option<Notice>,
}

/// Owns View 1 (Library Browser) + Morphing Batch Editor state and key handling.
#[derive(Debug, Clone)]
pub struct LibraryWorkflow {
    pub(super) focus: LibraryPane,
    pub(super) playlist_cursor: usize,
    pub(super) selected_playlist_id: Option<Uuid>,
    pub(super) filter_input: TextInput,
    pub(super) filtered_track_indices: Vec<usize>,
    pub(super) track_cursor: usize,
    pub(super) selected_track_ids: HashSet<Uuid>,
    pub(super) inspector_playlist_cursor: usize,
    pub(super) batch_editor: BatchEditorState,
    pub(super) batch_panel_active: bool,
    pub(super) cover_art_busy: bool,
    pub(super) inspector_footer: Option<Notice>,
}

impl Default for LibraryWorkflow {
    fn default() -> Self {
        Self {
            focus: LibraryPane::Tracks,
            playlist_cursor: 0,
            selected_playlist_id: None,
            filter_input: TextInput::default(),
            filtered_track_indices: Vec::new(),
            track_cursor: 0,
            selected_track_ids: HashSet::new(),
            inspector_playlist_cursor: 0,
            batch_editor: BatchEditorState::default(),
            batch_panel_active: false,
            cover_art_busy: false,
            inspector_footer: None,
        }
    }
}

pub(crate) fn surface_operation_warnings(
    notice: &mut Option<Notice>,
    warnings: &[String],
    ok_msg: String,
) {
    if warnings.is_empty() {
        *notice = Some(Notice::info(ok_msg));
    } else {
        *notice = Some(Notice::warning(warnings.join(" · ")));
    }
}

impl LibraryWorkflow {
    pub fn focus(&self) -> LibraryPane {
        self.focus
    }

    pub fn set_focus(&mut self, focus: LibraryPane) {
        self.focus = focus;
    }

    pub fn track_cursor(&self) -> usize {
        self.track_cursor
    }

    pub fn filtered_track_indices(&self) -> &[usize] {
        &self.filtered_track_indices
    }

    pub fn filter_query(&self) -> &str {
        &self.filter_input.value
    }

    pub fn has_active_filter(&self) -> bool {
        !self.filter_input.value.is_empty()
    }

    pub fn selected_track_ids(&self) -> &HashSet<Uuid> {
        &self.selected_track_ids
    }

    pub fn batch_panel_active(&self) -> bool {
        self.batch_panel_active
    }

    pub fn set_cover_art_busy(&mut self, busy: bool) {
        self.cover_art_busy = busy;
    }

    pub fn is_cover_art_busy(&self) -> bool {
        self.cover_art_busy
    }

    pub fn inspector_footer(&self) -> Option<&Notice> {
        self.inspector_footer.as_ref()
    }

    pub fn set_inspector_footer(&mut self, notice: Option<Notice>) {
        self.inspector_footer = notice;
    }

    pub fn is_batch_mode(&self) -> bool {
        self.batch_panel_active && !self.selected_track_ids.is_empty()
    }

    pub fn selected_tracks<'a>(&self, data: &'a LibraryData) -> Vec<&'a TrackRow> {
        data.tracks
            .iter()
            .filter(|tr| self.selected_track_ids.contains(&tr.track.track_id))
            .collect()
    }

    pub fn focused_track<'a>(&self, data: &'a LibraryData) -> Option<&'a TrackRow> {
        self.filtered_track_indices
            .get(self.track_cursor)
            .and_then(|&idx| data.tracks.get(idx))
    }

    pub fn handle_resize(&mut self, breakpoint: Breakpoint) {
        if breakpoint == Breakpoint::Medium && self.focus == LibraryPane::Inspector {
            self.focus = LibraryPane::Tracks;
        }
    }

    pub fn apply_library_data(&mut self, data: &LibraryData, prev_track_id: Option<Uuid>) {
        let prev_playlist_id = self.selected_playlist_id;

        if let Some(pid) = prev_playlist_id {
            if let Some(idx) = data.playlists.iter().position(|item| {
                matches!(item, PlaylistFilterItem::Playlist { playlist, .. } if playlist.playlist_id == pid)
            }) {
                self.playlist_cursor = idx;
                self.selected_playlist_id = Some(pid);
            } else {
                self.playlist_cursor = 0;
                self.selected_playlist_id = None;
            }
        } else {
            self.playlist_cursor = 0;
        }

        let valid_tracks: HashSet<Uuid> = data.tracks.iter().map(|t| t.track.track_id).collect();
        self.selected_track_ids
            .retain(|id| valid_tracks.contains(id));
        if self.selected_track_ids.is_empty() {
            self.batch_panel_active = false;
            self.batch_editor.reset();
        } else if self.selected_track_ids.len() >= 2 {
            self.batch_panel_active = true;
        }

        let inspector_row_count = track_inspector_rows(data).len();
        if inspector_row_count == 0 {
            self.inspector_playlist_cursor = 0;
        } else {
            self.inspector_playlist_cursor =
                self.inspector_playlist_cursor.min(inspector_row_count - 1);
        }

        self.recompute_filtered_tracks(data, prev_track_id);
    }

    pub fn recompute_filtered_tracks(
        &mut self,
        data: &LibraryData,
        preserve_track_id: Option<Uuid>,
    ) {
        let query = self.filter_input.value.trim().to_lowercase();
        let pid_filter = self.selected_playlist_id;

        self.filtered_track_indices = data
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, tr)| {
                if let Some(pid) = pid_filter
                    && !tr.playlist_ids.contains(&pid)
                {
                    return false;
                }
                if query.is_empty() {
                    return true;
                }
                tr.track.canonical_filename.to_lowercase().contains(&query)
                    || tr
                        .tag("title")
                        .is_some_and(|v| v.to_lowercase().contains(&query))
                    || tr
                        .tag("artist")
                        .is_some_and(|v| v.to_lowercase().contains(&query))
                    || tr
                        .tag("album")
                        .is_some_and(|v| v.to_lowercase().contains(&query))
                    || tr
                        .playlist_names
                        .iter()
                        .any(|n| n.to_lowercase().contains(&query))
            })
            .map(|(i, _)| i)
            .collect();

        if self.filtered_track_indices.is_empty() {
            self.track_cursor = 0;
            return;
        }

        if let Some(tid) = preserve_track_id
            && let Some(pos) = self
                .filtered_track_indices
                .iter()
                .position(|&idx| data.tracks[idx].track.track_id == tid)
        {
            self.track_cursor = pos;
            return;
        }

        self.track_cursor = self
            .track_cursor
            .min(self.filtered_track_indices.len().saturating_sub(1));
    }

    pub(super) fn cycle_focus(&mut self, breakpoint: Breakpoint, forward: bool) {
        let order: &[LibraryPane] = match breakpoint {
            Breakpoint::Wide | Breakpoint::Narrow => &[
                LibraryPane::Playlists,
                LibraryPane::Tracks,
                LibraryPane::Inspector,
            ],
            Breakpoint::Medium => &[LibraryPane::Playlists, LibraryPane::Tracks],
            Breakpoint::TooSmall => &[LibraryPane::Tracks],
        };
        let pos = order.iter().position(|&p| p == self.focus).unwrap_or(0);
        let next = if forward {
            (pos + 1) % order.len()
        } else {
            (pos + order.len() - 1) % order.len()
        };
        self.focus = order[next];
    }

    pub(super) fn move_cursor(&mut self, data: &LibraryData, delta: isize) {
        match self.focus {
            LibraryPane::Playlists => self.move_playlist_cursor(data, delta),
            LibraryPane::Tracks => self.move_track_cursor(delta),
            LibraryPane::Inspector => self.move_inspector_cursor(data, delta),
        }
    }

    pub(super) fn jump_cursor(&mut self, data: &LibraryData, top: bool) {
        match self.focus {
            LibraryPane::Playlists => {
                if !data.playlists.is_empty() {
                    let target = if top { 0 } else { data.playlists.len() - 1 };
                    self.set_playlist_cursor(data, target);
                }
            }
            LibraryPane::Tracks => {
                if !self.filtered_track_indices.is_empty() {
                    self.track_cursor = if top {
                        0
                    } else {
                        self.filtered_track_indices.len() - 1
                    };
                }
            }
            LibraryPane::Inspector => {
                let len = self.inspector_row_count(data);
                if len > 0 {
                    let target = if top { 0 } else { len - 1 };
                    self.set_inspector_cursor(target);
                }
            }
        }
    }

    pub(super) fn move_playlist_cursor(&mut self, data: &LibraryData, delta: isize) {
        let len = data.playlists.len();
        if len == 0 {
            return;
        }
        let next = (self.playlist_cursor as isize + delta).clamp(0, len as isize - 1) as usize;
        self.set_playlist_cursor(data, next);
    }

    fn set_playlist_cursor(&mut self, data: &LibraryData, idx: usize) {
        self.playlist_cursor = idx;
        self.selected_playlist_id = match data.playlists.get(idx) {
            Some(PlaylistFilterItem::Playlist { playlist, .. }) => Some(playlist.playlist_id),
            _ => None,
        };
        self.track_cursor = 0;
        self.recompute_filtered_tracks(data, None);
    }

    fn move_track_cursor(&mut self, delta: isize) {
        let len = self.filtered_track_indices.len();
        if len == 0 {
            return;
        }
        self.track_cursor =
            (self.track_cursor as isize + delta).clamp(0, len as isize - 1) as usize;
    }

    pub(super) fn move_inspector_cursor(&mut self, data: &LibraryData, delta: isize) {
        let len = self.inspector_row_count(data);
        if len == 0 {
            return;
        }
        let current = self.inspector_cursor();
        let next = (current as isize + delta).clamp(0, len as isize - 1) as usize;
        self.set_inspector_cursor(next);
    }

    fn inspector_row_count(&self, data: &LibraryData) -> usize {
        if self.is_batch_mode() {
            batch_action_rows(data).len()
        } else {
            track_inspector_rows(data).len()
        }
    }

    fn inspector_cursor(&self) -> usize {
        if self.is_batch_mode() {
            self.batch_editor.cursor
        } else {
            self.inspector_playlist_cursor
        }
    }

    fn set_inspector_cursor(&mut self, idx: usize) {
        if self.is_batch_mode() {
            self.batch_editor.cursor = idx;
        } else {
            self.inspector_playlist_cursor = idx;
        }
    }
}
