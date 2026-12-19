use chrono::Utc;
use lomus_core::{
    BlobsAckRequest, BlobsAckResponse, BoxFuture, CatalogDeltaEntry, CatalogDeltasFetch,
    CatalogDeltasResponse, CatalogEntityType, CatalogMutationsRequest, CatalogMutationsResponse,
    CatalogRemote, CatalogSnapshotResponse, ConflictKind, ConflictResolution,
    ConsolidateDuplicatesRequest, ConsolidateDuplicatesResponse, CoreError,
    CreatePairingCodeRequest, CreatePairingCodeResponse, CredentialStore,
    DeleteDuplicateIgnoreResponse, DeviceRegistration, DevicesListResponse, DuplicateIgnore,
    DuplicateIgnoreRequest, DuplicateIgnoreResponse, FsOps, InitDeviceRequest, InitDeviceResponse,
    InitOptions, LocalStore, MemoryCatalogServer, MemoryCredentialStore, MemoryDeviceDiscovery,
    MutationOp, PairDeviceRequest, PairOptions, PendingBlobsResponse, Playlist, PlaylistMembership,
    PresignBlobRequest, PresignDownloadResponse, PresignUploadResponse, PresignUploadStatus,
    PushMutationsOutcome, RealFsOps, ResolveConflictRequest, ResolveConflictResponse,
    RestoreTrashedTrackResponse, RevokeDeviceResponse, RotateTlsFingerprintRequest, ServeOptions,
    SessionAdapters, StageCompleteRequest, StageCompleteResponse, SyncConflict, SyncMode,
    SyncOutcome, SyncRunOptions, SyncSession, TlsIdentity, Track, TransferRetryPolicy,
    UpdateDeviceEndpointRequest, inspect_audio_file,
};
use std::collections::VecDeque;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;
use uuid::Uuid;

fn assert_clone_send_sync<T: Clone + Send + Sync>() {}

fn write_minimal_flac(path: &Path, md5: [u8; 16]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let mut buf = Vec::with_capacity(42);
    buf.extend_from_slice(b"fLaC");
    buf.extend_from_slice(&[0x80, 0x00, 0x00, 0x22]);
    buf.extend_from_slice(&4096u16.to_be_bytes());
    buf.extend_from_slice(&4096u16.to_be_bytes());
    buf.extend_from_slice(&[0u8; 6]);
    let packed: u64 = (44100u64 << 44) | (1u64 << 41) | (15u64 << 36) | 44100u64;
    buf.extend_from_slice(&packed.to_be_bytes());
    buf.extend_from_slice(&md5);
    fs::write(path, buf).unwrap();
}

#[derive(Default)]
struct RecordingFsOps {
    rename_file_calls: AtomicUsize,
    rename_dir_calls: AtomicUsize,
    remove_file_calls: AtomicUsize,
    create_dir_all_calls: AtomicUsize,
    fail_create_dir_all: AtomicBool,
}

impl FsOps for RecordingFsOps {
    fn rename_file(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.rename_file_calls.fetch_add(1, Ordering::SeqCst);
        RealFsOps.rename_file(from, to)
    }

    fn rename_dir(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.rename_dir_calls.fetch_add(1, Ordering::SeqCst);
        RealFsOps.rename_dir(from, to)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.remove_file_calls.fetch_add(1, Ordering::SeqCst);
        RealFsOps.remove_file(path)
    }

    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        self.create_dir_all_calls.fetch_add(1, Ordering::SeqCst);
        if self.fail_create_dir_all.load(Ordering::SeqCst) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "injected create_dir_all failure",
            ));
        }
        RealFsOps.create_dir_all(path)
    }
}

#[derive(Default)]
struct SpyRemoteState {
    calls: Vec<&'static str>,
    endpoint_updates: Vec<UpdateDeviceEndpointRequest>,
    deltas_queue: VecDeque<CatalogDeltasResponse>,
    snapshot: Option<CatalogSnapshotResponse>,
    conflict_response: Option<ResolveConflictResponse>,
    ignore_response: Option<DuplicateIgnoreResponse>,
    remove_ignore_response: Option<DeleteDuplicateIgnoreResponse>,
    consolidate_response: Option<ConsolidateDuplicatesResponse>,
    restore_response: Option<RestoreTrashedTrackResponse>,
}

#[derive(Clone, Default)]
struct SpyCatalogRemote {
    state: Arc<Mutex<SpyRemoteState>>,
}

impl SpyCatalogRemote {
    fn with_state(state: SpyRemoteState) -> Self {
        Self {
            state: Arc::new(Mutex::new(state)),
        }
    }

    fn calls(&self) -> Vec<&'static str> {
        self.state.lock().unwrap().calls.clone()
    }

    fn endpoint_updates(&self) -> Vec<UpdateDeviceEndpointRequest> {
        self.state.lock().unwrap().endpoint_updates.clone()
    }
}

