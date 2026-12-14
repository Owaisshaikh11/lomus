use lomus_core::{
    BatchTrackUpdate, CatalogEntityType, CoreError, CredentialStore, FsOps, LocalStore,
    MemoryCatalogServer, MemoryCredentialStore, MemoryDeviceDiscovery, PendingFsOpPayload,
    RealFsOps, SessionAdapters, SyncMode, SyncSession,
};
use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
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

#[derive(Default)]
struct BusyLockFsOps {
    lock_dir_renames: AtomicBool,
    lock_file_removes: AtomicBool,
}

impl FsOps for BusyLockFsOps {
    fn rename_file(&self, from: &Path, to: &Path) -> io::Result<()> {
        RealFsOps.rename_file(from, to)
    }

    fn rename_dir(&self, from: &Path, to: &Path) -> io::Result<()> {
        if self.lock_dir_renames.load(Ordering::SeqCst) {
            return Err(io::Error::new(io::ErrorKind::ResourceBusy, "locked dir"));
        }
        RealFsOps.rename_dir(from, to)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        if self.lock_file_removes.load(Ordering::SeqCst) {
            return Err(io::Error::new(io::ErrorKind::ResourceBusy, "locked file"));
        }
        RealFsOps.remove_file(path)
    }

    fn retry_delays(&self) -> Vec<Duration> {
        vec![Duration::from_millis(1)]
    }
}

struct Harness {
    _tmp: TempDir,
    lib_root: std::path::PathBuf,
    store: LocalStore,
    server: MemoryCatalogServer,
    session: SyncSession,
}

impl Harness {
    fn new() -> Self {
        Self::with_fs(Arc::new(RealFsOps))
    }

    fn with_fs(fs_ops: Arc<dyn FsOps>) -> Self {
        let tmp = TempDir::new().unwrap();
        let device_id = Uuid::new_v4();
        let lib_root = tmp.path().join("library");
        fs::create_dir_all(&lib_root).unwrap();

        let server = MemoryCatalogServer::new();
        server.register_device(device_id, "desktop", "linux");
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
            creds,
            SessionAdapters {
                remote: Some(Arc::new(remote)),
                fs_ops,
                discovery: Arc::new(MemoryDeviceDiscovery::new()),
                ..SessionAdapters::default()
            },
        )
        .unwrap();

        Self {
            _tmp: tmp,
            lib_root,
            store,
            server,
            session,
        }
    }
}

#[test]
fn effective_library_snapshot_overlays_outbox_over_synced_catalog() {
    let h = Harness::new();
    write_minimal_flac(
        &h.lib_root.join("Ambient").join("track_one.flac"),
        [0x11; 16],
    );

    let summary = h.session.scan_library().unwrap();
    assert_eq!(summary.scanned_files, 1);
    assert!(summary.enqueued_mutations >= 1);
    // Raw SQLite catalog tables remain empty until sync pushes/pulls.
    assert!(h.store.list_tracks().unwrap().is_empty());

    // Effective snapshot immediately exposes unpushed outbox entities.
    let snap = h.store.effective_library_snapshot().unwrap();
    assert_eq!(snap.playlists.len(), 1);
    assert_eq!(snap.playlists[0].name, "Ambient");
    assert_eq!(snap.tracks.len(), 1);
    assert_eq!(snap.tracks[0].canonical_filename, "track_one.flac");
    assert_eq!(snap.memberships.len(), 1);
    assert_eq!(
        snap.memberships[0].playlist_id,
        snap.playlists[0].playlist_id
    );
    assert_eq!(snap.memberships[0].track_id, snap.tracks[0].track_id);
}

