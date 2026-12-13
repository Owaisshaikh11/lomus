use crate::error::CoreError;
use crate::protocol::{
    ApiErrorBody, BlobsAckRequest, BlobsAckResponse, CatalogDeltasResponse,
    CatalogMutationsRequest, CatalogMutationsResponse, CatalogSnapshotResponse,
    CollisionErrorDetails, ConsolidateDuplicatesRequest, ConsolidateDuplicatesResponse,
    CreatePairingCodeRequest, CreatePairingCodeResponse, DeleteDuplicateIgnoreResponse, DeviceInfo,
    DevicesListResponse, DuplicateIgnoreRequest, DuplicateIgnoreResponse, PendingBlobsResponse,
    PresignBlobRequest, PresignDownloadResponse, PresignUploadResponse, ResolveConflictRequest,
    ResolveConflictResponse, RestoreTrashedTrackResponse, RevokeDeviceResponse,
    RotateTlsFingerprintRequest, StageCompleteRequest, StageCompleteResponse,
    UpdateDeviceEndpointRequest,
};
use reqwest::StatusCode;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use uuid::Uuid;

/// Heap-allocated `Send` future used by dyn-compatible async port traits in `lomus-core`.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Outcome of `GET /catalog/deltas?since_seq=<n>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogDeltasFetch {
    Deltas(CatalogDeltasResponse),
    HistoryPruned,
}

/// Outcome of `POST /catalog/mutations`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushMutationsOutcome {
    Applied(CatalogMutationsResponse),
    CaseCollision {
        message: String,
        collision: Option<CollisionErrorDetails>,
    },
}

/// Dyn-compatible port covering all 18 authenticated `lomus-server` JSON coordination endpoints.
pub trait CatalogRemote: Send + Sync {
    fn pull_catalog_deltas(
        &self,
        since_seq: i64,
    ) -> BoxFuture<'_, Result<CatalogDeltasFetch, CoreError>>;

    fn fetch_catalog_snapshot(&self) -> BoxFuture<'_, Result<CatalogSnapshotResponse, CoreError>>;

    fn push_catalog_mutations<'a>(
        &'a self,
        req: &'a CatalogMutationsRequest,
    ) -> BoxFuture<'a, Result<PushMutationsOutcome, CoreError>>;

    fn resolve_conflict<'a>(
        &'a self,
        conflict_id: Uuid,
        req: &'a ResolveConflictRequest,
    ) -> BoxFuture<'a, Result<ResolveConflictResponse, CoreError>>;

    fn ignore_duplicate_pair<'a>(
        &'a self,
        req: &'a DuplicateIgnoreRequest,
    ) -> BoxFuture<'a, Result<DuplicateIgnoreResponse, CoreError>>;

    fn remove_duplicate_ignore<'a>(
        &'a self,
        req: &'a DuplicateIgnoreRequest,
    ) -> BoxFuture<'a, Result<DeleteDuplicateIgnoreResponse, CoreError>>;

    fn consolidate_duplicates<'a>(
        &'a self,
        req: &'a ConsolidateDuplicatesRequest,
    ) -> BoxFuture<'a, Result<ConsolidateDuplicatesResponse, CoreError>>;

    fn restore_trashed_track(
        &self,
        track_id: Uuid,
    ) -> BoxFuture<'_, Result<RestoreTrashedTrackResponse, CoreError>>;

    fn create_pairing_code<'a>(
        &'a self,
        req: &'a CreatePairingCodeRequest,
    ) -> BoxFuture<'a, Result<CreatePairingCodeResponse, CoreError>>;

    fn list_devices(&self) -> BoxFuture<'_, Result<DevicesListResponse, CoreError>>;

    fn rotate_tls_fingerprint<'a>(
        &'a self,
        device_id: Uuid,
        req: &'a RotateTlsFingerprintRequest,
    ) -> BoxFuture<'a, Result<DeviceInfo, CoreError>>;

    fn revoke_device(
        &self,
        target_device_id: Uuid,
    ) -> BoxFuture<'_, Result<RevokeDeviceResponse, CoreError>>;

    fn update_device_endpoint<'a>(
        &'a self,
        req: &'a UpdateDeviceEndpointRequest,
    ) -> BoxFuture<'a, Result<DeviceInfo, CoreError>>;

    fn fetch_pending_blobs(&self) -> BoxFuture<'_, Result<PendingBlobsResponse, CoreError>>;

    fn presign_blob_upload<'a>(
        &'a self,
        req: &'a PresignBlobRequest,
    ) -> BoxFuture<'a, Result<PresignUploadResponse, CoreError>>;

    fn complete_blob_stage<'a>(
        &'a self,
        req: &'a StageCompleteRequest,
    ) -> BoxFuture<'a, Result<StageCompleteResponse, CoreError>>;

    fn presign_blob_download<'a>(
        &'a self,
        req: &'a PresignBlobRequest,
    ) -> BoxFuture<'a, Result<PresignDownloadResponse, CoreError>>;

    fn ack_blobs<'a>(
        &'a self,
        req: &'a BlobsAckRequest,
    ) -> BoxFuture<'a, Result<BlobsAckResponse, CoreError>>;
}

