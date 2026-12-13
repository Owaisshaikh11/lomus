use super::conflicts::resolve_conflict_with_ctx;
use super::devices::{
    InitOptions, PairOptions, init_device, list_devices_with, mint_pairing_code_with, pair_device,
    revoke_device_with, rotate_tls_identity_with,
};
use super::hygiene::{
    consolidate_duplicates_with_ctx, ignore_duplicate_pair_with_ctx,
    remove_duplicate_ignore_with_ctx, restore_trashed_track_with_ctx,
};
use super::push::{update_canonical_filename_with, update_track_tags_with};
use super::seed_reconcile::{
    SeedReconcileOutcome, SeedReconcilePlan, SeedReconcileSummary,
    apply_seed_reconciliation_with_remote, plan_seed_reconciliation_with,
    reconcile_seed_library_with,
};
use super::{
    SyncContext, SyncDiskContext, SyncSummary, TransferRetryPolicy, run_sync_with_context,
};
use crate::audio::CoverArtData;
use crate::credentials::CredentialStore;
use crate::domain::{ConflictResolution, ScanSummary, SyncMode, Track};
use crate::error::CoreError;
use crate::fs_ops::{FsOps, RealFsOps};
use crate::p2p::{
    DeviceDiscovery, MdnsDeviceDiscovery, ServeOptions, ServeSession, start_serve_session_with,
};
use crate::protocol::{
    ConsolidateDuplicatesResponse, CreatePairingCodeResponse, DeleteDuplicateIgnoreResponse,
    DeviceInfo, DuplicateIgnoreResponse, InitDeviceResponse, ResolveConflictResponse,
    RevokeDeviceResponse,
};
use crate::remote::{CatalogRemote, HttpCatalogRemote};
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
    pub fs_ops: Arc<dyn FsOps>,
    pub discovery: Arc<dyn DeviceDiscovery>,
    pub discovery_timeout: Duration,
    pub retry_policy: TransferRetryPolicy,
}

impl Default for SessionAdapters {
    fn default() -> Self {
        Self {
            remote: None,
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
}

impl fmt::Debug for SyncRunOptions<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SyncRunOptions")
            .field("sync_mode", &self.sync_mode)
            .field("has_reconcile_confirm", &self.reconcile_confirm.is_some())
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
        let device_id = store.get_device_id()?.ok_or(CoreError::NotInitialized)?;
        let raw_server_url = store.get_server_url()?.ok_or(CoreError::NotInitialized)?;
        let server_url = raw_server_url.trim_end_matches('/').to_string();
        if server_url.is_empty() {
            return Err(CoreError::NotInitialized);
        }
        let library_root = store.get_library_root()?.ok_or(CoreError::NotInitialized)?;
        if library_root.as_os_str().is_empty() {
            return Err(CoreError::NotInitialized);
        }
        let token = credentials
            .load_token(device_id)?
            .ok_or(CoreError::NotInitialized)?;

        let (remote, r2_http): (Arc<dyn CatalogRemote>, reqwest::Client) = match adapters.remote {
            Some(custom_remote) => (custom_remote, reqwest::Client::new()),
            None => {
                let http_remote = HttpCatalogRemote::new(server_url.clone(), token);
                let r2_http = http_remote.http_client().clone();
                (Arc::new(http_remote), r2_http)
            }
        };

        Ok(Self {
            inner: Arc::new(SyncSessionInner {
                store,
                credentials,
                device_id,
                server_url,
                library_root,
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
        let resp = init_device(&store, credentials.as_ref(), opts).await?;
        let session = Self::open(store, credentials)?;
        Ok((session, resp))
    }

    /// Redeems a pairing code via `POST /devices/pair` and opens a [`SyncSession`] for the **Device**.
    pub async fn pair(
        store: LocalStore,
        credentials: Arc<dyn CredentialStore>,
        opts: PairOptions<'_>,
    ) -> Result<(Self, InitDeviceResponse), CoreError> {
        let resp = pair_device(&store, credentials.as_ref(), opts).await?;
        let session = Self::open(store, credentials)?;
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
            discovery: self.inner.discovery.as_ref(),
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
        plan_seed_reconciliation_with(&self.inner.library_root, self.inner.remote.as_ref()).await
    }

    /// Applies a confirmed [`SeedReconcilePlan`] using the session's `FsOps` and `CatalogRemote`.
    pub async fn apply_seed_reconciliation(
        &self,
        plan: SeedReconcilePlan,
    ) -> Result<SeedReconcileOutcome, CoreError> {
        apply_seed_reconciliation_with_remote(
            &self.inner.store,
            &self.inner.library_root,
            self.inner.fs_ops.as_ref(),
            self.inner.remote.as_ref(),
            plan,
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

    /// Mints a short-lived, single-use pairing code via the session's [`CatalogRemote`].
    pub async fn mint_pairing_code(
        &self,
        ttl_secs: Option<u64>,
    ) -> Result<CreatePairingCodeResponse, CoreError> {
        mint_pairing_code_with(self.inner.remote.as_ref(), ttl_secs).await
    }

    /// Lists active **Devices** and fleet health via the session's [`CatalogRemote`].
    pub async fn list_devices(&self) -> Result<Vec<DeviceInfo>, CoreError> {
        list_devices_with(self.inner.remote.as_ref()).await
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
        revoke_device_with(self.inner.remote.as_ref(), target_device_id).await
    }

    /// Starts a LAN P2P serve session using the session's `DeviceDiscovery` and `CatalogRemote`.
    pub async fn start_serve_session(&self, opts: ServeOptions) -> Result<ServeSession, CoreError> {
        let ctx = self.sync_context();
        start_serve_session_with(&ctx, self.inner.remote.clone(), opts).await
    }
}
