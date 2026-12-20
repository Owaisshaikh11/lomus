mod modals;
mod panels;
mod render;

pub use modals::render_consolidate_modal;
pub use render::{HygieneViewRenderCtx, render_hygiene_view};

use crate::tui::state::{HygieneTab, LibraryData, ModalKind, TrackEditField};
use crate::tui::sync_view::format_bytes_short;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use lomus_core::{
    ConflictKind, ConflictResolution, ConsolidateDuplicatesResponse, DuplicateGroup,
    DuplicateIgnoreResponse, DuplicateMatchReason, DuplicateTrackSummary, MissingTagField,
    MissingTagTrackSummary, ResolveConflictResponse, SyncConflict,
};
use std::collections::BTreeSet;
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

/// Owns View `3` (`Hygiene`) sub-tab, queue/detail cursor, busy, and error state.
#[derive(Debug, Clone, Default)]
pub struct HygieneViewWorkflow {
    pub active_tab: HygieneTab,
    pub focus: HygieneFocus,
    pub conflict_cursor: usize,
    pub dup_group_cursor: usize,
    pub dup_keep_cursor: usize,
    pub missing_cursor: usize,
    pub busy_label: Option<String>,
    pub busy_req_id: Option<u64>,
    pub last_error: Option<String>,
    pub last_notice: Option<String>,
}

/// Computed summary displayed in the duplicate consolidation confirmation modal.
#[derive(Debug, Clone)]
pub(super) struct ConsolidationPreview {
    pub kept_track_id: Uuid,
    pub kept_filename: String,
    pub dropped_track_ids: Vec<Uuid>,
    pub dropped_filenames: Vec<String>,
    pub merged_playlist_count: usize,
    pub backfill_fields: Vec<String>,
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

    pub fn clamp_cursors(&mut self, data: &LibraryData) {
        let h = &data.hygiene_summary;
        clamp_index(&mut self.conflict_cursor, h.unresolved_conflicts.len());
        clamp_index(&mut self.dup_group_cursor, h.duplicate_groups.len());
        let dup_tracks_len = h
            .duplicate_groups
            .get(self.dup_group_cursor)
            .map_or(0, |g| g.tracks.len());
        clamp_index(&mut self.dup_keep_cursor, dup_tracks_len);
        let missing_len =
            h.missing_tags.missing_core_tags.len() + h.missing_tags.incomplete_metadata.len();
        clamp_index(&mut self.missing_cursor, missing_len);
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

        match self.active_tab {
            HygieneTab::Conflicts => self.handle_conflicts_key(key, data),
            HygieneTab::Duplicates => self.handle_duplicates_key(key, data),
            HygieneTab::MissingTags => self.handle_missing_tags_key(key, data),
            HygieneTab::Trash => HygieneViewAction::ForwardToTrash,
        }
    }