/// Production HTTP adapter implementing [`CatalogRemote`] against `lomus-server`.
#[derive(Clone)]
pub struct HttpCatalogRemote {
    http: reqwest::Client,
    server_url: String,
    bearer_token: String,
}

impl fmt::Debug for HttpCatalogRemote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpCatalogRemote")
            .field("server_url", &self.server_url)
            .field("bearer_token", &"<redacted>")
            .finish_non_exhaustive()
    }
}

impl HttpCatalogRemote {
    /// Creates an [`HttpCatalogRemote`] with a fresh pooled `reqwest::Client`.
    pub fn new(server_url: impl Into<String>, bearer_token: impl Into<String>) -> Self {
        Self::with_client(reqwest::Client::new(), server_url, bearer_token)
    }

    /// Creates an [`HttpCatalogRemote`] using a caller-supplied `reqwest::Client`.
    pub fn with_client(
        http: reqwest::Client,
        server_url: impl Into<String>,
        bearer_token: impl Into<String>,
    ) -> Self {
        let server_url = server_url.into().trim_end_matches('/').to_string();
        Self {
            http,
            server_url,
            bearer_token: bearer_token.into(),
        }
    }

    /// Returns the pooled HTTP client for raw R2 presigned `PUT`/`GET` byte transfers
    /// without sending `lomus-server` bearer authentication to S3.
    pub(crate) fn http_client(&self) -> &reqwest::Client {
        &self.http
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.server_url, path)
    }

    async fn send_json<Resp: DeserializeOwned>(
        &self,
        req: reqwest::RequestBuilder,
    ) -> Result<Resp, CoreError> {
        let resp = req.bearer_auth(&self.bearer_token).send().await?;
        decode_json_response(resp).await
    }

    async fn get_json<Resp: DeserializeOwned>(&self, path: &str) -> Result<Resp, CoreError> {
        self.send_json(self.http.get(self.url(path))).await
    }

    async fn post_json<Req: Serialize + ?Sized, Resp: DeserializeOwned>(
        &self,
        path: &str,
        body: &Req,
    ) -> Result<Resp, CoreError> {
        self.send_json(self.http.post(self.url(path)).json(body))
            .await
    }

    async fn post_empty_json<Resp: DeserializeOwned>(&self, path: &str) -> Result<Resp, CoreError> {
        self.send_json(self.http.post(self.url(path))).await
    }

    async fn delete_json<Resp: DeserializeOwned>(&self, path: &str) -> Result<Resp, CoreError> {
        self.send_json(self.http.delete(self.url(path))).await
    }
}

