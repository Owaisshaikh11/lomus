use crate::domain::{
    BlobDeliveryState, BlobKind, CatalogEntityType, ConflictResolution, CoverArtBlob,
    DuplicateIgnore, MutationOp, Playlist, PlaylistMembership, SyncConflict, Track, TrackTag,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Request body for `POST /devices/init`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InitDeviceRequest {
    pub name: String,
    pub platform: String,
    pub bootstrap_secret: String,
    pub tls_fingerprint: Option<String>,
}

/// Response body for `POST /devices/init` and `POST /devices/pair`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InitDeviceResponse {
    pub device_id: Uuid,
    pub bearer_token: String,
    pub catalog_seq: i64,
}

/// Request body for `POST /devices/pairing-codes`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatePairingCodeRequest {
    #[serde(default)]
    pub ttl_secs: Option<u64>,
}

/// Response body for `POST /devices/pairing-codes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatePairingCodeResponse {
    pub code: String,
    pub expires_at: DateTime<Utc>,
    pub ttl_secs: u64,
}

/// Request body for `POST /devices/pair`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairDeviceRequest {
    pub code: String,
    pub name: String,
    pub platform: String,
    pub tls_fingerprint: Option<String>,
}

/// Normalizes a user-entered pairing code by stripping whitespace/hyphens and uppercasing.
pub fn normalize_pairing_code(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_ascii_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// Single mutation inside `POST /catalog/mutations`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MutationItem {
    pub entity_type: CatalogEntityType,
    pub entity_id: String,
    pub op: MutationOp,
    pub base_version: i64,
    pub payload: serde_json::Value,
}

/// Request body for `POST /catalog/mutations`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogMutationsRequest {
    pub idempotency_key: Uuid,
    pub mutations: Vec<MutationItem>,
}

/// Result of a single committed mutation returned by `POST /catalog/mutations`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedMutation {
    pub entity_type: CatalogEntityType,
    pub entity_id: String,
    pub seq: i64,
    pub new_version: i64,
}

/// Response body for `POST /catalog/mutations`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogMutationsResponse {
    pub batch_seq: i64,
    pub applied: Vec<AppliedMutation>,
}

/// Single ordered changelog entry returned by `GET /catalog/deltas`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogDeltaEntry {
    pub seq: i64,
    pub entity_type: CatalogEntityType,
    pub entity_id: String,
    pub op: MutationOp,
    pub payload: serde_json::Value,
    pub origin_device_id: Uuid,
    pub created_at: DateTime<Utc>,
}

/// Response body for `GET /catalog/deltas?since_seq=<n>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogDeltasResponse {
    pub current_seq: i64,
    pub deltas: Vec<CatalogDeltaEntry>,
}

/// Case-insensitive collision details returned on `409 Conflict` (`case_collision`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollisionErrorDetails {
    pub entity_type: CatalogEntityType,
    pub entity_id: String,
    pub colliding_name: String,
}

/// Structured error payload returned by `lomus-server`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiErrorBody {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collision: Option<CollisionErrorDetails>,
}

/// Single blob delivery receipt in `POST /blobs/ack`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlobAckItem {
    pub blob_kind: BlobKind,
    pub blob_id: String,
    pub state: BlobDeliveryState,
}

/// Request body for `POST /blobs/ack`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlobsAckRequest {
    pub acks: Vec<BlobAckItem>,
}

/// Response body for `POST /blobs/ack`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlobsAckResponse {
    pub updated: usize,
}

/// A pending blob along with active remote **Devices** that currently hold a delivered copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingBlobSource {
    pub blob_kind: BlobKind,
    pub blob_id: String,
    pub holder_device_ids: Vec<Uuid>,
    #[serde(default)]
    pub staged_in_r2: bool,
}

/// A locally-held blob that active remote **Devices** still need and that is not yet staged in R2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StagingNeededBlob {
    pub blob_kind: BlobKind,
    pub blob_id: String,
    pub byte_size: i64,
}

/// Response body for `GET /blobs/pending`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingBlobsResponse {
    pub pending: Vec<PendingBlobSource>,
    #[serde(default)]
    pub r2_enabled: bool,
    #[serde(default)]
    pub uploads_needed: Vec<StagingNeededBlob>,
}

/// Request body for `POST /blobs/presign-upload` and `POST /blobs/presign-download`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresignBlobRequest {
    pub blob_kind: BlobKind,
    pub blob_id: String,
}

/// Outcome of `POST /blobs/presign-upload`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresignUploadStatus {
    UploadRequired,
    AlreadyStaged,
    NotNeeded,
}

/// Response body for `POST /blobs/presign-upload`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresignUploadResponse {
    pub status: PresignUploadStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upload_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r2_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in_secs: Option<u64>,
}

/// Request body for `POST /blobs/stage-complete`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageCompleteRequest {
    pub blob_kind: BlobKind,
    pub blob_id: String,
    pub r2_key: String,
}

/// Response body for `POST /blobs/stage-complete`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageCompleteResponse {
    pub staged: bool,
    pub r2_key: String,
    pub byte_size: i64,
    pub evicted_count: usize,
}

