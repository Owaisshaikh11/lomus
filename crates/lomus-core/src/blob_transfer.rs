use crate::audio::{AudioInspection, inspect_audio_file_with_ext};
use crate::credentials::CredentialStore;
use crate::domain::{
    BlobDeliveryState, BlobKind, LocalFileRecord, PendingDownload, Playlist, PlaylistMembership,
    SyncMode, Track,
};
use crate::error::CoreError;
use crate::fs_ops::{FsOps, retry_on_sharing_violation};
use crate::p2p::{
    DiscoveredDevice, DiscoverySource, build_pinned_https_client, device_https_base_url,
    ensure_tls_identity,
};
use crate::protocol::{
    BlobAckItem, BlobsAckRequest, DeviceInfo, PendingBlobSource, PresignBlobRequest,
    PresignDownloadResponse, PresignUploadResponse, PresignUploadStatus, StageCompleteRequest,
    StageCompleteResponse, StagingNeededBlob, UpdateDeviceEndpointRequest,
};
use crate::remote::CatalogRemote;
use crate::store::LocalStore;
use crate::sync::{
    SyncDiskContext, SyncPhase, SyncReporter, SyncSessionInner, materialize_track_tags_on_disk,
};
use chrono::Utc;
use reqwest::StatusCode;
use reqwest::header::{CONTENT_LENGTH, CONTENT_RANGE, RANGE};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::SocketAddr;
use std::path::Path;
use std::time::{Duration, Instant, UNIX_EPOCH};
use uuid::Uuid;

#[derive(Debug, Default)]
pub(crate) struct BlobTransferStats {
    pub staged_blobs: usize,
    pub downloaded_tracks: usize,
    pub downloaded_cover_arts: usize,
    pub resumed_downloads: usize,
    pub acked_blobs: usize,
}

struct DeviceEndpoint {
    device_id: Uuid,
    addr: SocketAddr,
    tls_fingerprint: String,
    source: DiscoverySource,
}

struct BlobDownloadSpec<'a> {
    kind: BlobKind,
    id: &'a str,
    expected_hash: &'a str,
    codec: Option<&'a str>,
    part_path: &'a Path,
    candidates: &'a [DeviceEndpoint],
    staged_in_r2: bool,
    sync_mode: SyncMode,
    progress: &'a SyncReporter,
}

#[derive(Clone, Copy)]
enum TransferSource {
    P2pDevice(Uuid),
    R2,
}

impl TransferSource {
    fn into_error(self, message: String) -> CoreError {
        match self {
            Self::P2pDevice(_) => CoreError::P2p(message),
            Self::R2 => CoreError::R2Transfer(message),
        }
    }
}

#[derive(Clone, Copy)]
struct DownloadProgressCtx<'a> {
    reporter: &'a SyncReporter,
    phase: SyncPhase,
    item_index: usize,
    item_total: usize,
    bytes_before: u64,
    bytes_total: Option<u64>,
    label: &'a str,
}

fn queue_ack(
    acks_to_send: &mut Vec<BlobAckItem>,
    acked_keys: &mut HashSet<(BlobKind, String)>,
    blob_kind: BlobKind,
    blob_id: String,
    state: BlobDeliveryState,
) {
    if acked_keys.insert((blob_kind, blob_id.clone())) {
        acks_to_send.push(BlobAckItem {
            blob_kind,
            blob_id,
            state,
        });
    }
}

