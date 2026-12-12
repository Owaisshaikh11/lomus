#![allow(dead_code)]

use lomus_core::{
    FsOps, InitDeviceRequest, InitDeviceResponse, MemoryDeviceDiscovery, SyncMode, SyncOptions,
    TransferRetryPolicy,
};
use lomus_server::r2::R2Config;
use lomus_server::{ServerConfig, router};
use sqlx::PgPool;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::net::TcpListener;

pub async fn spawn_test_server_with_r2(
    pool: PgPool,
    bootstrap_secret: &str,
    r2: Option<R2Config>,
) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
    let app = router(
        pool,
        ServerConfig {
            bootstrap_secret: bootstrap_secret.to_string(),
            r2,
        },
    );
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

pub async fn spawn_test_server(pool: PgPool, bootstrap_secret: &str) -> String {
    spawn_test_server_with_r2(pool, bootstrap_secret, None).await
}

pub fn load_rustfs_r2_config() -> R2Config {
    if let Some(cfg) = R2Config::from_env().unwrap() {
        return cfg;
    }
    let env_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(".env");
    let raw = fs::read_to_string(&env_path)
        .expect(".env or LOMUS_R2_* env vars required for RustFS S3 tests");
    let mut vars = HashMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            vars.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    R2Config {
        endpoint: vars["LOMUS_R2_ENDPOINT"].clone(),
        bucket: vars["LOMUS_R2_BUCKET"].clone(),
        region: vars
            .get("LOMUS_R2_REGION")
            .cloned()
            .unwrap_or_else(|| "us-east-1".to_string()),
        access_key_id: vars["LOMUS_R2_ACCESS_KEY_ID"].clone(),
        secret_access_key: vars["LOMUS_R2_SECRET_ACCESS_KEY"].clone(),
        path_style: vars.get("LOMUS_R2_PATH_STYLE").is_none_or(|v| v == "true"),
        max_bucket_bytes: 8_500_000_000,
        presign_ttl_secs: 300,
        evict_ttl_secs: 604_800,
        presign_rate_limit: 60,
        presign_rate_window_secs: 60,
    }
}

pub async fn register_device(
    http: &reqwest::Client,
    base_url: &str,
    bootstrap_secret: &str,
    name: &str,
) -> InitDeviceResponse {
    http.post(format!("{base_url}/devices/init"))
        .json(&InitDeviceRequest {
            name: name.to_string(),
            platform: "linux".to_string(),
            bootstrap_secret: bootstrap_secret.to_string(),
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

pub fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("lomus-core")
        .join("tests")
        .join("fixtures")
        .join(name)
}

pub fn write_sample_flac_with_md5(dest: &Path, md5: [u8; 16]) {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let mut bytes = fs::read(fixture_path("sample.flac")).unwrap();
    bytes[26..42].copy_from_slice(&md5);
    fs::write(dest, bytes).unwrap();
}

pub fn write_sample_flac(dest: &Path) {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::copy(fixture_path("sample.flac"), dest).unwrap();
}

pub fn write_zero_md5_flac(dest: &Path) {
    write_sample_flac_with_md5(dest, [0u8; 16]);
}

pub fn minimal_png_bytes() -> Vec<u8> {
    vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ]
}

pub fn minimal_png_bytes_marked(marker: u8) -> Vec<u8> {
    let mut bytes = minimal_png_bytes();
    bytes.push(marker);
    bytes
}

pub struct LockableFsOps {
    pub locked_substr: String,
    pub locked: Arc<AtomicBool>,
}

impl FsOps for LockableFsOps {
    fn rename_file(&self, from: &Path, to: &Path) -> io::Result<()> {
        if (from.to_string_lossy().contains(&self.locked_substr)
            || to.to_string_lossy().contains(&self.locked_substr))
            && self.locked.load(Ordering::SeqCst)
        {
            return Err(io::Error::new(
                io::ErrorKind::ResourceBusy,
                "simulated player lock",
            ));
        }
        fs::rename(from, to)
    }

    fn rename_dir(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        if path.to_string_lossy().contains(&self.locked_substr)
            && self.locked.load(Ordering::SeqCst)
        {
            return Err(io::Error::new(
                io::ErrorKind::ResourceBusy,
                "simulated player lock",
            ));
        }
        fs::remove_file(path)
    }

    fn retry_delays(&self) -> Vec<Duration> {
        vec![Duration::from_millis(2), Duration::from_millis(2)]
    }
}

pub fn test_sync_options<'a>(
    fs_ops: &'a dyn FsOps,
    discovery: &'a MemoryDeviceDiscovery,
) -> SyncOptions<'a> {
    SyncOptions {
        fs_ops,
        discovery,
        discovery_timeout: Duration::from_millis(20),
        sync_mode: Some(SyncMode::CloudOnly),
        retry_policy: TransferRetryPolicy {
            max_attempts: 2,
            initial_backoff: Duration::from_millis(10),
            max_backoff: Duration::from_millis(50),
        },
    }
}
