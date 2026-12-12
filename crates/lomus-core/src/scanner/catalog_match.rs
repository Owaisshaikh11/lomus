use super::divergence::{
    TagDiffContext, enqueue_tag_diffs, reconcile_overlapping_track_divergence,
};
use super::state::{
    KnownCatalogState, TrackIdentityEntry, catalog_has_embedded_tags, get_local_tags_digest,
};
use super::walk::{RenameOutcome, ScannedEntry, refresh_stat, rename_file_or_defer};
use crate::audio::inspect_audio_file;
use crate::domain::{
    CatalogEntityType, LocalFileRecord, MutationOp, Playlist, PlaylistMembership, ScanSummary,
    Track,
};
use crate::error::CoreError;
use crate::fs_ops::{FsOps, can_rename_target};
use crate::sanitize::{disambiguate_canonical_filename, sanitize_canonical_filename};
use crate::store::{enqueue_outbox, upsert_local_file_tx};
use chrono::Utc;
use rusqlite::Connection;
use std::path::Path;
use uuid::Uuid;

pub(super) struct CatalogMatchContext<'a> {
    pub conn: &'a Connection,
    pub library_root: &'a Path,
    pub fs_ops: &'a dyn FsOps,
    pub device_id: Uuid,
    pub next_scan_id: i64,
    pub known: &'a mut KnownCatalogState,
    pub summary: &'a mut ScanSummary,
    pub tracks_needing_catalog_tags: &'a mut Vec<Uuid>,
    pub diverged_tracks: &'a mut Vec<Uuid>,
}

pub(super) fn match_and_record_entry(
    ctx: &mut CatalogMatchContext<'_>,
    mut entry: ScannedEntry,
) -> Result<(), CoreError> {
    let info = inspect_audio_file(&entry.file_path)?;
    ctx.summary.hashed_files += 1;
    let now = Utc::now();

    let playlist_id = ensure_playlist_for_entry(ctx, &entry, now)?;

    // Read previous tag digest under pre-rename relative_path before any canonical rename updates it.
    let prev_local_digest = get_local_tags_digest(ctx.conn, &entry.relative_path)?;
    let track_key = (info.codec.clone(), info.stream_hash.clone());

    let Some((track_id, track_in_catalog)) =
        resolve_track_for_entry(ctx, &mut entry, &info, track_key, now)?
    else {
        // Rename was deferred due to a file lock; return before mutating Catalog/local_files so
        // locked_after_scan protects the pre-rename local_files row from false deletion tombstones.
        return Ok(());
    };

    reconcile_entry_tags(
        ctx,
        &entry,
        track_id,
        track_in_catalog,
        prev_local_digest.as_deref(),
        &info,
        now,
    )?;

    if ctx.known.membership_keys.insert((playlist_id, track_id)) {
        let membership = PlaylistMembership {
            playlist_id,
            track_id,
            added_at: now,
            added_by: ctx.device_id,
            version: 0,
            deleted_at: None,
            deleted_by: None,
        };
        enqueue_outbox(
            ctx.conn,
            CatalogEntityType::PlaylistMembership,
            &format!("{playlist_id}:{track_id}"),
            MutationOp::Upsert,
            0,
            serde_json::to_value(&membership)?,
            now,
        )?;
        ctx.summary.enqueued_mutations += 1;
    }

    upsert_local_file_tx(
        ctx.conn,
        &LocalFileRecord {
            relative_path: entry.relative_path,
            playlist_name: entry.playlist_name,
            filename: entry.filename,
            file_size: entry.file_size,
            mtime_ns: entry.mtime_ns,
            codec: info.codec,
            stream_hash: info.stream_hash,
            track_id: track_in_catalog.then_some(track_id),
            last_tags_digest: info.tags_digest,
            last_seen_scan_id: ctx.next_scan_id,
        },
    )?;

    Ok(())
}

fn ensure_playlist_for_entry(
    ctx: &mut CatalogMatchContext<'_>,
    entry: &ScannedEntry,
    now: chrono::DateTime<Utc>,
) -> Result<Uuid, CoreError> {
    let playlist_key = entry.playlist_name.to_lowercase();
    if let Some(&(id, _)) = ctx.known.playlist_ids.get(&playlist_key) {
        return Ok(id);
    }

    let id = Uuid::new_v4();
    let playlist = Playlist {
        playlist_id: id,
        name: entry.playlist_name.clone(),
        name_edited_at: now,
        name_edited_by: ctx.device_id,
        version: 0,
        deleted_at: None,
        deleted_by: None,
    };
    enqueue_outbox(
        ctx.conn,
        CatalogEntityType::Playlist,
        &id.to_string(),
        MutationOp::Upsert,
        0,
        serde_json::to_value(&playlist)?,
        now,
    )?;
    ctx.known
        .playlist_ids
        .insert(playlist_key, (id, entry.playlist_name.clone()));
    ctx.summary.enqueued_mutations += 1;
    Ok(id)
}

