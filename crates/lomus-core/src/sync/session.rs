use super::conflicts::resolve_conflict_with_ctx;
use super::devices::{
    InitOptions, PairOptions, RegistrationRequest, register_device_with, rotate_tls_identity_with,
};
use super::hygiene::{
    consolidate_duplicates_with_ctx, ignore_duplicate_pair_with_ctx,
    remove_duplicate_ignore_with_ctx, restore_trashed_track_with_ctx,
};
use super::progress::{SyncCancelToken, SyncObserver, SyncReporter};
use super::push::{update_canonical_filename_with, update_track_tags_with};
use super::seed_reconcile::{
    SeedReconcileOutcome, SeedReconcilePlan, SeedReconcileSummary,
    apply_seed_reconciliation_with_progress, plan_seed_reconciliation_with_progress,
    reconcile_seed_library_with,
};
use super::{
    SyncContext, SyncDiskContext, SyncSummary, TransferRetryPolicy, load_sync_identity,
    run_sync_with_context,
};
use crate::audio::CoverArtData;
use crate::credentials::CredentialStore;
use crate::domain::{ConflictResolution, ScanSummary, SyncMode, Track};
use crate::error::CoreError;
use crate::fs_ops::{FsOps, RealFsOps};
use crate::p2p::{
    DeviceDiscovery, MdnsDeviceDiscovery, ServeOptions, ServeSession, ServeSessionTarget,
    start_serve_session_with,
};
use crate::protocol::{
    ConsolidateDuplicatesResponse, CreatePairingCodeRequest, CreatePairingCodeResponse,
    DeleteDuplicateIgnoreResponse, DeviceInfo, DuplicateIgnoreResponse, InitDeviceRequest,
    InitDeviceResponse, PairDeviceRequest, ResolveConflictResponse, RevokeDeviceResponse,
};
use crate::remote::{CatalogRemote, DeviceRegistration, HttpCatalogRemote, HttpDeviceRegistration};
use crate::scanner::scan_library_with_fs;
use crate::store::LocalStore;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// Construction-time OS and network adapters bound into a [`SyncSession`].
#[derive(Clone)]
pub struct SessionAdapters {
    pub remote: Option<Arc<dyn CatalogRemote>>,
    pub registration: Option<Arc<dyn DeviceRegistration>>,
    pub fs_ops: Arc<dyn FsOps>,
    pub discovery: Arc<dyn DeviceDiscovery>,
    pub discovery_timeout: Duration,
    pub retry_policy: TransferRetryPolicy,
}

impl Default for SessionAdapters {
    fn default() -> Self {
        Self {
            remote: None,
            registration: None,
            fs_ops: Arc::new(RealFsOps),
            discovery: Arc::new(MdnsDeviceDiscovery),
            discovery_timeout: Duration::from_millis(500),
            retry_policy: TransferRetryPolicy::default(),
        }
    }
}

impl fmt::Debug for SessionAdapters {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionAdapters")
            .field("has_custom_remote", &self.remote.is_some())
            .field("has_custom_registration", &self.registration.is_some())
            .field("discovery_timeout", &self.discovery_timeout)
            .field("retry_policy", &self.retry_policy)
            .finish_non_exhaustive()
    }
}

/// Per-run options for [`SyncSession::sync_with`] that never override session adapters.
#[derive(Default)]
pub struct SyncRunOptions<'a> {
    pub sync_mode: Option<SyncMode>,
    pub reconcile_confirm: Option<&'a (dyn Fn(&SeedReconcileSummary) -> bool + Send + Sync)>,
    pub progress: Option<SyncObserver>,
    pub cancel: Option<SyncCancelToken>,
}

impl fmt::Debug for SyncRunOptions<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SyncRunOptions")
            .field("sync_mode", &self.sync_mode)
            .field("has_reconcile_confirm", &self.reconcile_confirm.is_some())
            .field("has_progress", &self.progress.is_some())
            .field("has_cancel", &self.cancel.is_some())
            .finish()
    }
}

struct SyncSessionInner {
    store: LocalStore,
    credentials: Arc<dyn CredentialStore>,
    device_id: Uuid,
    server_url: String,
    library_root: PathBuf,
    remote: Arc<dyn CatalogRemote>,
    r2_http: reqwest::Client,
    fs_ops: Arc<dyn FsOps>,
    discovery: Arc<dyn DeviceDiscovery>,
    discovery_timeout: Duration,
    retry_policy: TransferRetryPolicy,
}

