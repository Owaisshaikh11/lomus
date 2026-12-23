//! Shared mock release server, archive builders, and option helpers for `cli_update` tests.

use axum::Router;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::get;
use flate2::Compression;
use flate2::write::GzEncoder;
use lomus_cli::update::{ManifestAsset, ReleaseManifest, UpdateOptions, UpdatePrinter};
use semver::Version;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tar::{Builder, Header};
use tempfile::TempDir;
use tokio::net::TcpListener;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

pub const TEST_TARGET: &str = "x86_64-unknown-linux-musl";

#[derive(Clone)]
pub struct MockReleaseState {
    pub manifest_hits: Arc<AtomicUsize>,
    pub archive_hits: Arc<AtomicUsize>,
    pub manifest_status: StatusCode,
    pub manifest_content_type: String,
    pub manifest_body: String,
    pub sums_body: String,
    pub archive_bytes: Vec<u8>,
}

impl MockReleaseState {
    pub fn json(manifest: &ReleaseManifest, sums_body: String, archive_bytes: Vec<u8>) -> Self {
        Self {
            manifest_hits: Arc::new(AtomicUsize::new(0)),
            archive_hits: Arc::new(AtomicUsize::new(0)),
            manifest_status: StatusCode::OK,
            manifest_content_type: "application/json".to_string(),
            manifest_body: serde_json::to_string(manifest).expect("serialize manifest"),
            sums_body,
            archive_bytes,
        }
    }
}

pub async fn spawn_mock_server(state: MockReleaseState) -> (String, MockReleaseState) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock server");
    let addr = listener.local_addr().expect("local addr");
    let st = state.clone();

    let app = Router::new()
        .route(
            "/release-manifest.json",
            get(|State(s): State<MockReleaseState>| async move {
                s.manifest_hits.fetch_add(1, Ordering::SeqCst);
                (
                    s.manifest_status,
                    [(header::CONTENT_TYPE, s.manifest_content_type)],
                    s.manifest_body,
                )
                    .into_response()
            }),
        )
        .route(
            "/SHA256SUMS.txt",
            get(|State(s): State<MockReleaseState>| async move {
                (
                    StatusCode::OK,
                    [(header::CONTENT_TYPE, "text/plain")],
                    s.sums_body,
                )
                    .into_response()
            }),
        )
        .route(
            "/{filename}",
            get(|State(s): State<MockReleaseState>| async move {
                s.archive_hits.fetch_add(1, Ordering::SeqCst);
                (
                    StatusCode::OK,
                    [(header::CONTENT_TYPE, "application/octet-stream")],
                    s.archive_bytes,
                )
                    .into_response()
            }),
        )
        .with_state(st);

    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("serve mock");
    });

    (format!("http://{addr}"), state)
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub fn make_raw_traversal_tar_gz(entry_name: &str, data: &[u8]) -> Vec<u8> {
    // Write a raw tar header directly because `tar::Builder::append_data` blocks `..`.
    let mut tar_bytes = Vec::new();
    let mut header = [0u8; 512];
    header[..entry_name.len()].copy_from_slice(entry_name.as_bytes());
    header[100..108].copy_from_slice(b"0000755\0");
    header[108..116].copy_from_slice(b"0000000\0");
    header[116..124].copy_from_slice(b"0000000\0");
    let size_oct = format!("{:011o}\0", data.len());
    header[124..136].copy_from_slice(size_oct.as_bytes());
    header[136..148].copy_from_slice(b"00000000000\0");
    header[148..156].copy_from_slice(b"        ");
    header[156] = b'0';
    header[257..263].copy_from_slice(b"ustar\0");
    header[263..265].copy_from_slice(b"00");
    let csum: u32 = header.iter().map(|&b| b as u32).sum();
    let csum_oct = format!("{csum:06o}\0 ");
    header[148..156].copy_from_slice(csum_oct.as_bytes());
    tar_bytes.extend_from_slice(&header);
    tar_bytes.extend_from_slice(data);
    let pad = (512 - (data.len() % 512)) % 512;
    tar_bytes.resize(tar_bytes.len() + pad, 0);
    tar_bytes.resize(tar_bytes.len() + 1024, 0);

    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    enc.write_all(&tar_bytes).expect("gzip raw tar");
    enc.finish().expect("finish gzip")
}

pub fn make_tar_gz(entries: &[(&str, &[u8], u32, bool)]) -> Vec<u8> {
    let buf = Vec::new();
    let enc = GzEncoder::new(buf, Compression::default());
    let mut tar = Builder::new(enc);
    for &(name, data, mode, is_symlink) in entries {
        let mut header = Header::new_gnu();
        header.set_mode(mode);
        if is_symlink {
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_size(0);
            tar.append_link(&mut header, name, "/bin/sh")
                .expect("append symlink");
        } else {
            header.set_entry_type(tar::EntryType::Regular);
            header.set_size(data.len() as u64);
            tar.append_data(&mut header, name, data)
                .expect("append file");
        }
    }
    let enc = tar.into_inner().expect("finish tar");
    enc.finish().expect("finish gzip")
}

pub fn make_zip(entries: &[(&str, &[u8], Option<u32>)]) -> Vec<u8> {
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut cursor);
        for &(name, data, unix_mode) in entries {
            let mut opts = SimpleFileOptions::default();
            if let Some(mode) = unix_mode {
                opts = opts.unix_permissions(mode);
            }
            if unix_mode.is_some_and(|m| (m & 0o170000) == 0o120000) {
                zip.add_symlink(name, String::from_utf8_lossy(data), opts)
                    .expect("add zip symlink");
            } else {
                zip.start_file(name, opts).expect("start zip entry");
                zip.write_all(data).expect("write zip entry");
            }
        }
        zip.finish().expect("finish zip");
    }
    cursor.into_inner()
}

pub fn make_manifest(
    base_url: &str,
    version: &str,
    filename: &str,
    sha256: &str,
) -> ReleaseManifest {
    let mut assets = BTreeMap::new();
    assets.insert(
        TEST_TARGET.to_string(),
        ManifestAsset {
            filename: filename.to_string(),
            sha256: sha256.to_string(),
        },
    );
    ReleaseManifest {
        version: version.to_string(),
        tag: format!("v{version}"),
        published_at: "2026-12-24T00:00:00Z".to_string(),
        notes_url: format!("{base_url}/notes/v{version}"),
        assets,
    }
}

pub fn base_opts(base_url: String, tmp: &TempDir, current: &str, use_cache: bool) -> UpdateOptions {
    UpdateOptions {
        current_version: Version::parse(current).expect("valid semver"),
        target_triple: Some(TEST_TARGET.to_string()),
        base_url_override: Some(base_url),
        cache_path: Some(tmp.path().join("cache").join("update-check.json")),
        explicit_data_dir: Some(tmp.path().join("data")),
        exe_path: Some(tmp.path().join("bin").join("lomus")),
        use_cache,
        honor_opt_out: true,
        timeout: Duration::from_secs(5),
        use_self_replace: false,
        printer: UpdatePrinter::plain(),
    }
}

pub fn prepare_fake_exe(tmp: &TempDir, content: &[u8]) -> PathBuf {
    let bin_dir = tmp.path().join("bin");
    fs::create_dir_all(&bin_dir).expect("create bin dir");
    let exe = bin_dir.join("lomus");
    fs::write(&exe, content).expect("write fake exe");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).expect("chmod exe");
    }
    exe
}
