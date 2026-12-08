use crate::credentials::{CredentialStore, TlsIdentity};
use crate::domain::BlobKind;
use crate::error::CoreError;
use crate::protocol::{P2pHealthResponse, UpdateDeviceEndpointRequest};
use crate::store::LocalStore;
use bytes::Bytes;
use http::{HeaderMap, Method, Request, Response, StatusCode, header};
use http_body::{Body, Frame};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use rcgen::{CertificateParams, KeyPair};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::{DigitallySignedStruct, SignatureScheme};
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;
use uuid::Uuid;

/// DNS-SD service type used by Lomus LAN P2P discovery.
pub const LOMUS_MDNS_SERVICE_TYPE: &str = "_lomus._tcp.local.";

/// Protocol version advertised on `GET /p2p/v1/health` and mDNS TXT records.
pub const P2P_PROTOCOL_VERSION: u32 = 1;

const STREAM_CHUNK_SIZE: usize = 64 * 1024;

/// Source through which a peer **Device** endpoint was learned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeerSource {
    Mdns,
    Tailscale,
    Static,
}

/// Reachable LAN or Tailscale endpoint for a peer **Device**.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredPeer {
    pub device_id: Uuid,
    pub addr: SocketAddr,
    pub tls_fingerprint: Option<String>,
    pub source: PeerSource,
}

/// Service advertisement parameters passed to [`PeerDiscovery::register`].
#[derive(Debug, Clone)]
pub struct PeerAnnouncement {
    pub device_id: Uuid,
    pub device_name: String,
    pub port: u16,
    pub tls_fingerprint: String,
    pub bind_ip: Option<IpAddr>,
}

/// Handle returned by [`PeerDiscovery::register`] that withdraws the advertisement on drop.
pub trait DiscoveryRegistration: Send + Sync {
    fn unregister(&self) -> Result<(), CoreError>;
}

/// Platform-abstract peer discovery boundary (`mdns-sd` on desktop, `NsdManager` on Android,
/// or in-memory mock in deterministic tests).
pub trait PeerDiscovery: Send + Sync {
    fn register(
        &self,
        announcement: &PeerAnnouncement,
    ) -> Result<Box<dyn DiscoveryRegistration>, CoreError>;

    fn discover(
        &self,
        self_device_id: Uuid,
        timeout: Duration,
    ) -> Result<Vec<DiscoveredPeer>, CoreError>;
}

/// Computes the lowercase hex SHA-256 fingerprint of a DER-encoded X.509 certificate.
pub fn cert_sha256_fingerprint(cert_der: &[u8]) -> String {
    hex::encode(Sha256::digest(cert_der))
}

/// Generates a fresh self-signed TLS keypair and SHA-256 certificate fingerprint for a **Device**.
pub fn generate_tls_identity(device_name: &str) -> Result<TlsIdentity, CoreError> {
    let sanitized_host: String = device_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let host_label = sanitized_host.trim_matches('-');
    let local_dns = if host_label.is_empty() {
        "lomus-device.local".to_string()
    } else {
        format!("{host_label}.local")
    };

    let mut sans = vec![
        "localhost".to_string(),
        "127.0.0.1".to_string(),
        "::1".to_string(),
        "lomus.local".to_string(),
        local_dns,
    ];
    if let Some(ts_ip) = detect_tailscale_ip() {
        sans.push(ts_ip.to_string());
    }

    let params = CertificateParams::new(sans)
        .map_err(|err| CoreError::Tls(format!("invalid certificate SANs: {err}")))?;
    let key_pair = KeyPair::generate()
        .map_err(|err| CoreError::Tls(format!("failed to generate TLS keypair: {err}")))?;
    let cert = params
        .self_signed(&key_pair)
        .map_err(|err| CoreError::Tls(format!("failed to self-sign certificate: {err}")))?;

    let fingerprint = cert_sha256_fingerprint(cert.der().as_ref());
    Ok(TlsIdentity {
        cert_pem: cert.pem(),
        key_pem: key_pair.serialize_pem(),
        fingerprint,
    })
}

