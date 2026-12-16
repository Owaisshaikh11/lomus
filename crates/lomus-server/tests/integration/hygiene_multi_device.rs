use lomus_core::{
    CoverArtData, CredentialStore, DeviceDiscovery, DuplicateMatchReason, EmbeddedTags,
    InitOptions, LocalStore, MemoryCredentialStore, MemoryDeviceDiscovery, MissingTagField,
    MissingTagTier, RealFsOps, ServeOptions, SessionAdapters, SyncMode, SyncRunOptions,
    SyncSession, inspect_audio_file, write_tags_to_temp_and_verify,
};
use lomus_server::{ServerConfig, router};
use sha2::Digest;
use sqlx::PgPool;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use tokio::net::TcpListener;
use uuid::Uuid;

async fn spawn_test_server(pool: PgPool, bootstrap_secret: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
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

fn copy_fixture_with_tags(
    library_root: &Path,
    fixture: &str,
    dst: &Path,
    title: Option<&str>,
    artist: Option<&str>,
) {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::copy(fixture_path(fixture), dst).unwrap();
    let inspected = inspect_audio_file(dst).unwrap();
    let tags = EmbeddedTags {
        title: title.map(str::to_string),
        artist: artist.map(str::to_string),
        ..Default::default()
    };
    let tagged_tmp = write_tags_to_temp_and_verify(
        library_root,
        dst,
        &inspected.codec,
        &inspected.stream_hash,
        &tags,
    )
    .unwrap();
    fs::rename(tagged_tmp, dst).unwrap();
}

fn write_minimal_flac(path: &Path, md5: [u8; 16], total_samples: u64) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let mut buf = Vec::with_capacity(42);
    buf.extend_from_slice(b"fLaC");
    buf.extend_from_slice(&[0x80, 0x00, 0x00, 0x22]);
    buf.extend_from_slice(&4096u16.to_be_bytes());
    buf.extend_from_slice(&4096u16.to_be_bytes());
    buf.extend_from_slice(&[0u8; 6]);
    let packed: u64 =
        (44100u64 << 44) | (1u64 << 41) | (15u64 << 36) | (total_samples & 0x000F_FFFF_FFFF);
    buf.extend_from_slice(&packed.to_be_bytes());
    buf.extend_from_slice(&md5);
    fs::write(path, buf).unwrap();
}

fn test_session_adapters(discovery: Arc<dyn DeviceDiscovery>) -> SessionAdapters {
    SessionAdapters {
        discovery,
        discovery_timeout: Duration::from_millis(50),
        ..SessionAdapters::default()
    }
}

