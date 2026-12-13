use crate::audio::EMBEDDED_TAG_FIELDS;
use crate::domain::{
    BlobDeliveryState, BlobKind, CONFLICT_PRUNE_DAYS, CatalogEntityType, ConflictKind,
    ConflictResolution, CoverArtBlob, DEFAULT_MAX_CLOCK_SKEW_SECS, DuplicateIgnore, MutationOp,
    Playlist, PlaylistMembership, SyncConflict, Track, TrackTag, truncate_utc_micros,
    validate_track_tag_field,
};
use crate::error::CoreError;
use crate::protocol::{
    AppliedMutation, BlobsAckRequest, BlobsAckResponse, CatalogDeltaEntry, CatalogDeltasResponse,
    CatalogMutationsRequest, CatalogMutationsResponse, CatalogSnapshotResponse,
    CollisionErrorDetails, ConsolidateDuplicatesRequest, ConsolidateDuplicatesResponse,
    CreatePairingCodeRequest, CreatePairingCodeResponse, DeleteDuplicateIgnoreResponse, DeviceInfo,
    DevicesListResponse, DuplicateIgnoreRequest, DuplicateIgnoreResponse, MutationItem,
    PendingBlobSource, PendingBlobsResponse, PresignBlobRequest, PresignDownloadResponse,
    PresignUploadResponse, PresignUploadStatus, ResolveConflictRequest, ResolveConflictResponse,
    RestoreTrashedTrackResponse, RevokeDeviceResponse, RotateTlsFingerprintRequest,
    StageCompleteRequest, StageCompleteResponse, StagingNeededBlob, UpdateDeviceEndpointRequest,
};
use crate::remote::{
    BoxFuture, CatalogDeltasFetch, CatalogRemote, PushMutationsOutcome, conflict_error,
};
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fmt;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

const DEFAULT_PAIRING_TTL_SECS: u64 = 600;
const MIN_PAIRING_TTL_SECS: u64 = 30;
const MAX_PAIRING_TTL_SECS: u64 = 3600;
const PRESIGN_EXPIRES_IN_SECS: u64 = 900;

/// Identifies a [`CatalogRemote`] method for targeted [`RemoteFault::OnMethod`] injection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RemoteMethod {
    PullCatalogDeltas,
    FetchCatalogSnapshot,
    PushCatalogMutations,
    ResolveConflict,
    IgnoreDuplicatePair,
    RemoveDuplicateIgnore,
    ConsolidateDuplicates,
    RestoreTrashedTrack,
    CreatePairingCode,
    ListDevices,
    RotateTlsFingerprint,
    RevokeDevice,
    UpdateDeviceEndpoint,
    FetchPendingBlobs,
    PresignBlobUpload,
    CompleteBlobStage,
    PresignBlobDownload,
    AckBlobs,
}

/// Deterministic one-shot fault injected into [`MemoryCatalogServer`] or [`MemoryCatalogRemote`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteFault {
    /// Returns `CatalogDeltasFetch::HistoryPruned` (`410 Gone`) on the next `pull_catalog_deltas`.
    ChangelogPrunedOnce,
    /// Returns `CoreError::Conflict` (`409 Conflict`) with the given error code.
    Conflict409(&'static str),
    /// Returns `PushMutationsOutcome::CaseCollision` (`409 case_collision`) on the next `push_catalog_mutations`.
    CaseCollision,
    /// Returns `CoreError::ServerError { status: 429, .. }` on the next matching call.
    RateLimited429,
    /// Returns `CoreError::ServerError { status, body }` on the next matching call.
    ServerError { status: u16, body: &'static str },
    /// Applies `fault` only when `method` is called.
    OnMethod {
        method: RemoteMethod,
        fault: Box<RemoteFault>,
    },
}

impl RemoteFault {
    fn matches(&self, method: RemoteMethod) -> bool {
        match self {
            Self::ChangelogPrunedOnce => method == RemoteMethod::PullCatalogDeltas,
            Self::CaseCollision => method == RemoteMethod::PushCatalogMutations,
            Self::Conflict409(_) | Self::RateLimited429 | Self::ServerError { .. } => true,
            Self::OnMethod {
                method: target,
                fault,
            } => *target == method && fault.matches(method),
        }
    }

    fn into_core_error(self) -> CoreError {
        match self {
            Self::Conflict409(code) => conflict_error(code, "injected conflict fault"),
            Self::RateLimited429 => CoreError::ServerError {
                status: 429,
                body: r#"{"code":"rate_limited","message":"injected rate limit fault"}"#
                    .to_string(),
            },
            Self::ServerError { status, body } => CoreError::ServerError {
                status,
                body: body.to_string(),
            },
            Self::OnMethod { fault, .. } => fault.into_core_error(),
            Self::ChangelogPrunedOnce => CoreError::ServerError {
                status: 410,
                body: "changelog_pruned".to_string(),
            },
            Self::CaseCollision => conflict_error("case_collision", "injected case collision"),
        }
    }
}

fn take_matching_fault(
    queue: &mut VecDeque<RemoteFault>,
    method: RemoteMethod,
) -> Option<RemoteFault> {
    let idx = queue.iter().position(|fault| fault.matches(method))?;
    queue.remove(idx)
}

fn server_err(status: u16, code: &str, message: &str) -> CoreError {
    CoreError::ServerError {
        status,
        body: serde_json::json!({
            "code": code,
            "message": message,
        })
        .to_string(),
    }
}

/// Multi-Device in-memory **Catalog** server implementing [`lomus-server`] semantics
/// without Postgres or TCP, paired with [`MemoryCatalogRemote`].
#[derive(Clone, Default)]
pub struct MemoryCatalogServer {
    state: Arc<Mutex<MemoryCatalogState>>,
}

impl fmt::Debug for MemoryCatalogServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let guard = self.state.lock().expect("memory catalog mutex poisoned");
        f.debug_struct("MemoryCatalogServer")
            .field("current_seq", &guard.current_seq())
            .field("pruned_through_seq", &guard.pruned_through_seq)
            .field("devices", &guard.devices.len())
            .field("tracks", &guard.tracks.len())
            .finish()
    }
}

impl MemoryCatalogServer {
    /// Creates an empty [`MemoryCatalogServer`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an active **Device** (idempotent if already active) and seeds `pending`
    /// blob deliveries for any existing active **Tracks** and **Cover Art** blobs.
    pub fn register_device(
        &self,
        device_id: Uuid,
        name: impl Into<String>,
        platform: impl Into<String>,
    ) -> DeviceInfo {
        let mut guard = self.state.lock().expect("memory catalog mutex poisoned");
        guard.register_device(device_id, name.into(), platform.into())
    }

    /// Returns a [`MemoryCatalogRemote`] handle bound to `device_id`.
    pub fn connect(&self, device_id: Uuid) -> MemoryCatalogRemote {
        MemoryCatalogRemote {
            server: self.clone(),
            device_id,
            local_faults: Arc::new(Mutex::new(VecDeque::new())),
        }
    }

    /// Advances the changelog retention floor so `pull_catalog_deltas(since_seq < min_retained_seq)`
    /// returns [`CatalogDeltasFetch::HistoryPruned`] (`410 Gone`).
    pub fn prune_changelog_before(&self, min_retained_seq: i64) {
        let mut guard = self.state.lock().expect("memory catalog mutex poisoned");
        guard.prune_changelog_before(min_retained_seq);
    }

    /// Queues a deterministic one-shot [`RemoteFault`] consumed by the next matching server call.
    pub fn inject_fault(&self, fault: RemoteFault) {
        let mut guard = self.state.lock().expect("memory catalog mutex poisoned");
        guard.faults.push_back(fault);
    }

    /// Enables or disables simulated R2 cloud staging support (`GET /blobs/pending` `r2_enabled`).
    pub fn set_r2_enabled(&self, enabled: bool) {
        let mut guard = self.state.lock().expect("memory catalog mutex poisoned");
        guard.r2_enabled = enabled;
    }

    /// Returns the server's current monotonic `catalog_seq`.
    pub fn current_seq(&self) -> i64 {
        let guard = self.state.lock().expect("memory catalog mutex poisoned");
        guard.current_seq()
    }

    /// Returns the server's current changelog retention floor.
    pub fn pruned_through_seq(&self) -> i64 {
        let guard = self.state.lock().expect("memory catalog mutex poisoned");
        guard.pruned_through_seq
    }

    /// Returns a consistent full snapshot of the current in-memory **Catalog**.
    pub fn snapshot(&self) -> CatalogSnapshotResponse {
        let guard = self.state.lock().expect("memory catalog mutex poisoned");
        guard.build_snapshot()
    }
}

/// Device-scoped [`CatalogRemote`] adapter backed by [`MemoryCatalogServer`].
#[derive(Clone)]
pub struct MemoryCatalogRemote {
    server: MemoryCatalogServer,
    device_id: Uuid,
    local_faults: Arc<Mutex<VecDeque<RemoteFault>>>,
}

impl fmt::Debug for MemoryCatalogRemote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryCatalogRemote")
            .field("device_id", &self.device_id)
            .finish_non_exhaustive()
    }
}

impl MemoryCatalogRemote {
    /// Returns the **Device** ID bound to this remote adapter.
    pub fn device_id(&self) -> Uuid {
        self.device_id
    }

    /// Returns a reference to the backing [`MemoryCatalogServer`].
    pub fn server(&self) -> &MemoryCatalogServer {
        &self.server
    }

    /// Queues a deterministic one-shot [`RemoteFault`] scoped to this **Device** handle.
    pub fn inject_fault(&self, fault: RemoteFault) {
        self.local_faults
            .lock()
            .expect("local fault mutex poisoned")
            .push_back(fault);
    }

    fn take_fault(
        &self,
        state: &mut MemoryCatalogState,
        method: RemoteMethod,
    ) -> Option<RemoteFault> {
        let mut local = self
            .local_faults
            .lock()
            .expect("local fault mutex poisoned");
        take_matching_fault(&mut local, method)
            .or_else(|| take_matching_fault(&mut state.faults, method))
    }

    fn with_authed<T>(
        &self,
        method: RemoteMethod,
        f: impl FnOnce(&mut MemoryCatalogState) -> Result<T, CoreError>,
    ) -> Result<T, CoreError> {
        let mut guard = self
            .server
            .state
            .lock()
            .expect("memory catalog mutex poisoned");
        guard.ensure_active_device(self.device_id)?;
        if let Some(fault) = self.take_fault(&mut guard, method) {
            return Err(fault.into_core_error());
        }
        f(&mut guard)
    }
}

impl CatalogRemote for MemoryCatalogRemote {
    fn pull_catalog_deltas(
        &self,
        since_seq: i64,
    ) -> BoxFuture<'_, Result<CatalogDeltasFetch, CoreError>> {
        Box::pin(async move {
            let mut guard = self
                .server
                .state
                .lock()
                .expect("memory catalog mutex poisoned");
            guard.ensure_active_device(self.device_id)?;
            if let Some(fault) = self.take_fault(&mut guard, RemoteMethod::PullCatalogDeltas) {
                return match fault {
                    RemoteFault::ChangelogPrunedOnce => Ok(CatalogDeltasFetch::HistoryPruned),
                    RemoteFault::OnMethod { fault: inner, .. }
                        if matches!(*inner, RemoteFault::ChangelogPrunedOnce) =>
                    {
                        Ok(CatalogDeltasFetch::HistoryPruned)
                    }
                    other => Err(other.into_core_error()),
                };
            }
            Ok(guard.pull_catalog_deltas(self.device_id, since_seq))
        })
    }

    fn fetch_catalog_snapshot(&self) -> BoxFuture<'_, Result<CatalogSnapshotResponse, CoreError>> {
        Box::pin(async move {
            self.with_authed(RemoteMethod::FetchCatalogSnapshot, |state| {
                state.touch_device_sync(self.device_id);
                Ok(state.build_snapshot())
            })
        })
    }

    fn push_catalog_mutations<'a>(
        &'a self,
        req: &'a CatalogMutationsRequest,
    ) -> BoxFuture<'a, Result<PushMutationsOutcome, CoreError>> {
        Box::pin(async move {
            let mut guard = self
                .server
                .state
                .lock()
                .expect("memory catalog mutex poisoned");
            guard.ensure_active_device(self.device_id)?;
            if let Some(fault) = self.take_fault(&mut guard, RemoteMethod::PushCatalogMutations) {
                return match fault {
                    RemoteFault::CaseCollision => Ok(PushMutationsOutcome::CaseCollision {
                        message: "injected case_collision fault".to_string(),
                        collision: None,
                    }),
                    RemoteFault::OnMethod { fault: inner, .. }
                        if matches!(*inner, RemoteFault::CaseCollision) =>
                    {
                        Ok(PushMutationsOutcome::CaseCollision {
                            message: "injected case_collision fault".to_string(),
                            collision: None,
                        })
                    }
                    other => Err(other.into_core_error()),
                };
            }
            guard.push_catalog_mutations(self.device_id, req)
        })
    }

    fn resolve_conflict<'a>(
        &'a self,
        conflict_id: Uuid,
        req: &'a ResolveConflictRequest,
    ) -> BoxFuture<'a, Result<ResolveConflictResponse, CoreError>> {
        Box::pin(async move {
            self.with_authed(RemoteMethod::ResolveConflict, |state| {
                state.resolve_conflict(self.device_id, conflict_id, req)
            })
        })
    }

    fn ignore_duplicate_pair<'a>(
        &'a self,
        req: &'a DuplicateIgnoreRequest,
    ) -> BoxFuture<'a, Result<DuplicateIgnoreResponse, CoreError>> {
        Box::pin(async move {
            self.with_authed(RemoteMethod::IgnoreDuplicatePair, |state| {
                state.ignore_duplicate_pair(self.device_id, req)
            })
        })
    }

    fn remove_duplicate_ignore<'a>(
        &'a self,
        req: &'a DuplicateIgnoreRequest,
    ) -> BoxFuture<'a, Result<DeleteDuplicateIgnoreResponse, CoreError>> {
        Box::pin(async move {
            self.with_authed(RemoteMethod::RemoveDuplicateIgnore, |state| {
                state.remove_duplicate_ignore(self.device_id, req)
            })
        })
    }

    fn consolidate_duplicates<'a>(
        &'a self,
        req: &'a ConsolidateDuplicatesRequest,
    ) -> BoxFuture<'a, Result<ConsolidateDuplicatesResponse, CoreError>> {
        Box::pin(async move {
            self.with_authed(RemoteMethod::ConsolidateDuplicates, |state| {
                state.consolidate_duplicates(self.device_id, req)
            })
        })
    }

    fn restore_trashed_track(
        &self,
        track_id: Uuid,
    ) -> BoxFuture<'_, Result<RestoreTrashedTrackResponse, CoreError>> {
        Box::pin(async move {
            self.with_authed(RemoteMethod::RestoreTrashedTrack, |state| {
                state.restore_trashed_track(self.device_id, track_id)
            })
        })
    }

    fn create_pairing_code<'a>(
        &'a self,
        req: &'a CreatePairingCodeRequest,
    ) -> BoxFuture<'a, Result<CreatePairingCodeResponse, CoreError>> {
        Box::pin(async move {
            self.with_authed(RemoteMethod::CreatePairingCode, |state| {
                state.create_pairing_code(self.device_id, req)
            })
        })
    }

    fn list_devices(&self) -> BoxFuture<'_, Result<DevicesListResponse, CoreError>> {
        Box::pin(async move {
            self.with_authed(RemoteMethod::ListDevices, |state| {
                Ok(DevicesListResponse {
                    devices: state.list_active_devices(),
                })
            })
        })
    }

    fn rotate_tls_fingerprint<'a>(
        &'a self,
        device_id: Uuid,
        req: &'a RotateTlsFingerprintRequest,
    ) -> BoxFuture<'a, Result<DeviceInfo, CoreError>> {
        Box::pin(async move {
            self.with_authed(RemoteMethod::RotateTlsFingerprint, |state| {
                state.rotate_tls_fingerprint(self.device_id, device_id, req)
            })
        })
    }

    fn revoke_device(
        &self,
        target_device_id: Uuid,
    ) -> BoxFuture<'_, Result<RevokeDeviceResponse, CoreError>> {
        Box::pin(async move {
            self.with_authed(RemoteMethod::RevokeDevice, |state| {
                state.revoke_device(self.device_id, target_device_id)
            })
        })
    }

    fn update_device_endpoint<'a>(
        &'a self,
        req: &'a UpdateDeviceEndpointRequest,
    ) -> BoxFuture<'a, Result<DeviceInfo, CoreError>> {
        Box::pin(async move {
            self.with_authed(RemoteMethod::UpdateDeviceEndpoint, |state| {
                state.update_device_endpoint(self.device_id, req)
            })
        })
    }

    fn fetch_pending_blobs(&self) -> BoxFuture<'_, Result<PendingBlobsResponse, CoreError>> {
        Box::pin(async move {
            self.with_authed(RemoteMethod::FetchPendingBlobs, |state| {
                Ok(state.fetch_pending_blobs(self.device_id))
            })
        })
    }

    fn presign_blob_upload<'a>(
        &'a self,
        req: &'a PresignBlobRequest,
    ) -> BoxFuture<'a, Result<PresignUploadResponse, CoreError>> {
        Box::pin(async move {
            self.with_authed(RemoteMethod::PresignBlobUpload, |state| {
                state.presign_blob_upload(self.device_id, req)
            })
        })
    }

    fn complete_blob_stage<'a>(
        &'a self,
        req: &'a StageCompleteRequest,
    ) -> BoxFuture<'a, Result<StageCompleteResponse, CoreError>> {
        Box::pin(async move {
            self.with_authed(RemoteMethod::CompleteBlobStage, |state| {
                state.complete_blob_stage(self.device_id, req)
            })
        })
    }

    fn presign_blob_download<'a>(
        &'a self,
        req: &'a PresignBlobRequest,
    ) -> BoxFuture<'a, Result<PresignDownloadResponse, CoreError>> {
        Box::pin(async move {
            self.with_authed(RemoteMethod::PresignBlobDownload, |state| {
                state.presign_blob_download(self.device_id, req)
            })
        })
    }

    fn ack_blobs<'a>(
        &'a self,
        req: &'a BlobsAckRequest,
    ) -> BoxFuture<'a, Result<BlobsAckResponse, CoreError>> {
        Box::pin(async move {
            self.with_authed(RemoteMethod::AckBlobs, |state| {
                state.ack_blobs(self.device_id, req)
            })
        })
    }
}

