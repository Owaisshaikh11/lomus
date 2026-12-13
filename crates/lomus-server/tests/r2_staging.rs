use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::put;
use chrono::{DateTime, Utc};
use lomus_core::{
    BlobAckItem, BlobDeliveryState, BlobKind, BlobsAckRequest, CatalogDeltaEntry,
    CatalogEntityType, CatalogMutationsRequest, CoreError, CoverArtData, DeviceAnnouncement,
    DeviceDiscovery, DiscoveredDevice, DiscoveryRegistration, InitDeviceRequest,
    InitDeviceResponse, InitOptions, LocalStore, MemoryCredentialStore, MemoryDeviceDiscovery,
    MutationItem, MutationOp, PendingBlobsResponse, PresignBlobRequest, PresignDownloadResponse,
    PresignUploadResponse, PresignUploadStatus, RealFsOps, ServeOptions, StageCompleteRequest,
    StageCompleteResponse, SyncMode, SyncOptions, Track, TransferRetryPolicy, init_device,
    inspect_audio_file, start_serve_session, sync_device_with_options, update_track_tags,
};
use lomus_server::ServerConfig;
use lomus_server::r2::{
    DEFAULT_R2_EVICT_TTL_SECS, DEFAULT_R2_MAX_BYTES, DEFAULT_R2_PRESIGN_RATE_LIMIT,
    DEFAULT_R2_PRESIGN_TTL_SECS, DEFAULT_R2_PRESIGN_WINDOW_SECS, R2Config,
};
use lomus_server::router;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::collections::HashMap;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;
use tokio::net::TcpListener;
use uuid::Uuid;

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("lomus-core")
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn minimal_png_bytes() -> Vec<u8> {
    vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ]
}

#[derive(Clone, Default)]
struct TestS3Double {
    inner: Arc<Mutex<TestS3State>>,
}

#[derive(Default)]
struct TestS3State {
    objects: HashMap<String, Vec<u8>>,
    put_count: usize,
    get_count: usize,
    head_count: usize,
    delete_count: usize,
    expected_access_key: String,
    force_403_next_puts: usize,
    force_403_next_gets: usize,
    drop_after_bytes: Option<usize>,
    drop_path_contains: Option<String>,
    corrupt_next_gets: usize,
}

impl TestS3Double {
    fn new(expected_access_key: &str) -> Self {
        Self {
            inner: Arc::new(Mutex::new(TestS3State {
                expected_access_key: expected_access_key.to_string(),
                ..Default::default()
            })),
        }
    }

    fn contains(&self, bucket: &str, key: &str) -> bool {
        self.inner
            .lock()
            .unwrap()
            .objects
            .contains_key(&format!("{bucket}/{key}"))
    }

    fn total_objects(&self) -> usize {
        self.inner.lock().unwrap().objects.len()
    }

    fn put_count(&self) -> usize {
        self.inner.lock().unwrap().put_count
    }

    fn delete_count(&self) -> usize {
        self.inner.lock().unwrap().delete_count
    }
}

fn verify_presigned_query(
    params: &HashMap<String, String>,
    expected_access_key: &str,
) -> Result<(), StatusCode> {
    if params.get("X-Amz-Algorithm").map(String::as_str) != Some("AWS4-HMAC-SHA256") {
        return Err(StatusCode::FORBIDDEN);
    }
    let cred = params
        .get("X-Amz-Credential")
        .ok_or(StatusCode::FORBIDDEN)?;
    if !cred.starts_with(&format!("{expected_access_key}/")) {
        return Err(StatusCode::FORBIDDEN);
    }
    let amz_date = params.get("X-Amz-Date").ok_or(StatusCode::FORBIDDEN)?;
    let expires: i64 = params
        .get("X-Amz-Expires")
        .and_then(|s| s.parse().ok())
        .ok_or(StatusCode::FORBIDDEN)?;
    let sig = params.get("X-Amz-Signature").ok_or(StatusCode::FORBIDDEN)?;
    if sig.len() != 64 || !sig.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(StatusCode::FORBIDDEN);
    }
    let issued = chrono::NaiveDateTime::parse_from_str(amz_date, "%Y%m%dT%H%M%SZ")
        .map_err(|_| StatusCode::FORBIDDEN)?
        .and_utc();
    if Utc::now().signed_duration_since(issued).num_seconds() > expires {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(())
}

