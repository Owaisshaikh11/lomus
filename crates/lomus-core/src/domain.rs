use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Sync transport policy configured for a **Device**.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncMode {
    Auto,
    LocalOnly,
    CloudOnly,
}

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
    pub last_seen_scan_id: i64,
}

/// Entity kind carried by `sync_outbox` and `catalog_changelog`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogEntityType {
    Playlist,
    Track,
    PlaylistMembership,
}

impl CatalogEntityType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Playlist => "playlist",
            Self::Track => "track",
            Self::PlaylistMembership => "playlist_membership",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "playlist" => Some(Self::Playlist),
            "track" => Some(Self::Track),
            "playlist_membership" => Some(Self::PlaylistMembership),
            _ => None,
        }
    }
}

/// Mutation operation kind in `sync_outbox` and `catalog_changelog`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

/// Summary returned by [`crate::scanner::scan_library`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ScanSummary {
    pub scanned_files: usize,
    pub hashed_files: usize,
    pub skipped_cached: usize,
    pub enqueued_mutations: usize,
}
