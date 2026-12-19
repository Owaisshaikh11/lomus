use crate::error::CoreError;
use crate::protocol::{
    ApiErrorBody, BlobsAckRequest, BlobsAckResponse, CatalogDeltasResponse,
    CatalogMutationsRequest, CatalogMutationsResponse, CatalogSnapshotResponse,
    CollisionErrorDetails, ConsolidateDuplicatesRequest, ConsolidateDuplicatesResponse,
    CreatePairingCodeRequest, CreatePairingCodeResponse, DeleteDuplicateIgnoreResponse, DeviceInfo,
    DevicesListResponse, DuplicateIgnoreRequest, DuplicateIgnoreResponse, InitDeviceRequest,
    InitDeviceResponse, PairDeviceRequest, PendingBlobsResponse, PresignBlobRequest,
    PresignDownloadResponse, PresignUploadResponse, ResolveConflictRequest,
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
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// Computes exponential backoff `initial * 2^retry_index`, clamped to `max`.
pub(crate) fn exponential_backoff(
    initial: Duration,
    max: Duration,
    retry_index: usize,
) -> Duration {
    let shift = retry_index.min(10) as u32;
    let scaled = initial.saturating_mul(1u32.checked_shl(shift).unwrap_or(u32::MAX));
    scaled.min(max)
}

/// Bounded retry/backoff policy for transient PaaS cold-start and gateway errors in [`HttpCatalogRemote`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HttpRetryPolicy {
    pub max_attempts: usize,
    pub initial_backoff: Duration,
    pub max_backoff: Duration,
}

impl Default for HttpRetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 6,
            initial_backoff: Duration::from_secs(1),
            max_backoff: Duration::from_secs(16),
        }
    }
}

impl HttpRetryPolicy {
    /// Returns the backoff delay after `retry_index` (0-based) failed attempt.
    pub fn backoff_for_retry(&self, retry_index: usize) -> Duration {
        exponential_backoff(self.initial_backoff, self.max_backoff, retry_index)
    }
}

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
    retry_policy: HttpRetryPolicy,
}

impl fmt::Debug for HttpCatalogRemote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpCatalogRemote")
            .field("server_url", &self.server_url)
            .field("bearer_token", &"<redacted>")
            .field("retry_policy", &self.retry_policy)
            .finish_non_exhaustive()
    }
}

impl HttpCatalogRemote {
    /// TCP connect timeout used by [`HttpCatalogRemote::new`], sized for PaaS cold starts.
    pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
    /// Per-attempt HTTP request timeout used by [`HttpCatalogRemote::new`] (handles 30–60s PaaS wake-ups).
    pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(75);

    /// Creates an [`HttpCatalogRemote`] with a fresh pooled `reqwest::Client` configured for
    /// PaaS cold starts and bounded transient retries.
    pub fn new(server_url: impl Into<String>, bearer_token: impl Into<String>) -> Self {
        Self::with_client(default_http_client(), server_url, bearer_token)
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
            retry_policy: HttpRetryPolicy::default(),
        }
    }

    /// Overrides the bounded retry/backoff policy used for transient `502`/`503`/timeout errors.
    pub fn with_retry_policy(mut self, retry_policy: HttpRetryPolicy) -> Self {
        self.retry_policy = retry_policy;
        self
    }

    /// Returns the pooled HTTP client for raw R2 presigned `PUT`/`GET` byte transfers
    /// without sending `lomus-server` bearer authentication to S3.
    pub(crate) fn http_client(&self) -> &reqwest::Client {
        &self.http
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.server_url, path)
    }

    async fn send_with_retry<F>(&self, mut build_req: F) -> Result<reqwest::Response, CoreError>
    where
        F: FnMut() -> reqwest::RequestBuilder,
    {
        let max_attempts = self.retry_policy.max_attempts.max(1);
        for attempt in 0..max_attempts {
            let result = build_req().bearer_auth(&self.bearer_token).send().await;
            let has_more_attempts = attempt + 1 < max_attempts;
            let retry_delay = match &result {
                Ok(resp) if is_transient_http_status(resp.status()) && has_more_attempts => {
                    let delay = retry_delay_for_response(resp, &self.retry_policy, attempt);
                    tracing::warn!(
                        status = %resp.status(),
                        attempt = attempt + 1,
                        max_attempts,
                        ?delay,
                        "transient HTTP status from lomus-server; retrying"
                    );
                    Some(delay)
                }
                Err(err) if is_transient_reqwest_error(err) && has_more_attempts => {
                    let delay = self.retry_policy.backoff_for_retry(attempt);
                    tracing::warn!(
                        error = %err,
                        attempt = attempt + 1,
                        max_attempts,
                        ?delay,
                        "transient transport error calling lomus-server; retrying"
                    );
                    Some(delay)
                }
                _ => None,
            };

            if let Some(delay) = retry_delay {
                drop(result);
                tokio::time::sleep(delay).await;
                continue;
            }
            return result.map_err(CoreError::from);
        }
        unreachable!("send_with_retry loop returns on final attempt")
    }

    async fn send_json<Resp, F>(&self, build_req: F) -> Result<Resp, CoreError>
    where
        Resp: DeserializeOwned,
        F: FnMut() -> reqwest::RequestBuilder,
    {
        let resp = self.send_with_retry(build_req).await?;
        decode_json_response(resp).await
    }

    async fn get_json<Resp: DeserializeOwned>(&self, path: &str) -> Result<Resp, CoreError> {
        self.send_json(|| self.http.get(self.url(path))).await
    }

    async fn post_json<Req: Serialize + ?Sized, Resp: DeserializeOwned>(
        &self,
        path: &str,
        body: &Req,
    ) -> Result<Resp, CoreError> {
        self.send_json(|| self.http.post(self.url(path)).json(body))
            .await
    }

    async fn post_empty_json<Resp: DeserializeOwned>(&self, path: &str) -> Result<Resp, CoreError> {
        self.send_json(|| self.http.post(self.url(path))).await
    }

    async fn delete_json<Resp: DeserializeOwned>(&self, path: &str) -> Result<Resp, CoreError> {
        self.send_json(|| self.http.delete(self.url(path))).await
    }
}