/// Deep coordination lifecycle for an authenticated **Device** against the **Catalog** and **Library Root**.
///
/// Loads **Device** identity and bearer credentials once on construction and reuses a single
/// [`CatalogRemote`] adapter and pooled HTTP client across sync, hygiene, and **Device** actions.
#[derive(Clone)]
pub struct SyncSession {
    inner: Arc<SyncSessionInner>,
}

impl fmt::Debug for SyncSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SyncSession")
            .field("device_id", &self.inner.device_id)
            .field("server_url", &self.inner.server_url)
            .field("library_root", &self.inner.library_root)
            .field("discovery_timeout", &self.inner.discovery_timeout)
            .field("retry_policy", &self.inner.retry_policy)
            .finish_non_exhaustive()
    }
}

impl SyncSession {
    /// Opens a [`SyncSession`] for an initialized **Device** using default [`SessionAdapters`].
    pub fn open(
        store: LocalStore,
        credentials: Arc<dyn CredentialStore>,
    ) -> Result<Self, CoreError> {
        Self::open_with(store, credentials, SessionAdapters::default())
    }

    /// Opens a [`SyncSession`] for an initialized **Device** with caller-supplied [`SessionAdapters`].
    pub fn open_with(
        store: LocalStore,
        credentials: Arc<dyn CredentialStore>,
        adapters: SessionAdapters,
    ) -> Result<Self, CoreError> {
        let identity = load_sync_identity(&store, credentials.as_ref())?;

        let (remote, r2_http): (Arc<dyn CatalogRemote>, reqwest::Client) = match adapters.remote {
            Some(custom_remote) => (custom_remote, reqwest::Client::new()),
            None => {
                let http_remote =
                    HttpCatalogRemote::new(identity.server_url.clone(), identity.token);
                let r2_http = http_remote.http_client().clone();
                (Arc::new(http_remote), r2_http)
            }
        };

        Ok(Self {
            inner: Arc::new(SyncSessionInner {
                store,
                credentials,
                device_id: identity.device_id,
                server_url: identity.server_url,
                library_root: identity.library_root,
                remote,
                r2_http,
                fs_ops: adapters.fs_ops,
                discovery: adapters.discovery,
                discovery_timeout: adapters.discovery_timeout,
                retry_policy: adapters.retry_policy,
            }),
        })
    }

    /// Registers a **Device** via `POST /devices/init` and opens a [`SyncSession`] for it.
    pub async fn init(
        store: LocalStore,
        credentials: Arc<dyn CredentialStore>,
        opts: InitOptions<'_>,
    ) -> Result<(Self, InitDeviceResponse), CoreError> {
        Self::init_with(store, credentials, opts, SessionAdapters::default()).await
    }

    /// Registers a **Device** via `POST /devices/init` using caller-supplied [`SessionAdapters`]
    /// and constructs a [`SyncSession`] directly without re-reading SQLite or credentials.
    pub async fn init_with(
        store: LocalStore,
        credentials: Arc<dyn CredentialStore>,
        opts: InitOptions<'_>,
        adapters: SessionAdapters,
    ) -> Result<(Self, InitDeviceResponse), CoreError> {
        let name = opts.name.to_string();
        let platform = opts.platform.to_string();
        let bootstrap_secret = opts.bootstrap_secret.to_string();
        Self::onboard_with(
            store,
            credentials,
            opts.server_url,
            opts.name,
            opts.library_root,
            adapters,
            move |fp| {
                RegistrationRequest::Init(InitDeviceRequest {
                    name,
                    platform,
                    bootstrap_secret,
                    tls_fingerprint: Some(fp),
                })
            },
        )
        .await
    }

    /// Redeems a pairing code via `POST /devices/pair` and opens a [`SyncSession`] for the **Device**.
    pub async fn pair(
        store: LocalStore,
        credentials: Arc<dyn CredentialStore>,
        opts: PairOptions<'_>,
    ) -> Result<(Self, InitDeviceResponse), CoreError> {
        Self::pair_with(store, credentials, opts, SessionAdapters::default()).await
    }

    /// Redeems a pairing code via `POST /devices/pair` using caller-supplied [`SessionAdapters`]
    /// and constructs a [`SyncSession`] directly without re-reading SQLite or credentials.
    pub async fn pair_with(
        store: LocalStore,
        credentials: Arc<dyn CredentialStore>,
        opts: PairOptions<'_>,
        adapters: SessionAdapters,
    ) -> Result<(Self, InitDeviceResponse), CoreError> {
        let code = opts.code.to_string();
        let name = opts.name.to_string();
        let platform = opts.platform.to_string();
        Self::onboard_with(
            store,
            credentials,
            opts.server_url,
            opts.name,
            opts.library_root,
            adapters,
            move |fp| {
                RegistrationRequest::Pair(PairDeviceRequest {
                    code,
                    name,
                    platform,
                    tls_fingerprint: Some(fp),
                })
            },
        )
        .await
    }

