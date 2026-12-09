use crate::error::ServerError;
use chrono::{DateTime, Utc};
use http::Uri;
use lomus_core::BlobKind;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::env;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use uuid::Uuid;

pub const DEFAULT_R2_MAX_BYTES: i64 = 8_500_000_000;
pub const DEFAULT_R2_PRESIGN_TTL_SECS: u64 = 300;
pub const DEFAULT_R2_EVICT_TTL_SECS: i64 = 7 * 24 * 3600;
pub const DEFAULT_R2_PRESIGN_RATE_LIMIT: usize = 60;
pub const DEFAULT_R2_PRESIGN_WINDOW_SECS: u64 = 60;

const EMPTY_SHA256_HEX: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

/// Server-side Cloudflare R2 / S3-compatible object storage configuration.
#[derive(Debug, Clone)]
pub struct R2Config {
    pub endpoint: String,
    pub bucket: String,
    pub region: String,
    pub access_key_id: String,
    pub secret_access_key: String,
    pub path_style: bool,
    pub presign_ttl_secs: u64,
    pub max_bucket_bytes: i64,
    pub evict_ttl_secs: i64,
    pub presign_rate_limit: usize,
    pub presign_rate_window_secs: u64,
}

impl R2Config {
    /// Loads optional R2 configuration from environment variables.
    ///
    /// Returns `Ok(None)` when no R2 variables are set so local LAN-only deployments work without R2.
    pub fn from_env() -> Result<Option<Self>, ServerError> {
        let endpoint = non_empty_env("LOMUS_R2_ENDPOINT");
        let bucket = non_empty_env("LOMUS_R2_BUCKET");
        let access_key_id = non_empty_env("LOMUS_R2_ACCESS_KEY_ID");
        let secret_access_key = non_empty_env("LOMUS_R2_SECRET_ACCESS_KEY");

        let any_set = [&endpoint, &bucket, &access_key_id, &secret_access_key]
            .iter()
            .any(|v| v.is_some());
        if !any_set {
            return Ok(None);
        }

        let endpoint = endpoint.ok_or_else(|| {
            ServerError::config(
                "invalid_r2_config",
                "LOMUS_R2_ENDPOINT must be set when R2 is configured",
            )
        })?;
        let bucket = bucket.ok_or_else(|| {
            ServerError::config(
                "invalid_r2_config",
                "LOMUS_R2_BUCKET must be set when R2 is configured",
            )
        })?;
        let access_key_id = access_key_id.ok_or_else(|| {
            ServerError::config(
                "invalid_r2_config",
                "LOMUS_R2_ACCESS_KEY_ID must be set when R2 is configured",
            )
        })?;
        let secret_access_key = secret_access_key.ok_or_else(|| {
            ServerError::config(
                "invalid_r2_config",
                "LOMUS_R2_SECRET_ACCESS_KEY must be set when R2 is configured",
            )
        })?;

        let region = non_empty_env("LOMUS_R2_REGION").unwrap_or_else(|| "auto".to_string());
        // Both Cloudflare R2 (`*.r2.cloudflarestorage.com`) and MinIO (`LOMUS_R2_ENDPOINT`)
        // use path-style addressing (`/<bucket>/<key>`) by default.
        let path_style = match non_empty_env("LOMUS_R2_PATH_STYLE") {
            Some(raw) => parse_bool(&raw).ok_or_else(|| {
                ServerError::config(
                    "invalid_r2_config",
                    format!("LOMUS_R2_PATH_STYLE must be a boolean, got {raw:?}"),
                )
            })?,
            None => true,
        };

        let presign_ttl_secs: u64 =
            parse_env("LOMUS_R2_PRESIGN_TTL_SECS", DEFAULT_R2_PRESIGN_TTL_SECS)?;
        if presign_ttl_secs == 0 || presign_ttl_secs > 604_800 {
            return Err(ServerError::config(
                "invalid_r2_config",
                "LOMUS_R2_PRESIGN_TTL_SECS must be between 1 and 604800",
            ));
        }

        let max_bucket_bytes: i64 = parse_env("LOMUS_R2_MAX_BYTES", DEFAULT_R2_MAX_BYTES)?;
        if max_bucket_bytes <= 0 {
            return Err(ServerError::config(
                "invalid_r2_config",
                "LOMUS_R2_MAX_BYTES must be positive",
            ));
        }

        let evict_ttl_secs: i64 = parse_env("LOMUS_R2_EVICT_TTL_SECS", DEFAULT_R2_EVICT_TTL_SECS)?;
        if evict_ttl_secs <= 0 {
            return Err(ServerError::config(
                "invalid_r2_config",
                "LOMUS_R2_EVICT_TTL_SECS must be positive",
            ));
        }

        let presign_rate_limit: usize =
            parse_env("LOMUS_R2_PRESIGN_RATE_LIMIT", DEFAULT_R2_PRESIGN_RATE_LIMIT)?;
        if presign_rate_limit == 0 {
            return Err(ServerError::config(
                "invalid_r2_config",
                "LOMUS_R2_PRESIGN_RATE_LIMIT must be positive",
            ));
        }

        let presign_rate_window_secs: u64 = parse_env(
            "LOMUS_R2_PRESIGN_WINDOW_SECS",
            DEFAULT_R2_PRESIGN_WINDOW_SECS,
        )?;
        if presign_rate_window_secs == 0 {
            return Err(ServerError::config(
                "invalid_r2_config",
                "LOMUS_R2_PRESIGN_WINDOW_SECS must be positive",
            ));
        }

        Ok(Some(Self {
            endpoint,
            bucket,
            region,
            access_key_id,
            secret_access_key,
            path_style,
            presign_ttl_secs,
            max_bucket_bytes,
            evict_ttl_secs,
            presign_rate_limit,
            presign_rate_window_secs,
        }))
    }
}