impl CatalogRemote for SpyCatalogRemote {
    fn pull_catalog_deltas(
        &self,
        since_seq: i64,
    ) -> BoxFuture<'_, Result<CatalogDeltasFetch, CoreError>> {
        let state = self.state.clone();
        Box::pin(async move {
            let mut guard = state.lock().unwrap();
            guard.calls.push("pull_catalog_deltas");
            let resp = guard
                .deltas_queue
                .pop_front()
                .unwrap_or(CatalogDeltasResponse {
                    current_seq: since_seq,
                    deltas: Vec::new(),
                });
            Ok(CatalogDeltasFetch::Deltas(resp))
        })
    }

    fn fetch_catalog_snapshot(&self) -> BoxFuture<'_, Result<CatalogSnapshotResponse, CoreError>> {
        let state = self.state.clone();
        Box::pin(async move {
            let mut guard = state.lock().unwrap();
            guard.calls.push("fetch_catalog_snapshot");
            Ok(guard
                .snapshot
                .clone()
                .unwrap_or_else(|| CatalogSnapshotResponse {
                    current_seq: 0,
                    playlists: Vec::new(),
                    tracks: Vec::new(),
                    playlist_memberships: Vec::new(),
                    track_tags: Vec::new(),
                    cover_art_blobs: Vec::new(),
                    sync_conflicts: Vec::new(),
                    duplicate_ignores: Vec::new(),
                    tombstoned_tracks: Vec::new(),
                }))
        })
    }

    fn push_catalog_mutations<'a>(
        &'a self,
        req: &'a CatalogMutationsRequest,
    ) -> BoxFuture<'a, Result<PushMutationsOutcome, CoreError>> {
        let state = self.state.clone();
        Box::pin(async move {
            let mut guard = state.lock().unwrap();
            guard.calls.push("push_catalog_mutations");
            Ok(PushMutationsOutcome::Applied(CatalogMutationsResponse {
                batch_seq: req.mutations.len() as i64,
                applied: Vec::new(),
            }))
        })
    }

    fn resolve_conflict<'a>(
        &'a self,
        _conflict_id: Uuid,
        _req: &'a ResolveConflictRequest,
    ) -> BoxFuture<'a, Result<ResolveConflictResponse, CoreError>> {
        let state = self.state.clone();
        Box::pin(async move {
            let mut guard = state.lock().unwrap();
            guard.calls.push("resolve_conflict");
            Ok(guard.conflict_response.clone().unwrap())
        })
    }

    fn ignore_duplicate_pair<'a>(
        &'a self,
        _req: &'a DuplicateIgnoreRequest,
    ) -> BoxFuture<'a, Result<DuplicateIgnoreResponse, CoreError>> {
        let state = self.state.clone();
        Box::pin(async move {
            let mut guard = state.lock().unwrap();
            guard.calls.push("ignore_duplicate_pair");
            Ok(guard.ignore_response.clone().unwrap())
        })
    }

    fn remove_duplicate_ignore<'a>(
        &'a self,
        _req: &'a DuplicateIgnoreRequest,
    ) -> BoxFuture<'a, Result<DeleteDuplicateIgnoreResponse, CoreError>> {
        let state = self.state.clone();
        Box::pin(async move {
            let mut guard = state.lock().unwrap();
            guard.calls.push("remove_duplicate_ignore");
            Ok(guard.remove_ignore_response.clone().unwrap())
        })
    }

    fn consolidate_duplicates<'a>(
        &'a self,
        _req: &'a ConsolidateDuplicatesRequest,
    ) -> BoxFuture<'a, Result<ConsolidateDuplicatesResponse, CoreError>> {
        let state = self.state.clone();
        Box::pin(async move {
            let mut guard = state.lock().unwrap();
            guard.calls.push("consolidate_duplicates");
            Ok(guard.consolidate_response.clone().unwrap())
        })
    }

    fn restore_trashed_track(
        &self,
        _track_id: Uuid,
    ) -> BoxFuture<'_, Result<RestoreTrashedTrackResponse, CoreError>> {
        let state = self.state.clone();
        Box::pin(async move {
            let mut guard = state.lock().unwrap();
            guard.calls.push("restore_trashed_track");
            Ok(guard.restore_response.clone().unwrap())
        })
    }

    fn create_pairing_code<'a>(
        &'a self,
        req: &'a CreatePairingCodeRequest,
    ) -> BoxFuture<'a, Result<CreatePairingCodeResponse, CoreError>> {
        let state = self.state.clone();
        Box::pin(async move {
            state.lock().unwrap().calls.push("create_pairing_code");
            Ok(CreatePairingCodeResponse {
                code: "PAIR-1234".to_string(),
                expires_at: Utc::now(),
                ttl_secs: req.ttl_secs.unwrap_or(600),
            })
        })
    }

    fn list_devices(&self) -> BoxFuture<'_, Result<DevicesListResponse, CoreError>> {
        let state = self.state.clone();
        Box::pin(async move {
            state.lock().unwrap().calls.push("list_devices");
            Ok(DevicesListResponse {
                devices: Vec::new(),
                current_seq: None,
            })
        })
    }

    fn rotate_tls_fingerprint<'a>(
        &'a self,
        device_id: Uuid,
        req: &'a RotateTlsFingerprintRequest,
    ) -> BoxFuture<'a, Result<lomus_core::DeviceInfo, CoreError>> {
        let state = self.state.clone();
        Box::pin(async move {
            state.lock().unwrap().calls.push("rotate_tls_fingerprint");
            Ok(lomus_core::DeviceInfo {
                device_id,
                name: "dev".to_string(),
                platform: "linux".to_string(),
                tls_fingerprint: Some(req.tls_fingerprint.clone()),
                p2p_addr: None,
                last_pulled_seq: 0,
                last_sync_at: None,
                pending_blob_deliveries: 0,
                pending_blob_bytes: 0,
                last_seen_ip: None,
                created_at: None,
            })
        })
    }

    fn revoke_device(
        &self,
        target_device_id: Uuid,
    ) -> BoxFuture<'_, Result<RevokeDeviceResponse, CoreError>> {
        let state = self.state.clone();
        Box::pin(async move {
            state.lock().unwrap().calls.push("revoke_device");
            Ok(RevokeDeviceResponse {
                device_id: target_device_id,
                revoked_at: Utc::now(),
                cleaned_blob_deliveries: 0,
                cleaned_r2_objects: 0,
            })
        })
    }

    fn update_device_endpoint<'a>(
        &'a self,
        req: &'a UpdateDeviceEndpointRequest,
    ) -> BoxFuture<'a, Result<lomus_core::DeviceInfo, CoreError>> {
        let state = self.state.clone();
        Box::pin(async move {
            let mut guard = state.lock().unwrap();
            guard.calls.push("update_device_endpoint");
            guard.endpoint_updates.push(req.clone());
            Ok(lomus_core::DeviceInfo {
                device_id: Uuid::new_v4(),
                name: "dev".to_string(),
                platform: "linux".to_string(),
                tls_fingerprint: req.tls_fingerprint.clone(),
                p2p_addr: req.p2p_addr.clone(),
                last_pulled_seq: 0,
                last_sync_at: None,
                pending_blob_deliveries: 0,
                pending_blob_bytes: 0,
                last_seen_ip: None,
                created_at: None,
            })
        })
    }

    fn fetch_pending_blobs(&self) -> BoxFuture<'_, Result<PendingBlobsResponse, CoreError>> {
        let state = self.state.clone();
        Box::pin(async move {
            state.lock().unwrap().calls.push("fetch_pending_blobs");
            Ok(PendingBlobsResponse {
                pending: Vec::new(),
                r2_enabled: false,
                uploads_needed: Vec::new(),
            })
        })
    }

    fn presign_blob_upload<'a>(
        &'a self,
        _req: &'a PresignBlobRequest,
    ) -> BoxFuture<'a, Result<PresignUploadResponse, CoreError>> {
        Box::pin(async {
            Ok(PresignUploadResponse {
                status: PresignUploadStatus::NotNeeded,
                upload_url: None,
                r2_key: None,
                expires_in_secs: None,
            })
        })
    }

    fn complete_blob_stage<'a>(
        &'a self,
        req: &'a StageCompleteRequest,
    ) -> BoxFuture<'a, Result<StageCompleteResponse, CoreError>> {
        let r2_key = req.r2_key.clone();
        Box::pin(async move {
            Ok(StageCompleteResponse {
                staged: true,
                r2_key,
                byte_size: 0,
                evicted_count: 0,
            })
        })
    }

    fn presign_blob_download<'a>(
        &'a self,
        _req: &'a PresignBlobRequest,
    ) -> BoxFuture<'a, Result<PresignDownloadResponse, CoreError>> {
        Box::pin(async { unreachable!("not expected in spy") })
    }

    fn ack_blobs<'a>(
        &'a self,
        req: &'a BlobsAckRequest,
    ) -> BoxFuture<'a, Result<BlobsAckResponse, CoreError>> {
        let count = req.acks.len();
        Box::pin(async move { Ok(BlobsAckResponse { updated: count }) })
    }
}

fn open_test_session(
    tmp: &TempDir,
    remote: Arc<dyn CatalogRemote>,
    fs_ops: Arc<dyn FsOps>,
    discovery: Arc<MemoryDeviceDiscovery>,
) -> (
    SyncSession,
    LocalStore,
    Arc<MemoryCredentialStore>,
    Uuid,
    std::path::PathBuf,
) {
    let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
    let creds = Arc::new(MemoryCredentialStore::new());
    let device_id = Uuid::new_v4();
    let lib_root = tmp.path().join("lib");
    fs::create_dir_all(&lib_root).unwrap();
    store
        .set_device_registration(device_id, "https://catalog.example.test/", &lib_root)
        .unwrap();
    creds.save_token(device_id, "tok-test").unwrap();

    let session = SyncSession::open_with(
        store.clone(),
        creds.clone(),
        SessionAdapters {
            remote: Some(remote),
            fs_ops,
            discovery,
            discovery_timeout: Duration::from_millis(50),
            retry_policy: TransferRetryPolicy::default(),
            ..SessionAdapters::default()
        },
    )
    .unwrap();
    (session, store, creds, device_id, lib_root)
}

#[test]
fn sync_session_rejects_uninitialized_device_variants() {
    assert_clone_send_sync::<SyncSession>();

    let tmp = TempDir::new().unwrap();
    let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
    let creds: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::new());

    // 1. Completely uninitialized store.
    let err = SyncSession::open(store.clone(), creds.clone()).unwrap_err();
    assert!(matches!(err, CoreError::NotInitialized), "got: {err:?}");

    // 2. Registered in SQLite, but bearer token missing from CredentialStore.
    let device_id = Uuid::new_v4();
    let lib_root = tmp.path().join("lib");
    fs::create_dir_all(&lib_root).unwrap();
    store
        .set_device_registration(device_id, "https://catalog.example.test/", &lib_root)
        .unwrap();

    let err_missing_token = SyncSession::open(store.clone(), creds.clone()).unwrap_err();
    assert!(
        matches!(err_missing_token, CoreError::NotInitialized),
        "got: {err_missing_token:?}"
    );

    // 3. Token present, but still rejected even if a custom CatalogRemote is supplied
    //    when registration fields are missing.
    let store_no_reg = LocalStore::open(tmp.path().join("no_reg.db")).unwrap();
    let err_no_reg = SyncSession::open_with(
        store_no_reg,
        creds,
        SessionAdapters {
            remote: Some(Arc::new(SpyCatalogRemote::default())),
            ..SessionAdapters::default()
        },
    )
    .unwrap_err();
    assert!(
        matches!(err_no_reg, CoreError::NotInitialized),
        "got: {err_no_reg:?}"
    );
}