async fn spawn_s3_double(s3: TestS3Double) -> String {
    async fn handle_put(
        State(s3): State<TestS3Double>,
        Path((bucket, key)): Path<(String, String)>,
        Query(params): Query<HashMap<String, String>>,
        body: Bytes,
    ) -> StatusCode {
        let mut st = s3.inner.lock().unwrap();
        if verify_presigned_query(&params, &st.expected_access_key).is_err() {
            return StatusCode::FORBIDDEN;
        }
        st.put_count += 1;
        if st.force_403_next_puts > 0 {
            st.force_403_next_puts -= 1;
            return StatusCode::FORBIDDEN;
        }
        st.objects.insert(format!("{bucket}/{key}"), body.to_vec());
        StatusCode::OK
    }

    async fn handle_get(
        State(s3): State<TestS3Double>,
        Path((bucket, key)): Path<(String, String)>,
        Query(params): Query<HashMap<String, String>>,
        headers: HeaderMap,
    ) -> Response {
        let mut st = s3.inner.lock().unwrap();
        if verify_presigned_query(&params, &st.expected_access_key).is_err() {
            return StatusCode::FORBIDDEN.into_response();
        }
        st.get_count += 1;
        if st.force_403_next_gets > 0 {
            st.force_403_next_gets -= 1;
            return StatusCode::FORBIDDEN.into_response();
        }
        let Some(mut data) = st.objects.get(&format!("{bucket}/{key}")).cloned() else {
            return StatusCode::NOT_FOUND.into_response();
        };
        if st.corrupt_next_gets > 0 {
            st.corrupt_next_gets -= 1;
            if let Some(first) = data.first_mut() {
                *first ^= 0xff;
            }
        }
        let add_conn_close = st.drop_after_bytes.is_some();
        drop(st);

        let total = data.len();
        let (status, start, slice) = if let Some(range_val) = headers
            .get("range")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.strip_prefix("bytes="))
        {
            let start_str = range_val.split('-').next().unwrap_or("0");
            let start: usize = start_str.parse().unwrap_or(0);
            if start >= total {
                return (
                    StatusCode::RANGE_NOT_SATISFIABLE,
                    [(
                        axum::http::header::CONTENT_RANGE,
                        format!("bytes */{total}"),
                    )],
                    Body::empty(),
                )
                    .into_response();
            }
            (StatusCode::PARTIAL_CONTENT, start, data[start..].to_vec())
        } else {
            (StatusCode::OK, 0, data)
        };

        let expected_len = slice.len();
        let mut builder = Response::builder()
            .status(status)
            .header(axum::http::header::CONTENT_LENGTH, expected_len.to_string());
        if add_conn_close {
            builder = builder.header(axum::http::header::CONNECTION, "close");
        }
        if status == StatusCode::PARTIAL_CONTENT {
            builder = builder.header(
                axum::http::header::CONTENT_RANGE,
                format!("bytes {}-{}/{}", start, total - 1, total),
            );
        }
        builder.body(Body::from(slice)).unwrap()
    }

    async fn handle_head(
        State(s3): State<TestS3Double>,
        Path((bucket, key)): Path<(String, String)>,
        headers: HeaderMap,
    ) -> Response {
        let mut st = s3.inner.lock().unwrap();
        let auth_ok = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|a| a.starts_with("AWS4-HMAC-SHA256 "));
        if !auth_ok {
            return StatusCode::FORBIDDEN.into_response();
        }
        st.head_count += 1;
        match st.objects.get(&format!("{bucket}/{key}")) {
            Some(data) => Response::builder()
                .status(StatusCode::OK)
                .header(axum::http::header::CONTENT_LENGTH, data.len().to_string())
                .body(Body::empty())
                .unwrap(),
            None => StatusCode::NOT_FOUND.into_response(),
        }
    }

    async fn handle_delete(
        State(s3): State<TestS3Double>,
        Path((bucket, key)): Path<(String, String)>,
        headers: HeaderMap,
    ) -> StatusCode {
        let mut st = s3.inner.lock().unwrap();
        let auth_ok = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|a| a.starts_with("AWS4-HMAC-SHA256 "));
        if !auth_ok {
            return StatusCode::FORBIDDEN;
        }
        st.delete_count += 1;
        if st.objects.remove(&format!("{bucket}/{key}")).is_some() {
            StatusCode::NO_CONTENT
        } else {
            StatusCode::NOT_FOUND
        }
    }

    let app = Router::new()
        .route(
            "/{bucket}/{*key}",
            put(handle_put)
                .get(handle_get)
                .head(handle_head)
                .delete(handle_delete),
        )
        .with_state(s3.clone());

    let backend_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backend_addr = backend_listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(backend_listener, app).await.unwrap();
    });

    let proxy_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_addr = proxy_listener.local_addr().unwrap();
    tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        loop {
            let Ok((mut client_stream, _)) = proxy_listener.accept().await else {
                break;
            };
            let s3_state = s3.clone();
            tokio::spawn(async move {
                let Ok(mut backend_stream) = tokio::net::TcpStream::connect(backend_addr).await
                else {
                    return;
                };
                let mut first_buf = [0u8; 4096];
                let Ok(n) = client_stream.read(&mut first_buf).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                let is_get = first_buf[..n].starts_with(b"GET ");
                let req_head = String::from_utf8_lossy(&first_buf[..n]);
                let req_line = req_head.lines().next().unwrap_or("");
                let drop_limit = if is_get {
                    let mut st = s3_state.inner.lock().unwrap();
                    let matches_target = st
                        .drop_path_contains
                        .as_deref()
                        .is_none_or(|pat| req_line.contains(pat));
                    if matches_target {
                        st.drop_path_contains = None;
                        st.drop_after_bytes.take()
                    } else {
                        None
                    }
                } else {
                    None
                };

                if backend_stream.write_all(&first_buf[..n]).await.is_err() {
                    return;
                }

                if let Some(limit) = drop_limit {
                    let mut resp_buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    while let Ok(rn) = backend_stream.read(&mut tmp).await {
                        if rn == 0 {
                            break;
                        }
                        resp_buf.extend_from_slice(&tmp[..rn]);
                        if let Some(hdr_end) = resp_buf
                            .windows(4)
                            .position(|w| w == b"\r\n\r\n")
                            .map(|p| p + 4)
                        {
                            let headers_str = String::from_utf8_lossy(&resp_buf[..hdr_end]);
                            let content_len = headers_str.lines().find_map(|line| {
                                let (name, val) = line.split_once(':')?;
                                if name.trim().eq_ignore_ascii_case("content-length") {
                                    val.trim().parse::<usize>().ok()
                                } else {
                                    None
                                }
                            });
                            if resp_buf.len() >= hdr_end + limit {
                                let _ = client_stream.write_all(&resp_buf[..hdr_end + limit]).await;
                                let _ = client_stream.flush().await;
                                return;
                            }
                            if let Some(cl) = content_len
                                && resp_buf.len() >= hdr_end + cl
                            {
                                let _ = client_stream.write_all(&resp_buf).await;
                                let _ = client_stream.flush().await;
                                return;
                            }
                        }
                    }
                    let _ = client_stream.write_all(&resp_buf).await;
                    return;
                }

                let _ =
                    tokio::io::copy_bidirectional(&mut client_stream, &mut backend_stream).await;
            });
        }
    });
    format!("http://{proxy_addr}")
}

fn test_r2_config(endpoint: String) -> R2Config {
    R2Config {
        endpoint,
        bucket: "lomus-test".to_string(),
        region: "us-east-1".to_string(),
        access_key_id: "lomus-test-ak".to_string(),
        secret_access_key: "lomus-test-sk".to_string(),
        path_style: true,
        presign_ttl_secs: DEFAULT_R2_PRESIGN_TTL_SECS,
        max_bucket_bytes: DEFAULT_R2_MAX_BYTES,
        evict_ttl_secs: DEFAULT_R2_EVICT_TTL_SECS,
        presign_rate_limit: DEFAULT_R2_PRESIGN_RATE_LIMIT,
        presign_rate_window_secs: DEFAULT_R2_PRESIGN_WINDOW_SECS,
    }
}

