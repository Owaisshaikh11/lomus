use super::tls::build_rustls_server_config;
use crate::credentials::TlsIdentity;
use crate::domain::BlobKind;
use crate::error::CoreError;
use crate::protocol::P2pHealthResponse;
use crate::store::LocalStore;
use bytes::Bytes;
use http::{HeaderMap, Method, Request, Response, StatusCode, header};
use http_body::{Body, Frame};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;
use uuid::Uuid;

/// Protocol version advertised on `GET /p2p/v1/health` and mDNS TXT records.
pub const P2P_PROTOCOL_VERSION: u32 = 1;

const STREAM_CHUNK_SIZE: usize = 64 * 1024;

/// Configuration for the LAN HTTPS P2P blob server.
#[derive(Debug, Clone)]
pub struct P2pServerConfig {
    pub bind_addr: SocketAddr,
    pub device_id: Uuid,
    pub library_root: PathBuf,
    pub identity: TlsIdentity,
}

/// Handle to a running LAN HTTPS P2P server.
pub struct P2pServerHandle {
    local_addr: SocketAddr,
    fingerprint: String,
    shutdown_tx: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl P2pServerHandle {
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    pub async fn shutdown(self) {
        let _ = self.shutdown_tx.send(true);
        let _ = self.task.await;
    }
}

/// Starts the `rustls`-encrypted LAN HTTPS listener serving `/p2p/v1/health` and
/// `/p2p/v1/blobs/{blob_kind}/{blob_id}` with `Accept-Ranges: bytes` and HTTP `Range` support.
pub async fn start_p2p_server(
    store: LocalStore,
    config: P2pServerConfig,
) -> Result<P2pServerHandle, CoreError> {
    let tls_config = build_rustls_server_config(&config.identity)?;
    let acceptor = TlsAcceptor::from(tls_config);
    let listener = TcpListener::bind(config.bind_addr).await?;
    let local_addr = listener.local_addr()?;
    let fingerprint = config.identity.fingerprint.clone();

    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    let state = Arc::new(P2pServerState {
        store,
        device_id: config.device_id,
        library_root: config.library_root,
        fingerprint: config.identity.fingerprint,
    });

    let task = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
                accept_res = listener.accept() => {
                    let Ok((stream, _peer_addr)) = accept_res else {
                        continue;
                    };
                    let acceptor = acceptor.clone();
                    let state = state.clone();
                    tokio::spawn(async move {
                        let Ok(tls_stream) = acceptor.accept(stream).await else {
                            return;
                        };
                        let io = TokioIo::new(tls_stream);
                        let svc = service_fn(move |req| {
                            let state = state.clone();
                            async move { handle_p2p_request(state, req).await }
                        });
                        let _ = http1::Builder::new().serve_connection(io, svc).await;
                    });
                }
            }
        }
    });

    Ok(P2pServerHandle {
        local_addr,
        fingerprint,
        shutdown_tx,
        task,
    })
}

struct P2pServerState {
    store: LocalStore,
    device_id: Uuid,
    library_root: PathBuf,
    fingerprint: String,
}

struct ChannelBody {
    rx: mpsc::Receiver<Result<Frame<Bytes>, io::Error>>,
}

impl ChannelBody {
    fn from_bytes(bytes: Bytes) -> Self {
        let (tx, rx) = mpsc::channel(1);
        if !bytes.is_empty() {
            let _ = tx.try_send(Ok(Frame::data(bytes)));
        }
        Self { rx }
    }

    fn empty() -> Self {
        let (_tx, rx) = mpsc::channel(1);
        Self { rx }
    }
}

impl Body for ChannelBody {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        self.rx.poll_recv(cx)
    }
}

fn json_response(status: StatusCode, body: &[u8]) -> Response<ChannelBody> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CONTENT_LENGTH, body.len())
        .body(ChannelBody::from_bytes(Bytes::copy_from_slice(body)))
        .expect("valid JSON response")
}

fn text_response(status: StatusCode, msg: &str) -> Response<ChannelBody> {
    let bytes = msg.as_bytes();
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(header::CONTENT_LENGTH, bytes.len())
        .body(ChannelBody::from_bytes(Bytes::copy_from_slice(bytes)))
        .expect("valid text response")
}