#[tokio::test]
async fn sync_session_caches_normalized_identity_redacts_debug_and_clones_across_tasks() {
    let tmp = TempDir::new().unwrap();
    let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
    let creds = Arc::new(MemoryCredentialStore::new());
    let device_id = Uuid::new_v4();
    let lib_root = tmp.path().join("lib");
    fs::create_dir_all(&lib_root).unwrap();

    let secret_token = "super-secret-bearer-token-999";
    store
        .set_device_registration(device_id, "https://catalog.example.test///", &lib_root)
        .unwrap();
    creds.save_token(device_id, secret_token).unwrap();

    let session = SyncSession::open(store, creds).unwrap();
    assert_eq!(session.device_id(), device_id);
    assert_eq!(session.server_url(), "https://catalog.example.test");
    assert_eq!(session.library_root(), lib_root.as_path());

    let debug_str = format!("{session:?}");
    assert!(
        !debug_str.contains(secret_token),
        "Debug leaked token: {debug_str}"
    );

    let cloned = session.clone();
    let spawned_id = tokio::spawn(async move { cloned.device_id() })
        .await
        .unwrap();
    assert_eq!(spawned_id, device_id);
}

#[tokio::test]
async fn sync_with_preserves_session_adapters_and_device_methods_delegate_to_remote() {
    let tmp = TempDir::new().unwrap();
    let spy = Arc::new(SpyCatalogRemote::default());
    let fs_ops = Arc::new(RecordingFsOps::default());
    let discovery = Arc::new(MemoryDeviceDiscovery::new());
    let (session, _store, creds, device_id, _lib_root) =
        open_test_session(&tmp, spy.clone(), fs_ops, discovery);

    // sync_with(SyncRunOptions::default()) and sync_with(mode override) keep using `spy`.
    let summary = session
        .sync_with(SyncRunOptions {
            sync_mode: Some(SyncMode::LocalOnly),
            ..SyncRunOptions::default()
        })
        .await
        .unwrap();
    assert_eq!(summary.sync_mode, SyncMode::LocalOnly);

    let summary_default = session.sync().await.unwrap();
    assert_eq!(summary_default.sync_mode, SyncMode::Auto);

    // Device methods delegate via the session's CatalogRemote.
    let pairing = session.mint_pairing_code(Some(300)).await.unwrap();
    assert_eq!(pairing.code, "PAIR-1234");
    assert_eq!(pairing.ttl_secs, 300);

    let devices = session.list_devices().await.unwrap();
    assert!(devices.is_empty());

    let rotated = session.rotate_tls_identity().await.unwrap();
    assert!(rotated.tls_fingerprint.is_some());
    assert_eq!(
        creds
            .load_tls_identity(device_id)
            .unwrap()
            .unwrap()
            .fingerprint,
        rotated.tls_fingerprint.unwrap()
    );

    let target = Uuid::new_v4();
    let revoked = session.revoke_device(target).await.unwrap();
    assert_eq!(revoked.device_id, target);

    let calls = spy.calls();
    assert!(calls.contains(&"pull_catalog_deltas"));
    assert!(calls.contains(&"fetch_pending_blobs"));
    assert!(calls.contains(&"create_pairing_code"));
    assert!(calls.contains(&"list_devices"));
    assert!(calls.contains(&"rotate_tls_fingerprint"));
    assert!(calls.contains(&"revoke_device"));
    assert!(calls.contains(&"update_device_endpoint"));
}

