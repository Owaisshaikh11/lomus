use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use lomus_core::{
    CoreError, CredentialStore, InitOptions, LocalStore, MdnsDeviceDiscovery, ServeOptions,
    SyncMode, SyncOptions, TlsIdentity, init_device, start_serve_session, sync_device_with_options,
};
use serde::{Serialize, de::DeserializeOwned};
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Debug, Parser)]
#[command(
    name = "lomus",
    version,
    about = "Lomus offline music library sync CLI"
)]
pub struct Cli {
    /// Directory for local SQLite state and credentials (defaults to XDG/local data dir).
    #[arg(long, global = true, env = "LOMUS_DATA_DIR")]
    pub data_dir: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Register this Device with lomus-server and persist local Library Root state.
    Init {
        #[arg(long, env = "LOMUS_SERVER_URL")]
        server_url: String,

        #[arg(long, env = "LOMUS_DEVICE_NAME")]
        name: String,

        #[arg(long, default_value = std::env::consts::OS)]
        platform: String,

        #[arg(long)]
        library_root: PathBuf,

        #[arg(long, env = "LOMUS_BOOTSTRAP_SECRET")]
        bootstrap_secret: String,
    },
    /// Scan local audio files, push outbox mutations, pull Catalog deltas, and transfer missing blobs.
    Sync {
        /// Override persisted Sync Mode for this run (`auto`, `local-only`, or `cloud-only`).
        #[arg(long, value_enum)]
        mode: Option<CliSyncMode>,
    },
    /// Inspect or update persistent Device configuration stored in local SQLite.
    Config {
        #[command(subcommand)]
        action: ConfigCommand,
    },
    /// Start trigger-first LAN P2P HTTPS blob serving with mDNS and optional Tailscale fallback.
    Serve {
        /// Socket address to bind the LAN HTTPS server (default `0.0.0.0:0`).
        #[arg(long, default_value = "0.0.0.0:0")]
        bind: SocketAddr,

        /// Explicit `ip:port` endpoint to register with lomus-server (e.g. Tailscale IP).
        #[arg(long)]
        advertise_addr: Option<SocketAddr>,

        /// Disable mDNS/DNS-SD advertisement and rely solely on registered endpoint fallback.
        #[arg(long)]
        disable_mdns: bool,

        /// Disable automatic Tailscale CGNAT (`100.64.0.0/10`) endpoint registration.
        #[arg(long)]
        no_tailscale_fallback: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    /// Get or set the persistent Sync Mode (`auto`, `local-only`, or `cloud-only`).
    SyncMode {
        /// New persistent Sync Mode; omit to display the current Sync Mode.
        #[arg(value_enum)]
        mode: Option<CliSyncMode>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CliSyncMode {
    Auto,
    LocalOnly,
    CloudOnly,
}

impl From<CliSyncMode> for SyncMode {
    fn from(mode: CliSyncMode) -> Self {
        match mode {
            CliSyncMode::Auto => Self::Auto,
            CliSyncMode::LocalOnly => Self::LocalOnly,
            CliSyncMode::CloudOnly => Self::CloudOnly,
        }
    }
}

/// File-backed [`CredentialStore`] storing bearer tokens and TLS identities with `0600` permissions on Unix.
pub struct FileCredentialStore {
    path: PathBuf,
    tls_path: PathBuf,
}

impl FileCredentialStore {
    pub fn new(path: impl AsRef<Path>) -> Self {
        let token_path = path.as_ref().to_path_buf();
        let tls_path = token_path.with_file_name("tls_identities.json");
        Self {
            path: token_path,
            tls_path,
        }
    }

    fn read_json_map<V: DeserializeOwned>(path: &Path) -> Result<HashMap<String, V>, CoreError> {
        if !path.exists() {
            return Ok(HashMap::new());
        }
        let raw = fs::read_to_string(path)?;
        if raw.trim().is_empty() {
            return Ok(HashMap::new());
        }
        Ok(serde_json::from_str(&raw)?)
    }

    fn write_json_map<V: Serialize>(
        path: &Path,
        map: &HashMap<String, V>,
    ) -> Result<(), CoreError> {
        use std::io::Write;

        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let body = serde_json::to_string_pretty(map)?;
        let tmp_path = path.with_extension("json.tmp");
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp_path)?;
        file.write_all(body.as_bytes())?;
        file.sync_all()?;
        fs::rename(&tmp_path, path)?;
        Ok(())
    }
}

impl CredentialStore for FileCredentialStore {
    fn save_token(&self, device_id: Uuid, token: &str) -> Result<(), CoreError> {
        let mut map = Self::read_json_map::<String>(&self.path)?;
        map.insert(device_id.to_string(), token.to_string());
        Self::write_json_map(&self.path, &map)
    }

    fn load_token(&self, device_id: Uuid) -> Result<Option<String>, CoreError> {
        let map = Self::read_json_map::<String>(&self.path)?;
        Ok(map.get(&device_id.to_string()).cloned())
    }

    fn save_tls_identity(&self, device_id: Uuid, identity: &TlsIdentity) -> Result<(), CoreError> {
        let mut map = Self::read_json_map::<TlsIdentity>(&self.tls_path)?;
        map.insert(device_id.to_string(), identity.clone());
        Self::write_json_map(&self.tls_path, &map)
    }

    fn load_tls_identity(&self, device_id: Uuid) -> Result<Option<TlsIdentity>, CoreError> {
        let map = Self::read_json_map::<TlsIdentity>(&self.tls_path)?;
        Ok(map.get(&device_id.to_string()).cloned())
    }
}

/// Parses CLI arguments from an iterator and runs the selected command.
pub async fn run_from<I, T>(args: I) -> Result<String>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let cli = Cli::parse_from(args);
    run(cli).await
}

/// Executes a parsed [`Cli`] command.
pub async fn run(cli: Cli) -> Result<String> {
    let data_dir = cli.data_dir.unwrap_or_else(default_data_dir);
    fs::create_dir_all(&data_dir)
        .with_context(|| format!("failed to create data directory {}", data_dir.display()))?;

    let store = LocalStore::open(data_dir.join("lomus.db"))?;
    let credentials = FileCredentialStore::new(data_dir.join("credentials.json"));

    match cli.command {
        Command::Init {
            server_url,
            name,
            platform,
            library_root,
            bootstrap_secret,
        } => {
            fs::create_dir_all(&library_root).with_context(|| {
                format!("failed to ensure library root {}", library_root.display())
            })?;
            let resp = init_device(
                &store,
                &credentials,
                InitOptions {
                    server_url: &server_url,
                    name: &name,
                    platform: &platform,
                    bootstrap_secret: &bootstrap_secret,
                    library_root: &library_root,
                },
            )
            .await?;
            Ok(format!(
                "Initialized device {} ({}) at {} (catalog_seq={})",
                name,
                resp.device_id,
                library_root.display(),
                resp.catalog_seq
            ))
        }
        Command::Sync { mode } => {
            let summary = sync_device_with_options(
                &store,
                &credentials,
                SyncOptions {
                    sync_mode: mode.map(Into::into),
                    ..SyncOptions::default()
                },
            )
            .await?;
            let mut out = format!(
                "Sync complete: mode={} scanned={} hashed={} skipped={} pushed={} pulled={} staged={} downloaded_tracks={} downloaded_art={} resumed={} acked={} seq={}",
                summary.sync_mode.as_str(),
                summary.scan.scanned_files,
                summary.scan.hashed_files,
                summary.scan.skipped_cached,
                summary.pushed_mutations,
                summary.pulled_deltas,
                summary.staged_blobs,
                summary.downloaded_tracks,
                summary.downloaded_cover_arts,
                summary.resumed_downloads,
                summary.acked_blobs,
                summary.last_pulled_seq,
            );
            if summary.deferred_fs_ops > 0 {
                out.push_str(&format!(" deferred_fs_ops={}", summary.deferred_fs_ops));
            }
            for w in &summary.warnings {
                out.push_str(&format!("\nWarning: {w}"));
            }
            Ok(out)
        }
        Command::Config { action } => match action {
            ConfigCommand::SyncMode { mode } => {
                if let Some(new_mode) = mode {
                    let core_mode: SyncMode = new_mode.into();
                    store.set_sync_mode(core_mode)?;
                    Ok(format!("sync_mode={}", core_mode.as_str()))
                } else {
                    let current = store.get_sync_mode()?;
                    Ok(format!("sync_mode={}", current.as_str()))
                }
            }
        },
        Command::Serve {
            bind,
            advertise_addr,
            disable_mdns,
            no_tailscale_fallback,
        } => {
            let discovery = MdnsDeviceDiscovery;
            let session = start_serve_session(
                &store,
                &credentials,
                &discovery,
                ServeOptions {
                    bind_addr: bind,
                    advertise_addr,
                    enable_mdns: !disable_mdns,
                    register_tailscale_fallback: !no_tailscale_fallback,
                },
            )
            .await?;

            let local_addr = session.local_addr;
            let fingerprint = session.fingerprint.clone();
            let advertised = session.advertised_p2p_addr.clone();
            eprintln!(
                "Serving LAN P2P HTTPS on {local_addr} (tls_fingerprint={fingerprint}{})",
                advertised
                    .as_deref()
                    .map(|a| format!(", advertised={a}"))
                    .unwrap_or_default()
            );

            tokio::signal::ctrl_c()
                .await
                .context("failed listening for ctrl-c")?;
            session.shutdown().await;
            Ok(format!("Stopped LAN P2P server on {local_addr}"))
        }
    }
}

fn default_data_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
        && !xdg.trim().is_empty()
    {
        return PathBuf::from(xdg).join("lomus");
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return PathBuf::from(home).join(".local/share/lomus");
    }
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA")
        && !local_app_data.trim().is_empty()
    {
        return PathBuf::from(local_app_data).join("lomus");
    }
    PathBuf::from(".lomus-data")
}
