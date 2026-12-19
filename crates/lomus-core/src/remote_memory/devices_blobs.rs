use super::{
    BlobKey, DeviceRecord, MemoryCatalogState, MemoryPairingCode, StagedBlobRecord, server_err,
};
use crate::domain::{BlobDeliveryState, BlobKind, truncate_utc_micros};
use crate::error::CoreError;
use crate::protocol::{
    BlobsAckRequest, BlobsAckResponse, CreatePairingCodeRequest, CreatePairingCodeResponse,
    DeviceInfo, InitDeviceRequest, InitDeviceResponse, PairDeviceRequest, PendingBlobSource,
    PendingBlobsResponse, PresignBlobRequest, PresignDownloadResponse, PresignUploadResponse,
    PresignUploadStatus, RevokeDeviceResponse, RotateTlsFingerprintRequest, StageCompleteRequest,
    StageCompleteResponse, StagingNeededBlob, UpdateDeviceEndpointRequest, normalize_pairing_code,
};
use crate::remote::conflict_error;
use chrono::{Duration, Utc};
use uuid::Uuid;

const DEFAULT_PAIRING_TTL_SECS: u64 = 600;
const MIN_PAIRING_TTL_SECS: u64 = 30;
const MAX_PAIRING_TTL_SECS: u64 = 3600;
const PRESIGN_EXPIRES_IN_SECS: u64 = 900;

fn validate_blob_ref(kind: BlobKind, id: &str) -> Result<(), CoreError> {
    if id.trim().is_empty() {
        return Err(server_err(
            400,
            "invalid_blob_id",
            "blob_id must be non-empty",
        ));
    }
    if kind == BlobKind::Track && Uuid::parse_str(id).is_err() {
        return Err(server_err(
            400,
            "invalid_blob_id",
            "track blob_id must be a valid UUID",
        ));
    }
    Ok(())
}

fn blob_r2_key(kind: BlobKind, blob_id: &str) -> String {
    match kind {
        BlobKind::Track => format!("tracks/{blob_id}"),
        BlobKind::CoverArt => format!("cover-art/{blob_id}"),
    }
}

impl MemoryCatalogState {
    pub(super) fn ensure_active_device(&self, device_id: Uuid) -> Result<(), CoreError> {
        match self.devices.get(&device_id) {
            Some(dev) if dev.revoked_at.is_none() => Ok(()),
            _ => Err(server_err(
                401,
                "invalid_bearer_token",
                "device is not registered or has been revoked",
            )),
        }
    }

    pub(super) fn touch_device_sync(&mut self, device_id: Uuid) {
        if let Some(dev) = self.devices.get_mut(&device_id) {
            dev.last_sync_at = Some(truncate_utc_micros(Utc::now()));
        }
    }

    fn device_info_for(&self, rec: &DeviceRecord) -> DeviceInfo {
        let mut pending_blob_deliveries: i64 = 0;
        let mut pending_blob_bytes: i64 = 0;
        for ((blob_key, dev_id), state) in &self.blob_deliveries {
            if *dev_id != rec.device_id || *state != BlobDeliveryState::Pending {
                continue;
            }
            pending_blob_deliveries += 1;
            let bytes = match blob_key.kind {
                BlobKind::Track => Uuid::parse_str(&blob_key.id)
                    .ok()
                    .and_then(|id| self.tracks.get(&id))
                    .map(|t| t.byte_size)
                    .unwrap_or(0),
                BlobKind::CoverArt => self
                    .cover_art_blobs
                    .get(&blob_key.id)
                    .map(|c| c.byte_size)
                    .unwrap_or(0),
            };
            pending_blob_bytes = pending_blob_bytes.saturating_add(bytes);
        }
        DeviceInfo {
            device_id: rec.device_id,
            name: rec.name.clone(),
            platform: rec.platform.clone(),
            tls_fingerprint: rec.tls_fingerprint.clone(),
            p2p_addr: rec.p2p_addr.clone(),
            last_pulled_seq: rec.last_pulled_seq,
            last_sync_at: rec.last_sync_at,
            pending_blob_deliveries,
            pending_blob_bytes,
            last_seen_ip: rec.last_seen_ip.clone(),
            created_at: Some(rec.created_at),
        }
    }

