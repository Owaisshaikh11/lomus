use super::conflicts::resolve_conflict;
use super::devices::{
    InitOptions, OnboardingOptions, PairOptions, register_device_with, rotate_tls_identity_with,
};
use super::hygiene::{
    consolidate_duplicates, ignore_duplicate_pair, remove_duplicate_ignore, restore_trashed_track,
    restore_trashed_track_to_playlists,
};
use super::progress::{SyncCancelToken, SyncObserver, SyncReporter};
use super::push::{
    update_canonical_filename_detailed_with, update_canonical_filename_with, update_track_tags_with,
};
use super::seed_reconcile::{
    SeedReconcileOutcome, SeedReconcilePlan, SeedReconcileSummary,
    apply_seed_reconciliation_with_progress, plan_seed_reconciliation_with_progress,
    reconcile_seed_library_with,
};
use super::{
    LoadedSyncIdentity, SyncDiskContext, SyncOutcome, SyncSummary, TransferRetryPolicy,
    apply_seed_reconciliation_and_sync, load_sync_identity, run_sync, run_sync_interactive,
};
use crate::audio::CoverArtData;
use crate::credentials::CredentialStore;
use crate::domain::{ConflictResolution, ScanSummary, SyncMode, Track};
use crate::error::CoreError;
use crate::fs_ops::{FsOps, RealFsOps};
use crate::p2p::{
    DeviceDiscovery, DiscoveredDevice, MdnsDeviceDiscovery, ServeOptions, ServeSession,
    ServeSessionTarget, start_serve_session_with,
};
use crate::protocol::{
    ConsolidateDuplicatesResponse, CreatePairingCodeRequest, CreatePairingCodeResponse,
    DeleteDuplicateIgnoreResponse, DeviceInfo, DevicesListResponse, DuplicateIgnoreResponse,
    InitDeviceResponse, ResolveConflictResponse, RevokeDeviceResponse,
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
pub struct SyncRunOptions {
    pub sync_mode: Option<SyncMode>,
    pub progress: Option<SyncObserver>,
    pub cancel: Option<SyncCancelToken>,
}

impl fmt::Debug for SyncRunOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SyncRunOptions")
            .field("sync_mode", &self.sync_mode)
            .field("has_progress", &self.progress.is_some())
            .field("has_cancel", &self.cancel.is_some())
            .finish()
    }
}

pub(crate) struct SyncSessionInner {
    pub store: LocalStore,
    pub credentials: Arc<dyn CredentialStore>,
    pub device_id: Uuid,
    pub server_url: String,
    pub library_root: PathBuf,
    pub remote: Arc<dyn CatalogRemote>,
    pub r2_http: reqwest::Client,
    pub fs_ops: Arc<dyn FsOps>,
    pub discovery: Arc<dyn DeviceDiscovery>,
    pub discovery_timeout: Duration,
    pub retry_policy: TransferRetryPolicy,
}