/// Response body for `POST /blobs/presign-download`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresignDownloadResponse {
    pub download_url: String,
    pub r2_key: String,
    pub byte_size: i64,
    pub expires_in_secs: u64,
}

/// Active **Device** summary and fleet health returned by `GET /devices`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub device_id: Uuid,
    pub name: String,
    pub platform: String,
    pub tls_fingerprint: Option<String>,
    pub p2p_addr: Option<String>,
    #[serde(default)]
    pub last_pulled_seq: i64,
    #[serde(default)]
    pub last_sync_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub pending_blob_deliveries: i64,
    #[serde(default)]
    pub pending_blob_bytes: i64,
    #[serde(default)]
    pub last_seen_ip: Option<String>,
    #[serde(default)]
    pub created_at: Option<DateTime<Utc>>,
}

/// Request body for `POST /devices/{id}/tls-fingerprint` to rotate a **Device**'s LAN TLS fingerprint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RotateTlsFingerprintRequest {
    pub tls_fingerprint: String,
}

/// Response body for `DELETE /devices/{id}` revoking a **Device**.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevokeDeviceResponse {
    pub device_id: Uuid,
    pub revoked_at: DateTime<Utc>,
    pub cleaned_blob_deliveries: u64,
    pub cleaned_r2_objects: usize,
}

/// Response body for `GET /devices`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevicesListResponse {
    pub devices: Vec<DeviceInfo>,
    #[serde(default)]
    pub current_seq: Option<i64>,
}

/// Request body for `POST /devices/endpoint` updating TLS fingerprint and/or P2P address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateDeviceEndpointRequest {
    #[serde(default)]
    pub tls_fingerprint: Option<String>,
    #[serde(default)]
    pub p2p_addr: Option<String>,
    #[serde(default)]
    pub clear_p2p_addr: bool,
}

/// Response body for LAN P2P `GET /p2p/v1/health`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct P2pHealthResponse {
    pub status: String,
    pub device_id: Uuid,
    pub protocol_version: u32,
    pub tls_fingerprint: String,
}

/// Request body for `POST /conflicts/{id}/resolve`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolveConflictRequest {
    pub action: ConflictResolution,
}

/// Response body for `POST /conflicts/{id}/resolve`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolveConflictResponse {
    pub conflict: SyncConflict,
    pub applied_mutation: Option<AppliedMutation>,
    pub pruned_count: u64,
}

/// Response body for `POST /conflicts/prune`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PruneConflictsResponse {
    pub pruned_count: u64,
}

/// Request payload for `POST /hygiene/duplicate-ignores` and `DELETE /hygiene/duplicate-ignores`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateIgnoreRequest {
    pub track_a_id: Uuid,
    pub track_b_id: Uuid,
}

/// Response body for `POST /hygiene/duplicate-ignores`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateIgnoreResponse {
    pub ignore: DuplicateIgnore,
    pub seq: i64,
}

/// Response body for `DELETE /hygiene/duplicate-ignores`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteDuplicateIgnoreResponse {
    pub track_a_id: Uuid,
    pub track_b_id: Uuid,
    pub removed: bool,
    pub seq: Option<i64>,
}

/// Request payload for `POST /hygiene/consolidate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsolidateDuplicatesRequest {
    pub kept_track_id: Uuid,
    pub dropped_track_ids: Vec<Uuid>,
}

/// Response body for `POST /hygiene/consolidate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsolidateDuplicatesResponse {
    pub kept_track: Track,
    pub merged_playlist_ids: Vec<Uuid>,
    pub backfilled_fields: Vec<String>,
    pub tombstoned_track_ids: Vec<Uuid>,
    pub seq: i64,
}

/// Response body for `POST /hygiene/trash/{track_id}/restore`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreTrashedTrackResponse {
    pub track: Track,
    pub restored_playlist_ids: Vec<Uuid>,
    pub seq: i64,
}

/// Response body for `POST /blobs/gc-cover-art` (and local/server Cover Art GC reports).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoverArtGcResponse {
    pub deleted_art_hashes: Vec<String>,
    pub deleted_r2_keys: Vec<String>,
}

/// Full live **Catalog** snapshot returned by `GET /catalog/snapshot` when `catalog_changelog` has pruned past `since_seq`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogSnapshotResponse {
    pub current_seq: i64,
    pub playlists: Vec<Playlist>,
    pub tracks: Vec<Track>,
    pub playlist_memberships: Vec<PlaylistMembership>,
    pub track_tags: Vec<TrackTag>,
    pub cover_art_blobs: Vec<CoverArtBlob>,
    pub sync_conflicts: Vec<SyncConflict>,
    #[serde(default)]
    pub duplicate_ignores: Vec<DuplicateIgnore>,
    #[serde(default)]
    pub tombstoned_tracks: Vec<Track>,
}

/// Response body for `POST /catalog/prune`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PruneCatalogResponse {
    pub pruned_changelog_entries: u64,
    pub pruned_tombstones: u64,
    pub pruned_through_seq: i64,
}