/// Presigned S3 URL minted exclusively by `lomus-server`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresignedUrl {
    pub url: String,
    pub expires_in_secs: u64,
}

/// Metadata returned by S3 `HeadObject`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectMetadata {
    pub content_length: i64,
}

/// Canonical R2 object key for a **Track** or `Cover Art` blob.
pub fn blob_r2_key(kind: BlobKind, blob_id: &str) -> String {
    match kind {
        BlobKind::Track => format!("tracks/{blob_id}"),
        BlobKind::CoverArt => format!("cover-art/{blob_id}"),
    }
}

/// Presign operation kind tracked separately in [`PresignRateLimiter`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PresignKind {
    Upload,
    Download,
}

type RateLimitWindows = HashMap<(Uuid, PresignKind), VecDeque<Instant>>;

/// Sliding-window per-**Device** rate limiter for presigned URL minting.
#[derive(Debug, Clone, Default)]
pub struct PresignRateLimiter {
    windows: Arc<Mutex<RateLimitWindows>>,
}

impl PresignRateLimiter {
    pub fn check_and_record(
        &self,
        device_id: Uuid,
        kind: PresignKind,
        limit: usize,
        window: Duration,
    ) -> Result<(), ServerError> {
        let now = Instant::now();
        let mut guard = self.windows.lock().expect("presign rate limiter poisoned");
        let entries = guard.entry((device_id, kind)).or_default();
        while let Some(&oldest) = entries.front() {
            if now.duration_since(oldest) >= window {
                entries.pop_front();
            } else {
                break;
            }
        }
        if entries.len() >= limit {
            let retry_after_secs = entries
                .front()
                .map(|&oldest| {
                    window
                        .saturating_sub(now.duration_since(oldest))
                        .as_secs()
                        .max(1)
                })
                .unwrap_or(1);
            return Err(ServerError::too_many_requests(
                "presign_rate_limited",
                "per-Device presign rate limit exceeded",
                retry_after_secs,
            ));
        }
        entries.push_back(now);
        Ok(())
    }
}

/// S3 SigV4 presigner and server-side R2 HTTP client (`HEAD` / `DELETE`).
#[derive(Debug, Clone)]
pub struct R2Client {
    config: R2Config,
    scheme: String,
    authority: String,
    base_path: String,
    http: reqwest::Client,
}

