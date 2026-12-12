use super::SyncDiskContext;
use crate::domain::{
    CatalogEntityType, DivergenceWinner, MutationOp, PlaylistMembership, SyncConflict, Track,
    TrackTag, truncate_utc_micros,
};
use crate::error::CoreError;
use crate::scanner::{
    DivergenceCandidate, build_initial_divergence_conflict, enqueue_outbox,
    normalize_divergence_value, resolve_initial_divergence_winner,
};
use crate::store::{LocalStore, read_pending_outbox, upsert_local_sync_conflict};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

pub(super) fn find_track_in_catalog_or_outbox(
    store: &LocalStore,
    track_id: Uuid,
) -> Result<Option<Track>, CoreError> {
    if let Some(t) = store
        .list_tracks()?
        .into_iter()
        .find(|t| t.track_id == track_id)
    {
        return Ok(Some(t));
    }
    for item in store.pending_outbox()? {
        if item.entity_type == CatalogEntityType::Track
            && item.op == MutationOp::Upsert
            && let Ok(t) = serde_json::from_value::<Track>(item.payload)
            && t.track_id == track_id
        {
            return Ok(Some(t));
        }
    }
    Ok(None)
}

pub(super) fn load_track_from_conn(
    conn: &Connection,
    track_id: Uuid,
) -> Result<Option<Track>, CoreError> {
    conn.query_row(
        "SELECT track_id, codec, stream_hash, byte_size, duration_ms, sample_rate_hz,
                channels, bit_depth, canonical_filename, filename_edited_at, filename_edited_by,
                blob_state, date_added, version, deleted_at, deleted_by
         FROM tracks WHERE track_id = ?1",
        params![track_id.to_string()],
        |row| {
            let parse_dt = |raw: String| -> DateTime<Utc> {
                DateTime::parse_from_rfc3339(&raw)
                    .map(|dt| dt.with_timezone(&Utc))
                    .unwrap_or_else(|_| Utc::now())
            };
            let tid_raw: String = row.get(0)?;
            let edited_at_raw: String = row.get(9)?;
            let edited_by_raw: String = row.get(10)?;
            let date_added_raw: String = row.get(12)?;
            let deleted_at_raw: Option<String> = row.get(14)?;
            let deleted_by_raw: Option<String> = row.get(15)?;
            Ok(Track {
                track_id: Uuid::parse_str(&tid_raw).unwrap_or(track_id),
                codec: row.get(1)?,
                stream_hash: row.get(2)?,
                byte_size: row.get(3)?,
                duration_ms: row.get(4)?,
                sample_rate_hz: row.get(5)?,
                channels: row.get(6)?,
                bit_depth: row.get(7)?,
                canonical_filename: row.get(8)?,
                filename_edited_at: parse_dt(edited_at_raw),
                filename_edited_by: Uuid::parse_str(&edited_by_raw).unwrap_or_else(|_| Uuid::nil()),
                blob_state: row.get(11)?,
                date_added: parse_dt(date_added_raw),
                version: row.get(13)?,
                deleted_at: deleted_at_raw.map(parse_dt),
                deleted_by: deleted_by_raw.and_then(|s| Uuid::parse_str(&s).ok()),
            })
        },
    )
    .optional()
    .map_err(CoreError::from)
}

