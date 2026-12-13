use crate::AppState;
use crate::auth::AuthenticatedDevice;
use crate::error::ServerError;
use crate::routes::blobs::delete_r2_objects;
use crate::routes::catalog::{
    append_changelog, append_follow_ups, current_catalog_seq,
    restore_track_deliveries_on_resurrection, tombstone_live_track_and_memberships,
};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use chrono::{DateTime, Utc};
use lomus_core::{
    CatalogEntityType, ConsolidateDuplicatesRequest, ConsolidateDuplicatesResponse,
    DeleteDuplicateIgnoreResponse, DuplicateIgnore, DuplicateIgnoreRequest,
    DuplicateIgnoreResponse, EMBEDDED_TAG_FIELDS, MutationOp, PlaylistMembership,
    RestoreTrashedTrackResponse, Track, TrackTag, truncate_utc_micros,
};
use serde::Deserialize;
use sqlx::{Postgres, Transaction};
use std::collections::{BTreeMap, HashMap, HashSet};
use uuid::Uuid;

#[derive(Debug, Deserialize)]
pub struct OptionalDuplicateIgnoreQuery {
    pub track_a_id: Option<Uuid>,
    pub track_b_id: Option<Uuid>,
}

fn canonicalize_pair(a: Uuid, b: Uuid) -> Result<(Uuid, Uuid), ServerError> {
    DuplicateIgnore::canonical_pair(a, b)
        .map_err(|err| ServerError::bad_request("invalid_duplicate_ignore_pair", err.to_string()))
}

fn parse_delete_pair(
    query: OptionalDuplicateIgnoreQuery,
    body: &Bytes,
) -> Result<(Uuid, Uuid), ServerError> {
    match (query.track_a_id, query.track_b_id) {
        (Some(a), Some(b)) => canonicalize_pair(a, b),
        (None, None) if !body.is_empty() => {
            let req: DuplicateIgnoreRequest = serde_json::from_slice(body)?;
            canonicalize_pair(req.track_a_id, req.track_b_id)
        }
        _ => Err(ServerError::bad_request(
            "invalid_duplicate_ignore_pair",
            "provide both track_a_id and track_b_id via query parameters or JSON body",
        )),
    }
}

async fn append_ignore_changelog(
    tx: &mut Transaction<'_, Postgres>,
    track_a_id: Uuid,
    track_b_id: Uuid,
    created_at: DateTime<Utc>,
    op: MutationOp,
    device_id: Uuid,
) -> Result<(DuplicateIgnore, i64), ServerError> {
    let ignore = DuplicateIgnore {
        track_a_id,
        track_b_id,
        created_at,
    };
    let payload = serde_json::to_value(&ignore)?;
    let seq = append_changelog(
        tx,
        CatalogEntityType::DuplicateIgnore,
        &format!("{track_a_id}:{track_b_id}"),
        op,
        &payload,
        device_id,
    )
    .await?;
    Ok((ignore, seq))
}

/// `POST /hygiene/duplicate-ignores` — persists a `"Not a Duplicate"` pair monotonically
/// (`track_a_id < track_b_id`) and appends an `Upsert` delta to `catalog_changelog`.
pub async fn post_duplicate_ignore(
    State(state): State<AppState>,
    device: AuthenticatedDevice,
    Json(req): Json<DuplicateIgnoreRequest>,
) -> Result<Json<DuplicateIgnoreResponse>, ServerError> {
    let (track_a_id, track_b_id) = canonicalize_pair(req.track_a_id, req.track_b_id)?;
    let server_now = truncate_utc_micros(Utc::now());
    let mut tx = state.pool.begin().await?;

    // Lock both referenced tracks in canonical UUID order before inserting into duplicate_ignores.
    let live_count = sqlx::query_scalar!(
        "SELECT COUNT(*) FROM (
             SELECT track_id
             FROM tracks
             WHERE track_id IN ($1, $2) AND deleted_at IS NULL
             ORDER BY track_id ASC
             FOR SHARE
         ) AS locked_tracks",
        track_a_id,
        track_b_id,
    )
    .fetch_one(&mut *tx)
    .await?
    .unwrap_or(0);

    if live_count != 2 {
        return Err(ServerError::not_found(
            "track_not_found",
            "both tracks in a duplicate_ignore pair must exist and be active",
        ));
    }

    let inserted = sqlx::query!(
        "INSERT INTO duplicate_ignores (track_a_id, track_b_id, created_at)
         VALUES ($1, $2, $3)
         ON CONFLICT (track_a_id, track_b_id) DO NOTHING
         RETURNING track_a_id, track_b_id, created_at",
        track_a_id,
        track_b_id,
        server_now,
    )
    .fetch_optional(&mut *tx)
    .await?;

    let (ignore, seq) = if let Some(row) = inserted {
        append_ignore_changelog(
            &mut tx,
            row.track_a_id,
            row.track_b_id,
            row.created_at,
            MutationOp::Upsert,
            device.device_id,
        )
        .await?
    } else {
        let row = sqlx::query!(
            "SELECT track_a_id, track_b_id, created_at
             FROM duplicate_ignores
             WHERE track_a_id = $1 AND track_b_id = $2",
            track_a_id,
            track_b_id,
        )
        .fetch_one(&mut *tx)
        .await?;
        let (_, seq) = current_catalog_seq(&mut tx).await?;
        (
            DuplicateIgnore {
                track_a_id: row.track_a_id,
                track_b_id: row.track_b_id,
                created_at: row.created_at,
            },
            seq,
        )
    };

    tx.commit().await?;
    Ok(Json(DuplicateIgnoreResponse { ignore, seq }))
}

