use crate::audio::{
    CoverArtData, EMBEDDED_TAG_FIELDS, EmbeddedTags, inspect_audio_file,
    write_tags_to_temp_and_verify,
};
use crate::credentials::CredentialStore;
use crate::domain::{
    CatalogEntityType, CoverArtBlob, MutationOp, PendingFsOp, PendingFsOpKind, Playlist,
    ScanSummary, Track, TrackTag, validate_track_tag_field,
};
use crate::error::CoreError;
use crate::fs_ops::{FsOps, RealFsOps, retry_on_sharing_violation};
use crate::protocol::{
    ApiErrorBody, CatalogDeltaEntry, CatalogDeltasResponse, CatalogMutationsRequest,
    CatalogMutationsResponse, CollisionErrorDetails, InitDeviceRequest, InitDeviceResponse,
    MutationItem,
};
use crate::sanitize::{disambiguate_canonical_filename, disambiguate_playlist_name};
use crate::scanner::{enqueue_outbox, scan_library_with_fs, update_local_files_for_dir_rename};
use crate::store::{LocalStore, enqueue_pending_fs_op_tx, upsert_local_cover_art};
use chrono::Utc;
use reqwest::StatusCode;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;
use uuid::Uuid;

/// Arguments for initializing a **Device** via `POST /devices/init`.
pub struct InitOptions<'a> {
    pub server_url: &'a str,
    pub name: &'a str,
    pub platform: &'a str,
    pub bootstrap_secret: &'a str,
    pub library_root: &'a Path,
}

/// Summary returned by [`sync_device`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SyncSummary {
    pub scan: ScanSummary,
    pub pushed_mutations: usize,
    pub pulled_deltas: usize,
    pub last_pulled_seq: i64,
    pub drained_fs_ops: usize,
    pub deferred_fs_ops: usize,
    pub warnings: Vec<String>,
}

/// Registers a **Device** with `lomus-server` and persists credentials + registration locally.
pub async fn init_device(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    opts: InitOptions<'_>,
) -> Result<InitDeviceResponse, CoreError> {
    let base_url = opts.server_url.trim_end_matches('/');
    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{base_url}/devices/init"))
        .json(&InitDeviceRequest {
            name: opts.name.to_string(),
            platform: opts.platform.to_string(),
            bootstrap_secret: opts.bootstrap_secret.to_string(),
            tls_fingerprint: None,
        })
        .send()
        .await?;

    let status = resp.status();
    if !status.is_success() {
        return Err(parse_http_error(
            status,
            resp.text().await.unwrap_or_default(),
        ));
    }

    let body: InitDeviceResponse = resp.json().await?;
    credentials.save_token(body.device_id, &body.bearer_token)?;
    store.set_device_registration(body.device_id, base_url, opts.library_root)?;

    Ok(body)
}