#[tokio::test]
async fn resolve_conflict_and_duplicate_ignore_methods_honor_session_fs_ops() {
    let tmp = TempDir::new().unwrap();
    let fs_ops = Arc::new(RecordingFsOps::default());
    let discovery = Arc::new(MemoryDeviceDiscovery::new());

    let now = Utc::now();
    let device_id = Uuid::new_v4();
    let playlist_id = Uuid::new_v4();
    let track_a_id = Uuid::new_v4();
    let track_b_id = Uuid::new_v4();
    let (canon_a, canon_b) = DuplicateIgnore::canonical_pair(track_a_id, track_b_id).unwrap();

    // Seed local files and Catalog entries so membership tombstone deltas delete real files via FsOps.
    let lib_root = tmp.path().join("lib");
    let file_1 = lib_root.join("Mix").join("One.flac");
    let file_2 = lib_root.join("Mix").join("Two.flac");
    let file_3 = lib_root.join("Mix").join("Three.flac");
    write_minimal_flac(&file_1, [0x01; 16]);
    write_minimal_flac(&file_2, [0x02; 16]);
    write_minimal_flac(&file_3, [0x03; 16]);
    let hash_1 = inspect_audio_file(&file_1).unwrap().stream_hash;
    let hash_2 = inspect_audio_file(&file_2).unwrap().stream_hash;
    let hash_3 = inspect_audio_file(&file_3).unwrap().stream_hash;

    let track_3_id = Uuid::new_v4();
    let mem_tomb_1 = PlaylistMembership {
        playlist_id,
        track_id: track_a_id,
        added_at: now,
        added_by: device_id,
        version: 2,
        deleted_at: Some(now),
        deleted_by: Some(device_id),
    };
    let mem_tomb_2 = PlaylistMembership {
        playlist_id,
        track_id: track_b_id,
        added_at: now,
        added_by: device_id,
        version: 2,
        deleted_at: Some(now),
        deleted_by: Some(device_id),
    };
    let mem_tomb_3 = PlaylistMembership {
        playlist_id,
        track_id: track_3_id,
        added_at: now,
        added_by: device_id,
        version: 2,
        deleted_at: Some(now),
        deleted_by: Some(device_id),
    };
    let mk_delta = |seq: i64, m: &PlaylistMembership| CatalogDeltaEntry {
        seq,
        entity_type: CatalogEntityType::PlaylistMembership,
        entity_id: format!("{}:{}", m.playlist_id, m.track_id),
        op: MutationOp::Tombstone,
        payload: serde_json::to_value(m).unwrap(),
        origin_device_id: device_id,
        created_at: now,
    };

    let conflict_id = Uuid::new_v4();
    let mut state = SpyRemoteState {
        conflict_response: Some(ResolveConflictResponse {
            conflict: SyncConflict {
                conflict_id,
                conflict_kind: ConflictKind::LwwCollision,
                entity_type: CatalogEntityType::TrackTag,
                entity_id: format!("{track_a_id}:title"),
                track_id: Some(track_a_id),
                playlist_id: None,
                field_name: "title".to_string(),
                winning_value: Some("A".to_string()),
                winning_edited_at: Some(now),
                winning_device_id: Some(device_id),
                losing_value: Some("B".to_string()),
                losing_edited_at: Some(now),
                losing_device_id: Some(device_id),
                created_at: now,
                resolved_at: Some(now),
                resolution: Some(ConflictResolution::AcceptWinner),
                resolved_by: Some(device_id),
            },
            applied_mutation: None,
            pruned_count: 0,
        }),
        ignore_response: Some(DuplicateIgnoreResponse {
            ignore: DuplicateIgnore {
                track_a_id: canon_a,
                track_b_id: canon_b,
                created_at: now,
            },
            seq: 2,
        }),
        remove_ignore_response: Some(DeleteDuplicateIgnoreResponse {
            track_a_id: canon_a,
            track_b_id: canon_b,
            removed: true,
            seq: Some(3),
        }),
        ..Default::default()
    };
    state.deltas_queue.push_back(CatalogDeltasResponse {
        current_seq: 1,
        deltas: vec![mk_delta(1, &mem_tomb_1)],
    });
    state.deltas_queue.push_back(CatalogDeltasResponse {
        current_seq: 2,
        deltas: vec![mk_delta(2, &mem_tomb_2)],
    });
    state.deltas_queue.push_back(CatalogDeltasResponse {
        current_seq: 3,
        deltas: vec![mk_delta(3, &mem_tomb_3)],
    });

    let spy = Arc::new(SpyCatalogRemote::with_state(state));
    let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
    let creds = Arc::new(MemoryCredentialStore::new());
    store
        .set_device_registration(device_id, "https://catalog.example.test", &lib_root)
        .unwrap();
    creds.save_token(device_id, "tok").unwrap();

    // Seed initial playlist, tracks, memberships, and local_files via a snapshot.
    let mk_track = |tid: Uuid, name: &str, hash: &str| Track {
        track_id: tid,
        codec: "flac".to_string(),
        stream_hash: hash.to_string(),
        byte_size: 42,
        duration_ms: Some(1000),
        sample_rate_hz: Some(44100),
        channels: Some(2),
        bit_depth: Some(16),
        canonical_filename: name.to_string(),
        filename_edited_at: now,
        filename_edited_by: device_id,
        blob_state: "present".to_string(),
        date_added: now,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let mk_mem = |tid: Uuid| PlaylistMembership {
        playlist_id,
        track_id: tid,
        added_at: now,
        added_by: device_id,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    store
        .apply_snapshot_and_advance_seq(&CatalogSnapshotResponse {
            current_seq: 0,
            playlists: vec![Playlist {
                playlist_id,
                name: "Mix".to_string(),
                name_edited_at: now,
                name_edited_by: device_id,
                version: 1,
                deleted_at: None,
                deleted_by: None,
            }],
            tracks: vec![
                mk_track(track_a_id, "One.flac", &hash_1),
                mk_track(track_b_id, "Two.flac", &hash_2),
                mk_track(track_3_id, "Three.flac", &hash_3),
            ],
            playlist_memberships: vec![mk_mem(track_a_id), mk_mem(track_b_id), mk_mem(track_3_id)],
            track_tags: Vec::new(),
            cover_art_blobs: Vec::new(),
            sync_conflicts: Vec::new(),
            duplicate_ignores: Vec::new(),
            tombstoned_tracks: Vec::new(),
        })
        .unwrap();

    let session = SyncSession::open_with(
        store,
        creds,
        SessionAdapters {
            remote: Some(spy.clone()),
            fs_ops: fs_ops.clone(),
            discovery,
            ..SessionAdapters::default()
        },
    )
    .unwrap();
    session.scan_library().unwrap();

    // 1. resolve_conflict invokes FsOps::remove_file when delta deletes membership.
    session
        .resolve_conflict(conflict_id, ConflictResolution::AcceptWinner)
        .await
        .unwrap();
    assert_eq!(fs_ops.remove_file_calls.load(Ordering::SeqCst), 1);
    assert!(!file_1.exists());

    // 2. ignore_duplicate_pair invokes FsOps::remove_file via session adapter.
    session
        .ignore_duplicate_pair(track_a_id, track_b_id)
        .await
        .unwrap();
    assert_eq!(fs_ops.remove_file_calls.load(Ordering::SeqCst), 2);
    assert!(!file_2.exists());

    // 3. remove_duplicate_ignore invokes FsOps::remove_file via session adapter.
    session
        .remove_duplicate_ignore(track_a_id, track_b_id)
        .await
        .unwrap();
    assert_eq!(fs_ops.remove_file_calls.load(Ordering::SeqCst), 3);
    assert!(!file_3.exists());
}

#[tokio::test]
async fn sync_session_covers_tags_filename_serve_and_sync_with() {
    let tmp = TempDir::new().unwrap();
    let spy = Arc::new(SpyCatalogRemote::default());
    let fs_ops = Arc::new(RecordingFsOps::default());
    let discovery = Arc::new(MemoryDeviceDiscovery::new());
    let (session, store, _creds, _device_id, lib_root) =
        open_test_session(&tmp, spy.clone(), fs_ops.clone(), discovery.clone());

    write_minimal_flac(&lib_root.join("Mix").join("Alpha.flac"), [0xaa; 16]);
    let scan = session.scan_library().unwrap();
    assert_eq!(scan.scanned_files, 1);

    let track_id = store
        .pending_outbox()
        .unwrap()
        .into_iter()
        .find(|item| item.entity_type == CatalogEntityType::Track)
        .map(|item| Uuid::parse_str(&item.entity_id).unwrap())
        .unwrap();
    session
        .update_track_tags(track_id, &[("title", Some("Alpha Title"))], None)
        .unwrap();
    let renamed = session
        .update_canonical_filename(track_id, "Alpha Renamed.flac")
        .unwrap();
    assert_eq!(renamed, "Alpha Renamed.flac");
    assert!(
        fs_ops.rename_file_calls.load(Ordering::SeqCst) >= 1,
        "expected session FsOps::rename_file to be used"
    );

    // ServeSession started from SyncSession uses its discovery and CatalogRemote.
    let serve = session
        .start_serve_session(ServeOptions {
            bind_addr: "127.0.0.1:0".parse().unwrap(),
            advertise_addr: Some("100.64.0.1:41820".parse().unwrap()),
            enable_mdns: true,
            register_tailscale_fallback: false,
        })
        .await
        .unwrap();
    serve.shutdown().await;

    let updates = spy.endpoint_updates();
    assert_eq!(updates.len(), 2);
    assert!(!updates[0].clear_p2p_addr);
    assert!(updates[1].clear_p2p_addr);

    // SyncSession::sync_with supports custom `remote` and `reconcile_confirm`.
    let tmp2 = TempDir::new().unwrap();
    let snap_state = SpyRemoteState {
        snapshot: Some(CatalogSnapshotResponse {
            current_seq: 5,
            playlists: Vec::new(),
            tracks: Vec::new(),
            playlist_memberships: Vec::new(),
            track_tags: Vec::new(),
            cover_art_blobs: Vec::new(),
            sync_conflicts: Vec::new(),
            duplicate_ignores: Vec::new(),
            tombstoned_tracks: Vec::new(),
        }),
        ..Default::default()
    };
    let spy2 = Arc::new(SpyCatalogRemote::with_state(snap_state));
    let store2 = LocalStore::open(tmp2.path().join("lomus2.db")).unwrap();
    let creds2 = Arc::new(MemoryCredentialStore::new());
    let dev2 = Uuid::new_v4();
    let lib2 = tmp2.path().join("lib2");
    write_minimal_flac(&lib2.join("Mix").join("Seed.flac"), [0xbb; 16]);
    store2
        .set_device_registration(dev2, "https://catalog.example.test", &lib2)
        .unwrap();
    creds2.save_token(dev2, "tok2").unwrap();

    // When `snapshot` has 0 matched/tombstoned, auto-reconcile skips; verify `SyncSession::sync_with` uses `remote`.
    let session2 = SyncSession::open_with(
        store2,
        creds2,
        SessionAdapters {
            remote: Some(spy2.clone()),
            fs_ops,
            discovery,
            ..SessionAdapters::default()
        },
    )
    .unwrap();
    let sum2 = match session2
        .sync_interactive(SyncRunOptions::default())
        .await
        .unwrap()
    {
        SyncOutcome::Completed(sum) => sum,
        SyncOutcome::NeedsSeedReconcileConfirm(_) => {
            panic!("empty snapshot must not trigger seed reconciliation prompt")
        }
    };
    assert_eq!(sum2.last_pulled_seq, 0);
    assert!(spy2.calls().contains(&"fetch_catalog_snapshot"));
    assert!(spy2.calls().contains(&"pull_catalog_deltas"));
}

#[tokio::test]
async fn sync_session_consolidate_restore_and_seed_reconcile_honor_adapters() {
    let tmp = TempDir::new().unwrap();
    let now = Utc::now();
    let device_id = Uuid::new_v4();
    let playlist_id = Uuid::new_v4();
    let kept_id = Uuid::new_v4();
    let drop_id = Uuid::new_v4();

    let lib_root = tmp.path().join("lib");
    let kept_path = lib_root.join("Mix").join("Kept.flac");
    let drop_path = lib_root.join("Mix").join("Drop.flac");
    write_minimal_flac(&kept_path, [0x11; 16]);
    write_minimal_flac(&drop_path, [0x22; 16]);
    let kept_hash = inspect_audio_file(&kept_path).unwrap().stream_hash;
    let drop_hash = inspect_audio_file(&drop_path).unwrap().stream_hash;

    let kept_track = Track {
        track_id: kept_id,
        codec: "flac".to_string(),
        stream_hash: kept_hash,
        byte_size: 42,
        duration_ms: Some(1000),
        sample_rate_hz: Some(44100),
        channels: Some(2),
        bit_depth: Some(16),
        canonical_filename: "Kept.flac".to_string(),
        filename_edited_at: now,
        filename_edited_by: device_id,
        blob_state: "present".to_string(),
        date_added: now,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let drop_track_live = Track {
        track_id: drop_id,
        codec: "flac".to_string(),
        stream_hash: drop_hash,
        byte_size: 42,
        duration_ms: Some(1000),
        sample_rate_hz: Some(44100),
        channels: Some(2),
        bit_depth: Some(16),
        canonical_filename: "Drop.flac".to_string(),
        filename_edited_at: now,
        filename_edited_by: device_id,
        blob_state: "present".to_string(),
        date_added: now,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let drop_track_tomb = Track {
        version: 2,
        deleted_at: Some(now),
        deleted_by: Some(device_id),
        ..drop_track_live.clone()
    };
    let drop_track_restored = Track {
        version: 3,
        deleted_at: None,
        deleted_by: None,
        ..drop_track_live.clone()
    };
    let drop_mem_restored = PlaylistMembership {
        playlist_id,
        track_id: drop_id,
        added_at: now,
        added_by: device_id,
        version: 3,
        deleted_at: None,
        deleted_by: None,
    };

    let mut state = SpyRemoteState {
        consolidate_response: Some(ConsolidateDuplicatesResponse {
            kept_track: kept_track.clone(),
            merged_playlist_ids: Vec::new(),
            backfilled_fields: Vec::new(),
            tombstoned_track_ids: vec![drop_id],
            seq: 1,
        }),
        restore_response: Some(RestoreTrashedTrackResponse {
            track: drop_track_restored.clone(),
            restored_playlist_ids: vec![playlist_id],
            seq: 2,
        }),
        ..Default::default()
    };
    state.deltas_queue.push_back(CatalogDeltasResponse {
        current_seq: 1,
        deltas: vec![CatalogDeltaEntry {
            seq: 1,
            entity_type: CatalogEntityType::Track,
            entity_id: drop_id.to_string(),
            op: MutationOp::Tombstone,
            payload: serde_json::to_value(&drop_track_tomb).unwrap(),
            origin_device_id: device_id,
            created_at: now,
        }],
    });
    state.deltas_queue.push_back(CatalogDeltasResponse {
        current_seq: 2,
        deltas: vec![
            CatalogDeltaEntry {
                seq: 2,
                entity_type: CatalogEntityType::Track,
                entity_id: drop_id.to_string(),
                op: MutationOp::Resurrect,
                payload: serde_json::to_value(&drop_track_restored).unwrap(),
                origin_device_id: device_id,
                created_at: now,
            },
            CatalogDeltaEntry {
                seq: 3,
                entity_type: CatalogEntityType::PlaylistMembership,
                entity_id: format!("{playlist_id}:{drop_id}"),
                op: MutationOp::Resurrect,
                payload: serde_json::to_value(&drop_mem_restored).unwrap(),
                origin_device_id: device_id,
                created_at: now,
            },
        ],
    });

    let spy = Arc::new(SpyCatalogRemote::with_state(state));
    let fs_ops = Arc::new(RecordingFsOps::default());
    let discovery = Arc::new(MemoryDeviceDiscovery::new());

    let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
    let creds = Arc::new(MemoryCredentialStore::new());
    store
        .set_device_registration(device_id, "https://catalog.example.test", &lib_root)
        .unwrap();
    creds.save_token(device_id, "tok").unwrap();
    store
        .apply_snapshot_and_advance_seq(&CatalogSnapshotResponse {
            current_seq: 0,
            playlists: vec![Playlist {
                playlist_id,
                name: "Mix".to_string(),
                name_edited_at: now,
                name_edited_by: device_id,
                version: 1,
                deleted_at: None,
                deleted_by: None,
            }],
            tracks: vec![kept_track.clone(), drop_track_live],
            playlist_memberships: vec![
                PlaylistMembership {
                    playlist_id,
                    track_id: kept_id,
                    added_at: now,
                    added_by: device_id,
                    version: 1,
                    deleted_at: None,
                    deleted_by: None,
                },
                PlaylistMembership {
                    playlist_id,
                    track_id: drop_id,
                    added_at: now,
                    added_by: device_id,
                    version: 1,
                    deleted_at: None,
                    deleted_by: None,
                },
            ],
            track_tags: Vec::new(),
            cover_art_blobs: Vec::new(),
            sync_conflicts: Vec::new(),
            duplicate_ignores: Vec::new(),
            tombstoned_tracks: Vec::new(),
        })
        .unwrap();

    let session = SyncSession::open_with(
        store,
        creds,
        SessionAdapters {
            remote: Some(spy.clone()),
            fs_ops: fs_ops.clone(),
            discovery: discovery.clone(),
            ..SessionAdapters::default()
        },
    )
    .unwrap();
    session.scan_library().unwrap();

    // Consolidate moves Drop.flac to .lomus/trash/ via FsOps::rename_file.
    let cons = session
        .consolidate_duplicates(kept_id, &[drop_id])
        .await
        .unwrap();
    assert_eq!(cons.tombstoned_track_ids, vec![drop_id]);
    assert!(!drop_path.exists());
    assert!(fs_ops.rename_file_calls.load(Ordering::SeqCst) >= 1);

    // Restore moves Drop.flac back from .lomus/trash/ via FsOps::rename_file.
    let before_restore_renames = fs_ops.rename_file_calls.load(Ordering::SeqCst);
    let restored = session.restore_trashed_track(drop_id).await.unwrap();
    assert_eq!(restored.track_id, drop_id);
    assert!(drop_path.exists());
    assert!(fs_ops.rename_file_calls.load(Ordering::SeqCst) > before_restore_renames);

    // Seed reconciliation plan/apply/reconcile on SyncSession honor adapters.
    let tmp_seed = TempDir::new().unwrap();
    let lib_seed = tmp_seed.path().join("lib_seed");
    let seed_file = lib_seed.join("OldMix").join("wrong.flac");
    write_minimal_flac(&seed_file, [0x44; 16]);
    let seed_hash = inspect_audio_file(&seed_file).unwrap().stream_hash;
    let seed_track_id = Uuid::new_v4();
    let seed_playlist_id = Uuid::new_v4();
    let mut seed_state = SpyRemoteState {
        snapshot: Some(CatalogSnapshotResponse {
            current_seq: 10,
            playlists: vec![Playlist {
                playlist_id: seed_playlist_id,
                name: "Favorites".to_string(),
                name_edited_at: now,
                name_edited_by: device_id,
                version: 1,
                deleted_at: None,
                deleted_by: None,
            }],
            tracks: vec![Track {
                track_id: seed_track_id,
                codec: "flac".to_string(),
                stream_hash: seed_hash,
                byte_size: 42,
                duration_ms: Some(1000),
                sample_rate_hz: Some(44100),
                channels: Some(2),
                bit_depth: Some(16),
                canonical_filename: "Matched.flac".to_string(),
                filename_edited_at: now,
                filename_edited_by: device_id,
                blob_state: "present".to_string(),
                date_added: now,
                version: 1,
                deleted_at: None,
                deleted_by: None,
            }],
            playlist_memberships: vec![PlaylistMembership {
                playlist_id: seed_playlist_id,
                track_id: seed_track_id,
                added_at: now,
                added_by: device_id,
                version: 1,
                deleted_at: None,
                deleted_by: None,
            }],
            track_tags: Vec::new(),
            cover_art_blobs: Vec::new(),
            sync_conflicts: Vec::new(),
            duplicate_ignores: Vec::new(),
            tombstoned_tracks: Vec::new(),
        }),
        ..Default::default()
    };
    seed_state.deltas_queue.push_back(CatalogDeltasResponse {
        current_seq: 10,
        deltas: Vec::new(),
    });

    let seed_spy = Arc::new(SpyCatalogRemote::with_state(seed_state));
    let seed_store = LocalStore::open(tmp_seed.path().join("seed.db")).unwrap();
    let seed_creds = Arc::new(MemoryCredentialStore::new());
    seed_store
        .set_device_registration(device_id, "https://catalog.example.test", &lib_seed)
        .unwrap();
    seed_creds.save_token(device_id, "tok-seed").unwrap();
    let seed_session = SyncSession::open_with(
        seed_store,
        seed_creds,
        SessionAdapters {
            remote: Some(seed_spy.clone()),
            fs_ops: fs_ops.clone(),
            discovery,
            ..SessionAdapters::default()
        },
    )
    .unwrap();

    // Declining reconcile_seed_library returns ReconcileAborted without touching disk.
    let abort_err = seed_session
        .reconcile_seed_library(|s| {
            assert_eq!(s.matched_tracks, 1);
            false
        })
        .await
        .unwrap_err();
    assert!(matches!(abort_err, CoreError::ReconcileAborted));
    assert!(seed_file.exists());

    // Plan + apply aligns the matched track onto Favorites/Matched.flac using session adapters.
    let plan = seed_session.plan_seed_reconciliation().await.unwrap();
    assert_eq!(plan.summary.matched_tracks, 1);
    let outcome = seed_session.apply_seed_reconciliation(plan).await.unwrap();
    assert_eq!(outcome.summary.matched_tracks, 1);
    assert!(lib_seed.join("Favorites").join("Matched.flac").is_file());
    assert!(!seed_file.exists());
}

#[tokio::test]
async fn sync_progress_events_and_cooperative_cancellation_work_at_session_seam() {
    use lomus_core::{SyncCancelToken, SyncPhase, SyncProgressEvent};

    let tmp = TempDir::new().unwrap();
    let lib_root = tmp.path().join("lib");
    write_minimal_flac(&lib_root.join("Mix").join("Alpha.flac"), [0x11; 16]);
    write_minimal_flac(&lib_root.join("Mix").join("Beta.flac"), [0x22; 16]);
    write_minimal_flac(&lib_root.join("Mix").join("Gamma.flac"), [0x33; 16]);

    let device_id = Uuid::new_v4();
    let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
    let creds = Arc::new(MemoryCredentialStore::new());
    store
        .set_device_registration(device_id, "https://catalog.example.test", &lib_root)
        .unwrap();
    store.set_sync_mode(SyncMode::LocalOnly).unwrap();
    creds.save_token(device_id, "tok-prog").unwrap();

    let server = lomus_core::MemoryCatalogServer::default();
    server.register_device(device_id, "test", "linux");
    let remote = Arc::new(server.connect(device_id));
    let session = SyncSession::open_with(
        store.clone(),
        creds.clone(),
        SessionAdapters {
            remote: Some(remote.clone()),
            discovery: Arc::new(MemoryDeviceDiscovery::new()),
            discovery_timeout: Duration::from_millis(10),
            ..SessionAdapters::default()
        },
    )
    .unwrap();

    // 1. Mid-scan cooperative cancellation rolls back scan transaction cleanly.
    let cancel_token = SyncCancelToken::new();
    let cancel_trigger = cancel_token.clone();
    let cancel_events = Arc::new(Mutex::new(Vec::<SyncProgressEvent>::new()));
    let cancel_sink = cancel_events.clone();
    let cancel_err = session
        .sync_with(SyncRunOptions {
            progress: Some(Arc::new(move |ev| {
                if ev.phase == SyncPhase::ScanningLibrary && ev.items_done >= 1 {
                    cancel_trigger.cancel();
                }
                cancel_sink.lock().unwrap().push(ev);
            })),
            cancel: Some(cancel_token),
            ..SyncRunOptions::default()
        })
        .await
        .unwrap_err();
    assert!(matches!(cancel_err, CoreError::SyncCancelled));
    assert!(
        store.list_local_files().unwrap().is_empty(),
        "cancelled scan must roll back local_files transaction cleanly"
    );

    // 2. Full sync emits ordered phase events with exact item counts and filenames.
    let events = Arc::new(Mutex::new(Vec::<SyncProgressEvent>::new()));
    let sink = events.clone();
    let summary = session
        .sync_with(SyncRunOptions {
            progress: Some(Arc::new(move |ev| {
                sink.lock().unwrap().push(ev);
            })),
            ..SyncRunOptions::default()
        })
        .await
        .unwrap();
    assert_eq!(summary.scan.hashed_files, 3);

    let recorded = events.lock().unwrap();
    let scan_events: Vec<&SyncProgressEvent> = recorded
        .iter()
        .filter(|e| e.phase == SyncPhase::ScanningLibrary)
        .collect();
    assert!(
        scan_events.iter().any(
            |e| e.items_total == Some(3) && e.current_item.as_deref() == Some("Mix/Alpha.flac")
        )
    );
    assert!(
        scan_events
            .iter()
            .any(|e| e.phase_completed && e.items_done == 3 && e.items_total == Some(3))
    );
    assert!(
        recorded
            .iter()
            .any(|e| e.phase == SyncPhase::PullingCatalog && e.phase_completed)
    );
    assert!(
        recorded
            .iter()
            .any(|e| e.phase == SyncPhase::PushingCatalog && e.phase_completed)
    );
    assert!(
        recorded
            .iter()
            .any(|e| e.phase == SyncPhase::CleaningUp && e.phase_completed)
    );
}

#[tokio::test]
async fn seed_reconcile_progress_and_cancel_work_at_session_seam() {
    use lomus_core::{SyncCancelToken, SyncPhase, SyncProgressEvent};

    let tmp = TempDir::new().unwrap();
    let lib_root = tmp.path().join("lib");
    let file_a = lib_root.join("Incoming").join("Matched.flac");
    let file_b = lib_root.join("Incoming").join("Unknown.flac");
    write_minimal_flac(&file_a, [0x44; 16]);
    write_minimal_flac(&file_b, [0x55; 16]);
    let hash_a = inspect_audio_file(&file_a).unwrap().stream_hash;

    let now = Utc::now();
    let device_id = Uuid::new_v4();
    let playlist_id = Uuid::new_v4();
    let track_id = Uuid::new_v4();
    let state = SpyRemoteState {
        snapshot: Some(CatalogSnapshotResponse {
            current_seq: 5,
            playlists: vec![Playlist {
                playlist_id,
                name: "CatalogMix".to_string(),
                name_edited_at: now,
                name_edited_by: device_id,
                version: 1,
                deleted_at: None,
                deleted_by: None,
            }],
            tracks: vec![Track {
                track_id,
                codec: "flac".to_string(),
                stream_hash: hash_a,
                byte_size: 42,
                duration_ms: Some(1000),
                sample_rate_hz: Some(44100),
                channels: Some(2),
                bit_depth: Some(16),
                canonical_filename: "Matched.flac".to_string(),
                filename_edited_at: now,
                filename_edited_by: device_id,
                blob_state: "present".to_string(),
                date_added: now,
                version: 1,
                deleted_at: None,
                deleted_by: None,
            }],
            playlist_memberships: vec![PlaylistMembership {
                playlist_id,
                track_id,
                added_at: now,
                added_by: device_id,
                version: 1,
                deleted_at: None,
                deleted_by: None,
            }],
            track_tags: Vec::new(),
            cover_art_blobs: Vec::new(),
            sync_conflicts: Vec::new(),
            duplicate_ignores: Vec::new(),
            tombstoned_tracks: Vec::new(),
        }),
        deltas_queue: VecDeque::from([CatalogDeltasResponse {
            current_seq: 5,
            deltas: Vec::new(),
        }]),
        ..Default::default()
    };

    let spy = Arc::new(SpyCatalogRemote::with_state(state));
    let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
    let creds = Arc::new(MemoryCredentialStore::new());
    store
        .set_device_registration(device_id, "https://catalog.example.test", &lib_root)
        .unwrap();
    creds.save_token(device_id, "tok-seed").unwrap();
    let session = SyncSession::open_with(
        store.clone(),
        creds,
        SessionAdapters {
            remote: Some(spy),
            discovery: Arc::new(MemoryDeviceDiscovery::new()),
            ..SessionAdapters::default()
        },
    )
    .unwrap();

    // Pre-cancelled plan aborts immediately without hashing.
    let pre_cancel = SyncCancelToken::new();
    pre_cancel.cancel();
    let err = session
        .plan_seed_reconciliation_with_options(None, Some(pre_cancel))
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::SyncCancelled));

    // Planning emits PlanningSeed progress for both local files, then ApplyingSeed completes cleanly.
    let events = Arc::new(Mutex::new(Vec::<SyncProgressEvent>::new()));
    let sink = events.clone();
    let plan = session
        .plan_seed_reconciliation_with_options(
            Some(Arc::new(move |ev| {
                sink.lock().unwrap().push(ev);
            })),
            None,
        )
        .await
        .unwrap();
    assert_eq!(plan.summary.matched_tracks, 1);

    let sink2 = events.clone();
    let outcome = session
        .apply_seed_reconciliation_with_options(
            plan,
            Some(Arc::new(move |ev| {
                sink2.lock().unwrap().push(ev);
            })),
            None,
        )
        .await
        .unwrap();
    assert_eq!(outcome.summary.matched_tracks, 1);

    let recorded = events.lock().unwrap();
    assert!(recorded.iter().any(|e| {
        e.phase == SyncPhase::PlanningSeed && e.items_total == Some(2) && e.phase_completed
    }));
    assert!(recorded.iter().any(|e| {
        e.phase == SyncPhase::ApplyingSeed && e.items_total == Some(1) && e.phase_completed
    }));
}

struct SpyCredentialStore {
    inner: MemoryCredentialStore,
    load_token_calls: AtomicUsize,
}

impl SpyCredentialStore {
    fn new() -> Self {
        Self {
            inner: MemoryCredentialStore::new(),
            load_token_calls: AtomicUsize::new(0),
        }
    }
}

impl CredentialStore for SpyCredentialStore {
    fn save_token(&self, device_id: Uuid, token: &str) -> Result<(), CoreError> {
        self.inner.save_token(device_id, token)
    }

    fn load_token(&self, device_id: Uuid) -> Result<Option<String>, CoreError> {
        self.load_token_calls.fetch_add(1, Ordering::SeqCst);
        self.inner.load_token(device_id)
    }

    fn save_tls_identity(&self, device_id: Uuid, identity: &TlsIdentity) -> Result<(), CoreError> {
        self.inner.save_tls_identity(device_id, identity)
    }

    fn load_tls_identity(&self, device_id: Uuid) -> Result<Option<TlsIdentity>, CoreError> {
        self.inner.load_tls_identity(device_id)
    }
}

#[derive(Default)]
struct SpyRegistrationState {
    init_calls: Vec<(String, InitDeviceRequest)>,
    pair_calls: Vec<(String, PairDeviceRequest)>,
}

#[derive(Clone)]
struct SpyDeviceRegistration {
    state: Arc<Mutex<SpyRegistrationState>>,
    device_id: Uuid,
    bearer_token: String,
}

impl DeviceRegistration for SpyDeviceRegistration {
    fn init_device<'a>(
        &'a self,
        server_url: &'a str,
        req: &'a InitDeviceRequest,
    ) -> BoxFuture<'a, Result<InitDeviceResponse, CoreError>> {
        let server_url = server_url.to_string();
        let req = req.clone();
        Box::pin(async move {
            self.state
                .lock()
                .unwrap()
                .init_calls
                .push((server_url, req));
            Ok(InitDeviceResponse {
                device_id: self.device_id,
                bearer_token: self.bearer_token.clone(),
                catalog_seq: 0,
            })
        })
    }

    fn pair_device<'a>(
        &'a self,
        server_url: &'a str,
        req: &'a PairDeviceRequest,
    ) -> BoxFuture<'a, Result<InitDeviceResponse, CoreError>> {
        let server_url = server_url.to_string();
        let req = req.clone();
        Box::pin(async move {
            self.state
                .lock()
                .unwrap()
                .pair_calls
                .push((server_url, req));
            Ok(InitDeviceResponse {
                device_id: self.device_id,
                bearer_token: self.bearer_token.clone(),
                catalog_seq: 3,
            })
        })
    }
}