/// `DELETE /hygiene/duplicate-ignores` — removes a dismissed pair and emits a `Tombstone`
/// changelog delta when a row existed.
pub async fn delete_duplicate_ignore(
    State(state): State<AppState>,
    device: AuthenticatedDevice,
    Query(query): Query<OptionalDuplicateIgnoreQuery>,
    body: Bytes,
) -> Result<Json<DeleteDuplicateIgnoreResponse>, ServerError> {
    let (track_a_id, track_b_id) = parse_delete_pair(query, &body)?;
    let mut tx = state.pool.begin().await?;

    let removed = sqlx::query!(
        "DELETE FROM duplicate_ignores
         WHERE track_a_id = $1 AND track_b_id = $2
         RETURNING track_a_id, track_b_id, created_at",
        track_a_id,
        track_b_id,
    )
    .fetch_optional(&mut *tx)
    .await?;

    let (removed_flag, seq) = if let Some(row) = removed {
        let (_, seq) = append_ignore_changelog(
            &mut tx,
            row.track_a_id,
            row.track_b_id,
            row.created_at,
            MutationOp::Tombstone,
            device.device_id,
        )
        .await?;
        (true, Some(seq))
    } else {
        (false, None)
    };

    tx.commit().await?;
    Ok(Json(DeleteDuplicateIgnoreResponse {
        track_a_id,
        track_b_id,
        removed: removed_flag,
        seq,
    }))
}

fn non_blank_trimmed(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}

fn parse_rating(raw: Option<&str>) -> Option<i64> {
    non_blank_trimmed(raw)?
        .parse::<i64>()
        .ok()
        .filter(|r| (1..=5).contains(r))
}

fn combine_notes(kept: Option<&str>, dropped: &[Option<&str>]) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    let mut seen_lines: HashSet<String> = HashSet::new();

    if let Some(k) = non_blank_trimmed(kept) {
        parts.push(k.to_string());
        for line in k.lines().map(str::trim).filter(|l| !l.is_empty()) {
            seen_lines.insert(line.to_string());
        }
    }

    for raw in dropped.iter().flatten() {
        let Some(trimmed) = non_blank_trimmed(Some(raw)) else {
            continue;
        };
        let mut new_lines = Vec::new();
        for line in trimmed.lines().map(str::trim).filter(|l| !l.is_empty()) {
            if seen_lines.insert(line.to_string()) {
                new_lines.push(line);
            }
        }
        if !new_lines.is_empty() {
            parts.push(new_lines.join("\n"));
        }
    }

    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n"))
    }
}

