use lomus_core::{
    DuplicateMatchReason, EmbeddedTags, InitOptions, LocalStore, MemoryCredentialStore,
    MemoryDeviceDiscovery, RealFsOps, SyncMode, SyncOptions, ignore_duplicate_pair, init_device,
    inspect_audio_file, remove_duplicate_ignore, sync_device_with_options, update_track_tags,
    write_tags_to_temp_and_verify,
};
use lomus_server::{ServerConfig, router};
use sqlx::PgPool;
use std::fs;
use std::path::{Path, PathBuf};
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

fn test_sync_opts(discovery: &MemoryDeviceDiscovery) -> SyncOptions<'_> {
    SyncOptions {
        fs_ops: &RealFsOps,
        discovery,
        discovery_timeout: Duration::from_millis(50),
        sync_mode: Some(SyncMode::LocalOnly),
        ..SyncOptions::default()
    }
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn multi_device_detects_cross_and_same_format_stem_fallback_and_syncs_duplicate_ignores(
    pool: PgPool,
) {
    let base_url = spawn_test_server(pool.clone(), "hygiene-secret").await;
    let tmp = TempDir::new().unwrap();
    let creds = MemoryCredentialStore::new();
    let discovery = MemoryDeviceDiscovery::new();

    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    let lib_c = tmp.path().join("lib_c");
    fs::create_dir_all(&lib_a).unwrap();
    fs::create_dir_all(&lib_b).unwrap();
    fs::create_dir_all(&lib_c).unwrap();

    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let store_c = LocalStore::open(tmp.path().join("c.db")).unwrap();

    init_device(
        &store_a,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "desktop-a",
            platform: "linux",
            bootstrap_secret: "hygiene-secret",
            library_root: &lib_a,
        },
    )
    .await
    .unwrap();
    init_device(
        &store_b,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "android-b",
            platform: "android",
            bootstrap_secret: "hygiene-secret",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();
    let dev_c = init_device(
        &store_c,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "laptop-c",
            platform: "linux",
            bootstrap_secret: "hygiene-secret",
            library_root: &lib_c,
        },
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

    sync_device_with_options(&store_a, &creds, test_sync_opts(&discovery))
        .await
        .unwrap();

    let tracks_a = store_a.list_tracks().unwrap();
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
    update_track_tags(
        &store_a,
        same_a_id,
        &[("title", Some("Solar Echo")), ("artist", Some("Orbital"))],
        None,
        &RealFsOps,
    )
    .unwrap();
    update_track_tags(
        &store_a,
        same_b_id,
        &[("title", Some("solar echo")), ("artist", Some("ORBITAL"))],
        None,
        &RealFsOps,
    )
    .unwrap();

    sync_device_with_options(&store_a, &creds, test_sync_opts(&discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_opts(&discovery))
        .await
        .unwrap();

    // Both Device A and Device B detect all three near-duplicate pairs.
    for store in [&store_a, &store_b] {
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
    let resp = ignore_duplicate_pair(&store_a, &creds, cross_mp3_id, cross_flac_id)
        .await
        .unwrap();
    assert_eq!(resp.ignore.track_a_id, cross_flac_id.min(cross_mp3_id));
    assert_eq!(resp.ignore.track_b_id, cross_flac_id.max(cross_mp3_id));

    // Device A immediately hides the ignored pair.
    assert_eq!(store_a.detect_near_duplicates().unwrap().len(), 2);

    // Device B syncs via deltas and also hides the ignored pair.
    sync_device_with_options(&store_b, &creds, test_sync_opts(&discovery))
        .await
        .unwrap();
    assert_eq!(store_b.detect_near_duplicates().unwrap().len(), 2);

    // Simulate changelog pruning past Device C's cursor so Device C recovers via 410 Gone + snapshot.
    sqlx::query!(
        "UPDATE catalog_retention SET pruned_through_seq = $1 WHERE id = 1",
        resp.seq
    )
    .execute(&pool)
    .await
    .unwrap();
    let _ = dev_c.device_id;
    sync_device_with_options(&store_c, &creds, test_sync_opts(&discovery))
        .await
        .unwrap();
    assert_eq!(store_c.detect_near_duplicates().unwrap().len(), 2);

    // Device B removes the dismissal via DELETE /hygiene/duplicate-ignores -> re-surfaces on A & B.
    let removed = remove_duplicate_ignore(&store_b, &creds, cross_flac_id, cross_mp3_id)
        .await
        .unwrap();
    assert!(removed.removed);
    assert_eq!(store_b.detect_near_duplicates().unwrap().len(), 3);

    sync_device_with_options(&store_a, &creds, test_sync_opts(&discovery))
        .await
        .unwrap();
    assert_eq!(store_a.detect_near_duplicates().unwrap().len(), 3);
}
