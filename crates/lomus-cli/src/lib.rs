use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use lomus_core::{CoreError, CredentialStore, InitOptions, LocalStore, init_device, sync_device};
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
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
    /// Scan local FLAC files, push outbox mutations, and pull Catalog deltas.
    Sync,
}

/// File-backed [`CredentialStore`] storing bearer tokens with `0600` permissions on Unix.
pub struct FileCredentialStore {
    path: PathBuf,
}

impl FileCredentialStore {
    pub fn new(path: impl AsRef<Path>) -> Self {
        Self {
            path: path.as_ref().to_path_buf(),
        }
    }

    fn read_map(&self) -> Result<HashMap<String, String>, CoreError> {
        if !self.path.exists() {
            return Ok(HashMap::new());
        }
        let raw = fs::read_to_string(&self.path)?;
        if raw.trim().is_empty() {
            return Ok(HashMap::new());
        }
        Ok(serde_json::from_str(&raw)?)
    }

    fn write_map(&self, map: &HashMap<String, String>) -> Result<(), CoreError> {
        use std::io::Write;

        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let body = serde_json::to_string_pretty(map)?;
        let tmp_path = self.path.with_extension("json.tmp");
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
        fs::rename(&tmp_path, &self.path)?;
        Ok(())
    }
}

impl CredentialStore for FileCredentialStore {
    fn save_token(&self, device_id: Uuid, token: &str) -> Result<(), CoreError> {
        let mut map = self.read_map()?;
        map.insert(device_id.to_string(), token.to_string());
        self.write_map(&map)
    }

    fn load_token(&self, device_id: Uuid) -> Result<Option<String>, CoreError> {
        let map = self.read_map()?;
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
        Command::Sync => {
            let summary = sync_device(&store, &credentials).await?;
            let mut out = format!(
                "Sync complete: scanned={} hashed={} skipped={} pushed={} pulled={} seq={}",
                summary.scan.scanned_files,
                summary.scan.hashed_files,
                summary.scan.skipped_cached,
                summary.pushed_mutations,
                summary.pulled_deltas,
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
