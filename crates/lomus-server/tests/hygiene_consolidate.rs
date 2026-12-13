use chrono::{Duration, Utc};
use lomus_core::{
    CatalogDeltasResponse, CatalogEntityType, CatalogMutationsRequest, CatalogMutationsResponse,
    ConsolidateDuplicatesRequest, ConsolidateDuplicatesResponse, InitDeviceRequest,
    InitDeviceResponse, MutationItem, MutationOp, Playlist, PlaylistMembership, Track, TrackTag,
};
use lomus_server::{ServerConfig, router};
use reqwest::{Client, StatusCode};
use sqlx::PgPool;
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

async fn register_device(client: &Client, base_url: &str, name: &str) -> InitDeviceResponse {
    client
        .post(format!("{base_url}/devices/init"))
        .json(&InitDeviceRequest {
            name: name.to_string(),
            platform: "linux".to_string(),
            bootstrap_secret: "test-secret".to_string(),
            tls_fingerprint: None,
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

async fn push_items(
    client: &Client,
    base_url: &str,
    token: &str,
    mutations: Vec<MutationItem>,
) -> i64 {
    let resp: CatalogMutationsResponse = client
        .post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations,
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    resp.batch_seq
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn consolidate_merges_memberships_tags_personal_fields_earliest_date_and_tombstones(
    pool: PgPool,
) {
    let base_url = spawn_test_server(pool.clone(), "test-secret").await;
    let client = Client::new();
    let dev = register_device(&client, &base_url, "dev-a").await;
    let now = Utc::now();
    let earliest_date = now - Duration::days(20);
    let mid_date = now - Duration::days(10);
    let latest_date = now - Duration::days(1);

    let pl_shared = Uuid::new_v4();
    let pl_drop_only_1 = Uuid::new_v4();
    let pl_drop_only_2 = Uuid::new_v4();
    let kept_id = Uuid::new_v4();
    let drop_1_id = Uuid::new_v4();
    let drop_2_id = Uuid::new_v4();

    let mut items = Vec::new();
    for (pid, name) in [
        (pl_shared, "Shared"),
        (pl_drop_only_1, "Gym"),
        (pl_drop_only_2, "Chill"),
    ] {
        items.push(MutationItem {
            entity_type: CatalogEntityType::Playlist,
            entity_id: pid.to_string(),
            op: MutationOp::Upsert,
            base_version: 0,
            payload: serde_json::to_value(Playlist {
                playlist_id: pid,
                name: name.to_string(),
                name_edited_at: now,
                name_edited_by: dev.device_id,
                version: 0,
                deleted_at: None,
                deleted_by: None,
            })
            .unwrap(),
        });
    }

    for (tid, fname, date_added) in [
        (kept_id, "tune.flac", latest_date),
        (drop_1_id, "tune.mp3", earliest_date),
        (drop_2_id, "tune.m4a", mid_date),
    ] {
        items.push(MutationItem {
            entity_type: CatalogEntityType::Track,
            entity_id: tid.to_string(),
            op: MutationOp::Upsert,
            base_version: 0,
            payload: serde_json::to_value(Track {
                track_id: tid,
                codec: "flac".to_string(),
                stream_hash: format!("hash-{tid}"),
                byte_size: 1_000_000,
                duration_ms: Some(180_000),
                sample_rate_hz: Some(44_100),
                channels: Some(2),
                bit_depth: Some(16),
                canonical_filename: fname.to_string(),
                filename_edited_at: now,
                filename_edited_by: dev.device_id,
                blob_state: "available".to_string(),
                date_added,
                version: 0,
                deleted_at: None,
                deleted_by: None,
            })
            .unwrap(),
        });
    }

    // Kept in Shared; drop_1 in Shared + Gym; drop_2 in Chill.
    for (pid, tid) in [
        (pl_shared, kept_id),
        (pl_shared, drop_1_id),
        (pl_drop_only_1, drop_1_id),
        (pl_drop_only_2, drop_2_id),
    ] {
        items.push(MutationItem {
            entity_type: CatalogEntityType::PlaylistMembership,
            entity_id: format!("{pid}:{tid}"),
            op: MutationOp::Upsert,
            base_version: 0,
            payload: serde_json::to_value(PlaylistMembership {
                playlist_id: pid,
                track_id: tid,
                added_at: now,
                added_by: dev.device_id,
                version: 0,
                deleted_at: None,
                deleted_by: None,
            })
            .unwrap(),
        });
    }

    // Tags: kept has title, artist, rating=3, notes="Kept note".
    // drop_1 has album="Best LP", year="2022", rating=5, notes="Drop 1 note".
    // drop_2 has album="Other LP" (ignored since drop_1 comes first), genre="Electronic", rating=4, notes="Kept note\nDrop 2 note".
    for (tid, field, value) in [
        (kept_id, "title", "Midnight City"),
        (kept_id, "artist", "M83"),
        (kept_id, "rating", "3"),
        (kept_id, "notes", "Kept note"),
        (drop_1_id, "title", "Midnight City"),
        (drop_1_id, "artist", "M83"),
        (drop_1_id, "album", "Best LP"),
        (drop_1_id, "year", "2022"),
        (drop_1_id, "rating", "5"),
        (drop_1_id, "notes", "Drop 1 note"),
        (drop_2_id, "album", "Other LP"),
        (drop_2_id, "genre", "Electronic"),
        (drop_2_id, "rating", "4"),
        (drop_2_id, "notes", "Kept note\nDrop 2 note"),
    ] {
        items.push(MutationItem {
            entity_type: CatalogEntityType::TrackTag,
            entity_id: format!("{tid}:{field}"),
            op: MutationOp::Upsert,
            base_version: 0,
            payload: serde_json::to_value(TrackTag {
                track_id: tid,
                field_name: field.to_string(),
                field_value: Some(value.to_string()),
                edited_at: now,
                edited_by: dev.device_id,
                version: 0,
            })
            .unwrap(),
        });
    }

    let before_seq = push_items(&client, &base_url, &dev.bearer_token, items).await;

    // Validation error checks first:
    let bad_self = client
        .post(format!("{base_url}/hygiene/consolidate"))
        .bearer_auth(&dev.bearer_token)
        .json(&ConsolidateDuplicatesRequest {
            kept_track_id: kept_id,
            dropped_track_ids: vec![kept_id],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(bad_self.status(), StatusCode::BAD_REQUEST);

    let bad_empty = client
        .post(format!("{base_url}/hygiene/consolidate"))
        .bearer_auth(&dev.bearer_token)
        .json(&ConsolidateDuplicatesRequest {
            kept_track_id: kept_id,
            dropped_track_ids: vec![],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(bad_empty.status(), StatusCode::BAD_REQUEST);

    // Valid consolidation:
    let resp: ConsolidateDuplicatesResponse = client
        .post(format!("{base_url}/hygiene/consolidate"))
        .bearer_auth(&dev.bearer_token)
        .json(&ConsolidateDuplicatesRequest {
            kept_track_id: kept_id,
            dropped_track_ids: vec![drop_1_id, drop_2_id],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();

    assert_eq!(resp.kept_track.track_id, kept_id);
    assert!(
        (resp.kept_track.date_added - earliest_date)
            .num_microseconds()
            .unwrap()
            .abs()
            <= 1
    );
    assert_eq!(resp.tombstoned_track_ids, vec![drop_1_id, drop_2_id]);
    assert!(resp.merged_playlist_ids.contains(&pl_drop_only_1));
    assert!(resp.merged_playlist_ids.contains(&pl_drop_only_2));
    assert!(!resp.merged_playlist_ids.contains(&pl_shared));

    // Verify kept track tags in Postgres:
    let tags: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT field_name, field_value FROM track_tags WHERE track_id = $1 ORDER BY field_name",
    )
    .bind(kept_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    let tag_map: std::collections::HashMap<String, Option<String>> = tags.into_iter().collect();
    assert_eq!(tag_map["album"].as_deref(), Some("Best LP"));
    assert_eq!(tag_map["year"].as_deref(), Some("2022"));
    assert_eq!(tag_map["genre"].as_deref(), Some("Electronic"));
    assert_eq!(tag_map["rating"].as_deref(), Some("5"));
    assert_eq!(
        tag_map["notes"].as_deref(),
        Some("Kept note\nDrop 1 note\nDrop 2 note")
    );

    // Verify dropped tracks and their memberships are tombstoned, while kept has all 3 memberships:
    let kept_playlists: Vec<Uuid> = sqlx::query_scalar(
        "SELECT playlist_id FROM playlist_memberships WHERE track_id = $1 AND deleted_at IS NULL",
    )
    .bind(kept_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(kept_playlists.len(), 3);

    let live_dropped: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM tracks WHERE track_id = ANY($1) AND deleted_at IS NULL",
    )
    .bind(&[drop_1_id, drop_2_id][..])
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(live_dropped, 0);

    // Verify changelog deltas include Track upsert (earliest date_added), TrackTag upserts,
    // PlaylistMembership upserts, and Track/Membership tombstones.
    let deltas: CatalogDeltasResponse = client
        .get(format!("{base_url}/catalog/deltas?since_seq={before_seq}"))
        .bearer_auth(&dev.bearer_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(deltas.deltas.iter().any(|d| {
        d.entity_type == CatalogEntityType::Track
            && d.entity_id == kept_id.to_string()
            && d.op == MutationOp::Upsert
    }));
    assert!(deltas.deltas.iter().any(|d| {
        d.entity_type == CatalogEntityType::Track
            && d.entity_id == drop_1_id.to_string()
            && d.op == MutationOp::Tombstone
    }));
    assert!(deltas.deltas.iter().any(|d| {
        d.entity_type == CatalogEntityType::Track
            && d.entity_id == drop_2_id.to_string()
            && d.op == MutationOp::Tombstone
    }));

    // Re-consolidating an already-tombstoned dropped track returns 404.
    let repeat = client
        .post(format!("{base_url}/hygiene/consolidate"))
        .bearer_auth(&dev.bearer_token)
        .json(&ConsolidateDuplicatesRequest {
            kept_track_id: kept_id,
            dropped_track_ids: vec![drop_1_id],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(repeat.status(), StatusCode::NOT_FOUND);
}