fn is_transient_http_status(status: StatusCode) -> bool {
    matches!(
        status,
        StatusCode::BAD_GATEWAY | StatusCode::SERVICE_UNAVAILABLE | StatusCode::GATEWAY_TIMEOUT
    )
}

fn is_transient_reqwest_error(err: &reqwest::Error) -> bool {
    err.is_connect() || err.is_timeout()
}

fn retry_delay_for_response(
    resp: &reqwest::Response,
    policy: &HttpRetryPolicy,
    attempt: usize,
) -> Duration {
    if let Some(val) = resp.headers().get(reqwest::header::RETRY_AFTER)
        && let Ok(text) = val.to_str()
        && let Ok(secs) = text.trim().parse::<u64>()
    {
        return Duration::from_secs(secs).min(policy.max_backoff);
    }
    policy.backoff_for_retry(attempt)
}

impl CatalogRemote for HttpCatalogRemote {
    fn pull_catalog_deltas(
        &self,
        since_seq: i64,
    ) -> BoxFuture<'_, Result<CatalogDeltasFetch, CoreError>> {
        Box::pin(async move {
            let resp = self
                .send_with_retry(|| {
                    self.http
                        .get(self.url("/catalog/deltas"))
                        .query(&[("since_seq", since_seq)])
                })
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
                .send_with_retry(|| self.http.post(self.url("/catalog/mutations")).json(req))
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
            self.send_json(|| {
                self.http
                    .delete(self.url("/hygiene/duplicate-ignores"))
                    .query(&[
                        ("track_a_id", req.track_a_id),
                        ("track_b_id", req.track_b_id),
                    ])
            })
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

/// Dyn-compatible port for unauthenticated **Device** onboarding (`POST /devices/init` and `POST /devices/pair`).
pub trait DeviceRegistration: Send + Sync {
    fn init_device<'a>(
        &'a self,
        server_url: &'a str,
        req: &'a InitDeviceRequest,
    ) -> BoxFuture<'a, Result<InitDeviceResponse, CoreError>>;

    fn pair_device<'a>(
        &'a self,
        server_url: &'a str,
        req: &'a PairDeviceRequest,
    ) -> BoxFuture<'a, Result<InitDeviceResponse, CoreError>>;

    /// Optional [`CatalogRemote`] factory for the newly registered **Device**.
    /// Defaults to `None`, falling back to [`HttpCatalogRemote`].
    fn connect_remote(
        &self,
        _server_url: &str,
        _resp: &InitDeviceResponse,
    ) -> Option<Arc<dyn CatalogRemote>> {
        None
    }

    /// Optional shared HTTP transport to reuse for [`HttpCatalogRemote`] and R2 transfers.
    fn http_client(&self) -> Option<&reqwest::Client> {
        None
    }
}

fn default_http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(HttpCatalogRemote::DEFAULT_CONNECT_TIMEOUT)
        .timeout(HttpCatalogRemote::DEFAULT_REQUEST_TIMEOUT)
        .build()
        .expect("default reqwest client")
}