pub(crate) async fn transfer_missing_blobs(
    ctx: &mut SyncDiskContext<'_>,
    session: &SyncSessionInner,
    sync_mode: SyncMode,
    progress: &SyncReporter,
) -> Result<BlobTransferStats, CoreError> {
    let mut stats = BlobTransferStats::default();
    let remote = session.remote.as_ref();
    let credentials = session.credentials.as_ref();
    let device_id = session.device_id;
    let discovery_timeout = session.discovery_timeout;

    ensure_registered_tls_identity(remote, credentials, device_id).await?;

    let devices_resp = remote.list_devices().await?;
    let remote_devices: HashMap<Uuid, DeviceInfo> = devices_resp
        .devices
        .into_iter()
        .filter(|d| d.device_id != device_id)
        .map(|d| (d.device_id, d))
        .collect();

    let pending_resp = remote.fetch_pending_blobs().await?;
    let r2_enabled = pending_resp.r2_enabled;
    let initial_uploads_needed = pending_resp.uploads_needed;
    let mut pending_sources: HashMap<(BlobKind, String), PendingBlobSource> = HashMap::new();
    for entry in pending_resp.pending {
        pending_sources.insert((entry.blob_kind, entry.blob_id.clone()), entry);
    }

    let mut acks_to_send: Vec<BlobAckItem> = Vec::new();
    let mut acked_keys: HashSet<(BlobKind, String)> = HashSet::new();

    let active_playlists: HashMap<Uuid, Playlist> = ctx
        .store
        .list_playlists()?
        .into_iter()
        .filter(|p| p.deleted_at.is_none())
        .map(|p| (p.playlist_id, p))
        .collect();
    let active_memberships: Vec<PlaylistMembership> = ctx
        .store
        .list_playlist_memberships()?
        .into_iter()
        .filter(|m| m.deleted_at.is_none() && active_playlists.contains_key(&m.playlist_id))
        .collect();
    let active_tracks: Vec<Track> = ctx
        .store
        .list_tracks()?
        .into_iter()
        .filter(|t| t.deleted_at.is_none())
        .collect();

    let mut memberships_by_track: HashMap<Uuid, Vec<String>> = HashMap::new();
    for m in active_memberships {
        if let Some(pl) = active_playlists.get(&m.playlist_id) {
            memberships_by_track
                .entry(m.track_id)
                .or_default()
                .push(pl.name.clone());
        }
    }
    for names in memberships_by_track.values_mut() {
        names.sort();
        names.dedup();
    }

    let mut needed_track_ids: HashSet<String> = HashSet::new();
    let mut tracks_needing_download: Vec<(Track, Vec<String>)> = Vec::new();
    for track in active_tracks {
        let Some(target_playlists) = memberships_by_track.get(&track.track_id) else {
            continue;
        };
        if target_playlists.is_empty() {
            continue;
        }
        let id_str = track.track_id.to_string();
        needed_track_ids.insert(id_str.clone());

        if let Some((existing_path, _)) = ctx
            .store
            .resolve_local_track_path(ctx.library_root, &id_str)?
        {
            place_existing_track_into_missing_playlists(
                ctx,
                &track,
                &existing_path,
                target_playlists,
            )?;
            if pending_sources.contains_key(&(BlobKind::Track, id_str.clone())) {
                queue_ack(
                    &mut acks_to_send,
                    &mut acked_keys,
                    BlobKind::Track,
                    id_str,
                    BlobDeliveryState::Delivered,
                );
            }
        } else if let Some(trash_entry) = ctx.store.get_local_trash_for_track(track.track_id)?
            && ctx
                .library_root
                .join(&trash_entry.trash_relative_path)
                .exists()
        {
            // Restore from .lomus/trash/ was deferred (e.g., locked file); avoid triggering a duplicate transfer.
            continue;
        } else {
            tracks_needing_download.push((track, target_playlists.clone()));
        }
    }

    let cover_art_meta: HashMap<String, String> = ctx
        .store
        .list_cover_art_blobs()?
        .into_iter()
        .map(|(art, _)| (art.art_hash, art.mime_type))
        .collect();
    let mut missing_cover_arts: BTreeMap<String, (String, Vec<Uuid>)> = BTreeMap::new();
    let mut referenced_art_hashes: HashSet<String> = HashSet::new();
    let mut conflict_art_hashes: HashSet<String> = HashSet::new();
    let mut local_art_cache: HashMap<String, bool> = HashMap::new();
    let mut check_local_art = |art_hash: &str| -> Result<bool, CoreError> {
        if let Some(&present) = local_art_cache.get(art_hash) {
            return Ok(present);
        }
        let present = ctx.store.has_local_cover_art(ctx.library_root, art_hash)?;
        local_art_cache.insert(art_hash.to_string(), present);
        Ok(present)
    };

    for tag in ctx.store.list_all_track_tags()? {
        if tag.field_name == "cover_art_hash"
            && let Some(art_hash) = tag.field_value
            && needed_track_ids.contains(&tag.track_id.to_string())
        {
            referenced_art_hashes.insert(art_hash.clone());
            if check_local_art(&art_hash)? {
                if pending_sources.contains_key(&(BlobKind::CoverArt, art_hash.clone())) {
                    queue_ack(
                        &mut acks_to_send,
                        &mut acked_keys,
                        BlobKind::CoverArt,
                        art_hash,
                        BlobDeliveryState::Delivered,
                    );
                }
            } else {
                let mime = cover_art_meta
                    .get(&art_hash)
                    .cloned()
                    .unwrap_or_else(|| "application/octet-stream".to_string());
                missing_cover_arts
                    .entry(art_hash)
                    .and_modify(|(_, tids)| tids.push(tag.track_id))
                    .or_insert_with(|| (mime, vec![tag.track_id]));
            }
        }
    }

    // Protect and retain Cover Art referenced by any unresolved Sync Conflict (for Revert).
    for conflict in ctx.store.list_sync_conflicts(false)? {
        if conflict.field_name != "cover_art_hash" {
            continue;
        }
        for art_hash in [conflict.winning_value, conflict.losing_value]
            .into_iter()
            .flatten()
        {
            referenced_art_hashes.insert(art_hash.clone());
            conflict_art_hashes.insert(art_hash.clone());
            if check_local_art(&art_hash)? {
                if pending_sources.contains_key(&(BlobKind::CoverArt, art_hash.clone())) {
                    queue_ack(
                        &mut acks_to_send,
                        &mut acked_keys,
                        BlobKind::CoverArt,
                        art_hash,
                        BlobDeliveryState::Delivered,
                    );
                }
            } else {
                let mime = cover_art_meta
                    .get(&art_hash)
                    .cloned()
                    .unwrap_or_else(|| "application/octet-stream".to_string());
                missing_cover_arts
                    .entry(art_hash)
                    .or_insert_with(|| (mime, Vec::new()));
            }
        }
    }

    // Acknowledge unreferenced or tombstoned pending blobs as `not_needed`.
    for (kind, blob_id) in pending_sources.keys() {
        match kind {
            BlobKind::Track if !needed_track_ids.contains(blob_id) => {
                queue_ack(
                    &mut acks_to_send,
                    &mut acked_keys,
                    BlobKind::Track,
                    blob_id.clone(),
                    BlobDeliveryState::NotNeeded,
                );
            }
            BlobKind::CoverArt if !referenced_art_hashes.contains(blob_id) => {
                if check_local_art(blob_id)? {
                    queue_ack(
                        &mut acks_to_send,
                        &mut acked_keys,
                        BlobKind::CoverArt,
                        blob_id.clone(),
                        BlobDeliveryState::Delivered,
                    );
                } else {
                    queue_ack(
                        &mut acks_to_send,
                        &mut acked_keys,
                        BlobKind::CoverArt,
                        blob_id.clone(),
                        BlobDeliveryState::NotNeeded,
                    );
                }
            }
            _ => {}
        }
    }

    // Flush early local Delivered/NotNeeded acks before computing R2 uploads so a Device
    // holding a resurrected or restored track locally stages it for remote Devices in the same sync.
    let had_early_delivered = acks_to_send
        .iter()
        .any(|a| a.state == BlobDeliveryState::Delivered);
    let uploads_needed = if had_early_delivered && r2_enabled && sync_mode != SyncMode::LocalOnly {
        flush_pending_acks(remote, &mut acks_to_send, &mut stats).await;
        let refreshed = remote.fetch_pending_blobs().await?;
        refreshed.uploads_needed
    } else {
        initial_uploads_needed
    };

    if r2_enabled && sync_mode != SyncMode::LocalOnly && !uploads_needed.is_empty() {
        progress.check_cancelled()?;
        stage_needed_blobs_to_r2(ctx, session, progress, &uploads_needed, &mut stats).await?;
    }

    let needs_p2p_discovery = sync_mode != SyncMode::CloudOnly
        && (!missing_cover_arts.is_empty() || !tracks_needing_download.is_empty());
    let discovered_devices = if needs_p2p_discovery {
        progress.check_cancelled()?;
        progress.phase_start(
            SyncPhase::DiscoveringDevices,
            None,
            None,
            Some("Scanning LAN via mDNS…".to_string()),
        );
        let disc_arc = session.discovery.clone();
        let devices =
            tokio::task::spawn_blocking(move || disc_arc.discover(device_id, discovery_timeout))
                .await
                .map_err(|e| CoreError::Io(std::io::Error::other(e.to_string())))??;
        progress.phase_done(
            SyncPhase::DiscoveringDevices,
            devices.len(),
            Some(devices.len()),
            0,
            None,
        );
        devices
    } else {
        Vec::new()
    };

    // Download Tracks BEFORE standalone Cover Art: new Tracks usually already carry their
    // embedded Cover Art, avoiding redundant network transfers and `.lomus/art/` cache writes.
    let track_total = tracks_needing_download.len();
    let track_bytes_total: u64 = tracks_needing_download
        .iter()
        .map(|(t, _)| t.byte_size.max(0) as u64)
        .sum();
    let mut track_done = 0usize;
    let mut track_bytes_done = 0u64;
    if track_total > 0 {
        progress.phase_start(
            SyncPhase::DownloadingTracks,
            Some(track_total),
            Some(track_bytes_total),
            None,
        );
    }

    for (track, target_playlists) in tracks_needing_download {
        if let Err(err) = progress.check_cancelled() {
            flush_pending_acks(remote, &mut acks_to_send, &mut stats).await;
            return Err(err);
        }
        let track_id_str = track.track_id.to_string();
        progress.phase_progress(
            SyncPhase::DownloadingTracks,
            track_done,
            Some(track_total),
            track_bytes_done,
            Some(track_bytes_total),
            Some(track.canonical_filename.clone()),
        );
        let dl_prog = DownloadProgressCtx {
            reporter: progress,
            phase: SyncPhase::DownloadingTracks,
            item_index: track_done,
            item_total: track_total,
            bytes_before: track_bytes_done,
            bytes_total: Some(track_bytes_total),
            label: &track.canonical_filename,
        };
        let (candidates, staged_in_r2) = resolve_download_sources(
            &pending_sources,
            BlobKind::Track,
            &track_id_str,
            r2_enabled,
            sync_mode,
            &remote_devices,
            &discovered_devices,
        );

        let part_path = ctx
            .library_root
            .join(".lomus")
            .join("tmp")
            .join(format!("{}.part", track.stream_hash));
        let spec = BlobDownloadSpec {
            kind: BlobKind::Track,
            id: &track_id_str,
            expected_hash: &track.stream_hash,
            codec: Some(&track.codec),
            part_path: &part_path,
            candidates: &candidates,
            staged_in_r2,
            sync_mode,
            progress,
        };

        let ext_hint = Path::new(&track.canonical_filename)
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_string)
            .unwrap_or_else(|| track.codec.clone());
        let expected_codec = track.codec.clone();
        let expected_stream_hash = track.stream_hash.clone();
        let tid_err = track_id_str.clone();

        let outcome = download_p2p_or_r2_verified(
            ctx,
            session,
            &spec,
            Some(dl_prog),
            |path| -> Result<AudioInspection, CoreError> {
                let inspected = inspect_audio_file_with_ext(path, Some(&ext_hint))?;
                if inspected.codec != expected_codec
                    || inspected.stream_hash != expected_stream_hash
                {
                    return Err(CoreError::BlobHashMismatch {
                        blob_kind: BlobKind::Track,
                        blob_id: tid_err.clone(),
                        expected: format!("{expected_codec}:{expected_stream_hash}"),
                        actual: format!("{}:{}", inspected.codec, inspected.stream_hash),
                    });
                }
                Ok(inspected)
            },
        )
        .await;

        let (resumed, inspected) = match outcome {
            Ok(Some(res)) => res,
            Ok(None) => {
                ctx.warnings.push(format!(
                    "No reachable Device or R2 staging for Track {} ({})",
                    track.canonical_filename, track.track_id
                ));
                continue;
            }
            Err(err) => {
                flush_pending_acks(remote, &mut acks_to_send, &mut stats).await;
                return Err(err);
            }
        };
        if resumed {
            stats.resumed_downloads += 1;
        }

        place_downloaded_track_into_playlists(
            ctx,
            &track,
            &part_path,
            &target_playlists,
            &inspected.tags_digest,
        )?;
        ctx.store
            .remove_pending_download(BlobKind::Track, &track_id_str)?;

        if let Some(embedded_art) = inspected.tags.cover_art
            && let Some((_, ref_tracks)) = missing_cover_arts.remove(&embedded_art.art_hash)
        {
            let mut cached = conflict_art_hashes.contains(&embedded_art.art_hash);
            if cached {
                ctx.store.cache_cover_art(ctx.library_root, &embedded_art)?;
            } else {
                ctx.store.record_cover_art_metadata(&embedded_art)?;
            }
            ctx.store
                .remove_pending_download(BlobKind::CoverArt, &embedded_art.art_hash)?;
            // Materialize other Tracks needing this art BEFORE rewriting `track` in case
            // `track`'s own Catalog tag cleared or changed `cover_art_hash` after staging.
            for tid in ref_tracks {
                if tid == track.track_id {
                    continue;
                }
                let deferred_before = ctx.deferred_count;
                materialize_track_tags_on_disk(ctx, tid)?;
                if ctx.deferred_count > deferred_before && !cached {
                    ctx.store.cache_cover_art(ctx.library_root, &embedded_art)?;
                    cached = true;
                }
            }
            materialize_track_tags_on_disk(ctx, track.track_id)?;
            queue_ack(
                &mut acks_to_send,
                &mut acked_keys,
                BlobKind::CoverArt,
                embedded_art.art_hash,
                BlobDeliveryState::Delivered,
            );
        } else {
            materialize_track_tags_on_disk(ctx, track.track_id)?;
        }

        stats.downloaded_tracks += 1;
        track_done += 1;
        track_bytes_done += track.byte_size.max(0) as u64;
        queue_ack(
            &mut acks_to_send,
            &mut acked_keys,
            BlobKind::Track,
            track_id_str,
            BlobDeliveryState::Delivered,
        );
    }
    if track_total > 0 {
        progress.phase_done(
            SyncPhase::DownloadingTracks,
            track_done,
            Some(track_total),
            track_bytes_done,
            Some(track_bytes_total),
        );
    }

    let cover_total = missing_cover_arts.len();
    let mut cover_done = 0usize;
    let mut cover_bytes_done = 0u64;
    if cover_total > 0 {
        progress.phase_start(
            SyncPhase::DownloadingCoverArt,
            Some(cover_total),
            None,
            None,
        );
    }

    for (art_hash, (mime_type, referencing_tracks)) in missing_cover_arts {
        if let Err(err) = progress.check_cancelled() {
            flush_pending_acks(remote, &mut acks_to_send, &mut stats).await;
            return Err(err);
        }
        let short_label = format!("Cover Art {}", &art_hash[..art_hash.len().min(12)]);
        progress.phase_progress(
            SyncPhase::DownloadingCoverArt,
            cover_done,
            Some(cover_total),
            cover_bytes_done,
            None,
            Some(short_label.clone()),
        );
        let dl_prog = DownloadProgressCtx {
            reporter: progress,
            phase: SyncPhase::DownloadingCoverArt,
            item_index: cover_done,
            item_total: cover_total,
            bytes_before: cover_bytes_done,
            bytes_total: None,
            label: &short_label,
        };
        let (candidates, staged_in_r2) = resolve_download_sources(
            &pending_sources,
            BlobKind::CoverArt,
            &art_hash,
            r2_enabled,
            sync_mode,
            &remote_devices,
            &discovered_devices,
        );

        let part_path = ctx
            .library_root
            .join(".lomus")
            .join("tmp")
            .join(format!("{art_hash}.part"));
        let spec = BlobDownloadSpec {
            kind: BlobKind::CoverArt,
            id: &art_hash,
            expected_hash: &art_hash,
            codec: None,
            part_path: &part_path,
            candidates: &candidates,
            staged_in_r2,
            sync_mode,
            progress,
        };

        let expected_hash = art_hash.clone();
        let art_id = art_hash.clone();
        let outcome = download_p2p_or_r2_verified(ctx, session, &spec, Some(dl_prog), |path| {
            let actual_hash = sha256_file_hex(path)?;
            if actual_hash != expected_hash {
                return Err(CoreError::BlobHashMismatch {
                    blob_kind: BlobKind::CoverArt,
                    blob_id: art_id.clone(),
                    expected: expected_hash.clone(),
                    actual: actual_hash,
                });
            }
            Ok(())
        })
        .await;

        let resumed = match outcome {
            Ok(Some((r, ()))) => r,
            Ok(None) => {
                ctx.warnings.push(format!(
                    "No reachable Device or R2 staging for Cover Art {art_hash}"
                ));
                continue;
            }
            Err(err) => {
                flush_pending_acks(remote, &mut acks_to_send, &mut stats).await;
                return Err(err);
            }
        };
        if resumed {
            stats.resumed_downloads += 1;
        }

        let art_dir = ctx.library_root.join(".lomus").join("art");
        fs::create_dir_all(&art_dir)?;
        let art_dest = art_dir.join(&art_hash);
        let (rename_res, _) = retry_on_sharing_violation(ctx.fs_ops, || {
            ctx.fs_ops.rename_file(&part_path, &art_dest)
        });
        rename_res?;

        let byte_size = fs::metadata(&art_dest)?.len() as i64;
        cover_bytes_done += byte_size.max(0) as u64;
        cover_done += 1;
        ctx.store
            .record_cover_art_cached_path(&art_hash, &mime_type, byte_size, &art_dest)?;
        ctx.store
            .remove_pending_download(BlobKind::CoverArt, &art_hash)?;
        stats.downloaded_cover_arts += 1;
        queue_ack(
            &mut acks_to_send,
            &mut acked_keys,
            BlobKind::CoverArt,
            art_hash,
            BlobDeliveryState::Delivered,
        );

        for tid in referencing_tracks {
            materialize_track_tags_on_disk(ctx, tid)?;
        }
    }
    if cover_total > 0 {
        progress.phase_done(
            SyncPhase::DownloadingCoverArt,
            cover_done,
            Some(cover_total),
            cover_bytes_done,
            Some(cover_bytes_done),
        );
    }

    if !acks_to_send.is_empty() {
        let resp = remote
            .ack_blobs(&BlobsAckRequest { acks: acks_to_send })
            .await?;
        stats.acked_blobs += resp.updated;
    }

    Ok(stats)
}