async fn upsert_consolidated_tag(
    tx: &mut Transaction<'_, Postgres>,
    track_id: Uuid,
    field_name: &str,
    field_value: &str,
    server_now: DateTime<Utc>,
    device_id: Uuid,
) -> Result<i64, ServerError> {
    let row = sqlx::query!(
        "INSERT INTO track_tags (
            track_id, field_name, field_value, edited_at, edited_by, version
         ) VALUES ($1, $2, $3, $4, $5, 1)
         ON CONFLICT (track_id, field_name) DO UPDATE SET
            field_value = EXCLUDED.field_value,
            edited_at = EXCLUDED.edited_at,
            edited_by = EXCLUDED.edited_by,
            version = track_tags.version + 1
         RETURNING track_id, field_name, field_value, edited_at, edited_by, version",
        track_id,
        field_name,
        field_value,
        server_now,
        device_id,
    )
    .fetch_one(&mut **tx)
    .await?;

    let tag = TrackTag {
        track_id: row.track_id,
        field_name: row.field_name,
        field_value: row.field_value,
        edited_at: row.edited_at,
        edited_by: row.edited_by,
        version: row.version,
    };
    let payload = serde_json::to_value(&tag)?;
    append_changelog(
        tx,
        CatalogEntityType::TrackTag,
        &format!("{track_id}:{field_name}"),
        MutationOp::Upsert,
        &payload,
        device_id,
    )
    .await
}