/// Updates embedded tags and/or **Catalog**-only fields (`rating`, `notes`) for a **Track**.
///
/// Embedded tag changes are written atomically via `<Library Root>/.lomus/tmp/` with stream-hash
/// verification and sharing-violation deferral; `rating` and `notes` never mutate audio files.
pub fn update_track_tags(
    store: &LocalStore,
    track_id: Uuid,
    updates: &[(&str, Option<&str>)],
    cover_art: Option<&CoverArtData>,
    fs_ops: &dyn FsOps,
) -> Result<Vec<String>, CoreError> {
    let device_id = store.get_device_id()?.ok_or(CoreError::NotInitialized)?;
    let library_root = store.get_library_root()?.ok_or(CoreError::NotInitialized)?;

    for &(field, value) in updates {
        validate_track_tag_field(field, value).map_err(CoreError::InvalidTagField)?;
    }

    let now = Utc::now();
    let mut embedded_touched = cover_art.is_some();

    if let Some(art) = cover_art {
        store.cache_cover_art(&library_root, art)?;
    }

    store.with_tx(|conn| {
        if let Some(art) = cover_art {
            let exists: Option<String> = conn
                .query_row(
                    "SELECT art_hash FROM cover_art_blobs WHERE art_hash = ?1",
                    params![art.art_hash],
                    |row| row.get(0),
                )
                .optional()?;
            let blob = CoverArtBlob {
                art_hash: art.art_hash.clone(),
                mime_type: art.mime_type.clone(),
                byte_size: art.bytes.len() as i64,
                r2_key: None,
                created_at: now,
            };
            if exists.is_none() {
                upsert_local_cover_art(conn, &blob)?;
            }
            enqueue_outbox(
                conn,
                CatalogEntityType::CoverArt,
                &art.art_hash,
                MutationOp::Upsert,
                0,
                serde_json::to_value(&blob)?,
                now,
            )?;
        }

        for &(field_name, field_value) in updates {
            if EMBEDDED_TAG_FIELDS.contains(&field_name) {
                embedded_touched = true;
            }
            let normalized = field_value
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let existing_version: i64 = conn
                .query_row(
                    "SELECT version FROM track_tags WHERE track_id = ?1 AND field_name = ?2",
                    params![track_id.to_string(), field_name],
                    |row| row.get(0),
                )
                .optional()?
                .unwrap_or(0);

            let tag = TrackTag {
                track_id,
                field_name: field_name.to_string(),
                field_value: normalized.clone(),
                edited_at: now,
                edited_by: device_id,
                version: existing_version,
            };
            enqueue_outbox(
                conn,
                CatalogEntityType::TrackTag,
                &format!("{track_id}:{field_name}"),
                MutationOp::Upsert,
                existing_version,
                serde_json::to_value(&tag)?,
                now,
            )?;

            conn.execute(
                "INSERT INTO track_tags (
                    track_id, field_name, field_value, edited_at, edited_by, version
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(track_id, field_name) DO UPDATE SET
                    field_value = excluded.field_value,
                    edited_at = excluded.edited_at,
                    edited_by = excluded.edited_by",
                params![
                    track_id.to_string(),
                    field_name,
                    normalized,
                    now.to_rfc3339(),
                    device_id.to_string(),
                    existing_version,
                ],
            )?;
        }

        Ok(())
    })?;

    let mut warnings = Vec::new();
    if embedded_touched {
        let mut deferred = 0usize;
        materialize_track_tags_on_disk(
            store,
            &library_root,
            track_id,
            fs_ops,
            &mut deferred,
            &mut warnings,
        )?;
    }
    Ok(warnings)
}

/// Pulls monotonic `catalog_seq` deltas, scans local audio files, and pushes `sync_outbox`.
pub async fn sync_device(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
) -> Result<SyncSummary, CoreError> {
    sync_device_with_fs(store, credentials, &RealFsOps).await
}