#[derive(Clone)]
struct DeviceRecord {
    device_id: Uuid,
    name: String,
    platform: String,
    tls_fingerprint: Option<String>,
    p2p_addr: Option<String>,
    last_pulled_seq: i64,
    last_sync_at: Option<DateTime<Utc>>,
    last_seen_ip: Option<String>,
    created_at: DateTime<Utc>,
    revoked_at: Option<DateTime<Utc>>,
}

#[derive(Clone)]
struct IdempotencyRecord {
    device_id: Uuid,
    response: CatalogMutationsResponse,
}

#[derive(Clone)]
struct StagedBlobRecord {
    r2_key: String,
    byte_size: i64,
}

#[derive(Clone)]
struct MemoryCatalogState {
    next_seq: i64,
    pruned_through_seq: i64,
    r2_enabled: bool,
    changelog: Vec<CatalogDeltaEntry>,
    devices: HashMap<Uuid, DeviceRecord>,
    playlists: HashMap<Uuid, Playlist>,
    tracks: HashMap<Uuid, Track>,
    memberships: HashMap<(Uuid, Uuid), PlaylistMembership>,
    track_tags: HashMap<(Uuid, String), TrackTag>,
    cover_art_blobs: HashMap<String, CoverArtBlob>,
    sync_conflicts: HashMap<Uuid, SyncConflict>,
    duplicate_ignores: HashMap<(Uuid, Uuid), DuplicateIgnore>,
    idempotency_keys: HashMap<Uuid, IdempotencyRecord>,
    blob_deliveries: BTreeMap<(&'static str, String, Uuid), BlobDeliveryState>,
    r2_staged_blobs: BTreeMap<(&'static str, String), StagedBlobRecord>,
    faults: VecDeque<RemoteFault>,
}

impl Default for MemoryCatalogState {
    fn default() -> Self {
        Self {
            next_seq: 1,
            pruned_through_seq: 0,
            r2_enabled: false,
            changelog: Vec::new(),
            devices: HashMap::new(),
            playlists: HashMap::new(),
            tracks: HashMap::new(),
            memberships: HashMap::new(),
            track_tags: HashMap::new(),
            cover_art_blobs: HashMap::new(),
            sync_conflicts: HashMap::new(),
            duplicate_ignores: HashMap::new(),
            idempotency_keys: HashMap::new(),
            blob_deliveries: BTreeMap::new(),
            r2_staged_blobs: BTreeMap::new(),
            faults: VecDeque::new(),
        }
    }
}

struct CatalogFollowUp {
    entity_type: CatalogEntityType,
    entity_id: String,
    op: MutationOp,
    payload: serde_json::Value,
}

enum LwwOutcome {
    Applied {
        payload: serde_json::Value,
        new_version: i64,
        op: MutationOp,
        conflicts: Vec<SyncConflict>,
        follow_ups: Vec<CatalogFollowUp>,
    },
    KeptExisting {
        existing_version: i64,
        conflicts: Vec<SyncConflict>,
        follow_ups: Vec<CatalogFollowUp>,
    },
}

enum MutationExecError {
    Core(CoreError),
    CaseCollision {
        message: String,
        collision: CollisionErrorDetails,
    },
}

impl From<CoreError> for MutationExecError {
    fn from(err: CoreError) -> Self {
        Self::Core(err)
    }
}

impl From<serde_json::Error> for MutationExecError {
    fn from(err: serde_json::Error) -> Self {
        Self::Core(CoreError::from(err))
    }
}

struct LwwConflictSide {
    value: Option<String>,
    edited_at: DateTime<Utc>,
    device_id: Uuid,
}

struct LwwConflictTarget<'a> {
    entity_type: CatalogEntityType,
    entity_id: String,
    track_id: Option<Uuid>,
    playlist_id: Option<Uuid>,
    field_name: &'a str,
}

fn clamp_edited_at(incoming: DateTime<Utc>, server_now: DateTime<Utc>) -> DateTime<Utc> {
    let min_ts = server_now - Duration::days(CONFLICT_PRUNE_DAYS);
    let max_ts = server_now + Duration::seconds(DEFAULT_MAX_CLOCK_SKEW_SECS);
    truncate_utc_micros(incoming.clamp(min_ts, max_ts))
}

fn lww_incoming_wins(
    incoming_ts: DateTime<Utc>,
    incoming_device: Uuid,
    existing_ts: DateTime<Utc>,
    existing_device: Uuid,
) -> bool {
    match incoming_ts.cmp(&existing_ts) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => incoming_device.to_string() > existing_device.to_string(),
    }
}

fn make_conflict(
    conflict_kind: ConflictKind,
    target: LwwConflictTarget<'_>,
    winner: LwwConflictSide,
    loser: LwwConflictSide,
    created_at: DateTime<Utc>,
) -> SyncConflict {
    SyncConflict {
        conflict_id: Uuid::new_v4(),
        conflict_kind,
        entity_type: target.entity_type,
        entity_id: target.entity_id,
        track_id: target.track_id,
        playlist_id: target.playlist_id,
        field_name: target.field_name.to_string(),
        winning_value: winner.value,
        winning_edited_at: Some(winner.edited_at),
        winning_device_id: Some(winner.device_id),
        losing_value: loser.value,
        losing_edited_at: Some(loser.edited_at),
        losing_device_id: Some(loser.device_id),
        created_at,
        resolved_at: None,
        resolution: None,
        resolved_by: None,
    }
}

fn make_lww_conflict(
    target: LwwConflictTarget<'_>,
    winner: LwwConflictSide,
    loser: LwwConflictSide,
    created_at: DateTime<Utc>,
) -> SyncConflict {
    make_conflict(
        ConflictKind::LwwCollision,
        target,
        winner,
        loser,
        created_at,
    )
}

fn make_resurrection_conflict(
    target: LwwConflictTarget<'_>,
    winner: LwwConflictSide,
    deleted_at: Option<DateTime<Utc>>,
    deleted_by: Option<Uuid>,
    created_at: DateTime<Utc>,
) -> SyncConflict {
    let fallback_device = deleted_by.unwrap_or(winner.device_id);
    make_conflict(
        ConflictKind::Resurrection,
        target,
        winner,
        LwwConflictSide {
            value: Some("tombstoned".to_string()),
            edited_at: deleted_at.unwrap_or(created_at),
            device_id: fallback_device,
        },
        created_at,
    )
}

fn validate_blob_ref(kind: BlobKind, id: &str) -> Result<(), CoreError> {
    if id.trim().is_empty() {
        return Err(server_err(
            400,
            "invalid_blob_id",
            "blob_id must be non-empty",
        ));
    }
    if kind == BlobKind::Track && Uuid::parse_str(id).is_err() {
        return Err(server_err(
            400,
            "invalid_blob_id",
            "track blob_id must be a valid UUID",
        ));
    }
    Ok(())
}

fn non_blank_trimmed(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}

fn parse_rating(raw: Option<&str>) -> Option<i64> {
    non_blank_trimmed(raw)?
        .parse::<i64>()
        .ok()
        .filter(|r| (1..=5).contains(r))
}

fn combine_notes(kept: Option<&str>, dropped: &[Option<&str>]) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    let mut seen_lines: HashSet<String> = HashSet::new();

    if let Some(k) = non_blank_trimmed(kept) {
        parts.push(k.to_string());
        for line in k.lines().map(str::trim).filter(|l| !l.is_empty()) {
            seen_lines.insert(line.to_string());
        }
    }
    for raw in dropped.iter().flatten() {
        let Some(trimmed) = non_blank_trimmed(Some(raw)) else {
            continue;
        };
        let mut new_lines = Vec::new();
        for line in trimmed.lines().map(str::trim).filter(|l| !l.is_empty()) {
            if seen_lines.insert(line.to_string()) {
                new_lines.push(line);
            }
        }
        if !new_lines.is_empty() {
            parts.push(new_lines.join("\n"));
        }
    }
    (!parts.is_empty()).then(|| parts.join("\n"))
}

fn to_follow_up<T: Serialize>(
    entity_type: CatalogEntityType,
    entity_id: String,
    op: MutationOp,
    payload: &T,
) -> Result<CatalogFollowUp, CoreError> {
    Ok(CatalogFollowUp {
        entity_type,
        entity_id,
        op,
        payload: serde_json::to_value(payload)?,
    })
}

impl MemoryCatalogState {
    fn current_seq(&self) -> i64 {
        let max_entry = self.changelog.last().map_or(0, |entry| entry.seq);
        max_entry.max(self.pruned_through_seq)
    }

    fn append_changelog(
        &mut self,
        entity_type: CatalogEntityType,
        entity_id: &str,
        op: MutationOp,
        payload: &serde_json::Value,
        origin_device_id: Uuid,
    ) -> i64 {
        let seq = self.next_seq;
        self.next_seq += 1;
        self.changelog.push(CatalogDeltaEntry {
            seq,
            entity_type,
            entity_id: entity_id.to_string(),
            op,
            payload: payload.clone(),
            origin_device_id,
            created_at: truncate_utc_micros(Utc::now()),
        });
        seq
    }

    fn append_follow_ups(
        &mut self,
        follow_ups: &[CatalogFollowUp],
        origin_device_id: Uuid,
    ) -> Option<i64> {
        let mut last_seq = None;
        for f in follow_ups {
            let seq = self.append_changelog(
                f.entity_type,
                &f.entity_id,
                f.op,
                &f.payload,
                origin_device_id,
            );
            last_seq = Some(seq);
        }
        last_seq
    }

    fn prune_changelog_before(&mut self, min_retained_seq: i64) {
        let floor = min_retained_seq.max(0);
        self.pruned_through_seq = self.pruned_through_seq.max(floor);
        self.next_seq = self.next_seq.max(self.pruned_through_seq + 1);
        self.changelog
            .retain(|entry| entry.seq > self.pruned_through_seq);
    }

    fn ensure_active_device(&self, device_id: Uuid) -> Result<(), CoreError> {
        match self.devices.get(&device_id) {
            Some(dev) if dev.revoked_at.is_none() => Ok(()),
            _ => Err(server_err(
                401,
                "invalid_bearer_token",
                "device is not registered or has been revoked",
            )),
        }
    }

    fn touch_device_sync(&mut self, device_id: Uuid) {
        if let Some(dev) = self.devices.get_mut(&device_id) {
            dev.last_sync_at = Some(truncate_utc_micros(Utc::now()));
        }
    }

    fn device_info_for(&self, rec: &DeviceRecord) -> DeviceInfo {
        let pending_blob_deliveries = self
            .blob_deliveries
            .iter()
            .filter(|((_, _, dev_id), state)| {
                *dev_id == rec.device_id && **state == BlobDeliveryState::Pending
            })
            .count() as i64;
        DeviceInfo {
            device_id: rec.device_id,
            name: rec.name.clone(),
            platform: rec.platform.clone(),
            tls_fingerprint: rec.tls_fingerprint.clone(),
            p2p_addr: rec.p2p_addr.clone(),
            last_pulled_seq: rec.last_pulled_seq,
            last_sync_at: rec.last_sync_at,
            pending_blob_deliveries,
            last_seen_ip: rec.last_seen_ip.clone(),
            created_at: Some(rec.created_at),
        }
    }

    fn register_device(&mut self, device_id: Uuid, name: String, platform: String) -> DeviceInfo {
        if let Some(existing) = self.devices.get(&device_id)
            && existing.revoked_at.is_none()
        {
            return self.device_info_for(existing);
        }

        let now = truncate_utc_micros(Utc::now());
        let record = DeviceRecord {
            device_id,
            name: name.trim().to_string(),
            platform: platform.trim().to_string(),
            tls_fingerprint: None,
            p2p_addr: None,
            last_pulled_seq: 0,
            last_sync_at: None,
            last_seen_ip: None,
            created_at: now,
            revoked_at: None,
        };
        self.devices.insert(device_id, record);

        let live_track_ids: Vec<String> = self
            .tracks
            .values()
            .filter(|t| t.deleted_at.is_none())
            .map(|t| t.track_id.to_string())
            .collect();
        for tid in live_track_ids {
            self.blob_deliveries
                .entry((BlobKind::Track.as_str(), tid, device_id))
                .or_insert(BlobDeliveryState::Pending);
        }

        let art_hashes: Vec<String> = self.cover_art_blobs.keys().cloned().collect();
        for hash in art_hashes {
            self.blob_deliveries
                .entry((BlobKind::CoverArt.as_str(), hash, device_id))
                .or_insert(BlobDeliveryState::Pending);
        }

        let rec = self.devices.get(&device_id).expect("just inserted");
        self.device_info_for(rec)
    }