async fn stage_needed_blobs_to_r2(
    ctx: &mut SyncDiskContext<'_>,
    session: &SyncSessionInner,
    progress: &SyncReporter,
    uploads_needed: &[StagingNeededBlob],
    stats: &mut BlobTransferStats,
) -> Result<(), CoreError> {
    let max_attempts = session.retry_policy.max_attempts.max(1);
    let total_items = uploads_needed.len();
    let total_bytes: u64 = uploads_needed
        .iter()
        .map(|u| u.byte_size.max(0) as u64)
        .sum();
    let mut bytes_done = 0u64;
    let mut staged_done = 0usize;
    progress.phase_start(
        SyncPhase::StagingBlobs,
        Some(total_items),
        Some(total_bytes),
        None,
    );

    for (idx, item) in uploads_needed.iter().enumerate() {
        progress.check_cancelled()?;
        let upload_source = match item.blob_kind {
            BlobKind::Track => ctx
                .store
                .resolve_local_track_path(ctx.library_root, &item.blob_id)?
                .map(|(p, _)| {
                    let label = p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(&item.blob_id)
                        .to_string();
                    (UploadSource::File(p), label)
                }),
            BlobKind::CoverArt => {
                let label = cover_art_short_label(&item.blob_id);
                if let Some((p, _)) = ctx
                    .store
                    .resolve_local_cover_art_path(ctx.library_root, &item.blob_id)?
                {
                    Some((UploadSource::File(p), label))
                } else {
                    let store = ctx.store.clone();
                    let root = ctx.library_root.to_path_buf();
                    let art_hash = item.blob_id.clone();
                    let extracted = tokio::task::spawn_blocking(move || {
                        store.load_local_cover_art(&root, &art_hash)
                    })
                    .await
                    .map_err(|e| CoreError::Io(std::io::Error::other(e.to_string())))??;
                    extracted.map(|art| (UploadSource::Bytes(art.bytes), label))
                }
            }
        };
        let Some((upload_source, item_label)) = upload_source else {
            ctx.warnings.push(format!(
                "Skipping R2 staging for {} {}: local file missing",
                item.blob_kind.as_str(),
                item.blob_id
            ));
            continue;
        };
        progress.phase_progress(
            SyncPhase::StagingBlobs,
            idx,
            Some(total_items),
            bytes_done,
            Some(total_bytes),
            Some(item_label),
        );

        let mut last_err: Option<CoreError> = None;
        let mut staged_ok = false;

        for attempt in 0..max_attempts {
            let presign: PresignUploadResponse = match session
                .remote
                .presign_blob_upload(&PresignBlobRequest {
                    blob_kind: item.blob_kind,
                    blob_id: item.blob_id.clone(),
                })
                .await
            {
                Ok(resp) => resp,
                Err(CoreError::ServerError { status: 429, body }) => {
                    ctx.warnings.push(format!(
                        "R2 presign-upload rate-limited (429), deferring remaining staging: {body}"
                    ));
                    return Ok(());
                }
                Err(err) => return Err(err),
            };

            match presign.status {
                PresignUploadStatus::AlreadyStaged | PresignUploadStatus::NotNeeded => {
                    staged_ok = true;
                    break;
                }
                PresignUploadStatus::UploadRequired => {}
            }

            let Some(upload_url) = presign.upload_url else {
                return Err(CoreError::R2Transfer(
                    "server returned upload_required without upload_url".to_string(),
                ));
            };
            let Some(r2_key) = presign.r2_key else {
                return Err(CoreError::R2Transfer(
                    "server returned upload_required without r2_key".to_string(),
                ));
            };

            let upload_res = match &upload_source {
                UploadSource::File(local_path) => {
                    upload_file_to_presigned_url(&session.r2_http, &upload_url, local_path).await
                }
                UploadSource::Bytes(bytes) => {
                    upload_bytes_to_presigned_url(&session.r2_http, &upload_url, bytes).await
                }
            };
            match upload_res {
                Ok(()) => {
                    let complete: StageCompleteResponse = session
                        .remote
                        .complete_blob_stage(&StageCompleteRequest {
                            blob_kind: item.blob_kind,
                            blob_id: item.blob_id.clone(),
                            r2_key,
                        })
                        .await?;
                    if complete.staged {
                        stats.staged_blobs += 1;
                    }
                    staged_ok = true;
                    break;
                }
                Err(err) => {
                    last_err = Some(err);
                    if attempt + 1 < max_attempts {
                        tokio::time::sleep(session.retry_policy.backoff_for_retry(attempt)).await;
                    }
                }
            }
        }

        if !staged_ok {
            return Err(last_err.unwrap_or_else(|| {
                CoreError::R2Transfer(format!(
                    "failed staging {} {} after {max_attempts} attempts",
                    item.blob_kind.as_str(),
                    item.blob_id
                ))
            }));
        }
        staged_done += 1;
        bytes_done += item.byte_size.max(0) as u64;
    }

    progress.phase_done(
        SyncPhase::StagingBlobs,
        staged_done,
        Some(total_items),
        bytes_done,
        Some(total_bytes),
    );
    Ok(())
}

