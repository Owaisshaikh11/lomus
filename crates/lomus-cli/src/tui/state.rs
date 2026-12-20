use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use lomus_core::{
    HygieneSummary, LibrarySnapshot, PendingFsOp, Playlist, SeedReconcileSummary, SyncMode, Track,
    sanitize_canonical_filename, sanitize_playlist_name,
};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use uuid::Uuid;

/// Top-level workspace views (`1`..`4` in the Desktop TUI shell).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveView {
    Library = 1,
    SyncAndServe = 2,
    Hygiene = 3,
    DevicesAndTrash = 4,
}

impl ActiveView {
    pub fn from_digit(ch: char) -> Option<Self> {
        match ch {
            '1' => Some(Self::Library),
            '2' => Some(Self::SyncAndServe),
            '3' => Some(Self::Hygiene),
            '4' => Some(Self::DevicesAndTrash),
            _ => None,
        }
    }

    pub fn label(self, bp: Breakpoint, hygiene_count: usize) -> String {
        if bp == Breakpoint::Narrow {
            match self {
                Self::Library => "[1] Lib".to_string(),
                Self::SyncAndServe => "[2] Sync".to_string(),
                Self::Hygiene => format!("[3] Hyg({hygiene_count})"),
                Self::DevicesAndTrash => "[4] Dev".to_string(),
            }
        } else {
            match self {
                Self::Library => "[1] Library".to_string(),
                Self::SyncAndServe => "[2] Sync".to_string(),
                Self::Hygiene => format!("[3] Hygiene({hygiene_count})"),
                Self::DevicesAndTrash => "[4] Devices".to_string(),
            }
        }
    }
}

/// Sub-tabs inside View `3` (`Hygiene`), targeted directly by View `2` jump links.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HygieneTab {
    #[default]
    Conflicts,
    Duplicates,
    MissingTags,
    Trash,
}

impl HygieneTab {
    pub fn label(self) -> &'static str {
        match self {
            Self::Conflicts => "Conflicts",
            Self::Duplicates => "Duplicates",
            Self::MissingTags => "Missing Tags",
            Self::Trash => "Trash",
        }
    }
}

/// Terminal width/height responsive breakpoint (`DESIGN.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Breakpoint {
    Wide,
    Medium,
    Narrow,
    TooSmall,
}

impl Breakpoint {
    pub fn from_size(width: u16, height: u16) -> Self {
        if width < 40 || height < 12 {
            Self::TooSmall
        } else if width >= 120 {
            Self::Wide
        } else if width >= 80 {
            Self::Medium
        } else {
            Self::Narrow
        }
    }
}

/// Pane focus inside View 1 (Library Browser).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryPane {
    Playlists,
    Tracks,
    Inspector,
}

/// Playlist list item: synthetic `AllTracks` sentinel at index 0, then custom Playlists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaylistFilterItem {
    AllTracks {
        track_count: usize,
    },
    Playlist {
        playlist: Playlist,
        track_count: usize,
    },
}

/// Pre-computed Cover Art metadata displayed in the Track Inspector without image protocols.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverArtSummary {
    pub art_hash: String,
    pub mime_type: String,
    pub byte_size: i64,
    pub dimensions: Option<(u32, u32)>,
}

/// Denormalized Track row rendered in View 1 Tracks pane & Inspector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackRow {
    pub track: Track,
    pub playlist_ids: BTreeSet<Uuid>,
    pub playlist_names: Vec<String>,
    pub tags: HashMap<String, String>,
    pub local_paths: Vec<String>,
    pub cover_art_hash: Option<String>,
    pub cover_art: Option<CoverArtSummary>,
}

impl TrackRow {
    pub fn tag(&self, field: &str) -> Option<&str> {
        self.tags.get(field).map(String::as_str)
    }
}

/// Editable text buffer supporting cursor insertion and backspace.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TextInput {
    pub value: String,
    pub cursor: usize,
}

impl TextInput {
    pub fn new(initial: impl Into<String>) -> Self {
        let value = initial.into();
        let cursor = value.len();
        Self { value, cursor }
    }