pub(super) fn reconcile_outbox_with_catalog(
    ctx: &mut SyncDiskContext<'_>,
) -> Result<Vec<Uuid>, CoreError> {
    let device_id = ctx.store.get_device_id()?.unwrap_or_else(Uuid::nil);
    let now = truncate_utc_micros(Utc::now());

    ctx.store.with_tx(|conn| {
        let outbox = read_pending_outbox(conn)?;
        if outbox.is_empty() {
            return Ok(Vec::new());
        }

        // Load Catalog tracks indexed by (codec, stream_hash).
        let mut catalog_tracks_by_stream: HashMap<(String, String), Track> = HashMap::new();
        {
            let mut stmt = conn.prepare("SELECT track_id FROM tracks")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            for row in rows {
                if let Ok(tid) = Uuid::parse_str(&row?)
                    && let Some(track) = load_track_from_conn(conn, tid)?
                {
                    catalog_tracks_by_stream
                        .insert((track.codec.clone(), track.stream_hash.clone()), track);
                }
            }
        }

        let mut track_remap: HashMap<Uuid, Track> = HashMap::new();
        let mut outbox_ids_to_delete: Vec<i64> = Vec::new();
        let mut reconciled_track_ids: Vec<Uuid> = Vec::new();

        for item in &outbox {
            if item.entity_type == CatalogEntityType::Track
                && item.op == MutationOp::Upsert
                && item.base_version == 0
                && let Ok(pending_track) = serde_json::from_value::<Track>(item.payload.clone())
                && let Some(cat_track) = catalog_tracks_by_stream
                    .get(&(pending_track.codec.clone(), pending_track.stream_hash.clone()))
                && cat_track.track_id != pending_track.track_id
            {
                track_remap.insert(pending_track.track_id, cat_track.clone());
                outbox_ids_to_delete.push(item.outbox_id);
                if !reconciled_track_ids.contains(&cat_track.track_id) {
                    reconciled_track_ids.push(cat_track.track_id);
                }
            }
        }

        if track_remap.is_empty() {
            return Ok(Vec::new());
        }

        // Load Catalog track_tags for all remapped target tracks.
        let mut catalog_tags: HashMap<(Uuid, String), TrackTag> = HashMap::new();
        for cat_track in track_remap.values() {
            let mut stmt = conn.prepare(
                "SELECT field_name, field_value, edited_at, edited_by, version
                 FROM track_tags WHERE track_id = ?1",
            )?;
            let rows = stmt.query_map(params![cat_track.track_id.to_string()], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, i64>(4)?,
                ))
            })?;
            for row in rows {
                let (field_name, field_value, edited_at_raw, edited_by_raw, version) = row?;
                let edited_at = DateTime::parse_from_rfc3339(&edited_at_raw)
                    .map(|dt| dt.with_timezone(&Utc))
                    .unwrap_or(now);
                catalog_tags.insert(
                    (cat_track.track_id, field_name.clone()),
                    TrackTag {
                        track_id: cat_track.track_id,
                        field_name,
                        field_value,
                        edited_at,
                        edited_by: Uuid::parse_str(&edited_by_raw).unwrap_or_else(|_| Uuid::nil()),
                        version,
                    },
                );
            }
        }

        // Track active/existing memberships to skip or preserve base_version.
        let mut catalog_memberships: HashMap<(Uuid, Uuid), (i64, bool)> = HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT playlist_id, track_id, version, deleted_at IS NULL FROM playlist_memberships",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, bool>(3)?,
                ))
            })?;
            for row in rows {
                let (pid, tid, ver, active) = row?;
                if let (Ok(p), Ok(t)) = (Uuid::parse_str(&pid), Uuid::parse_str(&tid)) {
                    catalog_memberships.insert((p, t), (ver, active));
                }
            }
        }

        let mut handled_fields_by_new_tid: HashMap<Uuid, HashSet<String>> = HashMap::new();

        for item in &outbox {
            match item.entity_type {
                CatalogEntityType::TrackTag => {
                    let Ok(mut tag) = serde_json::from_value::<TrackTag>(item.payload.clone()) else {
                        continue;
                    };
                    let Some(cat_track) = track_remap.get(&tag.track_id) else {
                        continue;
                    };
                    let new_tid = cat_track.track_id;
                    handled_fields_by_new_tid
                        .entry(new_tid)
                        .or_default()
                        .insert(tag.field_name.clone());

                    let local_val =
                        normalize_divergence_value(tag.field_value.as_deref()).map(str::to_string);
                    let cat_tag = catalog_tags.get(&(new_tid, tag.field_name.clone()));
                    let cat_val = cat_tag
                        .and_then(|ct| normalize_divergence_value(ct.field_value.as_deref()))
                        .map(str::to_string);

                    if local_val == cat_val {
                        outbox_ids_to_delete.push(item.outbox_id);
                        continue;
                    }

                    let local_ts_ns = tag
                        .edited_at
                        .timestamp_nanos_opt()
                        .unwrap_or_else(|| tag.edited_at.timestamp_micros().saturating_mul(1_000));
                    let local_cand = DivergenceCandidate {
                        value: local_val.as_deref(),
                        timestamp_ns: local_ts_ns,
                        edited_at: tag.edited_at,
                        device_id: tag.edited_by,
                    };
                    let cat_edited_at = cat_tag.map(|ct| ct.edited_at).unwrap_or(cat_track.date_added);
                    let cat_edited_by = cat_tag
                        .map(|ct| ct.edited_by)
                        .unwrap_or(cat_track.filename_edited_by);
                    let cat_ts_ns = cat_edited_at
                        .timestamp_nanos_opt()
                        .unwrap_or_else(|| cat_edited_at.timestamp_micros().saturating_mul(1_000));
                    let cat_cand = DivergenceCandidate {
                        value: cat_val.as_deref(),
                        timestamp_ns: cat_ts_ns,
                        edited_at: cat_edited_at,
                        device_id: cat_edited_by,
                    };

                    let winner = resolve_initial_divergence_winner(&cat_cand, &local_cand);
                    let conflict = match winner {
                        DivergenceWinner::Incoming => build_initial_divergence_conflict(
                            new_tid,
                            &tag.field_name,
                            &local_cand,
                            &cat_cand,
                            now,
                        ),
                        DivergenceWinner::Existing => build_initial_divergence_conflict(
                            new_tid,
                            &tag.field_name,
                            &cat_cand,
                            &local_cand,
                            now,
                        ),
                    };
                    upsert_local_sync_conflict(conn, &conflict)?;
                    enqueue_outbox(
                        conn,
                        CatalogEntityType::SyncConflict,
                        &conflict.conflict_id.to_string(),
                        MutationOp::Upsert,
                        0,
                        serde_json::to_value(&conflict)?,
                        now,
                    )?;

                    if winner == DivergenceWinner::Incoming {
                        let base_version = cat_tag.map(|ct| ct.version).unwrap_or(0);
                        tag.track_id = new_tid;
                        tag.version = base_version;
                        let new_entity_id = format!("{new_tid}:{}", tag.field_name);
                        conn.execute(
                            "UPDATE sync_outbox
                             SET entity_id = ?2, base_version = ?3, payload_json = ?4
                             WHERE outbox_id = ?1",
                            params![
                                item.outbox_id,
                                new_entity_id,
                                base_version,
                                serde_json::to_string(&tag)?,
                            ],
                        )?;
                    } else {
                        outbox_ids_to_delete.push(item.outbox_id);
                    }
                }
                CatalogEntityType::PlaylistMembership => {
                    let Ok(mut m) =
                        serde_json::from_value::<PlaylistMembership>(item.payload.clone())
                    else {
                        continue;
                    };
                    let Some(cat_track) = track_remap.get(&m.track_id) else {
                        continue;
                    };
                    let new_tid = cat_track.track_id;
                    if let Some(&(ver, true)) = catalog_memberships.get(&(m.playlist_id, new_tid)) {
                        let _ = ver;
                        outbox_ids_to_delete.push(item.outbox_id);
                    } else {
                        let base_ver = catalog_memberships
                            .get(&(m.playlist_id, new_tid))
                            .map(|&(v, _)| v)
                            .unwrap_or(0);
                        m.track_id = new_tid;
                        m.version = base_ver;
                        let new_entity_id = format!("{}:{new_tid}", m.playlist_id);
                        conn.execute(
                            "UPDATE sync_outbox
                             SET entity_id = ?2, base_version = ?3, payload_json = ?4
                             WHERE outbox_id = ?1",
                            params![
                                item.outbox_id,
                                new_entity_id,
                                base_ver,
                                serde_json::to_string(&m)?,
                            ],
                        )?;
                    }
                }
                CatalogEntityType::SyncConflict => {
                    let Ok(mut sc) = serde_json::from_value::<SyncConflict>(item.payload.clone())
                    else {
                        continue;
                    };
                    if let Some(old_tid) = sc.track_id
                        && let Some(cat_track) = track_remap.get(&old_tid)
                    {
                        let new_tid = cat_track.track_id;
                        sc.track_id = Some(new_tid);
                        sc.entity_id = format!("{new_tid}:{}", sc.field_name);
                        conn.execute(
                            "UPDATE sync_outbox SET payload_json = ?2 WHERE outbox_id = ?1",
                            params![item.outbox_id, serde_json::to_string(&sc)?],
                        )?;
                        upsert_local_sync_conflict(conn, &sc)?;
                    }
                }
                CatalogEntityType::DuplicateIgnore => {}
                CatalogEntityType::Playlist
                | CatalogEntityType::Track
                | CatalogEntityType::CoverArt => {}
            }
        }

        // For any Catalog embedded tag on the target track that was completely missing (`None`) on
        // the offline copy, log an `initial_divergence` audit record too.
        for (&(new_tid, ref field_name), cat_tag) in &catalog_tags {
            if !crate::audio::EMBEDDED_TAG_FIELDS.contains(&field_name.as_str()) {
                continue;
            }
            if handled_fields_by_new_tid
                .get(&new_tid)
                .is_some_and(|set| set.contains(field_name))
            {
                continue;
            }
            let Some(cat_val) = normalize_divergence_value(cat_tag.field_value.as_deref()) else {
                continue;
            };
            let winner = DivergenceCandidate {
                value: Some(cat_val),
                timestamp_ns: cat_tag
                    .edited_at
                    .timestamp_nanos_opt()
                    .unwrap_or_else(|| cat_tag.edited_at.timestamp_micros().saturating_mul(1_000)),
                edited_at: cat_tag.edited_at,
                device_id: cat_tag.edited_by,
            };
            let loser = DivergenceCandidate {
                value: None,
                timestamp_ns: 0,
                edited_at: now,
                device_id,
            };
            let conflict =
                build_initial_divergence_conflict(new_tid, field_name, &winner, &loser, now);
            upsert_local_sync_conflict(conn, &conflict)?;
            enqueue_outbox(
                conn,
                CatalogEntityType::SyncConflict,
                &conflict.conflict_id.to_string(),
                MutationOp::Upsert,
                0,
                serde_json::to_value(&conflict)?,
                now,
            )?;
        }

        for id in outbox_ids_to_delete {
            conn.execute("DELETE FROM sync_outbox WHERE outbox_id = ?1", params![id])?;
        }

        for cat_track in track_remap.values() {
            conn.execute(
                "UPDATE local_files
                 SET track_id = ?1
                 WHERE codec = ?2 AND stream_hash = ?3",
                params![
                    cat_track.track_id.to_string(),
                    cat_track.codec,
                    cat_track.stream_hash
                ],
            )?;
        }

        // Reassign idempotency key on the surviving first outbox row after mutating payloads.
        let first_outbox_id: Option<i64> = conn
            .query_row(
                "SELECT outbox_id FROM sync_outbox ORDER BY outbox_id ASC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(first_id) = first_outbox_id {
            conn.execute(
                "UPDATE sync_outbox SET idempotency_key = ?2 WHERE outbox_id = ?1",
                params![first_id, Uuid::new_v4().to_string()],
            )?;
        }

        Ok(reconciled_track_ids)
    })
}