/// Runs [`sync_device`] using a caller-supplied [`FsOps`] OS-edge adapter.
pub async fn sync_device_with_fs(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    fs_ops: &dyn FsOps,
) -> Result<SyncSummary, CoreError> {
    let device_id = store.get_device_id()?.ok_or(CoreError::NotInitialized)?;
    let server_url = store.get_server_url()?.ok_or(CoreError::NotInitialized)?;
    let library_root = store.get_library_root()?.ok_or(CoreError::NotInitialized)?;
    let token = credentials
        .load_token(device_id)?
        .ok_or(CoreError::NotInitialized)?;

    let mut warnings = Vec::new();
    let mut deferred_fs_ops = 0usize;

    // 0. Drain deferred sharing-violation operations before scanning new diffs.
    let drained_fs_ops = drain_pending_fs_ops(
        store,
        &library_root,
        fs_ops,
        &mut deferred_fs_ops,
        &mut warnings,
    )?;

    let client = reqwest::Client::new();

    // 1. Pull Catalog deltas before scanning so local files match existing Catalog identities.
    let initial_deltas = pull_deltas(store, &client, &server_url, &token).await?;
    let mut pulled_deltas = initial_deltas.len();
    materialize_pulled_deltas(
        store,
        &library_root,
        &initial_deltas,
        fs_ops,
        &mut deferred_fs_ops,
        &mut warnings,
    )?;

    // 2. Scan <Library Root>/<Playlist>/<Track> and enqueue pending mutations.
    let scan = scan_library_with_fs(store, &library_root, fs_ops)?;
    deferred_fs_ops += scan.deferred_fs_ops;
    warnings.extend(scan.warnings.clone());

    // 3. Push pending sync_outbox batches, retiring only mutations confirmed in `applied`,
    //    and auto-disambiguating `409 case_collision` responses with ` (2)`.
    let mut pushed_mutations = 0usize;
    let mut collision_retries = 0usize;
    loop {
        let outbox = store.pending_outbox()?;
        if outbox.is_empty() {
            break;
        }

        let batch_idempotency_key = outbox[0].idempotency_key;
        let all_outbox_ids: Vec<i64> = outbox.iter().map(|item| item.outbox_id).collect();
        let mutations: Vec<MutationItem> = outbox
            .iter()
            .map(|item| MutationItem {
                entity_type: item.entity_type,
                entity_id: item.entity_id.clone(),
                op: item.op,
                base_version: item.base_version,
                payload: item.payload.clone(),
            })
            .collect();

        let push_resp = client
            .post(format!("{server_url}/catalog/mutations"))
            .bearer_auth(&token)
            .json(&CatalogMutationsRequest {
                idempotency_key: batch_idempotency_key,
                mutations,
            })
            .send()
            .await;

        match push_resp {
            Ok(resp) if resp.status().is_success() => {
                let committed: CatalogMutationsResponse = resp.json().await?;
                let applied_keys: HashSet<(CatalogEntityType, &str)> = committed
                    .applied
                    .iter()
                    .map(|a| (a.entity_type, a.entity_id.as_str()))
                    .collect();
                let committed_ids: Vec<i64> = outbox
                    .iter()
                    .filter(|item| {
                        applied_keys.contains(&(item.entity_type, item.entity_id.as_str()))
                    })
                    .map(|item| item.outbox_id)
                    .collect();

                if committed_ids.is_empty() {
                    break;
                }
                pushed_mutations += committed_ids.len();
                store.remove_outbox_items(&committed_ids)?;
            }
            Ok(resp) => {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                if status == StatusCode::CONFLICT
                    && collision_retries < 5
                    && let Ok(parsed) = serde_json::from_str::<ApiErrorBody>(&body)
                    && parsed.code == "case_collision"
                {
                    collision_retries += 1;
                    let latest = pull_deltas(store, &client, &server_url, &token).await?;
                    pulled_deltas += latest.len();
                    materialize_pulled_deltas(
                        store,
                        &library_root,
                        &latest,
                        fs_ops,
                        &mut deferred_fs_ops,
                        &mut warnings,
                    )?;
                    resolve_case_collision_in_outbox(
                        store,
                        &library_root,
                        parsed.collision.as_ref(),
                        fs_ops,
                        &mut deferred_fs_ops,
                        &mut warnings,
                    )?;
                    continue;
                }

                let err = parse_http_error(status, body);
                store.record_outbox_error(&all_outbox_ids, &err.to_string())?;
                return Err(err);
            }
            Err(err) => {
                let core_err = CoreError::from(err);
                store.record_outbox_error(&all_outbox_ids, &core_err.to_string())?;
                return Err(core_err);
            }
        }
    }

    if pushed_mutations > 0 {
        let post_push = pull_deltas(store, &client, &server_url, &token).await?;
        pulled_deltas += post_push.len();
    }

    let last_pulled_seq = store.get_last_pulled_seq()?;
    Ok(SyncSummary {
        scan,
        pushed_mutations,
        pulled_deltas,
        last_pulled_seq,
        drained_fs_ops,
        deferred_fs_ops,
        warnings,
    })
}

async fn pull_deltas(
    store: &LocalStore,
    client: &reqwest::Client,
    server_url: &str,
    token: &str,
) -> Result<Vec<CatalogDeltaEntry>, CoreError> {
    let since_seq = store.get_last_pulled_seq()?;
    let resp = client
        .get(format!("{server_url}/catalog/deltas"))
        .query(&[("since_seq", since_seq)])
        .bearer_auth(token)
        .send()
        .await?;

    let status = resp.status();
    if !status.is_success() {
        return Err(parse_http_error(
            status,
            resp.text().await.unwrap_or_default(),
        ));
    }

    let body: CatalogDeltasResponse = resp.json().await?;
    store.apply_deltas_and_advance_seq(&body.deltas, body.current_seq)?;
    Ok(body.deltas)
}