enum UploadSource {
    File(std::path::PathBuf),
    Bytes(Vec<u8>),
}

fn cover_art_short_label(blob_id: &str) -> String {
    format!("Cover Art {}", &blob_id[..blob_id.len().min(12)])
}

async fn upload_bytes_to_presigned_url(
    client: &reqwest::Client,
    upload_url: &str,
    bytes: &[u8],
) -> Result<(), CoreError> {
    upload_to_presigned_url(
        client,
        upload_url,
        bytes.len() as u64,
        reqwest::Body::from(bytes.to_vec()),
    )
    .await
}

async fn upload_file_to_presigned_url(
    client: &reqwest::Client,
    upload_url: &str,
    local_path: &Path,
) -> Result<(), CoreError> {
    let file = tokio::fs::File::open(local_path).await?;
    let file_len = file.metadata().await?.len();
    upload_to_presigned_url(client, upload_url, file_len, reqwest::Body::from(file)).await
}

async fn upload_to_presigned_url(
    client: &reqwest::Client,
    upload_url: &str,
    content_length: u64,
    body: reqwest::Body,
) -> Result<(), CoreError> {
    let resp = client
        .put(upload_url)
        .header(CONTENT_LENGTH, content_length)
        .body(body)
        .send()
        .await?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(CoreError::R2Transfer(format!(
            "presigned PUT returned HTTP {}: {body}",
            status.as_u16()
        )));
    }
    Ok(())
}

