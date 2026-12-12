mod common;

use chrono::Utc;
use common::*;
use lomus_core::{
    BlobKind, CatalogDeltasResponse, CatalogEntityType, CatalogMutationsRequest,
    CatalogMutationsResponse, ConflictKind, InitOptions, LocalStore, MemoryCredentialStore,
    MemoryDeviceDiscovery, MutationItem, MutationOp, PendingBlobsResponse, Playlist,
    PlaylistMembership, PresignBlobRequest, PresignUploadResponse, PresignUploadStatus, RealFsOps,
    StageCompleteRequest, SyncConflict, Track, TrackTag, init_device, sync_device_with_options,
    update_track_tags,
};
use lomus_server::r2::{R2Client, blob_r2_key};
use reqwest::StatusCode;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::fs;
use tempfile::TempDir;
use uuid::Uuid;

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn membership_tombstone_deletes_only_membership_until_last_membership_tombstones_track_and_cleans_r2(
    pool: PgPool,
) {
    let r2_cfg = load_rustfs_r2_config();
    let r2_client = R2Client::new(r2_cfg.clone()).unwrap();
    let base_url = spawn_test_server_with_r2(pool.clone(), "tombstone-secret", Some(r2_cfg)).await;
    let http = reqwest::Client::new();

    let dev_a = register_device(&http, &base_url, "tombstone-secret", "desktop-a").await;
    let dev_b = register_device(&http, &base_url, "tombstone-secret", "phone-b").await;

    let now = Utc::now();
    let track_id = Uuid::new_v4();
    let p1_id = Uuid::new_v4();
    let p2_id = Uuid::new_v4();
    let payload_bytes = format!("flac-bytes-{}", track_id).into_bytes();
    let stream_hash = hex::encode(Sha256::digest(&payload_bytes));

    let track = Track {
        track_id,
        codec: "flac".to_string(),
        stream_hash: stream_hash.clone(),
        byte_size: payload_bytes.len() as i64,
        duration_ms: Some(120_000),
        sample_rate_hz: Some(44_100),
        channels: Some(2),
        bit_depth: Some(16),
        canonical_filename: format!("Track-{track_id}.flac"),
        filename_edited_at: now,
        filename_edited_by: dev_a.device_id,
        blob_state: "pending".to_string(),
        date_added: now,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let p1 = Playlist {
        playlist_id: p1_id,
        name: "Roadtrip".to_string(),
        name_edited_at: now,
        name_edited_by: dev_a.device_id,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let p2 = Playlist {
        playlist_id: p2_id,
        name: "Chill".to_string(),
        name_edited_at: now,
        name_edited_by: dev_a.device_id,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let m1 = PlaylistMembership {
        playlist_id: p1_id,
        track_id,
        added_at: now,
        added_by: dev_a.device_id,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let m2 = PlaylistMembership {
        playlist_id: p2_id,
        track_id,
        added_at: now,
        added_by: dev_a.device_id,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };

    http.post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![
                MutationItem {
                    entity_type: CatalogEntityType::Track,
                    entity_id: track_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&track).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Playlist,
                    entity_id: p1_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&p1).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Playlist,
                    entity_id: p2_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&p2).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p1_id}:{track_id}"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&m1).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p2_id}:{track_id}"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&m2).unwrap(),
                },
            ],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    // Stage the track blob in RustFS R2 so we can verify immediate cleanup on Track Tombstone.
    let presign: PresignUploadResponse = http
        .post(format!("{base_url}/blobs/presign-upload"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&PresignBlobRequest {
            blob_kind: BlobKind::Track,
            blob_id: track_id.to_string(),
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(presign.status, PresignUploadStatus::UploadRequired);
    let upload_url = presign.upload_url.unwrap();
    let staged_r2_key = presign.r2_key.unwrap();
    http.put(&upload_url)
        .body(payload_bytes.clone())
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    http.post(format!("{base_url}/blobs/stage-complete"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&StageCompleteRequest {
            blob_kind: BlobKind::Track,
            blob_id: track_id.to_string(),
            r2_key: staged_r2_key,
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    let r2_key = blob_r2_key(BlobKind::Track, &track_id.to_string());
    assert!(
        r2_client.head_object(&r2_key).await.unwrap().is_some(),
        "staged R2 object should exist before last-membership tombstone"
    );

    // 1. Tombstone non-last membership (P1, T): track must stay live and R2 object must stay staged.
    let del_m1_resp = http
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::PlaylistMembership,
                entity_id: format!("{p1_id}:{track_id}"),
                op: MutationOp::Tombstone,
                base_version: 1,
                payload: serde_json::to_value(&PlaylistMembership {
                    deleted_at: Some(Utc::now()),
                    deleted_by: Some(dev_a.device_id),
                    ..m1.clone()
                })
                .unwrap(),
            }],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(del_m1_resp.status(), StatusCode::OK);
    let del_m1_body: CatalogMutationsResponse = del_m1_resp.json().await.unwrap();
    assert_eq!(del_m1_body.applied.len(), 1);
    assert_eq!(del_m1_body.applied[0].new_version, 2);

    let track_deleted_after_m1: Option<chrono::DateTime<Utc>> = sqlx::query_scalar!(
        "SELECT deleted_at FROM tracks WHERE track_id = $1",
        track_id
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        track_deleted_after_m1.is_none(),
        "Track must remain live when another Playlist Membership exists"
    );
    assert!(
        r2_client.head_object(&r2_key).await.unwrap().is_some(),
        "R2 object must stay staged while Track has live memberships"
    );

    // 2. Tombstone last membership (P2, T): must also tombstone Track T and delete staged R2 blob.
    let del_m2_resp = http
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::PlaylistMembership,
                entity_id: format!("{p2_id}:{track_id}"),
                op: MutationOp::Tombstone,
                base_version: 1,
                payload: serde_json::to_value(&PlaylistMembership {
                    deleted_at: Some(Utc::now()),
                    deleted_by: Some(dev_a.device_id),
                    ..m2.clone()
                })
                .unwrap(),
            }],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(del_m2_resp.status(), StatusCode::OK);

    let track_deleted_after_m2: Option<chrono::DateTime<Utc>> = sqlx::query_scalar!(
        "SELECT deleted_at FROM tracks WHERE track_id = $1",
        track_id
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        track_deleted_after_m2.is_some(),
        "Track must be tombstoned when its last Playlist Membership is removed"
    );

    let staged_count: i64 = sqlx::query_scalar!(
        "SELECT COUNT(*) FROM r2_staged_blobs WHERE blob_kind = 'track' AND blob_id = $1",
        track_id.to_string()
    )
    .fetch_one(&pool)
    .await
    .unwrap()
    .unwrap_or(0);
    assert_eq!(staged_count, 0, "r2_staged_blobs row must be removed");
    assert!(
        r2_client.head_object(&r2_key).await.unwrap().is_none(),
        "staged R2 object must be deleted immediately on Track Tombstone"
    );

    // Device B deltas must include both playlist_membership tombstones and the automatic track tombstone.
    let deltas: CatalogDeltasResponse = http
        .get(format!("{base_url}/catalog/deltas?since_seq=0"))
        .bearer_auth(&dev_b.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(deltas.deltas.iter().any(|d| {
        d.entity_type == CatalogEntityType::PlaylistMembership
            && d.entity_id == format!("{p2_id}:{track_id}")
            && d.op == MutationOp::Tombstone
    }));
    assert!(deltas.deltas.iter().any(|d| {
        d.entity_type == CatalogEntityType::Track
            && d.entity_id == track_id.to_string()
            && d.op == MutationOp::Tombstone
    }));

    // Device B must no longer see the tombstoned Track as pending download.
    let pending: PendingBlobsResponse = http
        .get(format!("{base_url}/blobs/pending"))
        .bearer_auth(&dev_b.bearer_token)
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
            .any(|p| p.blob_id == track_id.to_string()),
        "tombstoned Track must not appear in pending downloads"
    );
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn concurrent_unseen_tag_filename_and_membership_edits_resurrect_tombstoned_entities_and_log_conflict(
    pool: PgPool,
) {
    let base_url = spawn_test_server_with_r2(pool.clone(), "resurrect-secret", None).await;
    let http = reqwest::Client::new();
    let dev_a = register_device(&http, &base_url, "resurrect-secret", "desktop-a").await;
    let dev_b = register_device(&http, &base_url, "resurrect-secret", "phone-b").await;

    let t0 = Utc::now();
    let p1_id = Uuid::new_v4();
    let p2_id = Uuid::new_v4();
    let t_tag_id = Uuid::new_v4();
    let t_name_id = Uuid::new_v4();
    let t_mem_id = Uuid::new_v4();

    let make_track = |id: Uuid, name: &str| Track {
        track_id: id,
        codec: "flac".to_string(),
        stream_hash: hex::encode(Sha256::digest(id.as_bytes())),
        byte_size: 1024,
        duration_ms: Some(120_000),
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

    let p1 = Playlist {
        playlist_id: p1_id,
        name: "Favorites".to_string(),
        name_edited_at: t0,
        name_edited_by: dev_a.device_id,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let p2 = Playlist {
        playlist_id: p2_id,
        name: "Workout".to_string(),
        name_edited_at: t0,
        name_edited_by: dev_a.device_id,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let t_tag = make_track(t_tag_id, "tag_track.flac");
    let t_name = make_track(t_name_id, "name_track.flac");
    let t_mem = make_track(t_mem_id, "mem_track.flac");

    let mk_mem = |playlist_id: Uuid, track_id: Uuid| PlaylistMembership {
        playlist_id,
        track_id,
        added_at: t0,
        added_by: dev_a.device_id,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };
    let m_tag = mk_mem(p1_id, t_tag_id);
    let m_name = mk_mem(p1_id, t_name_id);
    let m_mem = mk_mem(p1_id, t_mem_id);

    let initial_genre = TrackTag {
        track_id: t_tag_id,
        field_name: "genre".to_string(),
        field_value: Some("Rock".to_string()),
        edited_at: t0,
        edited_by: dev_a.device_id,
        version: 1,
    };

    // Initial shared state seen by both Device A and Device B.
    http.post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![
                MutationItem {
                    entity_type: CatalogEntityType::Playlist,
                    entity_id: p1_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&p1).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Playlist,
                    entity_id: p2_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&p2).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Track,
                    entity_id: t_tag_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&t_tag).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Track,
                    entity_id: t_name_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&t_name).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Track,
                    entity_id: t_mem_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&t_mem).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p1_id}:{t_tag_id}"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&m_tag).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p1_id}:{t_name_id}"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&m_name).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p1_id}:{t_mem_id}"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&m_mem).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: format!("{t_tag_id}:genre"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&initial_genre).unwrap(),
                },
            ],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    let baseline: CatalogDeltasResponse = http
        .get(format!("{base_url}/catalog/deltas?since_seq=0"))
        .bearer_auth(&dev_b.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();

    // Device A deletes the last membership for all 3 tracks (tombstoning memberships + tracks).
    http.post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p1_id}:{t_tag_id}"),
                    op: MutationOp::Tombstone,
                    base_version: 1,
                    payload: serde_json::to_value(&m_tag).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p1_id}:{t_name_id}"),
                    op: MutationOp::Tombstone,
                    base_version: 1,
                    payload: serde_json::to_value(&m_name).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p1_id}:{t_mem_id}"),
                    op: MutationOp::Tombstone,
                    base_version: 1,
                    payload: serde_json::to_value(&m_mem).unwrap(),
                },
            ],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    // Offline Device B has unseen concurrent edits/additions referencing pre-tombstone base_versions:
    // 1) Tag edit on t_tag_id (genre -> "Indie", base_version=1)
    // 2) Canonical Filename edit on t_name_id (base_version=1)
    // 3) Re-adding tombstoned membership (p1, t_mem_id) with base_version=0
    //    AND adding (p2, t_mem_id) with base_version=0
    let t1 = Utc::now();
    let mut edited_tag = initial_genre;
    edited_tag.field_value = Some("Indie".to_string());
    edited_tag.edited_at = t1;
    edited_tag.edited_by = dev_b.device_id;

    let mut edited_track = t_name.clone();
    edited_track.canonical_filename = "name_track_remastered.flac".to_string();
    edited_track.filename_edited_at = t1;
    edited_track.filename_edited_by = dev_b.device_id;

    let mut readded_m_mem = m_mem.clone();
    readded_m_mem.added_at = t1;
    readded_m_mem.added_by = dev_b.device_id;

    let added_p2_mem = PlaylistMembership {
        playlist_id: p2_id,
        track_id: t_mem_id,
        added_at: t1,
        added_by: dev_b.device_id,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };

    let res = http
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_b.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![
                MutationItem {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: format!("{t_tag_id}:genre"),
                    op: MutationOp::Upsert,
                    base_version: 1,
                    payload: serde_json::to_value(&edited_tag).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Track,
                    entity_id: t_name_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 1,
                    payload: serde_json::to_value(&edited_track).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p1_id}:{t_mem_id}"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&readded_m_mem).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p2_id}:{t_mem_id}"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&added_p2_mem).unwrap(),
                },
            ],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // All 3 tracks must now be live (deleted_at IS NULL) in Postgres.
    for (label, tid) in [
        ("tag-edited", t_tag_id),
        ("filename-edited", t_name_id),
        ("membership-added", t_mem_id),
    ] {
        let deleted_at: Option<chrono::DateTime<Utc>> =
            sqlx::query_scalar!("SELECT deleted_at FROM tracks WHERE track_id = $1", tid)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert!(deleted_at.is_none(), "{label} track must be resurrected");
    }

    // Changelog since baseline must emit `MutationOp::Resurrect` and `ConflictKind::Resurrection` notices.
    let after: CatalogDeltasResponse = http
        .get(format!(
            "{base_url}/catalog/deltas?since_seq={}",
            baseline.current_seq
        ))
        .bearer_auth(&dev_a.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();

    for tid in [t_tag_id, t_name_id, t_mem_id] {
        assert!(
            after.deltas.iter().any(|d| {
                d.entity_type == CatalogEntityType::Track
                    && d.entity_id == tid.to_string()
                    && d.op == MutationOp::Resurrect
            }),
            "expected Track Resurrect delta for {tid}"
        );
    }
    assert!(after.deltas.iter().any(|d| {
        d.entity_type == CatalogEntityType::PlaylistMembership
            && d.entity_id == format!("{p1_id}:{t_mem_id}")
            && d.op == MutationOp::Resurrect
    }));

    let conflicts: Vec<SyncConflict> = after
        .deltas
        .iter()
        .filter(|d| d.entity_type == CatalogEntityType::SyncConflict)
        .map(|d| serde_json::from_value(d.payload.clone()).unwrap())
        .collect();
    assert!(
        conflicts
            .iter()
            .any(|c| c.conflict_kind == ConflictKind::Resurrection && c.track_id == Some(t_tag_id)),
        "expected Resurrection conflict notice for tag edit"
    );
    assert!(
        conflicts
            .iter()
            .any(|c| c.conflict_kind == ConflictKind::Resurrection && c.track_id == Some(t_name_id)),
        "expected Resurrection conflict notice for Canonical Filename edit"
    );
    assert!(
        conflicts
            .iter()
            .any(|c| c.conflict_kind == ConflictKind::Resurrection && c.track_id == Some(t_mem_id)),
        "expected Resurrection conflict notice for Playlist Membership addition"
    );
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn same_value_concurrent_edits_and_lww_resurrection_conflicts_and_indirect_case_collision(
    pool: PgPool,
) {
    let r2_cfg = load_rustfs_r2_config();
    let base_url = spawn_test_server_with_r2(pool.clone(), "same-val-secret", Some(r2_cfg)).await;
    let http = reqwest::Client::new();
    let dev_a = register_device(&http, &base_url, "same-val-secret", "dev-a").await;
    let dev_b = register_device(&http, &base_url, "same-val-secret", "dev-b").await;

    let t0 = Utc::now() - chrono::Duration::minutes(10);
    let p_id = Uuid::new_v4();
    let t_same_id = Uuid::new_v4();
    let t_tag_lww_id = Uuid::new_v4();

    let playlist = Playlist {
        playlist_id: p_id,
        name: "Morning".to_string(),
        name_edited_at: t0,
        name_edited_by: dev_a.device_id,
        version: 0,
        deleted_at: None,
        deleted_by: None,
    };
    let make_track = |id: Uuid, name: &str, hash: &str| Track {
        track_id: id,
        codec: "flac".to_string(),
        stream_hash: hash.to_string(),
        byte_size: 256,
        duration_ms: Some(1000),
        sample_rate_hz: Some(44_100),
        channels: Some(2),
        bit_depth: Some(16),
        canonical_filename: name.to_string(),
        filename_edited_at: t0,
        filename_edited_by: dev_a.device_id,
        blob_state: "delivered".to_string(),
        date_added: t0,
        version: 0,
        deleted_at: None,
        deleted_by: None,
    };

    let t_same = make_track(t_same_id, "same_tag.flac", "h-same");
    let t_tag_lww = make_track(t_tag_lww_id, "tag_lww.flac", "h-lww");
    let m1 = PlaylistMembership {
        playlist_id: p_id,
        track_id: t_same_id,
        added_at: t0,
        added_by: dev_a.device_id,
        version: 0,
        deleted_at: None,
        deleted_by: None,
    };
    let m2 = PlaylistMembership {
        playlist_id: p_id,
        track_id: t_tag_lww_id,
        added_at: t0,
        added_by: dev_a.device_id,
        version: 0,
        deleted_at: None,
        deleted_by: None,
    };
    let tag1 = TrackTag {
        track_id: t_same_id,
        field_name: "genre".to_string(),
        field_value: Some("Rock".to_string()),
        edited_at: t0,
        edited_by: dev_a.device_id,
        version: 0,
    };
    let tag2 = TrackTag {
        track_id: t_tag_lww_id,
        field_name: "genre".to_string(),
        field_value: Some("Jazz".to_string()),
        edited_at: t0,
        edited_by: dev_a.device_id,
        version: 0,
    };

    let seed_res: CatalogMutationsResponse = http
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
                    entity_id: t_same_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&t_same).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Track,
                    entity_id: t_tag_lww_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&t_tag_lww).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p_id}:{t_same_id}"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&m1).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p_id}:{t_tag_lww_id}"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&m2).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: format!("{t_same_id}:genre"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&tag1).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: format!("{t_tag_lww_id}:genre"),
                    op: MutationOp::Upsert,
                    base_version: 0,
                    payload: serde_json::to_value(&tag2).unwrap(),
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

    // Re-adding an already-live membership hits KeptExisting with no conflicts or follow-ups;
    // batch_seq must equal the current catalog seq rather than pruned_through_seq (0).
    let noop_res: CatalogMutationsResponse = http
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_b.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::PlaylistMembership,
                entity_id: format!("{p_id}:{t_same_id}"),
                op: MutationOp::Upsert,
                base_version: 0,
                payload: serde_json::to_value(&m1).unwrap(),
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
    assert!(seed_res.batch_seq > 0);
    assert_eq!(noop_res.batch_seq, seed_res.batch_seq);
    assert_eq!(noop_res.applied[0].seq, seed_res.batch_seq);

    // Device A updates both tags to new values + renames Playlist with newer timestamp, then tombstones both.
    let t1 = t0 + chrono::Duration::seconds(30);
    let tag1_a = TrackTag {
        field_value: Some("Indie".to_string()),
        edited_at: t1,
        ..tag1.clone()
    };
    let tag2_a = TrackTag {
        field_value: Some("Fusion".to_string()),
        edited_at: t1,
        ..tag2.clone()
    };
    let playlist_a = Playlist {
        name: "Evening".to_string(),
        name_edited_at: t1,
        ..playlist.clone()
    };
    http.post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![
                MutationItem {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: format!("{t_same_id}:genre"),
                    op: MutationOp::Upsert,
                    base_version: 1,
                    payload: serde_json::to_value(&tag1_a).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: format!("{t_tag_lww_id}:genre"),
                    op: MutationOp::Upsert,
                    base_version: 1,
                    payload: serde_json::to_value(&tag2_a).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Playlist,
                    entity_id: p_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 1,
                    payload: serde_json::to_value(&playlist_a).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p_id}:{t_same_id}"),
                    op: MutationOp::Tombstone,
                    base_version: 1,
                    payload: serde_json::to_value(&m1).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::PlaylistMembership,
                    entity_id: format!("{p_id}:{t_tag_lww_id}"),
                    op: MutationOp::Tombstone,
                    base_version: 1,
                    payload: serde_json::to_value(&m2).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Playlist,
                    entity_id: p_id.to_string(),
                    op: MutationOp::Tombstone,
                    base_version: 2,
                    payload: serde_json::to_value(&playlist_a).unwrap(),
                },
            ],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    // Offline Device B (at t0/v1) edits:
    // - tag1 -> "Indie" (SAME value as tombstoned v2! Must STILL resurrect t_same_id!)
    // - tag2 -> "Bebop" at older timestamp than t1 (loses LWW, must STILL resurrect t_tag_lww_id AND log BOTH Resurrection + LwwCollision!)
    // - playlist -> "Dawn" at older timestamp than t1 (loses LWW, preserves "Evening" while resurrecting!)
    let t_older = t0 + chrono::Duration::seconds(10);
    let tag1_b = TrackTag {
        field_value: Some("Indie".to_string()),
        edited_at: t_older,
        edited_by: dev_b.device_id,
        ..tag1.clone()
    };
    let tag2_b = TrackTag {
        field_value: Some("Bebop".to_string()),
        edited_at: t_older,
        edited_by: dev_b.device_id,
        ..tag2.clone()
    };
    let playlist_b = Playlist {
        name: "Dawn".to_string(),
        name_edited_at: t_older,
        name_edited_by: dev_b.device_id,
        ..playlist.clone()
    };
    let res_deltas_before: CatalogDeltasResponse = http
        .get(format!("{base_url}/catalog/deltas?since_seq=0"))
        .bearer_auth(&dev_a.bearer_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    http.post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev_b.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![
                MutationItem {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: format!("{t_same_id}:genre"),
                    op: MutationOp::Upsert,
                    base_version: 1,
                    payload: serde_json::to_value(&tag1_b).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::TrackTag,
                    entity_id: format!("{t_tag_lww_id}:genre"),
                    op: MutationOp::Upsert,
                    base_version: 1,
                    payload: serde_json::to_value(&tag2_b).unwrap(),
                },
                MutationItem {
                    entity_type: CatalogEntityType::Playlist,
                    entity_id: p_id.to_string(),
                    op: MutationOp::Upsert,
                    base_version: 1,
                    payload: serde_json::to_value(&playlist_b).unwrap(),
                },
            ],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    // Verify both tracks & playlist are live again and Playlist kept LWW winner "Evening".
    let t_same_del: Option<chrono::DateTime<Utc>> = sqlx::query_scalar!(
        "SELECT deleted_at FROM tracks WHERE track_id = $1",
        t_same_id
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let t_lww_del: Option<chrono::DateTime<Utc>> = sqlx::query_scalar!(
        "SELECT deleted_at FROM tracks WHERE track_id = $1",
        t_tag_lww_id
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let p_row = sqlx::query!(
        "SELECT name, deleted_at FROM playlists WHERE playlist_id = $1",
        p_id
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(t_same_del.is_none());
    assert!(t_lww_del.is_none());
    assert!(p_row.deleted_at.is_none());
    assert_eq!(p_row.name, "Evening");

    let after_deltas: CatalogDeltasResponse = http
        .get(format!(
            "{base_url}/catalog/deltas?since_seq={}",
            res_deltas_before.current_seq
        ))
        .bearer_auth(&dev_a.bearer_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let conflicts: Vec<SyncConflict> = after_deltas
        .deltas
        .iter()
        .filter(|d| d.entity_type == CatalogEntityType::SyncConflict)
        .map(|d| serde_json::from_value(d.payload.clone()).unwrap())
        .collect();
    assert!(
        conflicts
            .iter()
            .any(|c| c.conflict_kind == ConflictKind::Resurrection && c.track_id == Some(t_same_id))
    );
    assert!(
        conflicts
            .iter()
            .any(|c| c.conflict_kind == ConflictKind::Resurrection
                && c.track_id == Some(t_tag_lww_id))
    );
    assert!(
        conflicts
            .iter()
            .any(|c| c.conflict_kind == ConflictKind::LwwCollision
                && c.track_id == Some(t_tag_lww_id))
    );
    assert!(
        conflicts
            .iter()
            .any(|c| c.conflict_kind == ConflictKind::LwwCollision && c.playlist_id == Some(p_id))
    );

    // Part 2: E2E indirect 409 case_collision on TrackTag resurrection recovers cleanly via disambiguation!
    let tmp = TempDir::new().unwrap();
    let creds = MemoryCredentialStore::new();
    let discovery = MemoryDeviceDiscovery::new();
    let lib_c = tmp.path().join("lib_c");
    let lib_d = tmp.path().join("lib_d");
    let store_c = LocalStore::open(tmp.path().join("c.db")).unwrap();
    let store_d = LocalStore::open(tmp.path().join("d.db")).unwrap();
    for (st, name, lib) in [(&store_c, "dev-c", &lib_c), (&store_d, "dev-d", &lib_d)] {
        init_device(
            st,
            &creds,
            InitOptions {
                server_url: &base_url,
                name,
                platform: "linux",
                bootstrap_secret: "same-val-secret",
                library_root: lib,
            },
        )
        .await
        .unwrap();
    }
    write_sample_flac_with_md5(&lib_c.join("Mix").join("collide.flac"), [0x77; 16]);
    sync_device_with_options(&store_c, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    sync_device_with_options(&store_d, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    let t_orig_id = store_d
        .list_tracks()
        .unwrap()
        .into_iter()
        .find(|t| t.canonical_filename == "collide.flac")
        .unwrap()
        .track_id;

    // Device C deletes old `collide.flac` and creates a NEW distinct track also named `collide.flac`.
    fs::remove_file(lib_c.join("Mix").join("collide.flac")).unwrap();
    sync_device_with_options(&store_c, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();
    write_sample_flac_with_md5(&lib_c.join("Mix").join("collide.flac"), [0x88; 16]);
    sync_device_with_options(&store_c, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    // Offline Device D edits ONLY a TrackTag on old `collide.flac` (`genre = "Synth"`) then syncs.
    // Server returns 409 case_collision during resurrect_track_if_tombstoned -> client disambiguates!
    update_track_tags(
        &store_d,
        t_orig_id,
        &[("genre", Some("Synth"))],
        None,
        &RealFsOps,
    )
    .unwrap();
    sync_device_with_options(&store_d, &creds, test_sync_options(&RealFsOps, &discovery))
        .await
        .unwrap();

    assert!(lib_d.join("Mix").join("collide.flac").exists());
    assert!(lib_d.join("Mix").join("collide (2).flac").exists());
}
