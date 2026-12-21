use super::enqueue_outbox;
use super::state::{KnownCatalogState, TrackTagState};
use crate::audio::{EMBEDDED_TAG_FIELDS, EmbeddedTags, extract_embedded_cover_art};
use crate::domain::{
    CatalogEntityType, ConflictKind, CoverArtBlob, DivergenceWinner, MutationOp, ScanSummary,
    SyncConflict, TrackTag, truncate_utc_micros,
};
use crate::error::CoreError;
use crate::store::{
    cache_cover_art_tx, upsert_cover_art_metadata_tx, upsert_local_sync_conflict,
    upsert_local_track_tag,
};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, params};
use std::path::Path;
use uuid::Uuid;

pub(super) struct TagDiffContext<'a> {
    pub(super) conn: &'a Connection,
    pub(super) library_root: &'a Path,
    pub(super) device_id: Uuid,
    pub(super) now: DateTime<Utc>,
    pub(super) known: &'a mut KnownCatalogState,
    pub(super) summary: &'a mut ScanSummary,
}

fn mtime_ns_to_utc(mtime_ns: i64, fallback: DateTime<Utc>) -> DateTime<Utc> {
    if mtime_ns > 0
        && let Some(dt) = DateTime::from_timestamp_micros(mtime_ns.div_euclid(1_000))
    {
        return dt;
    }
    truncate_utc_micros(fallback)
}

pub(crate) struct DivergenceCandidate<'a> {
    pub value: Option<&'a str>,
    pub timestamp_ns: i64,
    pub edited_at: DateTime<Utc>,
    pub device_id: Uuid,
}

pub(crate) fn normalize_divergence_value(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}

/// Picks the deterministic `initial_divergence` winner:
/// non-empty value preferred, then newest timestamp (`mtime_ns`), then device/value tie-break.
pub(crate) fn resolve_initial_divergence_winner(
    existing: &DivergenceCandidate<'_>,
    incoming: &DivergenceCandidate<'_>,
) -> DivergenceWinner {
    let ex_val = normalize_divergence_value(existing.value);
    let in_val = normalize_divergence_value(incoming.value);
    if in_val.is_some() != ex_val.is_some() {
        return if in_val.is_some() {
            DivergenceWinner::Incoming
        } else {
            DivergenceWinner::Existing
        };
    }
    if incoming.timestamp_ns != existing.timestamp_ns {
        return if incoming.timestamp_ns > existing.timestamp_ns {
            DivergenceWinner::Incoming
        } else {
            DivergenceWinner::Existing
        };
    }
    if incoming.edited_at != existing.edited_at {
        return if incoming.edited_at > existing.edited_at {
            DivergenceWinner::Incoming
        } else {
            DivergenceWinner::Existing
        };
    }
    let in_dev = incoming.device_id.to_string();
    let ex_dev = existing.device_id.to_string();
    if in_dev != ex_dev {
        return if in_dev > ex_dev {
            DivergenceWinner::Incoming
        } else {
            DivergenceWinner::Existing
        };
    }
    if in_val.unwrap_or("") > ex_val.unwrap_or("") {
        DivergenceWinner::Incoming
    } else {
        DivergenceWinner::Existing
    }
}

pub(crate) fn build_initial_divergence_conflict(
    track_id: Uuid,
    field_name: &str,
    winner: &DivergenceCandidate<'_>,
    loser: &DivergenceCandidate<'_>,
    created_at: DateTime<Utc>,
) -> SyncConflict {
    SyncConflict {
        conflict_id: Uuid::new_v4(),
        conflict_kind: ConflictKind::InitialDivergence,
        entity_type: CatalogEntityType::TrackTag,
        entity_id: format!("{track_id}:{field_name}"),
        track_id: Some(track_id),
        playlist_id: None,
        field_name: field_name.to_string(),
        winning_value: normalize_divergence_value(winner.value).map(str::to_string),
        winning_edited_at: Some(truncate_utc_micros(winner.edited_at)),
        winning_device_id: Some(winner.device_id),
        losing_value: normalize_divergence_value(loser.value).map(str::to_string),
        losing_edited_at: Some(truncate_utc_micros(loser.edited_at)),
        losing_device_id: Some(loser.device_id),
        created_at: truncate_utc_micros(created_at),
        resolved_at: None,
        resolution: None,
        resolved_by: None,
    }
}