async fn handle_p2p_request(
    state: Arc<P2pServerState>,
    req: Request<Incoming>,
) -> Result<Response<ChannelBody>, hyper::Error> {
    if req.method() != Method::GET {
        return Ok(text_response(
            StatusCode::METHOD_NOT_ALLOWED,
            "method not allowed",
        ));
    }

    let path = req.uri().path();
    if path == "/p2p/v1/health" {
        let payload = P2pHealthResponse {
            status: "ok".to_string(),
            device_id: state.device_id,
            protocol_version: P2P_PROTOCOL_VERSION,
            tls_fingerprint: state.fingerprint.clone(),
        };
        let bytes = serde_json::to_vec(&payload).unwrap_or_default();
        return Ok(json_response(StatusCode::OK, &bytes));
    }

    if let Some(rest) = path.strip_prefix("/p2p/v1/blobs/")
        && let Some((kind_str, blob_id)) = rest.split_once('/')
        && !blob_id.is_empty()
        && !blob_id.contains('/')
    {
        return Ok(serve_blob(&state, kind_str, blob_id, req.headers()).await);
    }

    Ok(text_response(StatusCode::NOT_FOUND, "not found"))
}

async fn serve_blob(
    state: &P2pServerState,
    kind_str: &str,
    blob_id: &str,
    headers: &HeaderMap,
) -> Response<ChannelBody> {
    let Some(blob_kind) = BlobKind::parse(kind_str) else {
        return text_response(StatusCode::BAD_REQUEST, "invalid blob_kind");
    };

    let resolved = match blob_kind {
        BlobKind::Track => state
            .store
            .resolve_local_track_path(&state.library_root, blob_id),
        BlobKind::CoverArt => match state
            .store
            .resolve_local_cover_art_path(&state.library_root, blob_id)
        {
            Ok(Some(res)) => Ok(Some(res)),
            Ok(None) => {
                let store = state.store.clone();
                let root = state.library_root.clone();
                let art_hash = blob_id.to_string();
                let extracted = tokio::task::spawn_blocking(move || {
                    store.load_local_cover_art(&root, &art_hash)
                })
                .await
                .map_err(|e| io::Error::other(e.to_string()));
                return match extracted {
                    Ok(Ok(Some(art))) => {
                        serve_bytes_response(Bytes::from(art.bytes), &art.mime_type, headers)
                    }
                    Ok(Ok(None)) => text_response(StatusCode::NOT_FOUND, "blob not found"),
                    Ok(Err(err)) => {
                        tracing::warn!(error = %err, blob_id, "failed extracting embedded cover art");
                        text_response(StatusCode::INTERNAL_SERVER_ERROR, "internal error")
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, blob_id, "cover art extraction task failed");
                        text_response(StatusCode::INTERNAL_SERVER_ERROR, "internal error")
                    }
                };
            }
            Err(err) => Err(err),
        },
    };

    let (file_path, content_type) = match resolved {
        Ok(Some((path, meta))) => {
            let ct = match blob_kind {
                BlobKind::Track => track_content_type(&meta),
                BlobKind::CoverArt => meta,
            };
            (path, ct)
        }
        Ok(None) => return text_response(StatusCode::NOT_FOUND, "blob not found"),
        Err(err) => {
            tracing::warn!(error = %err, blob_id, "failed resolving local blob path");
            return text_response(StatusCode::INTERNAL_SERVER_ERROR, "internal error");
        }
    };

    let mut file = match File::open(&file_path).await {
        Ok(f) => f,
        Err(_) => return text_response(StatusCode::NOT_FOUND, "blob file missing"),
    };
    let total_len = match file.metadata().await {
        Ok(m) => m.len(),
        Err(_) => return text_response(StatusCode::INTERNAL_SERVER_ERROR, "stat failed"),
    };

    let range_header = headers.get(header::RANGE).and_then(|v| v.to_str().ok());

    let (status, start, end) = match range_header {
        None => {
            if total_len == 0 {
                return Response::builder()
                    .status(StatusCode::OK)
                    .header(header::ACCEPT_RANGES, "bytes")
                    .header(header::CONTENT_TYPE, &content_type)
                    .header(header::CONTENT_LENGTH, 0)
                    .body(ChannelBody::empty())
                    .expect("valid empty response");
            }
            (StatusCode::OK, 0, total_len - 1)
        }
        Some(raw) => match parse_http_range(raw, total_len) {
            Some((s, e)) => (StatusCode::PARTIAL_CONTENT, s, e),
            None => {
                return Response::builder()
                    .status(StatusCode::RANGE_NOT_SATISFIABLE)
                    .header(header::ACCEPT_RANGES, "bytes")
                    .header(header::CONTENT_RANGE, format!("bytes */{total_len}"))
                    .header(header::CONTENT_LENGTH, 0)
                    .body(ChannelBody::empty())
                    .expect("valid 416 response");
            }
        },
    };

    if start > 0 && file.seek(io::SeekFrom::Start(start)).await.is_err() {
        return text_response(StatusCode::INTERNAL_SERVER_ERROR, "seek failed");
    }

    let content_len = end - start + 1;
    let (tx, rx) = mpsc::channel(4);
    tokio::spawn(async move {
        let mut remaining = content_len;
        let mut buf = vec![0u8; STREAM_CHUNK_SIZE];
        while remaining > 0 {
            let to_read = (remaining as usize).min(buf.len());
            match file.read(&mut buf[..to_read]).await {
                Ok(0) => break,
                Ok(n) => {
                    remaining -= n as u64;
                    if tx
                        .send(Ok(Frame::data(Bytes::copy_from_slice(&buf[..n]))))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Err(err) => {
                    let _ = tx.send(Err(err)).await;
                    break;
                }
            }
        }
    });

    let mut builder = Response::builder()
        .status(status)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_TYPE, &content_type)
        .header(header::CONTENT_LENGTH, content_len);
    if status == StatusCode::PARTIAL_CONTENT {
        builder = builder.header(
            header::CONTENT_RANGE,
            format!("bytes {start}-{end}/{total_len}"),
        );
    }
    builder
        .body(ChannelBody { rx })
        .expect("valid blob response")
}

