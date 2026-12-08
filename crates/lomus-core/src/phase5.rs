use crate::audio::inspect_audio_file_with_ext;
use crate::credentials::CredentialStore;
use crate::domain::{
    BlobDeliveryState, BlobKind, LocalFileRecord, PendingDownload, Playlist, PlaylistMembership,
    Track,
};
use crate::error::CoreError;
use crate::fs_ops::retry_on_sharing_violation;
use crate::p2p::{
    DiscoveredPeer, PeerDiscovery, PeerSource, build_pinned_https_client, ensure_tls_identity,
    peer_https_base_url,
};
use crate::protocol::{
    BlobAckItem, BlobsAckRequest, BlobsAckResponse, DeviceInfo, DevicesListResponse,
    PendingBlobsResponse, UpdateDeviceEndpointRequest,
};
use crate::store::LocalStore;
use crate::sync::{SyncDiskContext, materialize_track_tags_on_disk, parse_http_error};
use chrono::Utc;
use reqwest::StatusCode;
use reqwest::header::{CONTENT_LENGTH, CONTENT_RANGE, RANGE};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::SocketAddr;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};
use uuid::Uuid;

#[derive(Debug, Default)]
pub(crate) struct Phase5Stats {
    pub downloaded_tracks: usize,
    pub downloaded_cover_arts: usize,
    pub resumed_downloads: usize,
    pub acked_blobs: usize,
}