pub(crate) fn coalesce_track_tag_outbox(
    conn: &Connection,
    tag: &TrackTag,
    base_version: i64,
    now: DateTime<Utc>,
) -> Result<(), CoreError> {
    let entity_id = format!("{}:{}", tag.track_id, tag.field_name);
    let payload_json = serde_json::to_string(tag)?;
    let updated = conn.execute(
        "UPDATE sync_outbox
         SET payload_json = ?2, created_at = ?3
         WHERE entity_type = 'track_tag' AND entity_id = ?1",
        params![entity_id, payload_json, now.to_rfc3339()],
    )?;
    if updated == 0 {
        enqueue_outbox(
            conn,
            CatalogEntityType::TrackTag,
            &entity_id,
            MutationOp::Upsert,
            base_version,
            serde_json::to_value(tag)?,
            now,
        )?;
    }
    Ok(())
}

fn record_and_enqueue_cover_art(
    ctx: &mut TagDiffContext<'_>,
    tags: &EmbeddedTags,
    cache_bytes: bool,
) -> Result<(), CoreError> {
    if let Some(art) = &tags.cover_art {
        if cache_bytes {
            cache_cover_art_tx(ctx.conn, ctx.library_root, art)?;
        }
        if ctx.known.cover_arts.insert(art.art_hash.clone()) {
            if !cache_bytes {
                upsert_cover_art_metadata_tx(ctx.conn, art)?;
            }
            let art_blob = CoverArtBlob {
                art_hash: art.art_hash.clone(),
                mime_type: art.mime_type.clone(),
                byte_size: art.bytes.len() as i64,
                r2_key: None,
                created_at: ctx.now,
            };
            enqueue_outbox(
                ctx.conn,
                CatalogEntityType::CoverArt,
                &art.art_hash,
                MutationOp::Upsert,
                0,
                serde_json::to_value(&art_blob)?,
                ctx.now,
            )?;
            ctx.summary.enqueued_mutations += 1;
        }
    }
    Ok(())
}

pub(super) fn enqueue_tag_diffs(
    ctx: &mut TagDiffContext<'_>,
    track_id: Uuid,
    tags: &EmbeddedTags,
    entry_mtime_ns: i64,
    adopt_clears: bool,
) -> Result<usize, CoreError> {
    let mut enqueued = 0usize;
    record_and_enqueue_cover_art(ctx, tags, false)?;

    for (field_name, new_val) in tags.to_field_pairs() {
        debug_assert!(EMBEDDED_TAG_FIELDS.contains(&field_name));
        let key = (track_id, field_name.to_string());
        let existing = ctx.known.track_tags.get(&key).cloned();
        let (existing_val, base_version) = existing
            .map(|st| (st.value, st.version))
            .unwrap_or((None, 0));

        if existing_val == new_val {
            continue;
        }
        if !adopt_clears && new_val.is_none() {
            continue;
        }

        let payload = TrackTag {
            track_id,
            field_name: field_name.to_string(),
            field_value: new_val.clone(),
            edited_at: ctx.now,
            edited_by: ctx.device_id,
            version: base_version,
        };
        coalesce_track_tag_outbox(ctx.conn, &payload, base_version, ctx.now)?;
        ctx.known.track_tags.insert(
            key,
            TrackTagState {
                value: new_val,
                version: base_version,
                timestamp_ns: entry_mtime_ns,
                edited_at: ctx.now,
                edited_by: ctx.device_id,
            },
        );
        ctx.summary.enqueued_mutations += 1;
        enqueued += 1;
    }

    Ok(enqueued)
}