fn resolve_track_for_entry(
    ctx: &mut CatalogMatchContext<'_>,
    entry: &mut ScannedEntry,
    info: &crate::audio::AudioInspection,
    track_key: (String, String),
    now: chrono::DateTime<Utc>,
) -> Result<Option<(Uuid, bool)>, CoreError> {
    if let Some(existing) = ctx.known.track_ids.get(&track_key) {
        let id = existing.track_id;
        let in_cat = existing.in_catalog;
        let target_name = existing.canonical_filename.clone();
        if entry.filename != target_name {
            let target_path = ctx
                .library_root
                .join(&entry.playlist_name)
                .join(&target_name);
            if can_rename_target(&entry.file_path, &target_path) {
                if matches!(
                    rename_file_or_defer(
                        ctx.conn,
                        ctx.fs_ops,
                        entry,
                        &target_path,
                        &target_name,
                        Some(id),
                        ctx.summary,
                    )?,
                    RenameOutcome::Deferred
                ) {
                    return Ok(None);
                }
                entry.filename = target_name;
                entry.relative_path = format!("{}/{}", entry.playlist_name, entry.filename);
                entry.file_path = target_path;
                refresh_stat(entry)?;
            }
        }
        return Ok(Some((id, in_cat)));
    }

    let sanitized = sanitize_canonical_filename(&entry.filename);
    let final_filename = if ctx
        .known
        .active_filenames_ci
        .contains(&sanitized.to_lowercase())
    {
        let disambig = disambiguate_canonical_filename(&sanitized, |cand| {
            ctx.known.active_filenames_ci.contains(cand)
        });
        ctx.summary.warnings.push(format!(
            "Disambiguated colliding filename '{}' -> '{}'",
            entry.filename, disambig
        ));
        disambig
    } else {
        sanitized
    };

    if final_filename != entry.filename {
        let target_path = ctx
            .library_root
            .join(&entry.playlist_name)
            .join(&final_filename);
        if matches!(
            rename_file_or_defer(
                ctx.conn,
                ctx.fs_ops,
                entry,
                &target_path,
                &final_filename,
                None,
                ctx.summary,
            )?,
            RenameOutcome::Deferred
        ) {
            return Ok(None);
        }
        entry.filename = final_filename;
        entry.relative_path = format!("{}/{}", entry.playlist_name, entry.filename);
        entry.file_path = target_path;
        refresh_stat(entry)?;
    }

    let id = Uuid::new_v4();
    let track = Track {
        track_id: id,
        codec: info.codec.clone(),
        stream_hash: info.stream_hash.clone(),
        byte_size: entry.file_size,
        duration_ms: info.duration_ms,
        sample_rate_hz: info.sample_rate_hz,
        channels: info.channels,
        bit_depth: info.bit_depth,
        canonical_filename: entry.filename.clone(),
        filename_edited_at: now,
        filename_edited_by: ctx.device_id,
        blob_state: "pending".to_string(),
        date_added: now,
        version: 0,
        deleted_at: None,
        deleted_by: None,
    };
    enqueue_outbox(
        ctx.conn,
        CatalogEntityType::Track,
        &id.to_string(),
        MutationOp::Upsert,
        0,
        serde_json::to_value(&track)?,
        now,
    )?;
    ctx.known
        .active_filenames_ci
        .insert(entry.filename.to_lowercase());
    ctx.known.track_ids.insert(
        track_key,
        TrackIdentityEntry {
            track_id: id,
            canonical_filename: entry.filename.clone(),
            in_catalog: false,
        },
    );
    ctx.known.track_fallback_mtime_ns.insert(id, entry.mtime_ns);
    ctx.summary.enqueued_mutations += 1;

    let mut tag_ctx = TagDiffContext {
        conn: ctx.conn,
        library_root: ctx.library_root,
        device_id: ctx.device_id,
        now,
        known: ctx.known,
        summary: ctx.summary,
    };
    enqueue_tag_diffs(&mut tag_ctx, id, &info.tags, entry.mtime_ns, false)?;

    Ok(Some((id, false)))
}

fn reconcile_entry_tags(
    ctx: &mut CatalogMatchContext<'_>,
    entry: &ScannedEntry,
    track_id: Uuid,
    track_in_catalog: bool,
    prev_local_digest: Option<&str>,
    info: &crate::audio::AudioInspection,
    now: chrono::DateTime<Utc>,
) -> Result<(), CoreError> {
    if prev_local_digest.is_some_and(|prev| prev != info.tags_digest) {
        let mut tag_ctx = TagDiffContext {
            conn: ctx.conn,
            library_root: ctx.library_root,
            device_id: ctx.device_id,
            now,
            known: ctx.known,
            summary: ctx.summary,
        };
        let adopted = enqueue_tag_diffs(&mut tag_ctx, track_id, &info.tags, entry.mtime_ns, true)?;
        ctx.summary.adopted_tag_edits += adopted;
    } else if prev_local_digest.is_none() {
        let mut tag_ctx = TagDiffContext {
            conn: ctx.conn,
            library_root: ctx.library_root,
            device_id: ctx.device_id,
            now,
            known: ctx.known,
            summary: ctx.summary,
        };
        let diverged = reconcile_overlapping_track_divergence(
            &mut tag_ctx,
            track_id,
            &info.tags,
            entry.mtime_ns,
        )?;
        if diverged {
            if !ctx.diverged_tracks.contains(&track_id) {
                ctx.diverged_tracks.push(track_id);
            }
            if !ctx.tracks_needing_catalog_tags.contains(&track_id) {
                ctx.tracks_needing_catalog_tags.push(track_id);
            }
        } else if track_in_catalog
            && catalog_has_embedded_tags(&ctx.known.track_tags, track_id)
            && !ctx.tracks_needing_catalog_tags.contains(&track_id)
        {
            ctx.tracks_needing_catalog_tags.push(track_id);
        }
    }
    Ok(())
}