#[tokio::test]
async fn sync_session_init_with_and_pair_with_run_offline_against_memory_server() {
    let tmp = TempDir::new().unwrap();
    let server = Arc::new(MemoryCatalogServer::new());
    server.set_bootstrap_secret("top-secret");

    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let creds_a = Arc::new(SpyCredentialStore::new());
    let lib_a = tmp.path().join("lib-a");
    fs::create_dir_all(&lib_a).unwrap();

    let bad_err = SyncSession::init_with(
        store_a.clone(),
        creds_a.clone(),
        InitOptions {
            server_url: "https://catalog.example.test/",
            name: "Linux PC",
            platform: "linux",
            bootstrap_secret: "wrong-secret",
            library_root: &lib_a,
        },
        SessionAdapters {
            registration: Some(server.clone()),
            discovery: Arc::new(MemoryDeviceDiscovery::default()),
            ..SessionAdapters::default()
        },
    )
    .await
    .unwrap_err();
    assert!(
        matches!(bad_err, CoreError::ServerError { status: 401, .. }),
        "expected 401 on wrong bootstrap secret, got {bad_err:?}"
    );
    assert_eq!(store_a.get_device_id().unwrap(), None);

    let (session_a, resp_a) = SyncSession::init_with(
        store_a.clone(),
        creds_a.clone(),
        InitOptions {
            server_url: "https://catalog.example.test/",
            name: "Linux PC",
            platform: "linux",
            bootstrap_secret: "top-secret",
            library_root: &lib_a,
        },
        SessionAdapters {
            registration: Some(server.clone()),
            discovery: Arc::new(MemoryDeviceDiscovery::default()),
            ..SessionAdapters::default()
        },
    )
    .await
    .unwrap();

    assert_eq!(
        creds_a.load_token_calls.load(Ordering::SeqCst),
        0,
        "init_with must construct SyncSession directly without re-reading credentials"
    );
    assert_eq!(session_a.device_id(), resp_a.device_id);
    assert_eq!(session_a.server_url(), "https://catalog.example.test");
    assert_eq!(session_a.library_root(), lib_a);
    assert_eq!(store_a.get_device_id().unwrap(), Some(resp_a.device_id));
    assert_eq!(
        creds_a
            .inner
            .load_token(resp_a.device_id)
            .unwrap()
            .as_deref(),
        Some(resp_a.bearer_token.as_str())
    );
    assert!(
        creds_a
            .inner
            .load_tls_identity(resp_a.device_id)
            .unwrap()
            .is_some()
    );

    let pairing = session_a.mint_pairing_code(Some(120)).await.unwrap();

    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let creds_b = Arc::new(SpyCredentialStore::new());
    let lib_b = tmp.path().join("lib-b");
    fs::create_dir_all(&lib_b).unwrap();

    let (session_b, resp_b) = SyncSession::pair_with(
        store_b.clone(),
        creds_b.clone(),
        PairOptions {
            server_url: "https://catalog.example.test",
            code: &pairing.code,
            name: "Android Phone",
            platform: "android",
            library_root: &lib_b,
        },
        SessionAdapters {
            registration: Some(server.clone()),
            discovery: Arc::new(MemoryDeviceDiscovery::default()),
            ..SessionAdapters::default()
        },
    )
    .await
    .unwrap();

    assert_eq!(
        creds_b.load_token_calls.load(Ordering::SeqCst),
        0,
        "pair_with must construct SyncSession directly without re-reading credentials"
    );
    assert_ne!(resp_b.device_id, resp_a.device_id);
    assert_eq!(session_b.device_id(), resp_b.device_id);

    // Single-use pairing code cannot be redeemed a second time.
    let store_c = LocalStore::open(tmp.path().join("c.db")).unwrap();
    let creds_c = Arc::new(MemoryCredentialStore::new());
    let reuse_err = SyncSession::pair_with(
        store_c,
        creds_c,
        PairOptions {
            server_url: "https://catalog.example.test",
            code: &pairing.code,
            name: "Laptop",
            platform: "windows",
            library_root: tmp.path(),
        },
        SessionAdapters {
            registration: Some(server.clone()),
            ..SessionAdapters::default()
        },
    )
    .await
    .unwrap_err();
    assert!(
        matches!(reuse_err, CoreError::ServerError { status: 410, .. }),
        "expected 410 on reused pairing code, got {reuse_err:?}"
    );

    let devices = session_a.list_devices().await.unwrap();
    assert_eq!(devices.len(), 2);
    assert!(devices.iter().all(|d| d.tls_fingerprint.is_some()));

    session_a.create_playlist("Warmup").unwrap();
    session_a.sync().await.unwrap();
    session_b.sync().await.unwrap();
    let playlists_b = store_b.list_playlists().unwrap();
    assert!(playlists_b.iter().any(|p| p.name == "Warmup"));
}