fn drain_pending_fs_ops(
    store: &LocalStore,
    library_root: &Path,
    fs_ops: &dyn FsOps,
    deferred_count: &mut usize,
    warnings: &mut Vec<String>,
) -> Result<usize, CoreError> {
    let ops = store.list_pending_fs_ops()?;
    let mut drained = 0usize;

    for op in ops {
        match op.op_kind {
            PendingFsOpKind::RenameDir => {
                let from_name = op.payload["from_name"].as_str().unwrap_or_default();
                let to_name = op.payload["to_name"].as_str().unwrap_or_default();
                let from_path = library_root.join(from_name);
                let to_path = library_root.join(to_name);
                if !from_path.exists() && to_path.exists() {
                    store.remove_pending_fs_op(op.op_id)?;
                    drained += 1;
                    continue;
                }
                let (res, attempts) =
                    retry_on_sharing_violation(fs_ops, || fs_ops.rename_dir(&from_path, &to_path));
                match res {
                    Ok(()) => {
                        store.with_tx(|conn| {
                            update_local_files_for_dir_rename(conn, from_name, to_name)
                        })?;
                        store.remove_pending_fs_op(op.op_id)?;
                        drained += 1;
                    }
                    Err(err) if fs_ops.is_sharing_violation(&err) => {
                        store.record_pending_fs_op_error(
                            op.op_id,
                            attempts as i64,
                            &err.to_string(),
                        )?;
                        *deferred_count += 1;
                        warnings.push(format!(
                            "Deferred playlist rename '{}' -> '{}' still locked ({err})",
                            from_name, to_name
                        ));
                    }
                    Err(err) => return Err(err.into()),
                }
            }
            PendingFsOpKind::RenameFile => {
                let from_rel = op.payload["from_relative_path"]
                    .as_str()
                    .unwrap_or_default();
                let to_rel = op.payload["to_relative_path"].as_str().unwrap_or_default();
                let from_path = library_root.join(from_rel);
                let to_path = library_root.join(to_rel);
                if !from_path.exists() && to_path.exists() {
                    store.remove_pending_fs_op(op.op_id)?;
                    drained += 1;
                    continue;
                }
                let (res, attempts) =
                    retry_on_sharing_violation(fs_ops, || fs_ops.rename_file(&from_path, &to_path));
                match res {
                    Ok(()) => {
                        let new_filename = to_path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or_default()
                            .to_string();
                        store.with_tx(|conn| {
                            conn.execute(
                                "UPDATE local_files
                                 SET relative_path = ?2, filename = ?3
                                 WHERE relative_path = ?1",
                                params![from_rel, to_rel, new_filename],
                            )?;
                            Ok(())
                        })?;
                        store.remove_pending_fs_op(op.op_id)?;
                        drained += 1;
                    }
                    Err(err) if fs_ops.is_sharing_violation(&err) => {
                        store.record_pending_fs_op_error(
                            op.op_id,
                            attempts as i64,
                            &err.to_string(),
                        )?;
                        *deferred_count += 1;
                        warnings.push(format!(
                            "Deferred file rename '{}' -> '{}' still locked ({err})",
                            from_rel, to_rel
                        ));
                    }
                    Err(err) => return Err(err.into()),
                }
            }
            PendingFsOpKind::WriteTags => {
                if drain_write_tags_op(store, library_root, &op, fs_ops, deferred_count, warnings)?
                {
                    drained += 1;
                }
            }
        }
    }

    Ok(drained)
}

fn drain_write_tags_op(
    store: &LocalStore,
    library_root: &Path,
    op: &PendingFsOp,
    fs_ops: &dyn FsOps,
    deferred_count: &mut usize,
    warnings: &mut Vec<String>,
) -> Result<bool, CoreError> {
    let rel_path = op.payload["relative_path"].as_str().unwrap_or_default();
    let track_id_str = op.payload["track_id"].as_str().unwrap_or_default();
    let track_id = Uuid::parse_str(track_id_str)?;
    let target_path = library_root.join(rel_path);
    if !target_path.exists() {
        store.remove_pending_fs_op(op.op_id)?;
        return Ok(true);
    }

    let Some(track) = store
        .list_tracks()?
        .into_iter()
        .find(|t| t.track_id == track_id)
    else {
        store.remove_pending_fs_op(op.op_id)?;
        return Ok(true);
    };

    let desired_tags = build_desired_embedded_tags(store, track_id, &target_path)?;
    let tmp_path = write_tags_to_temp_and_verify(
        library_root,
        &target_path,
        &track.codec,
        &track.stream_hash,
        &desired_tags,
    )?;

    let (res, attempts) =
        retry_on_sharing_violation(fs_ops, || fs_ops.rename_file(&tmp_path, &target_path));
    match res {
        Ok(()) => {
            update_local_file_stat_and_digest(
                store,
                rel_path,
                &target_path,
                &desired_tags.digest(),
            )?;
            store.remove_pending_fs_op(op.op_id)?;
            Ok(true)
        }
        Err(err) if fs_ops.is_sharing_violation(&err) => {
            let _ = fs::remove_file(&tmp_path);
            store.record_pending_fs_op_error(op.op_id, attempts as i64, &err.to_string())?;
            *deferred_count += 1;
            warnings.push(format!(
                "Deferred tag write for '{}' still locked ({err})",
                rel_path
            ));
            Ok(false)
        }
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            Err(err.into())
        }
    }
}