    pub fn insert_char(&mut self, ch: char) {
        self.value.insert(self.cursor, ch);
        self.cursor += ch.len_utf8();
    }

    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        if let Some((idx, _)) = self.value[..self.cursor].char_indices().next_back() {
            self.value.remove(idx);
            self.cursor = idx;
        }
    }

    pub fn delete(&mut self) {
        if self.cursor >= self.value.len() {
            return;
        }
        self.value.remove(self.cursor);
    }

    pub fn move_left(&mut self) {
        if let Some((idx, _)) = self.value[..self.cursor].char_indices().next_back() {
            self.cursor = idx;
        }
    }

    pub fn move_right(&mut self) {
        if let Some(ch) = self.value[self.cursor..].chars().next() {
            self.cursor += ch.len_utf8();
        }
    }

    pub fn home(&mut self) {
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.cursor = self.value.len();
    }

    pub fn clear(&mut self) {
        self.value.clear();
        self.cursor = 0;
    }

    /// Processes standard single-line editing keys (`Backspace`/`Delete`/`Left`/`Right`/`Home`/`End`/text).
    pub fn handle_key(&mut self, key: KeyEvent) -> TextInputKeyOutcome {
        match key.code {
            KeyCode::Backspace => {
                self.backspace();
                TextInputKeyOutcome::Edited
            }
            KeyCode::Delete => {
                self.delete();
                TextInputKeyOutcome::Edited
            }
            KeyCode::Left => {
                self.move_left();
                TextInputKeyOutcome::MovedCursor
            }
            KeyCode::Right => {
                self.move_right();
                TextInputKeyOutcome::MovedCursor
            }
            KeyCode::Home => {
                self.home();
                TextInputKeyOutcome::MovedCursor
            }
            KeyCode::End => {
                self.end();
                TextInputKeyOutcome::MovedCursor
            }
            KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.insert_char(ch);
                TextInputKeyOutcome::Edited
            }
            _ => TextInputKeyOutcome::Ignored,
        }
    }
}

/// Outcome of handling a key event in [`TextInput::handle_key`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextInputKeyOutcome {
    Ignored,
    MovedCursor,
    Edited,
}

/// Notice banner severity for the global shell notice strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeSeverity {
    Info,
    Warning,
    Error,
}

/// Global shell notice banner message and severity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub severity: NoticeSeverity,
}

impl Notice {
    pub fn info(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            severity: NoticeSeverity::Info,
        }
    }

    pub fn warning(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            severity: NoticeSeverity::Warning,
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            severity: NoticeSeverity::Error,
        }
    }
}

/// Active batch tag field edited inline inside the Morphing Batch Editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BatchTagField {
    Artist,
    Album,
    Genre,
    Year,
    Rating,
}

impl BatchTagField {
    pub const ALL: [Self; 5] = [
        Self::Artist,
        Self::Album,
        Self::Genre,
        Self::Year,
        Self::Rating,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Artist => "artist",
            Self::Album => "album",
            Self::Genre => "genre",
            Self::Year => "year",
            Self::Rating => "rating",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Artist => "Artist",
            Self::Album => "Album",
            Self::Genre => "Genre",
            Self::Year => "Year",
            Self::Rating => "Rating",
        }
    }
}

/// Tri-state summary across multi-selected Tracks for a tag field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SharedTagState {
    Empty,
    Uniform(String),
    Mixed,
}

/// Tri-state membership across multi-selected Tracks for a Playlist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriState {
    Off,
    Mixed,
    On,
}

impl TriState {
    pub fn next_toggle(self) -> Self {
        match self {
            Self::Off | Self::Mixed => Self::On,
            Self::On => Self::Off,
        }
    }
}

/// Pending edits built inside the Morphing Batch Editor before `Apply`.
#[derive(Debug, Clone, Default)]
pub struct BatchEditorState {
    pub membership_overrides: HashMap<Uuid, bool>,
    pub tag_overrides: HashMap<BatchTagField, Option<String>>,
    pub cursor: usize,
}

