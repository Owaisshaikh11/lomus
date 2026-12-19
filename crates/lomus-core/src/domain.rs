use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Valid field names stored in `track_tags`.
pub const ALL_TRACK_TAG_FIELDS: &[&str] = &[
    "title",
    "artist",
    "album",
    "album_artist",
    "track_number",
    "disc_number",
    "year",
    "genre",
    "isrc",
    "cover_art_hash",
    "rating",
    "notes",
];

/// Synchronized **Track** metadata in the **Catalog**.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    pub track_id: Uuid,
    pub codec: String,
    pub stream_hash: String,
    pub byte_size: i64,
    pub duration_ms: Option<i64>,
    pub sample_rate_hz: Option<i32>,
    pub channels: Option<i16>,
    pub bit_depth: Option<i16>,
    pub canonical_filename: String,
    pub filename_edited_at: DateTime<Utc>,
    pub filename_edited_by: Uuid,
    pub blob_state: String,
    pub date_added: DateTime<Utc>,
    pub version: i64,
    pub deleted_at: Option<DateTime<Utc>>,
    pub deleted_by: Option<Uuid>,
}

/// Per-field **Track** tag or **Catalog**-only annotation (`rating`, `notes`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackTag {
    pub track_id: Uuid,
    pub field_name: String,
    pub field_value: Option<String>,
    pub edited_at: DateTime<Utc>,
    pub edited_by: Uuid,
    pub version: i64,
}

/// Content-addressed `Cover Art` metadata record in the **Catalog**.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoverArtBlob {
    pub art_hash: String,
    pub mime_type: String,
    pub byte_size: i64,
    pub r2_key: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// Synchronized flat **Playlist** metadata in the **Catalog**.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Playlist {
    pub playlist_id: Uuid,
    pub name: String,
    pub name_edited_at: DateTime<Utc>,
    pub name_edited_by: Uuid,
    pub version: i64,
    pub deleted_at: Option<DateTime<Utc>>,
    pub deleted_by: Option<Uuid>,
}

/// Association placing a **Track** inside a **Playlist**.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistMembership {
    pub playlist_id: Uuid,
    pub track_id: Uuid,
    pub added_at: DateTime<Utc>,
    pub added_by: Uuid,
    pub version: i64,
    pub deleted_at: Option<DateTime<Utc>>,
    pub deleted_by: Option<Uuid>,
}

/// Locally indexed audio file under `<Library Root>/<Playlist>/<Track>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalFileRecord {
    pub relative_path: String,
    pub playlist_name: String,
    pub filename: String,
    pub file_size: i64,
    pub mtime_ns: i64,
    pub codec: String,
    pub stream_hash: String,
    pub track_id: Option<Uuid>,
    pub last_tags_digest: String,
    pub last_seen_scan_id: i64,
}

/// Default maximum server-time clock-skew window (seconds) for clamping incoming `edited_at`.
pub const DEFAULT_MAX_CLOCK_SKEW_SECS: i64 = 300;

/// Retention period (days) for resolved `sync_conflicts` entries before pruning.
pub const CONFLICT_PRUNE_DAYS: i64 = 30;

/// Retention period (days) for quarantined files in `<Library Root>/.lomus/trash/`.
pub const TRASH_RETENTION_DAYS: i64 = 30;

/// Locally quarantined audio file moved into `<Library Root>/.lomus/trash/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalTrashEntry {
    pub trash_id: i64,
    pub track_id: Uuid,
    pub codec: String,
    pub stream_hash: String,
    pub original_relative_path: String,
    pub trash_relative_path: String,
    pub byte_size: i64,
    pub trashed_at: DateTime<Utc>,
}

/// Entity kind carried by `sync_outbox` and `catalog_changelog`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogEntityType {
    Playlist,
    Track,
    PlaylistMembership,
    TrackTag,
    CoverArt,
    SyncConflict,
    DuplicateIgnore,
}

