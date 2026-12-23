mod credentials;
mod fs_atomic;
pub mod tui;
pub mod update;

pub use credentials::{
    DesktopCredentialStore, FileCredentialStore, KeyringError, KeyringPort, OsKeyringPort,
    decode_keyring_secret, encode_keyring_secret,
};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use lomus_core::{
    CoreError, CredentialStore, InitOptions, LocalStore, MdnsDeviceDiscovery, PairOptions,
    SeedReconcileSummary, ServeOptions, SessionAdapters, SyncMode, SyncOutcome, SyncRunOptions,
    SyncSession, build_pairing_uri,
};
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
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
    pub command: Option<Command>,
}

impl Cli {
    /// Returns `true` when bare `lomus` or `lomus tui` should launch the Desktop TUI.
    pub fn is_tui_command(&self) -> bool {
        matches!(self.command, None | Some(Command::Tui { .. }))
    }

    /// Returns `true` when `lomus update` was requested (dispatches before data-dir/SQLite init).
    pub fn is_update_command(&self) -> bool {
        matches!(self.command, Some(Command::Update { .. }))
    }

    /// Returns `true` when `lomus tui --welcome` was requested to replay onboarding.
    pub fn is_welcome_replay(&self) -> bool {
        matches!(self.command, Some(Command::Tui { welcome: true }))
    }
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Launch the interactive Desktop TUI (default when no subcommand is given).
    Tui {
        /// Replay the first-run Welcome & Device Onboarding flow even when already initialized.
        #[arg(long)]
        welcome: bool,
    },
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
    /// Mint a short-lived QR/text pairing code (default) or redeem one on a new Device (`--code`).
    Pair {
        /// Pairing code to redeem on a new Device (omit on an already-paired Device to mint a code).
        #[arg(long)]
        code: Option<String>,

        /// Server URL when redeeming a pairing code (`--code`).
        #[arg(long, env = "LOMUS_SERVER_URL")]
        server_url: Option<String>,

        /// Device name when redeeming a pairing code (`--code`).
        #[arg(long, env = "LOMUS_DEVICE_NAME")]
        name: Option<String>,

        /// Device platform when redeeming a pairing code (`--code`).
        #[arg(long, default_value = std::env::consts::OS)]
        platform: String,

        /// Local Library Root path when redeeming a pairing code (`--code`).
        #[arg(long)]
        library_root: Option<PathBuf>,

        /// Pairing code TTL in seconds when minting (30..=3600, default 600).
        #[arg(long)]
        ttl_secs: Option<u64>,
    },
    /// List active Devices or revoke a wiped/replaced Device.
    Devices {
        #[command(subcommand)]
        action: DevicesCommand,
    },
    /// Scan local audio files, push outbox mutations, pull Catalog deltas, and transfer missing blobs.
    Sync {
        /// Override persisted Sync Mode for this run (`auto`, `local-only`, or `cloud-only`).
        #[arg(long, value_enum)]
        mode: Option<CliSyncMode>,

        /// Confirm USB/SSD seed reconciliation automatically without an interactive prompt.
        #[arg(long)]
        yes: bool,
    },
    /// Reconcile pre-seeded local audio files against the Catalog without redundant audio downloads.
    Reconcile {
        /// Confirm reconciliation mutations automatically without an interactive prompt.
        #[arg(long)]
        yes: bool,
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
    /// Check for or install the latest stable `lomus` release.
    Update {
        /// Check for updates without downloading or replacing the installed binary.
        /// Exit codes: 0 = up-to-date, 10 = update available, 1 = error.
        #[arg(long)]
        check: bool,

        /// Emit machine-readable JSON for `--check`.
        #[arg(long, requires = "check")]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum DevicesCommand {
    /// List active Devices and fleet sync health.
    List,
    /// Revoke a wiped or replaced Device by UUID or active Device name.
    Revoke {
        /// Target Device UUID or active Device name.
        device: String,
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

/// Runtime options for [`run_from_with_options`] / [`run_with_options`].
#[derive(Debug, Clone, Copy)]
pub struct CliRunOptions {
    pub use_os_keyring: bool,
}

impl Default for CliRunOptions {
    fn default() -> Self {
        Self {
            use_os_keyring: true,
        }
    }
}

/// Parses CLI arguments from an iterator and runs the selected command.
pub async fn run_from<I, T>(args: I) -> Result<String>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    run_from_with_options(args, CliRunOptions::default()).await
}

/// Parses CLI arguments from an iterator and runs the selected command with explicit options.
pub async fn run_from_with_options<I, T>(args: I, opts: CliRunOptions) -> Result<String>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let cli = Cli::parse_from(args);
    run_with_options(cli, opts).await
}

/// Parses CLI arguments and runs with explicit runtime options and confirmation callback.
pub async fn run_from_with_confirm<I, T, F>(
    args: I,
    opts: CliRunOptions,
    confirm: F,
) -> Result<String>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
    F: Fn(&SeedReconcileSummary) -> bool + Send + Sync,
{
    let cli = Cli::parse_from(args);
    run_with_confirm(cli, opts, confirm).await
}

/// Output and exit code returned by [`run_with_exit`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: u8,
}

/// Executes a parsed [`Cli`] command and returns stdout, stderr, and an explicit exit code
/// without invoking `std::process::exit`.
pub async fn run_with_exit(cli: Cli) -> Result<CliOutput> {
    if let Some(Command::Update { check, json }) = cli.command {
        let opts = update::UpdateOptions::for_cli(cli.data_dir, check);
        let out = update::run_update_command(&opts, check, json).await;
        return Ok(CliOutput {
            stdout: out.stdout,
            stderr: out.stderr,
            exit_code: out.exit_code,
        });
    }
    let stdout = run_with_options(cli, CliRunOptions::default()).await?;
    Ok(CliOutput {
        stdout,
        stderr: String::new(),
        exit_code: update::EXIT_OK,
    })
}

/// Executes a parsed [`Cli`] command.
pub async fn run(cli: Cli) -> Result<String> {
    run_with_options(cli, CliRunOptions::default()).await
}

/// Executes a parsed [`Cli`] command with explicit runtime options.
pub async fn run_with_options(cli: Cli, opts: CliRunOptions) -> Result<String> {
    run_with_confirm_opt(cli, opts, None).await
}

/// Executes a parsed [`Cli`] command with explicit runtime options and confirmation callback.
pub async fn run_with_confirm<F>(cli: Cli, opts: CliRunOptions, confirm: F) -> Result<String>
where
    F: Fn(&SeedReconcileSummary) -> bool + Send + Sync,
{
    run_with_confirm_opt(cli, opts, Some(&confirm)).await
}

async fn run_with_confirm_opt(
    cli: Cli,
    opts: CliRunOptions,
    confirm: Option<&(dyn Fn(&SeedReconcileSummary) -> bool + Send + Sync)>,
) -> Result<String> {
    let explicit_data_dir = cli.data_dir.is_some();
    if let Some(Command::Update { check, json }) = cli.command {
        let update_opts = update::UpdateOptions::for_cli(cli.data_dir, check);
        let out = update::run_update_command(&update_opts, check, json).await;
        if out.exit_code == update::EXIT_OK {
            return Ok(out.stdout);
        }
        let detail = if !out.stderr.is_empty() {
            out.stderr
        } else {
            out.stdout
        };
        anyhow::bail!("{detail}");
    }

    let data_dir = cli.data_dir.unwrap_or_else(default_data_dir);
    fs::create_dir_all(&data_dir)
        .with_context(|| format!("failed to create data directory {}", data_dir.display()))?;

    let fallback_dir = if explicit_data_dir {
        data_dir.clone()
    } else {
        default_fallback_config_dir(&data_dir)
    };
    let credentials_path = fallback_dir.join("credentials.json");

    let store = LocalStore::open(data_dir.join("lomus.db"))?;
    let credentials: Arc<dyn CredentialStore> = Arc::new(if opts.use_os_keyring {
        DesktopCredentialStore::with_os_keyring(credentials_path)
    } else {
        DesktopCredentialStore::file_only(credentials_path)
    });

    let command = match cli.command {
        None => {
            let backend = crate::tui::TuiBackend::from_store(store, credentials)
                .with_credential_storage_label(opts.use_os_keyring);
            crate::tui::run_interactive_tui_with_options(backend, false).await?;
            return Ok(String::new());
        }
        Some(Command::Tui { welcome }) => {
            let backend = crate::tui::TuiBackend::from_store(store, credentials)
                .with_credential_storage_label(opts.use_os_keyring);
            crate::tui::run_interactive_tui_with_options(backend, welcome).await?;
            return Ok(String::new());
        }
        Some(cmd) => cmd,
    };

    match command {
        Command::Tui { .. } => unreachable!("handled above"),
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
            let (_session, resp) = SyncSession::init(
                store,
                credentials,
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
        Command::Pair {
            code,
            server_url,
            name,
            platform,
            library_root,
            ttl_secs,
        } => {
            if let Some(code) = code {
                let server_url =
                    server_url.context("--server-url is required when redeeming --code")?;
                let name = name.context("--name is required when redeeming --code")?;
                let library_root =
                    library_root.context("--library-root is required when redeeming --code")?;
                fs::create_dir_all(&library_root).with_context(|| {
                    format!("failed to ensure library root {}", library_root.display())
                })?;
                let (_session, resp) = SyncSession::pair(
                    store,
                    credentials,
                    PairOptions {
                        server_url: &server_url,
                        code: &code,
                        name: &name,
                        platform: &platform,
                        library_root: &library_root,
                    },
                )
                .await?;
                Ok(format!(
                    "Paired device {} ({}) at {} (catalog_seq={})",
                    name,
                    resp.device_id,
                    library_root.display(),
                    resp.catalog_seq
                ))
            } else {
                let session = SyncSession::open(store, credentials).map_err(|err| match err {
                    CoreError::NotInitialized => anyhow::anyhow!(
                        "device is not initialized; run `lomus init` or `lomus pair --code` first"
                    ),
                    other => other.into(),
                })?;
                let minted = session.mint_pairing_code(ttl_secs).await?;
                let server_url = session.server_url();
                let uri = build_pairing_uri(server_url, &minted.code);
                let qr = qrcode::QrCode::new(uri.as_bytes())
                    .map_err(|err| {
                        anyhow::anyhow!("failed encoding pairing URI into QR code: {err}")
                    })?
                    .render::<qrcode::render::unicode::Dense1x2>()
                    .quiet_zone(true)
                    .build();
                Ok(format!(
                    "{qr}\nCode: {}\nServer: {}\nURI: {}\nExpires: {}",
                    minted.code,
                    server_url,
                    uri,
                    minted.expires_at.to_rfc3339(),
                ))
            }
        }
        Command::Devices { action } => {
            let session = SyncSession::open(store, credentials)?;
            match action {
                DevicesCommand::List => {
                    let devices = session.list_devices().await?;
                    if devices.is_empty() {
                        return Ok("No active devices.".to_string());
                    }
                    let lines: Vec<String> = devices
                        .iter()
                        .map(|d| {
                            let last_sync = d
                                .last_sync_at
                                .map(|t| t.to_rfc3339())
                                .unwrap_or_else(|| "never".to_string());
                            let ip = d.last_seen_ip.as_deref().unwrap_or("-");
                            let tls = d.tls_fingerprint.as_deref().unwrap_or("-");
                            format!(
                                "{} ({}) platform={} seq={} pending_blobs={} last_sync={} ip={} tls={}",
                                d.name,
                                d.device_id,
                                d.platform,
                                d.last_pulled_seq,
                                d.pending_blob_deliveries,
                                last_sync,
                                ip,
                                tls,
                            )
                        })
                        .collect();
                    Ok(lines.join("\n"))
                }
                DevicesCommand::Revoke { device } => {
                    let target_id = if let Ok(id) = Uuid::parse_str(device.trim()) {
                        id
                    } else {
                        let devices = session.list_devices().await?;
                        devices
                            .into_iter()
                            .find(|d| d.name == device.trim())
                            .map(|d| d.device_id)
                            .with_context(|| {
                                format!("no active device named '{}'", device.trim())
                            })?
                    };
                    let resp = session.revoke_device(target_id).await?;
                    Ok(format!(
                        "Revoked device {} (cleaned_blob_deliveries={}, cleaned_r2_objects={})",
                        resp.device_id, resp.cleaned_blob_deliveries, resp.cleaned_r2_objects
                    ))
                }
            }
        }
        Command::Sync { mode, yes } => {
            let session = SyncSession::open(store, credentials)?;
            let sync_mode: Option<SyncMode> = mode.map(Into::into);
            let summary = match session
                .sync_interactive(SyncRunOptions {
                    sync_mode,
                    ..SyncRunOptions::default()
                })
                .await?
            {
                SyncOutcome::Completed(s) => s,
                SyncOutcome::NeedsSeedReconcileConfirm(plan) => {
                    let confirm_cb = build_reconcile_confirm(yes, confirm);
                    if !confirm_cb(&plan.summary) {
                        return Ok(RECONCILE_ABORTED_MESSAGE.into());
                    }
                    session
                        .apply_seed_reconciliation_and_sync(
                            plan,
                            SyncRunOptions {
                                sync_mode,
                                ..SyncRunOptions::default()
                            },
                        )
                        .await?
                }
            };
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
            if let Some(rec) = &summary.seed_reconcile {
                out.push_str(&format!(
                    " reconciled_matched={} reconciled_trashed={} reconciled_unknown={}",
                    rec.summary.matched_tracks, rec.trashed_files, rec.summary.unknown_files
                ));
            }
            if summary.deferred_fs_ops > 0 {
                out.push_str(&format!(" deferred_fs_ops={}", summary.deferred_fs_ops));
            }
            for w in &summary.warnings {
                out.push_str(&format!("\nWarning: {w}"));
            }
            Ok(out)
        }
        Command::Reconcile { yes } => {
            let session = SyncSession::open(store, credentials)?;
            let confirm_cb = build_reconcile_confirm(yes, confirm);
            let outcome = match session.reconcile_seed_library(confirm_cb).await {
                Ok(o) => o,
                Err(CoreError::ReconcileAborted) => {
                    return Ok(RECONCILE_ABORTED_MESSAGE.into());
                }
                Err(err) => return Err(err.into()),
            };
            let mut out = format!(
                "{}\nReconciliation complete: matched={} acked={} placed={} removed={} renamed={} retagged={} trashed={} unknown={}",
                outcome.summary,
                outcome.summary.matched_tracks,
                outcome.acked_blobs,
                outcome.placed_memberships,
                outcome.removed_memberships,
                outcome.renamed_files,
                outcome.retagged_files,
                outcome.trashed_files,
                outcome.summary.unknown_files,
            );
            if outcome.deferred_fs_ops > 0 {
                out.push_str(&format!(" deferred_fs_ops={}", outcome.deferred_fs_ops));
            }
            for w in &outcome.warnings {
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
            let sync_session = SyncSession::open_with(
                store,
                credentials,
                SessionAdapters {
                    discovery: Arc::new(MdnsDeviceDiscovery),
                    ..SessionAdapters::default()
                },
            )?;
            let session = sync_session
                .start_serve_session(ServeOptions {
                    bind_addr: bind,
                    advertise_addr,
                    enable_mdns: !disable_mdns,
                    register_tailscale_fallback: !no_tailscale_fallback,
                })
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
        Command::Update { .. } => {
            unreachable!("Command::Update is dispatched before data_dir and SQLite initialization")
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

fn default_fallback_config_dir(data_dir: &Path) -> PathBuf {
    #[cfg(unix)]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
            && !xdg.trim().is_empty()
        {
            return PathBuf::from(xdg).join("lomus");
        }
        if let Ok(home) = std::env::var("HOME")
            && !home.trim().is_empty()
        {
            return PathBuf::from(home).join(".config/lomus");
        }
    }
    data_dir.to_path_buf()
}

const RECONCILE_ABORTED_MESSAGE: &str =
    "Seed reconciliation aborted; no local files were modified.";

fn build_reconcile_confirm<'a>(
    yes: bool,
    confirm: Option<&'a (dyn Fn(&SeedReconcileSummary) -> bool + Send + Sync)>,
) -> impl Fn(&SeedReconcileSummary) -> bool + Send + Sync + 'a {
    move |summary: &SeedReconcileSummary| {
        if yes {
            true
        } else if let Some(cb) = confirm {
            cb(summary)
        } else {
            prompt_reconcile_confirmation(summary)
        }
    }
}

fn prompt_reconcile_confirmation(summary: &SeedReconcileSummary) -> bool {
    println!("{summary}");
    print!("Apply reconciliation changes? [y/N]: ");
    let _ = io::stdout().flush();
    let mut input = String::new();
    if io::stdin().read_line(&mut input).is_err() {
        return false;
    }
    matches!(input.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}