impl BatchEditorState {
    pub fn reset(&mut self) {
        self.membership_overrides.clear();
        self.tag_overrides.clear();
        self.cursor = 0;
    }

    pub fn has_pending_changes(&self) -> bool {
        !self.membership_overrides.is_empty() || !self.tag_overrides.is_empty()
    }
}

/// Inline field edit session (batch tag value or filter).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchFieldEditState {
    pub field: BatchTagField,
    pub input: TextInput,
    pub error: Option<String>,
    pub from_drawer: bool,
}

/// Focusable controls inside Onboarding Stage 2 form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnboardingFormField {
    ServerUrl,
    SecretOrCode,
    DeviceName,
    Platform,
    LibraryRoot,
    Submit,
    Back,
}

/// Active text-edit session for a Stage 2 Onboarding form field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnboardingFieldEditState {
    pub field: OnboardingFormField,
    pub input: TextInput,
}

/// Active modal dialog isolated from background navigation/shortcuts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModalKind {
    Help {
        scroll: u16,
    },
    CreatePlaylist {
        input: TextInput,
        error: Option<String>,
    },
    RenamePlaylist {
        playlist_id: Uuid,
        original_name: String,
        input: TextInput,
        error: Option<String>,
    },
    ConfirmTombstonePlaylist {
        playlist_id: Uuid,
        playlist_name: String,
        membership_count: usize,
        orphan_count: usize,
        confirm_focused: bool,
    },
    ConfirmBatchTombstone {
        track_ids: Vec<Uuid>,
        confirm_focused: bool,
    },
    ConfirmSeedReconcile {
        summary: SeedReconcileSummary,
        confirm_focused: bool,
    },
    ConfirmCancelSync {
        confirm_focused: bool,
    },
    PairDeviceQr,
    ConfirmRevokeDevice {
        device_id: Uuid,
        device_name: String,
        platform: String,
        confirm_focused: bool,
    },
    ConfirmPurgeTrash {
        track_id: Uuid,
        filename: String,
        original_playlist: String,
        byte_size: i64,
        confirm_focused: bool,
    },
    RestoreTrashPlaylistPicker {
        track_id: Uuid,
        filename: String,
        original_playlist: String,
        cursor: usize,
        selected_playlist_ids: Vec<Uuid>,
        confirm_focused: bool,
    },
    ConfirmConsolidateDuplicates {
        kept_track_id: Uuid,
        kept_filename: String,
        dropped_track_ids: Vec<Uuid>,
        dropped_filenames: Vec<String>,
        merged_playlist_count: usize,
        backfill_fields: Vec<String>,
        confirm_focused: bool,
    },
    NarrowPlaylistDrawer,
    DetailDrawer,
}

/// Editable single-Track inspector fields covering Catalog-only fields, embedded tags, and filename.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrackEditField {
    Rating,
    Notes,
    Title,
    Artist,
    Album,
    Genre,
    Year,
    CanonicalFilename,
}

impl TrackEditField {
    pub const ALL: [Self; 8] = [
        Self::Rating,
        Self::Notes,
        Self::Title,
        Self::Artist,
        Self::Album,
        Self::Genre,
        Self::Year,
        Self::CanonicalFilename,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Rating => "rating",
            Self::Notes => "notes",
            Self::Title => "title",
            Self::Artist => "artist",
            Self::Album => "album",
            Self::Genre => "genre",
            Self::Year => "year",
            Self::CanonicalFilename => "canonical_filename",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Rating => "Rating",
            Self::Notes => "Notes",
            Self::Title => "Title",
            Self::Artist => "Artist",
            Self::Album => "Album",
            Self::Genre => "Genre",
            Self::Year => "Year",
            Self::CanonicalFilename => "Filename",
        }
    }

    pub fn is_rating(self) -> bool {
        self == Self::Rating
    }

    pub fn is_filename(self) -> bool {
        self == Self::CanonicalFilename
    }
}

