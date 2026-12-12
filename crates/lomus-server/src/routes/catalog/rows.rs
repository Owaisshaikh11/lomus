//! Typed SQL row mappings converting Postgres rows into canonical **Catalog** entities.

use chrono::{DateTime, Utc};
use lomus_core::{Playlist, PlaylistMembership, Track, TrackTag};
use uuid::Uuid;

pub(crate) struct PlaylistRow {
    pub playlist_id: Uuid,
    pub name: String,
    pub name_edited_at: DateTime<Utc>,
    pub name_edited_by: Uuid,
    pub version: i64,
    pub deleted_at: Option<DateTime<Utc>>,
    pub deleted_by: Option<Uuid>,
}

impl From<PlaylistRow> for Playlist {
    fn from(row: PlaylistRow) -> Self {
        Self {
            playlist_id: row.playlist_id,
            name: row.name,
            name_edited_at: row.name_edited_at,
            name_edited_by: row.name_edited_by,
            version: row.version,
            deleted_at: row.deleted_at,
            deleted_by: row.deleted_by,
        }
    }
}

pub(crate) struct TrackRow {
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

impl From<TrackRow> for Track {
    fn from(row: TrackRow) -> Self {
        Self {
            track_id: row.track_id,
            codec: row.codec,
            stream_hash: row.stream_hash,
            byte_size: row.byte_size,
            duration_ms: row.duration_ms,
            sample_rate_hz: row.sample_rate_hz,
            channels: row.channels,
            bit_depth: row.bit_depth,
            canonical_filename: row.canonical_filename,
            filename_edited_at: row.filename_edited_at,
            filename_edited_by: row.filename_edited_by,
            blob_state: row.blob_state,
            date_added: row.date_added,
            version: row.version,
            deleted_at: row.deleted_at,
            deleted_by: row.deleted_by,
        }
    }
}

pub(super) struct PlaylistMembershipRow {
    pub playlist_id: Uuid,
    pub track_id: Uuid,
    pub added_at: DateTime<Utc>,
    pub added_by: Uuid,
    pub version: i64,
    pub deleted_at: Option<DateTime<Utc>>,
    pub deleted_by: Option<Uuid>,
}

impl From<PlaylistMembershipRow> for PlaylistMembership {
    fn from(row: PlaylistMembershipRow) -> Self {
        Self {
            playlist_id: row.playlist_id,
            track_id: row.track_id,
            added_at: row.added_at,
            added_by: row.added_by,
            version: row.version,
            deleted_at: row.deleted_at,
            deleted_by: row.deleted_by,
        }
    }
}

pub(crate) struct TrackTagRow {
    pub track_id: Uuid,
    pub field_name: String,
    pub field_value: Option<String>,
    pub edited_at: DateTime<Utc>,
    pub edited_by: Uuid,
    pub version: i64,
}

impl From<TrackTagRow> for TrackTag {
    fn from(row: TrackTagRow) -> Self {
        Self {
            track_id: row.track_id,
            field_name: row.field_name,
            field_value: row.field_value,
            edited_at: row.edited_at,
            edited_by: row.edited_by,
            version: row.version,
        }
    }
}