async fn download_p2p_or_r2_verified<T, F>(
    ctx: &mut SyncDiskContext<'_>,
    session: &SyncSessionInner,
    spec: &BlobDownloadSpec<'_>,
    dl_prog: Option<DownloadProgressCtx<'_>>,
    mut verify: F,
) -> Result<Option<(bool, T)>, CoreError>
where
    F: FnMut(&Path) -> Result<T, CoreError>,
{
    if let Some(parent) = spec.part_path.parent() {
        fs::create_dir_all(parent)?;
    }

    let mut last_p2p_err: Option<CoreError> = None;
    if !spec.candidates.is_empty() {
        for attempt in 0..2 {
            match download_with_candidates(ctx, spec, dl_prog).await {
                Ok(resumed) => match verify(spec.part_path) {
                    Ok(verified) => return Ok(Some((resumed, verified))),
                    Err(err) => {
                        let _ = fs::remove_file(spec.part_path);
                        let _ = ctx.store.remove_pending_download(spec.kind, spec.id);
                        let can_retry_fresh = attempt == 0
                            && resumed
                            && matches!(
                                err,
                                CoreError::BlobHashMismatch { .. } | CoreError::AudioParse { .. }
                            );
                        if can_retry_fresh {
                            ctx.warnings.push(format!(
                                "Retrying P2P download from offset 0 for {} {} after resumed verification mismatch ({err})",
                                spec.kind.as_str(),
                                spec.id
                            ));
                            continue;
                        }
                        return Err(err);
                    }
                },
                Err(err @ CoreError::SyncCancelled) => return Err(err),
                Err(err) => {
                    last_p2p_err = Some(err);
                    break;
                }
            }
        }
    }

    if spec.sync_mode == SyncMode::LocalOnly || !spec.staged_in_r2 {
        if let Some(err) = last_p2p_err {
            return Err(err);
        }
        return Ok(None);
    }

    let res = download_and_verify_from_r2(ctx, session, spec, dl_prog, &mut verify).await?;
    Ok(Some(res))
}