    fn list_active_devices(&self) -> Vec<DeviceInfo> {
        let mut list: Vec<DeviceInfo> = self
            .devices
            .values()
            .filter(|d| d.revoked_at.is_none())
            .map(|d| self.device_info_for(d))
            .collect();
        list.sort_by_key(|d| (d.created_at, d.device_id));
        list
    }

    fn pull_catalog_deltas(&mut self, device_id: Uuid, since_seq: i64) -> CatalogDeltasFetch {
        let since_seq = since_seq.max(0);
        if since_seq < self.pruned_through_seq {
            return CatalogDeltasFetch::HistoryPruned;
        }
        let current_seq = self.current_seq();
        let deltas: Vec<CatalogDeltaEntry> = self
            .changelog
            .iter()
            .filter(|e| e.seq > since_seq)
            .cloned()
            .collect();
        if let Some(dev) = self.devices.get_mut(&device_id) {
            dev.last_pulled_seq = dev.last_pulled_seq.max(since_seq);
            dev.last_sync_at = Some(truncate_utc_micros(Utc::now()));
        }
        CatalogDeltasFetch::Deltas(CatalogDeltasResponse {
            current_seq,
            deltas,
        })
    }

    fn build_snapshot(&self) -> CatalogSnapshotResponse {
        let mut playlists: Vec<Playlist> = self
            .playlists
            .values()
            .filter(|p| p.deleted_at.is_none())
            .cloned()
            .collect();
        playlists.sort_by_key(|p| p.playlist_id);

        let mut tracks: Vec<Track> = self
            .tracks
            .values()
            .filter(|t| t.deleted_at.is_none())
            .cloned()
            .collect();
        tracks.sort_by_key(|t| t.track_id);

        let mut tombstoned_tracks: Vec<Track> = self
            .tracks
            .values()
            .filter(|t| t.deleted_at.is_some())
            .cloned()
            .collect();
        tombstoned_tracks.sort_by_key(|t| t.track_id);

        let mut playlist_memberships: Vec<PlaylistMembership> = self
            .memberships
            .values()
            .filter(|m| {
                m.deleted_at.is_none()
                    && self
                        .playlists
                        .get(&m.playlist_id)
                        .is_some_and(|p| p.deleted_at.is_none())
                    && self
                        .tracks
                        .get(&m.track_id)
                        .is_some_and(|t| t.deleted_at.is_none())
            })
            .cloned()
            .collect();
        playlist_memberships.sort_by_key(|m| (m.playlist_id, m.track_id));

        let mut track_tags: Vec<TrackTag> = self
            .track_tags
            .values()
            .filter(|tt| {
                self.tracks
                    .get(&tt.track_id)
                    .is_some_and(|t| t.deleted_at.is_none())
            })
            .cloned()
            .collect();
        track_tags.sort_by(|a, b| (a.track_id, &a.field_name).cmp(&(b.track_id, &b.field_name)));

        let mut cover_art_blobs: Vec<CoverArtBlob> =
            self.cover_art_blobs.values().cloned().collect();
        cover_art_blobs.sort_by(|a, b| a.art_hash.cmp(&b.art_hash));

        let mut sync_conflicts: Vec<SyncConflict> = self.sync_conflicts.values().cloned().collect();
        sync_conflicts.sort_by_key(|c| (c.created_at, c.conflict_id));

        let mut duplicate_ignores: Vec<DuplicateIgnore> = self
            .duplicate_ignores
            .values()
            .filter(|di| {
                self.tracks
                    .get(&di.track_a_id)
                    .is_some_and(|t| t.deleted_at.is_none())
                    && self
                        .tracks
                        .get(&di.track_b_id)
                        .is_some_and(|t| t.deleted_at.is_none())
            })
            .cloned()
            .collect();
        duplicate_ignores.sort_by_key(|d| (d.track_a_id, d.track_b_id));

        CatalogSnapshotResponse {
            current_seq: self.current_seq(),
            playlists,
            tracks,
            playlist_memberships,
            track_tags,
            cover_art_blobs,
            sync_conflicts,
            duplicate_ignores,
            tombstoned_tracks,
        }
    }

    fn push_catalog_mutations(
        &mut self,
        device_id: Uuid,
        req: &CatalogMutationsRequest,
    ) -> Result<PushMutationsOutcome, CoreError> {
        if req.mutations.is_empty() {
            return Err(server_err(
                400,
                "empty_mutations",
                "mutations list must not be empty",
            ));
        }

        if let Some(existing) = self.idempotency_keys.get(&req.idempotency_key) {
            if existing.device_id != device_id {
                return Err(conflict_error(
                    "idempotency_key_conflict",
                    "idempotency_key belongs to another device",
                ));
            }
            return Ok(PushMutationsOutcome::Applied(existing.response.clone()));
        }

        let mut staged = self.clone();
        let server_now = truncate_utc_micros(Utc::now());
        let mut applied = Vec::with_capacity(req.mutations.len());
        let mut latest_seq = 0i64;

        for item in &req.mutations {
            let outcome = match staged.apply_single_mutation(device_id, server_now, item) {
                Ok(outcome) => outcome,
                Err(MutationExecError::Core(err)) => return Err(err),
                Err(MutationExecError::CaseCollision { message, collision }) => {
                    return Ok(PushMutationsOutcome::CaseCollision {
                        message,
                        collision: Some(collision),
                    });
                }
            };

            let (seq, new_version) = match outcome {
                LwwOutcome::Applied {
                    payload,
                    new_version,
                    op,
                    conflicts,
                    follow_ups,
                } => {
                    let mut max_seq = staged.append_changelog(
                        item.entity_type,
                        &item.entity_id,
                        op,
                        &payload,
                        device_id,
                    );
                    if let Some(follow_seq) = staged.append_follow_ups(&follow_ups, device_id) {
                        max_seq = max_seq.max(follow_seq);
                    }
                    for conflict in &conflicts {
                        let c_seq = staged.persist_conflict_and_changelog(conflict, device_id)?;
                        max_seq = max_seq.max(c_seq);
                    }
                    latest_seq = latest_seq.max(max_seq);
                    (max_seq, new_version)
                }
                LwwOutcome::KeptExisting {
                    existing_version,
                    conflicts,
                    follow_ups,
                } => {
                    let mut max_seq = staged
                        .append_follow_ups(&follow_ups, device_id)
                        .unwrap_or(0);
                    for conflict in &conflicts {
                        let c_seq = staged.persist_conflict_and_changelog(conflict, device_id)?;
                        max_seq = max_seq.max(c_seq);
                    }
                    if max_seq == 0 {
                        max_seq = staged.current_seq();
                    }
                    latest_seq = latest_seq.max(max_seq);
                    (max_seq, existing_version)
                }
            };

            applied.push(AppliedMutation {
                entity_type: item.entity_type,
                entity_id: item.entity_id.clone(),
                seq,
                new_version,
            });
        }

        let response = CatalogMutationsResponse {
            batch_seq: latest_seq,
            applied,
        };
        staged.idempotency_keys.insert(
            req.idempotency_key,
            IdempotencyRecord {
                device_id,
                response: response.clone(),
            },
        );
        staged.touch_device_sync(device_id);
        *self = staged;
        Ok(PushMutationsOutcome::Applied(response))
    }

    fn apply_single_mutation(
        &mut self,
        device_id: Uuid,
        server_now: DateTime<Utc>,
        item: &MutationItem,
    ) -> Result<LwwOutcome, MutationExecError> {
        match (item.op, item.entity_type) {
            (MutationOp::Upsert | MutationOp::Resurrect, CatalogEntityType::Playlist) => {
                let playlist: Playlist = serde_json::from_value(item.payload.clone())?;
                if playlist.playlist_id.to_string() != item.entity_id {
                    return Err(server_err(
                        400,
                        "entity_id_mismatch",
                        "playlist entity_id does not match payload.playlist_id",
                    )
                    .into());
                }
                self.apply_playlist_upsert(device_id, item.base_version, server_now, &playlist)
            }
            (MutationOp::Upsert | MutationOp::Resurrect, CatalogEntityType::Track) => {
                let track: Track = serde_json::from_value(item.payload.clone())?;
                if track.track_id.to_string() != item.entity_id {
                    return Err(server_err(
                        400,
                        "entity_id_mismatch",
                        "track entity_id does not match payload.track_id",
                    )
                    .into());
                }
                self.apply_track_upsert(device_id, item.base_version, server_now, &track)
            }
            (MutationOp::Upsert | MutationOp::Resurrect, CatalogEntityType::PlaylistMembership) => {
                let membership: PlaylistMembership = serde_json::from_value(item.payload.clone())?;
                if format!("{}:{}", membership.playlist_id, membership.track_id) != item.entity_id {
                    return Err(server_err(
                        400,
                        "entity_id_mismatch",
                        "playlist_membership entity_id must be '<playlist_id>:<track_id>'",
                    )
                    .into());
                }
                self.apply_membership_upsert(
                    device_id,
                    item.op,
                    item.base_version,
                    server_now,
                    &membership,
                )
            }
            (MutationOp::Upsert, CatalogEntityType::TrackTag) => {
                let tag: TrackTag = serde_json::from_value(item.payload.clone())?;
                if format!("{}:{}", tag.track_id, tag.field_name) != item.entity_id {
                    return Err(server_err(
                        400,
                        "entity_id_mismatch",
                        "track_tag entity_id must be '<track_id>:<field_name>'",
                    )
                    .into());
                }
                if let Err(msg) =
                    validate_track_tag_field(&tag.field_name, tag.field_value.as_deref())
                {
                    return Err(server_err(400, "invalid_tag_field", &msg).into());
                }
                self.apply_track_tag_upsert(device_id, item.base_version, server_now, &tag)
                    .map_err(Into::into)
            }
            (MutationOp::Upsert, CatalogEntityType::CoverArt) => {
                let art: CoverArtBlob = serde_json::from_value(item.payload.clone())?;
                if art.art_hash != item.entity_id {
                    return Err(server_err(
                        400,
                        "entity_id_mismatch",
                        "cover_art entity_id does not match payload.art_hash",
                    )
                    .into());
                }
                if art.byte_size <= 0 {
                    return Err(server_err(
                        400,
                        "invalid_cover_art",
                        "cover_art byte_size must be positive",
                    )
                    .into());
                }
                let updated = self.apply_cover_art_upsert(device_id, &art);
                Ok(LwwOutcome::Applied {
                    payload: serde_json::to_value(&updated)?,
                    new_version: 1,
                    op: MutationOp::Upsert,
                    conflicts: Vec::new(),
                    follow_ups: Vec::new(),
                })
            }
            (MutationOp::Upsert, CatalogEntityType::SyncConflict) => {
                let conflict: SyncConflict = serde_json::from_value(item.payload.clone())?;
                if conflict.conflict_id.to_string() != item.entity_id {
                    return Err(server_err(
                        400,
                        "entity_id_mismatch",
                        "sync_conflict entity_id does not match payload.conflict_id",
                    )
                    .into());
                }
                let persisted = self.insert_or_update_sync_conflict(&conflict);
                Ok(LwwOutcome::Applied {
                    payload: serde_json::to_value(&persisted)?,
                    new_version: 1,
                    op: MutationOp::Upsert,
                    conflicts: Vec::new(),
                    follow_ups: Vec::new(),
                })
            }
            (MutationOp::Tombstone, CatalogEntityType::PlaylistMembership) => {
                let membership: PlaylistMembership = serde_json::from_value(item.payload.clone())?;
                if format!("{}:{}", membership.playlist_id, membership.track_id) != item.entity_id {
                    return Err(server_err(
                        400,
                        "entity_id_mismatch",
                        "playlist_membership entity_id must be '<playlist_id>:<track_id>'",
                    )
                    .into());
                }
                self.apply_membership_tombstone(
                    device_id,
                    item.base_version,
                    server_now,
                    &membership,
                )
                .map_err(Into::into)
            }
            (MutationOp::Tombstone, CatalogEntityType::Playlist) => {
                let playlist: Playlist = serde_json::from_value(item.payload.clone())?;
                if playlist.playlist_id.to_string() != item.entity_id {
                    return Err(server_err(
                        400,
                        "entity_id_mismatch",
                        "playlist entity_id does not match payload.playlist_id",
                    )
                    .into());
                }
                self.apply_playlist_tombstone(device_id, item.base_version, server_now, &playlist)
                    .map_err(Into::into)
            }
            (MutationOp::Tombstone, CatalogEntityType::Track) => {
                let track: Track = serde_json::from_value(item.payload.clone())?;
                if track.track_id.to_string() != item.entity_id {
                    return Err(server_err(
                        400,
                        "entity_id_mismatch",
                        "track entity_id does not match payload.track_id",
                    )
                    .into());
                }
                self.apply_track_tombstone(device_id, item.base_version, server_now, &track)
                    .map_err(Into::into)
            }
            (MutationOp::Upsert, CatalogEntityType::DuplicateIgnore) => Err(server_err(
                400,
                "unsupported_op",
                "duplicate_ignores are managed via /hygiene/duplicate-ignores",
            )
            .into()),
            (MutationOp::Tombstone | MutationOp::Resurrect, _) => Err(server_err(
                400,
                "unsupported_op",
                "operation is only supported for playlist, track, and playlist_membership",
            )
            .into()),
        }
    }

    fn check_playlist_case_collision(
        &self,
        playlist_id: Uuid,
        name: &str,
    ) -> Result<(), MutationExecError> {
        let lower = name.to_lowercase();
        let colliding = self.playlists.values().any(|p| {
            p.deleted_at.is_none() && p.playlist_id != playlist_id && p.name.to_lowercase() == lower
        });
        if colliding {
            return Err(MutationExecError::CaseCollision {
                message: format!("playlist name '{name}' collides case-insensitively"),
                collision: CollisionErrorDetails {
                    entity_type: CatalogEntityType::Playlist,
                    entity_id: playlist_id.to_string(),
                    colliding_name: name.to_string(),
                },
            });
        }
        Ok(())
    }

    fn check_track_case_collision(
        &self,
        track_id: Uuid,
        canonical_filename: &str,
    ) -> Result<(), MutationExecError> {
        let lower = canonical_filename.to_lowercase();
        let colliding = self.tracks.values().any(|t| {
            t.deleted_at.is_none()
                && t.track_id != track_id
                && t.canonical_filename.to_lowercase() == lower
        });
        if colliding {
            return Err(MutationExecError::CaseCollision {
                message: format!(
                    "canonical_filename '{canonical_filename}' collides case-insensitively"
                ),
                collision: CollisionErrorDetails {
                    entity_type: CatalogEntityType::Track,
                    entity_id: track_id.to_string(),
                    colliding_name: canonical_filename.to_string(),
                },
            });
        }
        Ok(())
    }

