mod common;

use chrono::Utc;
use common::*;
use lomus_core::{
    ConflictKind, InitOptions, LocalStore, MemoryCredentialStore, MemoryDeviceDiscovery, RealFsOps,
    init_device, scan_library, sync_device_with_options, update_track_tags,
};
use sqlx::PgPool;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tempfile::TempDir;

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn e2e_multi_device_edit_wins_over_delete_resurrects_on_tag_filename_and_membership(
    pool: PgPool,
) {
    let r2_cfg = load_rustfs_r2_config();
    let base_url = spawn_test_server_with_r2(pool.clone(), "e2e-res-secret", Some(r2_cfg)).await;
    let tmp = TempDir::new().unwrap();
    let creds = MemoryCredentialStore::new();
    let discovery = MemoryDeviceDiscovery::new();

    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();

    init_device(
        &store_a,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "dev-a",
            platform: "linux",
            bootstrap_secret: "e2e-res-secret",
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
            name: "dev-b",
            platform: "linux",
            bootstrap_secret: "e2e-res-secret",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();

    // Seed two tracks on Device A and sync to Device B.
    write_sample_flac_with_md5(&lib_a.join("Mix").join("alpha.flac"), [0x11; 16]);
    write_sample_flac_with_md5(&lib_a.join("Mix").join("beta.flac"), [0x22; 16]);
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    // Final ack pull on A & B so server-side last_pulled_seq advances to max_seq.
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    assert!(lib_b.join("Mix").join("alpha.flac").exists());
    assert!(lib_b.join("Mix").join("beta.flac").exists());

    let alpha_id = store_b
        .list_tracks()
        .unwrap()
        .into_iter()
        .find(|t| t.canonical_filename == "alpha.flac")
        .unwrap()
        .track_id;
    let beta_id = store_b
        .list_tracks()
        .unwrap()
        .into_iter()
        .find(|t| t.canonical_filename == "beta.flac")
        .unwrap()
        .track_id;

    // Device A deletes both files locally and syncs (tombstoning both memberships & tracks).
    fs::remove_file(lib_a.join("Mix").join("alpha.flac")).unwrap();
    fs::remove_file(lib_a.join("Mix").join("beta.flac")).unwrap();
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    // Offline Device B makes concurrent unseen edits:
    // 1) Tag edit on alpha.flac (genre = "Ambient")
    // 2) Adds beta.flac into a new Playlist "Roadtrip"
    update_track_tags(
        &store_b,
        alpha_id,
        &[("genre", Some("Ambient"))],
        None,
        &RealFsOps,
    )
    .unwrap();
    write_sample_flac_with_md5(&lib_b.join("Roadtrip").join("beta.flac"), [0x22; 16]);
    scan_library(&store_b, &lib_b).unwrap();

    // Device B syncs: edits win over delete, resurrecting alpha & beta!
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    // Final ack pull on A & B so server-side last_pulled_seq advances to max_seq.
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    assert!(lib_b.join("Mix").join("alpha.flac").exists());
    assert!(lib_b.join("Roadtrip").join("beta.flac").exists());
    assert!(store_b.list_local_trash().unwrap().is_empty());

    // Device A syncs and receives the resurrected tracks + visible Resurrection conflict notices.
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    assert!(lib_a.join("Mix").join("alpha.flac").exists());
    assert!(lib_a.join("Roadtrip").join("beta.flac").exists());
    let conflicts_a = store_a.list_sync_conflicts(false).unwrap();
    assert!(
        conflicts_a
            .iter()
            .any(|c| c.conflict_kind == ConflictKind::Resurrection && c.track_id == Some(alpha_id))
    );
    assert!(
        conflicts_a
            .iter()
            .any(|c| c.conflict_kind == ConflictKind::Resurrection && c.track_id == Some(beta_id))
    );
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn e2e_non_last_vs_last_membership_removal_trash_lock_deferral_and_30_day_purge(
    pool: PgPool,
) {
    let r2_cfg = load_rustfs_r2_config();
    let base_url = spawn_test_server_with_r2(pool.clone(), "e2e-trash-secret", Some(r2_cfg)).await;
    let tmp = TempDir::new().unwrap();
    let creds = MemoryCredentialStore::new();
    let discovery = MemoryDeviceDiscovery::new();

    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();

    init_device(
        &store_a,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "dev-a",
            platform: "linux",
            bootstrap_secret: "e2e-trash-secret",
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
            name: "dev-b",
            platform: "linux",
            bootstrap_secret: "e2e-trash-secret",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();

    // Seed same track in two Playlists on Device A and sync to Device B.
    write_sample_flac_with_md5(&lib_a.join("Bollywood").join("shared.flac"), [0x33; 16]);
    write_sample_flac_with_md5(&lib_a.join("Rock").join("shared.flac"), [0x33; 16]);
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    // Final ack pull on A & B so server-side last_pulled_seq advances to max_seq.
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    assert!(lib_b.join("Bollywood").join("shared.flac").exists());
    assert!(lib_b.join("Rock").join("shared.flac").exists());

    // 1. Remove non-last membership (Bollywood): deletes ONLY Bollywood/shared.flac on Device B.
    fs::remove_file(lib_a.join("Bollywood").join("shared.flac")).unwrap();
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    // Final ack pull on A & B so server-side last_pulled_seq advances to max_seq.
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    assert!(!lib_b.join("Bollywood").join("shared.flac").exists());
    assert!(lib_b.join("Rock").join("shared.flac").exists());
    assert!(store_b.list_local_trash().unwrap().is_empty());

    // 2. Remove last membership (Rock) while Device B's file is locked by player:
    //    defers to pending_fs_ops, then moves to .lomus/trash/ on unlock.
    fs::remove_file(lib_a.join("Rock").join("shared.flac")).unwrap();
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    let locked = Arc::new(AtomicBool::new(true));
    let lock_fs = LockableFsOps {
        locked_substr: "shared.flac".to_string(),
        locked: locked.clone(),
    };
    let locked_summary =
        sync_device_with_options(&store_b, &creds, test_sync_options(&lock_fs, &discovery))
            .await
            .unwrap();
    assert!(locked_summary.deferred_fs_ops >= 1);
    assert!(lib_b.join("Rock").join("shared.flac").exists());
    assert!(!store_b.list_pending_fs_ops().unwrap().is_empty());

    // Unlock and sync again: file moves to .lomus/trash/ and Local Scan ignores it.
    locked.store(false, Ordering::SeqCst);
    let unlocked_summary =
        sync_device_with_options(&store_b, &creds, test_sync_options(&lock_fs, &discovery))
            .await
            .unwrap();
    assert!(unlocked_summary.drained_fs_ops >= 1);
    assert!(!lib_b.join("Rock").join("shared.flac").exists());
    assert!(store_b.list_pending_fs_ops().unwrap().is_empty());

    let trash_entries = store_b.list_local_trash().unwrap();
    assert_eq!(trash_entries.len(), 1);
    let trash_abs = lib_b.join(&trash_entries[0].trash_relative_path);
    assert!(trash_abs.exists());

    // Local Scan must ignore .lomus/trash/.
    let rescan = scan_library(&store_b, &lib_b).unwrap();
    assert_eq!(rescan.scanned_files, 0);

    // 30-day purge lifecycle: retained before 30 days, purged after 30 days.
    let future_early = trash_entries[0].trashed_at + chrono::Duration::days(20);
    assert_eq!(
        store_b
            .purge_local_trash(&lib_b, &RealFsOps, future_early)
            .unwrap(),
        0
    );
    assert!(trash_abs.exists());

    let future_expired = trash_entries[0].trashed_at + chrono::Duration::days(31);
    assert_eq!(
        store_b
            .purge_local_trash(&lib_b, &RealFsOps, future_expired)
            .unwrap(),
        1
    );
    assert!(!trash_abs.exists());
    assert!(store_b.list_local_trash().unwrap().is_empty());
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn e2e_resurrection_redownload_after_trash_purge_and_multi_playlist_trash_lock_safety(
    pool: PgPool,
) {
    let r2_cfg = load_rustfs_r2_config();
    let base_url = spawn_test_server_with_r2(pool.clone(), "redown-secret", Some(r2_cfg)).await;
    let tmp = TempDir::new().unwrap();
    let creds = MemoryCredentialStore::new();
    let discovery = MemoryDeviceDiscovery::new();
    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();

    for (st, name, lib) in [(&store_a, "dev-a", &lib_a), (&store_b, "dev-b", &lib_b)] {
        init_device(
            st,
            &creds,
            InitOptions {
                server_url: &base_url,
                name,
                platform: "linux",
                bootstrap_secret: "redown-secret",
                library_root: lib,
            },
        )
        .await
        .unwrap();
    }

    write_sample_flac_with_md5(&lib_a.join("Mix").join("phoenix.flac"), [0x91; 16]);
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    let phoenix_id = store_a
        .list_tracks()
        .unwrap()
        .into_iter()
        .find(|t| t.canonical_filename == "phoenix.flac")
        .unwrap()
        .track_id;

    // Device A tombstones phoenix.flac; Device B moves it to .lomus/trash/ and then 30-day purges it!
    fs::remove_file(lib_a.join("Mix").join("phoenix.flac")).unwrap();
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    assert_eq!(store_b.list_local_trash().unwrap().len(), 1);
    store_b
        .purge_local_trash(&lib_b, &RealFsOps, Utc::now() + chrono::Duration::days(31))
        .unwrap();
    assert!(store_b.list_local_trash().unwrap().is_empty());

    // Device C joins WHILE phoenix.flac is tombstoned (missed init_device 'pending' rows!).
    let lib_c = tmp.path().join("lib_c");
    let store_c = LocalStore::open(tmp.path().join("c.db")).unwrap();
    init_device(
        &store_c,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "dev-c",
            platform: "linux",
            bootstrap_secret: "redown-secret",
            library_root: &lib_c,
        },
    )
    .await
    .unwrap();

    // Device A brings back phoenix.flac locally (resurrecting via Track upsert / membership).
    write_sample_flac_with_md5(&lib_a.join("Mix").join("phoenix.flac"), [0x91; 16]);
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    // Device A syncs again (if needed) to stage R2 for B and C, then B and C both re-download it!
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_c, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    assert!(
        lib_b.join("Mix").join("phoenix.flac").exists(),
        "previously delivered device whose trash purged must re-download after resurrection"
    );
    assert!(
        lib_c.join("Mix").join("phoenix.flac").exists(),
        "device initialized while track was tombstoned must receive blob_delivery on resurrection"
    );

    // Verify multi-playlist trash safety when first copy is locked:
    write_sample_flac_with_md5(&lib_a.join("Extras").join("phoenix.flac"), [0x91; 16]);
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    assert!(lib_b.join("Mix").join("phoenix.flac").exists());
    assert!(lib_b.join("Extras").join("phoenix.flac").exists());

    // Tombstone both memberships on Device A.
    fs::remove_file(lib_a.join("Mix").join("phoenix.flac")).unwrap();
    fs::remove_file(lib_a.join("Extras").join("phoenix.flac")).unwrap();
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    // Lock "Mix/phoenix.flac" on Device B while "Extras/phoenix.flac" is unlocked!
    let locked = Arc::new(AtomicBool::new(true));
    let lock_fs = LockableFsOps {
        locked_substr: "Mix/phoenix.flac".to_string(),
        locked: locked.clone(),
    };
    let b_locked_sync =
        sync_device_with_options(&store_b, &creds, test_sync_options(&lock_fs, &discovery))
            .await
            .unwrap();
    assert!(b_locked_sync.deferred_fs_ops >= 1);
    assert!(lib_b.join("Mix").join("phoenix.flac").exists());
    assert!(!lib_b.join("Extras").join("phoenix.flac").exists());
    assert_eq!(
        store_b.list_local_trash().unwrap().len(),
        1,
        "unlocked second copy must move to .lomus/trash/ instead of being deleted when first copy is locked"
    );

    // Unlock Mix/phoenix.flac and sync: deferred MoveToTrash deletes duplicate Mix/phoenix.flac safely.
    locked.store(false, Ordering::SeqCst);
    let b_unlocked_sync =
        sync_device_with_options(&store_b, &creds, test_sync_options(&lock_fs, &discovery))
            .await
            .unwrap();
    assert!(b_unlocked_sync.drained_fs_ops >= 1);
    assert!(!lib_b.join("Mix").join("phoenix.flac").exists());
    assert_eq!(store_b.list_local_trash().unwrap().len(), 1);
    let _ = phoenix_id;
}

#[ignore = "requires local user music library outside workspace"]
#[sqlx::test(migrations = "../../migrations/postgres")]
async fn e2e_real_music_library_tombstone_resurrection_and_snapshot_fallback(pool: PgPool) {
    let music_root = PathBuf::from("/home/owaiss/Music/Owaiss Music");
    assert!(
        music_root.exists(),
        "expected user music library at {}",
        music_root.display()
    );

    let r2_cfg = load_rustfs_r2_config();
    let base_url = spawn_test_server_with_r2(pool.clone(), "real-music-secret", Some(r2_cfg)).await;
    let tmp = TempDir::new().unwrap();
    let creds = MemoryCredentialStore::new();
    let discovery = MemoryDeviceDiscovery::new();

    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    let lib_c = tmp.path().join("lib_c");
    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let store_c = LocalStore::open(tmp.path().join("c.db")).unwrap();

    for (store, name, lib) in [
        (&store_a, "dev-a", &lib_a),
        (&store_b, "dev-b", &lib_b),
        (&store_c, "dev-c", &lib_c),
    ] {
        init_device(
            store,
            &creds,
            InitOptions {
                server_url: &base_url,
                name,
                platform: "linux",
                bootstrap_secret: "real-music-secret",
                library_root: lib,
            },
        )
        .await
        .unwrap();
    }

    let copy_real = |src_playlist: &str, src_file: &str, dst_playlist: &str, dst_file: &str| {
        let src = music_root.join(src_playlist).join(src_file);
        let dst = lib_a.join(dst_playlist).join(dst_file);
        fs::create_dir_all(dst.parent().unwrap()).unwrap();
        fs::copy(&src, &dst).unwrap();
    };

    // Real multi-MB FLACs from the user's playlists:
    // 1) Next Shuffle track placed in both "Next Shuffle" and "Bollywood stuff"
    copy_real(
        "Next Shuffle",
        "01 - Loi - Blinding Lights.flac",
        "Next Shuffle",
        "01 - Loi - Blinding Lights.flac",
    );
    copy_real(
        "Next Shuffle",
        "01 - Loi - Blinding Lights.flac",
        "Bollywood stuff",
        "01 - Loi - Blinding Lights.flac",
    );
    // 2) Rock and Metal track
    copy_real(
        "Rock and Metal",
        "blink-182 - What's My Age Again_.flac",
        "Rock and Metal",
        "blink-182 - What's My Age Again_.flac",
    );
    // 3) Bollywood stuff track
    copy_real(
        "Bollywood stuff",
        "Anuv Jain - Husn.flac",
        "Bollywood stuff",
        "Anuv Jain - Husn.flac",
    );

    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_c, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    // Non-last membership deletion: remove Blinding Lights from Bollywood stuff only.
    fs::remove_file(
        lib_a
            .join("Bollywood stuff")
            .join("01 - Loi - Blinding Lights.flac"),
    )
    .unwrap();
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    assert!(
        !lib_b
            .join("Bollywood stuff")
            .join("01 - Loi - Blinding Lights.flac")
            .exists()
    );
    assert!(
        lib_b
            .join("Next Shuffle")
            .join("01 - Loi - Blinding Lights.flac")
            .exists()
    );
    assert!(store_b.list_local_trash().unwrap().is_empty());

    // Edit-wins-over-delete resurrection on blink-182 track:
    let blink_id = store_b
        .list_tracks()
        .unwrap()
        .into_iter()
        .find(|t| t.canonical_filename == "blink-182 - What's My Age Again_.flac")
        .unwrap()
        .track_id;
    fs::remove_file(
        lib_a
            .join("Rock and Metal")
            .join("blink-182 - What's My Age Again_.flac"),
    )
    .unwrap();
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    update_track_tags(
        &store_b,
        blink_id,
        &[("genre", Some("Pop Punk"))],
        None,
        &RealFsOps,
    )
    .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    assert!(
        lib_a
            .join("Rock and Metal")
            .join("blink-182 - What's My Age Again_.flac")
            .exists()
    );
    assert!(
        store_a
            .list_sync_conflicts(false)
            .unwrap()
            .iter()
            .any(|c| c.conflict_kind == ConflictKind::Resurrection && c.track_id == Some(blink_id))
    );

    // Last-membership deletion on Husn + >30-day changelog pruning + 410 Gone snapshot fallback on Device C:
    fs::remove_file(lib_a.join("Bollywood stuff").join("Anuv Jain - Husn.flac")).unwrap();
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_b, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    assert_eq!(store_b.list_local_trash().unwrap().len(), 1);
    assert!(
        !lib_b
            .join("Bollywood stuff")
            .join("Anuv Jain - Husn.flac")
            .exists()
    );

    let dev_c_id = store_c.get_device_id().unwrap().unwrap();
    let max_seq: i64 = sqlx::query_scalar!("SELECT COALESCE(MAX(seq), 0) FROM catalog_changelog")
        .fetch_one(&pool)
        .await
        .unwrap()
        .unwrap_or(0);
    sqlx::query!(
        "UPDATE device_sync_state SET last_sync_at = now() - interval '40 days' WHERE device_id = $1",
        dev_c_id
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query!(
        "UPDATE devices SET created_at = now() - interval '40 days' WHERE device_id = $1",
        dev_c_id
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query!(
        "UPDATE catalog_changelog SET created_at = now() - interval '35 days' WHERE seq <= $1",
        max_seq
    )
    .execute(&pool)
    .await
    .unwrap();

    let dev_a_id = store_a.get_device_id().unwrap().unwrap();
    let token_a = lomus_core::CredentialStore::load_token(&creds, dev_a_id)
        .unwrap()
        .unwrap();
    reqwest::Client::new()
        .post(format!("{base_url}/catalog/prune"))
        .bearer_auth(&token_a)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    let c_sync =
        sync_device_with_options(&store_c, &creds, test_sync_options(&RealFsOps, &discovery))
            .await
            .unwrap();
    assert!(c_sync.last_pulled_seq >= max_seq);
    assert!(
        !lib_c
            .join("Bollywood stuff")
            .join("Anuv Jain - Husn.flac")
            .exists()
    );
    assert_eq!(store_c.list_local_trash().unwrap().len(), 1);
    assert!(
        lib_c
            .join("Rock and Metal")
            .join("blink-182 - What's My Age Again_.flac")
            .exists()
    );
}