async fn download_and_verify_from_r2<T, F>(
    ctx: &mut SyncDiskContext<'_>,
    session: &SyncSessionInner,
    spec: &BlobDownloadSpec<'_>,
    dl_prog: Option<DownloadProgressCtx<'_>>,
    verify: &mut F,
) -> Result<(bool, T), CoreError>
where
    F: FnMut(&Path) -> Result<T, CoreError>,
{
    let max_attempts = session.retry_policy.max_attempts.max(1);
    let mut last_err: Option<CoreError> = None;

    for attempt in 0..max_attempts {
        spec.progress.check_cancelled()?;
        let presign: PresignDownloadResponse = match session
            .remote
            .presign_blob_download(&PresignBlobRequest {
                blob_kind: spec.kind,
                blob_id: spec.id.to_string(),
            })
            .await
        {
            Ok(resp) => resp,
            Err(err @ CoreError::ServerError { status: 429, .. }) => return Err(err),
            Err(err) => {
                last_err = Some(err);
                if attempt + 1 < max_attempts {
                    tokio::time::sleep(session.retry_policy.backoff_for_retry(attempt)).await;
                    continue;
                }
                break;
            }
        };

        match download_url_resumable(
            ctx,
            spec,
            &session.r2_http,
            &presign.download_url,
            TransferSource::R2,
            dl_prog,
        )
        .await
        {
            Ok(resumed) => match verify(spec.part_path) {
                Ok(verified) => return Ok((resumed, verified)),
                Err(err @ (CoreError::BlobHashMismatch { .. } | CoreError::AudioParse { .. })) => {
                    let _ = fs::remove_file(spec.part_path);
                    let _ = ctx.store.remove_pending_download(spec.kind, spec.id);
                    last_err = Some(err);
                    if attempt + 1 < max_attempts {
                        tokio::time::sleep(session.retry_policy.backoff_for_retry(attempt)).await;
                        continue;
                    }
                    break;
                }
                Err(err) => return Err(err),
            },
            Err(err @ CoreError::SyncCancelled) => return Err(err),
            Err(err) => {
                last_err = Some(err);
                if attempt + 1 < max_attempts {
                    tokio::time::sleep(session.retry_policy.backoff_for_retry(attempt)).await;
                }
            }
        }
    }

    Err(last_err.unwrap_or_else(|| {
        CoreError::R2Transfer(format!(
            "R2 download failed for {} {} after {max_attempts} attempts",
            spec.kind.as_str(),
            spec.id
        ))
    }))
}

async fn flush_pending_acks(
    remote: &dyn CatalogRemote,
    acks: &mut Vec<BlobAckItem>,
    stats: &mut BlobTransferStats,
) {
    if acks.is_empty() {
        return;
    }
    let batch = std::mem::take(acks);
    if let Ok(resp) = remote.ack_blobs(&BlobsAckRequest { acks: batch }).await {
        stats.acked_blobs += resp.updated;
    }
}

async fn ensure_registered_tls_identity(
    remote: &dyn CatalogRemote,
    credentials: &dyn CredentialStore,
    device_id: Uuid,
) -> Result<(), CoreError> {
    if credentials.load_tls_identity(device_id)?.is_some() {
        return Ok(());
    }
    let identity = ensure_tls_identity(credentials, device_id, &device_id.simple().to_string())?;
    let _ = remote
        .update_device_endpoint(&UpdateDeviceEndpointRequest {
            tls_fingerprint: Some(identity.fingerprint),
            p2p_addr: None,
            clear_p2p_addr: false,
        })
        .await?;
    Ok(())
}

fn resolve_download_sources(
    pending_sources: &HashMap<(BlobKind, String), PendingBlobSource>,
    kind: BlobKind,
    blob_id: &str,
    r2_enabled: bool,
    sync_mode: SyncMode,
    remote_devices: &HashMap<Uuid, DeviceInfo>,
    discovered_devices: &[DiscoveredDevice],
) -> (Vec<DeviceEndpoint>, bool) {
    let pending_entry = pending_sources.get(&(kind, blob_id.to_string()));
    let holder_ids = pending_entry
        .map(|e| e.holder_device_ids.as_slice())
        .unwrap_or(&[]);
    let staged_in_r2 = r2_enabled && pending_entry.is_some_and(|e| e.staged_in_r2);
    let candidates = if sync_mode == SyncMode::CloudOnly {
        Vec::new()
    } else {
        build_device_endpoints(holder_ids, remote_devices, discovered_devices)
    };
    (candidates, staged_in_r2)
}

fn build_device_endpoints(
    holder_ids: &[Uuid],
    remote_devices: &HashMap<Uuid, DeviceInfo>,
    discovered: &[DiscoveredDevice],
) -> Vec<DeviceEndpoint> {
    let mut out = Vec::new();
    let mut seen: HashSet<(Uuid, SocketAddr)> = HashSet::new();
    let matches_holder = |id: &Uuid| holder_ids.is_empty() || holder_ids.contains(id);

    for device in discovered {
        if !matches_holder(&device.device_id) {
            continue;
        }
        let Some(info) = remote_devices.get(&device.device_id) else {
            continue;
        };
        let Some(expected_fp) = info
            .tls_fingerprint
            .as_ref()
            .filter(|s| !s.trim().is_empty())
        else {
            continue;
        };
        if seen.insert((device.device_id, device.addr)) {
            out.push(DeviceEndpoint {
                device_id: device.device_id,
                addr: device.addr,
                tls_fingerprint: expected_fp.clone(),
                source: device.source,
            });
        }
    }

    for (device_id, info) in remote_devices {
        if !matches_holder(device_id) {
            continue;
        }
        let Some(expected_fp) = info
            .tls_fingerprint
            .as_ref()
            .filter(|s| !s.trim().is_empty())
        else {
            continue;
        };
        let Some(addr_str) = info.p2p_addr.as_deref() else {
            continue;
        };
        let Ok(addr) = addr_str.parse::<SocketAddr>() else {
            continue;
        };
        if seen.insert((*device_id, addr)) {
            out.push(DeviceEndpoint {
                device_id: *device_id,
                addr,
                tls_fingerprint: expected_fp.clone(),
                source: DiscoverySource::Tailscale,
            });
        }
    }

    out
}

async fn download_with_candidates(
    ctx: &mut SyncDiskContext<'_>,
    spec: &BlobDownloadSpec<'_>,
    dl_prog: Option<DownloadProgressCtx<'_>>,
) -> Result<bool, CoreError> {
    let mut last_err: Option<CoreError> = None;
    for candidate in spec.candidates {
        if let Some(p) = dl_prog {
            p.reporter.check_cancelled()?;
        }
        match download_from_device_resumable(ctx, spec, candidate, dl_prog).await {
            Ok(resumed) => return Ok(resumed),
            Err(err @ CoreError::SyncCancelled) => return Err(err),
            Err(err) => {
                ctx.warnings.push(format!(
                    "P2P download attempt from Device {} ({:?} {}) failed: {err}",
                    candidate.device_id, candidate.source, candidate.addr
                ));
                last_err = Some(err);
            }
        }
    }

    Err(last_err.unwrap_or_else(|| {
        CoreError::P2p(format!(
            "no Device succeeded for {} {}",
            spec.kind.as_str(),
            spec.id
        ))
    }))
}

