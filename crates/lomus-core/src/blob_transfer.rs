use crate::audio::inspect_audio_file_with_ext;
use crate::credentials::CredentialStore;
use crate::domain::{
    BlobDeliveryState, BlobKind, LocalFileRecord, PendingDownload, Playlist, PlaylistMembership,
    Track,
};
use crate::error::CoreError;
use crate::fs_ops::{FsOps, retry_on_sharing_violation};
use crate::p2p::{
    DeviceDiscovery, DiscoveredDevice, DiscoverySource, build_pinned_https_client,
    device_https_base_url, ensure_tls_identity,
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
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::SocketAddr;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};
use uuid::Uuid;

#[derive(Debug, Default)]
pub(crate) struct BlobTransferStats {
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
}

pub(crate) struct BlobTransferContext<'a> {
    pub client: &'a reqwest::Client,
    pub credentials: &'a dyn CredentialStore,
    pub device_id: Uuid,
    pub server_url: &'a str,
    pub token: &'a str,
    pub discovery: &'a dyn DeviceDiscovery,
    pub discovery_timeout: Duration,
}

pub(crate) async fn transfer_missing_blobs(
    ctx: &mut SyncDiskContext<'_>,
    net: &BlobTransferContext<'_>,
) -> Result<BlobTransferStats, CoreError> {
    let mut stats = BlobTransferStats::default();
    let client = net.client;
    let credentials = net.credentials;
    let device_id = net.device_id;
    let server_url = net.server_url;
    let token = net.token;
    let discovery = net.discovery;
    let discovery_timeout = net.discovery_timeout;

    ensure_registered_tls_identity(client, credentials, device_id, server_url, token).await?;

    let devices_resp: DevicesListResponse =
        get_json(client, &format!("{server_url}/devices"), token).await?;
    let remote_devices: HashMap<Uuid, DeviceInfo> = devices_resp
        .devices
        .into_iter()
        .filter(|d| d.device_id != device_id)
        .map(|d| (d.device_id, d))
        .collect();

    let pending_resp: PendingBlobsResponse =
        get_json(client, &format!("{server_url}/blobs/pending"), token).await?;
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
            if pending_holders.contains_key(&(BlobKind::Track, id_str.clone())) {
                push_ack(BlobKind::Track, id_str, BlobDeliveryState::Delivered);
            }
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

    for tag in ctx.store.list_all_track_tags()? {
        if tag.field_name == "cover_art_hash"
            && let Some(art_hash) = tag.field_value
            && needed_track_ids.contains(&tag.track_id.to_string())
        {
            referenced_art_hashes.insert(art_hash.clone());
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

    // Acknowledge unreferenced or tombstoned pending blobs as `not_needed`.
    for (kind, blob_id) in pending_holders.keys() {
        match kind {
            BlobKind::Track if !needed_track_ids.contains(blob_id) => {
                push_ack(
                    BlobKind::Track,
                    blob_id.clone(),
                    BlobDeliveryState::NotNeeded,
                );
            }
            BlobKind::CoverArt if !referenced_art_hashes.contains(blob_id) => {
                if ctx
                    .store
                    .resolve_local_cover_art_path(ctx.library_root, blob_id)?
                    .is_some()
                {
                    push_ack(
                        BlobKind::CoverArt,
                        blob_id.clone(),
                        BlobDeliveryState::Delivered,
                    );
                } else {
                    push_ack(
                        BlobKind::CoverArt,
                        blob_id.clone(),
                        BlobDeliveryState::NotNeeded,
                    );
                }
            }
            _ => {}
        }
    }

    let needs_network = !missing_cover_arts.is_empty() || !tracks_needing_download.is_empty();
    let discovered_devices = if needs_network {
        discovery.discover(device_id, discovery_timeout)?
    } else {
        Vec::new()
    };

    for (art_hash, (mime_type, referencing_tracks)) in missing_cover_arts {
        let holder_ids = pending_holders
            .get(&(BlobKind::CoverArt, art_hash.clone()))
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let candidates = build_device_endpoints(holder_ids, &remote_devices, &discovered_devices);
        if candidates.is_empty() {
            ctx.warnings.push(format!(
                "No reachable Device with registered TLS fingerprint for Cover Art {art_hash}"
            ));
            continue;
        }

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
        };

        let resumed = match download_with_candidates(ctx, &spec, &candidates).await {
            Ok(r) => r,
            Err(err) => {
                flush_pending_acks(client, server_url, token, &mut acks_to_send, &mut stats).await;
                return Err(err);
            }
        };
        if resumed {
            stats.resumed_downloads += 1;
        }

        let actual_hash = sha256_file_hex(&part_path)?;
        if actual_hash != art_hash {
            let _ = fs::remove_file(&part_path);
            ctx.store
                .remove_pending_download(BlobKind::CoverArt, &art_hash)?;
            flush_pending_acks(client, server_url, token, &mut acks_to_send, &mut stats).await;
            return Err(CoreError::BlobHashMismatch {
                blob_kind: BlobKind::CoverArt,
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

    for (track, target_playlists) in tracks_needing_download {
        let track_id_str = track.track_id.to_string();
        let holder_ids = pending_holders
            .get(&(BlobKind::Track, track_id_str.clone()))
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let candidates = build_device_endpoints(holder_ids, &remote_devices, &discovered_devices);
        if candidates.is_empty() {
            ctx.warnings.push(format!(
                "No reachable Device with registered TLS fingerprint for Track {} ({})",
                track.canonical_filename, track.track_id
            ));
            continue;
        }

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
        };

        let resumed = match download_with_candidates(ctx, &spec, &candidates).await {
            Ok(r) => r,
            Err(err) => {
                flush_pending_acks(client, server_url, token, &mut acks_to_send, &mut stats).await;
                return Err(err);
            }
        };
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
            flush_pending_acks(client, server_url, token, &mut acks_to_send, &mut stats).await;
            return Err(CoreError::BlobHashMismatch {
                blob_kind: BlobKind::Track,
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

async fn flush_pending_acks(
    client: &reqwest::Client,
    server_url: &str,
    token: &str,
    acks: &mut Vec<BlobAckItem>,
    stats: &mut BlobTransferStats,
) {
    if acks.is_empty() {
        return;
    }
    let batch = std::mem::take(acks);
    if let Ok(resp) = post_blobs_ack(client, server_url, token, batch).await {
        stats.acked_blobs += resp.updated;
    }
}

async fn parse_json_response<T: DeserializeOwned>(resp: reqwest::Response) -> Result<T, CoreError> {
    let status = resp.status();
    if !status.is_success() {
        return Err(parse_http_error(
            status,
            resp.text().await.unwrap_or_default(),
        ));
    }
    resp.json().await.map_err(CoreError::from)
}

async fn get_json<T: DeserializeOwned>(
    client: &reqwest::Client,
    url: &str,
    token: &str,
) -> Result<T, CoreError> {
    let resp = client.get(url).bearer_auth(token).send().await?;
    parse_json_response(resp).await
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
    let _: DeviceInfo = parse_json_response(resp).await?;
    Ok(())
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
    parse_json_response(resp).await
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
    candidates: &[DeviceEndpoint],
) -> Result<bool, CoreError> {
    if let Some(parent) = spec.part_path.parent() {
        fs::create_dir_all(parent)?;
    }

    let mut last_err: Option<CoreError> = None;
    for candidate in candidates {
        match download_from_device_resumable(ctx, spec, candidate).await {
            Ok(resumed) => return Ok(resumed),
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
) -> Result<bool, CoreError> {
    let client = build_pinned_https_client(&endpoint.tls_fingerprint)?;
    let url = format!(
        "{}/p2p/v1/blobs/{}/{}",
        device_https_base_url(endpoint.addr),
        spec.kind.as_str(),
        spec.id
    );

    let mut attempt_from_zero = false;
    loop {
        let existing_bytes = if attempt_from_zero {
            0
        } else {
            fs::metadata(spec.part_path).map(|m| m.len()).unwrap_or(0)
        };
        let resumed = existing_bytes > 0;
        persist_pending_download(ctx, spec, None, existing_bytes, None)?;

        let mut req = client.get(&url);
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
            let msg = format!(
                "remote Device {} returned HTTP {} for {}",
                endpoint.device_id,
                status.as_u16(),
                url
            );
            let _ = persist_pending_download(ctx, spec, None, existing_bytes, Some(&msg));
            return Err(CoreError::P2p(msg));
        }

        return stream_response_to_part(ctx, spec, resp, existing_bytes).await;
    }
}

async fn stream_response_to_part(
    ctx: &SyncDiskContext<'_>,
    spec: &BlobDownloadSpec<'_>,
    mut resp: reqwest::Response,
    existing_bytes: u64,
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
            let err = CoreError::P2p(format!(
                "missing or invalid Content-Range in 206 response for {}",
                spec.id
            ));
            let _ =
                persist_pending_download(ctx, spec, None, existing_bytes, Some(&err.to_string()));
            return Err(err);
        };
        if start != existing_bytes {
            let err = CoreError::P2p(format!(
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
    loop {
        match resp.chunk().await {
            Ok(Some(chunk)) => {
                file.write_all(&chunk)?;
                written_total += chunk.len() as u64;
                received_this_attempt += chunk.len() as u64;
                persist_pending_download(ctx, spec, total_bytes, written_total, None)?;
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
        let err = CoreError::P2p(format!(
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