    fn apply_playlist_upsert(
        &mut self,
        device_id: Uuid,
        base_version: i64,
        server_now: DateTime<Utc>,
        playlist: &Playlist,
    ) -> Result<LwwOutcome, MutationExecError> {
        let clamped_ts = clamp_edited_at(playlist.name_edited_at, server_now);

        let Some(existing) = self.playlists.get(&playlist.playlist_id).cloned() else {
            if base_version != 0 {
                return Err(
                    conflict_error("version_conflict", "playlist base_version mismatch").into(),
                );
            }
            self.check_playlist_case_collision(playlist.playlist_id, &playlist.name)?;
            let created = Playlist {
                playlist_id: playlist.playlist_id,
                name: playlist.name.clone(),
                name_edited_at: clamped_ts,
                name_edited_by: device_id,
                version: 1,
                deleted_at: None,
                deleted_by: None,
            };
            self.playlists.insert(created.playlist_id, created.clone());
            return Ok(LwwOutcome::Applied {
                payload: serde_json::to_value(&created)?,
                new_version: created.version,
                op: MutationOp::Upsert,
                conflicts: Vec::new(),
                follow_ups: Vec::new(),
            });
        };

        let was_tombstoned = existing.deleted_at.is_some();
        let name_edited = playlist.name != existing.name;
        if base_version == existing.version || was_tombstoned {
            let use_incoming = base_version == existing.version
                || !name_edited
                || lww_incoming_wins(
                    clamped_ts,
                    device_id,
                    existing.name_edited_at,
                    existing.name_edited_by,
                );
            let (target_name, target_ts, target_by) = if use_incoming {
                (playlist.name.clone(), clamped_ts, device_id)
            } else {
                (
                    existing.name.clone(),
                    existing.name_edited_at,
                    existing.name_edited_by,
                )
            };
            self.check_playlist_case_collision(playlist.playlist_id, &target_name)?;

            let updated = Playlist {
                playlist_id: existing.playlist_id,
                name: target_name,
                name_edited_at: target_ts,
                name_edited_by: target_by,
                version: existing.version + 1,
                deleted_at: None,
                deleted_by: None,
            };
            self.playlists.insert(updated.playlist_id, updated.clone());

            let mut conflicts = Vec::new();
            if was_tombstoned {
                conflicts.push(make_resurrection_conflict(
                    LwwConflictTarget {
                        entity_type: CatalogEntityType::Playlist,
                        entity_id: updated.playlist_id.to_string(),
                        track_id: None,
                        playlist_id: Some(updated.playlist_id),
                        field_name: "name",
                    },
                    LwwConflictSide {
                        value: Some(updated.name.clone()),
                        edited_at: updated.name_edited_at,
                        device_id: updated.name_edited_by,
                    },
                    existing.deleted_at,
                    existing.deleted_by,
                    server_now,
                ));
                if base_version != existing.version && name_edited {
                    let (winner, loser) = if use_incoming {
                        (
                            LwwConflictSide {
                                value: Some(updated.name.clone()),
                                edited_at: updated.name_edited_at,
                                device_id: updated.name_edited_by,
                            },
                            LwwConflictSide {
                                value: Some(existing.name),
                                edited_at: existing.name_edited_at,
                                device_id: existing.name_edited_by,
                            },
                        )
                    } else {
                        (
                            LwwConflictSide {
                                value: Some(updated.name.clone()),
                                edited_at: updated.name_edited_at,
                                device_id: updated.name_edited_by,
                            },
                            LwwConflictSide {
                                value: Some(playlist.name.clone()),
                                edited_at: clamped_ts,
                                device_id,
                            },
                        )
                    };
                    conflicts.push(make_lww_conflict(
                        LwwConflictTarget {
                            entity_type: CatalogEntityType::Playlist,
                            entity_id: updated.playlist_id.to_string(),
                            track_id: None,
                            playlist_id: Some(updated.playlist_id),
                            field_name: "name",
                        },
                        winner,
                        loser,
                        server_now,
                    ));
                }
            }

            return Ok(LwwOutcome::Applied {
                payload: serde_json::to_value(&updated)?,
                new_version: updated.version,
                op: if was_tombstoned {
                    MutationOp::Resurrect
                } else {
                    MutationOp::Upsert
                },
                conflicts,
                follow_ups: Vec::new(),
            });
        }

        if !name_edited {
            return Ok(LwwOutcome::KeptExisting {
                existing_version: existing.version,
                conflicts: Vec::new(),
                follow_ups: Vec::new(),
            });
        }

        if lww_incoming_wins(
            clamped_ts,
            device_id,
            existing.name_edited_at,
            existing.name_edited_by,
        ) {
            self.check_playlist_case_collision(playlist.playlist_id, &playlist.name)?;
            let updated = Playlist {
                playlist_id: existing.playlist_id,
                name: playlist.name.clone(),
                name_edited_at: clamped_ts,
                name_edited_by: device_id,
                version: existing.version + 1,
                deleted_at: None,
                deleted_by: None,
            };
            self.playlists.insert(updated.playlist_id, updated.clone());
            let conflict = make_lww_conflict(
                LwwConflictTarget {
                    entity_type: CatalogEntityType::Playlist,
                    entity_id: updated.playlist_id.to_string(),
                    track_id: None,
                    playlist_id: Some(updated.playlist_id),
                    field_name: "name",
                },
                LwwConflictSide {
                    value: Some(updated.name.clone()),
                    edited_at: updated.name_edited_at,
                    device_id: updated.name_edited_by,
                },
                LwwConflictSide {
                    value: Some(existing.name),
                    edited_at: existing.name_edited_at,
                    device_id: existing.name_edited_by,
                },
                server_now,
            );
            Ok(LwwOutcome::Applied {
                payload: serde_json::to_value(&updated)?,
                new_version: updated.version,
                op: MutationOp::Upsert,
                conflicts: vec![conflict],
                follow_ups: Vec::new(),
            })
        } else {
            let conflict = make_lww_conflict(
                LwwConflictTarget {
                    entity_type: CatalogEntityType::Playlist,
                    entity_id: existing.playlist_id.to_string(),
                    track_id: None,
                    playlist_id: Some(existing.playlist_id),
                    field_name: "name",
                },
                LwwConflictSide {
                    value: Some(existing.name),
                    edited_at: existing.name_edited_at,
                    device_id: existing.name_edited_by,
                },
                LwwConflictSide {
                    value: Some(playlist.name.clone()),
                    edited_at: clamped_ts,
                    device_id,
                },
                server_now,
            );
            Ok(LwwOutcome::KeptExisting {
                existing_version: existing.version,
                conflicts: vec![conflict],
                follow_ups: Vec::new(),
            })
        }
    }

    fn apply_track_upsert(
        &mut self,
        device_id: Uuid,
        base_version: i64,
        server_now: DateTime<Utc>,
        track: &Track,
    ) -> Result<LwwOutcome, MutationExecError> {
        let clamped_ts = clamp_edited_at(track.filename_edited_at, server_now);

        let Some(existing) = self.tracks.get(&track.track_id).cloned() else {
            if base_version != 0 {
                return Err(
                    conflict_error("version_conflict", "track base_version mismatch").into(),
                );
            }
            self.check_track_case_collision(track.track_id, &track.canonical_filename)?;
            let created = Track {
                canonical_filename: track.canonical_filename.clone(),
                filename_edited_at: clamped_ts,
                filename_edited_by: device_id,
                version: 1,
                deleted_at: None,
                deleted_by: None,
                ..track.clone()
            };
            self.tracks.insert(created.track_id, created.clone());
            self.record_blob_deliveries_for_upsert(
                BlobKind::Track,
                &created.track_id.to_string(),
                device_id,
            );
            return Ok(LwwOutcome::Applied {
                payload: serde_json::to_value(&created)?,
                new_version: created.version,
                op: MutationOp::Upsert,
                conflicts: Vec::new(),
                follow_ups: Vec::new(),
            });
        };

        let was_tombstoned = existing.deleted_at.is_some();
        let filename_edited = track.canonical_filename != existing.canonical_filename;
        let next_blob_state = if existing.blob_state == "delivered" {
            "delivered".to_string()
        } else {
            track.blob_state.clone()
        };

        if base_version == existing.version || was_tombstoned {
            let use_incoming = base_version == existing.version
                || !filename_edited
                || lww_incoming_wins(
                    clamped_ts,
                    device_id,
                    existing.filename_edited_at,
                    existing.filename_edited_by,
                );
            let (target_filename, target_ts, target_by) = if use_incoming {
                (track.canonical_filename.clone(), clamped_ts, device_id)
            } else {
                (
                    existing.canonical_filename.clone(),
                    existing.filename_edited_at,
                    existing.filename_edited_by,
                )
            };
            self.check_track_case_collision(track.track_id, &target_filename)?;

            let updated = Track {
                canonical_filename: target_filename,
                filename_edited_at: target_ts,
                filename_edited_by: target_by,
                blob_state: next_blob_state,
                version: existing.version + 1,
                deleted_at: None,
                deleted_by: None,
                ..existing.clone()
            };
            self.tracks.insert(updated.track_id, updated.clone());

            let mut follow_ups = Vec::new();
            let mut conflicts = Vec::new();
            if was_tombstoned {
                self.restore_track_deliveries_on_resurrection(updated.track_id, device_id);
                self.ensure_track_has_live_membership(updated.track_id, &mut follow_ups)?;
                conflicts.push(make_resurrection_conflict(
                    LwwConflictTarget {
                        entity_type: CatalogEntityType::Track,
                        entity_id: updated.track_id.to_string(),
                        track_id: Some(updated.track_id),
                        playlist_id: None,
                        field_name: "canonical_filename",
                    },
                    LwwConflictSide {
                        value: Some(updated.canonical_filename.clone()),
                        edited_at: updated.filename_edited_at,
                        device_id: updated.filename_edited_by,
                    },
                    existing.deleted_at,
                    existing.deleted_by,
                    server_now,
                ));
                if base_version != existing.version && filename_edited {
                    let (winner, loser) = if use_incoming {
                        (
                            LwwConflictSide {
                                value: Some(updated.canonical_filename.clone()),
                                edited_at: updated.filename_edited_at,
                                device_id: updated.filename_edited_by,
                            },
                            LwwConflictSide {
                                value: Some(existing.canonical_filename),
                                edited_at: existing.filename_edited_at,
                                device_id: existing.filename_edited_by,
                            },
                        )
                    } else {
                        (
                            LwwConflictSide {
                                value: Some(updated.canonical_filename.clone()),
                                edited_at: updated.filename_edited_at,
                                device_id: updated.filename_edited_by,
                            },
                            LwwConflictSide {
                                value: Some(track.canonical_filename.clone()),
                                edited_at: clamped_ts,
                                device_id,
                            },
                        )
                    };
                    conflicts.push(make_lww_conflict(
                        LwwConflictTarget {
                            entity_type: CatalogEntityType::Track,
                            entity_id: updated.track_id.to_string(),
                            track_id: Some(updated.track_id),
                            playlist_id: None,
                            field_name: "canonical_filename",
                        },
                        winner,
                        loser,
                        server_now,
                    ));
                }
            }
            self.record_blob_deliveries_for_upsert(
                BlobKind::Track,
                &updated.track_id.to_string(),
                device_id,
            );
            return Ok(LwwOutcome::Applied {
                payload: serde_json::to_value(&updated)?,
                new_version: updated.version,
                op: if was_tombstoned {
                    MutationOp::Resurrect
                } else {
                    MutationOp::Upsert
                },
                conflicts,
                follow_ups,
            });
        }

        if !filename_edited {
            self.record_blob_deliveries_for_upsert(
                BlobKind::Track,
                &existing.track_id.to_string(),
                device_id,
            );
            return Ok(LwwOutcome::KeptExisting {
                existing_version: existing.version,
                conflicts: Vec::new(),
                follow_ups: Vec::new(),
            });
        }

        if lww_incoming_wins(
            clamped_ts,
            device_id,
            existing.filename_edited_at,
            existing.filename_edited_by,
        ) {
            self.check_track_case_collision(track.track_id, &track.canonical_filename)?;
            let updated = Track {
                canonical_filename: track.canonical_filename.clone(),
                filename_edited_at: clamped_ts,
                filename_edited_by: device_id,
                blob_state: next_blob_state,
                version: existing.version + 1,
                deleted_at: None,
                deleted_by: None,
                ..existing.clone()
            };
            self.tracks.insert(updated.track_id, updated.clone());
            self.record_blob_deliveries_for_upsert(
                BlobKind::Track,
                &updated.track_id.to_string(),
                device_id,
            );
            let conflict = make_lww_conflict(
                LwwConflictTarget {
                    entity_type: CatalogEntityType::Track,
                    entity_id: updated.track_id.to_string(),
                    track_id: Some(updated.track_id),
                    playlist_id: None,
                    field_name: "canonical_filename",
                },
                LwwConflictSide {
                    value: Some(updated.canonical_filename.clone()),
                    edited_at: updated.filename_edited_at,
                    device_id: updated.filename_edited_by,
                },
                LwwConflictSide {
                    value: Some(existing.canonical_filename),
                    edited_at: existing.filename_edited_at,
                    device_id: existing.filename_edited_by,
                },
                server_now,
            );
            Ok(LwwOutcome::Applied {
                payload: serde_json::to_value(&updated)?,
                new_version: updated.version,
                op: MutationOp::Upsert,
                conflicts: vec![conflict],
                follow_ups: Vec::new(),
            })
        } else {
            self.record_blob_deliveries_for_upsert(
                BlobKind::Track,
                &existing.track_id.to_string(),
                device_id,
            );
            let conflict = make_lww_conflict(
                LwwConflictTarget {
                    entity_type: CatalogEntityType::Track,
                    entity_id: existing.track_id.to_string(),
                    track_id: Some(existing.track_id),
                    playlist_id: None,
                    field_name: "canonical_filename",
                },
                LwwConflictSide {
                    value: Some(existing.canonical_filename),
                    edited_at: existing.filename_edited_at,
                    device_id: existing.filename_edited_by,
                },
                LwwConflictSide {
                    value: Some(track.canonical_filename.clone()),
                    edited_at: clamped_ts,
                    device_id,
                },
                server_now,
            );
            Ok(LwwOutcome::KeptExisting {
                existing_version: existing.version,
                conflicts: vec![conflict],
                follow_ups: Vec::new(),
            })
        }
    }