#[tokio::test]
async fn playlist_create_rename_and_tombstone_lifecycle_with_sync_roundtrip() {
    let h = Harness::new();

    let created = h.session.create_playlist("Jazz / Late?").unwrap();
    assert_eq!(created.name, "Jazz _ Late_");
    assert!(h.lib_root.join("Jazz _ Late_").is_dir());

    // Case-insensitive duplicate creation is rejected cleanly.
    let dup = h.session.create_playlist("jazz _ late_");
    assert!(matches!(
        dup,
        Err(CoreError::Conflict(_)) | Err(CoreError::InvalidArgument(_))
    ));

    // Rename before first sync updates outbox & directory cleanly without duplicate outbox items.
    let renamed = h
        .session
        .rename_playlist(created.playlist_id, "Late Night Jazz")
        .unwrap();
    assert_eq!(renamed.playlist.name, "Late Night Jazz");
    assert!(!h.lib_root.join("Jazz _ Late_").exists());
    assert!(h.lib_root.join("Late Night Jazz").is_dir());
    let playlist_outbox_count = h
        .store
        .pending_outbox()
        .unwrap()
        .into_iter()
        .filter(|item| item.entity_type == CatalogEntityType::Playlist)
        .count();
    assert_eq!(playlist_outbox_count, 1);

    // Put a track inside and sync to server.
    write_minimal_flac(
        &h.lib_root.join("Late Night Jazz").join("blue_train.flac"),
        [0x22; 16],
    );
    h.session.scan_library().unwrap();
    h.session.sync().await.unwrap();
    assert!(h.store.pending_outbox().unwrap().is_empty());

    // Create a second playlist containing a second copy of the track so one survives,
    // plus an orphan track unique to Late Night Jazz.
    let keep_pl = h.session.create_playlist("Favorites").unwrap();
    write_minimal_flac(
        &h.lib_root.join("Late Night Jazz").join("orphan.flac"),
        [0x33; 16],
    );
    h.session.scan_library().unwrap();
    let snap = h.store.effective_library_snapshot().unwrap();
    let blue_id = snap
        .tracks
        .iter()
        .find(|t| t.canonical_filename == "blue_train.flac")
        .unwrap()
        .track_id;
    let orphan_id = snap
        .tracks
        .iter()
        .find(|t| t.canonical_filename == "orphan.flac")
        .unwrap()
        .track_id;
    h.session
        .batch_update_tracks(
            &[blue_id],
            &BatchTrackUpdate {
                add_playlist_ids: &[keep_pl.playlist_id],
                ..BatchTrackUpdate::default()
            },
        )
        .unwrap();
    assert!(
        h.lib_root
            .join("Favorites")
            .join("blue_train.flac")
            .exists()
    );

    // Sync, then rename synced playlist and verify server + disk alignment.
    h.session.sync().await.unwrap();
    let synced_renamed = h
        .session
        .rename_playlist(created.playlist_id, "Nocturne")
        .unwrap();
    assert_eq!(synced_renamed.playlist.name, "Nocturne");
    assert!(h.lib_root.join("Nocturne").is_dir());
    assert!(!h.lib_root.join("Late Night Jazz").exists());

    // Tombstone Nocturne: blue_train stays in Favorites; orphan moves to .lomus/trash/.
    h.session.tombstone_playlist(created.playlist_id).unwrap();
    let snap_after = h.store.effective_library_snapshot().unwrap();
    assert!(
        !snap_after
            .playlists
            .iter()
            .any(|p| p.playlist_id == created.playlist_id)
    );
    assert!(snap_after.tracks.iter().any(|t| t.track_id == blue_id));
    assert!(!snap_after.tracks.iter().any(|t| t.track_id == orphan_id));
    assert!(
        h.lib_root
            .join("Favorites")
            .join("blue_train.flac")
            .exists()
    );
    assert!(
        h.store
            .get_local_trash_for_track(orphan_id)
            .unwrap()
            .is_some()
    );

    // Sync pushes everything cleanly and server agrees.
    h.session.sync().await.unwrap();
    assert!(h.store.pending_outbox().unwrap().is_empty());
    let server_snap = h.server.snapshot();
    assert!(
        !server_snap
            .playlists
            .iter()
            .any(|p| p.playlist_id == created.playlist_id)
    );
    assert!(
        server_snap
            .tombstoned_tracks
            .iter()
            .any(|t| t.track_id == orphan_id)
    );
    assert!(server_snap.tracks.iter().any(|t| t.track_id == blue_id));
}

#[tokio::test]
async fn batch_update_tracks_handles_memberships_tags_and_tombstones() {
    let h = Harness::new();
    write_minimal_flac(&h.lib_root.join("Rock").join("anthem.flac"), [0x44; 16]);
    h.session.scan_library().unwrap();
    let pl_chill = h.session.create_playlist("Chill").unwrap();

    let snap = h.store.effective_library_snapshot().unwrap();
    let rock_id = snap
        .playlists
        .iter()
        .find(|p| p.name == "Rock")
        .unwrap()
        .playlist_id;
    let track_id = snap.tracks[0].track_id;

    // Batch update: add Chill membership, remove Rock membership, and edit embedded + catalog tags before sync.
    let res = h
        .session
        .batch_update_tracks(
            &[track_id],
            &BatchTrackUpdate {
                add_playlist_ids: &[pl_chill.playlist_id],
                remove_playlist_ids: &[rock_id],
                tag_updates: &[("artist", Some("Miles")), ("rating", Some("5"))],
                tombstone: false,
            },
        )
        .unwrap();
    assert_eq!(res.tracks_updated, 1);
    assert!(h.lib_root.join("Chill").join("anthem.flac").is_file());
    assert!(!h.lib_root.join("Rock").join("anthem.flac").exists());

    let after = h.store.effective_library_snapshot().unwrap();
    assert_eq!(after.memberships.len(), 1);
    assert_eq!(after.memberships[0].playlist_id, pl_chill.playlist_id);
    assert_eq!(
        after
            .track_tags
            .iter()
            .find(|t| t.track_id == track_id && t.field_name == "artist")
            .and_then(|t| t.field_value.as_deref()),
        Some("Miles")
    );
    assert_eq!(
        after
            .track_tags
            .iter()
            .find(|t| t.track_id == track_id && t.field_name == "rating")
            .and_then(|t| t.field_value.as_deref()),
        Some("5")
    );

    // Sync then tombstone the track.
    h.session.sync().await.unwrap();
    h.session
        .batch_update_tracks(
            &[track_id],
            &BatchTrackUpdate {
                tombstone: true,
                ..BatchTrackUpdate::default()
            },
        )
        .unwrap();
    assert!(
        h.store
            .effective_library_snapshot()
            .unwrap()
            .tracks
            .is_empty()
    );
    assert!(
        h.store
            .get_local_trash_for_track(track_id)
            .unwrap()
            .is_some()
    );

    h.session.sync().await.unwrap();
    let server_snap = h.server.snapshot();
    assert!(!server_snap.tracks.iter().any(|t| t.track_id == track_id));
    assert!(
        server_snap
            .tombstoned_tracks
            .iter()
            .any(|t| t.track_id == track_id)
    );
}