fn serve_bytes_response(
    bytes: Bytes,
    content_type: &str,
    headers: &HeaderMap,
) -> Response<ChannelBody> {
    let total_len = bytes.len() as u64;
    let range_header = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let (status, start, end) = match range_header {
        None => {
            if total_len == 0 {
                return Response::builder()
                    .status(StatusCode::OK)
                    .header(header::ACCEPT_RANGES, "bytes")
                    .header(header::CONTENT_TYPE, content_type)
                    .header(header::CONTENT_LENGTH, 0)
                    .body(ChannelBody::empty())
                    .expect("valid empty response");
            }
            (StatusCode::OK, 0, total_len - 1)
        }
        Some(raw) => match parse_http_range(raw, total_len) {
            Some((s, e)) => (StatusCode::PARTIAL_CONTENT, s, e),
            None => {
                return Response::builder()
                    .status(StatusCode::RANGE_NOT_SATISFIABLE)
                    .header(header::ACCEPT_RANGES, "bytes")
                    .header(header::CONTENT_RANGE, format!("bytes */{total_len}"))
                    .header(header::CONTENT_LENGTH, 0)
                    .body(ChannelBody::empty())
                    .expect("valid 416 response");
            }
        },
    };
    let slice = bytes.slice(start as usize..=end as usize);
    let content_len = slice.len() as u64;
    let mut builder = Response::builder()
        .status(status)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONTENT_LENGTH, content_len);
    if status == StatusCode::PARTIAL_CONTENT {
        builder = builder.header(
            header::CONTENT_RANGE,
            format!("bytes {start}-{end}/{total_len}"),
        );
    }
    builder
        .body(ChannelBody::from_bytes(slice))
        .expect("valid cover art response")
}

fn track_content_type(codec: &str) -> String {
    match codec {
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "opus" => "audio/opus",
        "ogg" => "audio/ogg",
        "aac" => "audio/aac",
        "alac" => "audio/mp4",
        _ => "application/octet-stream",
    }
    .to_string()
}

/// Parses an HTTP `Range: bytes=...` header against `total_len`, returning inclusive `(start, end)`.
pub fn parse_http_range(header_value: &str, total_len: u64) -> Option<(u64, u64)> {
    if total_len == 0 {
        return None;
    }
    let spec = header_value.trim().strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    let (start_str, end_str) = spec.split_once('-')?;
    if start_str.is_empty() {
        let suffix: u64 = end_str.trim().parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = total_len.saturating_sub(suffix);
        return Some((start, total_len - 1));
    }

    let start: u64 = start_str.trim().parse().ok()?;
    if start >= total_len {
        return None;
    }
    let end = if end_str.trim().is_empty() {
        total_len - 1
    } else {
        let parsed_end: u64 = end_str.trim().parse().ok()?;
        if parsed_end < start {
            return None;
        }
        parsed_end.min(total_len - 1)
    };
    Some((start, end))
}

/// Resolves a remote **Device** base URL (`https://<ip>:<port>`) from a [`SocketAddr`].
pub fn device_https_base_url(addr: SocketAddr) -> String {
    match addr {
        SocketAddr::V4(v4) => format!("https://{v4}"),
        SocketAddr::V6(v6) => format!("https://{v6}"),
    }
}