    async fn onboard_with(
        store: LocalStore,
        credentials: Arc<dyn CredentialStore>,
        server_url: &str,
        name: &str,
        library_root: &Path,
        adapters: SessionAdapters,
        build_request: impl FnOnce(String) -> RegistrationRequest,
    ) -> Result<(Self, InitDeviceResponse), CoreError> {
        let default_reg;
        let registration: &dyn DeviceRegistration = match adapters.registration.as_deref() {
            Some(reg) => reg,
            None => {
                default_reg = HttpDeviceRegistration::new();
                &default_reg
            }
        };

        let (base_url, resp) = register_device_with(
            &store,
            credentials.as_ref(),
            registration,
            server_url,
            name,
            library_root,
            build_request,
        )
        .await?;

        let (remote, r2_http): (Arc<dyn CatalogRemote>, reqwest::Client) =
            if let Some(custom_remote) = adapters.remote {
                (custom_remote, reqwest::Client::new())
            } else if let Some(reg_remote) = registration.connect_remote(&base_url, &resp) {
                (reg_remote, reqwest::Client::new())
            } else if let Some(http) = registration.http_client() {
                let http_remote = HttpCatalogRemote::with_client(
                    http.clone(),
                    base_url.clone(),
                    &resp.bearer_token,
                );
                (Arc::new(http_remote), http.clone())
            } else {
                let http_remote = HttpCatalogRemote::new(base_url.clone(), &resp.bearer_token);
                let r2_http = http_remote.http_client().clone();
                (Arc::new(http_remote), r2_http)
            };

        let session = Self {
            inner: Arc::new(SyncSessionInner {
                store,
                credentials,
                device_id: resp.device_id,
                server_url: base_url,
                library_root: library_root.to_path_buf(),
                remote,
                r2_http,
                fs_ops: adapters.fs_ops,
                discovery: adapters.discovery,
                discovery_timeout: adapters.discovery_timeout,
                retry_policy: adapters.retry_policy,
            }),
        };

        Ok((session, resp))
    }

    pub fn device_id(&self) -> Uuid {
        self.inner.device_id
    }

    pub fn server_url(&self) -> &str {
        &self.inner.server_url
    }

    pub fn library_root(&self) -> &Path {
        &self.inner.library_root
    }

    pub fn store(&self) -> &LocalStore {
        &self.inner.store
    }

    pub fn remote(&self) -> &Arc<dyn CatalogRemote> {
        &self.inner.remote
    }