    pub(super) fn register_device(
        &mut self,
        device_id: Uuid,
        name: String,
        platform: String,
    ) -> DeviceInfo {
        if let Some(existing) = self.devices.get(&device_id)
            && existing.revoked_at.is_none()
        {
            return self.device_info_for(existing);
        }

        let now = truncate_utc_micros(Utc::now());
        let record = DeviceRecord {
            device_id,
            name: name.trim().to_string(),
            platform: platform.trim().to_string(),
            tls_fingerprint: None,
            p2p_addr: None,
            last_pulled_seq: 0,
            last_sync_at: None,
            last_seen_ip: None,
            created_at: now,
            revoked_at: None,
        };
        self.devices.insert(device_id, record);

        let live_track_ids: Vec<String> = self
            .tracks
            .values()
            .filter(|t| t.deleted_at.is_none())
            .map(|t| t.track_id.to_string())
            .collect();
        for tid in live_track_ids {
            self.blob_deliveries
                .entry((BlobKey::new(BlobKind::Track, tid), device_id))
                .or_insert(BlobDeliveryState::Pending);
        }

        let art_hashes: Vec<String> = self.cover_art_blobs.keys().cloned().collect();
        for hash in art_hashes {
            self.blob_deliveries
                .entry((BlobKey::new(BlobKind::CoverArt, hash), device_id))
                .or_insert(BlobDeliveryState::Pending);
        }

        let rec = self.devices.get(&device_id).expect("just inserted");
        self.device_info_for(rec)
    }

    fn register_onboarded_device(
        &mut self,
        raw_name: &str,
        raw_platform: &str,
        tls_fingerprint: Option<&str>,
    ) -> Result<InitDeviceResponse, CoreError> {
        let name = raw_name.trim();
        let platform = raw_platform.trim();
        if name.is_empty() || platform.is_empty() {
            return Err(server_err(
                400,
                "invalid_device_metadata",
                "device name and platform must be non-empty",
            ));
        }

        let device_id = Uuid::new_v4();
        self.register_device(device_id, name.to_string(), platform.to_string());
        if let Some(fp) = tls_fingerprint
            && let Some(rec) = self.devices.get_mut(&device_id)
        {
            rec.tls_fingerprint = Some(fp.to_string());
        }

        Ok(InitDeviceResponse {
            device_id,
            bearer_token: format!("mem-token-{device_id}"),
            catalog_seq: self.current_seq(),
        })
    }

    pub(super) fn init_device(
        &mut self,
        req: &InitDeviceRequest,
    ) -> Result<InitDeviceResponse, CoreError> {
        let valid_secret = match &self.bootstrap_secret {
            Some(expected) => req.bootstrap_secret == *expected,
            None => !req.bootstrap_secret.trim().is_empty(),
        };
        if !valid_secret {
            return Err(server_err(
                401,
                "invalid_bootstrap_secret",
                "invalid bootstrap secret",
            ));
        }

        self.register_onboarded_device(&req.name, &req.platform, req.tls_fingerprint.as_deref())
    }

    pub(super) fn pair_device(
        &mut self,
        req: &PairDeviceRequest,
    ) -> Result<InitDeviceResponse, CoreError> {
        let normalized = normalize_pairing_code(&req.code);
        if normalized.is_empty() {
            return Err(server_err(
                400,
                "invalid_pairing_code",
                "pairing code must not be empty",
            ));
        }

        let Some(existing) = self.pairing_codes.get(&normalized) else {
            return Err(server_err(
                401,
                "invalid_pairing_code",
                "invalid pairing code",
            ));
        };
        if existing.used_at.is_some() {
            return Err(server_err(
                410,
                "pairing_code_used",
                "pairing code has already been used",
            ));
        }
        if existing.expires_at <= Utc::now() {
            return Err(server_err(
                410,
                "pairing_code_expired",
                "pairing code has expired",
            ));
        }

        let resp = self.register_onboarded_device(
            &req.name,
            &req.platform,
            req.tls_fingerprint.as_deref(),
        )?;
        if let Some(entry) = self.pairing_codes.get_mut(&normalized) {
            entry.used_at = Some(Utc::now());
        }
        Ok(resp)
    }