async fn spawn_server(pool: PgPool, r2: Option<R2Config>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = router(
        pool,
        ServerConfig {
            bootstrap_secret: "r2-secret".to_string(),
            r2,
        },
    );
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

async fn register_device(http: &reqwest::Client, base_url: &str, name: &str) -> InitDeviceResponse {
    http.post(format!("{base_url}/devices/init"))
        .json(&InitDeviceRequest {
            name: name.to_string(),
            platform: "linux".to_string(),
            bootstrap_secret: "r2-secret".to_string(),
            tls_fingerprint: None,
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

async fn push_track(
    http: &reqwest::Client,
    base_url: &str,
    dev: &InitDeviceResponse,
    track_id: Uuid,
    payload_bytes: &[u8],
    filename: &str,
) {
    let stream_hash = hex::encode(Sha256::digest(payload_bytes));
    let now: DateTime<Utc> = Utc::now();
    let track = Track {
        track_id,
        codec: "flac".to_string(),
        stream_hash,
        byte_size: payload_bytes.len() as i64,
        duration_ms: Some(1000),
        sample_rate_hz: Some(44100),
        channels: Some(2),
        bit_depth: Some(16),
        canonical_filename: filename.to_string(),
        filename_edited_at: now,
        filename_edited_by: dev.device_id,
        blob_state: "pending".to_string(),
        date_added: now,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };

    http.post(format!("{base_url}/catalog/mutations"))
        .bearer_auth(&dev.bearer_token)
        .json(&CatalogMutationsRequest {
            idempotency_key: Uuid::new_v4(),
            mutations: vec![MutationItem {
                entity_type: CatalogEntityType::Track,
                entity_id: track_id.to_string(),
                op: MutationOp::Upsert,
                base_version: 0,
                payload: serde_json::to_value(&track).unwrap(),
            }],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn presign_upload_deduplicates_and_ack_deletes_r2_object_immediately(pool: PgPool) {
    let s3 = TestS3Double::new("lomus-test-ak");
    let s3_url = spawn_s3_double(s3.clone()).await;
    let base_url = spawn_server(pool.clone(), Some(test_r2_config(s3_url))).await;
    let http = reqwest::Client::new();

    let dev_a = register_device(&http, &base_url, "device-a").await;
    let dev_b = register_device(&http, &base_url, "device-b").await;
    let dev_c = register_device(&http, &base_url, "device-c").await;

    let track_id = Uuid::new_v4();
    let audio_bytes = b"synthetic-flac-audio-stream-bytes-for-r2-test".to_vec();
    push_track(
        &http,
        &base_url,
        &dev_a,
        track_id,
        &audio_bytes,
        "Skyline.flac",
    )
    .await;

    // Device A sees upload needed in GET /blobs/pending.
    let pending_a: PendingBlobsResponse = http
        .get(format!("{base_url}/blobs/pending"))
        .bearer_auth(&dev_a.bearer_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(pending_a.r2_enabled);
    assert_eq!(pending_a.uploads_needed.len(), 1);
    assert_eq!(pending_a.uploads_needed[0].blob_id, track_id.to_string());

    // Device A requests presigned PUT URL (and verify no R2 secret leaked in response).
    let presign_up_raw = http
        .post(format!("{base_url}/blobs/presign-upload"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&PresignBlobRequest {
            blob_kind: BlobKind::Track,
            blob_id: track_id.to_string(),
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!presign_up_raw.contains("lomus-test-sk"));
    let presign_up: PresignUploadResponse = serde_json::from_str(&presign_up_raw).unwrap();
    assert_eq!(presign_up.status, PresignUploadStatus::UploadRequired);
    let put_url = presign_up.upload_url.unwrap();
    let r2_key = presign_up.r2_key.unwrap();

    // Device A uploads directly to S3 double via presigned PUT.
    http.put(&put_url)
        .body(audio_bytes.clone())
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    // Device A confirms stage-complete (server verifies via HEAD).
    let staged: StageCompleteResponse = http
        .post(format!("{base_url}/blobs/stage-complete"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&StageCompleteRequest {
            blob_kind: BlobKind::Track,
            blob_id: track_id.to_string(),
            r2_key: r2_key.clone(),
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(staged.staged);
    assert!(s3.contains("lomus-test", &r2_key));

    // Staging deduplication: calling presign-upload again returns AlreadyStaged without a PUT URL.
    let dedup: PresignUploadResponse = http
        .post(format!("{base_url}/blobs/presign-upload"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&PresignBlobRequest {
            blob_kind: BlobKind::Track,
            blob_id: track_id.to_string(),
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(dedup.status, PresignUploadStatus::AlreadyStaged);
    assert!(dedup.upload_url.is_none());

    // Device B sees staged_in_r2=true and mints presigned GET URL.
    let pending_b: PendingBlobsResponse = http
        .get(format!("{base_url}/blobs/pending"))
        .bearer_auth(&dev_b.bearer_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(pending_b.pending.len(), 1);
    assert!(pending_b.pending[0].staged_in_r2);

    let dl_b: PresignDownloadResponse = http
        .post(format!("{base_url}/blobs/presign-download"))
        .bearer_auth(&dev_b.bearer_token)
        .json(&PresignBlobRequest {
            blob_kind: BlobKind::Track,
            blob_id: track_id.to_string(),
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let downloaded = http
        .get(&dl_b.download_url)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(downloaded.as_ref(), audio_bytes.as_slice());

    // Device B acks Delivered -> Device C is still pending, so R2 object MUST remain staged!
    http.post(format!("{base_url}/blobs/ack"))
        .bearer_auth(&dev_b.bearer_token)
        .json(&BlobsAckRequest {
            acks: vec![BlobAckItem {
                blob_kind: BlobKind::Track,
                blob_id: track_id.to_string(),
                state: BlobDeliveryState::Delivered,
            }],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert!(s3.contains("lomus-test", &r2_key));

    // Device C acks NotNeeded (e.g., Tombstone/unreferenced) -> ALL active devices resolved -> immediate R2 DELETE!
    http.post(format!("{base_url}/blobs/ack"))
        .bearer_auth(&dev_c.bearer_token)
        .json(&BlobsAckRequest {
            acks: vec![BlobAckItem {
                blob_kind: BlobKind::Track,
                blob_id: track_id.to_string(),
                state: BlobDeliveryState::NotNeeded,
            }],
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert!(!s3.contains("lomus-test", &r2_key));
    assert_eq!(s3.delete_count(), 1);
    assert_eq!(s3.put_count(), 1);
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn lru_eviction_maintains_headroom_and_rate_limiter_enforces_429(pool: PgPool) {
    let s3 = TestS3Double::new("lomus-test-ak");
    let s3_url = spawn_s3_double(s3.clone()).await;
    let mut cfg = test_r2_config(s3_url);
    cfg.max_bucket_bytes = 60; // Fits one 40-byte track, forcing eviction when a second 40-byte track arrives.
    cfg.presign_rate_limit = 3;

    let base_url = spawn_server(pool, Some(cfg)).await;
    let http = reqwest::Client::new();

    let dev_a = register_device(&http, &base_url, "device-a").await;
    let _dev_b = register_device(&http, &base_url, "device-b").await;

    let t1 = Uuid::new_v4();
    let t2 = Uuid::new_v4();
    let bytes1 = vec![0x11u8; 40];
    let bytes2 = vec![0x22u8; 40];
    push_track(&http, &base_url, &dev_a, t1, &bytes1, "Track1.flac").await;
    push_track(&http, &base_url, &dev_a, t2, &bytes2, "Track2.flac").await;

    // Stage track 1.
    let up1: PresignUploadResponse = http
        .post(format!("{base_url}/blobs/presign-upload"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&PresignBlobRequest {
            blob_kind: BlobKind::Track,
            blob_id: t1.to_string(),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let key1 = up1.r2_key.unwrap();
    http.put(up1.upload_url.unwrap())
        .body(bytes1)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    http.post(format!("{base_url}/blobs/stage-complete"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&StageCompleteRequest {
            blob_kind: BlobKind::Track,
            blob_id: t1.to_string(),
            r2_key: key1.clone(),
        })
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert!(s3.contains("lomus-test", &key1));

    // Stage track 2 -> exceeds 60-byte cap -> evicts track 1 from R2.
    let up2: PresignUploadResponse = http
        .post(format!("{base_url}/blobs/presign-upload"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&PresignBlobRequest {
            blob_kind: BlobKind::Track,
            blob_id: t2.to_string(),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let key2 = up2.r2_key.unwrap();
    // Proactive pre-upload eviction freed headroom for t2 before PUT so bucket never exceeds cap.
    assert!(!s3.contains("lomus-test", &key1));
    http.put(up2.upload_url.unwrap())
        .body(bytes2)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let stage2: StageCompleteResponse = http
        .post(format!("{base_url}/blobs/stage-complete"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&StageCompleteRequest {
            blob_kind: BlobKind::Track,
            blob_id: t2.to_string(),
            r2_key: key2.clone(),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(stage2.staged);
    assert!(!s3.contains("lomus-test", &key1));
    assert!(s3.contains("lomus-test", &key2));
    assert_eq!(s3.total_objects(), 1);

    // Per-Device presign rate limit (3 per window): 3rd request succeeds, 4th returns 429.
    let resp3 = http
        .post(format!("{base_url}/blobs/presign-upload"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&PresignBlobRequest {
            blob_kind: BlobKind::Track,
            blob_id: t1.to_string(),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(resp3.status(), StatusCode::OK);

    let resp4 = http
        .post(format!("{base_url}/blobs/presign-upload"))
        .bearer_auth(&dev_a.bearer_token)
        .json(&PresignBlobRequest {
            blob_kind: BlobKind::Track,
            blob_id: t1.to_string(),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(resp4.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn core_phase5_stages_resumes_range_and_cleans_r2_after_delivery(pool: PgPool) {
    let s3 = TestS3Double::new("lomus-test-ak");
    let s3_url = spawn_s3_double(s3.clone()).await;
    let base_url = spawn_server(pool.clone(), Some(test_r2_config(s3_url))).await;

    let tmp = TempDir::new().unwrap();
    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    fs::create_dir_all(lib_a.join("Favorites")).unwrap();
    fs::create_dir_all(lib_a.join("Roadtrip")).unwrap();
    fs::create_dir_all(&lib_b).unwrap();

    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let creds = MemoryCredentialStore::new();
    let discovery = MemoryDeviceDiscovery::new();

    init_device(
        &store_a,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "linux-pc",
            platform: "linux",
            bootstrap_secret: "r2-secret",
            library_root: &lib_a,
        },
    )
    .await
    .unwrap();
    init_device(
        &store_b,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "android-phone",
            platform: "android",
            bootstrap_secret: "r2-secret",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();

    let flac = fixture_path("sample.flac");
    fs::copy(&flac, lib_a.join("Favorites").join("Horizon.flac")).unwrap();
    fs::copy(&flac, lib_a.join("Roadtrip").join("Horizon.flac")).unwrap();

    let fast_retry = TransferRetryPolicy {
        max_attempts: 3,
        initial_backoff: Duration::from_millis(5),
        max_backoff: Duration::from_millis(20),
    };

    // LocalOnly sync on Device A must NOT stage anything to R2.
    let local_only_a = sync_device_with_options(
        &store_a,
        &creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(10),
            sync_mode: Some(SyncMode::LocalOnly),
            retry_policy: fast_retry,
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(local_only_a.staged_blobs, 0);
    assert_eq!(s3.total_objects(), 0);

    // Attach Cover Art and run Auto sync on Device A while Device B is offline -> stages Track + Cover Art to R2.
    let track = store_a.list_tracks().unwrap().into_iter().next().unwrap();
    let png_bytes = minimal_png_bytes();
    let cover_art = CoverArtData {
        art_hash: hex::encode(Sha256::digest(&png_bytes)),
        mime_type: "image/png".to_string(),
        bytes: png_bytes,
    };
    update_track_tags(
        &store_a,
        track.track_id,
        &[
            ("title", Some("Horizon")),
            ("cover_art_hash", Some(&cover_art.art_hash)),
        ],
        Some(&cover_art),
        &RealFsOps,
    )
    .unwrap();

    let sum_a = sync_device_with_options(
        &store_a,
        &creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(10),
            sync_mode: Some(SyncMode::Auto),
            retry_policy: fast_retry,
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(sum_a.staged_blobs, 2);
    assert_eq!(s3.total_objects(), 2);

    // Inject a mid-stream drop on the first GET so Device B resumes `.part` via HTTP Range on retry!
    s3.inner.lock().unwrap().drop_after_bytes = Some(24);

    let sum_b = sync_device_with_options(
        &store_b,
        &creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(10),
            sync_mode: Some(SyncMode::Auto),
            retry_policy: fast_retry,
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(sum_b.downloaded_cover_arts, 1);
    assert_eq!(sum_b.downloaded_tracks, 1);
    assert_eq!(sum_b.resumed_downloads, 1);
    assert_eq!(sum_b.acked_blobs, 2);

    // Verify Track placed into BOTH target Playlists with verified stream hash, and R2 objects immediately deleted!
    let dest_fav = lib_b.join("Favorites").join("Horizon.flac");
    let dest_road = lib_b.join("Roadtrip").join("Horizon.flac");
    assert!(dest_fav.exists());
    assert!(dest_road.exists());
    assert_eq!(
        inspect_audio_file(&dest_fav).unwrap().stream_hash,
        track.stream_hash
    );
    assert_eq!(s3.total_objects(), 0);
    assert_eq!(s3.delete_count(), 2);
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn core_phase5_enforces_bounded_retries_on_403_and_hash_mismatch(pool: PgPool) {
    let s3 = TestS3Double::new("lomus-test-ak");
    let s3_url = spawn_s3_double(s3.clone()).await;
    let base_url = spawn_server(pool, Some(test_r2_config(s3_url))).await;

    let tmp = TempDir::new().unwrap();
    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    fs::create_dir_all(lib_a.join("Chill")).unwrap();
    fs::create_dir_all(&lib_b).unwrap();

    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let creds = MemoryCredentialStore::new();
    let discovery = MemoryDeviceDiscovery::new();

    init_device(
        &store_a,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "linux-pc",
            platform: "linux",
            bootstrap_secret: "r2-secret",
            library_root: &lib_a,
        },
    )
    .await
    .unwrap();
    init_device(
        &store_b,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "android-phone",
            platform: "android",
            bootstrap_secret: "r2-secret",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();

    fs::copy(
        fixture_path("sample.flac"),
        lib_a.join("Chill").join("Drift.flac"),
    )
    .unwrap();

    let bounded_retry = TransferRetryPolicy {
        max_attempts: 2,
        initial_backoff: Duration::from_millis(5),
        max_backoff: Duration::from_millis(10),
    };

    sync_device_with_options(
        &store_a,
        &creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(10),
            sync_mode: Some(SyncMode::CloudOnly),
            retry_policy: bounded_retry,
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();

    // Persistent 403 faults must stop after max_attempts (2) instead of looping infinitely.
    s3.inner.lock().unwrap().force_403_next_gets = 10;
    let err_403 = sync_device_with_options(
        &store_b,
        &creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(10),
            sync_mode: Some(SyncMode::CloudOnly),
            retry_policy: bounded_retry,
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap_err();
    assert!(
        err_403.to_string().contains("403"),
        "unexpected err: {err_403}"
    );
    assert_eq!(s3.inner.lock().unwrap().get_count, 2);

    // Clear 403s, inject 1 corrupt GET + 1 clean GET -> recovers within max_attempts=2!
    {
        let mut st = s3.inner.lock().unwrap();
        st.force_403_next_gets = 0;
        st.get_count = 0;
        st.corrupt_next_gets = 1;
    }
    let recovered = sync_device_with_options(
        &store_b,
        &creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(10),
            sync_mode: Some(SyncMode::CloudOnly),
            retry_policy: bounded_retry,
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(recovered.downloaded_tracks, 1);
    assert_eq!(s3.inner.lock().unwrap().get_count, 2);
    assert!(lib_b.join("Chill").join("Drift.flac").exists());
    assert_eq!(s3.total_objects(), 0);
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn presign_rejects_tombstoned_tracks_and_restages_after_eviction(pool: PgPool) {
    let s3 = TestS3Double::new("lomus-test-ak");
    let s3_url = spawn_s3_double(s3.clone()).await;
    let mut cfg = test_r2_config(s3_url);
    // Large enough for one 9.9 KB sample.flac, small enough that sample.flac + sample.mp3 evict one.
    cfg.max_bucket_bytes = 10_000;
    let base_url = spawn_server(pool.clone(), Some(cfg)).await;

    let tmp = TempDir::new().unwrap();
    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    fs::create_dir_all(lib_a.join("Mix")).unwrap();
    fs::create_dir_all(&lib_b).unwrap();

    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let creds = MemoryCredentialStore::new();
    let discovery = MemoryDeviceDiscovery::new();

    let init_a = init_device(
        &store_a,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "linux-pc",
            platform: "linux",
            bootstrap_secret: "r2-secret",
            library_root: &lib_a,
        },
    )
    .await
    .unwrap();
    let init_b = init_device(
        &store_b,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "android-phone",
            platform: "android",
            bootstrap_secret: "r2-secret",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();

    fs::copy(
        fixture_path("sample.flac"),
        lib_a.join("Mix").join("One.flac"),
    )
    .unwrap();
    fs::copy(
        fixture_path("sample.mp3"),
        lib_a.join("Mix").join("Two.mp3"),
    )
    .unwrap();

    let retry_policy = TransferRetryPolicy {
        max_attempts: 2,
        initial_backoff: Duration::from_millis(5),
        max_backoff: Duration::from_millis(10),
    };

    // Inject 1 transient 403 on PUT -> core retries once and succeeds staging!
    s3.inner.lock().unwrap().force_403_next_puts = 1;
    let sum_a1 = sync_device_with_options(
        &store_a,
        &creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(10),
            sync_mode: Some(SyncMode::CloudOnly),
            retry_policy,
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(sum_a1.staged_blobs, 2);
    // Headroom cap (12 KB) evicted the first staged Track, leaving 1 object in R2.
    assert_eq!(s3.total_objects(), 1);

    // Tombstoned Track must be rejected by presign endpoints.
    let tracks_a = store_a.list_tracks().unwrap();
    let evicted_track = tracks_a
        .iter()
        .find(|t| !s3.contains("lomus-test", &format!("tracks/{}", t.track_id)))
        .unwrap();
    let kept_track = tracks_a
        .iter()
        .find(|t| t.track_id != evicted_track.track_id)
        .unwrap();

    sqlx::query("UPDATE tracks SET deleted_at = now(), deleted_by = $2 WHERE track_id = $1")
        .bind(kept_track.track_id)
        .bind(init_a.device_id)
        .execute(&pool)
        .await
        .unwrap();

    let http = reqwest::Client::new();
    let tomb_dl = http
        .post(format!("{base_url}/blobs/presign-download"))
        .bearer_auth(&init_b.bearer_token)
        .json(&PresignBlobRequest {
            blob_kind: BlobKind::Track,
            blob_id: kept_track.track_id.to_string(),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(tomb_dl.status(), StatusCode::CONFLICT);

    // Restore kept_track and run Device A sync -> re-stages evicted_track on demand!
    sqlx::query("UPDATE tracks SET deleted_at = NULL, deleted_by = NULL WHERE track_id = $1")
        .bind(kept_track.track_id)
        .execute(&pool)
        .await
        .unwrap();
    let sum_a2 = sync_device_with_options(
        &store_a,
        &creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(10),
            sync_mode: Some(SyncMode::CloudOnly),
            retry_policy,
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(sum_a2.staged_blobs, 1);
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn ttl_eviction_and_core_phase5_not_needed_clean_r2_objects(pool: PgPool) {
    let s3 = TestS3Double::new("lomus-test-ak");
    let s3_url = spawn_s3_double(s3.clone()).await;
    let mut cfg = test_r2_config(s3_url);
    cfg.evict_ttl_secs = 60;
    let base_url = spawn_server(pool.clone(), Some(cfg)).await;

    let tmp = TempDir::new().unwrap();
    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    fs::create_dir_all(lib_a.join("Mix")).unwrap();
    fs::create_dir_all(&lib_b).unwrap();

    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let creds = MemoryCredentialStore::new();
    let discovery = MemoryDeviceDiscovery::new();

    let init_a = init_device(
        &store_a,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "linux-pc",
            platform: "linux",
            bootstrap_secret: "r2-secret",
            library_root: &lib_a,
        },
    )
    .await
    .unwrap();
    let init_b = init_device(
        &store_b,
        &creds,
        InitOptions {
            server_url: &base_url,
            name: "android-phone",
            platform: "android",
            bootstrap_secret: "r2-secret",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();

    fs::copy(
        fixture_path("sample.flac"),
        lib_a.join("Mix").join("Stale.flac"),
    )
    .unwrap();
    let retry_policy = TransferRetryPolicy {
        max_attempts: 2,
        initial_backoff: Duration::from_millis(5),
        max_backoff: Duration::from_millis(10),
    };
    let sum_a = sync_device_with_options(
        &store_a,
        &creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(10),
            sync_mode: Some(SyncMode::CloudOnly),
            retry_policy,
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(sum_a.staged_blobs, 1);

    let track = store_a.list_tracks().unwrap().into_iter().next().unwrap();
    let key = format!("tracks/{}", track.track_id);
    assert!(s3.contains("lomus-test", &key));

    // Backdate staged_at past evict_ttl_secs (60s) -> presign-download sweeps TTL-expired object!
    sqlx::query(
        "UPDATE r2_staged_blobs SET staged_at = now() - interval '120 seconds' WHERE blob_id = $1",
    )
    .bind(track.track_id.to_string())
    .execute(&pool)
    .await
    .unwrap();

    let http = reqwest::Client::new();
    let expired_dl = http
        .post(format!("{base_url}/blobs/presign-download"))
        .bearer_auth(&init_b.bearer_token)
        .json(&PresignBlobRequest {
            blob_kind: BlobKind::Track,
            blob_id: track.track_id.to_string(),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(expired_dl.status(), StatusCode::NOT_FOUND);
    assert!(!s3.contains("lomus-test", &key));

    // Re-stage the Track on Device A, then tombstone its membership so Device B's Phase 5
    // autonomously emits `not_needed` via POST /blobs/ack and triggers immediate R2 deletion.
    let sum_a_restage = sync_device_with_options(
        &store_a,
        &creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(10),
            sync_mode: Some(SyncMode::CloudOnly),
            retry_policy,
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(sum_a_restage.staged_blobs, 1);
    assert!(s3.contains("lomus-test", &key));

    // Simulate a pulled Track Tombstone delta on Device B so Phase 5 autonomously emits
    // `not_needed` via POST /blobs/ack and triggers immediate R2 deletion.
    let mut tomb_track = track.clone();
    tomb_track.deleted_at = Some(Utc::now());
    tomb_track.deleted_by = Some(init_a.device_id);
    store_b
        .apply_deltas_and_advance_seq(
            &[CatalogDeltaEntry {
                seq: 10,
                entity_type: CatalogEntityType::Track,
                entity_id: tomb_track.track_id.to_string(),
                op: MutationOp::Tombstone,
                payload: serde_json::to_value(&tomb_track).unwrap(),
                origin_device_id: init_a.device_id,
                created_at: Utc::now(),
            }],
            10,
        )
        .unwrap();

    let sum_b = sync_device_with_options(
        &store_b,
        &creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(10),
            sync_mode: Some(SyncMode::CloudOnly),
            retry_policy,
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(sum_b.downloaded_tracks, 0);
    assert_eq!(sum_b.acked_blobs, 1);
    assert!(!s3.contains("lomus-test", &key));
}

struct RecordingDiscovery {
    inner: MemoryDeviceDiscovery,
    discover_calls: AtomicUsize,
}

impl RecordingDiscovery {
    fn new() -> Self {
        Self {
            inner: MemoryDeviceDiscovery::new(),
            discover_calls: AtomicUsize::new(0),
        }
    }

    fn calls(&self) -> usize {
        self.discover_calls.load(Ordering::SeqCst)
    }
}

impl DeviceDiscovery for RecordingDiscovery {
    fn register(
        &self,
        announcement: &DeviceAnnouncement,
    ) -> Result<Box<dyn DiscoveryRegistration>, CoreError> {
        self.inner.register(announcement)
    }

    fn discover(
        &self,
        local_device_id: Uuid,
        timeout: Duration,
    ) -> Result<Vec<DiscoveredDevice>, CoreError> {
        self.discover_calls.fetch_add(1, Ordering::SeqCst);
        self.inner.discover(local_device_id, timeout)
    }
}

struct SyncModeHarness {
    s3: TestS3Double,
    _tmp: TempDir,
    creds: MemoryCredentialStore,
    stores: Vec<LocalStore>,
    libs: Vec<PathBuf>,
    device_ids: Vec<Uuid>,
}

async fn setup_sync_mode_harness(pool: PgPool, device_specs: &[(&str, &str)]) -> SyncModeHarness {
    let s3 = TestS3Double::new("lomus-test-ak");
    let s3_url = spawn_s3_double(s3.clone()).await;
    let base_url = spawn_server(pool, Some(test_r2_config(s3_url))).await;

    let tmp = TempDir::new().unwrap();
    let creds = MemoryCredentialStore::new();
    let mut stores = Vec::with_capacity(device_specs.len());
    let mut libs = Vec::with_capacity(device_specs.len());
    let mut device_ids = Vec::with_capacity(device_specs.len());

    for (idx, (name, platform)) in device_specs.iter().enumerate() {
        let lib = tmp.path().join(format!("lib_{idx}"));
        fs::create_dir_all(&lib).unwrap();
        let store = LocalStore::open(tmp.path().join(format!("dev_{idx}.db"))).unwrap();
        let init = init_device(
            &store,
            &creds,
            InitOptions {
                server_url: &base_url,
                name,
                platform,
                bootstrap_secret: "r2-secret",
                library_root: &lib,
            },
        )
        .await
        .unwrap();
        assert_eq!(store.get_sync_mode().unwrap(), SyncMode::Auto);
        stores.push(store);
        libs.push(lib);
        device_ids.push(init.device_id);
    }

    SyncModeHarness {
        s3,
        _tmp: tmp,
        creds,
        stores,
        libs,
        device_ids,
    }
}

fn attach_sample_cover_art(store: &LocalStore, track_id: Uuid, title: &str) -> CoverArtData {
    let png = minimal_png_bytes();
    let art = CoverArtData {
        art_hash: hex::encode(Sha256::digest(&png)),
        mime_type: "image/png".to_string(),
        bytes: png,
    };
    update_track_tags(
        store,
        track_id,
        &[
            ("title", Some(title)),
            ("cover_art_hash", Some(&art.art_hash)),
        ],
        Some(&art),
        &RealFsOps,
    )
    .unwrap();
    art
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn auto_mode_prefers_lan_p2p_and_cleans_r2_on_lan_meet_before_cloud_download_finishes(
    pool: PgPool,
) {
    let h = setup_sync_mode_harness(
        pool.clone(),
        &[
            ("linux-pc", "linux"),
            ("windows-laptop", "windows"),
            ("android-phone", "android"),
        ],
    )
    .await;
    let (store_a, store_b, store_c) = (&h.stores[0], &h.stores[1], &h.stores[2]);
    let (lib_a, lib_b, lib_c) = (&h.libs[0], &h.libs[1], &h.libs[2]);
    let discovery = MemoryDeviceDiscovery::new();

    fs::create_dir_all(lib_a.join("Favorites")).unwrap();
    fs::copy(
        fixture_path("sample.flac"),
        lib_a.join("Favorites").join("LanMeet.flac"),
    )
    .unwrap();

    let single_attempt = TransferRetryPolicy {
        max_attempts: 1,
        initial_backoff: Duration::from_millis(5),
        max_backoff: Duration::from_millis(10),
    };

    let sum_a1 = sync_device_with_options(
        store_a,
        &h.creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(10),
            sync_mode: None,
            retry_policy: single_attempt,
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(sum_a1.staged_blobs, 1);

    let track = store_a.list_tracks().unwrap().into_iter().next().unwrap();
    attach_sample_cover_art(store_a, track.track_id, "LanMeet");

    // Device A syncs in persisted Auto mode while Devices B and C are offline -> stages Cover Art to R2.
    let sum_a = sync_device_with_options(
        store_a,
        &h.creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(10),
            sync_mode: None,
            retry_policy: single_attempt,
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(sum_a.sync_mode, SyncMode::Auto);
    assert_eq!(sum_a.staged_blobs, 1);
    assert_eq!(h.s3.total_objects(), 2);

    // Let 67-byte Cover Art complete from R2, then interrupt the Track GET at 128 bytes.
    {
        let mut st = h.s3.inner.lock().unwrap();
        st.drop_after_bytes = Some(128);
        st.drop_path_contains = Some("tracks/".to_string());
    }
    let err_b1 = sync_device_with_options(
        store_b,
        &h.creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(10),
            sync_mode: None,
            retry_policy: single_attempt,
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap_err();
    assert!(
        err_b1.to_string().contains("error")
            || err_b1.to_string().contains("truncated")
            || err_b1.to_string().contains("body"),
        "expected mid-stream R2 interruption, got: {err_b1}"
    );
    let part_path = lib_b
        .join(".lomus")
        .join("tmp")
        .join(format!("{}.part", track.stream_hash));
    assert!(part_path.is_file());
    assert_eq!(fs::metadata(&part_path).unwrap().len(), 128);
    assert_eq!(h.s3.total_objects(), 2);

    let r2_gets_before_lan = h.s3.inner.lock().unwrap().get_count;

    // Now Device A comes online on LAN before Device B's R2 Track download finishes.
    let session_a = start_serve_session(
        store_a,
        &h.creds,
        &discovery,
        ServeOptions {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            advertise_addr: None,
            enable_mdns: true,
            register_tailscale_fallback: false,
        },
    )
    .await
    .unwrap();

    // Device B syncs in Auto mode: switches to LAN P2P (Range resume from byte 128), makes ZERO R2 GETs,
    // and sends POST /blobs/ack. Device C is still pending, so R2 retains objects until Device C also acks.
    let sum_b2 = sync_device_with_options(
        store_b,
        &h.creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(100),
            sync_mode: None,
            retry_policy: single_attempt,
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(sum_b2.downloaded_tracks, 1);
    assert_eq!(sum_b2.resumed_downloads, 1);
    assert_eq!(sum_b2.acked_blobs, 1);
    assert_eq!(h.s3.inner.lock().unwrap().get_count, r2_gets_before_lan);
    assert_eq!(h.s3.total_objects(), 2);

    session_a.shutdown().await;

    // Device C meets Device B on LAN: prefers LAN P2P over R2, makes ZERO R2 GETs,
    // and triggers immediate R2 deletion of both Track and Cover Art via POST /blobs/ack.
    let session_b = start_serve_session(
        store_b,
        &h.creds,
        &discovery,
        ServeOptions {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            advertise_addr: None,
            enable_mdns: true,
            register_tailscale_fallback: false,
        },
    )
    .await
    .unwrap();

    let sum_c = sync_device_with_options(
        store_c,
        &h.creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(100),
            sync_mode: None,
            retry_policy: single_attempt,
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(sum_c.downloaded_cover_arts, 1);
    assert_eq!(sum_c.downloaded_tracks, 1);
    assert_eq!(sum_c.acked_blobs, 2);
    assert_eq!(h.s3.inner.lock().unwrap().get_count, r2_gets_before_lan);
    assert_eq!(h.s3.total_objects(), 0);
    assert_eq!(h.s3.delete_count(), 2);

    let track_blob_state: String =
        sqlx::query_scalar("SELECT blob_state FROM tracks WHERE track_id = $1")
            .bind(track.track_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(track_blob_state, "delivered");
    assert_eq!(
        inspect_audio_file(&lib_c.join("Favorites").join("LanMeet.flac"))
            .unwrap()
            .stream_hash,
        track.stream_hash
    );

    session_b.shutdown().await;
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn local_only_mode_syncs_catalog_immediately_skips_r2_and_transfers_on_lan_meet(
    pool: PgPool,
) {
    let h = setup_sync_mode_harness(
        pool,
        &[
            ("linux-pc", "linux"),
            ("android-phone", "android"),
            ("windows-laptop", "windows"),
        ],
    )
    .await;
    let (store_a, store_b) = (&h.stores[0], &h.stores[1]);
    let (lib_a, lib_b) = (&h.libs[0], &h.libs[1]);
    let discovery = MemoryDeviceDiscovery::new();

    store_a.set_sync_mode(SyncMode::LocalOnly).unwrap();
    store_b.set_sync_mode(SyncMode::LocalOnly).unwrap();

    fs::create_dir_all(lib_a.join("Mix")).unwrap();
    fs::copy(
        fixture_path("sample.mp3"),
        lib_a.join("Mix").join("LocalBeat.mp3"),
    )
    .unwrap();

    // Device A (persisted LocalOnly) publishes Catalog immediately while skipping R2 uploads.
    let sum_a = sync_device_with_options(
        store_a,
        &h.creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(10),
            sync_mode: None,
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(sum_a.sync_mode, SyncMode::LocalOnly);
    assert_eq!(sum_a.pushed_mutations, 3);
    assert_eq!(sum_a.staged_blobs, 0);
    assert_eq!(h.s3.put_count(), 0);
    assert_eq!(h.s3.total_objects(), 0);

    // Device B (persisted LocalOnly) pulls Catalog metadata immediately while Device A is offline.
    let sum_b1 = sync_device_with_options(
        store_b,
        &h.creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(10),
            sync_mode: None,
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(sum_b1.sync_mode, SyncMode::LocalOnly);
    assert_eq!(sum_b1.pulled_deltas, 3);
    assert_eq!(sum_b1.downloaded_tracks, 0);
    assert_eq!(store_b.list_tracks().unwrap().len(), 1);
    assert!(!lib_b.join("Mix").join("LocalBeat.mp3").exists());

    // Even if Device A temporarily overrides `--mode cloud-only` and stages to R2,
    // Device B in LocalOnly MUST still skip R2 downloads until Devices meet on LAN.
    sync_device_with_options(
        store_a,
        &h.creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(10),
            sync_mode: Some(SyncMode::CloudOnly),
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(h.s3.total_objects(), 1);

    let sum_b2 = sync_device_with_options(
        store_b,
        &h.creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(10),
            sync_mode: None,
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(sum_b2.downloaded_tracks, 0);
    assert_eq!(h.s3.inner.lock().unwrap().get_count, 0);

    // Once Device A serves on LAN, Device B downloads via LAN P2P (zero R2 GETs!).
    let session_a = start_serve_session(
        store_a,
        &h.creds,
        &discovery,
        ServeOptions {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            advertise_addr: None,
            enable_mdns: true,
            register_tailscale_fallback: false,
        },
    )
    .await
    .unwrap();

    let sum_b3 = sync_device_with_options(
        store_b,
        &h.creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(100),
            sync_mode: None,
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(sum_b3.downloaded_tracks, 1);
    assert_eq!(h.s3.inner.lock().unwrap().get_count, 0);
    assert!(lib_b.join("Mix").join("LocalBeat.mp3").is_file());

    session_a.shutdown().await;
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn cloud_only_mode_bypasses_lan_p2p_discovery_and_transfers_exclusively_via_r2(pool: PgPool) {
    let h = setup_sync_mode_harness(
        pool.clone(),
        &[("linux-pc", "linux"), ("android-phone", "android")],
    )
    .await;
    let (store_a, store_b) = (&h.stores[0], &h.stores[1]);
    let (lib_a, lib_b) = (&h.libs[0], &h.libs[1]);
    let discovery = RecordingDiscovery::new();

    store_a.set_sync_mode(SyncMode::CloudOnly).unwrap();
    store_b.set_sync_mode(SyncMode::CloudOnly).unwrap();

    fs::create_dir_all(lib_a.join("Cloud")).unwrap();
    fs::copy(
        fixture_path("sample.flac"),
        lib_a.join("Cloud").join("SkyOnly.flac"),
    )
    .unwrap();
    let sum_a1 = sync_device_with_options(
        store_a,
        &h.creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(10),
            sync_mode: None,
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(sum_a1.staged_blobs, 1);

    let track = store_a.list_tracks().unwrap().into_iter().next().unwrap();
    let art = attach_sample_cover_art(store_a, track.track_id, "SkyOnly");

    let sum_a = sync_device_with_options(
        store_a,
        &h.creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(10),
            sync_mode: None,
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(sum_a.sync_mode, SyncMode::CloudOnly);
    assert_eq!(sum_a.staged_blobs, 1);
    assert_eq!(h.s3.total_objects(), 2);

    // Start Device A's LAN P2P server AND corrupt its server-stored TLS fingerprint so any accidental
    // P2P attempt would fail TLS pinning — proving CloudOnly bypasses both mDNS discovery and p2p_addr.
    let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let p2p_addr = probe.local_addr().unwrap();
    drop(probe);
    let session_a = start_serve_session(
        store_a,
        &h.creds,
        &discovery,
        ServeOptions {
            bind_addr: p2p_addr,
            advertise_addr: Some(p2p_addr),
            enable_mdns: true,
            register_tailscale_fallback: false,
        },
    )
    .await
    .unwrap();
    sqlx::query("UPDATE devices SET tls_fingerprint = $2 WHERE device_id = $1")
        .bind(h.device_ids[0])
        .bind("f".repeat(64))
        .execute(&pool)
        .await
        .unwrap();

    let sum_b = sync_device_with_options(
        store_b,
        &h.creds,
        SyncOptions {
            fs_ops: &RealFsOps,
            discovery: &discovery,
            discovery_timeout: Duration::from_millis(50),
            sync_mode: None,
            ..SyncOptions::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(sum_b.sync_mode, SyncMode::CloudOnly);
    assert_eq!(discovery.calls(), 0);
    assert_eq!(sum_b.downloaded_cover_arts, 1);
    assert_eq!(sum_b.downloaded_tracks, 1);
    assert_eq!(sum_b.acked_blobs, 2);
    assert_eq!(h.s3.inner.lock().unwrap().get_count, 2);
    assert_eq!(h.s3.total_objects(), 0);
    assert_eq!(h.s3.delete_count(), 2);

    let dest = lib_b.join("Cloud").join("SkyOnly.flac");
    assert!(dest.is_file());
    let inspected = inspect_audio_file(&dest).unwrap();
    assert_eq!(inspected.stream_hash, track.stream_hash);
    assert_eq!(
        inspected
            .tags
            .cover_art
            .as_ref()
            .map(|c| c.art_hash.as_str()),
        Some(art.art_hash.as_str())
    );

    session_a.shutdown().await;
}