/// Production HTTP adapter implementing [`DeviceRegistration`] against `lomus-server`.
#[derive(Clone)]
pub struct HttpDeviceRegistration {
    http: reqwest::Client,
}

impl Default for HttpDeviceRegistration {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for HttpDeviceRegistration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpDeviceRegistration")
            .finish_non_exhaustive()
    }
}

impl HttpDeviceRegistration {
    /// Creates an [`HttpDeviceRegistration`] with a pooled `reqwest::Client` sized for PaaS cold starts.
    pub fn new() -> Self {
        Self::with_client(default_http_client())
    }

    /// Creates an [`HttpDeviceRegistration`] using a caller-supplied `reqwest::Client`.
    pub fn with_client(http: reqwest::Client) -> Self {
        Self { http }
    }

    async fn post_registration<B: Serialize>(
        &self,
        server_url: &str,
        endpoint_path: &str,
        req: &B,
    ) -> Result<InitDeviceResponse, CoreError> {
        let base_url = server_url.trim_end_matches('/');
        let resp = self
            .http
            .post(format!("{base_url}{endpoint_path}"))
            .json(req)
            .send()
            .await?;
        decode_json_response(resp).await
    }
}

impl DeviceRegistration for HttpDeviceRegistration {
    fn init_device<'a>(
        &'a self,
        server_url: &'a str,
        req: &'a InitDeviceRequest,
    ) -> BoxFuture<'a, Result<InitDeviceResponse, CoreError>> {
        Box::pin(async move {
            self.post_registration(server_url, "/devices/init", req)
                .await
        })
    }

    fn pair_device<'a>(
        &'a self,
        server_url: &'a str,
        req: &'a PairDeviceRequest,
    ) -> BoxFuture<'a, Result<InitDeviceResponse, CoreError>> {
        Box::pin(async move {
            self.post_registration(server_url, "/devices/pair", req)
                .await
        })
    }

    fn http_client(&self) -> Option<&reqwest::Client> {
        Some(&self.http)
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
            pending_blob_bytes: 0,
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
            current_seq: Some(3),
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

    async fn spawn_sequence_mock_http_server(
        responses: Vec<(&'static str, std::time::Duration, String)>,
    ) -> (
        String,
        Arc<std::sync::atomic::AtomicUsize>,
        tokio::task::JoinHandle<()>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hits_bg = Arc::clone(&hits);
        let handle = tokio::spawn(async move {
            let mut conn_handles = Vec::new();
            for (status_line, delay, body) in responses {
                let (mut stream, _) = listener.accept().await.unwrap();
                hits_bg.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                conn_handles.push(tokio::spawn(async move {
                    let mut buf = [0u8; 8192];
                    let _ = stream.read(&mut buf).await;
                    if !delay.is_zero() {
                        tokio::time::sleep(delay).await;
                    }
                    let response = format!(
                        "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(response.as_bytes()).await;
                    let _ = stream.shutdown().await;
                }));
            }
            for ch in conn_handles {
                ch.await.unwrap();
            }
        });
        (format!("http://{addr}"), hits, handle)
    }

    #[test]
    fn default_retry_policy_covers_cold_start_budget() {
        let policy = HttpRetryPolicy::default();
        assert!(policy.max_attempts >= 5);
        let total_backoff: std::time::Duration = (0..policy.max_attempts.saturating_sub(1))
            .map(|i| policy.backoff_for_retry(i))
            .sum();
        assert!(
            total_backoff >= std::time::Duration::from_secs(30),
            "expected >=30s total retry backoff for Render cold starts, got {total_backoff:?}"
        );
        assert!(HttpCatalogRemote::DEFAULT_REQUEST_TIMEOUT >= std::time::Duration::from_secs(60));
        assert!(HttpCatalogRemote::DEFAULT_CONNECT_TIMEOUT >= std::time::Duration::from_secs(15));
    }

    #[tokio::test]
    async fn retries_transient_502_and_503_until_recovery_and_bounds_exhaustion() {
        let fast_policy = HttpRetryPolicy {
            max_attempts: 4,
            initial_backoff: std::time::Duration::from_millis(1),
            max_backoff: std::time::Duration::from_millis(5),
        };
        let ok_body = serde_json::to_string(&CatalogDeltasResponse {
            current_seq: 9,
            deltas: Vec::new(),
        })
        .unwrap();

        // 502 -> 503 -> 200 recovers on 3rd attempt.
        let (url, hits, h) = spawn_sequence_mock_http_server(vec![
            (
                "502 Bad Gateway",
                std::time::Duration::ZERO,
                "bad gateway".to_string(),
            ),
            (
                "503 Service Unavailable",
                std::time::Duration::ZERO,
                "waking up".to_string(),
            ),
            ("200 OK", std::time::Duration::ZERO, ok_body),
        ])
        .await;
        let remote = HttpCatalogRemote::new(url, "tok").with_retry_policy(fast_policy);
        let res = remote.pull_catalog_deltas(0).await.unwrap();
        assert!(matches!(res, CatalogDeltasFetch::Deltas(r) if r.current_seq == 9));
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 3);
        h.await.unwrap();

        // Exhausted 503 surfaces CoreError::ServerError { status: 503 } after max_attempts.
        let bounded = HttpRetryPolicy {
            max_attempts: 3,
            initial_backoff: std::time::Duration::from_millis(1),
            max_backoff: std::time::Duration::from_millis(2),
        };
        let (url_fail, hits_fail, h_fail) = spawn_sequence_mock_http_server(vec![
            (
                "503 Service Unavailable",
                std::time::Duration::ZERO,
                "still booting".to_string(),
            ),
            (
                "503 Service Unavailable",
                std::time::Duration::ZERO,
                "still booting".to_string(),
            ),
            (
                "503 Service Unavailable",
                std::time::Duration::ZERO,
                "gave up".to_string(),
            ),
        ])
        .await;
        let remote_fail = HttpCatalogRemote::new(url_fail, "tok").with_retry_policy(bounded);
        let err = remote_fail.fetch_catalog_snapshot().await.unwrap_err();
        assert!(matches!(
            err,
            CoreError::ServerError {
                status: 503,
                ref body
            } if body == "gave up"
        ));
        assert_eq!(hits_fail.load(std::sync::atomic::Ordering::SeqCst), 3);
        h_fail.await.unwrap();

        // Non-transient 500 is NOT retried (1 attempt only).
        let (url_500, hits_500, h_500) = spawn_sequence_mock_http_server(vec![(
            "500 Internal Server Error",
            std::time::Duration::ZERO,
            "boom".to_string(),
        )])
        .await;
        let remote_500 = HttpCatalogRemote::new(url_500, "tok").with_retry_policy(bounded);
        let err_500 = remote_500.list_devices().await.unwrap_err();
        assert!(matches!(
            err_500,
            CoreError::ServerError { status: 500, .. }
        ));
        assert_eq!(hits_500.load(std::sync::atomic::Ordering::SeqCst), 1);
        h_500.await.unwrap();
    }

    #[tokio::test]
    async fn retries_timed_out_cold_start_and_succeeds_on_slow_wakeup_within_timeout() {
        let fast_policy = HttpRetryPolicy {
            max_attempts: 3,
            initial_backoff: std::time::Duration::from_millis(1),
            max_backoff: std::time::Duration::from_millis(5),
        };
        let client = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_millis(100))
            .timeout(std::time::Duration::from_millis(100))
            .build()
            .unwrap();
        let applied_body = serde_json::to_string(&CatalogMutationsResponse {
            batch_seq: 42,
            applied: Vec::new(),
        })
        .unwrap();

        // Attempt 1 stalls past the 100ms timeout; Attempt 2 wakes up after 40ms (< 100ms timeout) and succeeds.
        let (url, hits, h) = spawn_sequence_mock_http_server(vec![
            (
                "200 OK",
                std::time::Duration::from_millis(220),
                "late".to_string(),
            ),
            ("200 OK", std::time::Duration::from_millis(40), applied_body),
        ])
        .await;
        let remote =
            HttpCatalogRemote::with_client(client, url, "tok").with_retry_policy(fast_policy);
        let req = CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: Vec::new(),
        };
        let outcome = remote.push_catalog_mutations(&req).await.unwrap();
        assert!(matches!(
            outcome,
            PushMutationsOutcome::Applied(ref r) if r.batch_seq == 42
        ));
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 2);
        h.await.unwrap();
    }
}