impl R2Client {
    pub fn new(config: R2Config) -> Result<Self, ServerError> {
        let uri: Uri = config.endpoint.trim().parse().map_err(|err| {
            ServerError::config(
                "invalid_r2_config",
                format!("invalid R2 endpoint URI: {err}"),
            )
        })?;
        let scheme = uri
            .scheme_str()
            .filter(|s| *s == "http" || *s == "https")
            .ok_or_else(|| {
                ServerError::config(
                    "invalid_r2_config",
                    "R2 endpoint scheme must be http or https",
                )
            })?
            .to_string();
        let authority = uri
            .authority()
            .ok_or_else(|| {
                ServerError::config("invalid_r2_config", "R2 endpoint must include host")
            })?
            .as_str()
            .to_string();
        let base_path = uri.path().trim_end_matches('/').to_string();

        if config.bucket.trim().is_empty() || config.bucket.contains('/') {
            return Err(ServerError::config(
                "invalid_r2_config",
                "R2 bucket name must be non-empty and must not contain '/'",
            ));
        }

        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|err| {
                ServerError::config(
                    "invalid_r2_config",
                    format!("failed building HTTP client: {err}"),
                )
            })?;

        Ok(Self {
            config,
            scheme,
            authority,
            base_path,
            http,
        })
    }

    pub fn config(&self) -> &R2Config {
        &self.config
    }

    pub fn presign_put(&self, key: &str, now: DateTime<Utc>) -> Result<PresignedUrl, ServerError> {
        self.presign("PUT", key, now)
    }

    pub fn presign_get(&self, key: &str, now: DateTime<Utc>) -> Result<PresignedUrl, ServerError> {
        self.presign("GET", key, now)
    }

    pub async fn head_object(&self, key: &str) -> Result<Option<ObjectMetadata>, ServerError> {
        let now = Utc::now();
        let resp = self
            .send_signed(reqwest::Method::HEAD, key, now)
            .await
            .map_err(|err| {
                ServerError::upstream("r2_head_failed", format!("R2 HEAD failed: {err}"))
            })?;

        let status = resp.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !status.is_success() {
            return Err(ServerError::upstream(
                "r2_head_failed",
                format!("R2 HEAD returned HTTP {}", status.as_u16()),
            ));
        }

        let content_length = resp
            .headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<i64>().ok())
            .ok_or_else(|| {
                ServerError::upstream(
                    "r2_head_failed",
                    "R2 HEAD response missing valid Content-Length",
                )
            })?;

        Ok(Some(ObjectMetadata { content_length }))
    }

    pub async fn delete_object(&self, key: &str) -> Result<bool, ServerError> {
        let now = Utc::now();
        let resp = self
            .send_signed(reqwest::Method::DELETE, key, now)
            .await
            .map_err(|err| {
                ServerError::upstream("r2_delete_failed", format!("R2 DELETE failed: {err}"))
            })?;

        let status = resp.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(false);
        }
        if !status.is_success() {
            return Err(ServerError::upstream(
                "r2_delete_failed",
                format!("R2 DELETE returned HTTP {}", status.as_u16()),
            ));
        }
        Ok(true)
    }

    fn target_host_and_uri(&self, key: &str) -> (String, String) {
        let encoded_key = encode_uri_path(key);
        if self.config.path_style {
            let encoded_bucket = aws_uri_encode(&self.config.bucket);
            let uri = format!("{}/{}/{}", self.base_path, encoded_bucket, encoded_key);
            (self.authority.clone(), uri)
        } else {
            let host = format!("{}.{}", self.config.bucket, self.authority);
            let uri = format!("{}/{}", self.base_path, encoded_key);
            (host, uri)
        }
    }

    fn prepare_signing_context(&self, key: &str, now: DateTime<Utc>) -> SigningContext {
        let trimmed_key = key.trim_start_matches('/');
        let (host, canonical_uri) = self.target_host_and_uri(trimmed_key);
        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let date_stamp = now.format("%Y%m%d").to_string();
        let scope = format!("{date_stamp}/{}/s3/aws4_request", self.config.region);
        SigningContext {
            host,
            canonical_uri,
            amz_date,
            date_stamp,
            scope,
        }
    }

    fn presign(
        &self,
        method: &str,
        key: &str,
        now: DateTime<Utc>,
    ) -> Result<PresignedUrl, ServerError> {
        if key.trim_start_matches('/').is_empty() {
            return Err(ServerError::bad_request(
                "invalid_r2_key",
                "object key must be non-empty",
            ));
        }

        let ctx = self.prepare_signing_context(key, now);
        let credential = format!("{}/{}", self.config.access_key_id, ctx.scope);
        let expires_in_secs = self.config.presign_ttl_secs.clamp(1, 604_800);

        // Query parameters must appear in sorted order by parameter name.
        let canonical_query = format!(
            "X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential={}&X-Amz-Date={}&X-Amz-Expires={}&X-Amz-SignedHeaders=host",
            aws_uri_encode(&credential),
            aws_uri_encode(&ctx.amz_date),
            expires_in_secs,
        );

        let canonical_request = format!(
            "{method}\n{}\n{canonical_query}\nhost:{}\n\nhost\nUNSIGNED-PAYLOAD",
            ctx.canonical_uri, ctx.host
        );
        let signature = self.sign_canonical_request(&ctx, &canonical_request);
        let url = format!(
            "{}://{}{}?{canonical_query}&X-Amz-Signature={signature}",
            self.scheme, ctx.host, ctx.canonical_uri
        );

        Ok(PresignedUrl {
            url,
            expires_in_secs,
        })
    }

    async fn send_signed(
        &self,
        method: reqwest::Method,
        key: &str,
        now: DateTime<Utc>,
    ) -> Result<reqwest::Response, reqwest::Error> {
        let ctx = self.prepare_signing_context(key, now);

        let canonical_headers = format!(
            "host:{}\nx-amz-content-sha256:{EMPTY_SHA256_HEX}\nx-amz-date:{}\n",
            ctx.host, ctx.amz_date
        );
        let signed_headers = "host;x-amz-content-sha256;x-amz-date";
        let canonical_request = format!(
            "{}\n{}\n\n{canonical_headers}\n{signed_headers}\n{EMPTY_SHA256_HEX}",
            method.as_str(),
            ctx.canonical_uri
        );
        let signature = self.sign_canonical_request(&ctx, &canonical_request);
        let auth_header = format!(
            "AWS4-HMAC-SHA256 Credential={}/{}, SignedHeaders={signed_headers}, Signature={signature}",
            self.config.access_key_id, ctx.scope
        );
        let url = format!("{}://{}{}", self.scheme, ctx.host, ctx.canonical_uri);

        self.http
            .request(method, url)
            .header("x-amz-date", ctx.amz_date)
            .header("x-amz-content-sha256", EMPTY_SHA256_HEX)
            .header(reqwest::header::AUTHORIZATION, auth_header)
            .send()
            .await
    }

    fn sign_canonical_request(&self, ctx: &SigningContext, canonical_request: &str) -> String {
        let request_hash = sha256_hex(canonical_request.as_bytes());
        let string_to_sign = format!(
            "AWS4-HMAC-SHA256\n{}\n{}\n{request_hash}",
            ctx.amz_date, ctx.scope
        );
        let k_secret = format!("AWS4{}", self.config.secret_access_key);
        let k_date = hmac_sha256(k_secret.as_bytes(), ctx.date_stamp.as_bytes());
        let k_region = hmac_sha256(&k_date, self.config.region.as_bytes());
        let k_service = hmac_sha256(&k_region, b"s3");
        let k_signing = hmac_sha256(&k_service, b"aws4_request");
        hex::encode(hmac_sha256(&k_signing, string_to_sign.as_bytes()))
    }
}