#[tokio::test]
async fn sync_session_init_with_and_pair_with_honor_custom_registration_and_remote_adapters() {
    let tmp = TempDir::new().unwrap();
    let lib_a = tmp.path().join("lib-a");
    let lib_b = tmp.path().join("lib-b");
    fs::create_dir_all(&lib_a).unwrap();
    fs::create_dir_all(&lib_b).unwrap();

    let spy_reg_a = Arc::new(SpyDeviceRegistration {
        state: Arc::new(Mutex::new(SpyRegistrationState::default())),
        device_id: Uuid::new_v4(),
        bearer_token: "tok-init".to_string(),
    });
    let spy_remote_a = Arc::new(SpyCatalogRemote::default());
    let store_a = LocalStore::open(tmp.path().join("init.db")).unwrap();
    let creds_a = Arc::new(SpyCredentialStore::new());

    let (session_a, resp_a) = SyncSession::init_with(
        store_a,
        creds_a.clone(),
        InitOptions {
            server_url: "https://custom.example.test/",
            name: "Workstation",
            platform: "linux",
            bootstrap_secret: "boot",
            library_root: &lib_a,
        },
        SessionAdapters {
            remote: Some(spy_remote_a.clone()),
            registration: Some(spy_reg_a.clone()),
            ..SessionAdapters::default()
        },
    )
    .await
    .unwrap();

    assert_eq!(resp_a.device_id, spy_reg_a.device_id);
    assert_eq!(creds_a.load_token_calls.load(Ordering::SeqCst), 0);
    {
        let recorded = spy_reg_a.state.lock().unwrap();
        assert_eq!(recorded.init_calls.len(), 1);
        assert_eq!(recorded.init_calls[0].0, "https://custom.example.test");
        assert!(recorded.init_calls[0].1.tls_fingerprint.is_some());
    }
    session_a.list_devices().await.unwrap();
    assert_eq!(
        spy_remote_a.state.lock().unwrap().calls,
        vec!["list_devices"]
    );

    let spy_reg_b = Arc::new(SpyDeviceRegistration {
        state: Arc::new(Mutex::new(SpyRegistrationState::default())),
        device_id: Uuid::new_v4(),
        bearer_token: "tok-pair".to_string(),
    });
    let spy_remote_b = Arc::new(SpyCatalogRemote::default());
    let store_b = LocalStore::open(tmp.path().join("pair.db")).unwrap();
    let creds_b = Arc::new(SpyCredentialStore::new());

    let (session_b, resp_b) = SyncSession::pair_with(
        store_b,
        creds_b.clone(),
        PairOptions {
            server_url: "https://custom.example.test/",
            code: "ABCD-1234",
            name: "Phone",
            platform: "android",
            library_root: &lib_b,
        },
        SessionAdapters {
            remote: Some(spy_remote_b.clone()),
            registration: Some(spy_reg_b.clone()),
            ..SessionAdapters::default()
        },
    )
    .await
    .unwrap();

    assert_eq!(resp_b.device_id, spy_reg_b.device_id);
    assert_eq!(creds_b.load_token_calls.load(Ordering::SeqCst), 0);
    {
        let recorded = spy_reg_b.state.lock().unwrap();
        assert_eq!(recorded.pair_calls.len(), 1);
        assert_eq!(recorded.pair_calls[0].1.code, "ABCD-1234");
        assert!(recorded.pair_calls[0].1.tls_fingerprint.is_some());
    }
    session_b.list_devices().await.unwrap();
    assert_eq!(
        spy_remote_b.state.lock().unwrap().calls,
        vec!["list_devices"]
    );
}