impl CatalogRemote for HttpCatalogRemote {
    fn pull_catalog_deltas(
        &self,
        since_seq: i64,
    ) -> BoxFuture<'_, Result<CatalogDeltasFetch, CoreError>> {
        Box::pin(async move {
            let resp = self
                .http
                .get(self.url("/catalog/deltas"))
                .query(&[("since_seq", since_seq)])
                .bearer_auth(&self.bearer_token)
                .send()
                .await?;

            if resp.status() == StatusCode::GONE {
                return Ok(CatalogDeltasFetch::HistoryPruned);
            }

            let body: CatalogDeltasResponse = decode_json_response(resp).await?;
            Ok(CatalogDeltasFetch::Deltas(body))
        })
    }

    fn fetch_catalog_snapshot(&self) -> BoxFuture<'_, Result<CatalogSnapshotResponse, CoreError>> {
        Box::pin(async move { self.get_json("/catalog/snapshot").await })
    }

    fn push_catalog_mutations<'a>(
        &'a self,
        req: &'a CatalogMutationsRequest,
    ) -> BoxFuture<'a, Result<PushMutationsOutcome, CoreError>> {
        Box::pin(async move {
            let resp = self
                .http
                .post(self.url("/catalog/mutations"))
                .bearer_auth(&self.bearer_token)
                .json(req)
                .send()
                .await?;

            let status = resp.status();
            if status.is_success() {
                return decode_json_response(resp)
                    .await
                    .map(PushMutationsOutcome::Applied);
            }

            let body = resp.text().await.unwrap_or_default();
            if status == StatusCode::CONFLICT
                && let Ok(parsed) = serde_json::from_str::<ApiErrorBody>(&body)
                && parsed.code == "case_collision"
            {
                return Ok(PushMutationsOutcome::CaseCollision {
                    message: parsed.message,
                    collision: parsed.collision,
                });
            }

            Err(parse_http_error(status, body))
        })
    }

    fn resolve_conflict<'a>(
        &'a self,
        conflict_id: Uuid,
        req: &'a ResolveConflictRequest,
    ) -> BoxFuture<'a, Result<ResolveConflictResponse, CoreError>> {
        Box::pin(async move {
            self.post_json(&format!("/conflicts/{conflict_id}/resolve"), req)
                .await
        })
    }

    fn ignore_duplicate_pair<'a>(
        &'a self,
        req: &'a DuplicateIgnoreRequest,
    ) -> BoxFuture<'a, Result<DuplicateIgnoreResponse, CoreError>> {
        Box::pin(async move { self.post_json("/hygiene/duplicate-ignores", req).await })
    }

    fn remove_duplicate_ignore<'a>(
        &'a self,
        req: &'a DuplicateIgnoreRequest,
    ) -> BoxFuture<'a, Result<DeleteDuplicateIgnoreResponse, CoreError>> {
        Box::pin(async move {
            self.send_json(
                self.http
                    .delete(self.url("/hygiene/duplicate-ignores"))
                    .query(&[
                        ("track_a_id", req.track_a_id),
                        ("track_b_id", req.track_b_id),
                    ]),
            )
            .await
        })
    }

    fn consolidate_duplicates<'a>(
        &'a self,
        req: &'a ConsolidateDuplicatesRequest,
    ) -> BoxFuture<'a, Result<ConsolidateDuplicatesResponse, CoreError>> {
        Box::pin(async move { self.post_json("/hygiene/consolidate", req).await })
    }

    fn restore_trashed_track(
        &self,
        track_id: Uuid,
    ) -> BoxFuture<'_, Result<RestoreTrashedTrackResponse, CoreError>> {
        Box::pin(async move {
            self.post_empty_json(&format!("/hygiene/trash/{track_id}/restore"))
                .await
        })
    }

    fn create_pairing_code<'a>(
        &'a self,
        req: &'a CreatePairingCodeRequest,
    ) -> BoxFuture<'a, Result<CreatePairingCodeResponse, CoreError>> {
        Box::pin(async move { self.post_json("/devices/pairing-codes", req).await })
    }

    fn list_devices(&self) -> BoxFuture<'_, Result<DevicesListResponse, CoreError>> {
        Box::pin(async move { self.get_json("/devices").await })
    }

    fn rotate_tls_fingerprint<'a>(
        &'a self,
        device_id: Uuid,
        req: &'a RotateTlsFingerprintRequest,
    ) -> BoxFuture<'a, Result<DeviceInfo, CoreError>> {
        Box::pin(async move {
            self.post_json(&format!("/devices/{device_id}/tls-fingerprint"), req)
                .await
        })
    }

    fn revoke_device(
        &self,
        target_device_id: Uuid,
    ) -> BoxFuture<'_, Result<RevokeDeviceResponse, CoreError>> {
        Box::pin(async move {
            self.delete_json(&format!("/devices/{target_device_id}"))
                .await
        })
    }

    fn update_device_endpoint<'a>(
        &'a self,
        req: &'a UpdateDeviceEndpointRequest,
    ) -> BoxFuture<'a, Result<DeviceInfo, CoreError>> {
        Box::pin(async move { self.post_json("/devices/endpoint", req).await })
    }

    fn fetch_pending_blobs(&self) -> BoxFuture<'_, Result<PendingBlobsResponse, CoreError>> {
        Box::pin(async move { self.get_json("/blobs/pending").await })
    }

    fn presign_blob_upload<'a>(
        &'a self,
        req: &'a PresignBlobRequest,
    ) -> BoxFuture<'a, Result<PresignUploadResponse, CoreError>> {
        Box::pin(async move { self.post_json("/blobs/presign-upload", req).await })
    }

    fn complete_blob_stage<'a>(
        &'a self,
        req: &'a StageCompleteRequest,
    ) -> BoxFuture<'a, Result<StageCompleteResponse, CoreError>> {
        Box::pin(async move { self.post_json("/blobs/stage-complete", req).await })
    }

    fn presign_blob_download<'a>(
        &'a self,
        req: &'a PresignBlobRequest,
    ) -> BoxFuture<'a, Result<PresignDownloadResponse, CoreError>> {
        Box::pin(async move { self.post_json("/blobs/presign-download", req).await })
    }

    fn ack_blobs<'a>(
        &'a self,
        req: &'a BlobsAckRequest,
    ) -> BoxFuture<'a, Result<BlobsAckResponse, CoreError>> {
        Box::pin(async move { self.post_json("/blobs/ack", req).await })
    }
}