struct SigningContext {
    host: String,
    canonical_uri: String,
    amz_date: String,
    date_stamp: String,
    scope: String,
}

fn non_empty_env(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn parse_bool(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn parse_env<T>(key: &str, default: T) -> Result<T, ServerError>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    match non_empty_env(key) {
        Some(raw) => raw.parse::<T>().map_err(|err| {
            ServerError::config("invalid_r2_config", format!("{key} invalid integer: {err}"))
        }),
        None => Ok(default),
    }
}

fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let mut key_block = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let digest = Sha256::digest(key);
        key_block[..32].copy_from_slice(&digest);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0x36u8; BLOCK_SIZE];
    let mut opad = [0x5cu8; BLOCK_SIZE];
    for i in 0..BLOCK_SIZE {
        ipad[i] ^= key_block[i];
        opad[i] ^= key_block[i];
    }

    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(data);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    outer.finalize().into()
}

fn encode_uri_path(key: &str) -> String {
    key.trim_start_matches('/')
        .split('/')
        .map(aws_uri_encode)
        .collect::<Vec<_>>()
        .join("/")
}

fn aws_uri_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(*byte as char);
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Router;
    use axum::body::Bytes;
    use axum::extract::{Path, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::put;
    use chrono::TimeZone;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    fn aws_vector_config() -> R2Config {
        R2Config {
            endpoint: "https://s3.amazonaws.com".to_string(),
            bucket: "examplebucket".to_string(),
            region: "us-east-1".to_string(),
            access_key_id: "AKIAIOSFODNN7EXAMPLE".to_string(),
            secret_access_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".to_string(),
            path_style: false,
            presign_ttl_secs: 86_400,
            max_bucket_bytes: DEFAULT_R2_MAX_BYTES,
            evict_ttl_secs: DEFAULT_R2_EVICT_TTL_SECS,
            presign_rate_limit: DEFAULT_R2_PRESIGN_RATE_LIMIT,
            presign_rate_window_secs: DEFAULT_R2_PRESIGN_WINDOW_SECS,
        }
    }

    #[test]
    fn presign_get_matches_aws_sigv4_reference_vector() {
        let client = R2Client::new(aws_vector_config()).unwrap();
        let now = Utc.with_ymd_and_hms(2013, 5, 24, 0, 0, 0).unwrap();
        let presigned = client.presign_get("test.txt", now).unwrap();

        assert_eq!(
            presigned.url,
            "https://examplebucket.s3.amazonaws.com/test.txt?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=AKIAIOSFODNN7EXAMPLE%2F20130524%2Fus-east-1%2Fs3%2Faws4_request&X-Amz-Date=20130524T000000Z&X-Amz-Expires=86400&X-Amz-SignedHeaders=host&X-Amz-Signature=aeeed9bbccd4d02ee5c0109b86d86835f995330da4c265957d157751f604d404"
        );
    }

    #[test]
    fn custom_endpoint_and_cloudflare_r2_use_path_style_addressing() {
        let client = R2Client::new(R2Config {
            endpoint: "https://acct123.r2.cloudflarestorage.com".to_string(),
            bucket: "lomus-staging".to_string(),
            region: "auto".to_string(),
            access_key_id: "r2-key".to_string(),
            secret_access_key: "r2-secret".to_string(),
            path_style: true,
            presign_ttl_secs: 300,
            max_bucket_bytes: DEFAULT_R2_MAX_BYTES,
            evict_ttl_secs: DEFAULT_R2_EVICT_TTL_SECS,
            presign_rate_limit: DEFAULT_R2_PRESIGN_RATE_LIMIT,
            presign_rate_window_secs: DEFAULT_R2_PRESIGN_WINDOW_SECS,
        })
        .unwrap();
        let now = Utc.with_ymd_and_hms(2026, 12, 9, 12, 0, 0).unwrap();
        let presigned = client.presign_put("tracks/track-1", now).unwrap();
        assert!(
            presigned.url.starts_with(
                "https://acct123.r2.cloudflarestorage.com/lomus-staging/tracks/track-1?"
            )
        );
        assert!(presigned.url.contains("X-Amz-Expires=300"));
        assert!(presigned.url.contains("X-Amz-Signature="));
    }

    #[tokio::test]
    async fn head_and_delete_work_against_in_process_s3_double() {
        #[derive(Clone, Default)]
        struct MiniS3 {
            objects: Arc<Mutex<HashMap<String, Vec<u8>>>>,
            saw_auth: Arc<Mutex<Vec<String>>>,
        }

        async fn handle_put(
            State(s3): State<MiniS3>,
            Path((bucket, key)): Path<(String, String)>,
            body: Bytes,
        ) -> StatusCode {
            s3.objects
                .lock()
                .unwrap()
                .insert(format!("{bucket}/{key}"), body.to_vec());
            StatusCode::OK
        }

        async fn handle_get(
            State(s3): State<MiniS3>,
            Path((bucket, key)): Path<(String, String)>,
        ) -> (StatusCode, Vec<u8>) {
            match s3.objects.lock().unwrap().get(&format!("{bucket}/{key}")) {
                Some(data) => (StatusCode::OK, data.clone()),
                None => (StatusCode::NOT_FOUND, Vec::new()),
            }
        }

        async fn handle_head(
            State(s3): State<MiniS3>,
            Path((bucket, key)): Path<(String, String)>,
            headers: HeaderMap,
        ) -> (StatusCode, HeaderMap) {
            if let Some(auth) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
                s3.saw_auth.lock().unwrap().push(auth.to_string());
            }
            let mut resp_headers = HeaderMap::new();
            match s3.objects.lock().unwrap().get(&format!("{bucket}/{key}")) {
                Some(data) => {
                    resp_headers.insert("content-length", data.len().to_string().parse().unwrap());
                    (StatusCode::OK, resp_headers)
                }
                None => (StatusCode::NOT_FOUND, resp_headers),
            }
        }

        async fn handle_delete(
            State(s3): State<MiniS3>,
            Path((bucket, key)): Path<(String, String)>,
            headers: HeaderMap,
        ) -> StatusCode {
            if let Some(auth) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
                s3.saw_auth.lock().unwrap().push(auth.to_string());
            }
            if s3
                .objects
                .lock()
                .unwrap()
                .remove(&format!("{bucket}/{key}"))
                .is_some()
            {
                StatusCode::NO_CONTENT
            } else {
                StatusCode::NOT_FOUND
            }
        }

        let state = MiniS3::default();
        let app = Router::new()
            .route(
                "/{bucket}/{*key}",
                put(handle_put)
                    .get(handle_get)
                    .head(handle_head)
                    .delete(handle_delete),
            )
            .with_state(state.clone());

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let r2 = R2Client::new(R2Config {
            endpoint: format!("http://{addr}"),
            bucket: "lomus-test".to_string(),
            region: "us-east-1".to_string(),
            access_key_id: "test-key".to_string(),
            secret_access_key: "test-secret".to_string(),
            path_style: true,
            presign_ttl_secs: 120,
            max_bucket_bytes: DEFAULT_R2_MAX_BYTES,
            evict_ttl_secs: DEFAULT_R2_EVICT_TTL_SECS,
            presign_rate_limit: DEFAULT_R2_PRESIGN_RATE_LIMIT,
            presign_rate_window_secs: DEFAULT_R2_PRESIGN_WINDOW_SECS,
        })
        .unwrap();

        let put_url = r2.presign_put("tracks/abc", Utc::now()).unwrap();
        let http = reqwest::Client::new();
        let put_resp = http
            .put(&put_url.url)
            .body(b"flac-bytes".to_vec())
            .send()
            .await
            .unwrap();
        let status = put_resp.status();
        let body_text = put_resp.text().await.unwrap();
        assert_eq!(status, StatusCode::OK, "put failed: {body_text}");

        let meta = r2.head_object("tracks/abc").await.unwrap().unwrap();
        assert_eq!(meta.content_length, 10);

        let deleted = r2.delete_object("tracks/abc").await.unwrap();
        assert!(deleted);
        assert!(r2.head_object("tracks/abc").await.unwrap().is_none());
        assert!(!state.saw_auth.lock().unwrap().is_empty());
        assert!(
            state.saw_auth.lock().unwrap()[0].starts_with("AWS4-HMAC-SHA256 Credential=test-key/")
        );
    }
}