    fn apply_membership_upsert(
        &mut self,
        device_id: Uuid,
        item_op: MutationOp,
        base_version: i64,
        server_now: DateTime<Utc>,
        membership: &PlaylistMembership,
    ) -> Result<LwwOutcome, MutationExecError> {
        let parent_playlist = self
            .playlists
            .get(&membership.playlist_id)
            .cloned()
            .ok_or_else(|| server_err(404, "playlist_not_found", "playlist does not exist"))?;
        let parent_track = self
            .tracks
            .get(&membership.track_id)
            .cloned()
            .ok_or_else(|| server_err(404, "track_not_found", "track does not exist"))?;

        let clamped_ts = clamp_edited_at(membership.added_at, server_now);
        let key = (membership.playlist_id, membership.track_id);

        if let Some(existing) = self.memberships.get(&key).cloned() {
            if existing.deleted_at.is_none() {
                if base_version == 0 && item_op == MutationOp::Upsert {
                    return Ok(LwwOutcome::KeptExisting {
                        existing_version: existing.version,
                        conflicts: Vec::new(),
                        follow_ups: Vec::new(),
                    });
                }
                if base_version != existing.version && item_op != MutationOp::Resurrect {
                    return Err(conflict_error(
                        "version_conflict",
                        "playlist_membership base_version mismatch",
                    )
                    .into());
                }
                let updated = PlaylistMembership {
                    playlist_id: existing.playlist_id,
                    track_id: existing.track_id,
                    added_at: clamped_ts,
                    added_by: device_id,
                    version: existing.version + 1,
                    deleted_at: None,
                    deleted_by: None,
                };
                self.memberships.insert(key, updated.clone());
                return Ok(LwwOutcome::Applied {
                    payload: serde_json::to_value(&updated)?,
                    new_version: updated.version,
                    op: MutationOp::Upsert,
                    conflicts: Vec::new(),
                    follow_ups: Vec::new(),
                });
            }

            if base_version != 0 && base_version > existing.version {
                return Err(conflict_error(
                    "version_conflict",
                    "playlist_membership base_version mismatch",
                )
                .into());
            }

            let updated = PlaylistMembership {
                playlist_id: existing.playlist_id,
                track_id: existing.track_id,
                added_at: clamped_ts,
                added_by: device_id,
                version: existing.version + 1,
                deleted_at: None,
                deleted_by: None,
            };
            self.memberships.insert(key, updated.clone());

            let mut follow_ups = Vec::new();
            if parent_playlist.deleted_at.is_some() {
                self.resurrect_playlist_if_tombstoned(membership.playlist_id, &mut follow_ups)?;
            }
            if parent_track.deleted_at.is_some() {
                self.resurrect_track_if_tombstoned(
                    membership.track_id,
                    device_id,
                    &mut follow_ups,
                )?;
            }

            let conflict = make_resurrection_conflict(
                LwwConflictTarget {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{}:{}", updated.playlist_id, updated.track_id),
                    track_id: Some(updated.track_id),
                    playlist_id: Some(updated.playlist_id),
                    field_name: "membership",
                },
                LwwConflictSide {
                    value: Some("present".to_string()),
                    edited_at: updated.added_at,
                    device_id: updated.added_by,
                },
                existing.deleted_at,
                existing.deleted_by,
                server_now,
            );
            return Ok(LwwOutcome::Applied {
                payload: serde_json::to_value(&updated)?,
                new_version: updated.version,
                op: MutationOp::Resurrect,
                conflicts: vec![conflict],
                follow_ups,
            });
        }

        if base_version != 0 {
            return Err(conflict_error(
                "version_conflict",
                "playlist_membership base_version mismatch",
            )
            .into());
        }

        let created = PlaylistMembership {
            playlist_id: membership.playlist_id,
            track_id: membership.track_id,
            added_at: clamped_ts,
            added_by: device_id,
            version: 1,
            deleted_at: None,
            deleted_by: None,
        };
        self.memberships.insert(key, created.clone());

        let mut follow_ups = Vec::new();
        let playlist_resurrected = if parent_playlist.deleted_at.is_some() {
            self.resurrect_playlist_if_tombstoned(membership.playlist_id, &mut follow_ups)?;
            true
        } else {
            false
        };
        let conflict = if parent_track.deleted_at.is_some() {
            self.resurrect_track_if_tombstoned(membership.track_id, device_id, &mut follow_ups)?;
            Some(make_resurrection_conflict(
                LwwConflictTarget {
                    entity_type: CatalogEntityType::Track,
                    entity_id: created.track_id.to_string(),
                    track_id: Some(created.track_id),
                    playlist_id: Some(created.playlist_id),
                    field_name: "membership",
                },
                LwwConflictSide {
                    value: Some("present".to_string()),
                    edited_at: created.added_at,
                    device_id: created.added_by,
                },
                parent_track.deleted_at,
                parent_track.deleted_by,
                server_now,
            ))
        } else if playlist_resurrected {
            Some(make_resurrection_conflict(
                LwwConflictTarget {
                    entity_type: CatalogEntityType::Playlist,
                    entity_id: created.playlist_id.to_string(),
                    track_id: Some(created.track_id),
                    playlist_id: Some(created.playlist_id),
                    field_name: "membership",
                },
                LwwConflictSide {
                    value: Some("present".to_string()),
                    edited_at: created.added_at,
                    device_id: created.added_by,
                },
                parent_playlist.deleted_at,
                parent_playlist.deleted_by,
                server_now,
            ))
        } else {
            None
        };

        Ok(LwwOutcome::Applied {
            payload: serde_json::to_value(&created)?,
            new_version: created.version,
            op: MutationOp::Upsert,
            conflicts: conflict.into_iter().collect(),
            follow_ups,
        })
    }

    fn apply_track_tag_upsert(
        &mut self,
        device_id: Uuid,
        base_version: i64,
        server_now: DateTime<Utc>,
        tag: &TrackTag,
    ) -> Result<LwwOutcome, CoreError> {
        let parent_track = self
            .tracks
            .get(&tag.track_id)
            .cloned()
            .ok_or_else(|| server_err(404, "track_not_found", "track does not exist"))?;

        let clamped_ts = clamp_edited_at(tag.edited_at, server_now);
        let key = (tag.track_id, tag.field_name.clone());

        let Some(existing) = self.track_tags.get(&key).cloned() else {
            if base_version != 0 {
                return Err(conflict_error(
                    "version_conflict",
                    "track_tag base_version mismatch",
                ));
            }
            let created = TrackTag {
                track_id: tag.track_id,
                field_name: tag.field_name.clone(),
                field_value: tag.field_value.clone(),
                edited_at: clamped_ts,
                edited_by: device_id,
                version: 1,
            };
            self.track_tags.insert(key, created.clone());
            let mut follow_ups = Vec::new();
            let conflicts = if parent_track.deleted_at.is_some() {
                vec![self.resurrect_parent_track_for_tag(
                    &created,
                    device_id,
                    parent_track.deleted_at,
                    parent_track.deleted_by,
                    server_now,
                    &mut follow_ups,
                )?]
            } else {
                Vec::new()
            };
            return Ok(LwwOutcome::Applied {
                payload: serde_json::to_value(&created)?,
                new_version: created.version,
                op: MutationOp::Upsert,
                conflicts,
                follow_ups,
            });
        };

        if base_version == existing.version {
            let updated = TrackTag {
                track_id: existing.track_id,
                field_name: existing.field_name,
                field_value: tag.field_value.clone(),
                edited_at: clamped_ts,
                edited_by: device_id,
                version: existing.version + 1,
            };
            self.track_tags.insert(key, updated.clone());
            let mut follow_ups = Vec::new();
            let conflicts = if parent_track.deleted_at.is_some() {
                vec![self.resurrect_parent_track_for_tag(
                    &updated,
                    device_id,
                    parent_track.deleted_at,
                    parent_track.deleted_by,
                    server_now,
                    &mut follow_ups,
                )?]
            } else {
                Vec::new()
            };
            return Ok(LwwOutcome::Applied {
                payload: serde_json::to_value(&updated)?,
                new_version: updated.version,
                op: MutationOp::Upsert,
                conflicts,
                follow_ups,
            });
        }

        if tag.field_value == existing.field_value {
            if parent_track.deleted_at.is_some() {
                let mut follow_ups = Vec::new();
                let conflict = self.resurrect_parent_track_for_tag(
                    &existing,
                    device_id,
                    parent_track.deleted_at,
                    parent_track.deleted_by,
                    server_now,
                    &mut follow_ups,
                )?;
                return Ok(LwwOutcome::KeptExisting {
                    existing_version: existing.version,
                    conflicts: vec![conflict],
                    follow_ups,
                });
            }
            return Ok(LwwOutcome::KeptExisting {
                existing_version: existing.version,
                conflicts: Vec::new(),
                follow_ups: Vec::new(),
            });
        }

        let entity_id = format!("{}:{}", tag.track_id, tag.field_name);
        if lww_incoming_wins(
            clamped_ts,
            device_id,
            existing.edited_at,
            existing.edited_by,
        ) {
            let updated = TrackTag {
                track_id: existing.track_id,
                field_name: existing.field_name.clone(),
                field_value: tag.field_value.clone(),
                edited_at: clamped_ts,
                edited_by: device_id,
                version: existing.version + 1,
            };
            self.track_tags.insert(key, updated.clone());
            let mut follow_ups = Vec::new();
            let mut conflicts = Vec::new();
            if parent_track.deleted_at.is_some() {
                conflicts.push(self.resurrect_parent_track_for_tag(
                    &updated,
                    device_id,
                    parent_track.deleted_at,
                    parent_track.deleted_by,
                    server_now,
                    &mut follow_ups,
                )?);
            }
            conflicts.push(make_lww_conflict(
                LwwConflictTarget {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id,
                    track_id: Some(updated.track_id),
                    playlist_id: None,
                    field_name: &updated.field_name,
                },
                LwwConflictSide {
                    value: updated.field_value.clone(),
                    edited_at: updated.edited_at,
                    device_id: updated.edited_by,
                },
                LwwConflictSide {
                    value: existing.field_value,
                    edited_at: existing.edited_at,
                    device_id: existing.edited_by,
                },
                server_now,
            ));
            Ok(LwwOutcome::Applied {
                payload: serde_json::to_value(&updated)?,
                new_version: updated.version,
                op: MutationOp::Upsert,
                conflicts,
                follow_ups,
            })
        } else {
            let mut follow_ups = Vec::new();
            let mut conflicts = Vec::new();
            if parent_track.deleted_at.is_some() {
                conflicts.push(self.resurrect_parent_track_for_tag(
                    &existing,
                    device_id,
                    parent_track.deleted_at,
                    parent_track.deleted_by,
                    server_now,
                    &mut follow_ups,
                )?);
            }
            conflicts.push(make_lww_conflict(
                LwwConflictTarget {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id,
                    track_id: Some(existing.track_id),
                    playlist_id: None,
                    field_name: &existing.field_name,
                },
                LwwConflictSide {
                    value: existing.field_value,
                    edited_at: existing.edited_at,
                    device_id: existing.edited_by,
                },
                LwwConflictSide {
                    value: tag.field_value.clone(),
                    edited_at: clamped_ts,
                    device_id,
                },
                server_now,
            ));
            Ok(LwwOutcome::KeptExisting {
                existing_version: existing.version,
                conflicts,
                follow_ups,
            })
        }
    }

    fn apply_cover_art_upsert(&mut self, device_id: Uuid, art: &CoverArtBlob) -> CoverArtBlob {
        let out = match self.cover_art_blobs.get_mut(&art.art_hash) {
            Some(existing) => {
                existing.mime_type = art.mime_type.clone();
                existing.byte_size = art.byte_size;
                existing.clone()
            }
            None => {
                let inserted = CoverArtBlob {
                    art_hash: art.art_hash.clone(),
                    mime_type: art.mime_type.clone(),
                    byte_size: art.byte_size,
                    r2_key: art.r2_key.clone(),
                    created_at: truncate_utc_micros(Utc::now()),
                };
                self.cover_art_blobs
                    .insert(inserted.art_hash.clone(), inserted.clone());
                inserted
            }
        };
        self.record_blob_deliveries_for_upsert(BlobKind::CoverArt, &out.art_hash, device_id);
        out
    }

    fn insert_or_update_sync_conflict(&mut self, conflict: &SyncConflict) -> SyncConflict {
        let entry = self
            .sync_conflicts
            .entry(conflict.conflict_id)
            .and_modify(|existing| {
                if conflict.resolved_at.is_some() {
                    existing.resolved_at = conflict.resolved_at;
                }
                if conflict.resolution.is_some() {
                    existing.resolution = conflict.resolution;
                }
                if conflict.resolved_by.is_some() {
                    existing.resolved_by = conflict.resolved_by;
                }
            })
            .or_insert_with(|| conflict.clone());
        entry.clone()
    }

    fn persist_conflict_and_changelog(
        &mut self,
        conflict: &SyncConflict,
        origin_device_id: Uuid,
    ) -> Result<i64, CoreError> {
        let persisted = self.insert_or_update_sync_conflict(conflict);
        let payload = serde_json::to_value(&persisted)?;
        Ok(self.append_changelog(
            CatalogEntityType::SyncConflict,
            &persisted.conflict_id.to_string(),
            MutationOp::Upsert,
            &payload,
            origin_device_id,
        ))
    }

    fn apply_membership_tombstone(
        &mut self,
        device_id: Uuid,
        base_version: i64,
        server_now: DateTime<Utc>,
        membership: &PlaylistMembership,
    ) -> Result<LwwOutcome, CoreError> {
        let key = (membership.playlist_id, membership.track_id);
        let existing = self.memberships.get(&key).cloned().ok_or_else(|| {
            server_err(
                404,
                "membership_not_found",
                "playlist_membership does not exist",
            )
        })?;

        if existing.deleted_at.is_some() {
            return Ok(LwwOutcome::KeptExisting {
                existing_version: existing.version,
                conflicts: Vec::new(),
                follow_ups: Vec::new(),
            });
        }
        if existing.version != base_version {
            return Err(conflict_error(
                "version_conflict",
                "playlist_membership base_version mismatch",
            ));
        }

        let deleted_at = truncate_utc_micros(server_now);
        let updated = PlaylistMembership {
            deleted_at: Some(deleted_at),
            deleted_by: Some(device_id),
            version: existing.version + 1,
            ..existing
        };
        self.memberships.insert(key, updated.clone());

        let mut follow_ups = Vec::new();
        self.tombstone_track_if_orphan(
            membership.track_id,
            device_id,
            deleted_at,
            &mut follow_ups,
        )?;

        Ok(LwwOutcome::Applied {
            payload: serde_json::to_value(&updated)?,
            new_version: updated.version,
            op: MutationOp::Tombstone,
            conflicts: Vec::new(),
            follow_ups,
        })
    }

    fn apply_playlist_tombstone(
        &mut self,
        device_id: Uuid,
        base_version: i64,
        server_now: DateTime<Utc>,
        playlist: &Playlist,
    ) -> Result<LwwOutcome, CoreError> {
        let existing = self
            .playlists
            .get(&playlist.playlist_id)
            .cloned()
            .ok_or_else(|| server_err(404, "playlist_not_found", "playlist does not exist"))?;

        if existing.deleted_at.is_some() {
            return Ok(LwwOutcome::KeptExisting {
                existing_version: existing.version,
                conflicts: Vec::new(),
                follow_ups: Vec::new(),
            });
        }
        if existing.version != base_version {
            return Err(conflict_error(
                "version_conflict",
                "playlist base_version mismatch",
            ));
        }

        let deleted_at = truncate_utc_micros(server_now);
        let updated = Playlist {
            deleted_at: Some(deleted_at),
            deleted_by: Some(device_id),
            version: existing.version + 1,
            ..existing
        };
        self.playlists.insert(updated.playlist_id, updated.clone());

        let mut member_keys: Vec<(Uuid, Uuid)> = self
            .memberships
            .values()
            .filter(|m| m.playlist_id == updated.playlist_id && m.deleted_at.is_none())
            .map(|m| (m.playlist_id, m.track_id))
            .collect();
        member_keys.sort();

        let mut follow_ups = Vec::new();
        for key in member_keys {
            if let Some(m) = self.memberships.get_mut(&key) {
                m.deleted_at = Some(deleted_at);
                m.deleted_by = Some(device_id);
                m.version += 1;
                let snapshot = m.clone();
                follow_ups.push(to_follow_up(
                    CatalogEntityType::PlaylistMembership,
                    format!("{}:{}", snapshot.playlist_id, snapshot.track_id),
                    MutationOp::Tombstone,
                    &snapshot,
                )?);
                self.tombstone_track_if_orphan(
                    snapshot.track_id,
                    device_id,
                    deleted_at,
                    &mut follow_ups,
                )?;
            }
        }

        Ok(LwwOutcome::Applied {
            payload: serde_json::to_value(&updated)?,
            new_version: updated.version,
            op: MutationOp::Tombstone,
            conflicts: Vec::new(),
            follow_ups,
        })
    }