    pub(super) fn list_active_devices(&self) -> Vec<DeviceInfo> {
        let mut list: Vec<DeviceInfo> = self
            .devices
            .values()
            .filter(|d| d.revoked_at.is_none())
            .map(|d| self.device_info_for(d))
            .collect();
        list.sort_by_key(|d| (d.created_at, d.device_id));
        list
    }

    pub(super) fn create_pairing_code(
        &mut self,
        req: &CreatePairingCodeRequest,
    ) -> Result<CreatePairingCodeResponse, CoreError> {
        let ttl_secs = req.ttl_secs.unwrap_or(DEFAULT_PAIRING_TTL_SECS);
        if !(MIN_PAIRING_TTL_SECS..=MAX_PAIRING_TTL_SECS).contains(&ttl_secs) {
            return Err(server_err(
                400,
                "invalid_pairing_ttl",
                &format!(
                    "ttl_secs must be between {MIN_PAIRING_TTL_SECS} and {MAX_PAIRING_TTL_SECS} seconds"
                ),
            ));
        }
        let raw = Uuid::new_v4().simple().to_string().to_uppercase();
        let code = format!("{}-{}", &raw[..4], &raw[4..8]);
        let expires_at = truncate_utc_micros(Utc::now() + Duration::seconds(ttl_secs as i64));
        self.pairing_codes.insert(
            normalize_pairing_code(&code),
            MemoryPairingCode {
                expires_at,
                used_at: None,
            },
        );
        Ok(CreatePairingCodeResponse {
            code,
            expires_at,
            ttl_secs,
        })
    }

    pub(super) fn rotate_tls_fingerprint(
        &mut self,
        caller_id: Uuid,
        target_id: Uuid,
        req: &RotateTlsFingerprintRequest,
    ) -> Result<DeviceInfo, CoreError> {
        if target_id != caller_id {
            return Err(server_err(
                403,
                "device_mismatch",
                "a device can only rotate its own TLS fingerprint",
            ));
        }
        let trimmed = req.tls_fingerprint.trim();
        if trimmed.is_empty() {
            return Err(server_err(
                400,
                "invalid_tls_fingerprint",
                "tls_fingerprint must not be empty",
            ));
        }
        let dev = self
            .devices
            .get_mut(&caller_id)
            .filter(|d| d.revoked_at.is_none())
            .ok_or_else(|| {
                server_err(401, "invalid_bearer_token", "device not found or revoked")
            })?;
        dev.tls_fingerprint = Some(trimmed.to_string());
        let snapshot = dev.clone();
        Ok(self.device_info_for(&snapshot))
    }

    pub(super) fn revoke_device(
        &mut self,
        caller_id: Uuid,
        target_id: Uuid,
    ) -> Result<RevokeDeviceResponse, CoreError> {
        if target_id == caller_id {
            return Err(server_err(
                400,
                "cannot_revoke_self",
                "a device cannot revoke itself",
            ));
        }
        let Some(dev) = self.devices.get_mut(&target_id) else {
            return Err(server_err(404, "device_not_found", "device not found"));
        };
        if dev.revoked_at.is_some() {
            return Err(conflict_error(
                "device_already_revoked",
                "device is already revoked",
            ));
        }
        let revoked_at = truncate_utc_micros(Utc::now());
        dev.revoked_at = Some(revoked_at);
        dev.p2p_addr = None;

        let before = self.blob_deliveries.len();
        self.blob_deliveries
            .retain(|(_, dev_id), _| *dev_id != target_id);
        let cleaned_blob_deliveries = (before - self.blob_deliveries.len()) as u64;

        let cleaned_r2_objects = self.cleanup_unneeded_staged_blobs();
        Ok(RevokeDeviceResponse {
            device_id: target_id,
            revoked_at,
            cleaned_blob_deliveries,
            cleaned_r2_objects,
        })
    }