fn materialize_pulled_deltas(
    store: &LocalStore,
    library_root: &Path,
    deltas: &[CatalogDeltaEntry],
    fs_ops: &dyn FsOps,
    deferred_count: &mut usize,
    warnings: &mut Vec<String>,
) -> Result<(), CoreError> {
    if deltas.is_empty() {
        return Ok(());
    }

    let mut renamed_tracks = HashSet::new();
    let mut tagged_tracks = HashSet::new();

    for delta in deltas {
        match delta.entity_type {
            CatalogEntityType::Track => {
                if let Ok(t) = serde_json::from_value::<Track>(delta.payload.clone()) {
                    renamed_tracks.insert(t.track_id);
                }
            }
            CatalogEntityType::TrackTag => {
                if let Ok(tag) = serde_json::from_value::<TrackTag>(delta.payload.clone())
                    && EMBEDDED_TAG_FIELDS.contains(&tag.field_name.as_str())
                {
                    tagged_tracks.insert(tag.track_id);
                }
            }
            CatalogEntityType::Playlist => {
                if let Ok(playlist) = serde_json::from_value::<Playlist>(delta.payload.clone()) {
                    align_local_playlist_dir(
                        store,
                        library_root,
                        &playlist,
                        fs_ops,
                        deferred_count,
                        warnings,
                    )?;
                }
            }
            CatalogEntityType::PlaylistMembership | CatalogEntityType::CoverArt => {}
        }
    }

    for track_id in renamed_tracks {
        align_local_track_filenames(
            store,
            library_root,
            track_id,
            fs_ops,
            deferred_count,
            warnings,
        )?;
    }

    for track_id in tagged_tracks {
        materialize_track_tags_on_disk(
            store,
            library_root,
            track_id,
            fs_ops,
            deferred_count,
            warnings,
        )?;
    }

    Ok(())
}