    fn handle_conflicts_key(&mut self, key: KeyEvent, data: &LibraryData) -> HygieneViewAction {
        let is_repeat = key.kind == KeyEventKind::Repeat;
        let conflicts = &data.hygiene_summary.unresolved_conflicts;
        match key.code {
            KeyCode::Char('j') | KeyCode::Down if !conflicts.is_empty() => {
                self.conflict_cursor = (self.conflict_cursor + 1).min(conflicts.len() - 1);
                HygieneViewAction::None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.conflict_cursor = self.conflict_cursor.saturating_sub(1);
                HygieneViewAction::None
            }
            KeyCode::Char('g') | KeyCode::Home => {
                self.conflict_cursor = 0;
                HygieneViewAction::None
            }
            KeyCode::Char('G') | KeyCode::End => {
                self.conflict_cursor = conflicts.len().saturating_sub(1);
                HygieneViewAction::None
            }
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
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => {
                if self.focus == HygieneFocus::Detail {
                    if let Some(g) = groups.get(self.dup_group_cursor)
                        && !g.tracks.is_empty()
                    {
                        self.dup_keep_cursor = (self.dup_keep_cursor + 1).min(g.tracks.len() - 1);
                    }
                } else if !groups.is_empty() {
                    let next = (self.dup_group_cursor + 1).min(groups.len() - 1);
                    if next != self.dup_group_cursor {
                        self.dup_group_cursor = next;
                        self.dup_keep_cursor = 0;
                    }
                }
                HygieneViewAction::None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                if self.focus == HygieneFocus::Detail {
                    self.dup_keep_cursor = self.dup_keep_cursor.saturating_sub(1);
                } else {
                    let prev = self.dup_group_cursor.saturating_sub(1);
                    if prev != self.dup_group_cursor {
                        self.dup_group_cursor = prev;
                        self.dup_keep_cursor = 0;
                    }
                }
                HygieneViewAction::None
            }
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
            KeyCode::Char('g') | KeyCode::Home => {
                if self.focus == HygieneFocus::Detail {
                    self.dup_keep_cursor = 0;
                } else {
                    self.dup_group_cursor = 0;
                    self.dup_keep_cursor = 0;
                }
                HygieneViewAction::None
            }
            KeyCode::Char('G') | KeyCode::End => {
                if self.focus == HygieneFocus::Detail {
                    let len = groups
                        .get(self.dup_group_cursor)
                        .map_or(0, |g| g.tracks.len());
                    self.dup_keep_cursor = len.saturating_sub(1);
                } else {
                    self.dup_group_cursor = groups.len().saturating_sub(1);
                    self.dup_keep_cursor = 0;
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
        match key.code {
            KeyCode::Char('j') | KeyCode::Down if !ordered.is_empty() => {
                self.missing_cursor = (self.missing_cursor + 1).min(ordered.len() - 1);
                HygieneViewAction::None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.missing_cursor = self.missing_cursor.saturating_sub(1);
                HygieneViewAction::None
            }
            KeyCode::Char('g') | KeyCode::Home => {
                self.missing_cursor = 0;
                HygieneViewAction::None
            }
            KeyCode::Char('G') | KeyCode::End => {
                self.missing_cursor = ordered.len().saturating_sub(1);
                HygieneViewAction::None
            }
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

fn clamp_index(cursor: &mut usize, len: usize) {
    if len == 0 {
        *cursor = 0;
    } else if *cursor >= len {
        *cursor = len - 1;
    }
}

/// Ordered flat list of missing-tag Tracks: `MissingCoreTags` above `IncompleteMetadata`.
pub(super) fn ordered_missing_tag_tracks(data: &LibraryData) -> Vec<&MissingTagTrackSummary> {
    let audit = &data.hygiene_summary.missing_tags;
    let mut out =
        Vec::with_capacity(audit.missing_core_tags.len() + audit.incomplete_metadata.len());
    out.extend(audit.missing_core_tags.iter());
    out.extend(audit.incomplete_metadata.iter());
    out
}

/// Maps a missing-tag audit item to the first grouped editor target in View `1`.
pub(super) fn first_missing_editor_target(
    item: &MissingTagTrackSummary,
) -> (Option<TrackEditField>, bool) {
    let first = item
        .missing_core_fields
        .first()
        .or_else(|| item.missing_metadata_fields.first());
    match first {
        Some(MissingTagField::Title) => (Some(TrackEditField::Title), false),
        Some(MissingTagField::Artist) => (Some(TrackEditField::Artist), false),
        Some(MissingTagField::Album) => (Some(TrackEditField::Album), false),
        Some(MissingTagField::Genre) => (Some(TrackEditField::Genre), false),
        Some(MissingTagField::Year) => (Some(TrackEditField::Year), false),
        Some(MissingTagField::CoverArt) => (None, true),
        None => (Some(TrackEditField::Title), false),
    }
}

pub(super) fn conflict_kind_badge(kind: ConflictKind) -> &'static str {
    match kind {
        ConflictKind::LwwCollision => "[LWW]",
        ConflictKind::InitialDivergence => "[Initial]",
        ConflictKind::Resurrection => "[Resurr]",
    }
}

pub(super) fn conflict_subject(conflict: &SyncConflict, data: &LibraryData) -> String {
    if let Some(tid) = conflict.track_id
        && let Some(tr) = data.tracks.iter().find(|t| t.track.track_id == tid)
    {
        return tr.track.canonical_filename.clone();
    }
    if let Some(pid) = conflict.playlist_id
        && let Some(p) = data
            .snapshot
            .playlists
            .iter()
            .find(|p| p.playlist_id == pid)
    {
        return p.name.clone();
    }
    let id = conflict.entity_id.to_string();
    format!(
        "{} {}",
        conflict.entity_type.as_str(),
        &id[..id.len().min(8)]
    )
}

pub(super) fn format_conflict_value(
    field_name: &str,
    value: Option<&str>,
    data: &LibraryData,
) -> String {
    let Some(raw) = value else {
        return "(empty)".to_string();
    };
    if raw.trim().is_empty() {
        return "(empty)".to_string();
    }
    if field_name == "cover_art_hash" {
        return format_cover_art_hash_spec(raw, data);
    }
    raw.to_string()
}

fn format_cover_art_hash_spec(hash: &str, data: &LibraryData) -> String {
    if let Some(art) = data.cover_art_by_hash.get(hash) {
        let size = format_bytes_short(art.byte_size);
        let mime = short_mime(&art.mime_type);
        match art.dimensions {
            Some((w, h)) => format!("[{w}×{h} · {mime} · {size}]"),
            None => format!("[{mime} · {size}]"),
        }
    } else {
        let short = &hash[..hash.len().min(10)];
        format!("[cover {short}…]")
    }
}

fn short_mime(mime: &str) -> String {
    let m = mime.trim().to_ascii_lowercase();
    match m.as_str() {
        "image/jpeg" | "image/jpg" => "JPEG".to_string(),
        "image/png" => "PNG".to_string(),
        "image/webp" => "WebP".to_string(),
        _ => m.strip_prefix("image/").unwrap_or(&m).to_ascii_uppercase(),
    }
}

pub(super) fn duplicate_reason_label(reason: DuplicateMatchReason) -> &'static str {
    match reason {
        DuplicateMatchReason::NormalizedTitleArtist => "(Title, Artist) ±3s",
        DuplicateMatchReason::CanonicalFilenameStem => "Filename stem",
    }
}

pub(super) fn missing_field_label(field: MissingTagField) -> &'static str {
    match field {
        MissingTagField::Title => "Title",
        MissingTagField::Artist => "Artist",
        MissingTagField::Album => "Album",
        MissingTagField::Genre => "Genre",
        MissingTagField::Year => "Year",
        MissingTagField::CoverArt => "Cover Art",
    }
}

pub(super) fn format_audio_spec(tr: &DuplicateTrackSummary) -> String {
    let sr = tr
        .sample_rate_hz
        .map(|hz| format!("{:.1} kHz", hz as f64 / 1000.0))
        .unwrap_or_else(|| "—".to_string());
    let br = tr
        .estimated_bitrate_kbps
        .map(|kbps| format!("{kbps} kbps"))
        .unwrap_or_else(|| "—".to_string());
    match tr.bit_depth {
        Some(bits) => format!("{sr}/{bits}-bit · {br}"),
        None => format!("{sr} · {br}"),
    }
}

pub(super) fn format_tag_completeness(tr: &DuplicateTrackSummary) -> String {
    let mut present = 0u8;
    for val in [&tr.title, &tr.artist, &tr.album] {
        if val.as_deref().is_some_and(|s| !s.trim().is_empty()) {
            present += 1;
        }
    }
    format!("{present}/3 core")
}

fn select_ignore_pair(
    group: &DuplicateGroup,
    keep_cursor: usize,
) -> Option<(&DuplicateTrackSummary, &DuplicateTrackSummary)> {
    if group.tracks.len() < 2 {
        return None;
    }
    let idx_a = keep_cursor.min(group.tracks.len() - 1);
    let idx_b = if idx_a == 0 { 1 } else { 0 };
    Some((&group.tracks[idx_a], &group.tracks[idx_b]))
}

pub(super) fn build_consolidation_preview(
    group: &DuplicateGroup,
    keep_cursor: usize,
    data: &LibraryData,
) -> Option<ConsolidationPreview> {
    if group.tracks.len() < 2 {
        return None;
    }
    let idx = keep_cursor.min(group.tracks.len() - 1);
    let kept = &group.tracks[idx];
    let dropped: Vec<&DuplicateTrackSummary> = group
        .tracks
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != idx)
        .map(|(_, t)| t)
        .collect();

    let kept_playlists: BTreeSet<Uuid> = kept
        .playlist_memberships
        .iter()
        .map(|p| p.playlist_id)
        .collect();
    let mut all_playlists = kept_playlists.clone();
    for d in &dropped {
        for p in &d.playlist_memberships {
            all_playlists.insert(p.playlist_id);
        }
    }
    let merged_playlist_count = all_playlists.difference(&kept_playlists).count();

    let kept_row = data
        .tracks
        .iter()
        .find(|r| r.track.track_id == kept.track_id);
    let mut backfill_fields: Vec<String> = Vec::new();
    for field in [
        "title",
        "artist",
        "album",
        "genre",
        "year",
        "cover_art_hash",
    ] {
        let kept_blank = kept_row
            .and_then(|r| r.tag(field))
            .is_none_or(|v| v.trim().is_empty());
        if !kept_blank {
            continue;
        }
        let donor_has = dropped.iter().any(|d| {
            data.tracks
                .iter()
                .find(|r| r.track.track_id == d.track_id)
                .and_then(|r| r.tag(field))
                .is_some_and(|v| !v.trim().is_empty())
        });
        if donor_has {
            backfill_fields.push(if field == "cover_art_hash" {
                "Cover Art".to_string()
            } else {
                field.to_string()
            });
        }
    }

    Some(ConsolidationPreview {
        kept_track_id: kept.track_id,
        kept_filename: kept.canonical_filename.clone(),
        dropped_track_ids: dropped.iter().map(|d| d.track_id).collect(),
        dropped_filenames: dropped
            .iter()
            .map(|d| d.canonical_filename.clone())
            .collect(),
        merged_playlist_count,
        backfill_fields,
    })
}