    pub(super) fn update_device_endpoint(
        &mut self,
        device_id: Uuid,
        req: &UpdateDeviceEndpointRequest,
    ) -> Result<DeviceInfo, CoreError> {
        if let Some(ref fp) = req.tls_fingerprint {
            let trimmed = fp.trim();
            if trimmed.is_empty() {
                return Err(server_err(
                    400,
                    "invalid_tls_fingerprint",
                    "tls_fingerprint must not be empty",
                ));
            }
            if let Some(dev) = self.devices.get_mut(&device_id) {
                dev.tls_fingerprint = Some(trimmed.to_string());
            }
        }
        if let Some(dev) = self.devices.get_mut(&device_id) {
            if req.clear_p2p_addr {
                dev.p2p_addr = None;
                dev.last_sync_at = Some(truncate_utc_micros(Utc::now()));
            } else if let Some(ref addr) = req.p2p_addr {
                dev.p2p_addr = Some(addr.clone());
                dev.last_sync_at = Some(truncate_utc_micros(Utc::now()));
            }
        }
        let dev = self
            .devices
            .get(&device_id)
            .filter(|d| d.revoked_at.is_none())
            .cloned()
            .ok_or_else(|| server_err(401, "invalid_bearer_token", "device not found"))?;
        Ok(self.device_info_for(&dev))
    }

    fn is_cover_art_referenced(&self, art_hash: &str) -> bool {
        let referenced_by_live_track = self.track_tags.values().any(|tt| {
            tt.field_name == "cover_art_hash"
                && tt.field_value.as_deref() == Some(art_hash)
                && self
                    .tracks
                    .get(&tt.track_id)
                    .is_some_and(|t| t.deleted_at.is_none())
        });
        if referenced_by_live_track {
            return true;
        }
        self.sync_conflicts.values().any(|sc| {
            sc.field_name == "cover_art_hash"
                && sc.resolved_at.is_none()
                && (sc.winning_value.as_deref() == Some(art_hash)
                    || sc.losing_value.as_deref() == Some(art_hash))
        })
    }

    fn has_pending_active_device(&self, kind: BlobKind, blob_id: &str) -> bool {
        if kind == BlobKind::Track {
            let Ok(track_id) = Uuid::parse_str(blob_id) else {
                return false;
            };
            if !self
                .tracks
                .get(&track_id)
                .is_some_and(|t| t.deleted_at.is_none())
            {
                return false;
            }
        }
        let target_key = BlobKey::new(kind, blob_id);
        self.devices.values().any(|dev| {
            dev.revoked_at.is_none()
                && self
                    .blob_deliveries
                    .get(&(target_key.clone(), dev.device_id))
                    .copied()
                    .unwrap_or(BlobDeliveryState::Pending)
                    == BlobDeliveryState::Pending
        })
    }

    fn is_device_holding_blob(&self, kind: BlobKind, blob_id: &str, device_id: Uuid) -> bool {
        self.blob_deliveries
            .get(&(BlobKey::new(kind, blob_id), device_id))
            .is_some_and(|s| *s == BlobDeliveryState::Delivered)
    }

    fn load_live_blob_meta(
        &self,
        kind: BlobKind,
        blob_id: &str,
    ) -> Result<(i64, String), CoreError> {
        match kind {
            BlobKind::Track => {
                let tid = Uuid::parse_str(blob_id).map_err(|_| {
                    server_err(400, "invalid_blob_id", "track blob_id must be a valid UUID")
                })?;
                let track = self
                    .tracks
                    .get(&tid)
                    .ok_or_else(|| server_err(404, "blob_not_found", "track not found"))?;
                if track.deleted_at.is_some() {
                    return Err(conflict_error(
                        "track_tombstoned",
                        "track has been tombstoned",
                    ));
                }
                Ok((track.byte_size, blob_r2_key(BlobKind::Track, blob_id)))
            }
            BlobKind::CoverArt => {
                let art = self
                    .cover_art_blobs
                    .get(blob_id)
                    .ok_or_else(|| server_err(404, "blob_not_found", "cover art not found"))?;
                if !self.is_cover_art_referenced(blob_id) {
                    return Err(conflict_error(
                        "cover_art_unreferenced",
                        "cover art is not referenced by any live Track or unresolved Sync Conflict",
                    ));
                }
                Ok((art.byte_size, blob_r2_key(BlobKind::CoverArt, blob_id)))
            }
        }
    }

    fn cleanup_unneeded_staged_blobs(&mut self) -> usize {
        let keys: Vec<BlobKey> = self.r2_staged_blobs.keys().cloned().collect();
        let mut removed = 0usize;
        for key in keys {
            if !self.has_pending_active_device(key.kind, &key.id) {
                self.r2_staged_blobs.remove(&key);
                removed += 1;
            }
        }
        removed
    }