/// Loads an existing [`TlsIdentity`] from `credentials` or generates and persists a new one.
pub fn ensure_tls_identity(
    credentials: &dyn CredentialStore,
    device_id: Uuid,
    device_name: &str,
) -> Result<TlsIdentity, CoreError> {
    if let Some(existing) = credentials.load_tls_identity(device_id)? {
        return Ok(existing);
    }
    let identity = generate_tls_identity(device_name)?;
    credentials.save_tls_identity(device_id, &identity)?;
    Ok(identity)
}

#[allow(deprecated)]
fn ring_provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Builds a `rustls::ServerConfig` from a **Device**'s [`TlsIdentity`].
pub fn build_rustls_server_config(
    identity: &TlsIdentity,
) -> Result<Arc<rustls::ServerConfig>, CoreError> {
    let certs: Vec<CertificateDer<'static>> =
        CertificateDer::pem_slice_iter(identity.cert_pem.as_bytes())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|err| {
                CoreError::Tls(format!("failed to parse device certificate PEM: {err}"))
            })?;
    if certs.is_empty() {
        return Err(CoreError::Tls(
            "device certificate PEM contained no certificates".to_string(),
        ));
    }
    let key = PrivateKeyDer::from_pem_slice(identity.key_pem.as_bytes())
        .map_err(|err| CoreError::Tls(format!("failed to parse device private key PEM: {err}")))?;

    let provider = ring_provider();
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|err| CoreError::Tls(format!("TLS protocol config error: {err}")))?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|err| CoreError::Tls(format!("invalid TLS server keypair: {err}")))?;

    Ok(Arc::new(config))
}

#[derive(Debug)]
struct PinnedFingerprintVerifier {
    expected_fingerprint: String,
    provider: Arc<CryptoProvider>,
}

impl PinnedFingerprintVerifier {
    fn new(expected_fingerprint: &str) -> Self {
        Self {
            expected_fingerprint: expected_fingerprint.trim().to_ascii_lowercase(),
            provider: ring_provider(),
        }
    }
}

impl ServerCertVerifier for PinnedFingerprintVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let actual = cert_sha256_fingerprint(end_entity.as_ref());
        let matches = actual.len() == self.expected_fingerprint.len()
            && bool::from(
                actual
                    .as_bytes()
                    .ct_eq(self.expected_fingerprint.as_bytes()),
            );
        if matches {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::ApplicationVerificationFailure,
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Builds a `reqwest::Client` that strictly pins the peer's SHA-256 `tls_fingerprint`.
pub fn build_pinned_https_client(expected_fingerprint: &str) -> Result<reqwest::Client, CoreError> {
    let provider = ring_provider();
    let client_config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|err| CoreError::Tls(format!("TLS client protocol error: {err}")))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedFingerprintVerifier::new(
            expected_fingerprint,
        )))
        .with_no_client_auth();

    reqwest::Client::builder()
        .use_preconfigured_tls(client_config)
        .build()
        .map_err(CoreError::from)
}

/// Returns `true` if `ip` falls inside Tailscale's CGNAT (`100.64.0.0/10`) or ULA (`fd7a:115c:a1e0::/48`) range.
pub fn is_tailscale_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => (u32::from(v4) & 0xffc0_0000) == 0x6440_0000,
        IpAddr::V6(v6) => {
            let segs = v6.segments();
            segs[0] == 0xfd7a && segs[1] == 0x115c && segs[2] == 0xa1e0
        }
    }
}

/// Scans local network interfaces for an active Tailscale IPv4 (preferred) or IPv6 address.
pub fn detect_tailscale_ip() -> Option<IpAddr> {
    let ifaces = if_addrs::get_if_addrs().ok()?;
    let mut v6_candidate = None;
    for iface in ifaces {
        let ip = iface.ip();
        if is_tailscale_ip(ip) {
            if ip.is_ipv4() {
                return Some(ip);
            }
            if v6_candidate.is_none() {
                v6_candidate = Some(ip);
            }
        }
    }
    v6_candidate
}