    fn apply_track_tombstone(
        &mut self,
        device_id: Uuid,
        base_version: i64,
        server_now: DateTime<Utc>,
        track: &Track,
    ) -> Result<LwwOutcome, CoreError> {
        let existing = self
            .tracks
            .get(&track.track_id)
            .cloned()
            .ok_or_else(|| server_err(404, "track_not_found", "track does not exist"))?;

        if existing.deleted_at.is_some() {
            return Ok(LwwOutcome::KeptExisting {
                existing_version: existing.version,
                conflicts: Vec::new(),
                follow_ups: Vec::new(),
            });
        }
        if existing.version != base_version {
            return Err(conflict_error(
                "version_conflict",
                "track base_version mismatch",
            ));
        }

        let deleted_at = truncate_utc_micros(server_now);
        let (track_follow, follow_ups) = self
            .tombstone_live_track_and_memberships(track.track_id, device_id, deleted_at)?
            .ok_or_else(|| server_err(404, "track_not_found", "track does not exist"))?;

        let new_version = track_follow
            .payload
            .get("version")
            .and_then(|v| v.as_i64())
            .unwrap_or(existing.version + 1);

        Ok(LwwOutcome::Applied {
            payload: track_follow.payload,
            new_version,
            op: MutationOp::Tombstone,
            conflicts: Vec::new(),
            follow_ups,
        })
    }

    fn tombstone_track_if_live(
        &mut self,
        track_id: Uuid,
        device_id: Uuid,
        deleted_at: DateTime<Utc>,
    ) -> Result<Option<CatalogFollowUp>, CoreError> {
        let Some(track) = self.tracks.get_mut(&track_id) else {
            return Ok(None);
        };
        if track.deleted_at.is_some() {
            return Ok(None);
        }
        track.deleted_at = Some(deleted_at);
        track.deleted_by = Some(device_id);
        track.version += 1;
        let updated = track.clone();

        let track_id_str = track_id.to_string();
        let kind_str = BlobKind::Track.as_str();
        for ((k, id, dev_id), state) in &mut self.blob_deliveries {
            if *k == kind_str
                && *id == track_id_str
                && (*state == BlobDeliveryState::Pending || *dev_id == device_id)
            {
                *state = BlobDeliveryState::NotNeeded;
            }
        }
        self.r2_staged_blobs.remove(&(kind_str, track_id_str));

        Ok(Some(to_follow_up(
            CatalogEntityType::Track,
            updated.track_id.to_string(),
            MutationOp::Tombstone,
            &updated,
        )?))
    }

    fn tombstone_track_if_orphan(
        &mut self,
        track_id: Uuid,
        device_id: Uuid,
        deleted_at: DateTime<Utc>,
        follow_ups: &mut Vec<CatalogFollowUp>,
    ) -> Result<(), CoreError> {
        let live_remaining = self
            .memberships
            .values()
            .filter(|m| m.track_id == track_id && m.deleted_at.is_none())
            .count();
        if live_remaining == 0
            && let Some(follow_up) =
                self.tombstone_track_if_live(track_id, device_id, deleted_at)?
        {
            follow_ups.push(follow_up);
        }
        Ok(())
    }

    fn tombstone_live_track_and_memberships(
        &mut self,
        track_id: Uuid,
        device_id: Uuid,
        deleted_at: DateTime<Utc>,
    ) -> Result<Option<(CatalogFollowUp, Vec<CatalogFollowUp>)>, CoreError> {
        let Some(track_follow) = self.tombstone_track_if_live(track_id, device_id, deleted_at)?
        else {
            return Ok(None);
        };

        let mut member_keys: Vec<(Uuid, Uuid)> = self
            .memberships
            .values()
            .filter(|m| m.track_id == track_id && m.deleted_at.is_none())
            .map(|m| (m.playlist_id, m.track_id))
            .collect();
        member_keys.sort();

        let mut follow_ups = Vec::with_capacity(member_keys.len());
        for key in member_keys {
            if let Some(m) = self.memberships.get_mut(&key) {
                m.deleted_at = Some(deleted_at);
                m.deleted_by = Some(device_id);
                m.version += 1;
                let snapshot = m.clone();
                follow_ups.push(to_follow_up(
                    CatalogEntityType::PlaylistMembership,
                    format!("{}:{}", snapshot.playlist_id, snapshot.track_id),
                    MutationOp::Tombstone,
                    &snapshot,
                )?);
            }
        }
        Ok(Some((track_follow, follow_ups)))
    }

    fn record_blob_deliveries_for_upsert(
        &mut self,
        kind: BlobKind,
        blob_id: &str,
        origin_device_id: Uuid,
    ) {
        let kind_str = kind.as_str();
        self.blob_deliveries.insert(
            (kind_str, blob_id.to_string(), origin_device_id),
            BlobDeliveryState::Delivered,
        );
        let active_others: Vec<Uuid> = self
            .devices
            .values()
            .filter(|d| d.revoked_at.is_none() && d.device_id != origin_device_id)
            .map(|d| d.device_id)
            .collect();
        for dev_id in active_others {
            self.blob_deliveries
                .entry((kind_str, blob_id.to_string(), dev_id))
                .or_insert(BlobDeliveryState::Pending);
        }
    }

    fn restore_track_deliveries_on_resurrection(&mut self, track_id: Uuid, origin_device_id: Uuid) {
        let kind_str = BlobKind::Track.as_str();
        let track_id_str = track_id.to_string();
        for ((k, id, dev_id), state) in &mut self.blob_deliveries {
            if *k == kind_str
                && *id == track_id_str
                && (*state == BlobDeliveryState::NotNeeded
                    || (*state == BlobDeliveryState::Delivered && *dev_id != origin_device_id))
            {
                *state = BlobDeliveryState::Pending;
            }
        }
        let active_devices: Vec<Uuid> = self
            .devices
            .values()
            .filter(|d| d.revoked_at.is_none())
            .map(|d| d.device_id)
            .collect();
        for dev_id in active_devices {
            self.blob_deliveries
                .entry((kind_str, track_id_str.clone(), dev_id))
                .or_insert(BlobDeliveryState::Pending);
        }
    }

    fn resurrect_playlist_if_tombstoned(
        &mut self,
        playlist_id: Uuid,
        follow_ups: &mut Vec<CatalogFollowUp>,
    ) -> Result<(), MutationExecError> {
        let Some(existing) = self.playlists.get(&playlist_id).cloned() else {
            return Ok(());
        };
        if existing.deleted_at.is_none() {
            return Ok(());
        }
        self.check_playlist_case_collision(playlist_id, &existing.name)?;
        let updated = Playlist {
            deleted_at: None,
            deleted_by: None,
            version: existing.version + 1,
            ..existing
        };
        self.playlists.insert(playlist_id, updated.clone());
        follow_ups.push(to_follow_up(
            CatalogEntityType::Playlist,
            updated.playlist_id.to_string(),
            MutationOp::Resurrect,
            &updated,
        )?);
        Ok(())
    }

    fn resurrect_track_if_tombstoned(
        &mut self,
        track_id: Uuid,
        origin_device_id: Uuid,
        follow_ups: &mut Vec<CatalogFollowUp>,
    ) -> Result<Option<Track>, MutationExecError> {
        let Some(existing) = self.tracks.get(&track_id).cloned() else {
            return Ok(None);
        };
        if existing.deleted_at.is_none() {
            return Ok(None);
        }
        self.check_track_case_collision(track_id, &existing.canonical_filename)?;
        let updated = Track {
            deleted_at: None,
            deleted_by: None,
            version: existing.version + 1,
            ..existing
        };
        self.tracks.insert(track_id, updated.clone());
        self.restore_track_deliveries_on_resurrection(track_id, origin_device_id);
        follow_ups.push(to_follow_up(
            CatalogEntityType::Track,
            updated.track_id.to_string(),
            MutationOp::Resurrect,
            &updated,
        )?);
        Ok(Some(updated))
    }

    fn ensure_track_has_live_membership(
        &mut self,
        track_id: Uuid,
        follow_ups: &mut Vec<CatalogFollowUp>,
    ) -> Result<(), MutationExecError> {
        let has_live = self
            .memberships
            .values()
            .any(|m| m.track_id == track_id && m.deleted_at.is_none());
        if has_live {
            return Ok(());
        }
        let latest = self
            .memberships
            .values()
            .filter(|m| m.track_id == track_id && m.deleted_at.is_some())
            .max_by_key(|m| (m.deleted_at, m.version))
            .cloned();
        let Some(latest) = latest else {
            return Ok(());
        };
        self.resurrect_playlist_if_tombstoned(latest.playlist_id, follow_ups)?;
        let key = (latest.playlist_id, latest.track_id);
        if let Some(m) = self.memberships.get_mut(&key) {
            m.deleted_at = None;
            m.deleted_by = None;
            m.version += 1;
            let snapshot = m.clone();
            follow_ups.push(to_follow_up(
                CatalogEntityType::PlaylistMembership,
                format!("{}:{}", snapshot.playlist_id, snapshot.track_id),
                MutationOp::Resurrect,
                &snapshot,
            )?);
        }
        Ok(())
    }

    fn resurrect_parent_track_for_tag(
        &mut self,
        tag: &TrackTag,
        origin_device_id: Uuid,
        deleted_at: Option<DateTime<Utc>>,
        deleted_by: Option<Uuid>,
        server_now: DateTime<Utc>,
        follow_ups: &mut Vec<CatalogFollowUp>,
    ) -> Result<SyncConflict, CoreError> {
        if let Err(err) =
            self.resurrect_track_if_tombstoned(tag.track_id, origin_device_id, follow_ups)
        {
            return Err(match err {
                MutationExecError::Core(e) => e,
                MutationExecError::CaseCollision { message, .. } => {
                    conflict_error("case_collision", &message)
                }
            });
        }
        if let Err(err) = self.ensure_track_has_live_membership(tag.track_id, follow_ups) {
            return Err(match err {
                MutationExecError::Core(e) => e,
                MutationExecError::CaseCollision { message, .. } => {
                    conflict_error("case_collision", &message)
                }
            });
        }
        Ok(make_resurrection_conflict(
            LwwConflictTarget {
                entity_type: CatalogEntityType::TrackTag,
                entity_id: format!("{}:{}", tag.track_id, tag.field_name),
                track_id: Some(tag.track_id),
                playlist_id: None,
                field_name: &tag.field_name,
            },
            LwwConflictSide {
                value: tag.field_value.clone(),
                edited_at: tag.edited_at,
                device_id: tag.edited_by,
            },
            deleted_at,
            deleted_by,
            server_now,
        ))
    }

    fn prune_resolved_conflicts(&mut self, now: DateTime<Utc>) -> u64 {
        let cutoff = now - Duration::days(CONFLICT_PRUNE_DAYS);
        let before = self.sync_conflicts.len();
        self.sync_conflicts
            .retain(|_, c| c.resolved_at.is_none_or(|ts| ts >= cutoff));
        (before - self.sync_conflicts.len()) as u64
    }

    fn resolve_conflict(
        &mut self,
        device_id: Uuid,
        conflict_id: Uuid,
        req: &ResolveConflictRequest,
    ) -> Result<ResolveConflictResponse, CoreError> {
        let server_now = truncate_utc_micros(Utc::now());
        let existing = self
            .sync_conflicts
            .get(&conflict_id)
            .cloned()
            .ok_or_else(|| server_err(404, "conflict_not_found", "sync conflict not found"))?;

        if existing.resolved_at.is_some() {
            if existing.resolution == Some(req.action) {
                let pruned_count = self.prune_resolved_conflicts(server_now);
                return Ok(ResolveConflictResponse {
                    conflict: existing,
                    applied_mutation: None,
                    pruned_count,
                });
            }
            return Err(conflict_error(
                "conflict_already_resolved",
                "sync conflict has already been resolved with a different action",
            ));
        }

        let applied_mutation = match req.action {
            ConflictResolution::AcceptWinner => None,
            ConflictResolution::RevertToOverwritten => {
                Some(self.publish_reverted_value(device_id, server_now, &existing)?)
            }
        };

        let updated_conflict = SyncConflict {
            resolved_at: Some(server_now),
            resolution: Some(req.action),
            resolved_by: Some(device_id),
            ..existing
        };
        self.sync_conflicts
            .insert(conflict_id, updated_conflict.clone());

        let conflict_payload = serde_json::to_value(&updated_conflict)?;
        self.append_changelog(
            CatalogEntityType::SyncConflict,
            &updated_conflict.conflict_id.to_string(),
            MutationOp::Upsert,
            &conflict_payload,
            device_id,
        );

        let pruned_count = self.prune_resolved_conflicts(server_now);
        Ok(ResolveConflictResponse {
            conflict: updated_conflict,
            applied_mutation,
            pruned_count,
        })
    }

    fn publish_reverted_value(
        &mut self,
        device_id: Uuid,
        server_now: DateTime<Utc>,
        conflict: &SyncConflict,
    ) -> Result<AppliedMutation, CoreError> {
        if conflict.conflict_kind == ConflictKind::Resurrection {
            return Err(server_err(
                400,
                "unsupported_resolution",
                "resurrection notices cannot be reverted via conflict resolution",
            ));
        }
        let losing_value = conflict.losing_value.as_deref();
        match conflict.entity_type {
            CatalogEntityType::TrackTag => {
                let tid = conflict.track_id.ok_or_else(|| {
                    server_err(
                        400,
                        "invalid_conflict",
                        "track_tag conflict missing track_id",
                    )
                })?;
                if let Err(msg) = validate_track_tag_field(&conflict.field_name, losing_value) {
                    return Err(server_err(400, "invalid_tag_field", &msg));
                }
                let key = (tid, conflict.field_name.clone());
                let next_version = self.track_tags.get(&key).map_or(1, |t| t.version + 1);
                let out = TrackTag {
                    track_id: tid,
                    field_name: conflict.field_name.clone(),
                    field_value: losing_value.map(str::to_string),
                    edited_at: server_now,
                    edited_by: device_id,
                    version: next_version,
                };
                self.track_tags.insert(key, out.clone());
                if conflict.field_name == "cover_art_hash"
                    && let Some(art_hash) = losing_value
                {
                    let active_devices: Vec<Uuid> = self
                        .devices
                        .values()
                        .filter(|d| d.revoked_at.is_none())
                        .map(|d| d.device_id)
                        .collect();
                    for dev_id in active_devices {
                        self.blob_deliveries
                            .entry((BlobKind::CoverArt.as_str(), art_hash.to_string(), dev_id))
                            .or_insert(BlobDeliveryState::Pending);
                    }
                }
                let payload = serde_json::to_value(&out)?;
                let seq = self.append_changelog(
                    CatalogEntityType::TrackTag,
                    &conflict.entity_id,
                    MutationOp::Upsert,
                    &payload,
                    device_id,
                );
                Ok(AppliedMutation {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: conflict.entity_id.clone(),
                    seq,
                    new_version: out.version,
                })
            }
            CatalogEntityType::Track => {
                let tid = conflict.track_id.ok_or_else(|| {
                    server_err(400, "invalid_conflict", "track conflict missing track_id")
                })?;
                let filename = losing_value.ok_or_else(|| {
                    server_err(
                        400,
                        "invalid_conflict",
                        "cannot revert canonical_filename to NULL",
                    )
                })?;
                if let Err(MutationExecError::CaseCollision { message, .. }) =
                    self.check_track_case_collision(tid, filename)
                {
                    return Err(conflict_error("case_collision", &message));
                }
                let track = self
                    .tracks
                    .get_mut(&tid)
                    .ok_or_else(|| server_err(404, "track_not_found", "track not found"))?;
                track.canonical_filename = filename.to_string();
                track.filename_edited_at = server_now;
                track.filename_edited_by = device_id;
                track.version += 1;
                let out = track.clone();
                let payload = serde_json::to_value(&out)?;
                let seq = self.append_changelog(
                    CatalogEntityType::Track,
                    &conflict.entity_id,
                    MutationOp::Upsert,
                    &payload,
                    device_id,
                );
                Ok(AppliedMutation {
                    entity_type: CatalogEntityType::Track,
                    entity_id: conflict.entity_id.clone(),
                    seq,
                    new_version: out.version,
                })
            }
            CatalogEntityType::Playlist => {
                let pid = conflict.playlist_id.ok_or_else(|| {
                    server_err(
                        400,
                        "invalid_conflict",
                        "playlist conflict missing playlist_id",
                    )
                })?;
                let name = losing_value.ok_or_else(|| {
                    server_err(
                        400,
                        "invalid_conflict",
                        "cannot revert playlist name to NULL",
                    )
                })?;
                if let Err(MutationExecError::CaseCollision { message, .. }) =
                    self.check_playlist_case_collision(pid, name)
                {
                    return Err(conflict_error("case_collision", &message));
                }
                let playlist = self
                    .playlists
                    .get_mut(&pid)
                    .ok_or_else(|| server_err(404, "playlist_not_found", "playlist not found"))?;
                playlist.name = name.to_string();
                playlist.name_edited_at = server_now;
                playlist.name_edited_by = device_id;
                playlist.version += 1;
                let out = playlist.clone();
                let payload = serde_json::to_value(&out)?;
                let seq = self.append_changelog(
                    CatalogEntityType::Playlist,
                    &conflict.entity_id,
                    MutationOp::Upsert,
                    &payload,
                    device_id,
                );
                Ok(AppliedMutation {
                    entity_type: CatalogEntityType::Playlist,
                    entity_id: conflict.entity_id.clone(),
                    seq,
                    new_version: out.version,
                })
            }
            _ => Err(server_err(
                400,
                "unsupported_conflict_entity",
                "cannot revert unsupported entity_type",
            )),
        }
    }

