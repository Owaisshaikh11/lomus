use lomus_core::{
    CatalogSnapshotResponse, CoreError, CredentialStore, DeviceDiscovery, InitOptions, LocalStore,
    MemoryCredentialStore, MemoryDeviceDiscovery, PairOptions, PendingBlobsResponse, ServeOptions,
    SessionAdapters, SyncOutcome, SyncRunOptions, SyncSession, inspect_audio_file,
};
use lomus_server::{ServerConfig, router};
use sqlx::PgPool;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tempfile::TempDir;
use tokio::net::TcpListener;
use uuid::Uuid;

async fn spawn_test_server(pool: PgPool, bootstrap_secret: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
    let app = router(
        pool,
        ServerConfig {
            bootstrap_secret: bootstrap_secret.to_string(),
            r2: None,
        },
    );
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("lomus-core")
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn copy_sample_flac_with_md5(dest: &Path, md5: [u8; 16]) {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let mut bytes = fs::read(fixture_path("sample.flac")).unwrap();
    bytes[26..42].copy_from_slice(&md5);
    fs::write(dest, bytes).unwrap();
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn snapshot_exposes_unpruned_tombstoned_tracks_separately_from_live_tracks(pool: PgPool) {
    let base_url = spawn_test_server(pool, "secret").await;
    let tmp = TempDir::new().unwrap();
    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    fs::create_dir_all(&lib_a).unwrap();
    fs::create_dir_all(&lib_b).unwrap();

    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let creds: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::new());

    let (session_a, _) = SyncSession::init(
        store_a,
        Arc::clone(&creds),
        InitOptions {
            server_url: &base_url,
            name: "device-a",
            platform: "linux",
            bootstrap_secret: "secret",
            library_root: &lib_a,
        },
    )
    .await
    .unwrap();

    let live_path = lib_a.join("Favorites").join("live.flac");
    let doomed_path = lib_a.join("Favorites").join("doomed.flac");
    copy_sample_flac_with_md5(&live_path, [0x11; 16]);
    copy_sample_flac_with_md5(&doomed_path, [0x22; 16]);
    session_a.sync().await.unwrap();

    // Tombstone doomed.flac on Device A and sync.
    fs::remove_file(&doomed_path).unwrap();
    session_a.sync().await.unwrap();

    let (_session_b, dev_b) = SyncSession::init(
        store_b,
        Arc::clone(&creds),
        InitOptions {
            server_url: &base_url,
            name: "device-b",
            platform: "linux",
            bootstrap_secret: "secret",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();
    let token_b = creds.load_token(dev_b.device_id).unwrap().unwrap();

    let http = reqwest::Client::new();
    let snapshot: CatalogSnapshotResponse = http
        .get(format!("{base_url}/catalog/snapshot"))
        .bearer_auth(&token_b)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();

    assert_eq!(snapshot.tracks.len(), 1);
    assert_eq!(snapshot.tracks[0].canonical_filename, "live.flac");
    assert_eq!(snapshot.tombstoned_tracks.len(), 1);
    assert_eq!(snapshot.tombstoned_tracks[0].codec, "flac");
    assert_eq!(
        snapshot.tombstoned_tracks[0].stream_hash,
        hex::encode([0x22; 16])
    );
    assert!(snapshot.tombstoned_tracks[0].deleted_at.is_some());
}

fn write_title_artist_tags(path: &Path, title: &str, artist: Option<&str>) {
    use lofty::config::WriteOptions;
    use lofty::file::{AudioFile, TaggedFileExt};
    use lofty::probe::Probe;
    use lofty::tag::{Accessor, Tag};

    let mut tf = Probe::open(path)
        .unwrap()
        .guess_file_type()
        .unwrap()
        .read()
        .unwrap();
    let ptype = tf.primary_tag_type();
    if tf.tag(ptype).is_none() {
        tf.insert_tag(Tag::new(ptype));
    }
    let tag = tf.tag_mut(ptype).unwrap();
    tag.set_title(title.to_string());
    if let Some(a) = artist {
        tag.set_artist(a.to_string());
    }
    tf.save_to_path(path, WriteOptions::default()).unwrap();
}

async fn setup_catalog_with_live_tombstone_and_remote_track(
    pool: PgPool,
) -> (
    String,
    TempDir,
    SyncSession,
    SyncSession,
    LocalStore,
    Arc<dyn CredentialStore>,
    PathBuf,
    Uuid,
    Uuid,
) {
    let base_url = spawn_test_server(pool, "secret").await;
    let tmp = TempDir::new().unwrap();
    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    fs::create_dir_all(&lib_a).unwrap();
    fs::create_dir_all(&lib_b).unwrap();

    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let creds: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::new());
    let discovery: Arc<dyn DeviceDiscovery> = Arc::new(MemoryDeviceDiscovery::new());

    let (session_a, _) = SyncSession::init_with(
        store_a.clone(),
        Arc::clone(&creds),
        InitOptions {
            server_url: &base_url,
            name: "device-a",
            platform: "linux",
            bootstrap_secret: "secret",
            library_root: &lib_a,
        },
        SessionAdapters {
            discovery: Arc::clone(&discovery),
            ..SessionAdapters::default()
        },
    )
    .await
    .unwrap();

    let alpha_fav = lib_a.join("Favorites").join("Alpha.flac");
    let alpha_road = lib_a.join("Roadtrip").join("Alpha.flac");
    let doomed_path = lib_a.join("Favorites").join("Doomed.flac");
    let remote_only_path = lib_a.join("Favorites").join("RemoteOnly.flac");
    copy_sample_flac_with_md5(&alpha_fav, [0x11; 16]);
    write_title_artist_tags(&alpha_fav, "Alpha Catalog", Some("Catalog Artist"));
    copy_sample_flac_with_md5(&alpha_road, [0x11; 16]);
    write_title_artist_tags(&alpha_road, "Alpha Catalog", Some("Catalog Artist"));
    copy_sample_flac_with_md5(&doomed_path, [0x22; 16]);
    copy_sample_flac_with_md5(&remote_only_path, [0x33; 16]);

    session_a.sync().await.unwrap();

    let alpha_track_id = store_a
        .list_tracks()
        .unwrap()
        .into_iter()
        .find(|t| t.stream_hash == hex::encode([0x11; 16]))
        .unwrap()
        .track_id;
    let remote_track_id = store_a
        .list_tracks()
        .unwrap()
        .into_iter()
        .find(|t| t.stream_hash == hex::encode([0x33; 16]))
        .unwrap()
        .track_id;

    // Ensure Catalog tags are authoritative even if updated later.
    session_a
        .update_track_tags(alpha_track_id, &[("genre", Some("Ambient"))], None)
        .unwrap();
    // Tombstone Doomed.flac on Device A.
    fs::remove_file(&doomed_path).unwrap();
    session_a.sync().await.unwrap();

    // Pre-populate USB/SSD seed on Device B before pairing/syncing (including nested directories).
    let usb_alpha = lib_b
        .join("USB_Dump")
        .join("OldMix")
        .join("wrong_name.flac");
    copy_sample_flac_with_md5(&usb_alpha, [0x11; 16]);
    write_title_artist_tags(&usb_alpha, "Stale USB Title", Some("Wrong Artist"));

    let usb_doomed = lib_b.join("Favorites").join("Doomed.flac");
    copy_sample_flac_with_md5(&usb_doomed, [0x22; 16]);

    let usb_unknown = lib_b
        .join("USB_Extras")
        .join("Nested")
        .join("unknown_podcast.flac");
    copy_sample_flac_with_md5(&usb_unknown, [0x99; 16]);

    let code = session_a.mint_pairing_code(None).await.unwrap();
    let (session_b, _) = SyncSession::pair_with(
        store_b.clone(),
        Arc::clone(&creds),
        PairOptions {
            server_url: &base_url,
            code: &code.code,
            name: "device-b",
            platform: "linux",
            library_root: &lib_b,
        },
        SessionAdapters {
            discovery,
            ..SessionAdapters::default()
        },
    )
    .await
    .unwrap();

    (
        base_url,
        tmp,
        session_a,
        session_b,
        store_b,
        creds,
        lib_b,
        alpha_track_id,
        remote_track_id,
    )
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn seed_reconcile_aligns_matched_tracks_trashes_tombstones_preserves_unknowns_and_acks_delivered(
    pool: PgPool,
) {
    let (
        base_url,
        _tmp,
        _session_a,
        session_b,
        store_b,
        creds,
        lib_b,
        alpha_track_id,
        remote_track_id,
    ) = setup_catalog_with_live_tombstone_and_remote_track(pool).await;

    let plan = session_b.plan_seed_reconciliation().await.unwrap();
    assert_eq!(plan.summary.matched_tracks, 1);
    assert_eq!(plan.summary.tombstoned_files, 1);
    assert_eq!(plan.summary.unknown_files, 1);
    assert!(plan.summary.membership_additions >= 2);
    assert!(plan.summary.membership_removals >= 1);
    assert!(plan.summary.filename_alignments >= 1);
    assert!(plan.summary.tag_alignments >= 1);

    let outcome = session_b
        .reconcile_seed_library(|summary| {
            assert_eq!(summary.matched_tracks, 1);
            assert_eq!(summary.tombstoned_files, 1);
            assert_eq!(summary.unknown_files, 1);
            true
        })
        .await
        .unwrap();
    assert_eq!(outcome.acked_blobs, 1);

    // Matched Track aligned to Catalog Playlists, Canonical Filename, and embedded tags.
    let fav_alpha = lib_b.join("Favorites").join("Alpha.flac");
    let road_alpha = lib_b.join("Roadtrip").join("Alpha.flac");
    assert!(fav_alpha.is_file());
    assert!(road_alpha.is_file());
    assert!(!lib_b.join("USB_Dump").exists());

    let fav_info = inspect_audio_file(&fav_alpha).unwrap();
    assert_eq!(fav_info.tags.title.as_deref(), Some("Alpha Catalog"));
    assert_eq!(fav_info.tags.artist.as_deref(), Some("Catalog Artist"));
    assert_eq!(fav_info.tags.genre.as_deref(), Some("Ambient"));

    // Tombstoned file moved to .lomus/trash/ and NOT resurrected.
    assert!(!lib_b.join("Favorites").join("Doomed.flac").exists());
    let trash = store_b.list_local_trash().unwrap();
    assert_eq!(trash.len(), 1);
    assert!(lib_b.join(&trash[0].trash_relative_path).is_file());

    // Unknown local file untouched on disk and excluded from local_files/outbox.
    let unknown_path = lib_b
        .join("USB_Extras")
        .join("Nested")
        .join("unknown_podcast.flac");
    assert!(unknown_path.is_file());
    assert!(store_b.pending_outbox().unwrap().is_empty());
    assert!(
        !store_b
            .list_local_files()
            .unwrap()
            .iter()
            .any(|lf| lf.relative_path.contains("unknown_podcast"))
    );

    // Matched Track marked delivered in blob_deliveries; RemoteOnly still pending.
    let dev_b_id = session_b.device_id();
    let token_b = creds.load_token(dev_b_id).unwrap().unwrap();
    let pending: PendingBlobsResponse = reqwest::Client::new()
        .get(format!("{base_url}/blobs/pending"))
        .bearer_auth(&token_b)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        !pending
            .pending
            .iter()
            .any(|p| p.blob_id == alpha_track_id.to_string())
    );
    assert!(
        pending
            .pending
            .iter()
            .any(|p| p.blob_id == remote_track_id.to_string())
    );
    assert!(store_b.get_last_pulled_seq().unwrap() > 0);
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn seed_reconcile_aborts_cleanly_when_confirmation_is_declined(pool: PgPool) {
    let (
        base_url,
        _tmp,
        _session_a,
        session_b,
        store_b,
        creds,
        lib_b,
        alpha_track_id,
        _remote_track_id,
    ) = setup_catalog_with_live_tombstone_and_remote_track(pool).await;

    let res = session_b.reconcile_seed_library(|_| false).await;
    assert!(matches!(res, Err(CoreError::ReconcileAborted)));

    // Zero disk or state mutations when declined.
    assert!(
        lib_b
            .join("USB_Dump")
            .join("OldMix")
            .join("wrong_name.flac")
            .is_file()
    );
    assert!(lib_b.join("Favorites").join("Doomed.flac").is_file());
    assert!(
        lib_b
            .join("USB_Extras")
            .join("Nested")
            .join("unknown_podcast.flac")
            .is_file()
    );
    assert!(!lib_b.join("Favorites").join("Alpha.flac").exists());
    assert!(!lib_b.join(".lomus").join("trash").exists());
    assert_eq!(store_b.get_last_pulled_seq().unwrap(), 0);
    assert!(store_b.list_local_trash().unwrap().is_empty());

    let usb_info = inspect_audio_file(
        &lib_b
            .join("USB_Dump")
            .join("OldMix")
            .join("wrong_name.flac"),
    )
    .unwrap();
    assert_eq!(usb_info.tags.title.as_deref(), Some("Stale USB Title"));

    let dev_b_id = session_b.device_id();
    let token_b = creds.load_token(dev_b_id).unwrap().unwrap();
    let pending: PendingBlobsResponse = reqwest::Client::new()
        .get(format!("{base_url}/blobs/pending"))
        .bearer_auth(&token_b)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        pending
            .pending
            .iter()
            .any(|p| p.blob_id == alpha_track_id.to_string())
    );
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn sync_auto_triggers_seed_reconciliation_when_last_pulled_seq_zero_and_catalog_non_empty(
    pool: PgPool,
) {
    let (
        base_url,
        _tmp,
        session_a,
        session_b,
        store_b,
        _creds,
        lib_b,
        _alpha_track_id,
        _remote_track_id,
    ) = setup_catalog_with_live_tombstone_and_remote_track(pool).await;

    // Serve Device A over LAN P2P so Device B can download RemoteOnly.flac (while skipping Alpha.flac).
    let serve_session = session_a
        .start_serve_session(ServeOptions {
            bind_addr: "127.0.0.1:0".parse().unwrap(),
            advertise_addr: None,
            enable_mdns: true,
            register_tailscale_fallback: false,
        })
        .await
        .unwrap();

    let plan = match session_b
        .sync_interactive(SyncRunOptions::default())
        .await
        .unwrap()
    {
        SyncOutcome::NeedsSeedReconcileConfirm(plan) => plan,
        SyncOutcome::Completed(_) => panic!("expected seed reconciliation confirmation"),
    };
    assert_eq!(plan.summary.matched_tracks, 1);
    assert_eq!(plan.summary.tombstoned_files, 1);
    assert_eq!(plan.summary.unknown_files, 1);

    let summary = session_b
        .apply_seed_reconciliation_and_sync(plan, SyncRunOptions::default())
        .await
        .unwrap();

    serve_session.shutdown().await;

    let reconcile = summary
        .seed_reconcile
        .expect("seed reconciliation should auto-trigger");
    assert_eq!(reconcile.acked_blobs, 1);
    assert_eq!(summary.downloaded_tracks, 1);
    assert_eq!(summary.pushed_mutations, 0);

    // Matched Alpha aligned, RemoteOnly downloaded, Doomed trashed, unknown untouched.
    assert!(lib_b.join("Favorites").join("Alpha.flac").is_file());
    assert!(lib_b.join("Roadtrip").join("Alpha.flac").is_file());
    assert!(lib_b.join("Favorites").join("RemoteOnly.flac").is_file());
    assert!(!lib_b.join("USB_Dump").exists());
    assert!(!lib_b.join("Favorites").join("Doomed.flac").exists());
    assert_eq!(store_b.list_local_trash().unwrap().len(), 1);
    assert!(
        lib_b
            .join("USB_Extras")
            .join("Nested")
            .join("unknown_podcast.flac")
            .is_file()
    );
    assert!(store_b.pending_outbox().unwrap().is_empty());
    let _ = base_url;
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn sync_auto_reconcile_aborts_cleanly_when_confirmation_declined(pool: PgPool) {
    let (
        _base_url,
        _tmp,
        _session_a,
        session_b,
        store_b,
        _creds,
        lib_b,
        _alpha_track_id,
        _remote_track_id,
    ) = setup_catalog_with_live_tombstone_and_remote_track(pool).await;

    // Declining interactive Seed Reconciliation (dropping the plan) leaves disk and cursor untouched.
    let outcome = session_b
        .sync_interactive(SyncRunOptions::default())
        .await
        .unwrap();
    assert!(matches!(outcome, SyncOutcome::NeedsSeedReconcileConfirm(_)));
    drop(outcome);
    assert_eq!(store_b.get_last_pulled_seq().unwrap(), 0);
    assert!(
        lib_b
            .join("USB_Dump")
            .join("OldMix")
            .join("wrong_name.flac")
            .is_file()
    );
    assert!(lib_b.join("Favorites").join("Doomed.flac").is_file());
    assert!(
        lib_b
            .join("USB_Extras")
            .join("Nested")
            .join("unknown_podcast.flac")
            .is_file()
    );
    assert!(!lib_b.join(".lomus").join("trash").exists());
}
