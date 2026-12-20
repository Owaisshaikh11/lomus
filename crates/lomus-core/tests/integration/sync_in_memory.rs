use chrono::{Duration, Utc};
use lomus_core::{
    BlobAckItem, BlobDeliveryState, BlobKind, BlobsAckRequest, CatalogDeltasFetch,
    CatalogEntityType, CatalogMutationsRequest, CatalogRemote, ConflictKind, ConflictResolution,
    CoreError, CredentialStore, LocalStore, MemoryCatalogRemote, MemoryCatalogServer,
    MemoryCredentialStore, MemoryDeviceDiscovery, MutationItem, MutationOp, Playlist,
    PresignBlobRequest, PresignUploadStatus, PushMutationsOutcome, RemoteFault, RemoteMethod,
    ServeOptions, SessionAdapters, StageCompleteRequest, SyncMode, SyncOutcome, SyncRunOptions,
    SyncSession, inspect_audio_file,
};
use std::fs;
use std::path::Path;
use std::sync::Arc;
use tempfile::TempDir;
use uuid::Uuid;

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

struct TestDevice {
    _tmp: TempDir,
    device_id: Uuid,
    lib_root: std::path::PathBuf,
    store: LocalStore,
    remote: MemoryCatalogRemote,
    session: SyncSession,
}

impl TestDevice {
    fn open(
        server: &MemoryCatalogServer,
        name: &str,
        platform: &str,
        discovery: Arc<MemoryDeviceDiscovery>,
    ) -> Self {
        let tmp = TempDir::new().unwrap();
        let device_id = Uuid::new_v4();
        let lib_root = tmp.path().join("library");
        fs::create_dir_all(&lib_root).unwrap();

        server.register_device(device_id, name, platform);
        let remote = server.connect(device_id);

        let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
        store
            .set_device_registration(device_id, "https://memory.catalog.test", &lib_root)
            .unwrap();
        store.set_sync_mode(SyncMode::LocalOnly).unwrap();

        let creds = Arc::new(MemoryCredentialStore::new());
        creds.save_token(device_id, "mem-token").unwrap();

        let session = SyncSession::open_with(
            store.clone(),
            creds.clone(),
            SessionAdapters {
                remote: Some(Arc::new(remote.clone())),
                discovery,
                ..SessionAdapters::default()
            },
        )
        .unwrap();

        Self {
            _tmp: tmp,
            device_id,
            lib_root,
            store,
            remote,
            session,
        }
    }
}