struct PeerCandidate {
    device_id: Uuid,
    addr: SocketAddr,
    tls_fingerprint: String,
    source: PeerSource,
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_phase5_blob_transfers(
    ctx: &mut SyncDiskContext<'_>,
    client: &reqwest::Client,
    credentials: &dyn CredentialStore,
    device_id: Uuid,
    server_url: &str,
    token: &str,
    discovery: &dyn PeerDiscovery,
    discovery_timeout: Duration,
) -> Result<Phase5Stats, CoreError> {
    let mut stats = Phase5Stats::default();

    ensure_registered_tls_identity(client, credentials, device_id, server_url, token).await?;

    let devices_resp = fetch_devices(client, server_url, token).await?;
    ctx.store.replace_peer_devices(&devices_resp.devices)?;
    let peers_by_id: HashMap<Uuid, DeviceInfo> = devices_resp
        .devices
        .into_iter()
        .filter(|d| d.device_id != device_id)
        .map(|d| (d.device_id, d))
        .collect();

    let pending_resp = fetch_pending_blobs(client, server_url, token).await?;
    let mut pending_holders: HashMap<(BlobKind, String), Vec<Uuid>> = HashMap::new();
    for entry in pending_resp.pending {
        pending_holders.insert((entry.blob_kind, entry.blob_id), entry.holder_device_ids);
    }

    let mut acks_to_send: Vec<BlobAckItem> = Vec::new();
    let mut acked_keys: HashSet<(BlobKind, String)> = HashSet::new();
    let mut push_ack = |kind: BlobKind, blob_id: String, state: BlobDeliveryState| {
        if acked_keys.insert((kind, blob_id.clone())) {
            acks_to_send.push(BlobAckItem {
                blob_kind: kind,
                blob_id,
                state,
            });
        }
    };

    // Satisfy extra Playlist placements for Tracks already present locally.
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

    let mut tracks_needing_download: Vec<(Track, Vec<String>)> = Vec::new();
    for track in active_tracks {
        let Some(target_playlists) = memberships_by_track.get(&track.track_id) else {
            continue;
        };
        if target_playlists.is_empty() {
            continue;
        }

        if let Some((existing_path, _)) = ctx
            .store
            .resolve_local_track_path(ctx.library_root, &track.track_id.to_string())?
        {
            place_existing_track_into_missing_playlists(
                ctx,
                &track,
                &existing_path,
                target_playlists,
            )?;
            let id_str = track.track_id.to_string();
            if pending_holders.contains_key(&(BlobKind::Track, id_str.clone())) {
                push_ack(BlobKind::Track, id_str, BlobDeliveryState::Delivered);
            }
        } else {
            tracks_needing_download.push((track, target_playlists.clone()));
        }
    }

    // Collect Cover Art hashes referenced by live Tracks that are not yet cached locally.
    let mut missing_cover_arts: BTreeMap<String, (String, Vec<Uuid>)> = BTreeMap::new();
    let cover_art_meta: HashMap<String, String> = ctx
        .store
        .list_cover_art_blobs()?
        .into_iter()
        .map(|(art, _)| (art.art_hash, art.mime_type))
        .collect();
    let mut tracks_by_art: HashMap<String, Vec<Uuid>> = HashMap::new();
    for tag in ctx.store.list_all_track_tags()? {
        if tag.field_name == "cover_art_hash"
            && let Some(art_hash) = tag.field_value
        {
            tracks_by_art
                .entry(art_hash.clone())
                .or_default()
                .push(tag.track_id);
            if ctx
                .store
                .resolve_local_cover_art_path(ctx.library_root, &art_hash)?
                .is_some()
            {
                if pending_holders.contains_key(&(BlobKind::CoverArt, art_hash.clone())) {
                    push_ack(BlobKind::CoverArt, art_hash, BlobDeliveryState::Delivered);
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
    for (kind, blob_id) in pending_holders.keys() {
        if *kind == BlobKind::CoverArt
            && ctx
                .store
                .resolve_local_cover_art_path(ctx.library_root, blob_id)?
                .is_none()
        {
            let mime = cover_art_meta
                .get(blob_id)
                .cloned()
                .unwrap_or_else(|| "application/octet-stream".to_string());
            missing_cover_arts
                .entry(blob_id.clone())
                .or_insert_with(|| (mime, Vec::new()));
        }
    }

    let needs_network = !missing_cover_arts.is_empty() || !tracks_needing_download.is_empty();
    let discovered_peers = if needs_network {
        discovery.discover(device_id, discovery_timeout)?
    } else {
        Vec::new()
    };

    // Download missing Cover Art blobs first so placed Tracks can embed them immediately.
    for (art_hash, (mime_type, referencing_tracks)) in missing_cover_arts {
        let holder_ids = pending_holders
            .get(&(BlobKind::CoverArt, art_hash.clone()))
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let candidates = build_peer_candidates(holder_ids, &peers_by_id, &discovered_peers);
        if candidates.is_empty() {
            ctx.warnings.push(format!(
                "No reachable peer with registered TLS fingerprint for Cover Art {art_hash}"
            ));
            continue;
        }

        let part_path = ctx
            .library_root
            .join(".lomus")
            .join("tmp")
            .join(format!("{art_hash}.part"));
        let resumed = download_with_candidates(
            ctx,
            BlobKind::CoverArt,
            &art_hash,
            &art_hash,
            None,
            &part_path,
            &candidates,
        )
        .await?;
        if resumed {
            stats.resumed_downloads += 1;
        }

        let actual_hash = sha256_file_hex(&part_path)?;
        if actual_hash != art_hash {
            let _ = fs::remove_file(&part_path);
            ctx.store
                .remove_pending_download(BlobKind::CoverArt, &art_hash)?;
            return Err(CoreError::BlobHashMismatch {
                blob_kind: "cover_art".to_string(),
                blob_id: art_hash.clone(),
                expected: art_hash,
                actual: actual_hash,
            });
        }

        let art_dir = ctx.library_root.join(".lomus").join("art");
        fs::create_dir_all(&art_dir)?;
        let art_dest = art_dir.join(&art_hash);
        let (rename_res, _) = retry_on_sharing_violation(ctx.fs_ops, || {
            ctx.fs_ops.rename_file(&part_path, &art_dest)
        });
        rename_res?;

        let byte_size = fs::metadata(&art_dest)?.len() as i64;
        ctx.store
            .record_cover_art_cached_path(&art_hash, &mime_type, byte_size, &art_dest)?;
        ctx.store
            .remove_pending_download(BlobKind::CoverArt, &art_hash)?;
        stats.downloaded_cover_arts += 1;
        push_ack(BlobKind::CoverArt, art_hash, BlobDeliveryState::Delivered);

        for tid in referencing_tracks {
            materialize_track_tags_on_disk(ctx, tid)?;
        }
    }

    // Download missing Audio Tracks into <Library Root>/.lomus/tmp/<hash>.part, verify stream hash,
    // and atomically place into all target Playlist directories.
    for (track, target_playlists) in tracks_needing_download {
        let track_id_str = track.track_id.to_string();
        let holder_ids = pending_holders
            .get(&(BlobKind::Track, track_id_str.clone()))
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let candidates = build_peer_candidates(holder_ids, &peers_by_id, &discovered_peers);
        if candidates.is_empty() {
            ctx.warnings.push(format!(
                "No reachable peer with registered TLS fingerprint for Track {} ({})",
                track.canonical_filename, track.track_id
            ));
            continue;
        }

        let part_path = ctx
            .library_root
            .join(".lomus")
            .join("tmp")
            .join(format!("{}.part", track.stream_hash));
        let resumed = download_with_candidates(
            ctx,
            BlobKind::Track,
            &track_id_str,
            &track.stream_hash,
            Some(&track.codec),
            &part_path,
            &candidates,
        )
        .await?;
        if resumed {
            stats.resumed_downloads += 1;
        }

        let ext_hint = Path::new(&track.canonical_filename)
            .extension()
            .and_then(|e| e.to_str())
            .or(Some(track.codec.as_str()));
        let inspected = inspect_audio_file_with_ext(&part_path, ext_hint)?;
        if inspected.codec != track.codec || inspected.stream_hash != track.stream_hash {
            let _ = fs::remove_file(&part_path);
            ctx.store
                .remove_pending_download(BlobKind::Track, &track_id_str)?;
            return Err(CoreError::BlobHashMismatch {
                blob_kind: "track".to_string(),
                blob_id: track_id_str,
                expected: format!("{}:{}", track.codec, track.stream_hash),
                actual: format!("{}:{}", inspected.codec, inspected.stream_hash),
            });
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
        materialize_track_tags_on_disk(ctx, track.track_id)?;

        stats.downloaded_tracks += 1;
        push_ack(BlobKind::Track, track_id_str, BlobDeliveryState::Delivered);
    }

    if !acks_to_send.is_empty() {
        let resp = post_blobs_ack(client, server_url, token, acks_to_send).await?;
        stats.acked_blobs += resp.updated;
    }

    Ok(stats)
}

async fn ensure_registered_tls_identity(
    client: &reqwest::Client,
    credentials: &dyn CredentialStore,
    device_id: Uuid,
    server_url: &str,
    token: &str,
) -> Result<(), CoreError> {
    if credentials.load_tls_identity(device_id)?.is_some() {
        return Ok(());
    }
    let identity = ensure_tls_identity(credentials, device_id, &device_id.simple().to_string())?;
    let resp = client
        .post(format!("{server_url}/devices/endpoint"))
        .bearer_auth(token)
        .json(&UpdateDeviceEndpointRequest {
            tls_fingerprint: Some(identity.fingerprint),
            p2p_addr: None,
            clear_p2p_addr: false,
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
    Ok(())
}

async fn fetch_devices(
    client: &reqwest::Client,
    server_url: &str,
    token: &str,
) -> Result<DevicesListResponse, CoreError> {
    let resp = client
        .get(format!("{server_url}/devices"))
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
    resp.json().await.map_err(CoreError::from)
}

async fn fetch_pending_blobs(
    client: &reqwest::Client,
    server_url: &str,
    token: &str,
) -> Result<PendingBlobsResponse, CoreError> {
    let resp = client
        .get(format!("{server_url}/blobs/pending"))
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
    resp.json().await.map_err(CoreError::from)
}

async fn post_blobs_ack(
    client: &reqwest::Client,
    server_url: &str,
    token: &str,
    acks: Vec<BlobAckItem>,
) -> Result<BlobsAckResponse, CoreError> {
    let resp = client
        .post(format!("{server_url}/blobs/ack"))
        .bearer_auth(token)
        .json(&BlobsAckRequest { acks })
        .send()
        .await?;
    let status = resp.status();
    if !status.is_success() {
        return Err(parse_http_error(
            status,
            resp.text().await.unwrap_or_default(),
        ));
    }
    resp.json().await.map_err(CoreError::from)
}

fn build_peer_candidates(
    holder_ids: &[Uuid],
    peers_by_id: &HashMap<Uuid, DeviceInfo>,
    discovered: &[DiscoveredPeer],
) -> Vec<PeerCandidate> {
    let mut out = Vec::new();
    let mut seen: HashSet<(Uuid, SocketAddr)> = HashSet::new();

    let matches_holder = |id: &Uuid| holder_ids.is_empty() || holder_ids.contains(id);

    // 1. Prefer discovered LAN peers (mDNS or trait-provided).
    for peer in discovered {
        if !matches_holder(&peer.device_id) {
            continue;
        }
        let Some(info) = peers_by_id.get(&peer.device_id) else {
            continue;
        };
        let Some(expected_fp) = info
            .tls_fingerprint
            .as_ref()
            .filter(|s| !s.trim().is_empty())
        else {
            continue;
        };
        if seen.insert((peer.device_id, peer.addr)) {
            out.push(PeerCandidate {
                device_id: peer.device_id,
                addr: peer.addr,
                tls_fingerprint: expected_fp.clone(),
                source: peer.source,
            });
        }
    }

    // 2. Fallback to Tailscale / Catalog-registered `p2p_addr` endpoints.
    for (peer_id, info) in peers_by_id {
        if !matches_holder(peer_id) {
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
        if seen.insert((*peer_id, addr)) {
            out.push(PeerCandidate {
                device_id: *peer_id,
                addr,
                tls_fingerprint: expected_fp.clone(),
                source: PeerSource::Tailscale,
            });
        }
    }

    out
}

async fn download_with_candidates(
    ctx: &mut SyncDiskContext<'_>,
    blob_kind: BlobKind,
    blob_id: &str,
    expected_hash: &str,
    codec: Option<&str>,
    part_path: &Path,
    candidates: &[PeerCandidate],
) -> Result<bool, CoreError> {
    if let Some(parent) = part_path.parent() {
        fs::create_dir_all(parent)?;
    }

    let mut last_err: Option<CoreError> = None;
    for candidate in candidates {
        match download_from_peer_resumable(
            ctx,
            blob_kind,
            blob_id,
            expected_hash,
            codec,
            part_path,
            candidate,
        )
        .await
        {
            Ok(resumed) => return Ok(resumed),
            Err(err) => {
                ctx.warnings.push(format!(
                    "P2P download attempt from peer {} ({:?} {}) failed: {err}",
                    candidate.device_id, candidate.source, candidate.addr
                ));
                last_err = Some(err);
            }
        }
    }

    Err(last_err.unwrap_or_else(|| {
        CoreError::P2p(format!(
            "no peer succeeded for {} {blob_id}",
            blob_kind.as_str()
        ))
    }))
}

async fn download_from_peer_resumable(
    ctx: &SyncDiskContext<'_>,
    blob_kind: BlobKind,
    blob_id: &str,
    expected_hash: &str,
    codec: Option<&str>,
    part_path: &Path,
    candidate: &PeerCandidate,
) -> Result<bool, CoreError> {
    let existing_bytes = fs::metadata(part_path).map(|m| m.len()).unwrap_or(0);
    let resumed = existing_bytes > 0;
    let part_path_str = part_path.to_string_lossy().to_string();

    ctx.store.upsert_pending_download(&PendingDownload {
        blob_kind,
        blob_id: blob_id.to_string(),
        expected_hash: expected_hash.to_string(),
        codec: codec.map(str::to_string),
        total_bytes: None,
        downloaded_bytes: existing_bytes as i64,
        part_path: part_path_str.clone(),
        last_error: None,
        updated_at: Utc::now(),
    })?;

    let client = build_pinned_https_client(&candidate.tls_fingerprint)?;
    let url = format!(
        "{}/p2p/v1/blobs/{}/{}",
        peer_https_base_url(candidate.addr),
        blob_kind.as_str(),
        blob_id
    );

    let mut req = client.get(&url);
    if existing_bytes > 0 {
        req = req.header(RANGE, format!("bytes={existing_bytes}-"));
    }

    let mut resp = match req.send().await {
        Ok(r) => r,
        Err(err) => {
            let core_err = CoreError::from(err);
            let _ = record_pending_download_err(
                ctx,
                blob_kind,
                blob_id,
                expected_hash,
                codec,
                None,
                existing_bytes,
                &part_path_str,
                &core_err.to_string(),
            );
            return Err(core_err);
        }
    };

    let status = resp.status();
    if status == StatusCode::RANGE_NOT_SATISFIABLE {
        if let Some(total) = parse_content_range_total(resp.headers())
            && total == existing_bytes
            && total > 0
        {
            return Ok(resumed);
        }
        // Reset corrupt oversized .part and retry from 0.
        let _ = fs::remove_file(part_path);
        return Box::pin(download_from_peer_resumable_from_zero(
            ctx,
            blob_kind,
            blob_id,
            expected_hash,
            codec,
            part_path,
            &client,
            &url,
        ))
        .await
        .map(|()| false);
    }

    if !status.is_success() {
        let msg = format!(
            "peer {} returned HTTP {} for {}",
            candidate.device_id,
            status.as_u16(),
            url
        );
        let _ = record_pending_download_err(
            ctx,
            blob_kind,
            blob_id,
            expected_hash,
            codec,
            None,
            existing_bytes,
            &part_path_str,
            &msg,
        );
        return Err(CoreError::P2p(msg));
    }

    let expected_chunk_len = resp
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());

    let (mut file, mut written_total, total_bytes) = if status == StatusCode::PARTIAL_CONTENT {
        let total = parse_content_range_total(resp.headers()).map(|n| n as i64);
        let mut f = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(part_path)?;
        f.seek(SeekFrom::Start(existing_bytes))?;
        (f, existing_bytes, total)
    } else {
        let total = expected_chunk_len.map(|n| n as i64);
        let f = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(part_path)?;
        (f, 0u64, total)
    };

    let mut received_this_attempt = 0u64;
    loop {
        match resp.chunk().await {
            Ok(Some(chunk)) => {
                file.write_all(&chunk)?;
                written_total += chunk.len() as u64;
                received_this_attempt += chunk.len() as u64;
                ctx.store.upsert_pending_download(&PendingDownload {
                    blob_kind,
                    blob_id: blob_id.to_string(),
                    expected_hash: expected_hash.to_string(),
                    codec: codec.map(str::to_string),
                    total_bytes,
                    downloaded_bytes: written_total as i64,
                    part_path: part_path_str.clone(),
                    last_error: None,
                    updated_at: Utc::now(),
                })?;
            }
            Ok(None) => break,
            Err(err) => {
                let _ = file.flush();
                let _ = file.sync_all();
                let core_err = CoreError::from(err);
                let _ = record_pending_download_err(
                    ctx,
                    blob_kind,
                    blob_id,
                    expected_hash,
                    codec,
                    total_bytes,
                    written_total,
                    &part_path_str,
                    &core_err.to_string(),
                );
                return Err(core_err);
            }
        }
    }
    file.sync_all()?;

    if let Some(expected_len) = expected_chunk_len
        && received_this_attempt < expected_len
    {
        let err = CoreError::P2p(format!(
            "truncated download for {blob_id}: got {received_this_attempt} of {expected_len} bytes"
        ));
        let _ = record_pending_download_err(
            ctx,
            blob_kind,
            blob_id,
            expected_hash,
            codec,
            total_bytes,
            written_total,
            &part_path_str,
            &err.to_string(),
        );
        return Err(err);
    }

    Ok(resumed && status == StatusCode::PARTIAL_CONTENT)
}

#[allow(clippy::too_many_arguments)]
async fn download_from_peer_resumable_from_zero(
    ctx: &SyncDiskContext<'_>,
    blob_kind: BlobKind,
    blob_id: &str,
    expected_hash: &str,
    codec: Option<&str>,
    part_path: &Path,
    client: &reqwest::Client,
    url: &str,
) -> Result<(), CoreError> {
    let mut resp = client.get(url).send().await?;
    if !resp.status().is_success() {
        return Err(CoreError::P2p(format!(
            "peer returned HTTP {} for {url}",
            resp.status().as_u16()
        )));
    }
    let total = resp
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<i64>().ok());
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(part_path)?;
    let mut written = 0u64;
    while let Some(chunk) = resp.chunk().await? {
        file.write_all(&chunk)?;
        written += chunk.len() as u64;
    }
    file.sync_all()?;
    ctx.store.upsert_pending_download(&PendingDownload {
        blob_kind,
        blob_id: blob_id.to_string(),
        expected_hash: expected_hash.to_string(),
        codec: codec.map(str::to_string),
        total_bytes: total,
        downloaded_bytes: written as i64,
        part_path: part_path.to_string_lossy().to_string(),
        last_error: None,
        updated_at: Utc::now(),
    })?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn record_pending_download_err(
    ctx: &SyncDiskContext<'_>,
    blob_kind: BlobKind,
    blob_id: &str,
    expected_hash: &str,
    codec: Option<&str>,
    total_bytes: Option<i64>,
    downloaded_bytes: u64,
    part_path: &str,
    error: &str,
) -> Result<(), CoreError> {
    ctx.store.upsert_pending_download(&PendingDownload {
        blob_kind,
        blob_id: blob_id.to_string(),
        expected_hash: expected_hash.to_string(),
        codec: codec.map(str::to_string),
        total_bytes,
        downloaded_bytes: downloaded_bytes as i64,
        part_path: part_path.to_string(),
        last_error: Some(error.to_string()),
        updated_at: Utc::now(),
    })
}

fn parse_content_range_total(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    let raw = headers.get(CONTENT_RANGE)?.to_str().ok()?;
    let (_, total_str) = raw.rsplit_once('/')?;
    total_str.trim().parse::<u64>().ok()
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
            let stage_path = tmp_dir.join(format!("{}.stage", Uuid::new_v4()));
            fs::copy(part_path, &stage_path)?;
            let (res, _) = retry_on_sharing_violation(ctx.fs_ops, || {
                ctx.fs_ops.rename_file(&stage_path, &dest_path)
            });
            if let Err(err) = res {
                let _ = fs::remove_file(&stage_path);
                return Err(err.into());
            }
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

fn place_existing_track_into_missing_playlists(
    ctx: &SyncDiskContext<'_>,
    track: &Track,
    existing_path: &Path,
    target_playlists: &[String],
) -> Result<(), CoreError> {
    let tmp_dir = ctx.library_root.join(".lomus").join("tmp");
    fs::create_dir_all(&tmp_dir)?;

    let existing_digest = ctx
        .store
        .list_local_files()?
        .into_iter()
        .find(|lf| lf.codec == track.codec && lf.stream_hash == track.stream_hash)
        .map(|lf| lf.last_tags_digest)
        .unwrap_or_default();

    for playlist_name in target_playlists {
        let playlist_dir = ctx.library_root.join(playlist_name);
        fs::create_dir_all(&playlist_dir)?;
        let rel_path = format!("{playlist_name}/{}", track.canonical_filename);
        let dest_path = playlist_dir.join(&track.canonical_filename);
        if dest_path.exists() {
            continue;
        }
        let stage_path = tmp_dir.join(format!("{}.stage", Uuid::new_v4()));
        fs::copy(existing_path, &stage_path)?;
        let (res, _) = retry_on_sharing_violation(ctx.fs_ops, || {
            ctx.fs_ops.rename_file(&stage_path, &dest_path)
        });
        if let Err(err) = res {
            let _ = fs::remove_file(&stage_path);
            return Err(err.into());
        }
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

fn record_file_stat(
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
    store.record_local_file_entry(&LocalFileRecord {
        relative_path: rel_path.to_string(),
        playlist_name: playlist_name.to_string(),
        filename: track.canonical_filename.clone(),
        file_size,
        mtime_ns,
        codec: track.codec.clone(),
        stream_hash: track.stream_hash.clone(),
        track_id: Some(track.track_id),
        last_tags_digest: tags_digest.to_string(),
        last_seen_scan_id: 0,
    })
}