fn align_local_playlist_dir(
    store: &LocalStore,
    library_root: &Path,
    playlist: &Playlist,
    fs_ops: &dyn FsOps,
    deferred_count: &mut usize,
    warnings: &mut Vec<String>,
) -> Result<(), CoreError> {
    let pending_outbox_collides = store.pending_outbox()?.into_iter().any(|item| {
        item.entity_type == CatalogEntityType::Playlist
            && serde_json::from_value::<Playlist>(item.payload)
                .ok()
                .is_some_and(|p| {
                    p.playlist_id != playlist.playlist_id
                        && p.name.eq_ignore_ascii_case(&playlist.name)
                })
    });
    if pending_outbox_collides {
        return Ok(());
    }

    let member_track_ids: HashSet<Uuid> = store
        .list_playlist_memberships()?
        .into_iter()
        .filter(|m| m.playlist_id == playlist.playlist_id && m.deleted_at.is_none())
        .map(|m| m.track_id)
        .collect();

    let old_names: HashSet<String> = store
        .list_local_files()?
        .into_iter()
        .filter(|lf| {
            lf.playlist_name.eq_ignore_ascii_case(&playlist.name)
                && lf.playlist_name != playlist.name
                && lf
                    .track_id
                    .is_some_and(|tid| member_track_ids.contains(&tid))
        })
        .map(|lf| lf.playlist_name)
        .collect();

    for old_name in old_names {
        let from_path = library_root.join(&old_name);
        let to_path = library_root.join(&playlist.name);
        if !from_path.exists() || to_path.exists() {
            continue;
        }
        let (res, attempts) =
            retry_on_sharing_violation(fs_ops, || fs_ops.rename_dir(&from_path, &to_path));
        match res {
            Ok(()) => {
                store.with_tx(|conn| {
                    update_local_files_for_dir_rename(conn, &old_name, &playlist.name)
                })?;
            }
            Err(err) if fs_ops.is_sharing_violation(&err) => {
                store.enqueue_pending_fs_op(
                    PendingFsOpKind::RenameDir,
                    serde_json::json!({
                        "from_name": old_name,
                        "to_name": playlist.name,
                    }),
                    attempts as i64,
                    &err.to_string(),
                )?;
                *deferred_count += 1;
                warnings.push(format!(
                    "Deferred playlist rename '{}' -> '{}' ({err})",
                    old_name, playlist.name
                ));
            }
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

fn align_local_track_filenames(
    store: &LocalStore,
    library_root: &Path,
    track_id: Uuid,
    fs_ops: &dyn FsOps,
    deferred_count: &mut usize,
    warnings: &mut Vec<String>,
) -> Result<(), CoreError> {
    let Some(track) = store
        .list_tracks()?
        .into_iter()
        .find(|t| t.track_id == track_id)
    else {
        return Ok(());
    };

    let matching_files: Vec<_> = store
        .list_local_files()?
        .into_iter()
        .filter(|lf| {
            lf.codec == track.codec
                && lf.stream_hash == track.stream_hash
                && lf.filename != track.canonical_filename
        })
        .collect();

    for lf in matching_files {
        let from_path = library_root.join(&lf.relative_path);
        let to_rel = format!("{}/{}", lf.playlist_name, track.canonical_filename);
        let to_path = library_root.join(&to_rel);
        if !from_path.exists() || to_path.exists() {
            continue;
        }
        let (res, attempts) =
            retry_on_sharing_violation(fs_ops, || fs_ops.rename_file(&from_path, &to_path));
        match res {
            Ok(()) => {
                store.with_tx(|conn| {
                    conn.execute(
                        "UPDATE local_files
                         SET relative_path = ?2, filename = ?3, track_id = ?4
                         WHERE relative_path = ?1",
                        params![
                            lf.relative_path,
                            to_rel,
                            track.canonical_filename,
                            track_id.to_string()
                        ],
                    )?;
                    Ok(())
                })?;
            }
            Err(err) if fs_ops.is_sharing_violation(&err) => {
                store.enqueue_pending_fs_op(
                    PendingFsOpKind::RenameFile,
                    serde_json::json!({
                        "from_relative_path": lf.relative_path,
                        "to_relative_path": to_rel,
                        "track_id": track_id.to_string(),
                    }),
                    attempts as i64,
                    &err.to_string(),
                )?;
                *deferred_count += 1;
                warnings.push(format!(
                    "Deferred filename sync '{}' -> '{}' ({err})",
                    lf.relative_path, to_rel
                ));
            }
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

fn materialize_track_tags_on_disk(
    store: &LocalStore,
    library_root: &Path,
    track_id: Uuid,
    fs_ops: &dyn FsOps,
    deferred_count: &mut usize,
    warnings: &mut Vec<String>,
) -> Result<(), CoreError> {
    let Some(track) = store
        .list_tracks()?
        .into_iter()
        .find(|t| t.track_id == track_id)
    else {
        return Ok(());
    };

    let locked_write_paths: HashSet<String> = store
        .list_pending_fs_ops()?
        .into_iter()
        .filter(|op| op.op_kind == PendingFsOpKind::WriteTags)
        .filter_map(|op| op.payload["relative_path"].as_str().map(str::to_string))
        .collect();

    let local_copies: Vec<_> = store
        .list_local_files()?
        .into_iter()
        .filter(|lf| lf.codec == track.codec && lf.stream_hash == track.stream_hash)
        .collect();

    for lf in local_copies {
        if locked_write_paths.contains(&lf.relative_path) {
            continue;
        }
        let target_path = library_root.join(&lf.relative_path);
        if !target_path.exists() {
            continue;
        }

        let desired_tags = build_desired_embedded_tags(store, track_id, &target_path)?;
        let desired_digest = desired_tags.digest();
        if lf.last_tags_digest == desired_digest {
            continue;
        }

        let tmp_path = write_tags_to_temp_and_verify(
            library_root,
            &target_path,
            &track.codec,
            &track.stream_hash,
            &desired_tags,
        )?;

        let (res, attempts) =
            retry_on_sharing_violation(fs_ops, || fs_ops.rename_file(&tmp_path, &target_path));
        match res {
            Ok(()) => {
                update_local_file_stat_and_digest(
                    store,
                    &lf.relative_path,
                    &target_path,
                    &desired_digest,
                )?;
            }
            Err(err) if fs_ops.is_sharing_violation(&err) => {
                let _ = fs::remove_file(&tmp_path);
                store.enqueue_pending_fs_op(
                    PendingFsOpKind::WriteTags,
                    serde_json::json!({
                        "relative_path": lf.relative_path,
                        "track_id": track_id.to_string(),
                    }),
                    attempts as i64,
                    &err.to_string(),
                )?;
                *deferred_count += 1;
                warnings.push(format!(
                    "Deferred tag write for locked file '{}' ({err})",
                    lf.relative_path
                ));
            }
            Err(err) => {
                let _ = fs::remove_file(&tmp_path);
                return Err(err.into());
            }
        }
    }

    Ok(())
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

    let cover_art = match map.get("cover_art_hash").and_then(|v| v.as_deref()) {
        Some(art_hash) => {
            if let Some(cached) = store.load_cached_cover_art(art_hash)? {
                Some(cached)
            } else {
                // Preserve any existing embedded cover art on disk until Phase 5 downloads the new art bytes.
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
    let meta = fs::metadata(path)?;
    let file_size = meta.len() as i64;
    let mtime_ns = meta
        .modified()?
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0);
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

fn resolve_case_collision_in_outbox(
    store: &LocalStore,
    library_root: &Path,
    collision: Option<&CollisionErrorDetails>,
    fs_ops: &dyn FsOps,
    deferred_count: &mut usize,
    warnings: &mut Vec<String>,
) -> Result<(), CoreError> {
    store.with_tx(|conn| {
        let mut active_playlists_ci: HashMap<String, Uuid> = HashMap::new();
        {
            let mut stmt =
                conn.prepare("SELECT playlist_id, name FROM playlists WHERE deleted_at IS NULL")?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (id, name) = row?;
                active_playlists_ci.insert(name.to_lowercase(), Uuid::parse_str(&id)?);
            }
        }

        let mut active_tracks_ci: HashMap<String, Uuid> = HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT track_id, canonical_filename FROM tracks WHERE deleted_at IS NULL",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (id, name) = row?;
                active_tracks_ci.insert(name.to_lowercase(), Uuid::parse_str(&id)?);
            }
        }

        let outbox = crate::store::read_pending_outbox(conn)?;

        for item in &outbox {
            match item.entity_type {
                CatalogEntityType::Playlist => {
                    let mut playlist: Playlist = serde_json::from_value(item.payload.clone())?;
                    let is_targeted = collision.is_some_and(|c| {
                        c.entity_type == CatalogEntityType::Playlist
                            && c.entity_id == item.entity_id
                    });
                    let collides_in_catalog = active_playlists_ci
                        .get(&playlist.name.to_lowercase())
                        .is_some_and(|&id| id != playlist.playlist_id);
                    if !is_targeted && !collides_in_catalog {
                        continue;
                    }

                    let old_name = playlist.name.clone();
                    let disambig = disambiguate_playlist_name(&old_name, |cand| {
                        active_playlists_ci
                            .get(cand)
                            .is_some_and(|&id| id != playlist.playlist_id)
                    });
                    if disambig == old_name {
                        continue;
                    }

                    let from_dir = library_root.join(&old_name);
                    let to_dir = library_root.join(&disambig);
                    if from_dir.exists() && !to_dir.exists() {
                        let (res, attempts) = retry_on_sharing_violation(fs_ops, || {
                            fs_ops.rename_dir(&from_dir, &to_dir)
                        });
                        match res {
                            Ok(()) => {
                                update_local_files_for_dir_rename(conn, &old_name, &disambig)?;
                            }
                            Err(err) if fs_ops.is_sharing_violation(&err) => {
                                enqueue_pending_fs_op_tx(
                                    conn,
                                    PendingFsOpKind::RenameDir,
                                    &serde_json::json!({
                                        "from_name": old_name,
                                        "to_name": disambig,
                                    }),
                                    attempts as i64,
                                    &err.to_string(),
                                    &Utc::now().to_rfc3339(),
                                )?;
                                *deferred_count += 1;
                            }
                            Err(err) => return Err(err.into()),
                        }
                    }

                    active_playlists_ci.insert(disambig.to_lowercase(), playlist.playlist_id);
                    playlist.name = disambig.clone();
                    conn.execute(
                        "UPDATE sync_outbox SET payload_json = ?2 WHERE outbox_id = ?1",
                        params![item.outbox_id, serde_json::to_string(&playlist)?],
                    )?;
                    warnings.push(format!(
                        "Disambiguated colliding Playlist '{}' -> '{}'",
                        old_name, disambig
                    ));
                }
                CatalogEntityType::Track => {
                    let mut track: Track = serde_json::from_value(item.payload.clone())?;
                    let is_targeted = collision.is_some_and(|c| {
                        c.entity_type == CatalogEntityType::Track && c.entity_id == item.entity_id
                    });
                    let collides_in_catalog = active_tracks_ci
                        .get(&track.canonical_filename.to_lowercase())
                        .is_some_and(|&id| id != track.track_id);
                    if !is_targeted && !collides_in_catalog {
                        continue;
                    }

                    let old_name = track.canonical_filename.clone();
                    let disambig = disambiguate_canonical_filename(&old_name, |cand| {
                        active_tracks_ci
                            .get(cand)
                            .is_some_and(|&id| id != track.track_id)
                    });
                    if disambig == old_name {
                        continue;
                    }

                    rename_local_files_for_track_collision(
                        conn,
                        library_root,
                        &track,
                        &disambig,
                        fs_ops,
                        deferred_count,
                    )?;

                    active_tracks_ci.insert(disambig.to_lowercase(), track.track_id);
                    track.canonical_filename = disambig.clone();
                    conn.execute(
                        "UPDATE sync_outbox SET payload_json = ?2 WHERE outbox_id = ?1",
                        params![item.outbox_id, serde_json::to_string(&track)?],
                    )?;
                    warnings.push(format!(
                        "Disambiguated colliding Canonical Filename '{}' -> '{}'",
                        old_name, disambig
                    ));
                }
                _ => {}
            }
        }

        // Rotate batch idempotency_key so the corrected outbox batch submits cleanly.
        if let Some(first) = outbox.first() {
            conn.execute(
                "UPDATE sync_outbox SET idempotency_key = ?2 WHERE outbox_id = ?1",
                params![first.outbox_id, Uuid::new_v4().to_string()],
            )?;
        }

        Ok(())
    })
}

fn rename_local_files_for_track_collision(
    conn: &Connection,
    library_root: &Path,
    track: &Track,
    new_filename: &str,
    fs_ops: &dyn FsOps,
    deferred_count: &mut usize,
) -> Result<(), CoreError> {
    let mut stmt = conn.prepare(
        "SELECT relative_path, playlist_name
         FROM local_files
         WHERE codec = ?1 AND stream_hash = ?2",
    )?;
    let rows = stmt.query_map(params![track.codec, track.stream_hash], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut matches = Vec::new();
    for row in rows {
        matches.push(row?);
    }
    drop(stmt);

    for (old_rel, playlist_name) in matches {
        let from_path = library_root.join(&old_rel);
        let to_rel = format!("{playlist_name}/{new_filename}");
        let to_path = library_root.join(&to_rel);
        if !from_path.exists() || to_path.exists() {
            continue;
        }
        let (res, attempts) =
            retry_on_sharing_violation(fs_ops, || fs_ops.rename_file(&from_path, &to_path));
        match res {
            Ok(()) => {
                conn.execute(
                    "UPDATE local_files
                     SET relative_path = ?2, filename = ?3
                     WHERE relative_path = ?1",
                    params![old_rel, to_rel, new_filename],
                )?;
            }
            Err(err) if fs_ops.is_sharing_violation(&err) => {
                enqueue_pending_fs_op_tx(
                    conn,
                    PendingFsOpKind::RenameFile,
                    &serde_json::json!({
                        "from_relative_path": old_rel,
                        "to_relative_path": to_rel,
                        "track_id": track.track_id.to_string(),
                    }),
                    attempts as i64,
                    &err.to_string(),
                    &Utc::now().to_rfc3339(),
                )?;
                *deferred_count += 1;
            }
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

fn parse_http_error(status: StatusCode, body: String) -> CoreError {
    if status == StatusCode::CONFLICT {
        if let Ok(parsed) = serde_json::from_str::<ApiErrorBody>(&body) {
            return CoreError::Conflict(format!("{}: {}", parsed.code, parsed.message));
        }
        return CoreError::Conflict(body);
    }
    CoreError::ServerError {
        status: status.as_u16(),
        body,
    }
}
