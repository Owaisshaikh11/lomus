use crate::audio::{
    EMBEDDED_TAG_FIELDS, EmbeddedTags, inspect_audio_file, write_tags_to_temp_and_verify_with_fs,
};
use crate::domain::{CatalogEntityType, MutationOp, PendingFsOpPayload, Track, TrackTag};
use crate::error::CoreError;
use crate::fs_ops::{read_file_stat, retry_on_sharing_violation};
use crate::store::LocalStore;
use crate::sync::SyncDiskContext;
use crate::sync::reconcile::find_track_in_catalog_or_outbox;
use rusqlite::params;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use uuid::Uuid;

pub(super) enum SingleFileTagOutcome {
    Applied,
    Deferred { attempts: i64, error: String },
}

pub(crate) fn materialize_track_tags_on_disk(
    ctx: &mut SyncDiskContext<'_>,
    track_id: Uuid,
) -> Result<(), CoreError> {
    let Some(track) = find_track_in_catalog_or_outbox(ctx.store, track_id)? else {
        return Ok(());
    };

    let locked = ctx.store.load_locked_paths()?;
    let local_entries: Vec<_> = ctx
        .store
        .list_local_files()?
        .into_iter()
        .filter(|lf| lf.codec == track.codec && lf.stream_hash == track.stream_hash)
        .collect();

    for lf in local_entries {
        if locked.files.contains(&lf.relative_path) {
            continue;
        }
        let target_path = ctx.library_root.join(&lf.relative_path);
        if !target_path.exists() {
            continue;
        }

        let desired_tags = build_desired_embedded_tags(ctx.store, track_id, &target_path)?;
        if lf.last_tags_digest == desired_tags.digest() {
            continue;
        }

        if let SingleFileTagOutcome::Deferred { attempts, error } =
            apply_track_tags_to_single_file(ctx, &lf.relative_path, &track)?
        {
            ctx.defer_op(
                &PendingFsOpPayload::WriteTags {
                    relative_path: lf.relative_path.clone(),
                    track_id,
                },
                attempts,
                &error,
                format!(
                    "Deferred tag write for locked file '{}' ({error})",
                    lf.relative_path
                ),
            )?;
        }
    }

    Ok(())
}

pub(super) fn apply_track_tags_to_single_file(
    ctx: &SyncDiskContext<'_>,
    rel_path: &str,
    track: &Track,
) -> Result<SingleFileTagOutcome, CoreError> {
    let target_path = ctx.library_root.join(rel_path);
    let desired_tags = build_desired_embedded_tags(ctx.store, track.track_id, &target_path)?;
    let desired_digest = desired_tags.digest();

    let tmp_path = match write_tags_to_temp_and_verify_with_fs(
        ctx.library_root,
        &target_path,
        &track.codec,
        &track.stream_hash,
        &desired_tags,
        ctx.fs_ops,
    ) {
        Ok(p) => p,
        Err(CoreError::Io(err)) if ctx.fs_ops.is_sharing_violation(&err) => {
            return Ok(SingleFileTagOutcome::Deferred {
                attempts: (ctx.fs_ops.retry_delays().len() + 1) as i64,
                error: err.to_string(),
            });
        }
        Err(err) => return Err(err),
    };

    let (res, attempts) = retry_on_sharing_violation(ctx.fs_ops, || {
        ctx.fs_ops.rename_file(&tmp_path, &target_path)
    });
    match res {
        Ok(()) => {
            update_local_file_stat_and_digest(ctx.store, rel_path, &target_path, &desired_digest)?;
            Ok(SingleFileTagOutcome::Applied)
        }
        Err(err) if ctx.fs_ops.is_sharing_violation(&err) => {
            let _ = fs::remove_file(&tmp_path);
            Ok(SingleFileTagOutcome::Deferred {
                attempts: attempts as i64,
                error: err.to_string(),
            })
        }
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            Err(err.into())
        }
    }
}

fn build_desired_embedded_tags(
    store: &LocalStore,
    track_id: Uuid,
    existing_file_path: &Path,
) -> Result<EmbeddedTags, CoreError> {
    let tags = store.list_track_tags(track_id)?;
    let mut map: BTreeMap<String, Option<String>> = BTreeMap::new();
    for t in tags {
        if EMBEDDED_TAG_FIELDS.contains(&t.field_name.as_str()) {
            map.insert(t.field_name, t.field_value);
        }
    }
    for item in store.pending_outbox()? {
        if item.entity_type == CatalogEntityType::TrackTag
            && item.op == MutationOp::Upsert
            && let Ok(tag) = serde_json::from_value::<TrackTag>(item.payload)
            && tag.track_id == track_id
            && EMBEDDED_TAG_FIELDS.contains(&tag.field_name.as_str())
        {
            map.insert(tag.field_name, tag.field_value);
        }
    }

    let cover_art = match map.get("cover_art_hash").and_then(|v| v.as_deref()) {
        Some(art_hash) => {
            if let Some(cached) = store.load_cached_cover_art(art_hash)? {
                Some(cached)
            } else {
                // Preserve existing embedded cover art on disk until Phase 5 downloads the new art bytes.
                inspect_audio_file(existing_file_path)
                    .ok()
                    .and_then(|insp| insp.tags.cover_art)
            }
        }
        None => None,
    };

    Ok(EmbeddedTags::from_field_map(&map, cover_art))
}

fn update_local_file_stat_and_digest(
    store: &LocalStore,
    relative_path: &str,
    path: &Path,
    tags_digest: &str,
) -> Result<(), CoreError> {
    let (file_size, mtime_ns) = read_file_stat(path)?;
    store.with_tx(|conn| {
        conn.execute(
            "UPDATE local_files
             SET file_size = ?2, mtime_ns = ?3, last_tags_digest = ?4
             WHERE relative_path = ?1",
            params![relative_path, file_size, mtime_ns, tags_digest],
        )?;
        Ok(())
    })
}
