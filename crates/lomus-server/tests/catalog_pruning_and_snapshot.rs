mod common;

use chrono::Utc;
use common::*;
use lomus_core::{
    ApiErrorBody, CatalogDeltasResponse, CatalogEntityType, CatalogMutationsRequest,
    CatalogMutationsResponse, CatalogSnapshotResponse, InitOptions, LocalStore,
    MemoryCredentialStore, MemoryDeviceDiscovery, MutationItem, MutationOp, Playlist,
    PlaylistMembership, PruneCatalogResponse, RealFsOps, Track, TrackTag, init_device,
    sync_device_with_options,
};
use reqwest::StatusCode;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::fs;
use tempfile::TempDir;
use uuid::Uuid;

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn ack_gated_tombstones_prune_behind_min_pulled_seq_and_30_days_then_deltas_return_410_with_snapshot(
    pool: PgPool,
) {
    let base_url = spawn_test_server_with_r2(pool.clone(), "prune-secret", None).await;
    let http = reqwest::Client::new();
    let dev_a = register_device(&http, &base_url, "prune-secret", "desktop-a").await;
    let dev_b = register_device(&http, &base_url, "prune-secret", "laptop-b").await;
    let dev_c = register_device(&http, &base_url, "prune-secret", "phone-c").await;

    let t0 = Utc::now();
    let p_id = Uuid::new_v4();
    let t_live_id = Uuid::new_v4();
    let t_dead_id = Uuid::new_v4();
    let mk_track = |id: Uuid, name: &str| Track {
        track_id: id,
        codec: "flac".to_string(),
        stream_hash: hex::encode(Sha256::digest(id.as_bytes())),
        byte_size: 2048,
        duration_ms: Some(90_000),
        sample_rate_hz: Some(44_100),
        channels: Some(2),
        bit_depth: Some(16),
        canonical_filename: name.to_string(),
        filename_edited_at: t0,
        filename_edited_by: dev_a.device_id,
        blob_state: "delivered".to_string(),
        date_added: t0,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let playlist = Playlist {
        playlist_id: p_id,
        name: "Mix".to_string(),
        name_edited_at: t0,
        name_edited_by: dev_a.device_id,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let t_live = mk_track(t_live_id, "live.flac");
    let t_dead = mk_track(t_dead_id, "dead.flac");
    let m_live = PlaylistMembership {
        playlist_id: p_id,
        track_id: t_live_id,
        added_at: t0,
        added_by: dev_a.device_id,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let m_dead = PlaylistMembership {
        playlist_id: p_id,
        track_id: t_dead_id,
        added_at: t0,
        added_by: dev_a.device_id,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let live_tag = TrackTag {
        track_id: t_live_id,
        field_name: "title".to_string(),
        field_value: Some("Stay Alive".to_string()),
        edited_at: t0,
        edited_by: dev_a.device_id,
        version: 1,
    };

    http.post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![
                MutationItem {
                    entity_type: CatalogEntityType::Playlist,
                    entity_id: p_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&playlist).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Track,
                    entity_id: t_live_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&t_live).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Track,
                    entity_id: t_dead_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&t_dead).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p_id}:{t_live_id}"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&m_live).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p_id}:{t_dead_id}"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&m_dead).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: format!("{t_live_id}:title"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&live_tag).unwrap(),
                },
            ],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    // Tombstone t_dead_id's last membership.
    let del_res: CatalogMutationsResponse = http
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::PlaylistMembership,
                entity_id: format!("{p_id}:{t_dead_id}"),
                op: MutationOp::Tombstone,
                base_version: 1,
                payload: serde_json::to_value(&m_dead).unwrap(),
            }],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let tombstone_seq = del_res.batch_seq;

    // Device A & B acknowledge up to tombstone_seq, while Device C stays at 0.
    for dev in [&dev_a, &dev_b] {
        http.get(format!(
            "{base_url}/catalog/deltas?since_seq={tombstone_seq}"
        ))
        .bearer_auth(&dev.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    }

    // Even when older than 30 days, Device C (< tombstone_seq) must prevent pruning!
    sqlx::query!(
        "UPDATE tracks SET deleted_at = now() - interval '35 days' WHERE track_id = $1",
        t_dead_id
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query!(
        "UPDATE playlist_memberships SET deleted_at = now() - interval '35 days' WHERE track_id = $1",
        t_dead_id
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query!(
        "UPDATE catalog_changelog SET created_at = now() - interval '35 days' WHERE seq <= $1",
        tombstone_seq
    )
    .execute(&pool)
    .await
    .unwrap();

    let prune_blocked: PruneCatalogResponse = http
        .post(format!("{base_url}/catalog/prune"))
        .bearer_auth(&dev_a.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(prune_blocked.pruned_tombstones, 0);
    assert_eq!(prune_blocked.pruned_changelog_entries, 0);

    // Once Device C pulls through tombstone_seq, check the 30-day floor on a fresh tombstone too:
    let d_recent = http
        .get(format!(
            "{base_url}/catalog/deltas?since_seq={tombstone_seq}"
        ))
        .bearer_auth(&dev_c.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<CatalogDeltasResponse>()
        .await
        .unwrap();
    assert_eq!(d_recent.current_seq, tombstone_seq);

    // Add a recent (< 30 days) changelog entry after tombstone_seq so we verify 30-day floor retention.
    let recent_tag = TrackTag {
        track_id: t_live_id,
        field_name: "genre".to_string(),
        field_value: Some("Jazz".to_string()),
        edited_at: Utc::now(),
        edited_by: dev_a.device_id,
        version: 1,
    };
    let recent_res: CatalogMutationsResponse = http
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::TrackTag,
                entity_id: format!("{t_live_id}:genre"),
                op: MutationOp::Upsert,
                base_version: 0,
                payload: serde_json::to_value(&recent_tag).unwrap(),
            }],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let latest_seq = recent_res.batch_seq;
    for dev in [&dev_a, &dev_b, &dev_c] {
        http.get(format!("{base_url}/catalog/deltas?since_seq={latest_seq}"))
            .bearer_auth(&dev.bearer_token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
    }

    // Now prune: entries <= tombstone_seq (>30 days old) and dead track tombstone must be pruned,
    // while the recent (<30 days) entry at latest_seq must be retained!
    let prune_ok: PruneCatalogResponse = http
        .post(format!("{base_url}/catalog/prune"))
        .bearer_auth(&dev_a.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(prune_ok.pruned_tombstones >= 1);
    assert!(prune_ok.pruned_changelog_entries >= 1);
    assert_eq!(prune_ok.pruned_through_seq, tombstone_seq);

    let dead_track_exists: Option<Uuid> =
        sqlx::query_scalar!("SELECT track_id FROM tracks WHERE track_id = $1", t_dead_id)
            .fetch_optional(&pool)
            .await
            .unwrap();
    assert!(
        dead_track_exists.is_none(),
        "acked Tombstone >30 days old must be purged"
    );

    // Stale cursor behind retention floor returns 410 Gone.
    let stale_resp = http
        .get(format!("{base_url}/catalog/deltas?since_seq=0"))
        .bearer_auth(&dev_c.bearer_token)
        .send()
        .await
        .unwrap();
    assert_eq!(stale_resp.status(), StatusCode::GONE);
    let err_body: ApiErrorBody = stale_resp.json().await.unwrap();
    assert_eq!(err_body.code, "changelog_pruned");

    // Cursor at exact pruned_through_seq still succeeds and returns deltas after it.
    let edge_deltas: CatalogDeltasResponse = http
        .get(format!(
            "{base_url}/catalog/deltas?since_seq={tombstone_seq}"
        ))
        .bearer_auth(&dev_c.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(edge_deltas.deltas.len(), 1);
    assert_eq!(edge_deltas.deltas[0].seq, latest_seq);

    // Snapshot returns the full live Catalog without the purged tombstoned track.
    let snapshot: CatalogSnapshotResponse = http
        .get(format!("{base_url}/catalog/snapshot"))
        .bearer_auth(&dev_c.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(snapshot.current_seq, latest_seq);
    assert_eq!(snapshot.playlists.len(), 1);
    assert_eq!(snapshot.tracks.len(), 1);
    assert_eq!(snapshot.tracks[0].track_id, t_live_id);
    assert_eq!(snapshot.playlist_memberships.len(), 1);
    assert_eq!(snapshot.track_tags.len(), 2);
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn e2e_stale_cursor_410_gone_falls_back_to_snapshot_without_corrupting_local_state(
    pool: PgPool,
) {
    let r2_cfg = load_rustfs_r2_config();
    let base_url = spawn_test_server_with_r2(pool.clone(), "e2e-snap-secret", Some(r2_cfg)).await;
    let tmp = TempDir::new().unwrap();
    let creds = MemoryCredentialStore::new();
    let discovery = MemoryDeviceDiscovery::new();

    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    let lib_c = tmp.path().join("lib_c");
    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let store_c = LocalStore::open(tmp.path().join("c.db")).unwrap();

    let init_a = init_device(
        &store_a,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "dev-a",
            platform: "linux",
            bootstrap_secret: "e2e-snap-secret",
            library_root: &lib_a,
        },
    )
    .await
    .unwrap();
    let init_b = init_device(
        &store_b,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "dev-b",
            platform: "linux",
            bootstrap_secret: "e2e-snap-secret",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();
    let init_c = init_device(
        &store_c,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "dev-c",
            platform: "linux",
            bootstrap_secret: "e2e-snap-secret",
            library_root: &lib_c,
        },
    )
    .await
    .unwrap();

    // All 3 devices sync keep.flac and drop.flac initially.
    write_sample_flac_with_md5(&lib_a.join("Mix").join("keep.flac"), [0x44; 16]);
    write_sample_flac_with_md5(&lib_a.join("Mix").join("drop.flac"), [0x55; 16]);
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
    sync_device_with_options(&store_c, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    assert!(lib_c.join("Mix").join("keep.flac").exists());
    assert!(lib_c.join("Mix").join("drop.flac").exists());

    // Device C goes offline for >30 days; Device A deletes drop.flac and adds added_while_away.flac;
    // Device B syncs.
    fs::remove_file(lib_a.join("Mix").join("drop.flac")).unwrap();
    write_sample_flac_with_md5(&lib_a.join("Mix").join("added_while_away.flac"), [0x66; 16]);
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

    let max_seq: i64 = sqlx::query_scalar!("SELECT COALESCE(MAX(seq), 0) FROM catalog_changelog")
        .fetch_one(&pool)
        .await
        .unwrap()
        .unwrap_or(0);
    // Prune changelog past Device C's cursor (simulating >30 days offline).
    sqlx::query!(
        "UPDATE device_sync_state SET last_sync_at = now() - interval '40 days' WHERE device_id = $1",
        init_c.device_id
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query!(
        "UPDATE devices SET created_at = now() - interval '40 days' WHERE device_id = $1",
        init_c.device_id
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

    let http = reqwest::Client::new();
    let token_a = lomus_core::CredentialStore::load_token(&creds, init_a.device_id)
        .unwrap()
        .unwrap();
    let prune_res: PruneCatalogResponse = http
        .post(format!("{base_url}/catalog/prune"))
        .bearer_auth(&token_a)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(prune_res.pruned_through_seq, max_seq);
    let _ = init_b;

    // While still offline, Device C adds its own new track offline_c.flac.
    write_sample_flac_with_md5(&lib_c.join("Mix").join("offline_c.flac"), [0x77; 16]);

    // Device C reconnects: GET /catalog/deltas returns 410 Gone, sync_device falls back cleanly
    // to GET /catalog/snapshot, moves drop.flac to .lomus/trash/, downloads added_while_away.flac,
    // and pushes offline_c.flac without corrupting local state!
    let c_sync =
        sync_device_with_options(&store_c, &creds, test_sync_options(&RealFsOps, &discovery))
            .await
            .unwrap();
    assert!(c_sync.last_pulled_seq >= max_seq);
    assert!(lib_c.join("Mix").join("keep.flac").exists());
    assert!(!lib_c.join("Mix").join("drop.flac").exists());
    assert!(lib_c.join("Mix").join("added_while_away.flac").exists());
    assert!(lib_c.join("Mix").join("offline_c.flac").exists());
    assert_eq!(store_c.list_local_trash().unwrap().len(), 1);

    // Device A syncs and receives Device C's offline_c.flac.
    sync_device_with_options(&store_a, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    assert!(lib_a.join("Mix").join("offline_c.flac").exists());
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn prune_twice_preserves_tombstones_behind_offline_device_and_respects_missing_sync_state(
    pool: PgPool,
) {
    let base_url = spawn_test_server_with_r2(pool.clone(), "prune-twice-secret", None).await;
    let http = reqwest::Client::new();
    let dev_a = register_device(&http, &base_url, "prune-twice-secret", "dev-a").await;
    let dev_b = register_device(&http, &base_url, "prune-twice-secret", "dev-b").await;
    let dev_c = register_device(&http, &base_url, "prune-twice-secret", "dev-c").await;

    let now = Utc::now();
    let p_id = Uuid::new_v4();
    let t_id = Uuid::new_v4();
    let playlist = Playlist {
        playlist_id: p_id,
        name: "Archive".to_string(),
        name_edited_at: now,
        name_edited_by: dev_a.device_id,
        version: 0,
        deleted_at: None,
        deleted_by: None,
    };
    let track = Track {
        track_id: t_id,
        codec: "flac".to_string(),
        stream_hash: "prune-twice-hash".to_string(),
        byte_size: 512,
        duration_ms: Some(1000),
        sample_rate_hz: Some(44_100),
        channels: Some(2),
        bit_depth: Some(16),
        canonical_filename: "prune_target.flac".to_string(),
        filename_edited_at: now,
        filename_edited_by: dev_a.device_id,
        blob_state: "delivered".to_string(),
        date_added: now,
        version: 0,
        deleted_at: None,
        deleted_by: None,
    };
    let membership = PlaylistMembership {
        playlist_id: p_id,
        track_id: t_id,
        added_at: now,
        added_by: dev_a.device_id,
        version: 0,
        deleted_at: None,
        deleted_by: None,
    };

    let seed_resp: CatalogMutationsResponse = http
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![
                MutationItem {
                    entity_type: CatalogEntityType::Playlist,
                    entity_id: p_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&playlist).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Track,
                    entity_id: t_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&track).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p_id}:{t_id}"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&membership).unwrap(),
                },
            ],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let baseline_seq = seed_resp.batch_seq;

    // Device C syncs only up to baseline_seq and goes offline >30 days.
    let _: CatalogDeltasResponse = http
        .get(format!("{base_url}/catalog/deltas?since_seq=0"))
        .bearer_auth(&dev_c.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();

    // Device A deletes membership (creating tombstones at tombstone_seq > baseline_seq).
    let del_resp: CatalogMutationsResponse = http
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::PlaylistMembership,
                entity_id: format!("{p_id}:{t_id}"),
                op: MutationOp::Tombstone,
                base_version: 1,
                payload: serde_json::to_value(&membership).unwrap(),
            }],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let tomb_seq = del_resp.batch_seq;

    // Device A & B pull and ack through tomb_seq so only Device C remains behind at baseline_seq.
    for tok in [&dev_a.bearer_token, &dev_b.bearer_token] {
        for seq in [0, tomb_seq] {
            let _: CatalogDeltasResponse = http
                .get(format!("{base_url}/catalog/deltas?since_seq={seq}"))
                .bearer_auth(tok)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
        }
    }

    // Age tombstones & Device C >30 days so changelog entries prune behind A/B, while C stays at baseline_seq.
    sqlx::query!(
        "UPDATE playlist_memberships SET deleted_at = now() - interval '40 days' WHERE playlist_id = $1",
        p_id
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query!(
        "UPDATE tracks SET deleted_at = now() - interval '40 days' WHERE track_id = $1",
        t_id
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query!(
        "UPDATE catalog_changelog SET created_at = now() - interval '40 days' WHERE seq <= $1",
        tomb_seq
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query!(
        "UPDATE device_sync_state SET last_sync_at = now() - interval '40 days' WHERE device_id = $1",
        dev_c.device_id
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query!(
        "UPDATE devices SET created_at = now() - interval '40 days' WHERE device_id = $1",
        dev_c.device_id
    )
    .execute(&pool)
    .await
    .unwrap();

    // First prune: prunes changelog through tomb_seq, preserves tombstones (pruned_tombstones == 0).
    let prune1: PruneCatalogResponse = http
        .post(format!("{base_url}/catalog/prune"))
        .bearer_auth(&dev_a.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(prune1.pruned_changelog_entries >= 1);
    assert_eq!(prune1.pruned_tombstones, 0);
    assert!(prune1.pruned_through_seq >= tomb_seq);

    // Second prune while Device C is still offline at baseline_seq: tombstones MUST STILL remain!
    let prune2: PruneCatalogResponse = http
        .post(format!("{base_url}/catalog/prune"))
        .bearer_auth(&dev_a.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        prune2.pruned_tombstones, 0,
        "second prune must not drop unacknowledged tombstones after changelog pruning"
    );

    let live_track_rows =
        sqlx::query_scalar!("SELECT COUNT(*) FROM tracks WHERE track_id = $1", t_id)
            .fetch_one(&pool)
            .await
            .unwrap()
            .unwrap_or(0);
    assert_eq!(live_track_rows, 1);

    // Device C falls back via 410 -> snapshot -> deltas (advancing last_pulled_seq past tomb_seq).
    let deltas_gone = http
        .get(format!(
            "{base_url}/catalog/deltas?since_seq={baseline_seq}"
        ))
        .bearer_auth(&dev_c.bearer_token)
        .send()
        .await
        .unwrap();
    assert_eq!(deltas_gone.status(), StatusCode::GONE);
    let snap: CatalogSnapshotResponse = http
        .get(format!("{base_url}/catalog/snapshot"))
        .bearer_auth(&dev_c.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let _: CatalogDeltasResponse = http
        .get(format!(
            "{base_url}/catalog/deltas?since_seq={}",
            snap.current_seq
        ))
        .bearer_auth(&dev_c.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();

    // Now even a Device lacking a device_sync_state row keeps min_all_devices_seq = 0 (LEFT JOIN safety).
    let dev_no_state = Uuid::new_v4();
    sqlx::query!(
        "INSERT INTO devices (device_id, name, platform, token_hash) VALUES ($1, 'orphan', 'linux', 'orphan-hash')",
        dev_no_state
    )
    .execute(&pool)
    .await
    .unwrap();
    let prune_blocked: PruneCatalogResponse = http
        .post(format!("{base_url}/catalog/prune"))
        .bearer_auth(&dev_a.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(prune_blocked.pruned_tombstones, 0);

    // Once that device is revoked, all active devices are past tomb_seq -> tombstones prune!
    sqlx::query!(
        "UPDATE devices SET revoked_at = now() WHERE device_id = $1",
        dev_no_state
    )
    .execute(&pool)
    .await
    .unwrap();
    let prune3: PruneCatalogResponse = http
        .post(format!("{base_url}/catalog/prune"))
        .bearer_auth(&dev_a.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(prune3.pruned_tombstones >= 2);
}