    fn ignore_duplicate_pair(
        &mut self,
        device_id: Uuid,
        req: &DuplicateIgnoreRequest,
    ) -> Result<DuplicateIgnoreResponse, CoreError> {
        let (track_a_id, track_b_id) =
            DuplicateIgnore::canonical_pair(req.track_a_id, req.track_b_id)?;
        let both_live = self
            .tracks
            .get(&track_a_id)
            .is_some_and(|t| t.deleted_at.is_none())
            && self
                .tracks
                .get(&track_b_id)
                .is_some_and(|t| t.deleted_at.is_none());
        if !both_live {
            return Err(server_err(
                404,
                "track_not_found",
                "both tracks in a duplicate_ignore pair must exist and be active",
            ));
        }

        let key = (track_a_id, track_b_id);
        if let Some(existing) = self.duplicate_ignores.get(&key).cloned() {
            return Ok(DuplicateIgnoreResponse {
                ignore: existing,
                seq: self.current_seq(),
            });
        }

        let ignore = DuplicateIgnore {
            track_a_id,
            track_b_id,
            created_at: truncate_utc_micros(Utc::now()),
        };
        self.duplicate_ignores.insert(key, ignore.clone());
        let payload = serde_json::to_value(&ignore)?;
        let seq = self.append_changelog(
            CatalogEntityType::DuplicateIgnore,
            &format!("{track_a_id}:{track_b_id}"),
            MutationOp::Upsert,
            &payload,
            device_id,
        );
        Ok(DuplicateIgnoreResponse { ignore, seq })
    }

    fn remove_duplicate_ignore(
        &mut self,
        device_id: Uuid,
        req: &DuplicateIgnoreRequest,
    ) -> Result<DeleteDuplicateIgnoreResponse, CoreError> {
        let (track_a_id, track_b_id) =
            DuplicateIgnore::canonical_pair(req.track_a_id, req.track_b_id)?;
        let removed = self.duplicate_ignores.remove(&(track_a_id, track_b_id));
        let (removed_flag, seq) = if let Some(ignore) = removed {
            let payload = serde_json::to_value(&ignore)?;
            let seq = self.append_changelog(
                CatalogEntityType::DuplicateIgnore,
                &format!("{track_a_id}:{track_b_id}"),
                MutationOp::Tombstone,
                &payload,
                device_id,
            );
            (true, Some(seq))
        } else {
            (false, None)
        };
        Ok(DeleteDuplicateIgnoreResponse {
            track_a_id,
            track_b_id,
            removed: removed_flag,
            seq,
        })
    }

    fn consolidate_duplicates(
        &mut self,
        device_id: Uuid,
        req: &ConsolidateDuplicatesRequest,
    ) -> Result<ConsolidateDuplicatesResponse, CoreError> {
        if req.dropped_track_ids.is_empty() {
            return Err(server_err(
                400,
                "invalid_consolidation",
                "dropped_track_ids must contain at least one track_id",
            ));
        }
        let mut dropped_ids = Vec::with_capacity(req.dropped_track_ids.len());
        let mut seen = HashSet::new();
        for &id in &req.dropped_track_ids {
            if id == req.kept_track_id {
                return Err(server_err(
                    400,
                    "invalid_consolidation",
                    "kept_track_id cannot appear in dropped_track_ids",
                ));
            }
            if seen.insert(id) {
                dropped_ids.push(id);
            }
        }

        let mut all_ids = Vec::with_capacity(1 + dropped_ids.len());
        all_ids.push(req.kept_track_id);
        all_ids.extend_from_slice(&dropped_ids);

        for &tid in &all_ids {
            let live = self
                .tracks
                .get(&tid)
                .is_some_and(|t| t.deleted_at.is_none());
            if !live {
                return Err(server_err(
                    404,
                    "track_not_found",
                    "all consolidated tracks must exist and be active",
                ));
            }
        }

        let server_now = truncate_utc_micros(Utc::now());
        let mut kept_track = self
            .tracks
            .get(&req.kept_track_id)
            .cloned()
            .expect("checked");
        let earliest_date_added = all_ids
            .iter()
            .filter_map(|id| self.tracks.get(id).map(|t| t.date_added))
            .min()
            .unwrap_or(kept_track.date_added);

        let mut last_seq: Option<i64> = None;
        if earliest_date_added < kept_track.date_added {
            kept_track.date_added = earliest_date_added;
            kept_track.version += 1;
            self.tracks.insert(kept_track.track_id, kept_track.clone());
            let payload = serde_json::to_value(&kept_track)?;
            last_seq = Some(self.append_changelog(
                CatalogEntityType::Track,
                &kept_track.track_id.to_string(),
                MutationOp::Upsert,
                &payload,
                device_id,
            ));
        }

        let live_playlists: HashSet<Uuid> = self
            .playlists
            .values()
            .filter(|p| p.deleted_at.is_none())
            .map(|p| p.playlist_id)
            .collect();
        let kept_playlists: HashSet<Uuid> = self
            .memberships
            .values()
            .filter(|m| m.track_id == req.kept_track_id && m.deleted_at.is_none())
            .map(|m| m.playlist_id)
            .collect();

        let dropped_set: HashSet<Uuid> = dropped_ids.iter().copied().collect();
        let mut to_merge: BTreeMap<Uuid, DateTime<Utc>> = BTreeMap::new();
        for m in self.memberships.values() {
            if dropped_set.contains(&m.track_id)
                && m.deleted_at.is_none()
                && live_playlists.contains(&m.playlist_id)
                && !kept_playlists.contains(&m.playlist_id)
            {
                to_merge
                    .entry(m.playlist_id)
                    .and_modify(|ts| {
                        if m.added_at < *ts {
                            *ts = m.added_at;
                        }
                    })
                    .or_insert(m.added_at);
            }
        }

        let mut merged_playlist_ids = Vec::with_capacity(to_merge.len());
        for (playlist_id, added_at) in to_merge {
            let key = (playlist_id, req.kept_track_id);
            let next_ver = self.memberships.get(&key).map_or(1, |m| m.version + 1);
            let membership = PlaylistMembership {
                playlist_id,
                track_id: req.kept_track_id,
                added_at,
                added_by: device_id,
                version: next_ver,
                deleted_at: None,
                deleted_by: None,
            };
            self.memberships.insert(key, membership.clone());
            let payload = serde_json::to_value(&membership)?;
            last_seq = Some(self.append_changelog(
                CatalogEntityType::PlaylistMembership,
                &format!("{}:{}", membership.playlist_id, membership.track_id),
                MutationOp::Upsert,
                &payload,
                device_id,
            ));
            merged_playlist_ids.push(playlist_id);
        }

        let tag_snapshot: HashMap<(Uuid, String), Option<String>> = self
            .track_tags
            .iter()
            .filter(|((tid, _), _)| all_ids.contains(tid))
            .map(|(k, v)| (k.clone(), v.field_value.clone()))
            .collect();
        let get_tag = |tid: Uuid, field: &str| -> Option<&str> {
            tag_snapshot
                .get(&(tid, field.to_string()))
                .and_then(|v| v.as_deref())
        };

        let mut backfilled_fields = Vec::new();
        for &field in EMBEDDED_TAG_FIELDS {
            if non_blank_trimmed(get_tag(req.kept_track_id, field)).is_some() {
                continue;
            }
            if let Some(val) = dropped_ids
                .iter()
                .find_map(|&drop_id| non_blank_trimmed(get_tag(drop_id, field)).map(str::to_string))
            {
                let seq = self.upsert_consolidated_tag(
                    req.kept_track_id,
                    field,
                    &val,
                    server_now,
                    device_id,
                )?;
                last_seq = Some(seq);
                backfilled_fields.push(field.to_string());
            }
        }

        let kept_rating = parse_rating(get_tag(req.kept_track_id, "rating"));
        let max_rating = std::iter::once(kept_rating)
            .chain(
                dropped_ids
                    .iter()
                    .map(|&id| parse_rating(get_tag(id, "rating"))),
            )
            .flatten()
            .max();
        if let Some(best_rating) = max_rating
            && kept_rating != Some(best_rating)
        {
            let seq = self.upsert_consolidated_tag(
                req.kept_track_id,
                "rating",
                &best_rating.to_string(),
                server_now,
                device_id,
            )?;
            last_seq = Some(seq);
            backfilled_fields.push("rating".to_string());
        }

        let kept_notes = get_tag(req.kept_track_id, "notes");
        let dropped_notes: Vec<Option<&str>> =
            dropped_ids.iter().map(|&id| get_tag(id, "notes")).collect();
        if let Some(combined) = combine_notes(kept_notes, &dropped_notes)
            && non_blank_trimmed(kept_notes) != Some(combined.as_str())
        {
            let seq = self.upsert_consolidated_tag(
                req.kept_track_id,
                "notes",
                &combined,
                server_now,
                device_id,
            )?;
            last_seq = Some(seq);
            backfilled_fields.push("notes".to_string());
        }

        let mut tombstoned_track_ids = Vec::with_capacity(dropped_ids.len());
        for drop_id in dropped_ids {
            if let Some((track_follow, mem_follows)) =
                self.tombstone_live_track_and_memberships(drop_id, device_id, server_now)?
            {
                let mut seq = self.append_changelog(
                    track_follow.entity_type,
                    &track_follow.entity_id,
                    track_follow.op,
                    &track_follow.payload,
                    device_id,
                );
                if let Some(f_seq) = self.append_follow_ups(&mem_follows, device_id) {
                    seq = seq.max(f_seq);
                }
                last_seq = Some(seq);
                tombstoned_track_ids.push(drop_id);
            }
        }

        let seq = last_seq.unwrap_or_else(|| self.current_seq());
        Ok(ConsolidateDuplicatesResponse {
            kept_track,
            merged_playlist_ids,
            backfilled_fields,
            tombstoned_track_ids,
            seq,
        })
    }

    fn upsert_consolidated_tag(
        &mut self,
        track_id: Uuid,
        field_name: &str,
        field_value: &str,
        server_now: DateTime<Utc>,
        device_id: Uuid,
    ) -> Result<i64, CoreError> {
        let key = (track_id, field_name.to_string());
        let next_ver = self.track_tags.get(&key).map_or(1, |t| t.version + 1);
        let tag = TrackTag {
            track_id,
            field_name: field_name.to_string(),
            field_value: Some(field_value.to_string()),
            edited_at: server_now,
            edited_by: device_id,
            version: next_ver,
        };
        self.track_tags.insert(key, tag.clone());
        let payload = serde_json::to_value(&tag)?;
        Ok(self.append_changelog(
            CatalogEntityType::TrackTag,
            &format!("{track_id}:{field_name}"),
            MutationOp::Upsert,
            &payload,
            device_id,
        ))
    }

    fn restore_trashed_track(
        &mut self,
        device_id: Uuid,
        track_id: Uuid,
    ) -> Result<RestoreTrashedTrackResponse, CoreError> {
        let existing = self
            .tracks
            .get(&track_id)
            .cloned()
            .ok_or_else(|| server_err(404, "track_not_found", "track does not exist"))?;

        let Some(tombstone_deleted_at) = existing.deleted_at else {
            return Ok(RestoreTrashedTrackResponse {
                track: existing,
                restored_playlist_ids: Vec::new(),
                seq: self.current_seq(),
            });
        };

        let restored_track = Track {
            deleted_at: None,
            deleted_by: None,
            version: existing.version + 1,
            ..existing
        };
        self.tracks.insert(track_id, restored_track.clone());
        self.restore_track_deliveries_on_resurrection(track_id, device_id);

        let track_payload = serde_json::to_value(&restored_track)?;
        let mut last_seq = self.append_changelog(
            CatalogEntityType::Track,
            &track_id.to_string(),
            MutationOp::Resurrect,
            &track_payload,
            device_id,
        );

        let live_playlists: HashSet<Uuid> = self
            .playlists
            .values()
            .filter(|p| p.deleted_at.is_none())
            .map(|p| p.playlist_id)
            .collect();

        let mut candidates: Vec<PlaylistMembership> = self
            .memberships
            .values()
            .filter(|m| m.track_id == track_id && m.deleted_at.is_some())
            .cloned()
            .collect();
        candidates.sort_by(|a, b| {
            b.deleted_at
                .cmp(&a.deleted_at)
                .then_with(|| a.playlist_id.cmp(&b.playlist_id))
        });

        let matching_ts: Vec<Uuid> = candidates
            .iter()
            .filter(|m| {
                m.deleted_at == Some(tombstone_deleted_at)
                    && live_playlists.contains(&m.playlist_id)
            })
            .map(|m| m.playlist_id)
            .collect();

        let to_restore_ids: Vec<Uuid> = if !matching_ts.is_empty() {
            matching_ts
        } else {
            candidates
                .iter()
                .filter(|m| live_playlists.contains(&m.playlist_id))
                .map(|m| m.playlist_id)
                .take(1)
                .collect()
        };

        let mut restored_playlist_ids = Vec::with_capacity(to_restore_ids.len());
        for playlist_id in to_restore_ids {
            if let Some(m) = self.memberships.get_mut(&(playlist_id, track_id)) {
                m.deleted_at = None;
                m.deleted_by = None;
                m.version += 1;
                let snapshot = m.clone();
                let payload = serde_json::to_value(&snapshot)?;
                last_seq = self.append_changelog(
                    CatalogEntityType::PlaylistMembership,
                    &format!("{playlist_id}:{track_id}"),
                    MutationOp::Resurrect,
                    &payload,
                    device_id,
                );
                restored_playlist_ids.push(playlist_id);
            }
        }

        Ok(RestoreTrashedTrackResponse {
            track: restored_track,
            restored_playlist_ids,
            seq: last_seq,
        })
    }