/// Inline field edit session for a single Track in the grouped Track Inspector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackFieldEditState {
    pub track_id: Uuid,
    pub field: TrackEditField,
    pub input: TextInput,
    pub error: Option<String>,
    pub from_drawer: bool,
}

/// Strict input-mode grammar (`DESIGN.md` Interaction Architecture).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputMode {
    Browse,
    Filter,
    EditField(BatchFieldEditState),
    EditTrackField(TrackFieldEditState),
    OnboardingEdit(OnboardingFieldEditState),
    ModalOverlay(ModalKind),
}

impl InputMode {
    pub fn footer_pill(&self) -> &'static str {
        match self {
            Self::Browse => "[NORMAL]",
            Self::Filter => "[FILTER]",
            Self::EditField(_) | Self::EditTrackField(_) | Self::OnboardingEdit(_) => "[EDIT]",
            Self::ModalOverlay(_) => "[MODAL]",
        }
    }
}

/// Aggregated read-only state loaded from `LocalStore`.
#[derive(Debug, Clone, Default)]
pub struct LibraryData {
    pub initialized: bool,
    pub device_id: Option<Uuid>,
    pub server_url: Option<String>,
    pub library_root: Option<PathBuf>,
    pub sync_mode: SyncMode,
    pub last_pulled_seq: i64,
    pub pending_outbox_count: usize,
    pub pending_fs_ops_count: usize,
    pub pending_fs_ops: Vec<PendingFsOp>,
    pub local_trash_count: usize,
    pub hygiene_summary: HygieneSummary,
    pub snapshot: LibrarySnapshot,
    pub playlists: Vec<PlaylistFilterItem>,
    pub tracks: Vec<TrackRow>,
    pub cover_art_by_hash: HashMap<String, CoverArtSummary>,
}

/// Structured snapshot inputs consumed by [`LibraryData::from_parts`].
pub struct LibraryDataParts<'a> {
    pub initialized: bool,
    pub device_id: Option<Uuid>,
    pub server_url: Option<String>,
    pub library_root: Option<PathBuf>,
    pub sync_mode: SyncMode,
    pub last_pulled_seq: i64,
    pub pending_outbox_count: usize,
    pub pending_fs_ops_count: usize,
    pub pending_fs_ops: Vec<PendingFsOp>,
    pub local_trash_count: usize,
    pub hygiene_summary: HygieneSummary,
    pub snapshot: LibrarySnapshot,
    pub local_files: &'a [lomus_core::LocalFileRecord],
    pub cover_art_dimensions: HashMap<String, (u32, u32)>,
}