    pub(super) fn fetch_pending_blobs(&self, device_id: Uuid) -> PendingBlobsResponse {
        let mut pending = Vec::new();
        for ((key, dev_id), state) in &self.blob_deliveries {
            if *dev_id != device_id || *state != BlobDeliveryState::Pending {
                continue;
            }
            let holder_device_ids: Vec<Uuid> = self
                .blob_deliveries
                .iter()
                .filter(|((other_key, other_dev), s)| {
                    other_key == key
                        && *other_dev != device_id
                        && **s == BlobDeliveryState::Delivered
                        && self
                            .devices
                            .get(other_dev)
                            .is_some_and(|d| d.revoked_at.is_none())
                })
                .map(|((_, other_dev), _)| *other_dev)
                .collect();
            let staged_in_r2 = self.r2_staged_blobs.contains_key(key);
            pending.push(PendingBlobSource {
                blob_kind: key.kind,
                blob_id: key.id.clone(),
                holder_device_ids,
                staged_in_r2,
            });
        }

        let mut uploads_needed = Vec::new();
        if self.r2_enabled {
            for ((key, dev_id), state) in &self.blob_deliveries {
                if *dev_id != device_id || *state != BlobDeliveryState::Delivered {
                    continue;
                }
                if self.r2_staged_blobs.contains_key(key) {
                    continue;
                }
                if !self.has_pending_active_device(key.kind, &key.id) {
                    continue;
                }
                if let Ok((byte_size, _)) = self.load_live_blob_meta(key.kind, &key.id) {
                    uploads_needed.push(StagingNeededBlob {
                        blob_kind: key.kind,
                        blob_id: key.id.clone(),
                        byte_size,
                    });
                }
            }
        }

        PendingBlobsResponse {
            pending,
            r2_enabled: self.r2_enabled,
            uploads_needed,
        }
    }

    pub(super) fn presign_blob_upload(
        &self,
        device_id: Uuid,
        req: &PresignBlobRequest,
    ) -> Result<PresignUploadResponse, CoreError> {
        if !self.r2_enabled {
            return Err(server_err(503, "r2_not_configured", "R2 staging disabled"));
        }
        validate_blob_ref(req.blob_kind, &req.blob_id)?;
        let (_, r2_key) = self.load_live_blob_meta(req.blob_kind, &req.blob_id)?;
        if !self.is_device_holding_blob(req.blob_kind, &req.blob_id, device_id) {
            return Err(conflict_error(
                "blob_not_held",
                "calling Device does not hold a delivered copy of this blob",
            ));
        }
        if !self.has_pending_active_device(req.blob_kind, &req.blob_id) {
            return Ok(PresignUploadResponse {
                status: PresignUploadStatus::NotNeeded,
                upload_url: None,
                r2_key: None,
                expires_in_secs: None,
            });
        }
        if let Some(staged) = self
            .r2_staged_blobs
            .get(&BlobKey::new(req.blob_kind, &req.blob_id))
        {
            return Ok(PresignUploadResponse {
                status: PresignUploadStatus::AlreadyStaged,
                upload_url: None,
                r2_key: Some(staged.r2_key.clone()),
                expires_in_secs: None,
            });
        }
        Ok(PresignUploadResponse {
            status: PresignUploadStatus::UploadRequired,
            upload_url: Some(format!("memory://r2/put/{r2_key}")),
            r2_key: Some(r2_key),
            expires_in_secs: Some(PRESIGN_EXPIRES_IN_SECS),
        })
    }