impl SyncSessionInner {
    pub(crate) fn disk_context(&self) -> SyncDiskContext<'_> {
        SyncDiskContext {
            store: &self.store,
            library_root: &self.library_root,
            fs_ops: self.fs_ops.as_ref(),
            deferred_count: 0,
            warnings: Vec::new(),
        }
    }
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
        Ok(Self::from_resolved(
            store,
            credentials,
            identity,
            None,
            adapters,
        ))
    }

    fn from_resolved(
        store: LocalStore,
        credentials: Arc<dyn CredentialStore>,
        identity: LoadedSyncIdentity,
        shared_http: Option<reqwest::Client>,
        adapters: SessionAdapters,
    ) -> Self {
        let (remote, r2_http): (Arc<dyn CatalogRemote>, reqwest::Client) = match adapters.remote {
            Some(custom_remote) => (custom_remote, shared_http.unwrap_or_default()),
            None => match shared_http {
                Some(http) => {
                    let http_remote = HttpCatalogRemote::with_client(
                        http.clone(),
                        identity.server_url.clone(),
                        identity.token,
                    );
                    (Arc::new(http_remote), http)
                }
                None => {
                    let http_remote =
                        HttpCatalogRemote::new(identity.server_url.clone(), identity.token);
                    let r2_http = http_remote.http_client().clone();
                    (Arc::new(http_remote), r2_http)
                }
            },
        };

        Self {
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
        }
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
        Self::onboard_with(store, credentials, OnboardingOptions::Init(opts), adapters).await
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
        Self::onboard_with(store, credentials, OnboardingOptions::Pair(opts), adapters).await
    }

    async fn onboard_with(
        store: LocalStore,
        credentials: Arc<dyn CredentialStore>,
        opts: OnboardingOptions<'_>,
        mut adapters: SessionAdapters,
    ) -> Result<(Self, InitDeviceResponse), CoreError> {
        let library_root = opts.library_root().to_path_buf();
        let registration = adapters
            .registration
            .take()
            .unwrap_or_else(|| Arc::new(HttpDeviceRegistration::new()));

        let (base_url, resp) =
            register_device_with(&store, credentials.as_ref(), registration.as_ref(), opts).await?;

        if adapters.remote.is_none() {
            adapters.remote = registration.connect_remote(&base_url, &resp);
        }

        let session = Self::from_resolved(
            store,
            credentials,
            LoadedSyncIdentity {
                device_id: resp.device_id,
                server_url: base_url,
                library_root,
                token: resp.bearer_token.clone(),
            },
            registration.http_client().cloned(),
            adapters,
        );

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

    /// Runs a full trigger-first sync session with default [`SyncRunOptions`].
    pub async fn sync(&self) -> Result<SyncSummary, CoreError> {
        self.sync_with(SyncRunOptions::default()).await
    }

    /// Runs a full trigger-first sync session with per-run [`SyncRunOptions`] while preserving session adapters.
    pub async fn sync_with(&self, opts: SyncRunOptions) -> Result<SyncSummary, CoreError> {
        run_sync(&self.inner, opts).await
    }

    /// Runs a non-blocking sync session that pauses before mutating DB or disk when seed
    /// reconciliation confirmation is needed.
    pub async fn sync_interactive(&self, opts: SyncRunOptions) -> Result<SyncOutcome, CoreError> {
        run_sync_interactive(&self.inner, opts).await
    }

    /// Applies a confirmed [`SeedReconcilePlan`] and finishes Phase 5 blob transfer and cleanup.
    pub async fn apply_seed_reconciliation_and_sync(
        &self,
        plan: SeedReconcilePlan,
        opts: SyncRunOptions,
    ) -> Result<SyncSummary, CoreError> {
        apply_seed_reconciliation_and_sync(&self.inner, plan, opts).await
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
        reconcile_seed_library_with(&self.inner, confirm).await
    }

    /// Resolves a **Sync Conflict**, pulls revert deltas, and materializes them using the session's `FsOps`.
    pub async fn resolve_conflict(
        &self,
        conflict_id: Uuid,
        action: ConflictResolution,
    ) -> Result<ResolveConflictResponse, CoreError> {
        resolve_conflict(&self.inner, conflict_id, action).await
    }

    /// Dismisses a near-duplicate **Track** pair and materializes deltas using the session's `FsOps`.
    pub async fn ignore_duplicate_pair(
        &self,
        track_a_id: Uuid,
        track_b_id: Uuid,
    ) -> Result<DuplicateIgnoreResponse, CoreError> {
        ignore_duplicate_pair(&self.inner, track_a_id, track_b_id).await
    }

    /// Removes a dismissed near-duplicate **Track** pair and materializes deltas using the session's `FsOps`.
    pub async fn remove_duplicate_ignore(
        &self,
        track_a_id: Uuid,
        track_b_id: Uuid,
    ) -> Result<DeleteDuplicateIgnoreResponse, CoreError> {
        remove_duplicate_ignore(&self.inner, track_a_id, track_b_id).await
    }

    /// Consolidates near-duplicate **Tracks** using the session's `FsOps` and `CatalogRemote`.
    pub async fn consolidate_duplicates(
        &self,
        kept_track_id: Uuid,
        dropped_track_ids: &[Uuid],
    ) -> Result<ConsolidateDuplicatesResponse, CoreError> {
        consolidate_duplicates(&self.inner, kept_track_id, dropped_track_ids).await
    }

    /// Reversibly restores a trashed **Track** using the session's `FsOps` and `CatalogRemote`.
    pub async fn restore_trashed_track(&self, track_id: Uuid) -> Result<Track, CoreError> {
        restore_trashed_track(&self.inner, track_id).await
    }

    /// Reversibly restores a trashed **Track** and optionally adds it to explicit target **Playlists**
    /// (for example when the original **Playlist** was deleted).
    pub async fn restore_trashed_track_to_playlists(
        &self,
        track_id: Uuid,
        target_playlist_ids: &[Uuid],
    ) -> Result<crate::domain::RestoreTrashedTrackResult, CoreError> {
        restore_trashed_track_to_playlists(&self.inner, track_id, target_playlist_ids).await
    }

    /// Immediately purges a single quarantined **Track** file from `<Library Root>/.lomus/trash/`
    /// and its `local_trash` index row.
    pub fn purge_trashed_track_now(&self, track_id: Uuid) -> Result<bool, CoreError> {
        self.inner.store.purge_local_trash_entry(
            track_id,
            &self.inner.library_root,
            self.inner.fs_ops.as_ref(),
        )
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
        let mut ctx = self.inner.disk_context();
        update_track_tags_with(&mut ctx, self.inner.device_id, track_id, updates, cover_art)
    }

    /// Updates a **Track**'s **Canonical Filename** using the session's `FsOps`.
    pub fn update_canonical_filename(
        &self,
        track_id: Uuid,
        new_filename: &str,
    ) -> Result<String, CoreError> {
        let mut ctx = self.inner.disk_context();
        update_canonical_filename_with(&mut ctx, self.inner.device_id, track_id, new_filename)
    }

    /// Updates a **Track**'s **Canonical Filename** and returns sanitization/collision flags plus
    /// any non-blocking `pending_fs_ops` deferral warnings.
    pub fn update_canonical_filename_detailed(
        &self,
        track_id: Uuid,
        new_filename: &str,
    ) -> Result<crate::RenameTrackFilenameResult, CoreError> {
        let mut ctx = self.inner.disk_context();
        update_canonical_filename_detailed_with(
            &mut ctx,
            self.inner.device_id,
            track_id,
            new_filename,
        )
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
        let mut ctx = self.inner.disk_context();
        super::library::rename_playlist_with(
            &mut ctx,
            self.inner.device_id,
            playlist_id,
            raw_new_name,
        )
    }

    /// Tombstones an active **Playlist** using the session's `FsOps`, cascading orphaned **Tracks** to trash.
    pub fn tombstone_playlist(&self, playlist_id: Uuid) -> Result<Vec<String>, CoreError> {
        let mut ctx = self.inner.disk_context();
        super::library::tombstone_playlist_with(&mut ctx, self.inner.device_id, playlist_id)
    }

    /// Applies a uniform [`crate::BatchTrackUpdate`] across `track_ids` using the session's `FsOps`.
    pub fn batch_update_tracks(
        &self,
        track_ids: &[Uuid],
        update: &crate::BatchTrackUpdate<'_>,
    ) -> Result<crate::BatchTrackUpdateResult, CoreError> {
        let mut ctx = self.inner.disk_context();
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

    /// Lists active **Devices**, pending delivery counts/bytes, and the server's authoritative **Catalog** `seq`.
    pub async fn list_devices_with_seq(&self) -> Result<DevicesListResponse, CoreError> {
        self.inner.remote.list_devices().await
    }

    /// Discovers reachable LAN/Tailscale **Devices** via the session's [`DeviceDiscovery`] adapter.
    pub fn discover_lan_devices(
        &self,
        timeout: Duration,
    ) -> Result<Vec<DiscoveredDevice>, CoreError> {
        self.inner.discovery.discover(self.inner.device_id, timeout)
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