impl LibraryData {
    pub fn from_parts(parts: LibraryDataParts<'_>) -> Self {
        let LibraryDataParts {
            initialized,
            device_id,
            server_url,
            library_root,
            sync_mode,
            last_pulled_seq,
            pending_outbox_count,
            pending_fs_ops_count,
            pending_fs_ops,
            local_trash_count,
            hygiene_summary,
            snapshot,
            local_files,
            cover_art_dimensions,
        } = parts;
        let cover_art_by_hash: HashMap<String, CoverArtSummary> = snapshot
            .cover_art_blobs
            .iter()
            .map(|blob| {
                (
                    blob.art_hash.clone(),
                    CoverArtSummary {
                        art_hash: blob.art_hash.clone(),
                        mime_type: blob.mime_type.clone(),
                        byte_size: blob.byte_size,
                        dimensions: cover_art_dimensions.get(&blob.art_hash).copied(),
                    },
                )
            })
            .collect();
        let mut playlist_names_by_id: HashMap<Uuid, String> = HashMap::new();
        for p in &snapshot.playlists {
            playlist_names_by_id.insert(p.playlist_id, p.name.clone());
        }

        let mut memberships_by_track: HashMap<Uuid, BTreeSet<Uuid>> = HashMap::new();
        let mut counts_by_playlist: HashMap<Uuid, usize> = HashMap::new();
        for m in &snapshot.memberships {
            memberships_by_track
                .entry(m.track_id)
                .or_default()
                .insert(m.playlist_id);
            *counts_by_playlist.entry(m.playlist_id).or_insert(0) += 1;
        }

        let mut tags_by_track: HashMap<Uuid, HashMap<String, String>> = HashMap::new();
        for tag in &snapshot.track_tags {
            if let Some(ref val) = tag.field_value {
                tags_by_track
                    .entry(tag.track_id)
                    .or_default()
                    .insert(tag.field_name.clone(), val.clone());
            }
        }

        let mut files_by_stream: HashMap<(String, String), Vec<String>> = HashMap::new();
        for lf in local_files {
            files_by_stream
                .entry((lf.codec.clone(), lf.stream_hash.clone()))
                .or_default()
                .push(lf.relative_path.clone());
        }
        for paths in files_by_stream.values_mut() {
            paths.sort();
        }

        let mut playlist_items = Vec::with_capacity(snapshot.playlists.len() + 1);
        playlist_items.push(PlaylistFilterItem::AllTracks {
            track_count: snapshot.tracks.len(),
        });
        for p in &snapshot.playlists {
            let track_count = counts_by_playlist.get(&p.playlist_id).copied().unwrap_or(0);
            playlist_items.push(PlaylistFilterItem::Playlist {
                playlist: p.clone(),
                track_count,
            });
        }

        let tracks = snapshot
            .tracks
            .iter()
            .map(|t| {
                let playlist_ids = memberships_by_track.remove(&t.track_id).unwrap_or_default();
                let mut playlist_names: Vec<String> = playlist_ids
                    .iter()
                    .filter_map(|pid| playlist_names_by_id.get(pid).cloned())
                    .collect();
                playlist_names.sort_by_key(|n| n.to_lowercase());
                let tags = tags_by_track.remove(&t.track_id).unwrap_or_default();
                let cover_art_hash = tags.get("cover_art_hash").cloned();
                let cover_art = cover_art_hash.as_deref().map(|hash| {
                    cover_art_by_hash
                        .get(hash)
                        .cloned()
                        .unwrap_or_else(|| CoverArtSummary {
                            art_hash: hash.to_string(),
                            mime_type: "unknown".to_string(),
                            byte_size: 0,
                            dimensions: cover_art_dimensions.get(hash).copied(),
                        })
                });
                let local_paths = files_by_stream
                    .get(&(t.codec.clone(), t.stream_hash.clone()))
                    .cloned()
                    .unwrap_or_default();
                TrackRow {
                    track: t.clone(),
                    playlist_ids,
                    playlist_names,
                    tags,
                    local_paths,
                    cover_art_hash,
                    cover_art,
                }
            })
            .collect();

        Self {
            initialized,
            device_id,
            server_url,
            library_root,
            sync_mode,
            last_pulled_seq,
            pending_outbox_count,
            pending_fs_ops_count,
            pending_fs_ops,
            local_trash_count,
            hygiene_summary,
            snapshot,
            playlists: playlist_items,
            tracks,
            cover_art_by_hash,
        }
    }

    /// Total unresolved hygiene items shown in the top status bar (`Hygiene(N)`).
    pub fn hygiene_issue_count(&self) -> usize {
        self.hygiene_summary.unresolved_conflicts.len()
            + self.hygiene_summary.duplicate_groups.len()
            + self.hygiene_summary.missing_tags.missing_core_tags.len()
    }
}

/// Computes live 64B sanitization preview for a Playlist name input.
pub fn preview_playlist_sanitization(raw: &str) -> (String, usize) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (String::new(), 0);
    }
    let clean = sanitize_playlist_name(trimmed);
    let bytes = clean.len();
    (clean, bytes)
}

/// Computes live 180B cross-OS sanitization preview for a Track Canonical Filename input.
pub fn preview_canonical_filename_sanitization(raw: &str) -> (String, usize, bool) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (String::new(), 0, false);
    }
    let clean = sanitize_canonical_filename(trimmed);
    let changed = clean != trimmed;
    let bytes = clean.len();
    (clean, bytes, changed)
}