/// `POST /hygiene/consolidate` — atomically consolidates duplicate **Tracks** onto `kept_track_id`:
/// merges **Playlist Memberships**, backfills blank embedded tags, preserves highest `Rating`,
/// combined `Notes`, and earliest `Date Added`, and tombstones dropped **Tracks** + memberships.
pub async fn post_consolidate_duplicates(
    State(state): State<AppState>,
    device: AuthenticatedDevice,
    Json(req): Json<ConsolidateDuplicatesRequest>,
) -> Result<Json<ConsolidateDuplicatesResponse>, ServerError> {
    if req.dropped_track_ids.is_empty() {
        return Err(ServerError::bad_request(
            "invalid_consolidation",
            "dropped_track_ids must contain at least one track_id",
        ));
    }

    let mut dropped_ids = Vec::with_capacity(req.dropped_track_ids.len());
    let mut seen_dropped = HashSet::new();
    for id in req.dropped_track_ids {
        if id == req.kept_track_id {
            return Err(ServerError::bad_request(
                "invalid_consolidation",
                "kept_track_id cannot appear in dropped_track_ids",
            ));
        }
        if seen_dropped.insert(id) {
            dropped_ids.push(id);
        }
    }

    let mut all_track_ids = Vec::with_capacity(1 + dropped_ids.len());
    all_track_ids.push(req.kept_track_id);
    all_track_ids.extend_from_slice(&dropped_ids);

    let server_now = truncate_utc_micros(Utc::now());
    let mut tx = state.pool.begin().await?;

    // Canonical lock order: playlists -> tracks -> playlist_memberships.
    let live_playlists: HashSet<Uuid> = sqlx::query_scalar!(
        "SELECT playlist_id
         FROM playlists
         WHERE deleted_at IS NULL
         ORDER BY playlist_id ASC
         FOR SHARE"
    )
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .collect();

    let locked_tracks = sqlx::query_as!(
        Track,
        "SELECT track_id, codec, stream_hash, byte_size, duration_ms, sample_rate_hz,
                channels, bit_depth, canonical_filename, filename_edited_at, filename_edited_by,
                blob_state, date_added, version, deleted_at, deleted_by
         FROM tracks
         WHERE track_id = ANY($1)
         ORDER BY track_id ASC
         FOR UPDATE",
        &all_track_ids[..],
    )
    .fetch_all(&mut *tx)
    .await?;

    let mut track_map: HashMap<Uuid, Track> = HashMap::with_capacity(locked_tracks.len());
    for track in locked_tracks {
        if track.deleted_at.is_some() {
            return Err(ServerError::not_found(
                "track_not_found",
                "all consolidated tracks must exist and be active",
            ));
        }
        track_map.insert(track.track_id, track);
    }

    if track_map.len() != all_track_ids.len() {
        return Err(ServerError::not_found(
            "track_not_found",
            "all consolidated tracks must exist and be active",
        ));
    }

    let mut kept_track = track_map
        .get(&req.kept_track_id)
        .cloned()
        .expect("verified kept track exists");

    let earliest_date_added = all_track_ids
        .iter()
        .filter_map(|id| track_map.get(id).map(|t| t.date_added))
        .min()
        .unwrap_or(kept_track.date_added);

    let mut last_seq: Option<i64> = None;

    if earliest_date_added < kept_track.date_added {
        kept_track = sqlx::query_as!(
            Track,
            "UPDATE tracks
             SET date_added = $2,
                 version = version + 1
             WHERE track_id = $1
             RETURNING track_id, codec, stream_hash, byte_size, duration_ms, sample_rate_hz,
                       channels, bit_depth, canonical_filename, filename_edited_at,
                       filename_edited_by, blob_state, date_added, version, deleted_at, deleted_by",
            req.kept_track_id,
            earliest_date_added,
        )
        .fetch_one(&mut *tx)
        .await?;
        let payload = serde_json::to_value(&kept_track)?;
        let seq = append_changelog(
            &mut tx,
            CatalogEntityType::Track,
            &kept_track.track_id.to_string(),
            MutationOp::Upsert,
            &payload,
            device.device_id,
        )
        .await?;
        last_seq = Some(seq);
    }

    // Merge active Playlist Memberships from dropped tracks onto kept_track, deduplicating overlaps.
    let kept_active_playlists: HashSet<Uuid> = sqlx::query_scalar!(
        "SELECT playlist_id
         FROM playlist_memberships
         WHERE track_id = $1 AND deleted_at IS NULL",
        req.kept_track_id,
    )
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .collect();

    let dropped_memberships = sqlx::query!(
        "SELECT playlist_id, added_at
         FROM playlist_memberships
         WHERE track_id = ANY($1) AND deleted_at IS NULL
         ORDER BY playlist_id ASC, added_at ASC",
        &dropped_ids[..],
    )
    .fetch_all(&mut *tx)
    .await?;

    let mut to_merge: BTreeMap<Uuid, DateTime<Utc>> = BTreeMap::new();
    for m in dropped_memberships {
        if live_playlists.contains(&m.playlist_id)
            && !kept_active_playlists.contains(&m.playlist_id)
        {
            to_merge
                .entry(m.playlist_id)
                .and_modify(|existing_ts| {
                    if m.added_at < *existing_ts {
                        *existing_ts = m.added_at;
                    }
                })
                .or_insert(m.added_at);
        }
    }

    let mut merged_playlist_ids = Vec::with_capacity(to_merge.len());
    for (playlist_id, added_at) in to_merge {
        let row = sqlx::query!(
            "INSERT INTO playlist_memberships (
                playlist_id, track_id, added_at, added_by, version, deleted_at, deleted_by
             ) VALUES ($1, $2, $3, $4, 1, NULL, NULL)
             ON CONFLICT (playlist_id, track_id) DO UPDATE SET
                added_at = EXCLUDED.added_at,
                added_by = EXCLUDED.added_by,
                version = playlist_memberships.version + 1,
                deleted_at = NULL,
                deleted_by = NULL
             RETURNING playlist_id, track_id, added_at, added_by, version, deleted_at, deleted_by",
            playlist_id,
            req.kept_track_id,
            added_at,
            device.device_id,
        )
        .fetch_one(&mut *tx)
        .await?;

        let membership = PlaylistMembership {
            playlist_id: row.playlist_id,
            track_id: row.track_id,
            added_at: row.added_at,
            added_by: row.added_by,
            version: row.version,
            deleted_at: row.deleted_at,
            deleted_by: row.deleted_by,
        };
        let payload = serde_json::to_value(&membership)?;
        let seq = append_changelog(
            &mut tx,
            CatalogEntityType::PlaylistMembership,
            &format!("{}:{}", membership.playlist_id, membership.track_id),
            MutationOp::Upsert,
            &payload,
            device.device_id,
        )
        .await?;
        last_seq = Some(seq);
        merged_playlist_ids.push(playlist_id);
    }

    // Load tags for kept and dropped tracks.
    let all_tags = sqlx::query!(
        "SELECT track_id, field_name, field_value
         FROM track_tags
         WHERE track_id = ANY($1)",
        &all_track_ids[..],
    )
    .fetch_all(&mut *tx)
    .await?;

    let mut tag_map: HashMap<(Uuid, String), Option<String>> =
        HashMap::with_capacity(all_tags.len());
    for row in all_tags {
        tag_map.insert((row.track_id, row.field_name), row.field_value);
    }

    let get_tag = |track_id: Uuid, field: &str| -> Option<&str> {
        tag_map
            .get(&(track_id, field.to_string()))
            .and_then(|v| v.as_deref())
    };

    let mut backfilled_fields = Vec::new();

    // 1. Backfill blank embedded tags on kept_track from dropped_ids in caller order.
    for &field in EMBEDDED_TAG_FIELDS {
        if non_blank_trimmed(get_tag(req.kept_track_id, field)).is_some() {
            continue;
        }
        let donor_val = dropped_ids
            .iter()
            .find_map(|&drop_id| non_blank_trimmed(get_tag(drop_id, field)).map(str::to_string));
        if let Some(val) = donor_val {
            let seq = upsert_consolidated_tag(
                &mut tx,
                req.kept_track_id,
                field,
                &val,
                server_now,
                device.device_id,
            )
            .await?;
            last_seq = Some(seq);
            backfilled_fields.push(field.to_string());
        }
    }

    // 2. Preserve highest Rating.
    let kept_rating = parse_rating(get_tag(req.kept_track_id, "rating"));
    let max_rating = std::iter::once(kept_rating)
        .chain(
            dropped_ids
                .iter()
                .map(|&drop_id| parse_rating(get_tag(drop_id, "rating"))),
        )
        .flatten()
        .max();
    if let Some(best_rating) = max_rating
        && kept_rating != Some(best_rating)
    {
        let seq = upsert_consolidated_tag(
            &mut tx,
            req.kept_track_id,
            "rating",
            &best_rating.to_string(),
            server_now,
            device.device_id,
        )
        .await?;
        last_seq = Some(seq);
        backfilled_fields.push("rating".to_string());
    }

    // 3. Preserve combined Notes.
    let kept_notes = get_tag(req.kept_track_id, "notes");
    let dropped_notes: Vec<Option<&str>> = dropped_ids
        .iter()
        .map(|&drop_id| get_tag(drop_id, "notes"))
        .collect();
    if let Some(combined) = combine_notes(kept_notes, &dropped_notes)
        && non_blank_trimmed(kept_notes) != Some(combined.as_str())
    {
        let seq = upsert_consolidated_tag(
            &mut tx,
            req.kept_track_id,
            "notes",
            &combined,
            server_now,
            device.device_id,
        )
        .await?;
        last_seq = Some(seq);
        backfilled_fields.push("notes".to_string());
    }

    // 4. Tombstone dropped tracks and their active Playlist Memberships.
    let mut r2_keys_to_delete = Vec::new();
    let mut tombstoned_track_ids = Vec::with_capacity(dropped_ids.len());
    for drop_id in dropped_ids {
        if let Some((track_follow_up, membership_follow_ups)) =
            tombstone_live_track_and_memberships(
                &mut tx,
                drop_id,
                device.device_id,
                server_now,
                &mut r2_keys_to_delete,
            )
            .await?
        {
            let seq = append_changelog(
                &mut tx,
                track_follow_up.entity_type,
                &track_follow_up.entity_id,
                track_follow_up.op,
                &track_follow_up.payload,
                device.device_id,
            )
            .await?;
            last_seq = Some(seq);
            if let Some(follow_seq) =
                append_follow_ups(&mut tx, &membership_follow_ups, device.device_id).await?
            {
                last_seq = Some(follow_seq);
            }
            tombstoned_track_ids.push(drop_id);
        }
    }

    let seq = match last_seq {
        Some(seq) => seq,
        None => current_catalog_seq(&mut tx).await?.1,
    };

    tx.commit().await?;

    if !r2_keys_to_delete.is_empty()
        && let Some(r2) = state.r2.as_ref()
    {
        delete_r2_objects(r2, &r2_keys_to_delete).await;
    }

    Ok(Json(ConsolidateDuplicatesResponse {
        kept_track,
        merged_playlist_ids,
        backfilled_fields,
        tombstoned_track_ids,
        seq,
    }))
}