#[tokio::test]
async fn two_device_bidirectional_sync_phases_1_to_4_without_postgres_or_tcp() {
    let server = MemoryCatalogServer::new();
    let discovery = Arc::new(MemoryDeviceDiscovery::new());
    let dev_a = TestDevice::open(&server, "Laptop A", "linux", discovery.clone());
    let dev_b = TestDevice::open(&server, "Desktop B", "linux", discovery);

    // Seed an identical FLAC on both devices (e.g. from local copy) plus a unique file on each.
    let shared_a = dev_a.lib_root.join("Shared").join("Common.flac");
    let shared_b = dev_b.lib_root.join("Shared").join("Common.flac");
    write_minimal_flac(&shared_a, [0x11; 16]);
    write_minimal_flac(&shared_b, [0x11; 16]);
    write_minimal_flac(&dev_a.lib_root.join("Alpha").join("OnlyA.flac"), [0x22; 16]);

    // Device A syncs first: pushes Alpha/OnlyA.flac and Shared/Common.flac.
    let sum_a1 = dev_a.session.sync().await.unwrap();
    assert_eq!(sum_a1.scan.scanned_files, 2);
    assert!(sum_a1.pushed_mutations >= 4);

    // Device B has a pre-seeded copy of Shared/Common.flac: first sync reconciles it
    // against the Catalog (Phase 0 seed reconcile), then adding Beta/OnlyB.flac and syncing
    // runs full Phases 1-4.
    let sum_b_seed = dev_b.session.sync().await.unwrap();
    assert!(sum_b_seed.seed_reconcile.is_some());

    write_minimal_flac(&dev_b.lib_root.join("Beta").join("OnlyB.flac"), [0x33; 16]);
    let sum_b1 = dev_b.session.sync().await.unwrap();
    assert!(sum_b1.pushed_mutations >= 3);

    // Device A syncs again: pulls Beta + OnlyB.
    let sum_a2 = dev_a.session.sync().await.unwrap();
    assert!(sum_a2.pulled_deltas >= 2);
    assert_eq!(sum_a2.last_pulled_seq, server.current_seq());

    // Device A edits embedded tags and canonical filename on Common.flac, then syncs.
    let common_id = dev_a
        .store
        .list_tracks()
        .unwrap()
        .into_iter()
        .find(|t| t.canonical_filename == "Common.flac")
        .unwrap()
        .track_id;
    dev_a
        .session
        .update_track_tags(
            common_id,
            &[
                ("title", Some("Shared Anthem")),
                ("artist", Some("Lomus Ensemble")),
                ("rating", Some("5")),
            ],
            None,
        )
        .unwrap();
    dev_a
        .session
        .update_canonical_filename(common_id, "Common Renamed.flac")
        .unwrap();
    assert!(
        dev_a
            .lib_root
            .join("Shared")
            .join("Common Renamed.flac")
            .is_file()
    );

    let sum_a3 = dev_a.session.sync().await.unwrap();
    assert!(sum_a3.pushed_mutations >= 4);

    // Device B pulls A's rename + tag edits and materializes them onto Device B's disk copy.
    let sum_b2 = dev_b.session.sync().await.unwrap();
    assert!(sum_b2.pulled_deltas >= 4);
    assert_eq!(sum_b2.tracks_synced, 1);
    assert!(sum_b2.tag_edits_synced >= 3);
    assert_eq!(sum_b2.last_pulled_seq, server.current_seq());

    let noop = dev_b.session.sync().await.unwrap();
    assert_eq!(noop.tracks_synced, 0);
    assert_eq!(noop.playlists_synced, 0);
    assert_eq!(noop.tag_edits_synced, 0);
    assert_eq!(noop.memberships_synced, 0);

    let renamed_b = dev_b.lib_root.join("Shared").join("Common Renamed.flac");
    assert!(renamed_b.is_file());
    assert!(!shared_b.exists());
    let inspected_b = inspect_audio_file(&renamed_b).unwrap();
    assert_eq!(inspected_b.tags.title.as_deref(), Some("Shared Anthem"));
    assert_eq!(inspected_b.tags.artist.as_deref(), Some("Lomus Ensemble"));

    // Verify both stores hold identical active Playlists, Tracks, and rating tag.
    let a_tracks: Vec<_> = dev_a
        .store
        .list_tracks()
        .unwrap()
        .into_iter()
        .map(|t| (t.track_id, t.canonical_filename))
        .collect();
    let b_tracks: Vec<_> = dev_b
        .store
        .list_tracks()
        .unwrap()
        .into_iter()
        .map(|t| (t.track_id, t.canonical_filename))
        .collect();
    assert_eq!(a_tracks, b_tracks);
    let b_tags = dev_b.store.list_track_tags(common_id).unwrap();
    assert!(
        b_tags
            .iter()
            .any(|t| t.field_name == "rating" && t.field_value.as_deref() == Some("5"))
    );

    // Device A deletes Common Renamed.flac locally and syncs -> Device B moves its copy to .lomus/trash/.
    fs::remove_file(dev_a.lib_root.join("Shared").join("Common Renamed.flac")).unwrap();
    dev_a.session.sync().await.unwrap();
    dev_b.session.sync().await.unwrap();
    assert!(!renamed_b.exists());
    assert!(
        dev_b
            .store
            .get_local_trash_for_track(common_id)
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn changelog_pruned_410_triggers_snapshot_fallback_and_cursor_confirmation() {
    let server = MemoryCatalogServer::new();
    let discovery = Arc::new(MemoryDeviceDiscovery::new());
    let dev_a = TestDevice::open(&server, "A", "linux", discovery.clone());
    let dev_b = TestDevice::open(&server, "B", "linux", discovery);

    write_minimal_flac(&dev_a.lib_root.join("Crate").join("First.flac"), [0xaa; 16]);
    write_minimal_flac(
        &dev_a.lib_root.join("Crate").join("Second.flac"),
        [0xbb; 16],
    );
    dev_a.session.sync().await.unwrap();

    let seq_before_prune = server.current_seq();
    assert!(seq_before_prune >= 4);

    // Prune changelog past seq 0 so Device B (at since_seq=0) gets 410 Gone -> snapshot fallback.
    server.prune_changelog_before(seq_before_prune);
    assert_eq!(
        dev_b.remote.pull_catalog_deltas(0).await.unwrap(),
        CatalogDeltasFetch::HistoryPruned
    );

    // Add one more track after the prune floor so snapshot + post-snapshot deltas are both verified.
    write_minimal_flac(&dev_a.lib_root.join("Crate").join("Third.flac"), [0xcc; 16]);
    dev_a.session.sync().await.unwrap();

    let sum_b = dev_b.session.sync().await.unwrap();
    assert_eq!(sum_b.last_pulled_seq, server.current_seq());
    let tracks_b = dev_b.store.list_tracks().unwrap();
    assert_eq!(tracks_b.len(), 3);
    let devices_info = dev_b.session.list_devices().await.unwrap();
    let info_b = devices_info
        .into_iter()
        .find(|d| d.device_id == dev_b.device_id)
        .unwrap();
    assert_eq!(info_b.last_pulled_seq, server.current_seq());

    // Also verify deterministic one-shot ChangelogPrunedOnce fault on an already-synced Device.
    write_minimal_flac(
        &dev_a.lib_root.join("Crate").join("Fourth.flac"),
        [0xdd; 16],
    );
    dev_a.session.sync().await.unwrap();

    dev_b.remote.inject_fault(RemoteFault::ChangelogPrunedOnce);
    let sum_b2 = dev_b.session.sync().await.unwrap();
    assert_eq!(sum_b2.last_pulled_seq, server.current_seq());
    assert_eq!(dev_b.store.list_tracks().unwrap().len(), 4);
}

#[tokio::test]
async fn case_collision_409_triggers_auto_disambiguation_retry_loop() {
    let server = MemoryCatalogServer::new();
    let discovery = Arc::new(MemoryDeviceDiscovery::new());
    let dev_a = TestDevice::open(&server, "A", "linux", discovery.clone());
    let dev_b = TestDevice::open(&server, "B", "linux", discovery);

    // Both devices scan offline with colliding case-insensitive Playlist ("Mix" vs "mix")
    // and Track ("Hit.flac" vs "hit.flac") names for distinct audio streams.
    write_minimal_flac(&dev_a.lib_root.join("Mix").join("Hit.flac"), [0x01; 16]);
    write_minimal_flac(&dev_b.lib_root.join("mix").join("hit.flac"), [0x02; 16]);
    dev_a.session.scan_library().unwrap();
    dev_b.session.scan_library().unwrap();

    // Device A pushes first and claims "Mix" and "Hit.flac".
    dev_a.session.sync().await.unwrap();

    // Device B syncs: server returns 409 case_collision on batch push -> sync/push.rs pulls A's
    // deltas, auto-disambiguates B's colliding playlist/track with " (2)", and retries push.
    let sum_b = dev_b.session.sync().await.unwrap();
    assert!(sum_b.pushed_mutations >= 3);
    assert_eq!(sum_b.last_pulled_seq, server.current_seq());

    let snap = server.snapshot();
    let playlist_names: Vec<&str> = snap.playlists.iter().map(|p| p.name.as_str()).collect();
    assert!(playlist_names.contains(&"Mix"));
    assert!(playlist_names.contains(&"mix (2)"));

    let filenames: Vec<&str> = snap
        .tracks
        .iter()
        .map(|t| t.canonical_filename.as_str())
        .collect();
    assert!(filenames.contains(&"Hit.flac"));
    assert!(filenames.contains(&"hit (2).flac"));

    // Also verify injected CaseCollision fault triggers retry cleanly on an unrelated push.
    write_minimal_flac(
        &dev_b.lib_root.join("mix (2)").join("FaultTest.flac"),
        [0x03; 16],
    );
    dev_b.remote.inject_fault(RemoteFault::CaseCollision);
    let sum_b_fault = dev_b.session.sync().await.unwrap();
    assert!(sum_b_fault.pushed_mutations >= 2);
}

#[tokio::test]
async fn resolve_conflict_409_and_lww_revert_round_trip() {
    let server = MemoryCatalogServer::new();
    let discovery = Arc::new(MemoryDeviceDiscovery::new());
    let dev_a = TestDevice::open(&server, "A", "linux", discovery.clone());
    let dev_b = TestDevice::open(&server, "B", "linux", discovery);

    let path_a = dev_a.lib_root.join("Jazz").join("Blue.flac");
    let path_b = dev_b.lib_root.join("Jazz").join("Blue.flac");
    write_minimal_flac(&path_a, [0x55; 16]);
    write_minimal_flac(&path_b, [0x55; 16]);

    dev_a.session.sync().await.unwrap();
    dev_b.session.sync().await.unwrap();

    let track_id = dev_a.store.list_tracks().unwrap()[0].track_id;

    // Concurrent edits to the same Track's title on both devices -> LWW conflict on server.
    dev_a
        .session
        .update_track_tags(track_id, &[("title", Some("Title From A"))], None)
        .unwrap();
    dev_b
        .session
        .update_track_tags(track_id, &[("title", Some("Title From B"))], None)
        .unwrap();

    dev_a.session.sync().await.unwrap();
    dev_b.session.sync().await.unwrap();
    dev_a.session.sync().await.unwrap();

    let conflicts = dev_a.store.list_sync_conflicts(false).unwrap();
    assert_eq!(conflicts.len(), 1);
    let conflict = &conflicts[0];
    assert_eq!(conflict.conflict_kind, ConflictKind::LwwCollision);
    assert_eq!(conflict.field_name, "title");

    // Resolve with AcceptWinner first.
    let resolved = dev_a
        .session
        .resolve_conflict(conflict.conflict_id, ConflictResolution::AcceptWinner)
        .await
        .unwrap();
    assert_eq!(
        resolved.conflict.resolution,
        Some(ConflictResolution::AcceptWinner)
    );
    assert!(resolved.applied_mutation.is_none());

    // Re-resolving with a different action returns CoreError::Conflict (409 conflict_already_resolved).
    let err = dev_a
        .session
        .resolve_conflict(
            conflict.conflict_id,
            ConflictResolution::RevertToOverwritten,
        )
        .await
        .unwrap_err();
    assert!(
        matches!(&err, CoreError::Conflict(msg) if msg.contains("conflict_already_resolved")),
        "expected CoreError::Conflict(conflict_already_resolved), got {err:?}"
    );

    // Verify deterministic Conflict409 fault injection also surfaces CoreError::Conflict.
    dev_a
        .remote
        .inject_fault(RemoteFault::Conflict409("conflict_already_resolved"));
    let fault_err = dev_a
        .session
        .resolve_conflict(Uuid::new_v4(), ConflictResolution::AcceptWinner)
        .await
        .unwrap_err();
    assert!(
        matches!(&fault_err, CoreError::Conflict(msg) if msg.contains("conflict_already_resolved")),
        "expected injected CoreError::Conflict, got {fault_err:?}"
    );

    // Create a second conflict and resolve via RevertToOverwritten -> propagates losing value to B.
    let current_title = inspect_audio_file(&path_a).unwrap().tags.title.unwrap();
    let next_a = format!("{current_title} v2A");
    let next_b = format!("{current_title} v2B");
    dev_a
        .session
        .update_track_tags(track_id, &[("title", Some(&next_a))], None)
        .unwrap();
    dev_b
        .session
        .update_track_tags(track_id, &[("title", Some(&next_b))], None)
        .unwrap();

    dev_a.session.sync().await.unwrap();
    dev_b.session.sync().await.unwrap();
    dev_a.session.sync().await.unwrap();

    let unresolved = dev_a.store.list_sync_conflicts(false).unwrap();
    assert_eq!(unresolved.len(), 1);
    let expected_losing = unresolved[0].losing_value.clone().unwrap();

    let reverted = dev_a
        .session
        .resolve_conflict(
            unresolved[0].conflict_id,
            ConflictResolution::RevertToOverwritten,
        )
        .await
        .unwrap();
    assert!(reverted.applied_mutation.is_some());

    dev_b.session.sync().await.unwrap();
    let title_on_a = inspect_audio_file(&path_a).unwrap().tags.title;
    let title_on_b = inspect_audio_file(&path_b).unwrap().tags.title;
    assert_eq!(title_on_a.as_deref(), Some(expected_losing.as_str()));
    assert_eq!(title_on_b.as_deref(), Some(expected_losing.as_str()));
}

#[tokio::test]
async fn seed_reconciliation_confirm_hook_accept_and_decline() {
    let server = MemoryCatalogServer::new();
    let discovery = Arc::new(MemoryDeviceDiscovery::new());
    let dev_a = TestDevice::open(&server, "SeedSource", "linux", discovery.clone());

    let src_file = dev_a.lib_root.join("Favorites").join("Anthem.flac");
    write_minimal_flac(&src_file, [0x77; 16]);
    dev_a.session.sync().await.unwrap();

    // Device B has a USB bulk-copied file under a non-canonical path and an empty SQLite store.
    let dev_b = TestDevice::open(&server, "SeedTarget", "linux", discovery.clone());
    let seed_file = dev_b.lib_root.join("USB_Dump").join("01_wrong_name.flac");
    write_minimal_flac(&seed_file, [0x77; 16]);

    // 1. Declining interactive Seed Reconciliation leaves disk and cursor untouched.
    let outcome = dev_b
        .session
        .sync_interactive(SyncRunOptions::default())
        .await
        .unwrap();
    let plan = match outcome {
        SyncOutcome::NeedsSeedReconcileConfirm(plan) => plan,
        SyncOutcome::Completed(_) => panic!("expected interactive seed reconciliation prompt"),
    };
    assert_eq!(plan.summary.matched_tracks, 1);
    drop(plan);
    assert!(seed_file.is_file());
    assert_eq!(dev_b.store.get_last_pulled_seq().unwrap(), 0);

    // 2. Confirming and applying via apply_seed_reconciliation_and_sync aligns the file, advances seq, and acks delivery.
    let plan = match dev_b
        .session
        .sync_interactive(SyncRunOptions::default())
        .await
        .unwrap()
    {
        SyncOutcome::NeedsSeedReconcileConfirm(plan) => plan,
        SyncOutcome::Completed(_) => panic!("expected interactive seed reconciliation prompt"),
    };
    assert_eq!(plan.summary.matched_tracks, 1);
    let summary = dev_b
        .session
        .apply_seed_reconciliation_and_sync(plan, SyncRunOptions::default())
        .await
        .unwrap();
    let reconcile = summary.seed_reconcile.expect("seed reconciliation outcome");
    assert_eq!(reconcile.summary.matched_tracks, 1);
    assert_eq!(reconcile.acked_blobs, 1);
    assert!(
        dev_b
            .lib_root
            .join("Favorites")
            .join("Anthem.flac")
            .is_file()
    );
    assert!(!seed_file.exists());

    let fleet = dev_b.session.list_devices_with_seq().await.unwrap();
    assert!(fleet.current_seq.is_some_and(|seq| seq > 0));
    let info_b = fleet
        .devices
        .into_iter()
        .find(|d| d.device_id == dev_b.device_id)
        .unwrap();
    assert_eq!(info_b.pending_blob_deliveries, 0);
    assert_eq!(info_b.pending_blob_bytes, 0);
}

#[tokio::test]
async fn serve_session_registers_and_clears_endpoint_via_memory_catalog_remote() {
    let server = MemoryCatalogServer::new();
    let discovery = Arc::new(MemoryDeviceDiscovery::new());
    let dev = TestDevice::open(&server, "ServeDevice", "linux", discovery);

    let serve = dev
        .session
        .start_serve_session(ServeOptions {
            bind_addr: "127.0.0.1:0".parse().unwrap(),
            advertise_addr: Some("100.64.10.20:41820".parse().unwrap()),
            enable_mdns: true,
            register_tailscale_fallback: false,
        })
        .await
        .unwrap();

    let active_devices = dev.session.list_devices().await.unwrap();
    assert_eq!(active_devices.len(), 1);
    assert_eq!(
        active_devices[0].tls_fingerprint.as_deref(),
        Some(serve.fingerprint.as_str())
    );
    assert_eq!(
        active_devices[0].p2p_addr.as_deref(),
        Some("100.64.10.20:41820")
    );

    serve.shutdown().await;

    let after_shutdown = dev.session.list_devices().await.unwrap();
    assert_eq!(after_shutdown.len(), 1);
    assert_eq!(after_shutdown[0].p2p_addr, None);
    assert!(after_shutdown[0].tls_fingerprint.is_some());
}

#[tokio::test]
async fn hygiene_devices_idempotency_and_rate_limit_faults() {
    let server = MemoryCatalogServer::new();
    let discovery = Arc::new(MemoryDeviceDiscovery::new());
    let dev_a = TestDevice::open(&server, "A", "linux", discovery.clone());
    let dev_b = TestDevice::open(&server, "B", "mac", discovery);

    // RateLimited429 fault surfaces as CoreError::ServerError { status: 429, .. }.
    dev_a.remote.inject_fault(RemoteFault::RateLimited429);
    let rate_err = dev_a.session.list_devices().await.unwrap_err();
    assert!(matches!(
        rate_err,
        CoreError::ServerError { status: 429, .. }
    ));

    // Targeted OnMethod fault skips earlier calls until target method runs.
    dev_a.remote.inject_fault(RemoteFault::OnMethod {
        method: RemoteMethod::CreatePairingCode,
        fault: Box::new(RemoteFault::RateLimited429),
    });
    let _devices = dev_a.session.list_devices().await.unwrap();
    let pairing_fault = dev_a
        .session
        .mint_pairing_code(Some(120))
        .await
        .unwrap_err();
    assert!(matches!(
        pairing_fault,
        CoreError::ServerError { status: 429, .. }
    ));

    // Seed two tracks across playlists and exercise ignore, remove_ignore, consolidate, restore.
    let path_kept = dev_a.lib_root.join("SetA").join("Keep.flac");
    let path_drop = dev_a.lib_root.join("SetB").join("Drop.flac");
    write_minimal_flac(&path_kept, [0x91; 16]);
    write_minimal_flac(&path_drop, [0x92; 16]);
    dev_a.session.sync().await.unwrap();

    let tracks = dev_a.store.list_tracks().unwrap();
    let kept_id = tracks
        .iter()
        .find(|t| t.canonical_filename == "Keep.flac")
        .unwrap()
        .track_id;
    let drop_id = tracks
        .iter()
        .find(|t| t.canonical_filename == "Drop.flac")
        .unwrap()
        .track_id;
    dev_a
        .session
        .update_track_tags(
            drop_id,
            &[("title", Some("Donor Title")), ("rating", Some("4"))],
            None,
        )
        .unwrap();
    dev_a.session.sync().await.unwrap();

    let ignored = dev_a
        .session
        .ignore_duplicate_pair(kept_id, drop_id)
        .await
        .unwrap();
    assert_eq!(ignored.ignore.track_a_id, kept_id.min(drop_id));
    let removed = dev_a
        .session
        .remove_duplicate_ignore(kept_id, drop_id)
        .await
        .unwrap();
    assert!(removed.removed);

    let cons = dev_a
        .session
        .consolidate_duplicates(kept_id, &[drop_id])
        .await
        .unwrap();
    assert_eq!(cons.tombstoned_track_ids, vec![drop_id]);
    assert_eq!(cons.merged_playlist_ids.len(), 1);
    assert!(cons.backfilled_fields.contains(&"title".to_string()));
    assert!(cons.backfilled_fields.contains(&"rating".to_string()));
    assert!(!path_drop.exists());
    assert!(dev_a.lib_root.join("SetB").join("Keep.flac").is_file());

    let restored = dev_a.session.restore_trashed_track(drop_id).await.unwrap();
    assert_eq!(restored.track_id, drop_id);
    assert!(path_drop.is_file());

    // Pairing code + TLS rotation + device revocation.
    let pairing = dev_a.session.mint_pairing_code(Some(120)).await.unwrap();
    assert!(!pairing.code.is_empty());
    assert_eq!(pairing.ttl_secs, 120);

    let rotated = dev_a.session.rotate_tls_identity().await.unwrap();
    assert!(rotated.tls_fingerprint.is_some());

    // Replay same idempotency_key -> identical response without advancing catalog_seq.
    let pid = Uuid::new_v4();
    let now = Utc::now() - Duration::seconds(1);
    let pl = Playlist {
        playlist_id: pid,
        name: "Idempotent".to_string(),
        name_edited_at: now,
        name_edited_by: dev_a.device_id,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let req = CatalogMutationsRequest {
        idempotency_key: Uuid::new_v4(),
        mutations: vec![MutationItem {
            entity_type: CatalogEntityType::Playlist,
            entity_id: pid.to_string(),
            op: MutationOp::Upsert,
            base_version: 0,
            payload: serde_json::to_value(&pl).unwrap(),
        }],
    };
    let PushMutationsOutcome::Applied(r1) =
        dev_a.remote.push_catalog_mutations(&req).await.unwrap()
    else {
        panic!("expected applied");
    };
    let seq_after_first = server.current_seq();
    let PushMutationsOutcome::Applied(r2) =
        dev_a.remote.push_catalog_mutations(&req).await.unwrap()
    else {
        panic!("expected cached applied");
    };
    assert_eq!(r1, r2);
    assert_eq!(server.current_seq(), seq_after_first);

    // Same idempotency_key from another device -> 409 idempotency_key_conflict.
    let replay_other = dev_b.remote.push_catalog_mutations(&req).await.unwrap_err();
    assert!(
        matches!(&replay_other, CoreError::Conflict(msg) if msg.contains("idempotency_key_conflict")),
        "expected idempotency_key_conflict, got {replay_other:?}"
    );

    // Revoke Device B -> B gets 401 on subsequent calls.
    let rev = dev_a.session.revoke_device(dev_b.device_id).await.unwrap();
    assert_eq!(rev.device_id, dev_b.device_id);
    let b_err = dev_b.session.list_devices().await.unwrap_err();
    assert!(matches!(b_err, CoreError::ServerError { status: 401, .. }));
}

#[tokio::test]
async fn phase3_outbox_reconciliation_merges_offline_scanned_track() {
    let server = MemoryCatalogServer::new();
    let discovery = Arc::new(MemoryDeviceDiscovery::new());
    let dev_a = TestDevice::open(&server, "A", "linux", discovery.clone());
    let dev_b = TestDevice::open(&server, "B", "linux", discovery);

    // Same FLAC stream in two distinct playlists, scanned offline on B before syncing.
    write_minimal_flac(
        &dev_a.lib_root.join("Alpha").join("Common.flac"),
        [0x66; 16],
    );
    write_minimal_flac(
        &dev_b.lib_root.join("Beta").join("CommonB.flac"),
        [0x66; 16],
    );
    dev_b.session.scan_library().unwrap();

    dev_a.session.sync().await.unwrap();
    dev_b.session.sync().await.unwrap();
    dev_a.session.sync().await.unwrap();

    // Only one Track exists in the Catalog, placed in both Alpha and Beta playlists.
    let snap = server.snapshot();
    assert_eq!(snap.tracks.len(), 1);
    assert_eq!(snap.playlists.len(), 2);
    assert_eq!(snap.playlist_memberships.len(), 2);
    // Device B's local filename aligned to Catalog's canonical filename "Common.flac".
    assert!(dev_b.lib_root.join("Beta").join("Common.flac").is_file());
    assert!(!dev_b.lib_root.join("Beta").join("CommonB.flac").exists());
}

#[tokio::test]
async fn r2_staging_pending_download_ack_and_revoke_cleanup() {
    let server = MemoryCatalogServer::new();
    server.set_r2_enabled(true);
    let discovery = Arc::new(MemoryDeviceDiscovery::new());
    let dev_a = TestDevice::open(&server, "A", "linux", discovery.clone());
    let dev_b = TestDevice::open(&server, "B", "linux", discovery.clone());
    let dev_c = TestDevice::open(&server, "C", "linux", discovery);

    write_minimal_flac(&dev_a.lib_root.join("Crate").join("Stage.flac"), [0x88; 16]);
    // Keep dev_a in LocalOnly so Phase 5 does not attempt an HTTP PUT against memory://r2/...
    dev_a.session.sync().await.unwrap();

    let track_id = server.snapshot().tracks[0].track_id;
    let blob_id = track_id.to_string();

    // Dev A sees upload needed; Dev B and C see pending with A as holder.
    let pending_a = dev_a.remote.fetch_pending_blobs().await.unwrap();
    assert!(pending_a.r2_enabled);
    assert_eq!(pending_a.uploads_needed.len(), 1);
    assert_eq!(pending_a.uploads_needed[0].blob_id, blob_id);

    let pending_b = dev_b.remote.fetch_pending_blobs().await.unwrap();
    assert_eq!(pending_b.pending.len(), 1);
    assert_eq!(
        pending_b.pending[0].holder_device_ids,
        vec![dev_a.device_id]
    );
    assert!(!pending_b.pending[0].staged_in_r2);

    // Dev A presigns upload and completes staging -> Track blob_state transitions to "staged".
    let presign_up = dev_a
        .remote
        .presign_blob_upload(&PresignBlobRequest {
            blob_kind: BlobKind::Track,
            blob_id: blob_id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(presign_up.status, PresignUploadStatus::UploadRequired);
    let r2_key = presign_up.r2_key.unwrap();
    assert_eq!(r2_key, format!("tracks/{blob_id}"));

    let staged = dev_a
        .remote
        .complete_blob_stage(&StageCompleteRequest {
            blob_kind: BlobKind::Track,
            blob_id: blob_id.clone(),
            r2_key: r2_key.clone(),
        })
        .await
        .unwrap();
    assert!(staged.staged);
    assert_eq!(server.snapshot().tracks[0].blob_state, "staged");

    // Dev B presigns download and acks Delivered.
    let dl = dev_b
        .remote
        .presign_blob_download(&PresignBlobRequest {
            blob_kind: BlobKind::Track,
            blob_id: blob_id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(dl.r2_key, r2_key);

    dev_b
        .remote
        .ack_blobs(&BlobsAckRequest {
            acks: vec![BlobAckItem {
                blob_kind: BlobKind::Track,
                blob_id: blob_id.clone(),
                state: BlobDeliveryState::Delivered,
            }],
        })
        .await
        .unwrap();
    // Dev C is still pending -> staged object remains.
    assert_eq!(server.snapshot().tracks[0].blob_state, "staged");

    // Revoking the last pending device (Dev C) cleans up its delivery + unneeded staged R2 object.
    let rev_c = dev_a.session.revoke_device(dev_c.device_id).await.unwrap();
    assert_eq!(rev_c.cleaned_blob_deliveries, 1);
    assert_eq!(rev_c.cleaned_r2_objects, 1);
}

#[tokio::test]
async fn stress_three_device_concurrent_sync_and_fault_recovery() {
    let server = MemoryCatalogServer::new();
    let discovery = Arc::new(MemoryDeviceDiscovery::new());
    let dev_a = TestDevice::open(&server, "A", "linux", discovery.clone());
    let dev_b = TestDevice::open(&server, "B", "linux", discovery.clone());
    let dev_c = TestDevice::open(&server, "C", "linux", discovery);

    for i in 0..4u8 {
        write_minimal_flac(
            &dev_a.lib_root.join("MixA").join(format!("TrackA{i}.flac")),
            [0x10 + i; 16],
        );
        write_minimal_flac(
            &dev_b.lib_root.join("MixB").join(format!("TrackB{i}.flac")),
            [0x30 + i; 16],
        );
        write_minimal_flac(
            &dev_c.lib_root.join("MixC").join(format!("TrackC{i}.flac")),
            [0x50 + i; 16],
        );
    }

    // Inject transient faults on A (push 503) and B (pull 429) before initial sync.
    dev_a.remote.inject_fault(RemoteFault::OnMethod {
        method: RemoteMethod::PushCatalogMutations,
        fault: Box::new(RemoteFault::ServerError {
            status: 503,
            body: "upstream unavailable",
        }),
    });
    dev_b.remote.inject_fault(RemoteFault::OnMethod {
        method: RemoteMethod::PullCatalogDeltas,
        fault: Box::new(RemoteFault::RateLimited429),
    });

    let err_a = dev_a.session.sync().await.unwrap_err();
    assert!(matches!(err_a, CoreError::ServerError { status: 503, .. }));
    let err_b = dev_b.session.sync().await.unwrap_err();
    assert!(matches!(err_b, CoreError::ServerError { status: 429, .. }));

    // Concurrent sync across all three devices, followed by a convergence pass.
    let (ra, rb, rc) = tokio::join!(
        dev_a.session.sync(),
        dev_b.session.sync(),
        dev_c.session.sync()
    );
    ra.unwrap();
    rb.unwrap();
    rc.unwrap();

    let (ra2, rb2, rc2) = tokio::join!(
        dev_a.session.sync(),
        dev_b.session.sync(),
        dev_c.session.sync()
    );
    ra2.unwrap();
    rb2.unwrap();
    rc2.unwrap();

    let snap = server.snapshot();
    assert_eq!(snap.tracks.len(), 12);
    assert_eq!(snap.playlists.len(), 3);
    assert_eq!(snap.playlist_memberships.len(), 12);

    for dev in [&dev_a, &dev_b, &dev_c] {
        assert_eq!(dev.store.list_tracks().unwrap().len(), 12);
        assert_eq!(dev.store.list_playlists().unwrap().len(), 3);
        assert!(dev.store.pending_outbox().unwrap().is_empty());
    }
}

#[tokio::test]
async fn stress_batch_25_tracks_deletes_and_changelog_pruning_410_recovery() {
    let server = MemoryCatalogServer::new();
    let discovery = Arc::new(MemoryDeviceDiscovery::new());
    let dev_a = TestDevice::open(&server, "A", "linux", discovery.clone());
    let dev_b = TestDevice::open(&server, "B", "linux", discovery.clone());
    let dev_c = TestDevice::open(&server, "C", "linux", discovery);

    for p in 0..5u8 {
        for t in 0..5u8 {
            let md5_byte = p * 10 + t + 1;
            write_minimal_flac(
                &dev_a
                    .lib_root
                    .join(format!("Shelf{p}"))
                    .join(format!("Song_{p}_{t}.flac")),
                [md5_byte; 16],
            );
        }
    }

    dev_a.session.sync().await.unwrap();
    dev_b.session.sync().await.unwrap();
    assert_eq!(dev_b.store.list_tracks().unwrap().len(), 25);
    assert_eq!(dev_b.store.list_playlists().unwrap().len(), 5);

    // Delete 10 tracks (Shelf0 and Shelf1) on Device A and sync.
    fs::remove_dir_all(dev_a.lib_root.join("Shelf0")).unwrap();
    fs::remove_dir_all(dev_a.lib_root.join("Shelf1")).unwrap();
    dev_a.session.sync().await.unwrap();
    assert_eq!(server.snapshot().tracks.len(), 15);
    assert_eq!(server.snapshot().playlist_memberships.len(), 15);
    assert_eq!(server.snapshot().playlists.len(), 5);

    // Prune changelog past Device B's cursor so Device B hits 410 Gone and falls back to snapshot.
    let prune_seq = server.current_seq();
    server.prune_changelog_before(prune_seq);
    assert_eq!(server.pruned_through_seq(), prune_seq);

    dev_b.session.sync().await.unwrap();
    let b_tracks = dev_b.store.list_tracks().unwrap();
    assert_eq!(
        b_tracks.iter().filter(|t| t.deleted_at.is_none()).count(),
        15
    );
    assert_eq!(
        b_tracks.iter().filter(|t| t.deleted_at.is_some()).count(),
        10
    );
    assert_eq!(dev_b.store.list_playlists().unwrap().len(), 5);
    assert_eq!(dev_b.store.get_last_pulled_seq().unwrap(), prune_seq);

    // Device C starts at cursor 0 with a pre-existing USB-seeded file and auto-reconciles.
    write_minimal_flac(
        &dev_c.lib_root.join("USB_Seed").join("Song_2_0.flac"),
        [2 * 10 + 1; 16],
    );
    let plan_c = match dev_c
        .session
        .sync_interactive(SyncRunOptions::default())
        .await
        .unwrap()
    {
        SyncOutcome::NeedsSeedReconcileConfirm(plan) => plan,
        SyncOutcome::Completed(_) => panic!("expected seed reconciliation prompt for dev_c"),
    };
    let summary_c = dev_c
        .session
        .apply_seed_reconciliation_and_sync(plan_c, SyncRunOptions::default())
        .await
        .unwrap();
    assert!(summary_c.seed_reconcile.is_some());
    assert!(
        dev_c
            .lib_root
            .join("Shelf2")
            .join("Song_2_0.flac")
            .is_file()
    );
    assert_eq!(
        dev_c
            .store
            .list_tracks()
            .unwrap()
            .iter()
            .filter(|t| t.deleted_at.is_none())
            .count(),
        15
    );
    assert_eq!(dev_c.store.list_playlists().unwrap().len(), 5);
}

#[tokio::test]
async fn stress_interrupted_outbox_idempotency_and_sequential_tag_edits() {
    let server = MemoryCatalogServer::new();
    let discovery = Arc::new(MemoryDeviceDiscovery::new());
    let dev_a = TestDevice::open(&server, "A", "linux", discovery.clone());
    let dev_b = TestDevice::open(&server, "B", "linux", discovery);

    for i in 0..10u8 {
        write_minimal_flac(
            &dev_a.lib_root.join("Vault").join(format!("Cut{i}.flac")),
            [0x90 + i; 16],
        );
    }

    dev_a.session.sync().await.unwrap();
    dev_b.session.sync().await.unwrap();
    let tracks = dev_a.store.list_tracks().unwrap();
    assert_eq!(tracks.len(), 10);

    // Update Catalog-only fields (rating, notes) on all 10 tracks and rename one track.
    for (idx, track) in tracks.iter().enumerate() {
        let rating = ((idx % 5) + 1).to_string();
        let note = format!("batch-note-{idx}");
        dev_a
            .session
            .update_track_tags(
                track.track_id,
                &[("rating", Some(&rating)), ("notes", Some(&note))],
                None,
            )
            .unwrap();
    }
    let renamed = dev_a
        .session
        .update_canonical_filename(tracks[0].track_id, "Cut0_Master.flac")
        .unwrap();
    assert_eq!(renamed, "Cut0_Master.flac");

    // Inject two consecutive transient push faults before succeeding.
    dev_a.remote.inject_fault(RemoteFault::OnMethod {
        method: RemoteMethod::PushCatalogMutations,
        fault: Box::new(RemoteFault::RateLimited429),
    });
    dev_a.remote.inject_fault(RemoteFault::OnMethod {
        method: RemoteMethod::PushCatalogMutations,
        fault: Box::new(RemoteFault::ServerError {
            status: 500,
            body: "transient push failure",
        }),
    });

    assert!(matches!(
        dev_a.session.sync().await.unwrap_err(),
        CoreError::ServerError { status: 429, .. }
    ));
    assert!(matches!(
        dev_a.session.sync().await.unwrap_err(),
        CoreError::ServerError { status: 500, .. }
    ));

    // Third attempt succeeds cleanly without dropping or duplicating outbox items.
    dev_a.session.sync().await.unwrap();
    assert!(dev_a.store.pending_outbox().unwrap().is_empty());

    dev_b.session.sync().await.unwrap();
    assert!(dev_b.store.list_sync_conflicts(false).unwrap().is_empty());
    let b_tracks = dev_b.store.list_tracks().unwrap();
    assert_eq!(b_tracks.len(), 10);
    let b_master = b_tracks
        .iter()
        .find(|t| t.track_id == tracks[0].track_id)
        .unwrap();
    assert_eq!(b_master.canonical_filename, "Cut0_Master.flac");
    let b_tags = dev_b.store.list_track_tags(tracks[0].track_id).unwrap();
    let rating_tag = b_tags.iter().find(|t| t.field_name == "rating").unwrap();
    let notes_tag = b_tags.iter().find(|t| t.field_name == "notes").unwrap();
    assert_eq!(rating_tag.field_value.as_deref(), Some("1"));
    assert_eq!(notes_tag.field_value.as_deref(), Some("batch-note-0"));
}