#[test]
fn sync_session_create_playlist_routes_directory_creation_through_fs_ops() {
    let tmp = TempDir::new().unwrap();
    let fs_ops = Arc::new(RecordingFsOps::default());
    let remote = Arc::new(SpyCatalogRemote::default());
    let discovery = Arc::new(MemoryDeviceDiscovery::default());
    let (session, store, _creds, _device_id, lib_root) =
        open_test_session(&tmp, remote, fs_ops.clone(), discovery);

    let created = session.create_playlist("Late Night").unwrap();
    assert_eq!(created.name, "Late Night");
    assert_eq!(fs_ops.create_dir_all_calls.load(Ordering::SeqCst), 1);
    assert!(lib_root.join("Late Night").is_dir());
    assert_eq!(store.pending_outbox().unwrap().len(), 1);

    fs_ops.fail_create_dir_all.store(true, Ordering::SeqCst);
    let err = session.create_playlist("Blocked Folder").unwrap_err();
    assert!(matches!(
        err,
        CoreError::Io(ref io_err) if io_err.kind() == io::ErrorKind::PermissionDenied
    ));
    assert_eq!(fs_ops.create_dir_all_calls.load(Ordering::SeqCst), 2);
    assert!(!lib_root.join("Blocked Folder").exists());
    assert_eq!(store.pending_outbox().unwrap().len(), 1);
}