/// `POST /hygiene/trash/{track_id}/restore` — intentionally restores a tombstoned **Track**
/// and all **Playlist Memberships** tombstoned alongside it (for live **Playlists**) without
/// recording a false `SyncConflict`.
pub async fn post_restore_trashed_track(
    State(state): State<AppState>,
    device: AuthenticatedDevice,
    Path(track_id): Path<Uuid>,
) -> Result<Json<RestoreTrashedTrackResponse>, ServerError> {
    let mut tx = state.pool.begin().await?;

    // Canonical lock order: playlists -> tracks -> playlist_memberships.
    let live_playlists: HashSet<Uuid> = sqlx::query_scalar!(
        "SELECT playlist_id
         FROM playlists
         WHERE deleted_at IS NULL
         ORDER BY playlist_id ASC
         FOR SHARE"
    )
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .collect();

    let existing = sqlx::query_as!(
        Track,
        "SELECT track_id, codec, stream_hash, byte_size, duration_ms, sample_rate_hz,
                channels, bit_depth, canonical_filename, filename_edited_at, filename_edited_by,
                blob_state, date_added, version, deleted_at, deleted_by
         FROM tracks
         WHERE track_id = $1
         FOR UPDATE",
        track_id,
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| ServerError::not_found("track_not_found", "track does not exist"))?;

    let Some(tombstone_deleted_at) = existing.deleted_at else {
        let (_, seq) = current_catalog_seq(&mut tx).await?;
        tx.commit().await?;
        return Ok(Json(RestoreTrashedTrackResponse {
            track: existing,
            restored_playlist_ids: Vec::new(),
            seq,
        }));
    };

    let restored_track = sqlx::query_as!(
        Track,
        "UPDATE tracks
         SET deleted_at = NULL,
             deleted_by = NULL,
             version = version + 1
         WHERE track_id = $1
         RETURNING track_id, codec, stream_hash, byte_size, duration_ms, sample_rate_hz,
                   channels, bit_depth, canonical_filename, filename_edited_at, filename_edited_by,
                   blob_state, date_added, version, deleted_at, deleted_by",
        track_id,
    )
    .fetch_one(&mut *tx)
    .await?;

    restore_track_deliveries_on_resurrection(&mut tx, track_id, device.device_id).await?;

    let track_payload = serde_json::to_value(&restored_track)?;
    let mut last_seq = append_changelog(
        &mut tx,
        CatalogEntityType::Track,
        &track_id.to_string(),
        MutationOp::Resurrect,
        &track_payload,
        device.device_id,
    )
    .await?;

    // Restore all memberships tombstoned at the track's tombstone timestamp (or the latest one if none match).
    let candidate_memberships = sqlx::query_as!(
        PlaylistMembership,
        "SELECT playlist_id, track_id, added_at, added_by, version, deleted_at, deleted_by
         FROM playlist_memberships
         WHERE track_id = $1 AND deleted_at IS NOT NULL
         ORDER BY deleted_at DESC, playlist_id ASC
         FOR UPDATE",
        track_id,
    )
    .fetch_all(&mut *tx)
    .await?;

    let matching_ts: Vec<Uuid> = candidate_memberships
        .iter()
        .filter(|m| {
            m.deleted_at == Some(tombstone_deleted_at) && live_playlists.contains(&m.playlist_id)
        })
        .map(|m| m.playlist_id)
        .collect();

    let to_restore_ids: Vec<Uuid> = if !matching_ts.is_empty() {
        matching_ts
    } else {
        candidate_memberships
            .iter()
            .filter(|m| live_playlists.contains(&m.playlist_id))
            .map(|m| m.playlist_id)
            .take(1)
            .collect()
    };

    let mut restored_playlist_ids = Vec::with_capacity(to_restore_ids.len());
    for playlist_id in to_restore_ids {
        let membership = sqlx::query_as!(
            PlaylistMembership,
            "UPDATE playlist_memberships
             SET deleted_at = NULL,
                 deleted_by = NULL,
                 version = version + 1
             WHERE playlist_id = $1 AND track_id = $2
             RETURNING playlist_id, track_id, added_at, added_by, version, deleted_at, deleted_by",
            playlist_id,
            track_id,
        )
        .fetch_one(&mut *tx)
        .await?;

        let m_payload = serde_json::to_value(&membership)?;
        last_seq = append_changelog(
            &mut tx,
            CatalogEntityType::PlaylistMembership,
            &format!("{playlist_id}:{track_id}"),
            MutationOp::Resurrect,
            &m_payload,
            device.device_id,
        )
        .await?;
        restored_playlist_ids.push(playlist_id);
    }

    tx.commit().await?;
    Ok(Json(RestoreTrashedTrackResponse {
        track: restored_track,
        restored_playlist_ids,
        seq: last_seq,
    }))
}