/// User-selectable blob transport policy during Phase 5 sync (ADR-0002).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SyncMode {
    /// Try LAN P2P first, falling back to Cloudflare R2 presigned staging when holders are offline.
    #[default]
    Auto,
    /// Only transfer blobs over LAN P2P / Tailscale; never upload to or download from R2.
    LocalOnly,
    /// Only stage to and download from R2 presigned URLs; skip LAN P2P discovery and transfers.
    CloudOnly,
}

impl SyncMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::LocalOnly => "local-only",
            Self::CloudOnly => "cloud-only",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "local-only" | "local_only" => Some(Self::LocalOnly),
            "cloud-only" | "cloud_only" => Some(Self::CloudOnly),
            _ => None,
        }
    }
}

/// Blob kind transferred over LAN P2P or R2 staging and tracked in `blob_deliveries` / `pending_downloads`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlobKind {
    Track,
    CoverArt,
}

impl BlobKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Track => "track",
            Self::CoverArt => "cover_art",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "track" => Some(Self::Track),
            "cover_art" => Some(Self::CoverArt),
            _ => None,
        }
    }
}

/// Per-**Device** delivery state tracked in Postgres `blob_deliveries`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlobDeliveryState {
    Pending,
    Delivered,
    NotNeeded,
}

impl BlobDeliveryState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Delivered => "delivered",
            Self::NotNeeded => "not_needed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "delivered" => Some(Self::Delivered),
            "not_needed" => Some(Self::NotNeeded),
            _ => None,
        }
    }
}

/// Resumable `.part` download tracked in local SQLite `pending_downloads`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingDownload {
    pub blob_kind: BlobKind,
    pub blob_id: String,
    pub expected_hash: String,
    pub codec: Option<String>,
    pub total_bytes: Option<i64>,
    pub downloaded_bytes: i64,
    pub part_path: String,
    pub last_error: Option<String>,
    pub updated_at: DateTime<Utc>,
}

impl CatalogEntityType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Playlist => "playlist",
            Self::Track => "track",
            Self::PlaylistMembership => "playlist_membership",
            Self::TrackTag => "track_tag",
            Self::CoverArt => "cover_art",
            Self::SyncConflict => "sync_conflict",
            Self::DuplicateIgnore => "duplicate_ignore",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "playlist" => Some(Self::Playlist),
            "track" => Some(Self::Track),
            "playlist_membership" => Some(Self::PlaylistMembership),
            "track_tag" => Some(Self::TrackTag),
            "cover_art" => Some(Self::CoverArt),
            "sync_conflict" => Some(Self::SyncConflict),
            "duplicate_ignore" => Some(Self::DuplicateIgnore),
            _ => None,
        }
    }
}

/// Origin kind for a logged **Sync Conflict** (`sync_conflicts.conflict_kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictKind {
    LwwCollision,
    InitialDivergence,
    Resurrection,
}

impl ConflictKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LwwCollision => "lww_collision",
            Self::InitialDivergence => "initial_divergence",
            Self::Resurrection => "resurrection",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "lww_collision" => Some(Self::LwwCollision),
            "initial_divergence" => Some(Self::InitialDivergence),
            "resurrection" => Some(Self::Resurrection),
            _ => None,
        }
    }
}

/// User-selected resolution action for a **Sync Conflict**.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictResolution {
    AcceptWinner,
    RevertToOverwritten,
}

impl ConflictResolution {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AcceptWinner => "accept_winner",
            Self::RevertToOverwritten => "revert_to_overwritten",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "accept_winner" => Some(Self::AcceptWinner),
            "revert_to_overwritten" => Some(Self::RevertToOverwritten),
            _ => None,
        }
    }
}