/// Picks the best non-loopback local IPv4 address for advertising P2P reachability.
pub fn detect_lan_ipv4() -> Option<IpAddr> {
    let ifaces = if_addrs::get_if_addrs().ok()?;
    for iface in ifaces {
        let ip = iface.ip();
        if let IpAddr::V4(v4) = ip
            && !v4.is_loopback()
            && !v4.is_link_local()
            && !is_tailscale_ip(ip)
        {
            return Some(ip);
        }
    }
    None
}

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
        BlobKind::CoverArt => state
            .store
            .resolve_local_cover_art_path(&state.library_root, blob_id),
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

/// `mdns-sd`-backed [`PeerDiscovery`] advertising and browsing `_lomus._tcp.local.`.
#[derive(Debug, Default, Clone)]
pub struct MdnsPeerDiscovery;

struct MdnsRegistrationGuard {
    daemon: ServiceDaemon,
    fullname: String,
}

impl DiscoveryRegistration for MdnsRegistrationGuard {
    fn unregister(&self) -> Result<(), CoreError> {
        if let Ok(rx) = self.daemon.unregister(&self.fullname) {
            let _ = rx.recv_timeout(Duration::from_millis(500));
        }
        let _ = self.daemon.shutdown();
        Ok(())
    }
}

impl Drop for MdnsRegistrationGuard {
    fn drop(&mut self) {
        let _ = self.unregister();
    }
}

impl PeerDiscovery for MdnsPeerDiscovery {
    fn register(
        &self,
        announcement: &PeerAnnouncement,
    ) -> Result<Box<dyn DiscoveryRegistration>, CoreError> {
        let daemon = ServiceDaemon::new()
            .map_err(|err| CoreError::Discovery(format!("failed starting mDNS daemon: {err}")))?;

        let short_id = announcement.device_id.simple().to_string();
        let instance_name = format!(
            "lomus-{}-{}",
            announcement
                .device_name
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
                .take(16)
                .collect::<String>(),
            &short_id[..8]
        );
        let host_name = format!("lomus-{}.local.", &short_id[..8]);
        let device_id_str = announcement.device_id.to_string();
        let proto_str = P2P_PROTOCOL_VERSION.to_string();
        let properties = [
            ("device_id", device_id_str.as_str()),
            ("proto", proto_str.as_str()),
            ("tls_fp", announcement.tls_fingerprint.as_str()),
        ];

        let ip_str = announcement
            .bind_ip
            .filter(|ip| !ip.is_unspecified())
            .or_else(detect_lan_ipv4)
            .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
            .to_string();

        let mut service = ServiceInfo::new(
            LOMUS_MDNS_SERVICE_TYPE,
            &instance_name,
            &host_name,
            ip_str.as_str(),
            announcement.port,
            &properties[..],
        )
        .map_err(|err| CoreError::Discovery(format!("invalid mDNS service info: {err}")))?;

        if announcement.bind_ip.is_none() {
            service = service.enable_addr_auto();
        }

        let fullname = service.get_fullname().to_string();
        daemon
            .register(service)
            .map_err(|err| CoreError::Discovery(format!("mDNS register failed: {err}")))?;

        Ok(Box::new(MdnsRegistrationGuard { daemon, fullname }))
    }