/// Decodes a `lomus-server` JSON response, mapping non-2xx responses via [`parse_http_error`].
pub(crate) async fn decode_json_response<T: DeserializeOwned>(
    resp: reqwest::Response,
) -> Result<T, CoreError> {
    let status = resp.status();
    if !status.is_success() {
        return Err(parse_http_error(
            status,
            resp.text().await.unwrap_or_default(),
        ));
    }
    resp.json().await.map_err(CoreError::from)
}

/// Formats a structured server `409 Conflict` (`code`, `message`) into [`CoreError::Conflict`].
pub(crate) fn conflict_error(code: &str, message: &str) -> CoreError {
    CoreError::Conflict(format!("{code}: {message}"))
}

/// Maps a non-2xx HTTP status + body from `lomus-server` to a typed [`CoreError`].
pub(crate) fn parse_http_error(status: StatusCode, body: String) -> CoreError {
    if status == StatusCode::CONFLICT {
        if let Ok(parsed) = serde_json::from_str::<ApiErrorBody>(&body) {
            return conflict_error(&parsed.code, &parsed.message);
        }
        return CoreError::Conflict(body);
    }
    CoreError::ServerError {
        status: status.as_u16(),
        body,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        BlobDeliveryState, BlobKind, CatalogEntityType, ConflictKind, ConflictResolution,
        DuplicateIgnore, MutationOp, SyncConflict, Track,
    };
    use crate::protocol::{AppliedMutation, BlobAckItem, CatalogDeltaEntry, PresignUploadStatus};
    use chrono::Utc;
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_mock_http_server(
        status_line: &'static str,
        body: String,
    ) -> (String, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 8192];
            let n = stream.read(&mut buf).await.unwrap();
            let req_text = String::from_utf8_lossy(&buf[..n]).to_string();
            let response = format!(
                "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).await.unwrap();
            let _ = stream.shutdown().await;
            req_text
        });
        (format!("http://{addr}"), handle)
    }

    #[test]
    fn http_catalog_remote_strips_trailing_slashes_and_redacts_debug() {
        let secret = "super-secret-bearer-token-12345";
        let remote = HttpCatalogRemote::new("https://lomus.example.com///", secret);

        assert_eq!(remote.server_url, "https://lomus.example.com");
        assert_eq!(
            remote.url("/catalog/deltas"),
            "https://lomus.example.com/catalog/deltas"
        );

        let dbg = format!("{remote:?}");
        assert!(dbg.contains("HttpCatalogRemote"));
        assert!(dbg.contains("https://lomus.example.com"));
        assert!(!dbg.contains(secret));
        assert!(dbg.contains("<redacted>"));
    }

    #[test]
    fn with_client_normalizes_url_and_exposes_pooled_http_client() {
        let client = reqwest::Client::builder()
            .user_agent("lomus-test/1.0")
            .build()
            .unwrap();
        let remote = HttpCatalogRemote::with_client(client, "http://127.0.0.1:8080/", "tok");
        assert_eq!(remote.server_url, "http://127.0.0.1:8080");
        let _ = remote.http_client();
    }

    #[tokio::test]
    async fn pull_catalog_deltas_handles_200_410_and_500() {
        let now = Utc::now();
        let device_id = Uuid::new_v4();
        let ok_body = serde_json::to_string(&CatalogDeltasResponse {
            current_seq: 7,
            deltas: vec![CatalogDeltaEntry {
                seq: 7,
                entity_type: CatalogEntityType::Track,
                entity_id: Uuid::new_v4().to_string(),
                op: MutationOp::Upsert,
                payload: serde_json::json!({}),
                origin_device_id: device_id,
                created_at: now,
            }],
        })
        .unwrap();
        let (ok_url, ok_handle) = spawn_mock_http_server("200 OK", ok_body).await;
        let ok_remote: Arc<dyn CatalogRemote> = Arc::new(HttpCatalogRemote::new(ok_url, "tok"));
        let fetched = ok_remote.pull_catalog_deltas(6).await.unwrap();
        assert!(matches!(fetched, CatalogDeltasFetch::Deltas(r) if r.current_seq == 7));
        let ok_req = ok_handle.await.unwrap();
        assert!(ok_req.starts_with("GET /catalog/deltas?since_seq=6 "));

        let (url, handle) = spawn_mock_http_server(
            "410 Gone",
            r#"{"code":"history_pruned","message":"changelog pruned"}"#.to_string(),
        )
        .await;
        let remote: Arc<dyn CatalogRemote> =
            Arc::new(HttpCatalogRemote::new(format!("{url}/"), "tok"));

        let outcome = remote.pull_catalog_deltas(42).await.unwrap();
        assert_eq!(outcome, CatalogDeltasFetch::HistoryPruned);

        let raw_req = handle.await.unwrap();
        assert!(raw_req.starts_with("GET /catalog/deltas?since_seq=42 "));
        assert!(
            raw_req.contains("authorization: Bearer tok")
                || raw_req.contains("Authorization: Bearer tok")
        );

        let (err_url, _err_handle) =
            spawn_mock_http_server("500 Internal Server Error", "boom".to_string()).await;
        let err_remote = HttpCatalogRemote::new(err_url, "tok");
        let err = err_remote.pull_catalog_deltas(0).await.unwrap_err();
        assert!(matches!(
            err,
            CoreError::ServerError {
                status: 500,
                ref body
            } if body == "boom"
        ));
    }

    #[tokio::test]
    async fn push_catalog_mutations_maps_200_409_case_collision_and_other_409_to_conflict() {
        let track_id = Uuid::new_v4();
        let req = CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: Vec::new(),
        };

        let applied_body = serde_json::to_string(&CatalogMutationsResponse {
            batch_seq: 11,
            applied: vec![AppliedMutation {
                entity_type: CatalogEntityType::Track,
                entity_id: track_id.to_string(),
                seq: 11,
                new_version: 1,
            }],
        })
        .unwrap();
        let (ok_url, _ok_handle) = spawn_mock_http_server("200 OK", applied_body).await;
        let ok_remote = HttpCatalogRemote::new(ok_url, "tok");
        let applied = ok_remote.push_catalog_mutations(&req).await.unwrap();
        assert!(matches!(
            applied,
            PushMutationsOutcome::Applied(ref r) if r.batch_seq == 11 && r.applied.len() == 1
        ));

        let collision_body = serde_json::to_string(&ApiErrorBody {
            code: "case_collision".to_string(),
            message: "filename collides case-insensitively".to_string(),
            collision: Some(CollisionErrorDetails {
                entity_type: CatalogEntityType::Track,
                entity_id: track_id.to_string(),
                colliding_name: "Track.flac".to_string(),
            }),
        })
        .unwrap();
        let (url, _handle) = spawn_mock_http_server("409 Conflict", collision_body).await;
        let remote = HttpCatalogRemote::new(url, "tok");

        let outcome = remote.push_catalog_mutations(&req).await.unwrap();
        assert_eq!(
            outcome,
            PushMutationsOutcome::CaseCollision {
                message: "filename collides case-insensitively".to_string(),
                collision: Some(CollisionErrorDetails {
                    entity_type: CatalogEntityType::Track,
                    entity_id: track_id.to_string(),
                    colliding_name: "Track.flac".to_string(),
                }),
            }
        );

        let conflict_body = serde_json::to_string(&ApiErrorBody {
            code: "version_conflict".to_string(),
            message: "stale base_version".to_string(),
            collision: None,
        })
        .unwrap();
        let (url2, _handle2) = spawn_mock_http_server("409 Conflict", conflict_body).await;
        let remote2 = HttpCatalogRemote::new(url2, "tok");
        let err = remote2.push_catalog_mutations(&req).await.unwrap_err();
        match err {
            CoreError::Conflict(msg) => {
                assert_eq!(msg, "version_conflict: stale base_version");
            }
            other => panic!("expected CoreError::Conflict, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn resolve_conflict_and_update_endpoint_map_409_to_conflict() {
        let body = serde_json::to_string(&ApiErrorBody {
            code: "already_resolved".to_string(),
            message: "conflict already resolved".to_string(),
            collision: None,
        })
        .unwrap();
        let (url, _h1) = spawn_mock_http_server("409 Conflict", body.clone()).await;
        let remote = HttpCatalogRemote::new(url, "tok");
        let err = remote
            .resolve_conflict(
                Uuid::new_v4(),
                &ResolveConflictRequest {
                    action: ConflictResolution::AcceptWinner,
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, CoreError::Conflict(ref m) if m.contains("already_resolved")));

        let (url2, _h2) = spawn_mock_http_server("409 Conflict", body).await;
        let remote2 = HttpCatalogRemote::new(url2, "tok");
        let err2 = remote2
            .update_device_endpoint(&UpdateDeviceEndpointRequest {
                tls_fingerprint: None,
                p2p_addr: None,
                clear_p2p_addr: true,
            })
            .await
            .unwrap_err();
        assert!(matches!(err2, CoreError::Conflict(ref m) if m.contains("already_resolved")));
    }

    #[tokio::test]
    async fn decode_json_response_is_shared_for_unauthenticated_and_authenticated_calls() {
        let (url, _handle) = spawn_mock_http_server(
            "409 Conflict",
            r#"{"code":"device_exists","message":"duplicate name"}"#.to_string(),
        )
        .await;
        let resp = reqwest::Client::new()
            .post(format!("{url}/devices/init"))
            .send()
            .await
            .unwrap();
        let err = decode_json_response::<DevicesListResponse>(resp)
            .await
            .unwrap_err();
        assert!(matches!(err, CoreError::Conflict(m) if m == "device_exists: duplicate name"));
    }

    #[tokio::test]
    async fn remaining_catalog_remote_endpoints_hit_expected_paths_and_methods() {
        let now = Utc::now();
        let track_id = Uuid::new_v4();
        let device_id = Uuid::new_v4();
        let conflict_id = Uuid::new_v4();
        let sample_track = Track {
            track_id,
            codec: "flac".to_string(),
            stream_hash: "abc".to_string(),
            byte_size: 1024,
            duration_ms: Some(120_000),
            sample_rate_hz: Some(44_100),
            channels: Some(2),
            bit_depth: Some(16),
            canonical_filename: "track.flac".to_string(),
            filename_edited_at: now,
            filename_edited_by: device_id,
            blob_state: "delivered".to_string(),
            date_added: now,
            version: 1,
            deleted_at: None,
            deleted_by: None,
        };
        let sample_device = DeviceInfo {
            device_id,
            name: "pc".to_string(),
            platform: "linux".to_string(),
            tls_fingerprint: Some("fp".to_string()),
            p2p_addr: None,
            last_pulled_seq: 0,
            last_sync_at: None,
            pending_blob_deliveries: 0,
            last_seen_ip: None,
            created_at: Some(now),
        };

        // 1. fetch_catalog_snapshot
        let snap_body = serde_json::to_string(&CatalogSnapshotResponse {
            current_seq: 3,
            playlists: Vec::new(),
            tracks: Vec::new(),
            playlist_memberships: Vec::new(),
            track_tags: Vec::new(),
            cover_art_blobs: Vec::new(),
            sync_conflicts: Vec::new(),
            duplicate_ignores: Vec::new(),
            tombstoned_tracks: Vec::new(),
        })
        .unwrap();
        let (url, h) = spawn_mock_http_server("200 OK", snap_body).await;
        assert_eq!(
            HttpCatalogRemote::new(url, "t")
                .fetch_catalog_snapshot()
                .await
                .unwrap()
                .current_seq,
            3
        );
        assert!(h.await.unwrap().starts_with("GET /catalog/snapshot "));

        // 2. resolve_conflict 200
        let conflict_resp = serde_json::to_string(&ResolveConflictResponse {
            conflict: SyncConflict {
                conflict_id,
                conflict_kind: ConflictKind::LwwCollision,
                entity_type: CatalogEntityType::TrackTag,
                entity_id: format!("{track_id}:title"),
                track_id: Some(track_id),
                playlist_id: None,
                field_name: "title".to_string(),
                winning_value: Some("A".to_string()),
                winning_edited_at: Some(now),
                winning_device_id: Some(device_id),
                losing_value: Some("B".to_string()),
                losing_edited_at: Some(now),
                losing_device_id: Some(device_id),
                created_at: now,
                resolved_at: Some(now),
                resolution: Some(ConflictResolution::AcceptWinner),
                resolved_by: Some(device_id),
            },
            applied_mutation: None,
            pruned_count: 0,
        })
        .unwrap();
        let (url, h) = spawn_mock_http_server("200 OK", conflict_resp).await;
        HttpCatalogRemote::new(url, "t")
            .resolve_conflict(
                conflict_id,
                &ResolveConflictRequest {
                    action: ConflictResolution::AcceptWinner,
                },
            )
            .await
            .unwrap();
        assert!(
            h.await
                .unwrap()
                .starts_with(&format!("POST /conflicts/{conflict_id}/resolve "))
        );

        // 3. Hygiene: ignore, remove_ignore, consolidate, restore
        let (a, b) = DuplicateIgnore::canonical_pair(Uuid::new_v4(), Uuid::new_v4()).unwrap();
        let ign_body = serde_json::to_string(&DuplicateIgnoreResponse {
            ignore: DuplicateIgnore {
                track_a_id: a,
                track_b_id: b,
                created_at: now,
            },
            seq: 1,
        })
        .unwrap();
        let (url, h) = spawn_mock_http_server("200 OK", ign_body).await;
        HttpCatalogRemote::new(url, "t")
            .ignore_duplicate_pair(&DuplicateIgnoreRequest {
                track_a_id: a,
                track_b_id: b,
            })
            .await
            .unwrap();
        assert!(
            h.await
                .unwrap()
                .starts_with("POST /hygiene/duplicate-ignores ")
        );

        let del_ign_body = serde_json::to_string(&DeleteDuplicateIgnoreResponse {
            track_a_id: a,
            track_b_id: b,
            removed: true,
            seq: Some(2),
        })
        .unwrap();
        let (url, h) = spawn_mock_http_server("200 OK", del_ign_body).await;
        HttpCatalogRemote::new(url, "t")
            .remove_duplicate_ignore(&DuplicateIgnoreRequest {
                track_a_id: a,
                track_b_id: b,
            })
            .await
            .unwrap();
        let del_req = h.await.unwrap();
        assert!(del_req.starts_with(&format!(
            "DELETE /hygiene/duplicate-ignores?track_a_id={a}&track_b_id={b} "
        )));

        let cons_body = serde_json::to_string(&ConsolidateDuplicatesResponse {
            kept_track: sample_track.clone(),
            merged_playlist_ids: Vec::new(),
            backfilled_fields: Vec::new(),
            tombstoned_track_ids: vec![b],
            seq: 3,
        })
        .unwrap();
        let (url, h) = spawn_mock_http_server("200 OK", cons_body).await;
        HttpCatalogRemote::new(url, "t")
            .consolidate_duplicates(&ConsolidateDuplicatesRequest {
                kept_track_id: track_id,
                dropped_track_ids: vec![b],
            })
            .await
            .unwrap();
        assert!(h.await.unwrap().starts_with("POST /hygiene/consolidate "));

        let rest_body = serde_json::to_string(&RestoreTrashedTrackResponse {
            track: sample_track,
            restored_playlist_ids: Vec::new(),
            seq: 4,
        })
        .unwrap();
        let (url, h) = spawn_mock_http_server("200 OK", rest_body).await;
        HttpCatalogRemote::new(url, "t")
            .restore_trashed_track(track_id)
            .await
            .unwrap();
        assert!(
            h.await
                .unwrap()
                .starts_with(&format!("POST /hygiene/trash/{track_id}/restore "))
        );

        // 4. Devices: pairing code, list, rotate, revoke, endpoint
        let pair_code_body = serde_json::to_string(&CreatePairingCodeResponse {
            code: "123456".to_string(),
            expires_at: now,
            ttl_secs: 300,
        })
        .unwrap();
        let (url, h) = spawn_mock_http_server("200 OK", pair_code_body).await;
        HttpCatalogRemote::new(url, "t")
            .create_pairing_code(&CreatePairingCodeRequest {
                ttl_secs: Some(300),
            })
            .await
            .unwrap();
        assert!(h.await.unwrap().starts_with("POST /devices/pairing-codes "));

        let list_body = serde_json::to_string(&DevicesListResponse {
            devices: vec![sample_device.clone()],
        })
        .unwrap();
        let (url, h) = spawn_mock_http_server("200 OK", list_body).await;
        assert_eq!(
            HttpCatalogRemote::new(url, "t")
                .list_devices()
                .await
                .unwrap()
                .devices
                .len(),
            1
        );
        assert!(h.await.unwrap().starts_with("GET /devices "));

        let dev_body = serde_json::to_string(&sample_device).unwrap();
        let (url, h) = spawn_mock_http_server("200 OK", dev_body.clone()).await;
        HttpCatalogRemote::new(url, "t")
            .rotate_tls_fingerprint(
                device_id,
                &RotateTlsFingerprintRequest {
                    tls_fingerprint: "newfp".to_string(),
                },
            )
            .await
            .unwrap();
        assert!(
            h.await
                .unwrap()
                .starts_with(&format!("POST /devices/{device_id}/tls-fingerprint "))
        );

        let rev_body = serde_json::to_string(&RevokeDeviceResponse {
            device_id,
            revoked_at: now,
            cleaned_blob_deliveries: 0,
            cleaned_r2_objects: 0,
        })
        .unwrap();
        let (url, h) = spawn_mock_http_server("200 OK", rev_body).await;
        HttpCatalogRemote::new(url, "t")
            .revoke_device(device_id)
            .await
            .unwrap();
        assert!(
            h.await
                .unwrap()
                .starts_with(&format!("DELETE /devices/{device_id} "))
        );

        let (url, h) = spawn_mock_http_server("200 OK", dev_body).await;
        HttpCatalogRemote::new(url, "t")
            .update_device_endpoint(&UpdateDeviceEndpointRequest {
                tls_fingerprint: None,
                p2p_addr: None,
                clear_p2p_addr: true,
            })
            .await
            .unwrap();
        assert!(h.await.unwrap().starts_with("POST /devices/endpoint "));

        // 5. Blobs: pending, presign-upload, stage-complete, presign-download, ack
        let pend_body = serde_json::to_string(&PendingBlobsResponse {
            pending: Vec::new(),
            r2_enabled: true,
            uploads_needed: Vec::new(),
        })
        .unwrap();
        let (url, h) = spawn_mock_http_server("200 OK", pend_body).await;
        assert!(
            HttpCatalogRemote::new(url, "t")
                .fetch_pending_blobs()
                .await
                .unwrap()
                .r2_enabled
        );
        assert!(h.await.unwrap().starts_with("GET /blobs/pending "));

        let pre_up_body = serde_json::to_string(&PresignUploadResponse {
            status: PresignUploadStatus::NotNeeded,
            upload_url: None,
            r2_key: None,
            expires_in_secs: None,
        })
        .unwrap();
        let (url, h) = spawn_mock_http_server("200 OK", pre_up_body).await;
        HttpCatalogRemote::new(url, "t")
            .presign_blob_upload(&PresignBlobRequest {
                blob_kind: BlobKind::Track,
                blob_id: track_id.to_string(),
            })
            .await
            .unwrap();
        assert!(h.await.unwrap().starts_with("POST /blobs/presign-upload "));

        let stg_body = serde_json::to_string(&StageCompleteResponse {
            staged: true,
            r2_key: "k".to_string(),
            byte_size: 10,
            evicted_count: 0,
        })
        .unwrap();
        let (url, h) = spawn_mock_http_server("200 OK", stg_body).await;
        HttpCatalogRemote::new(url, "t")
            .complete_blob_stage(&StageCompleteRequest {
                blob_kind: BlobKind::Track,
                blob_id: track_id.to_string(),
                r2_key: "k".to_string(),
            })
            .await
            .unwrap();
        assert!(h.await.unwrap().starts_with("POST /blobs/stage-complete "));

        let pre_dl_body = serde_json::to_string(&PresignDownloadResponse {
            download_url: "https://r2.example/obj".to_string(),
            r2_key: "k".to_string(),
            byte_size: 10,
            expires_in_secs: 60,
        })
        .unwrap();
        let (url, h) = spawn_mock_http_server("200 OK", pre_dl_body).await;
        HttpCatalogRemote::new(url, "t")
            .presign_blob_download(&PresignBlobRequest {
                blob_kind: BlobKind::Track,
                blob_id: track_id.to_string(),
            })
            .await
            .unwrap();
        assert!(
            h.await
                .unwrap()
                .starts_with("POST /blobs/presign-download ")
        );

        let ack_body = serde_json::to_string(&BlobsAckResponse { updated: 1 }).unwrap();
        let (url, h) = spawn_mock_http_server("200 OK", ack_body).await;
        assert_eq!(
            HttpCatalogRemote::new(url, "t")
                .ack_blobs(&BlobsAckRequest {
                    acks: vec![BlobAckItem {
                        blob_kind: BlobKind::Track,
                        blob_id: track_id.to_string(),
                        state: BlobDeliveryState::Delivered,
                    }],
                })
                .await
                .unwrap()
                .updated,
            1
        );
        assert!(h.await.unwrap().starts_with("POST /blobs/ack "));
    }

    #[test]
    fn parse_http_error_maps_409_and_non_409_consistently() {
        let err_json = parse_http_error(
            StatusCode::CONFLICT,
            r#"{"code":"dup","message":"already exists"}"#.to_string(),
        );
        assert!(matches!(err_json, CoreError::Conflict(m) if m == "dup: already exists"));

        let err_plain = parse_http_error(StatusCode::CONFLICT, "plain conflict".to_string());
        assert!(matches!(err_plain, CoreError::Conflict(m) if m == "plain conflict"));

        let err_429 = parse_http_error(StatusCode::TOO_MANY_REQUESTS, "slow down".to_string());
        assert!(
            matches!(err_429, CoreError::ServerError { status: 429, body } if body == "slow down")
        );
    }
}