async fn download_from_device_resumable(
    ctx: &SyncDiskContext<'_>,
    spec: &BlobDownloadSpec<'_>,
    endpoint: &DeviceEndpoint,
    dl_prog: Option<DownloadProgressCtx<'_>>,
) -> Result<bool, CoreError> {
    let client = build_pinned_https_client(&endpoint.tls_fingerprint)?;
    let url = format!(
        "{}/p2p/v1/blobs/{}/{}",
        device_https_base_url(endpoint.addr),
        spec.kind.as_str(),
        spec.id
    );
    download_url_resumable(
        ctx,
        spec,
        &client,
        &url,
        TransferSource::P2pDevice(endpoint.device_id),
        dl_prog,
    )
    .await
}

async fn download_url_resumable(
    ctx: &SyncDiskContext<'_>,
    spec: &BlobDownloadSpec<'_>,
    client: &reqwest::Client,
    url: &str,
    source: TransferSource,
    dl_prog: Option<DownloadProgressCtx<'_>>,
) -> Result<bool, CoreError> {
    let mut attempt_from_zero = false;
    loop {
        let existing_bytes = if attempt_from_zero {
            0
        } else {
            fs::metadata(spec.part_path).map(|m| m.len()).unwrap_or(0)
        };
        let resumed = existing_bytes > 0;
        persist_pending_download(ctx, spec, None, existing_bytes, None)?;

        let mut req = client.get(url);
        if existing_bytes > 0 {
            req = req.header(RANGE, format!("bytes={existing_bytes}-"));
        }

        let resp = match req.send().await {
            Ok(r) => r,
            Err(err) => {
                let core_err = CoreError::from(err);
                let _ = persist_pending_download(
                    ctx,
                    spec,
                    None,
                    existing_bytes,
                    Some(&core_err.to_string()),
                );
                return Err(core_err);
            }
        };

        let status = resp.status();
        if status == StatusCode::RANGE_NOT_SATISFIABLE {
            if let Some((_, _, total)) = parse_content_range(resp.headers())
                && total == existing_bytes
                && total > 0
            {
                return Ok(resumed);
            }
            if !attempt_from_zero {
                let _ = fs::remove_file(spec.part_path);
                attempt_from_zero = true;
                continue;
            }
        }

        if !status.is_success() {
            let msg = match source {
                TransferSource::P2pDevice(device_id) => format!(
                    "remote Device {device_id} returned HTTP {} for {url}",
                    status.as_u16()
                ),
                TransferSource::R2 => format!(
                    "presigned R2 GET returned HTTP {} for {}",
                    status.as_u16(),
                    spec.id
                ),
            };
            let _ = persist_pending_download(ctx, spec, None, existing_bytes, Some(&msg));
            return Err(source.into_error(msg));
        }

        return stream_response_to_part(ctx, spec, resp, existing_bytes, source, dl_prog).await;
    }
}

async fn stream_response_to_part(
    ctx: &SyncDiskContext<'_>,
    spec: &BlobDownloadSpec<'_>,
    mut resp: reqwest::Response,
    existing_bytes: u64,
    source: TransferSource,
    dl_prog: Option<DownloadProgressCtx<'_>>,
) -> Result<bool, CoreError> {
    let status = resp.status();
    let expected_chunk_len = resp
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());

    let (mut file, mut written_total, total_bytes, resumed) = if status
        == StatusCode::PARTIAL_CONTENT
    {
        let Some((start, _end, total)) = parse_content_range(resp.headers()) else {
            let err = source.into_error(format!(
                "missing or invalid Content-Range in 206 response for {}",
                spec.id
            ));
            let _ =
                persist_pending_download(ctx, spec, None, existing_bytes, Some(&err.to_string()));
            return Err(err);
        };
        if start != existing_bytes {
            let err = source.into_error(format!(
                    "Content-Range start {start} did not match requested offset {existing_bytes} for {}",
                    spec.id
                ));
            let _ = persist_pending_download(
                ctx,
                spec,
                Some(total as i64),
                existing_bytes,
                Some(&err.to_string()),
            );
            return Err(err);
        }
        let mut f = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(spec.part_path)?;
        f.seek(SeekFrom::Start(existing_bytes))?;
        (f, existing_bytes, Some(total as i64), existing_bytes > 0)
    } else {
        let total = expected_chunk_len.map(|n| n as i64);
        let f = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(spec.part_path)?;
        (f, 0u64, total, false)
    };

    let mut received_this_attempt = 0u64;
    let mut last_emit_at = Instant::now();
    let mut last_emit_bytes = 0u64;
    let source_tag = match source {
        TransferSource::P2pDevice(_) => "P2P",
        TransferSource::R2 => "R2",
    };
    loop {
        if let Some(p) = dl_prog
            && let Err(err) = p.reporter.check_cancelled()
        {
            let _ = file.flush();
            let _ = file.sync_all();
            let _ = persist_pending_download(ctx, spec, total_bytes, written_total, None);
            return Err(err);
        }
        match resp.chunk().await {
            Ok(Some(chunk)) => {
                file.write_all(&chunk)?;
                written_total += chunk.len() as u64;
                received_this_attempt += chunk.len() as u64;
                persist_pending_download(ctx, spec, total_bytes, written_total, None)?;
                if let Some(p) = dl_prog
                    && (received_this_attempt.saturating_sub(last_emit_bytes) >= 65_536
                        || last_emit_at.elapsed() >= Duration::from_millis(50))
                {
                    last_emit_bytes = received_this_attempt;
                    last_emit_at = Instant::now();
                    p.reporter.phase_progress(
                        p.phase,
                        p.item_index,
                        Some(p.item_total),
                        p.bytes_before + written_total,
                        p.bytes_total,
                        Some(format!("[{source_tag}] {}", p.label)),
                    );
                }
            }
            Ok(None) => break,
            Err(err) => {
                let _ = file.flush();
                let _ = file.sync_all();
                let core_err = CoreError::from(err);
                let _ = persist_pending_download(
                    ctx,
                    spec,
                    total_bytes,
                    written_total,
                    Some(&core_err.to_string()),
                );
                return Err(core_err);
            }
        }
    }
    file.sync_all()?;

    if let Some(expected_len) = expected_chunk_len
        && received_this_attempt < expected_len
    {
        let err = source.into_error(format!(
            "truncated download for {}: got {received_this_attempt} of {expected_len} bytes",
            spec.id
        ));
        let _ = persist_pending_download(
            ctx,
            spec,
            total_bytes,
            written_total,
            Some(&err.to_string()),
        );
        return Err(err);
    }

    Ok(resumed)
}