#[test]
fn playlist_rename_and_membership_removal_defer_to_pending_fs_ops_on_lock() {
    let fs_ops = Arc::new(BusyLockFsOps::default());
    let h = Harness::with_fs(fs_ops.clone());

    let p1 = h.session.create_playlist("Alpha").unwrap();
    let p2 = h.session.create_playlist("Beta").unwrap();
    write_minimal_flac(&h.lib_root.join("Alpha").join("cut.flac"), [0x55; 16]);
    h.session.scan_library().unwrap();
    let track_id = h.store.effective_library_snapshot().unwrap().tracks[0].track_id;

    // Add to Beta, then lock removal of Alpha's copy.
    h.session
        .batch_update_tracks(
            &[track_id],
            &BatchTrackUpdate {
                add_playlist_ids: &[p2.playlist_id],
                ..BatchTrackUpdate::default()
            },
        )
        .unwrap();

    fs_ops.lock_file_removes.store(true, Ordering::SeqCst);
    h.session
        .batch_update_tracks(
            &[track_id],
            &BatchTrackUpdate {
                remove_playlist_ids: &[p1.playlist_id],
                ..BatchTrackUpdate::default()
            },
        )
        .unwrap();

    fs_ops.lock_dir_renames.store(true, Ordering::SeqCst);
    let rename_res = h.session.rename_playlist(p2.playlist_id, "Gamma").unwrap();
    assert!(
        rename_res
            .warnings
            .iter()
            .any(|w| w.contains("Deferred folder rename")),
        "expected deferred folder rename warning, got {:?}",
        rename_res.warnings
    );

    let pending = h.store.list_pending_fs_ops().unwrap();
    assert!(
        pending
            .iter()
            .any(|op| matches!(op.payload, PendingFsOpPayload::DeleteFile { .. }))
    );
    assert!(
        pending
            .iter()
            .any(|op| matches!(op.payload, PendingFsOpPayload::RenameDir { .. }))
    );
}

#[tokio::test]
async fn trashing_track_with_unpushed_membership_cancels_outbox_instead_of_404_tombstone() {
    let h = Harness::new();
    let p_a = h.session.create_playlist("Jazz").unwrap();
    let p_b = h.session.create_playlist("Ambient").unwrap();
    write_minimal_flac(
        &h.lib_root.join("Jazz").join("track_alpha.flac"),
        [0x66; 16],
    );
    h.session.scan_library().unwrap();
    h.session.sync().await.unwrap();

    let track_id = h
        .store
        .effective_library_snapshot()
        .unwrap()
        .tracks
        .into_iter()
        .find(|t| t.canonical_filename == "track_alpha.flac")
        .unwrap()
        .track_id;

    // Add an unpushed membership to Ambient (Playlist and Track are both already synced),
    // then immediately trash the Track before syncing.
    h.session
        .batch_update_tracks(
            &[track_id],
            &BatchTrackUpdate {
                add_playlist_ids: &[p_b.playlist_id],
                ..BatchTrackUpdate::default()
            },
        )
        .unwrap();

    // Verify unpushed membership did not pollute local synced playlist_memberships table with version=0.
    let synced_memberships = h.store.list_playlist_memberships().unwrap();
    assert_eq!(synced_memberships.len(), 1);
    assert_eq!(synced_memberships[0].playlist_id, p_a.playlist_id);

    h.session
        .batch_update_tracks(
            &[track_id],
            &BatchTrackUpdate {
                tombstone: true,
                ..BatchTrackUpdate::default()
            },
        )
        .unwrap();

    // Sync must succeed cleanly without 404 membership_not_found!
    h.session.sync().await.unwrap();
    let snap = h.server.snapshot();
    assert!(snap.tracks.iter().all(|t| t.deleted_at.is_some()));
    assert!(
        snap.playlist_memberships
            .iter()
            .all(|m| m.deleted_at.is_some())
    );
}