    pub(super) fn complete_blob_stage(
        &mut self,
        device_id: Uuid,
        req: &StageCompleteRequest,
    ) -> Result<StageCompleteResponse, CoreError> {
        if !self.r2_enabled {
            return Err(server_err(503, "r2_not_configured", "R2 staging disabled"));
        }
        validate_blob_ref(req.blob_kind, &req.blob_id)?;
        let (byte_size, canonical_key) = self.load_live_blob_meta(req.blob_kind, &req.blob_id)?;
        if req.r2_key != canonical_key {
            return Err(server_err(
                400,
                "invalid_r2_key",
                "r2_key does not match canonical staging key for blob",
            ));
        }
        if !self.is_device_holding_blob(req.blob_kind, &req.blob_id, device_id) {
            return Err(conflict_error(
                "blob_not_held",
                "calling Device does not hold a delivered copy of this blob",
            ));
        }
        if !self.has_pending_active_device(req.blob_kind, &req.blob_id) {
            if req.blob_kind == BlobKind::Track
                && let Ok(tid) = Uuid::parse_str(&req.blob_id)
                && let Some(track) = self.tracks.get_mut(&tid)
            {
                track.blob_state = "delivered".to_string();
            }
            return Ok(StageCompleteResponse {
                staged: false,
                r2_key: canonical_key,
                byte_size,
                evicted_count: 0,
            });
        }

        self.r2_staged_blobs.insert(
            BlobKey::new(req.blob_kind, &req.blob_id),
            StagedBlobRecord {
                r2_key: canonical_key.clone(),
                byte_size,
            },
        );
        match req.blob_kind {
            BlobKind::Track => {
                if let Ok(tid) = Uuid::parse_str(&req.blob_id)
                    && let Some(track) = self.tracks.get_mut(&tid)
                {
                    track.blob_state = "staged".to_string();
                }
            }
            BlobKind::CoverArt => {
                if let Some(art) = self.cover_art_blobs.get_mut(&req.blob_id) {
                    art.r2_key = Some(canonical_key.clone());
                }
            }
        }
        Ok(StageCompleteResponse {
            staged: true,
            r2_key: canonical_key,
            byte_size,
            evicted_count: 0,
        })
    }

    pub(super) fn presign_blob_download(
        &self,
        device_id: Uuid,
        req: &PresignBlobRequest,
    ) -> Result<PresignDownloadResponse, CoreError> {
        if !self.r2_enabled {
            return Err(server_err(503, "r2_not_configured", "R2 staging disabled"));
        }
        validate_blob_ref(req.blob_kind, &req.blob_id)?;
        let (meta_size, _) = self.load_live_blob_meta(req.blob_kind, &req.blob_id)?;
        let state = self
            .blob_deliveries
            .get(&(BlobKey::new(req.blob_kind, &req.blob_id), device_id));
        if state != Some(&BlobDeliveryState::Pending) {
            return Err(conflict_error(
                "blob_not_pending",
                "blob is not pending delivery for calling Device",
            ));
        }
        let staged = self
            .r2_staged_blobs
            .get(&BlobKey::new(req.blob_kind, &req.blob_id))
            .ok_or_else(|| {
                server_err(404, "blob_not_staged", "blob is not currently staged in R2")
            })?;
        Ok(PresignDownloadResponse {
            download_url: format!("memory://r2/get/{}", staged.r2_key),
            r2_key: staged.r2_key.clone(),
            byte_size: staged.byte_size.max(meta_size),
            expires_in_secs: PRESIGN_EXPIRES_IN_SECS,
        })
    }

    pub(super) fn ack_blobs(
        &mut self,
        device_id: Uuid,
        req: &BlobsAckRequest,
    ) -> Result<BlobsAckResponse, CoreError> {
        for item in &req.acks {
            validate_blob_ref(item.blob_kind, &item.blob_id)?;
            if item.state == BlobDeliveryState::Pending {
                return Err(server_err(
                    400,
                    "invalid_ack_state",
                    "POST /blobs/ack only accepts 'delivered' or 'not_needed'",
                ));
            }
        }

        let mut updated = 0usize;
        for item in &req.acks {
            self.blob_deliveries.insert(
                (BlobKey::new(item.blob_kind, &item.blob_id), device_id),
                item.state,
            );
            updated += 1;

            if !self.has_pending_active_device(item.blob_kind, &item.blob_id) {
                match item.blob_kind {
                    BlobKind::Track => {
                        if let Ok(tid) = Uuid::parse_str(&item.blob_id)
                            && let Some(track) = self.tracks.get_mut(&tid)
                        {
                            track.blob_state = "delivered".to_string();
                        }
                    }
                    BlobKind::CoverArt => {
                        if let Some(art) = self.cover_art_blobs.get_mut(&item.blob_id) {
                            art.r2_key = None;
                        }
                    }
                }
                self.r2_staged_blobs
                    .remove(&BlobKey::new(item.blob_kind, &item.blob_id));
            }
        }
        Ok(BlobsAckResponse { updated })
    }
}