fn persist_pending_download(
    ctx: &SyncDiskContext<'_>,
    spec: &BlobDownloadSpec<'_>,
    total_bytes: Option<i64>,
    downloaded_bytes: u64,
    last_error: Option<&str>,
) -> Result<(), CoreError> {
    ctx.store.upsert_pending_download(&PendingDownload {
        blob_kind: spec.kind,
        blob_id: spec.id.to_string(),
        expected_hash: spec.expected_hash.to_string(),
        codec: spec.codec.map(str::to_string),
        total_bytes,
        downloaded_bytes: downloaded_bytes as i64,
        part_path: spec.part_path.to_string_lossy().to_string(),
        last_error: last_error.map(str::to_string),
        updated_at: Utc::now(),
    })
}

/// Parses `Content-Range: bytes <start>-<end>/<total>` or `bytes */<total>` -> `(start, end, total)`.
fn parse_content_range(headers: &reqwest::header::HeaderMap) -> Option<(u64, u64, u64)> {
    let raw = headers.get(CONTENT_RANGE)?.to_str().ok()?;
    let spec = raw.trim().strip_prefix("bytes ")?;
    let (range_part, total_str) = spec.split_once('/')?;
    let total: u64 = total_str.trim().parse().ok()?;
    if range_part.trim() == "*" {
        return Some((0, 0, total));
    }
    let (start_str, end_str) = range_part.split_once('-')?;
    let start: u64 = start_str.trim().parse().ok()?;
    let end: u64 = end_str.trim().parse().ok()?;
    Some((start, end, total))
}

fn sha256_file_hex(path: &Path) -> Result<String, CoreError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn stage_and_rename_file(
    tmp_dir: &Path,
    src_path: &Path,
    dest_path: &Path,
    fs_ops: &dyn FsOps,
) -> Result<(), CoreError> {
    let stage_path = tmp_dir.join(format!("{}.stage", Uuid::new_v4()));
    fs::copy(src_path, &stage_path)?;
    let (res, _) =
        retry_on_sharing_violation(fs_ops, || fs_ops.rename_file(&stage_path, dest_path));
    if let Err(err) = res {
        let _ = fs::remove_file(&stage_path);
        return Err(err.into());
    }
    Ok(())
}

fn place_downloaded_track_into_playlists(
    ctx: &SyncDiskContext<'_>,
    track: &Track,
    part_path: &Path,
    target_playlists: &[String],
    tags_digest: &str,
) -> Result<(), CoreError> {
    let tmp_dir = ctx.library_root.join(".lomus").join("tmp");
    fs::create_dir_all(&tmp_dir)?;

    let last_idx = target_playlists.len().saturating_sub(1);
    for (idx, playlist_name) in target_playlists.iter().enumerate() {
        let playlist_dir = ctx.library_root.join(playlist_name);
        fs::create_dir_all(&playlist_dir)?;
        let rel_path = format!("{playlist_name}/{}", track.canonical_filename);
        let dest_path = playlist_dir.join(&track.canonical_filename);

        if idx < last_idx {
            stage_and_rename_file(&tmp_dir, part_path, &dest_path, ctx.fs_ops)?;
        } else {
            let (res, _) = retry_on_sharing_violation(ctx.fs_ops, || {
                ctx.fs_ops.rename_file(part_path, &dest_path)
            });
            res?;
        }

        record_file_stat(
            ctx.store,
            track,
            playlist_name,
            &rel_path,
            &dest_path,
            tags_digest,
        )?;
    }
    Ok(())
}

pub(crate) fn place_existing_track_into_missing_playlists(
    ctx: &mut SyncDiskContext<'_>,
    track: &Track,
    existing_path: &Path,
    target_playlists: &[String],
) -> Result<(), CoreError> {
    let tmp_dir = ctx.library_root.join(".lomus").join("tmp");
    fs::create_dir_all(&tmp_dir)?;

    let local_files = ctx.store.list_local_files()?;
    let existing_digest = local_files
        .iter()
        .find(|lf| lf.codec == track.codec && lf.stream_hash == track.stream_hash)
        .map(|lf| lf.last_tags_digest.clone())
        .unwrap_or_default();

    for playlist_name in target_playlists {
        if local_files.iter().any(|lf| {
            lf.playlist_name == *playlist_name
                && lf.codec == track.codec
                && lf.stream_hash == track.stream_hash
        }) {
            continue;
        }
        let playlist_dir = ctx.library_root.join(playlist_name);
        fs::create_dir_all(&playlist_dir)?;
        let rel_path = format!("{playlist_name}/{}", track.canonical_filename);
        let dest_path = playlist_dir.join(&track.canonical_filename);
        if dest_path.exists() {
            ctx.warnings.push(format!(
                "Skipped placing Track {} into '{rel_path}' because an existing file already occupies that path",
                track.track_id
            ));
            continue;
        }
        stage_and_rename_file(&tmp_dir, existing_path, &dest_path, ctx.fs_ops)?;
        record_file_stat(
            ctx.store,
            track,
            playlist_name,
            &rel_path,
            &dest_path,
            &existing_digest,
        )?;
    }
    Ok(())
}

pub(crate) fn record_file_stat(
    store: &LocalStore,
    track: &Track,
    playlist_name: &str,
    rel_path: &str,
    dest_path: &Path,
    tags_digest: &str,
) -> Result<(), CoreError> {
    let meta = fs::metadata(dest_path)?;
    let file_size = meta.len() as i64;
    let mtime_ns = meta
        .modified()?
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0);
    let track_id_fk = if store.track_in_catalog(track.track_id)? {
        Some(track.track_id)
    } else {
        None
    };
    store.record_local_file_entry(&LocalFileRecord {
        relative_path: rel_path.to_string(),
        playlist_name: playlist_name.to_string(),
        filename: track.canonical_filename.clone(),
        file_size,
        mtime_ns,
        codec: track.codec.clone(),
        stream_hash: track.stream_hash.clone(),
        track_id: track_id_fk,
        last_tags_digest: tags_digest.to_string(),
        last_seen_scan_id: 0,
    })
}
