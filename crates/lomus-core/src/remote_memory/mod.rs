mod devices_blobs;
mod hygiene;
mod mutations;

use crate::domain::{
    BlobDeliveryState, BlobKind, CatalogEntityType, CoverArtBlob, DuplicateIgnore, MutationOp,
    Playlist, PlaylistMembership, SyncConflict, Track, TrackTag, truncate_utc_micros,
};
use crate::error::CoreError;
use crate::protocol::{
    BlobsAckRequest, BlobsAckResponse, CatalogDeltaEntry, CatalogDeltasResponse,
    CatalogMutationsRequest, CatalogMutationsResponse, CatalogSnapshotResponse,
    ConsolidateDuplicatesRequest, ConsolidateDuplicatesResponse, CreatePairingCodeRequest,
    CreatePairingCodeResponse, DeleteDuplicateIgnoreResponse, DeviceInfo, DevicesListResponse,
    DuplicateIgnoreRequest, DuplicateIgnoreResponse, InitDeviceRequest, InitDeviceResponse,
    PairDeviceRequest, PendingBlobsResponse, PresignBlobRequest, PresignDownloadResponse,
    PresignUploadResponse, ResolveConflictRequest, ResolveConflictResponse,
    RestoreTrashedTrackResponse, RevokeDeviceResponse, RotateTlsFingerprintRequest,
    StageCompleteRequest, StageCompleteResponse, UpdateDeviceEndpointRequest,
};
use crate::remote::{
    BoxFuture, CatalogDeltasFetch, CatalogRemote, DeviceRegistration, PushMutationsOutcome,
    conflict_error,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fmt;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// Identifies a [`CatalogRemote`] method for targeted [`RemoteFault::OnMethod`] injection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RemoteMethod {
    InitDevice,
    PairDevice,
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

    fn unwrap_targeted(&self) -> &Self {
        match self {
            Self::OnMethod { fault, .. } => fault.unwrap_targeted(),
            other => other,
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

pub(super) fn server_err(status: u16, code: &str, message: &str) -> CoreError {
    CoreError::ServerError {
        status,
        body: serde_json::json!({
            "code": code,
            "message": message,
        })
        .to_string(),
    }
}

/// Multi-Device in-memory **Catalog** server implementing `lomus-server` semantics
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

    /// Configures an expected bootstrap secret enforced by `init_device` on this in-memory server.
    pub fn set_bootstrap_secret(&self, secret: impl Into<String>) {
        let mut guard = self.state.lock().expect("memory catalog mutex poisoned");
        guard.bootstrap_secret = Some(secret.into());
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

    fn with_authed_fault<T>(
        &self,
        method: RemoteMethod,
        on_fault: impl FnOnce(RemoteFault) -> Result<T, CoreError>,
        f: impl FnOnce(&mut MemoryCatalogState) -> Result<T, CoreError>,
    ) -> Result<T, CoreError> {
        let mut guard = self
            .server
            .state
            .lock()
            .expect("memory catalog mutex poisoned");
        guard.ensure_active_device(self.device_id)?;
        if let Some(fault) = self.take_fault(&mut guard, method) {
            return on_fault(fault);
        }
        f(&mut guard)
    }

    fn with_authed<T>(
        &self,
        method: RemoteMethod,
        f: impl FnOnce(&mut MemoryCatalogState) -> Result<T, CoreError>,
    ) -> Result<T, CoreError> {
        self.with_authed_fault(method, |fault| Err(fault.into_core_error()), f)
    }
}

impl CatalogRemote for MemoryCatalogRemote {
    fn pull_catalog_deltas(
        &self,
        since_seq: i64,
    ) -> BoxFuture<'_, Result<CatalogDeltasFetch, CoreError>> {
        Box::pin(async move {
            self.with_authed_fault(
                RemoteMethod::PullCatalogDeltas,
                |fault| match fault.unwrap_targeted() {
                    RemoteFault::ChangelogPrunedOnce => Ok(CatalogDeltasFetch::HistoryPruned),
                    _ => Err(fault.into_core_error()),
                },
                |state| Ok(state.pull_catalog_deltas(self.device_id, since_seq)),
            )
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
            self.with_authed_fault(
                RemoteMethod::PushCatalogMutations,
                |fault| match fault.unwrap_targeted() {
                    RemoteFault::CaseCollision => Ok(PushMutationsOutcome::CaseCollision {
                        message: "injected case_collision fault".to_string(),
                        collision: None,
                    }),
                    _ => Err(fault.into_core_error()),
                },
                |state| state.push_catalog_mutations(self.device_id, req),
            )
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
                state.create_pairing_code(req)
            })
        })
    }

    fn list_devices(&self) -> BoxFuture<'_, Result<DevicesListResponse, CoreError>> {
        Box::pin(async move {
            self.with_authed(RemoteMethod::ListDevices, |state| {
                Ok(DevicesListResponse {
                    devices: state.list_active_devices(),
                    current_seq: Some(state.current_seq()),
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

impl DeviceRegistration for MemoryCatalogServer {
    fn init_device<'a>(
        &'a self,
        _server_url: &'a str,
        req: &'a InitDeviceRequest,
    ) -> BoxFuture<'a, Result<InitDeviceResponse, CoreError>> {
        Box::pin(async move {
            let mut guard = self.state.lock().expect("memory catalog mutex poisoned");
            if let Some(fault) = take_matching_fault(&mut guard.faults, RemoteMethod::InitDevice) {
                return Err(fault.into_core_error());
            }
            guard.init_device(req)
        })
    }

    fn pair_device<'a>(
        &'a self,
        _server_url: &'a str,
        req: &'a PairDeviceRequest,
    ) -> BoxFuture<'a, Result<InitDeviceResponse, CoreError>> {
        Box::pin(async move {
            let mut guard = self.state.lock().expect("memory catalog mutex poisoned");
            if let Some(fault) = take_matching_fault(&mut guard.faults, RemoteMethod::PairDevice) {
                return Err(fault.into_core_error());
            }
            guard.pair_device(req)
        })
    }

    fn connect_remote(
        &self,
        _server_url: &str,
        resp: &InitDeviceResponse,
    ) -> Option<Arc<dyn CatalogRemote>> {
        Some(Arc::new(self.connect(resp.device_id)))
    }
}

/// Ordered key `(BlobKind, blob_id)` matching Postgres `ORDER BY blob_kind ASC, blob_id ASC`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BlobKey {
    pub kind: BlobKind,
    pub id: String,
}

impl BlobKey {
    pub fn new(kind: BlobKind, id: impl Into<String>) -> Self {
        Self {
            kind,
            id: id.into(),
        }
    }
}

impl Ord for BlobKey {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.kind.as_str(), &self.id).cmp(&(other.kind.as_str(), &other.id))
    }
}