/// Audit record for an LWW overwrite or initial multi-copy tag divergence (`sync_conflicts`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncConflict {
    pub conflict_id: Uuid,
    pub conflict_kind: ConflictKind,
    pub entity_type: CatalogEntityType,
    pub entity_id: String,
    pub track_id: Option<Uuid>,
    pub playlist_id: Option<Uuid>,
    pub field_name: String,
    pub winning_value: Option<String>,
    pub winning_edited_at: Option<DateTime<Utc>>,
    pub winning_device_id: Option<Uuid>,
    pub losing_value: Option<String>,
    pub losing_edited_at: Option<DateTime<Utc>>,
    pub losing_device_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub resolution: Option<ConflictResolution>,
    pub resolved_by: Option<Uuid>,
}

/// Synced `"Not a Duplicate"` dismissal pair (`duplicate_ignores`) enforcing `track_a_id < track_b_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateIgnore {
    pub track_a_id: Uuid,
    pub track_b_id: Uuid,
    pub created_at: DateTime<Utc>,
}

impl DuplicateIgnore {
    /// Returns `(min, max)` when the two **Track** IDs are distinct, or an error when equal.
    pub fn canonical_pair(a: Uuid, b: Uuid) -> Result<(Uuid, Uuid), crate::error::CoreError> {
        if a == b {
            return Err(crate::error::CoreError::InvalidArgument(format!(
                "duplicate ignore pair requires two distinct track IDs, got {a}"
            )));
        }
        if a < b { Ok((a, b)) } else { Ok((b, a)) }
    }

    /// Constructs a canonical `DuplicateIgnore` enforcing `track_a_id < track_b_id`.
    pub fn new(
        a: Uuid,
        b: Uuid,
        created_at: DateTime<Utc>,
    ) -> Result<Self, crate::error::CoreError> {
        let (track_a_id, track_b_id) = Self::canonical_pair(a, b)?;
        Ok(Self {
            track_a_id,
            track_b_id,
            created_at: truncate_utc_micros(created_at),
        })
    }
}

/// Mutation operation kind in `sync_outbox` and `catalog_changelog`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MutationOp {
    Upsert,
    Tombstone,
    Resurrect,
}

impl MutationOp {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Upsert => "upsert",
            Self::Tombstone => "tombstone",
            Self::Resurrect => "resurrect",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "upsert" => Some(Self::Upsert),
            "tombstone" => Some(Self::Tombstone),
            "resurrect" => Some(Self::Resurrect),
            _ => None,
        }
    }
}

/// Durable local mutation waiting in `sync_outbox`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncOutboxItem {
    pub outbox_id: i64,
    pub idempotency_key: Uuid,
    pub entity_type: CatalogEntityType,
    pub entity_id: String,
    pub op: MutationOp,
    pub base_version: i64,
    pub payload: serde_json::Value,
    pub created_at: DateTime<Utc>,
    pub attempts: i64,
    pub last_error: Option<String>,
}

/// Deferred local filesystem operation queued in `pending_fs_ops` after sharing-violation retries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PendingFsOpKind {
    WriteTags,
    RenameFile,
    RenameDir,
    DeleteFile,
    MoveToTrash,
}

impl PendingFsOpKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::WriteTags => "write_tags",
            Self::RenameFile => "rename_file",
            Self::RenameDir => "rename_dir",
            Self::DeleteFile => "delete_file",
            Self::MoveToTrash => "move_to_trash",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "write_tags" => Some(Self::WriteTags),
            "rename_file" => Some(Self::RenameFile),
            "rename_dir" => Some(Self::RenameDir),
            "delete_file" => Some(Self::DeleteFile),
            "move_to_trash" => Some(Self::MoveToTrash),
            _ => None,
        }
    }
}

/// Typed payload for a deferred local filesystem operation in `pending_fs_ops`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PendingFsOpPayload {
    WriteTags {
        relative_path: String,
        track_id: Uuid,
    },
    RenameFile {
        from_relative_path: String,
        to_relative_path: String,
        track_id: Option<Uuid>,
    },
    RenameDir {
        from_name: String,
        to_name: String,
    },
    DeleteFile {
        relative_path: String,
    },
    MoveToTrash {
        from_relative_path: String,
        trash_relative_path: String,
        track_id: Uuid,
        codec: String,
        stream_hash: String,
        byte_size: i64,
    },
}