fn local_only_sync_opts() -> SyncRunOptions<'static> {
    SyncRunOptions {
        sync_mode: Some(SyncMode::LocalOnly),
        ..SyncRunOptions::default()
    }
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn multi_device_detects_cross_and_same_format_stem_fallback_and_syncs_duplicate_ignores(
    pool: PgPool,
) {
    let base_url = spawn_test_server(pool.clone(), "hygiene-secret").await;
    let tmp = TempDir::new().unwrap();
    let creds: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::new());
    let discovery: Arc<dyn DeviceDiscovery> = Arc::new(MemoryDeviceDiscovery::new());

    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    let lib_c = tmp.path().join("lib_c");
    fs::create_dir_all(&lib_a).unwrap();
    fs::create_dir_all(&lib_b).unwrap();
    fs::create_dir_all(&lib_c).unwrap();

    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let store_c = LocalStore::open(tmp.path().join("c.db")).unwrap();

    let (session_a, _) = SyncSession::init_with(
        store_a,
        Arc::clone(&creds),
        InitOptions {
            server_url: &base_url,
            name: "desktop-a",
            platform: "linux",
            bootstrap_secret: "hygiene-secret",
            library_root: &lib_a,
        },
        test_session_adapters(Arc::clone(&discovery)),
    )
    .await
    .unwrap();
    let (session_b, _) = SyncSession::init_with(
        store_b,
        Arc::clone(&creds),
        InitOptions {
            server_url: &base_url,
            name: "android-b",
            platform: "android",
            bootstrap_secret: "hygiene-secret",
            library_root: &lib_b,
        },
        test_session_adapters(Arc::clone(&discovery)),
    )
    .await
    .unwrap();
    let (session_c, dev_c) = SyncSession::init_with(
        store_c,
        Arc::clone(&creds),
        InitOptions {
            server_url: &base_url,
            name: "laptop-c",
            platform: "linux",
            bootstrap_secret: "hygiene-secret",
            library_root: &lib_c,
        },
        test_session_adapters(Arc::clone(&discovery)),
    )
    .await
    .unwrap();

    // 1. Cross-format pair (real FLAC + MP3 fixtures) with normalized (Title, Artist).
    let cross_flac_path = lib_a.join("Favorites/Midnight Theme.flac");
    let cross_mp3_path = lib_a.join("Mix/Midnight Theme.mp3");
    copy_fixture_with_tags(
        &lib_a,
        "sample.flac",
        &cross_flac_path,
        Some("Midnight Theme"),
        Some("Lomus Ensemble"),
    );
    copy_fixture_with_tags(
        &lib_a,
        "sample.mp3",
        &cross_mp3_path,
        Some("  midnight   theme "),
        Some("lomus ensemble"),
    );

    // 2. Blank-tag Canonical Filename stem fallback pair (real M4A + Opus fixtures, no tags).
    let stem_m4a_path = lib_a.join("Untagged/Sunset Drift.m4a");
    let stem_opus_path = lib_a.join("Mix/sunset   drift.opus");
    copy_fixture_with_tags(&lib_a, "sample.m4a", &stem_m4a_path, None, None);
    copy_fixture_with_tags(&lib_a, "sample.opus", &stem_opus_path, None, None);

    // 3. Same-format pair (two distinct FLAC streams) tagged via Catalog after initial scan.
    let same_flac_a_path = lib_a.join("Favorites/Echo A.flac");
    let same_flac_b_path = lib_a.join("Mix/Echo B.flac");
    write_minimal_flac(&same_flac_a_path, [0x11; 16], 44_100);
    write_minimal_flac(&same_flac_b_path, [0x22; 16], 88_200);

    // Inspect hashes to resolve track IDs after sync.
    let cross_flac_hash = inspect_audio_file(&cross_flac_path).unwrap().stream_hash;
    let cross_mp3_hash = inspect_audio_file(&cross_mp3_path).unwrap().stream_hash;
    let stem_m4a_hash = inspect_audio_file(&stem_m4a_path).unwrap().stream_hash;
    let stem_opus_hash = inspect_audio_file(&stem_opus_path).unwrap().stream_hash;
    let same_a_hash = inspect_audio_file(&same_flac_a_path).unwrap().stream_hash;
    let same_b_hash = inspect_audio_file(&same_flac_b_path).unwrap().stream_hash;

    session_a.sync_with(local_only_sync_opts()).await.unwrap();

    let tracks_a = session_a.store().list_tracks().unwrap();
    let find_id = |codec: &str, hash: &str| -> Uuid {
        tracks_a
            .iter()
            .find(|t| t.codec == codec && t.stream_hash == hash && t.deleted_at.is_none())
            .unwrap()
            .track_id
    };
    let cross_flac_id = find_id("flac", &cross_flac_hash);
    let cross_mp3_id = find_id("mp3", &cross_mp3_hash);
    let stem_m4a_id = find_id("aac", &stem_m4a_hash);
    let stem_opus_id = find_id("opus", &stem_opus_hash);
    let same_a_id = find_id("flac", &same_a_hash);
    let same_b_id = find_id("flac", &same_b_hash);

    // Add matching (Title, Artist) tags onto the same-format FLAC pair and sync.
    session_a
        .update_track_tags(
            same_a_id,
            &[("title", Some("Solar Echo")), ("artist", Some("Orbital"))],
            None,
        )
        .unwrap();
    session_a
        .update_track_tags(
            same_b_id,
            &[("title", Some("solar echo")), ("artist", Some("ORBITAL"))],
            None,
        )
        .unwrap();

    session_a.sync_with(local_only_sync_opts()).await.unwrap();
    session_b.sync_with(local_only_sync_opts()).await.unwrap();

    // Both Device A and Device B detect all three near-duplicate pairs.
    for store in [session_a.store(), session_b.store()] {
        let pairs = store.detect_near_duplicates().unwrap();
        let actual: Vec<(Uuid, Uuid, DuplicateMatchReason)> = pairs
            .iter()
            .map(|p| (p.track_a.track_id, p.track_b.track_id, p.match_reason))
            .collect();

        let expected_cross = if cross_flac_id < cross_mp3_id {
            (
                cross_flac_id,
                cross_mp3_id,
                DuplicateMatchReason::NormalizedTitleArtist,
            )
        } else {
            (
                cross_mp3_id,
                cross_flac_id,
                DuplicateMatchReason::NormalizedTitleArtist,
            )
        };
        let expected_same = if same_a_id < same_b_id {
            (
                same_a_id,
                same_b_id,
                DuplicateMatchReason::NormalizedTitleArtist,
            )
        } else {
            (
                same_b_id,
                same_a_id,
                DuplicateMatchReason::NormalizedTitleArtist,
            )
        };
        let expected_stem = if stem_m4a_id < stem_opus_id {
            (
                stem_m4a_id,
                stem_opus_id,
                DuplicateMatchReason::CanonicalFilenameStem,
            )
        } else {
            (
                stem_opus_id,
                stem_m4a_id,
                DuplicateMatchReason::CanonicalFilenameStem,
            )
        };

        assert_eq!(pairs.len(), 3);
        assert!(actual.contains(&expected_cross));
        assert!(actual.contains(&expected_same));
        assert!(actual.contains(&expected_stem));

        let cross_pair = pairs
            .iter()
            .find(|p| {
                p.match_reason == DuplicateMatchReason::NormalizedTitleArtist
                    && (p.track_a.track_id == cross_flac_id || p.track_b.track_id == cross_flac_id)
            })
            .unwrap();
        let (flac_summary, mp3_summary) = if cross_pair.track_a.track_id == cross_flac_id {
            (&cross_pair.track_a, &cross_pair.track_b)
        } else {
            (&cross_pair.track_b, &cross_pair.track_a)
        };
        assert_eq!(flac_summary.codec, "flac");
        assert_eq!(flac_summary.canonical_filename, "Midnight Theme.flac");
        assert!(flac_summary.byte_size > 0);
        assert!(flac_summary.sample_rate_hz.is_some());
        assert_eq!(flac_summary.playlist_count, 1);
        assert_eq!(
            flac_summary.playlist_memberships[0].playlist_name,
            "Favorites"
        );
        assert_eq!(mp3_summary.codec, "mp3");
        assert_eq!(mp3_summary.canonical_filename, "Midnight Theme.mp3");
        assert_eq!(mp3_summary.playlist_count, 1);
        assert_eq!(mp3_summary.playlist_memberships[0].playlist_name, "Mix");
    }

    // Device A dismisses the cross-format pair via POST /hygiene/duplicate-ignores.
    let resp = session_a
        .ignore_duplicate_pair(cross_mp3_id, cross_flac_id)
        .await
        .unwrap();
    assert_eq!(resp.ignore.track_a_id, cross_flac_id.min(cross_mp3_id));
    assert_eq!(resp.ignore.track_b_id, cross_flac_id.max(cross_mp3_id));

    // Device A immediately hides the ignored pair.
    assert_eq!(session_a.store().detect_near_duplicates().unwrap().len(), 2);

    // Device B syncs via deltas and also hides the ignored pair.
    session_b.sync_with(local_only_sync_opts()).await.unwrap();
    assert_eq!(session_b.store().detect_near_duplicates().unwrap().len(), 2);

    // Simulate changelog pruning past Device C's cursor so Device C recovers via 410 Gone + snapshot.
    sqlx::query!(
        "UPDATE catalog_retention SET pruned_through_seq = $1 WHERE id = 1",
        resp.seq
    )
    .execute(&pool)
    .await
    .unwrap();
    let _ = dev_c.device_id;
    session_c.sync_with(local_only_sync_opts()).await.unwrap();
    assert_eq!(session_c.store().detect_near_duplicates().unwrap().len(), 2);

    // Device B removes the dismissal via DELETE /hygiene/duplicate-ignores -> re-surfaces on A & B.
    let removed = session_b
        .remove_duplicate_ignore(cross_flac_id, cross_mp3_id)
        .await
        .unwrap();
    assert!(removed.removed);
    assert_eq!(session_b.store().detect_near_duplicates().unwrap().len(), 3);

    session_a.sync_with(local_only_sync_opts()).await.unwrap();
    assert_eq!(session_a.store().detect_near_duplicates().unwrap().len(), 3);
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn e2e_multi_device_consolidation_merges_memberships_tags_personal_fields_and_trashes_reversibly(
    pool: PgPool,
) {
    let base_url = spawn_test_server(pool.clone(), "consolidate-secret").await;
    let creds: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::new());
    let discovery: Arc<dyn DeviceDiscovery> = Arc::new(MemoryDeviceDiscovery::new());

    let tmp_a = TempDir::new().unwrap();
    let lib_a = tmp_a.path().join("lib-a");
    let store_a = LocalStore::open(tmp_a.path().join("a.db")).unwrap();

    let tmp_b = TempDir::new().unwrap();
    let lib_b = tmp_b.path().join("lib-b");
    let store_b = LocalStore::open(tmp_b.path().join("b.db")).unwrap();

    let (session_a, dev_a) = SyncSession::init_with(
        store_a,
        Arc::clone(&creds),
        InitOptions {
            server_url: &base_url,
            name: "desktop-a",
            platform: "linux",
            bootstrap_secret: "consolidate-secret",
            library_root: &lib_a,
        },
        test_session_adapters(Arc::clone(&discovery)),
    )
    .await
    .unwrap();
    let (session_b, dev_b) = SyncSession::init_with(
        store_b,
        Arc::clone(&creds),
        InitOptions {
            server_url: &base_url,
            name: "laptop-b",
            platform: "linux",
            bootstrap_secret: "consolidate-secret",
            library_root: &lib_b,
        },
        test_session_adapters(Arc::clone(&discovery)),
    )
    .await
    .unwrap();

    let p2p_opts = ServeOptions {
        bind_addr: "127.0.0.1:0".parse().unwrap(),
        advertise_addr: None,
        enable_mdns: true,
        register_tailscale_fallback: false,
    };
    let _serve_a = session_a
        .start_serve_session(p2p_opts.clone())
        .await
        .unwrap();
    let _serve_b = session_b.start_serve_session(p2p_opts).await.unwrap();

    // Device B creates the MP3 copy first so it has an earlier date_added, with richer tags + cover art.
    let drop_path_b_roadtrip = lib_b.join("Roadtrip").join("Horizon.mp3");
    let drop_path_b_shared = lib_b.join("Shared").join("Horizon.mp3");
    copy_fixture_with_tags(
        &lib_b,
        "sample.mp3",
        &drop_path_b_roadtrip,
        Some("Horizon"),
        Some("Star Band"),
    );
    fs::create_dir_all(lib_b.join("Shared")).unwrap();
    fs::copy(&drop_path_b_roadtrip, &drop_path_b_shared).unwrap();

    session_b.sync_with(local_only_sync_opts()).await.unwrap();

    let drop_track = session_b
        .store()
        .list_tracks()
        .unwrap()
        .into_iter()
        .find(|t| t.canonical_filename == "Horizon.mp3")
        .unwrap();
    let drop_id = drop_track.track_id;

    let art_bytes = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4];
    let art_hash = format!("{:x}", sha2::Sha256::digest(&art_bytes));
    let cover_art = CoverArtData {
        art_hash,
        mime_type: "image/png".to_string(),
        bytes: art_bytes,
    };
    session_b
        .update_track_tags(
            drop_id,
            &[
                ("album", Some("Sky LP")),
                ("genre", Some("Ambient")),
                ("year", Some("2023")),
                ("cover_art_hash", Some(&cover_art.art_hash)),
                ("rating", Some("5")),
                ("notes", Some("MP3 portable copy")),
            ],
            Some(&cover_art),
        )
        .unwrap();
    session_b.sync_with(local_only_sync_opts()).await.unwrap();

    // Device A adds the FLAC copy later (later date_added), missing album/genre/year/cover_art.
    tokio::time::sleep(Duration::from_millis(20)).await;
    let kept_path_a_fav = lib_a.join("Favorites").join("Horizon.flac");
    let kept_path_a_shared = lib_a.join("Shared").join("Horizon.flac");
    copy_fixture_with_tags(
        &lib_a,
        "sample.flac",
        &kept_path_a_fav,
        Some("Horizon"),
        Some("Star Band"),
    );
    fs::create_dir_all(lib_a.join("Shared")).unwrap();
    fs::copy(&kept_path_a_fav, &kept_path_a_shared).unwrap();

    session_a.sync_with(local_only_sync_opts()).await.unwrap();
    let kept_track = session_a
        .store()
        .list_tracks()
        .unwrap()
        .into_iter()
        .find(|t| t.canonical_filename == "Horizon.flac")
        .unwrap();
    let kept_id = kept_track.track_id;
    assert!(drop_track.date_added < kept_track.date_added);

    session_a
        .update_track_tags(
            kept_id,
            &[("rating", Some("3")), ("notes", Some("Lossless master"))],
            None,
        )
        .unwrap();
    session_a.sync_with(local_only_sync_opts()).await.unwrap();
    session_b.sync_with(local_only_sync_opts()).await.unwrap();

    // Register P2P endpoints for Phase 5 blob transfer if needed, then verify duplicate group on A.
    let _ = (dev_a.device_id, dev_b.device_id);
    let summary_a_before = session_a.store().query_hygiene_summary().unwrap();
    assert_eq!(summary_a_before.duplicate_groups.len(), 1);
    assert_eq!(summary_a_before.duplicate_groups[0].tracks.len(), 2);

    // Consolidate & Keep Selected (keep FLAC, drop MP3) on Device A.
    let resp = session_a
        .consolidate_duplicates(kept_id, &[drop_id])
        .await
        .unwrap();
    assert_eq!(resp.kept_track.track_id, kept_id);
    assert_eq!(resp.tombstoned_track_ids, vec![drop_id]);

    // Verify kept track on Device A disk: placed into Roadtrip, backfilled embedded tags written!
    let kept_a_roadtrip = lib_a.join("Roadtrip").join("Horizon.flac");
    assert!(kept_a_roadtrip.exists());
    assert!(kept_path_a_fav.exists());
    assert!(kept_path_a_shared.exists());
    let inspected_a = inspect_audio_file(&kept_a_roadtrip).unwrap();
    assert_eq!(inspected_a.tags.album.as_deref(), Some("Sky LP"));
    assert_eq!(inspected_a.tags.genre.as_deref(), Some("Ambient"));
    assert_eq!(inspected_a.tags.year.as_deref(), Some("2023"));
    assert_eq!(
        inspected_a
            .tags
            .cover_art
            .as_ref()
            .map(|c| c.art_hash.as_str()),
        Some(cover_art.art_hash.as_str())
    );

    // Verify personal fields & earliest date_added on Device A.
    let kept_a_after = session_a
        .store()
        .list_tracks()
        .unwrap()
        .into_iter()
        .find(|t| t.track_id == kept_id)
        .unwrap();
    assert_eq!(kept_a_after.date_added, drop_track.date_added);
    let tags_a = session_a.store().list_track_tags(kept_id).unwrap();
    let tag_val = |name: &str| {
        tags_a
            .iter()
            .find(|t| t.field_name == name)
            .and_then(|t| t.field_value.clone())
    };
    assert_eq!(tag_val("rating").as_deref(), Some("5"));
    assert_eq!(
        tag_val("notes").as_deref(),
        Some("Lossless master\nMP3 portable copy")
    );

    // Dropped MP3 is quarantined into Device A's .lomus/trash/ and removed from Playlists.
    assert!(!lib_a.join("Roadtrip").join("Horizon.mp3").exists());
    assert!(!lib_a.join("Shared").join("Horizon.mp3").exists());
    let summary_a_after = session_a.store().query_hygiene_summary().unwrap();
    assert!(summary_a_after.duplicate_groups.is_empty());
    assert_eq!(summary_a_after.trash_entries.len(), 1);
    assert_eq!(summary_a_after.trash_entries[0].track_id, drop_id);
    assert!(
        lib_a
            .join(&summary_a_after.trash_entries[0].trash_relative_path)
            .exists()
    );

    // Device B syncs and converges: dropped MP3 trashed, kept FLAC placed into Roadtrip with backfilled tags.
    session_b.sync_with(local_only_sync_opts()).await.unwrap();
    assert!(!drop_path_b_roadtrip.exists());
    assert!(!drop_path_b_shared.exists());
    let kept_b_roadtrip = lib_b.join("Roadtrip").join("Horizon.flac");
    assert!(kept_b_roadtrip.exists());
    let inspected_b = inspect_audio_file(&kept_b_roadtrip).unwrap();
    assert_eq!(inspected_b.tags.album.as_deref(), Some("Sky LP"));
    assert_eq!(inspected_b.tags.genre.as_deref(), Some("Ambient"));
    assert_eq!(inspected_b.tags.year.as_deref(), Some("2023"));

    let summary_b_after = session_b.store().query_hygiene_summary().unwrap();
    assert!(summary_b_after.duplicate_groups.is_empty());
    assert_eq!(summary_b_after.trash_entries.len(), 1);
    assert_eq!(summary_b_after.trash_entries[0].track_id, drop_id);

    // Reversibility: Device A restores the dropped track from .lomus/trash/ into ALL its playlists
    // without creating a false unresolved SyncConflict.
    let restored = session_a.restore_trashed_track(drop_id).await.unwrap();
    assert!(restored.deleted_at.is_none());
    let summary_a_restored = session_a.store().query_hygiene_summary().unwrap();
    assert!(summary_a_restored.trash_entries.is_empty());
    assert!(summary_a_restored.unresolved_conflicts.is_empty());
    assert_eq!(summary_a_restored.duplicate_groups.len(), 1);
    assert!(lib_a.join("Roadtrip").join("Horizon.mp3").exists());
    assert!(lib_a.join("Shared").join("Horizon.mp3").exists());

    // Device B syncs and also restores Horizon.mp3 from its .lomus/trash/.
    session_b.sync_with(local_only_sync_opts()).await.unwrap();
    assert!(session_b.store().list_local_trash().unwrap().is_empty());
    assert!(drop_path_b_roadtrip.exists() && drop_path_b_shared.exists());
    assert_eq!(
        session_b.store().detect_duplicate_groups().unwrap().len(),
        1
    );

    // Re-consolidate and verify 30-day trash expiry purges the quarantined file cleanly.
    session_a
        .consolidate_duplicates(kept_id, &[drop_id])
        .await
        .unwrap();
    let trash_entry = session_a
        .store()
        .get_local_trash_for_track(drop_id)
        .unwrap()
        .unwrap();
    let trash_file_a = lib_a.join(&trash_entry.trash_relative_path);
    assert!(trash_file_a.exists());
    let purged = session_a
        .store()
        .purge_local_trash(
            &lib_a,
            &RealFsOps,
            trash_entry.trashed_at + chrono::Duration::days(31),
        )
        .unwrap();
    assert_eq!(purged, 1);
    assert!(!trash_file_a.exists());
    assert!(session_a.store().list_local_trash().unwrap().is_empty());
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn e2e_multi_device_missing_tag_audits_classify_tiers_without_blocking_sync(pool: PgPool) {
    let base_url = spawn_test_server(pool.clone(), "audit-secret").await;
    let creds: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::new());
    let discovery: Arc<dyn DeviceDiscovery> = Arc::new(MemoryDeviceDiscovery::new());

    let tmp_a = TempDir::new().unwrap();
    let lib_a = tmp_a.path().join("lib-a");
    let store_a = LocalStore::open(tmp_a.path().join("a.db")).unwrap();

    let tmp_b = TempDir::new().unwrap();
    let lib_b = tmp_b.path().join("lib-b");
    let store_b = LocalStore::open(tmp_b.path().join("b.db")).unwrap();

    let (session_a, _) = SyncSession::init_with(
        store_a,
        Arc::clone(&creds),
        InitOptions {
            server_url: &base_url,
            name: "desktop-a",
            platform: "linux",
            bootstrap_secret: "audit-secret",
            library_root: &lib_a,
        },
        test_session_adapters(Arc::clone(&discovery)),
    )
    .await
    .unwrap();
    let (session_b, _) = SyncSession::init_with(
        store_b,
        Arc::clone(&creds),
        InitOptions {
            server_url: &base_url,
            name: "laptop-b",
            platform: "linux",
            bootstrap_secret: "audit-secret",
            library_root: &lib_b,
        },
        test_session_adapters(Arc::clone(&discovery)),
    )
    .await
    .unwrap();

    let p2p_opts = ServeOptions {
        bind_addr: "127.0.0.1:0".parse().unwrap(),
        advertise_addr: None,
        enable_mdns: true,
        register_tailscale_fallback: false,
    };
    let _serve_a = session_a.start_serve_session(p2p_opts).await.unwrap();

    // 1) Missing Core Tags (no title/artist)
    copy_fixture_with_tags(
        &lib_a,
        "sample.flac",
        &lib_a.join("Inbox").join("untagged.flac"),
        None,
        None,
    );
    // 2) Incomplete Metadata (title & artist present, album/genre/year/cover_art missing)
    copy_fixture_with_tags(
        &lib_a,
        "sample.mp3",
        &lib_a.join("Inbox").join("partial.mp3"),
        Some("Partial Tune"),
        Some("Some Artist"),
    );
    // 3) Complete track (needs extra metadata + cover art)
    copy_fixture_with_tags(
        &lib_a,
        "sample.m4a",
        &lib_a.join("Inbox").join("complete.m4a"),
        Some("Full Tune"),
        Some("Full Artist"),
    );

    let sync_a = session_a.sync_with(local_only_sync_opts()).await.unwrap();
    assert!(sync_a.pushed_mutations > 0);

    let complete_id = session_a
        .store()
        .list_tracks()
        .unwrap()
        .into_iter()
        .find(|t| t.canonical_filename == "complete.m4a")
        .unwrap()
        .track_id;
    let partial_id = session_a
        .store()
        .list_tracks()
        .unwrap()
        .into_iter()
        .find(|t| t.canonical_filename == "partial.mp3")
        .unwrap()
        .track_id;
    let untagged_id = session_a
        .store()
        .list_tracks()
        .unwrap()
        .into_iter()
        .find(|t| t.canonical_filename == "untagged.flac")
        .unwrap()
        .track_id;

    let art_bytes = vec![0x89, 0x50, 0x4E, 0x47, 7, 8, 9];
    let art = CoverArtData {
        art_hash: format!("{:x}", sha2::Sha256::digest(&art_bytes)),
        mime_type: "image/png".to_string(),
        bytes: art_bytes,
    };
    session_a
        .update_track_tags(
            complete_id,
            &[
                ("album", Some("Complete Album")),
                ("genre", Some("Indie")),
                ("year", Some("2025")),
                ("cover_art_hash", Some(&art.art_hash)),
            ],
            Some(&art),
        )
        .unwrap();
    session_a.sync_with(local_only_sync_opts()).await.unwrap();

    // Device B syncs without ever blocking on missing core tags or incomplete metadata.
    session_b.sync_with(local_only_sync_opts()).await.unwrap();
    assert!(lib_b.join("Inbox").join("untagged.flac").exists());
    assert!(lib_b.join("Inbox").join("partial.mp3").exists());
    assert!(lib_b.join("Inbox").join("complete.m4a").exists());

    for summary in [
        session_a.store().query_hygiene_summary().unwrap(),
        session_b.store().query_hygiene_summary().unwrap(),
    ] {
        assert_eq!(summary.missing_tags.missing_core_tags.len(), 1);
        assert_eq!(
            summary.missing_tags.missing_core_tags[0].track_id,
            untagged_id
        );
        assert_eq!(
            summary.missing_tags.missing_core_tags[0].tier,
            MissingTagTier::MissingCoreTags
        );
        assert_eq!(
            summary.missing_tags.missing_core_tags[0].missing_core_fields,
            vec![MissingTagField::Title, MissingTagField::Artist]
        );

        assert_eq!(summary.missing_tags.incomplete_metadata.len(), 1);
        assert_eq!(
            summary.missing_tags.incomplete_metadata[0].track_id,
            partial_id
        );
        assert_eq!(
            summary.missing_tags.incomplete_metadata[0].tier,
            MissingTagTier::IncompleteMetadata
        );
        assert_eq!(
            summary.missing_tags.incomplete_metadata[0].missing_metadata_fields,
            vec![
                MissingTagField::Album,
                MissingTagField::Genre,
                MissingTagField::Year,
                MissingTagField::CoverArt,
            ]
        );
    }

    // Device B completes metadata on partial.mp3 and syncs -> incomplete_metadata clears on both.
    session_b
        .update_track_tags(
            partial_id,
            &[
                ("album", Some("Filled LP")),
                ("genre", Some("Pop")),
                ("year", Some("2024")),
                ("cover_art_hash", Some(&art.art_hash)),
            ],
            Some(&art),
        )
        .unwrap();
    session_b.sync_with(local_only_sync_opts()).await.unwrap();
    session_a.sync_with(local_only_sync_opts()).await.unwrap();

    assert!(
        session_a
            .store()
            .audit_missing_tags()
            .unwrap()
            .incomplete_metadata
            .is_empty()
    );
    assert!(
        session_b
            .store()
            .audit_missing_tags()
            .unwrap()
            .incomplete_metadata
            .is_empty()
    );
}