impl PartialOrd for BlobKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Clone)]
pub(super) struct DeviceRecord {
    pub device_id: Uuid,
    pub name: String,
    pub platform: String,
    pub tls_fingerprint: Option<String>,
    pub p2p_addr: Option<String>,
    pub last_pulled_seq: i64,
    pub last_sync_at: Option<DateTime<Utc>>,
    pub last_seen_ip: Option<String>,
    pub created_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
}

#[derive(Clone)]
pub(super) struct IdempotencyRecord {
    pub device_id: Uuid,
    pub response: CatalogMutationsResponse,
}

#[derive(Clone)]
pub(super) struct StagedBlobRecord {
    pub r2_key: String,
    pub byte_size: i64,
}

#[derive(Clone)]
pub(super) struct MemoryPairingCode {
    pub expires_at: DateTime<Utc>,
    pub used_at: Option<DateTime<Utc>>,
}

#[derive(Clone)]
pub(super) struct MemoryCatalogState {
    pub next_seq: i64,
    pub pruned_through_seq: i64,
    pub r2_enabled: bool,
    pub bootstrap_secret: Option<String>,
    pub changelog: Vec<CatalogDeltaEntry>,
    pub devices: HashMap<Uuid, DeviceRecord>,
    pub pairing_codes: HashMap<String, MemoryPairingCode>,
    pub playlists: HashMap<Uuid, Playlist>,
    pub tracks: HashMap<Uuid, Track>,
    pub memberships: HashMap<(Uuid, Uuid), PlaylistMembership>,
    pub track_tags: HashMap<(Uuid, String), TrackTag>,
    pub cover_art_blobs: HashMap<String, CoverArtBlob>,
    pub sync_conflicts: HashMap<Uuid, SyncConflict>,
    pub duplicate_ignores: HashMap<(Uuid, Uuid), DuplicateIgnore>,
    pub idempotency_keys: HashMap<Uuid, IdempotencyRecord>,
    pub blob_deliveries: BTreeMap<(BlobKey, Uuid), BlobDeliveryState>,
    pub r2_staged_blobs: BTreeMap<BlobKey, StagedBlobRecord>,
    pub faults: VecDeque<RemoteFault>,
}

impl Default for MemoryCatalogState {
    fn default() -> Self {
        Self {
            next_seq: 1,
            pruned_through_seq: 0,
            r2_enabled: false,
            bootstrap_secret: None,
            changelog: Vec::new(),
            devices: HashMap::new(),
            pairing_codes: HashMap::new(),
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

pub(super) struct CatalogFollowUp {
    pub entity_type: CatalogEntityType,
    pub entity_id: String,
    pub op: MutationOp,
    pub payload: serde_json::Value,
}

pub(super) fn to_follow_up<T: Serialize>(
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
    pub(super) fn current_seq(&self) -> i64 {
        let max_entry = self.changelog.last().map_or(0, |entry| entry.seq);
        max_entry.max(self.pruned_through_seq)
    }

    pub(super) fn append_changelog(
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

    pub(super) fn append_follow_ups(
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
}