#[tokio::test]
async fn sync_interactive_pauses_before_mutating_and_apply_completes_sync() {
    use lomus_core::{SyncOutcome, SyncPhase, SyncProgressEvent};

    let tmp = TempDir::new().unwrap();
    let lib_root = tmp.path().join("lib");
    let file_a = lib_root.join("Incoming").join("Matched.flac");
    write_minimal_flac(&file_a, [0x66; 16]);
    let hash_a = inspect_audio_file(&file_a).unwrap().stream_hash;

    let now = Utc::now();
    let device_id = Uuid::new_v4();
    let playlist_id = Uuid::new_v4();
    let track_id = Uuid::new_v4();
    let state = SpyRemoteState {
        snapshot: Some(CatalogSnapshotResponse {
            current_seq: 5,
            playlists: vec![Playlist {
                playlist_id,
                name: "CatalogMix".to_string(),
                name_edited_at: now,
                name_edited_by: device_id,
                version: 1,
                deleted_at: None,
                deleted_by: None,
            }],
            tracks: vec![Track {
                track_id,
                codec: "flac".to_string(),
                stream_hash: hash_a,
                byte_size: 42,
                duration_ms: Some(1000),
                sample_rate_hz: Some(44100),
                channels: Some(2),
                bit_depth: Some(16),
                canonical_filename: "Matched.flac".to_string(),
                filename_edited_at: now,
                filename_edited_by: device_id,
                blob_state: "present".to_string(),
                date_added: now,
                version: 1,
                deleted_at: None,
                deleted_by: None,
            }],
            playlist_memberships: vec![PlaylistMembership {
                playlist_id,
                track_id,
                added_at: now,
                added_by: device_id,
                version: 1,
                deleted_at: None,
                deleted_by: None,
            }],
            track_tags: Vec::new(),
            cover_art_blobs: Vec::new(),
            sync_conflicts: Vec::new(),
            duplicate_ignores: Vec::new(),
            tombstoned_tracks: Vec::new(),
        }),
        deltas_queue: VecDeque::from([CatalogDeltasResponse {
            current_seq: 5,
            deltas: Vec::new(),
        }]),
        ..Default::default()
    };

    let spy = Arc::new(SpyCatalogRemote::with_state(state));
    let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
    let creds = Arc::new(MemoryCredentialStore::new());
    store
        .set_device_registration(device_id, "https://catalog.example.test", &lib_root)
        .unwrap();
    creds.save_token(device_id, "tok-interactive").unwrap();
    let session = SyncSession::open_with(
        store.clone(),
        creds,
        SessionAdapters {
            remote: Some(spy),
            discovery: Arc::new(MemoryDeviceDiscovery::new()),
            ..SessionAdapters::default()
        },
    )
    .unwrap();

    let plan = match session
        .sync_interactive(SyncRunOptions::default())
        .await
        .unwrap()
    {
        SyncOutcome::NeedsSeedReconcileConfirm(plan) => plan,
        SyncOutcome::Completed(_) => panic!("expected NeedsSeedReconcileConfirm"),
    };
    assert_eq!(plan.summary.matched_tracks, 1);

    // Pause must occur before any DB or disk mutation.
    assert_eq!(store.get_last_pulled_seq().unwrap(), 0);
    assert!(store.list_local_files().unwrap().is_empty());
    assert!(store.pending_outbox().unwrap().is_empty());
    assert!(file_a.exists());
    assert!(!lib_root.join("CatalogMix").join("Matched.flac").exists());

    let events = Arc::new(Mutex::new(Vec::<SyncProgressEvent>::new()));
    let sink = events.clone();
    let summary = session
        .apply_seed_reconciliation_and_sync(
            plan,
            SyncRunOptions {
                progress: Some(Arc::new(move |ev| {
                    sink.lock().unwrap().push(ev);
                })),
                ..SyncRunOptions::default()
            },
        )
        .await
        .unwrap();

    let outcome = summary
        .seed_reconcile
        .as_ref()
        .expect("seed_reconcile outcome");
    assert_eq!(outcome.summary.matched_tracks, 1);
    assert_eq!(summary.last_pulled_seq, 5);
    assert_eq!(store.get_last_pulled_seq().unwrap(), 5);
    assert!(lib_root.join("CatalogMix").join("Matched.flac").exists());

    let recorded = events.lock().unwrap();
    assert!(recorded.iter().any(|e| e.phase == SyncPhase::ApplyingSeed));
    assert!(recorded.iter().any(|e| e.phase == SyncPhase::CleaningUp));
}

#[tokio::test]
async fn sync_interactive_completes_directly_when_seed_reconcile_not_needed() {
    use lomus_core::SyncOutcome;

    let tmp = TempDir::new().unwrap();
    let fs_ops = Arc::new(RecordingFsOps::default());
    let remote = Arc::new(SpyCatalogRemote::default());
    let discovery = Arc::new(MemoryDeviceDiscovery::default());
    let (session, _store, _creds, _device_id, _lib_root) =
        open_test_session(&tmp, remote, fs_ops, discovery);

    let outcome = session
        .sync_interactive(SyncRunOptions::default())
        .await
        .unwrap();
    match outcome {
        SyncOutcome::Completed(summary) => {
            assert!(summary.seed_reconcile.is_none());
            assert_eq!(summary.last_pulled_seq, 0);
        }
        SyncOutcome::NeedsSeedReconcileConfirm(_) => {
            panic!("empty library should not require seed reconcile confirmation")
        }
    }
}