impl PendingFsOpPayload {
    pub fn kind(&self) -> PendingFsOpKind {
        match self {
            Self::WriteTags { .. } => PendingFsOpKind::WriteTags,
            Self::RenameFile { .. } => PendingFsOpKind::RenameFile,
            Self::RenameDir { .. } => PendingFsOpKind::RenameDir,
            Self::DeleteFile { .. } => PendingFsOpKind::DeleteFile,
            Self::MoveToTrash { .. } => PendingFsOpKind::MoveToTrash,
        }
    }
}

/// Entry persisted in `pending_fs_ops` when a file or folder is locked by an external player.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingFsOp {
    pub op_id: i64,
    pub op_kind: PendingFsOpKind,
    pub payload: PendingFsOpPayload,
    pub attempts: i64,
    pub last_error: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// Summary returned by [`crate::scanner::scan_library`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScanSummary {
    pub scanned_files: usize,
    pub hashed_files: usize,
    pub skipped_cached: usize,
    pub enqueued_mutations: usize,
    pub adopted_tag_edits: usize,
    pub sanitized_renames: usize,
    pub deferred_fs_ops: usize,
    pub warnings: Vec<String>,
}

/// Validates a `track_tags` `(field_name, field_value)` pair.
pub fn validate_track_tag_field(field_name: &str, field_value: Option<&str>) -> Result<(), String> {
    if !ALL_TRACK_TAG_FIELDS.contains(&field_name) {
        return Err(format!("unsupported track_tags field_name: {field_name}"));
    }
    if field_name == "rating"
        && let Some(raw) = field_value
    {
        let trimmed = raw.trim();
        let valid = trimmed
            .parse::<u8>()
            .is_ok_and(|rating| (1..=5).contains(&rating));
        if !valid {
            return Err(format!("rating must be between 1 and 5, got {raw:?}"));
        }
    }
    Ok(())
}

/// Truncates a UTC timestamp to Postgres `TIMESTAMPTZ` microsecond precision.
pub fn truncate_utc_micros(dt: DateTime<Utc>) -> DateTime<Utc> {
    DateTime::from_timestamp_micros(dt.timestamp_micros()).unwrap_or(dt)
}

/// Explicit winner selection for deterministic `initial_divergence` resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DivergenceWinner {
    Existing,
    Incoming,
}

/// Outbox-overlaid active view of the local music **Catalog**.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LibrarySnapshot {
    pub playlists: Vec<Playlist>,
    pub tracks: Vec<Track>,
    pub memberships: Vec<PlaylistMembership>,
    pub track_tags: Vec<TrackTag>,
    pub cover_art_blobs: Vec<CoverArtBlob>,
}

/// Uniform mutation request applied across one or more selected **Tracks**.
#[derive(Debug, Clone, Default)]
pub struct BatchTrackUpdate<'a> {
    pub add_playlist_ids: &'a [Uuid],
    pub remove_playlist_ids: &'a [Uuid],
    pub tag_updates: &'a [(&'a str, Option<&'a str>)],
    pub tombstone: bool,
}

/// Result summary returned by [`crate::SyncSession::batch_update_tracks`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BatchTrackUpdateResult {
    pub tracks_updated: usize,
    pub warnings: Vec<String>,
}

/// Result returned by [`crate::SyncSession::rename_playlist`], including any non-blocking `pending_fs_ops` warnings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenamePlaylistResult {
    pub playlist: Playlist,
    pub warnings: Vec<String>,
}

/// Result returned by [`crate::SyncSession::update_canonical_filename_detailed`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameTrackFilenameResult {
    pub canonical_filename: String,
    pub requested_filename: String,
    pub sanitized: bool,
    pub disambiguated: bool,
    pub warnings: Vec<String>,
}

/// Result returned by [`crate::SyncSession::restore_trashed_track_to_playlists`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreTrashedTrackResult {
    pub track: Track,
    pub restored_from_local_trash: bool,
    pub warnings: Vec<String>,
}