    fn sync_context(&self) -> SyncContext<'_> {
        SyncContext {
            store: &self.inner.store,
            credentials: self.inner.credentials.as_ref(),
            device_id: self.inner.device_id,
            library_root: &self.inner.library_root,
            remote: self.inner.remote.as_ref(),
            r2_http: &self.inner.r2_http,
            fs_ops: self.inner.fs_ops.as_ref(),
            fs_ops_arc: Some(self.inner.fs_ops.clone()),
            discovery: self.inner.discovery.as_ref(),
            discovery_arc: Some(self.inner.discovery.clone()),
            discovery_timeout: self.inner.discovery_timeout,
            retry_policy: self.inner.retry_policy,
        }
    }

    fn disk_context(&self) -> SyncDiskContext<'_> {
        SyncDiskContext {
            store: &self.inner.store,
            library_root: &self.inner.library_root,
            fs_ops: self.inner.fs_ops.as_ref(),
            deferred_count: 0,
            warnings: Vec::new(),
        }
    }

    /// Runs a full trigger-first sync session with default [`SyncRunOptions`].
    pub async fn sync(&self) -> Result<SyncSummary, CoreError> {
        self.sync_with(SyncRunOptions::default()).await
    }

    /// Runs a full trigger-first sync session with per-run [`SyncRunOptions`] while preserving session adapters.
    pub async fn sync_with(&self, opts: SyncRunOptions<'_>) -> Result<SyncSummary, CoreError> {
        let ctx = self.sync_context();
        run_sync_with_context(&ctx, opts).await
    }

    /// Builds a non-mutating seed reconciliation plan from `GET /catalog/snapshot` and `<Library Root>`.
    pub async fn plan_seed_reconciliation(&self) -> Result<SeedReconcilePlan, CoreError> {
        self.plan_seed_reconciliation_with_options(None, None).await
    }

    /// Builds a non-mutating seed reconciliation plan with live progress and cooperative cancellation.
    pub async fn plan_seed_reconciliation_with_options(
        &self,
        progress: Option<SyncObserver>,
        cancel: Option<SyncCancelToken>,
    ) -> Result<SeedReconcilePlan, CoreError> {
        let reporter = SyncReporter::new(progress, cancel);
        plan_seed_reconciliation_with_progress(
            &self.inner.library_root,
            self.inner.remote.as_ref(),
            &reporter,
        )
        .await
    }

    /// Applies a confirmed [`SeedReconcilePlan`] using the session's `FsOps` and `CatalogRemote`.
    pub async fn apply_seed_reconciliation(
        &self,
        plan: SeedReconcilePlan,
    ) -> Result<SeedReconcileOutcome, CoreError> {
        self.apply_seed_reconciliation_with_options(plan, None, None)
            .await
    }

    /// Applies a confirmed [`SeedReconcilePlan`] with live progress and cooperative cancellation.
    pub async fn apply_seed_reconciliation_with_options(
        &self,
        plan: SeedReconcilePlan,
        progress: Option<SyncObserver>,
        cancel: Option<SyncCancelToken>,
    ) -> Result<SeedReconcileOutcome, CoreError> {
        let reporter = SyncReporter::new(progress, cancel);
        apply_seed_reconciliation_with_progress(
            &self.inner.store,
            &self.inner.library_root,
            self.inner.fs_ops.as_ref(),
            self.inner.remote.as_ref(),
            plan,
            &reporter,
        )
        .await
    }

    /// Plans, prompts via `confirm`, and applies seed reconciliation using the session's adapters.
    pub async fn reconcile_seed_library<F>(
        &self,
        confirm: F,
    ) -> Result<SeedReconcileOutcome, CoreError>
    where
        F: FnOnce(&SeedReconcileSummary) -> bool,
    {
        let ctx = self.sync_context();
        reconcile_seed_library_with(&ctx, confirm).await
    }

    /// Resolves a **Sync Conflict**, pulls revert deltas, and materializes them using the session's `FsOps`.
    pub async fn resolve_conflict(
        &self,
        conflict_id: Uuid,
        action: ConflictResolution,
    ) -> Result<ResolveConflictResponse, CoreError> {
        let ctx = self.sync_context();
        resolve_conflict_with_ctx(&ctx, conflict_id, action).await
    }

    /// Dismisses a near-duplicate **Track** pair and materializes deltas using the session's `FsOps`.
    pub async fn ignore_duplicate_pair(
        &self,
        track_a_id: Uuid,
        track_b_id: Uuid,
    ) -> Result<DuplicateIgnoreResponse, CoreError> {
        let ctx = self.sync_context();
        ignore_duplicate_pair_with_ctx(&ctx, track_a_id, track_b_id).await
    }

    /// Removes a dismissed near-duplicate **Track** pair and materializes deltas using the session's `FsOps`.
    pub async fn remove_duplicate_ignore(
        &self,
        track_a_id: Uuid,
        track_b_id: Uuid,
    ) -> Result<DeleteDuplicateIgnoreResponse, CoreError> {
        let ctx = self.sync_context();
        remove_duplicate_ignore_with_ctx(&ctx, track_a_id, track_b_id).await
    }

    /// Consolidates near-duplicate **Tracks** using the session's `FsOps` and `CatalogRemote`.
    pub async fn consolidate_duplicates(
        &self,
        kept_track_id: Uuid,
        dropped_track_ids: &[Uuid],
    ) -> Result<ConsolidateDuplicatesResponse, CoreError> {
        let ctx = self.sync_context();
        consolidate_duplicates_with_ctx(&ctx, kept_track_id, dropped_track_ids).await
    }

    /// Reversibly restores a trashed **Track** using the session's `FsOps` and `CatalogRemote`.
    pub async fn restore_trashed_track(&self, track_id: Uuid) -> Result<Track, CoreError> {
        let ctx = self.sync_context();
        restore_trashed_track_with_ctx(&ctx, track_id).await
    }

    /// Scans `<Library Root>/<Playlist>/<Track>` audio entries using the session's `FsOps`.
    pub fn scan_library(&self) -> Result<ScanSummary, CoreError> {
        scan_library_with_fs(
            &self.inner.store,
            &self.inner.library_root,
            self.inner.fs_ops.as_ref(),
        )
    }

    /// Updates embedded tags and/or **Catalog**-only fields using the session's `FsOps`.
    pub fn update_track_tags(
        &self,
        track_id: Uuid,
        updates: &[(&str, Option<&str>)],
        cover_art: Option<&CoverArtData>,
    ) -> Result<Vec<String>, CoreError> {
        let mut ctx = self.disk_context();
        update_track_tags_with(&mut ctx, self.inner.device_id, track_id, updates, cover_art)
    }

    /// Updates a **Track**'s **Canonical Filename** using the session's `FsOps`.
    pub fn update_canonical_filename(
        &self,
        track_id: Uuid,
        new_filename: &str,
    ) -> Result<String, CoreError> {
        let mut ctx = self.disk_context();
        update_canonical_filename_with(&mut ctx, self.inner.device_id, track_id, new_filename)
    }

    /// Creates a new **Playlist** using the session's `FsOps` and queues sync outbox.
    pub fn create_playlist(&self, raw_name: &str) -> Result<crate::Playlist, CoreError> {
        super::library::create_playlist_with(
            &self.inner.store,
            self.inner.device_id,
            &self.inner.library_root,
            self.inner.fs_ops.as_ref(),
            raw_name,
        )
    }

    /// Renames an active **Playlist** using the session's `FsOps` and queues sync outbox.
    pub fn rename_playlist(
        &self,
        playlist_id: Uuid,
        raw_new_name: &str,
    ) -> Result<crate::RenamePlaylistResult, CoreError> {
        let mut ctx = self.disk_context();
        super::library::rename_playlist_with(
            &mut ctx,
            self.inner.device_id,
            playlist_id,
            raw_new_name,
        )
    }

    /// Tombstones an active **Playlist** using the session's `FsOps`, cascading orphaned **Tracks** to trash.
    pub fn tombstone_playlist(&self, playlist_id: Uuid) -> Result<Vec<String>, CoreError> {
        let mut ctx = self.disk_context();
        super::library::tombstone_playlist_with(&mut ctx, self.inner.device_id, playlist_id)
    }

    /// Applies a uniform [`crate::BatchTrackUpdate`] across `track_ids` using the session's `FsOps`.
    pub fn batch_update_tracks(
        &self,
        track_ids: &[Uuid],
        update: &crate::BatchTrackUpdate<'_>,
    ) -> Result<crate::BatchTrackUpdateResult, CoreError> {
        let mut ctx = self.disk_context();
        super::library::batch_update_tracks_with(&mut ctx, self.inner.device_id, track_ids, update)
    }

    /// Mints a short-lived, single-use pairing code via the session's [`CatalogRemote`].
    pub async fn mint_pairing_code(
        &self,
        ttl_secs: Option<u64>,
    ) -> Result<CreatePairingCodeResponse, CoreError> {
        self.inner
            .remote
            .create_pairing_code(&CreatePairingCodeRequest { ttl_secs })
            .await
    }

    /// Lists active **Devices** and fleet health via the session's [`CatalogRemote`].
    pub async fn list_devices(&self) -> Result<Vec<DeviceInfo>, CoreError> {
        let body = self.inner.remote.list_devices().await?;
        Ok(body.devices)
    }

    /// Rotates this **Device**'s LAN TLS identity and publishes the fingerprint via [`CatalogRemote`].
    pub async fn rotate_tls_identity(&self) -> Result<DeviceInfo, CoreError> {
        rotate_tls_identity_with(
            self.inner.device_id,
            self.inner.credentials.as_ref(),
            self.inner.remote.as_ref(),
        )
        .await
    }

    /// Revokes `target_device_id` via the session's [`CatalogRemote`].
    pub async fn revoke_device(
        &self,
        target_device_id: Uuid,
    ) -> Result<RevokeDeviceResponse, CoreError> {
        self.inner.remote.revoke_device(target_device_id).await
    }

    /// Starts a LAN P2P serve session using the session's `DeviceDiscovery` and `CatalogRemote`.
    pub async fn start_serve_session(&self, opts: ServeOptions) -> Result<ServeSession, CoreError> {
        start_serve_session_with(
            ServeSessionTarget {
                store: &self.inner.store,
                credentials: self.inner.credentials.as_ref(),
                device_id: self.inner.device_id,
                library_root: self.inner.library_root.clone(),
                remote: self.inner.remote.clone(),
                discovery: self.inner.discovery.as_ref(),
            },
            opts,
        )
        .await
    }
}