    fn discover(
        &self,
        self_device_id: Uuid,
        timeout: Duration,
    ) -> Result<Vec<DiscoveredPeer>, CoreError> {
        let daemon = ServiceDaemon::new()
            .map_err(|err| CoreError::Discovery(format!("failed starting mDNS daemon: {err}")))?;
        let receiver = daemon
            .browse(LOMUS_MDNS_SERVICE_TYPE)
            .map_err(|err| CoreError::Discovery(format!("mDNS browse failed: {err}")))?;

        let deadline = Instant::now() + timeout;
        let mut peers: HashMap<Uuid, DiscoveredPeer> = HashMap::new();

        while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            if remaining.is_zero() {
                break;
            }
            match receiver.recv_timeout(remaining) {
                Ok(ServiceEvent::ServiceResolved(resolved)) => {
                    let Some(dev_str) = resolved.get_property_val_str("device_id") else {
                        continue;
                    };
                    let Ok(device_id) = Uuid::parse_str(dev_str) else {
                        continue;
                    };
                    if device_id == self_device_id {
                        continue;
                    }
                    let ip = select_best_mdns_ip(resolved.get_addresses());
                    if let Some(ip_addr) = ip {
                        let tls_fingerprint =
                            resolved.get_property_val_str("tls_fp").map(str::to_string);
                        peers.insert(
                            device_id,
                            DiscoveredPeer {
                                device_id,
                                addr: SocketAddr::new(ip_addr, resolved.get_port()),
                                tls_fingerprint,
                                source: PeerSource::Mdns,
                            },
                        );
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }

        let _ = daemon.stop_browse(LOMUS_MDNS_SERVICE_TYPE);
        let _ = daemon.shutdown();
        Ok(peers.into_values().collect())
    }
}

fn select_best_mdns_ip(addrs: &std::collections::HashSet<mdns_sd::ScopedIp>) -> Option<IpAddr> {
    let mut fallback_v6 = None;
    let mut loopback = None;
    for scoped in addrs {
        let ip = scoped.to_ip_addr();
        if ip.is_loopback() {
            loopback.get_or_insert(ip);
            continue;
        }
        if ip.is_ipv4() {
            return Some(ip);
        }
        fallback_v6.get_or_insert(ip);
    }
    fallback_v6.or(loopback)
}

/// In-memory [`PeerDiscovery`] implementation for deterministic integration tests.
#[derive(Debug, Default, Clone)]
pub struct MemoryPeerDiscovery {
    peers: Arc<Mutex<HashMap<Uuid, DiscoveredPeer>>>,
}

impl MemoryPeerDiscovery {
    pub fn new() -> Self {
        Self::default()
    }
}

struct MemoryRegistrationGuard {
    device_id: Uuid,
    peers: Arc<Mutex<HashMap<Uuid, DiscoveredPeer>>>,
}

impl DiscoveryRegistration for MemoryRegistrationGuard {
    fn unregister(&self) -> Result<(), CoreError> {
        let mut guard = self.peers.lock().expect("memory discovery mutex poisoned");
        guard.remove(&self.device_id);
        Ok(())
    }
}

impl Drop for MemoryRegistrationGuard {
    fn drop(&mut self) {
        let _ = self.unregister();
    }
}

impl PeerDiscovery for MemoryPeerDiscovery {
    fn register(
        &self,
        announcement: &PeerAnnouncement,
    ) -> Result<Box<dyn DiscoveryRegistration>, CoreError> {
        let ip = announcement
            .bind_ip
            .filter(|ip| !ip.is_unspecified())
            .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
        let peer = DiscoveredPeer {
            device_id: announcement.device_id,
            addr: SocketAddr::new(ip, announcement.port),
            tls_fingerprint: Some(announcement.tls_fingerprint.clone()),
            source: PeerSource::Static,
        };
        let mut guard = self.peers.lock().expect("memory discovery mutex poisoned");
        guard.insert(announcement.device_id, peer);
        Ok(Box::new(MemoryRegistrationGuard {
            device_id: announcement.device_id,
            peers: self.peers.clone(),
        }))
    }

    fn discover(
        &self,
        self_device_id: Uuid,
        _timeout: Duration,
    ) -> Result<Vec<DiscoveredPeer>, CoreError> {
        let guard = self.peers.lock().expect("memory discovery mutex poisoned");
        Ok(guard
            .values()
            .filter(|p| p.device_id != self_device_id)
            .cloned()
            .collect())
    }
}

/// Resolves a peer base URL (`https://<ip>:<port>`) from a [`SocketAddr`].
pub fn peer_https_base_url(addr: SocketAddr) -> String {
    match addr {
        SocketAddr::V4(v4) => format!("https://{v4}"),
        SocketAddr::V6(v6) => format!("https://{v6}"),
    }
}

/// Options for [`start_serve_session`] (`lomus serve`).
#[derive(Debug, Clone)]
pub struct ServeOptions {
    pub bind_addr: SocketAddr,
    pub advertise_addr: Option<SocketAddr>,
    pub enable_mdns: bool,
    pub register_tailscale_fallback: bool,
}

impl Default for ServeOptions {
    fn default() -> Self {
        Self {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0),
            advertise_addr: None,
            enable_mdns: true,
            register_tailscale_fallback: true,
        }
    }
}

/// Running trigger-first LAN P2P serve session combining the HTTPS listener,
/// discovery registration, and optional Tailscale endpoint advertisement.
pub struct ServeSession {
    pub local_addr: SocketAddr,
    pub fingerprint: String,
    pub advertised_p2p_addr: Option<String>,
    server: P2pServerHandle,
    registration: Option<Box<dyn DiscoveryRegistration>>,
    server_url: String,
    token: String,
}

impl ServeSession {
    /// Gracefully stops the discovery advertisement, HTTPS listener, and clears `p2p_addr`.
    pub async fn shutdown(self) {
        drop(self.registration);
        self.server.shutdown().await;
        if self.advertised_p2p_addr.is_some() {
            let client = reqwest::Client::new();
            let _ = client
                .post(format!("{}/devices/endpoint", self.server_url))
                .bearer_auth(&self.token)
                .json(&UpdateDeviceEndpointRequest {
                    tls_fingerprint: None,
                    p2p_addr: None,
                    clear_p2p_addr: true,
                })
                .send()
                .await;
        }
    }
}

/// Starts a trigger-first LAN P2P serve session (`lomus serve`).
pub async fn start_serve_session(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    discovery: &dyn PeerDiscovery,
    opts: ServeOptions,
) -> Result<ServeSession, CoreError> {
    let device_id = store.get_device_id()?.ok_or(CoreError::NotInitialized)?;
    let server_url = store.get_server_url()?.ok_or(CoreError::NotInitialized)?;
    let library_root = store.get_library_root()?.ok_or(CoreError::NotInitialized)?;
    let token = credentials
        .load_token(device_id)?
        .ok_or(CoreError::NotInitialized)?;

    let device_label = device_id.simple().to_string();
    let identity = ensure_tls_identity(credentials, device_id, &device_label)?;

    let server = start_p2p_server(
        store.clone(),
        P2pServerConfig {
            bind_addr: opts.bind_addr,
            device_id,
            library_root,
            identity: identity.clone(),
        },
    )
    .await?;

    let local_addr = server.local_addr();
    let advertised_p2p_addr = opts.advertise_addr.map(|a| a.to_string()).or_else(|| {
        if opts.register_tailscale_fallback {
            detect_tailscale_ip().map(|ip| SocketAddr::new(ip, local_addr.port()).to_string())
        } else {
            None
        }
    });

    let client = reqwest::Client::new();
    let endpoint_resp = client
        .post(format!("{server_url}/devices/endpoint"))
        .bearer_auth(&token)
        .json(&UpdateDeviceEndpointRequest {
            tls_fingerprint: Some(identity.fingerprint.clone()),
            p2p_addr: advertised_p2p_addr.clone(),
            clear_p2p_addr: false,
        })
        .send()
        .await?;
    if !endpoint_resp.status().is_success() {
        let status = endpoint_resp.status().as_u16();
        let body = endpoint_resp.text().await.unwrap_or_default();
        server.shutdown().await;
        return Err(CoreError::ServerError { status, body });
    }

    let registration = if opts.enable_mdns {
        let bind_ip = if !local_addr.ip().is_unspecified() {
            Some(local_addr.ip())
        } else {
            None
        };
        Some(discovery.register(&PeerAnnouncement {
            device_id,
            device_name: device_label,
            port: local_addr.port(),
            tls_fingerprint: identity.fingerprint.clone(),
            bind_ip,
        })?)
    } else {
        None
    };

    Ok(ServeSession {
        local_addr,
        fingerprint: identity.fingerprint,
        advertised_p2p_addr,
        server,
        registration,
        server_url,
        token,
    })
}