    fn create_pairing_code(
        &self,
        _device_id: Uuid,
        req: &CreatePairingCodeRequest,
    ) -> Result<CreatePairingCodeResponse, CoreError> {
        let ttl_secs = req.ttl_secs.unwrap_or(DEFAULT_PAIRING_TTL_SECS);
        if !(MIN_PAIRING_TTL_SECS..=MAX_PAIRING_TTL_SECS).contains(&ttl_secs) {
            return Err(server_err(
                400,
                "invalid_pairing_ttl",
                &format!(
                    "ttl_secs must be between {MIN_PAIRING_TTL_SECS} and {MAX_PAIRING_TTL_SECS} seconds"
                ),
            ));
        }
        let raw = Uuid::new_v4().simple().to_string().to_uppercase();
        let code = format!("{}-{}", &raw[..4], &raw[4..8]);
        let expires_at = truncate_utc_micros(Utc::now() + Duration::seconds(ttl_secs as i64));
        Ok(CreatePairingCodeResponse {
            code,
            expires_at,
            ttl_secs,
        })
    }

    fn rotate_tls_fingerprint(
        &mut self,
        caller_id: Uuid,
        target_id: Uuid,
        req: &RotateTlsFingerprintRequest,
    ) -> Result<DeviceInfo, CoreError> {
        if target_id != caller_id {
            return Err(server_err(
                403,
                "device_mismatch",
                "a device can only rotate its own TLS fingerprint",
            ));
        }
        let trimmed = req.tls_fingerprint.trim();
        if trimmed.is_empty() {
            return Err(server_err(
                400,
                "invalid_tls_fingerprint",
                "tls_fingerprint must not be empty",
            ));
        }
        let dev = self
            .devices
            .get_mut(&caller_id)
            .filter(|d| d.revoked_at.is_none())
            .ok_or_else(|| {
                server_err(401, "invalid_bearer_token", "device not found or revoked")
            })?;
        dev.tls_fingerprint = Some(trimmed.to_string());
        let snapshot = dev.clone();
        Ok(self.device_info_for(&snapshot))
    }

    fn revoke_device(
        &mut self,
        caller_id: Uuid,
        target_id: Uuid,
    ) -> Result<RevokeDeviceResponse, CoreError> {
        if target_id == caller_id {
            return Err(server_err(
                400,
                "cannot_revoke_self",
                "a device cannot revoke itself",
            ));
        }
        let Some(dev) = self.devices.get_mut(&target_id) else {
            return Err(server_err(404, "device_not_found", "device not found"));
        };
        if dev.revoked_at.is_some() {
            return Err(conflict_error(
                "device_already_revoked",
                "device is already revoked",
            ));
        }
        let revoked_at = truncate_utc_micros(Utc::now());
        dev.revoked_at = Some(revoked_at);
        dev.p2p_addr = None;

        let before = self.blob_deliveries.len();
        self.blob_deliveries
            .retain(|(_, _, dev_id), _| *dev_id != target_id);
        let cleaned_blob_deliveries = (before - self.blob_deliveries.len()) as u64;

        let cleaned_r2_objects = self.cleanup_unneeded_staged_blobs();
        Ok(RevokeDeviceResponse {
            device_id: target_id,
            revoked_at,
            cleaned_blob_deliveries,
            cleaned_r2_objects,
        })
    }

    fn update_device_endpoint(
        &mut self,
        device_id: Uuid,
        req: &UpdateDeviceEndpointRequest,
    ) -> Result<DeviceInfo, CoreError> {
        if let Some(ref fp) = req.tls_fingerprint {
            let trimmed = fp.trim();
            if trimmed.is_empty() {
                return Err(server_err(
                    400,
                    "invalid_tls_fingerprint",
                    "tls_fingerprint must not be empty",
                ));
            }
            if let Some(dev) = self.devices.get_mut(&device_id) {
                dev.tls_fingerprint = Some(trimmed.to_string());
            }
        }
        if let Some(dev) = self.devices.get_mut(&device_id) {
            if req.clear_p2p_addr {
                dev.p2p_addr = None;
                dev.last_sync_at = Some(truncate_utc_micros(Utc::now()));
            } else if let Some(ref addr) = req.p2p_addr {
                dev.p2p_addr = Some(addr.clone());
                dev.last_sync_at = Some(truncate_utc_micros(Utc::now()));
            }
        }
        let dev = self
            .devices
            .get(&device_id)
            .filter(|d| d.revoked_at.is_none())
            .cloned()
            .ok_or_else(|| server_err(401, "invalid_bearer_token", "device not found"))?;
        Ok(self.device_info_for(&dev))
    }

    fn has_pending_active_device(&self, kind: BlobKind, blob_id: &str) -> bool {
        let kind_str = kind.as_str();
        self.blob_deliveries.iter().any(|((k, id, dev_id), state)| {
            *k == kind_str
                && id == blob_id
                && *state == BlobDeliveryState::Pending
                && self
                    .devices
                    .get(dev_id)
                    .is_some_and(|d| d.revoked_at.is_none())
        })
    }

    fn is_device_holding_blob(&self, kind: BlobKind, blob_id: &str, device_id: Uuid) -> bool {
        self.blob_deliveries
            .get(&(kind.as_str(), blob_id.to_string(), device_id))
            .is_some_and(|s| *s == BlobDeliveryState::Delivered)
    }

    fn load_live_blob_meta(
        &self,
        kind: BlobKind,
        blob_id: &str,
    ) -> Result<(i64, String), CoreError> {
        match kind {
            BlobKind::Track => {
                let tid = Uuid::parse_str(blob_id)
                    .map_err(|_| server_err(400, "invalid_blob_id", "invalid track uuid"))?;
                let track = self
                    .tracks
                    .get(&tid)
                    .filter(|t| t.deleted_at.is_none())
                    .ok_or_else(|| server_err(404, "track_not_found", "track not found"))?;
                Ok((track.byte_size, format!("tracks/{tid}.{}", track.codec)))
            }
            BlobKind::CoverArt => {
                let art = self
                    .cover_art_blobs
                    .get(blob_id)
                    .ok_or_else(|| server_err(404, "cover_art_not_found", "cover art not found"))?;
                Ok((art.byte_size, format!("cover-art/{blob_id}")))
            }
        }
    }

    fn cleanup_unneeded_staged_blobs(&mut self) -> usize {
        let keys: Vec<(&'static str, String)> = self.r2_staged_blobs.keys().cloned().collect();
        let mut removed = 0usize;
        for (kind_str, id) in keys {
            let Some(kind) = BlobKind::parse(kind_str) else {
                continue;
            };
            if !self.has_pending_active_device(kind, &id) {
                self.r2_staged_blobs.remove(&(kind_str, id));
                removed += 1;
            }
        }
        removed
    }

    fn fetch_pending_blobs(&self, device_id: Uuid) -> PendingBlobsResponse {
        let mut pending = Vec::new();
        for ((kind_str, blob_id, dev_id), state) in &self.blob_deliveries {
            if *dev_id != device_id || *state != BlobDeliveryState::Pending {
                continue;
            }
            let Some(blob_kind) = BlobKind::parse(kind_str) else {
                continue;
            };
            let holder_device_ids: Vec<Uuid> = self
                .blob_deliveries
                .iter()
                .filter(|((k, id, other_dev), s)| {
                    *k == *kind_str
                        && id == blob_id
                        && *other_dev != device_id
                        && **s == BlobDeliveryState::Delivered
                        && self
                            .devices
                            .get(other_dev)
                            .is_some_and(|d| d.revoked_at.is_none())
                })
                .map(|((_, _, other_dev), _)| *other_dev)
                .collect();
            let staged_in_r2 = self
                .r2_staged_blobs
                .contains_key(&(*kind_str, blob_id.clone()));
            pending.push(PendingBlobSource {
                blob_kind,
                blob_id: blob_id.clone(),
                holder_device_ids,
                staged_in_r2,
            });
        }

        let mut uploads_needed = Vec::new();
        if self.r2_enabled {
            for ((kind_str, blob_id, dev_id), state) in &self.blob_deliveries {
                if *dev_id != device_id || *state != BlobDeliveryState::Delivered {
                    continue;
                }
                let Some(blob_kind) = BlobKind::parse(kind_str) else {
                    continue;
                };
                if self
                    .r2_staged_blobs
                    .contains_key(&(*kind_str, blob_id.clone()))
                {
                    continue;
                }
                if !self.has_pending_active_device(blob_kind, blob_id) {
                    continue;
                }
                if let Ok((byte_size, _)) = self.load_live_blob_meta(blob_kind, blob_id) {
                    uploads_needed.push(StagingNeededBlob {
                        blob_kind,
                        blob_id: blob_id.clone(),
                        byte_size,
                    });
                }
            }
        }

        PendingBlobsResponse {
            pending,
            r2_enabled: self.r2_enabled,
            uploads_needed,
        }
    }

    fn presign_blob_upload(
        &self,
        device_id: Uuid,
        req: &PresignBlobRequest,
    ) -> Result<PresignUploadResponse, CoreError> {
        if !self.r2_enabled {
            return Err(server_err(503, "r2_not_configured", "R2 staging disabled"));
        }
        validate_blob_ref(req.blob_kind, &req.blob_id)?;
        let (_, r2_key) = self.load_live_blob_meta(req.blob_kind, &req.blob_id)?;
        if !self.is_device_holding_blob(req.blob_kind, &req.blob_id, device_id) {
            return Err(conflict_error(
                "blob_not_held",
                "calling Device does not hold a delivered copy of this blob",
            ));
        }
        if !self.has_pending_active_device(req.blob_kind, &req.blob_id) {
            return Ok(PresignUploadResponse {
                status: PresignUploadStatus::NotNeeded,
                upload_url: None,
                r2_key: None,
                expires_in_secs: None,
            });
        }
        if let Some(staged) = self
            .r2_staged_blobs
            .get(&(req.blob_kind.as_str(), req.blob_id.clone()))
        {
            return Ok(PresignUploadResponse {
                status: PresignUploadStatus::AlreadyStaged,
                upload_url: None,
                r2_key: Some(staged.r2_key.clone()),
                expires_in_secs: None,
            });
        }
        Ok(PresignUploadResponse {
            status: PresignUploadStatus::UploadRequired,
            upload_url: Some(format!("memory://r2/put/{r2_key}")),
            r2_key: Some(r2_key),
            expires_in_secs: Some(PRESIGN_EXPIRES_IN_SECS),
        })
    }

    fn complete_blob_stage(
        &mut self,
        device_id: Uuid,
        req: &StageCompleteRequest,
    ) -> Result<StageCompleteResponse, CoreError> {
        if !self.r2_enabled {
            return Err(server_err(503, "r2_not_configured", "R2 staging disabled"));
        }
        validate_blob_ref(req.blob_kind, &req.blob_id)?;
        let (byte_size, canonical_key) = self.load_live_blob_meta(req.blob_kind, &req.blob_id)?;
        if req.r2_key != canonical_key {
            return Err(server_err(
                400,
                "invalid_r2_key",
                "r2_key does not match canonical staging key for blob",
            ));
        }
        if !self.is_device_holding_blob(req.blob_kind, &req.blob_id, device_id) {
            return Err(conflict_error(
                "blob_not_held",
                "calling Device does not hold a delivered copy of this blob",
            ));
        }
        if !self.has_pending_active_device(req.blob_kind, &req.blob_id) {
            if req.blob_kind == BlobKind::Track
                && let Ok(tid) = Uuid::parse_str(&req.blob_id)
                && let Some(track) = self.tracks.get_mut(&tid)
            {
                track.blob_state = "delivered".to_string();
            }
            return Ok(StageCompleteResponse {
                staged: false,
                r2_key: canonical_key,
                byte_size,
                evicted_count: 0,
            });
        }

        self.r2_staged_blobs.insert(
            (req.blob_kind.as_str(), req.blob_id.clone()),
            StagedBlobRecord {
                r2_key: canonical_key.clone(),
                byte_size,
            },
        );
        match req.blob_kind {
            BlobKind::Track => {
                if let Ok(tid) = Uuid::parse_str(&req.blob_id)
                    && let Some(track) = self.tracks.get_mut(&tid)
                {
                    track.blob_state = "staged".to_string();
                }
            }
            BlobKind::CoverArt => {
                if let Some(art) = self.cover_art_blobs.get_mut(&req.blob_id) {
                    art.r2_key = Some(canonical_key.clone());
                }
            }
        }
        Ok(StageCompleteResponse {
            staged: true,
            r2_key: canonical_key,
            byte_size,
            evicted_count: 0,
        })
    }

    fn presign_blob_download(
        &self,
        device_id: Uuid,
        req: &PresignBlobRequest,
    ) -> Result<PresignDownloadResponse, CoreError> {
        if !self.r2_enabled {
            return Err(server_err(503, "r2_not_configured", "R2 staging disabled"));
        }
        validate_blob_ref(req.blob_kind, &req.blob_id)?;
        let (meta_size, _) = self.load_live_blob_meta(req.blob_kind, &req.blob_id)?;
        let state =
            self.blob_deliveries
                .get(&(req.blob_kind.as_str(), req.blob_id.clone(), device_id));
        if state != Some(&BlobDeliveryState::Pending) {
            return Err(conflict_error(
                "blob_not_pending",
                "blob is not pending delivery for calling Device",
            ));
        }
        let staged = self
            .r2_staged_blobs
            .get(&(req.blob_kind.as_str(), req.blob_id.clone()))
            .ok_or_else(|| {
                server_err(404, "blob_not_staged", "blob is not currently staged in R2")
            })?;
        Ok(PresignDownloadResponse {
            download_url: format!("memory://r2/get/{}", staged.r2_key),
            r2_key: staged.r2_key.clone(),
            byte_size: staged.byte_size.max(meta_size),
            expires_in_secs: PRESIGN_EXPIRES_IN_SECS,
        })
    }

    fn ack_blobs(
        &mut self,
        device_id: Uuid,
        req: &BlobsAckRequest,
    ) -> Result<BlobsAckResponse, CoreError> {
        for item in &req.acks {
            validate_blob_ref(item.blob_kind, &item.blob_id)?;
            if item.state == BlobDeliveryState::Pending {
                return Err(server_err(
                    400,
                    "invalid_ack_state",
                    "POST /blobs/ack only accepts 'delivered' or 'not_needed'",
                ));
            }
        }

        let mut updated = 0usize;
        for item in &req.acks {
            self.blob_deliveries.insert(
                (item.blob_kind.as_str(), item.blob_id.clone(), device_id),
                item.state,
            );
            updated += 1;

            if !self.has_pending_active_device(item.blob_kind, &item.blob_id) {
                match item.blob_kind {
                    BlobKind::Track => {
                        if let Ok(tid) = Uuid::parse_str(&item.blob_id)
                            && let Some(track) = self.tracks.get_mut(&tid)
                        {
                            track.blob_state = "delivered".to_string();
                        }
                    }
                    BlobKind::CoverArt => {
                        if let Some(art) = self.cover_art_blobs.get_mut(&item.blob_id) {
                            art.r2_key = None;
                        }
                    }
                }
                self.r2_staged_blobs
                    .remove(&(item.blob_kind.as_str(), item.blob_id.clone()));
            }
        }
        Ok(BlobsAckResponse { updated })
    }
}