pub(super) fn reconcile_overlapping_track_divergence(
    ctx: &mut TagDiffContext<'_>,
    track_id: Uuid,
    codec: &str,
    stream_hash: &str,
    tags: &EmbeddedTags,
    entry_mtime_ns: i64,
) -> Result<bool, CoreError> {
    // Index metadata + dimensions without writing `.lomus/art/`; bytes are cached below
    // only when `cover_art_hash` actually diverges between duplicate files.
    record_and_enqueue_cover_art(ctx, tags, false)?;

    let fallback_ts = ctx
        .known
        .track_fallback_mtime_ns
        .get(&track_id)
        .copied()
        .unwrap_or(0);
    let incoming_edited_at = mtime_ns_to_utc(entry_mtime_ns, ctx.now);
    let mut any_diverged = false;

    for (field_name, incoming_val) in tags.to_field_pairs() {
        let key = (track_id, field_name.to_string());
        let existing = ctx
            .known
            .track_tags
            .get(&key)
            .cloned()
            .unwrap_or_else(|| TrackTagState {
                value: None,
                version: 0,
                timestamp_ns: fallback_ts,
                edited_at: mtime_ns_to_utc(fallback_ts, ctx.now),
                edited_by: ctx.device_id,
            });

        let ex_norm = normalize_divergence_value(existing.value.as_deref()).map(str::to_string);
        let in_norm = normalize_divergence_value(incoming_val.as_deref()).map(str::to_string);
        if ex_norm == in_norm {
            continue;
        }

        any_diverged = true;
        if field_name == "cover_art_hash" {
            // Preserve both incoming and existing Cover Art bytes before convergence overwrites the loser.
            record_and_enqueue_cover_art(ctx, tags, true)?;
            if let Some(existing_hash) = ex_norm.as_deref() {
                cache_existing_track_cover_art_tx(
                    ctx.conn,
                    ctx.library_root,
                    track_id,
                    codec,
                    stream_hash,
                    existing_hash,
                )?;
            }
        }
        let existing_cand = DivergenceCandidate {
            value: ex_norm.as_deref(),
            timestamp_ns: existing.timestamp_ns,
            edited_at: existing.edited_at,
            device_id: existing.edited_by,
        };
        let incoming_cand = DivergenceCandidate {
            value: in_norm.as_deref(),
            timestamp_ns: entry_mtime_ns,
            edited_at: incoming_edited_at,
            device_id: ctx.device_id,
        };

        let winner = resolve_initial_divergence_winner(&existing_cand, &incoming_cand);
        let conflict = match winner {
            DivergenceWinner::Incoming => build_initial_divergence_conflict(
                track_id,
                field_name,
                &incoming_cand,
                &existing_cand,
                ctx.now,
            ),
            DivergenceWinner::Existing => build_initial_divergence_conflict(
                track_id,
                field_name,
                &existing_cand,
                &incoming_cand,
                ctx.now,
            ),
        };
        upsert_local_sync_conflict(ctx.conn, &conflict)?;
        enqueue_outbox(
            ctx.conn,
            CatalogEntityType::SyncConflict,
            &conflict.conflict_id.to_string(),
            MutationOp::Upsert,
            0,
            serde_json::to_value(&conflict)?,
            ctx.now,
        )?;
        ctx.summary.enqueued_mutations += 1;

        if winner == DivergenceWinner::Incoming {
            let tag = TrackTag {
                track_id,
                field_name: field_name.to_string(),
                field_value: in_norm.clone(),
                edited_at: ctx.now,
                edited_by: ctx.device_id,
                version: existing.version,
            };
            coalesce_track_tag_outbox(ctx.conn, &tag, existing.version, ctx.now)?;
            if existing.version > 0 {
                // Keep local Catalog mirror consistent until next sync pulls server bump.
                upsert_local_track_tag(ctx.conn, &tag)?;
            }
            ctx.known.track_tags.insert(
                key,
                TrackTagState {
                    value: in_norm,
                    version: existing.version,
                    timestamp_ns: entry_mtime_ns,
                    edited_at: ctx.now,
                    edited_by: ctx.device_id,
                },
            );
            ctx.summary.enqueued_mutations += 1;
        }
    }

    Ok(any_diverged)
}

fn cache_existing_track_cover_art_tx(
    conn: &Connection,
    library_root: &Path,
    track_id: Uuid,
    codec: &str,
    stream_hash: &str,
    expected_hash: &str,
) -> Result<(), CoreError> {
    let mut stmt = conn.prepare(
        "SELECT relative_path FROM local_files
         WHERE track_id = ?1 OR (codec = ?2 AND stream_hash = ?3)
         ORDER BY relative_path ASC",
    )?;
    let rel_paths: Vec<String> = stmt
        .query_map(params![track_id.to_string(), codec, stream_hash], |row| {
            row.get(0)
        })?
        .collect::<Result<_, _>>()?;
    drop(stmt);

    for rel in rel_paths {
        let full = library_root.join(rel);
        if !full.is_file() {
            continue;
        }
        if let Ok(Some(art)) = extract_embedded_cover_art(&full, expected_hash) {
            cache_cover_art_tx(conn, library_root, &art)?;
            break;
        }
    }
    Ok(())
}
