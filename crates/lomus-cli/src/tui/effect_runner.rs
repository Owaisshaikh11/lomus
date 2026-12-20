use super::app::{
    AppEffect, AppMessage, CoverArtUpdateOutcome, TuiApp, TuiBackend, TuiSyncOutcome,
};
use super::onboarding::{
    LibraryRootProbe, MintedPairQr, OnboardingMode, build_qr_lines, probe_library_root,
};
use super::ports::resolve_track_local_path;
use super::state::LibraryData;
use super::sync_view::FleetSnapshot;
use chrono::Utc;
use lomus_core::{
    CoreError, DiscoverySource, InitOptions, PairOptions, ServeOptions, ServeSession, SyncObserver,
    SyncProgressEvent, SyncSession, build_pairing_uri, cover_art_from_file, parse_image_dimensions,
};
use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::{Mutex, Notify, mpsc};
use uuid::Uuid;

/// Summary of messages processed while draining [`TuiEffectRunner`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EffectDrainReport {
    pub total_messages: usize,
    pub progress_messages: usize,
}

impl EffectDrainReport {
    fn record(&mut self, msg: &AppMessage) {
        self.total_messages += 1;
        if matches!(msg, AppMessage::SyncProgress { .. }) {
            self.progress_messages += 1;
        }
    }
}

struct InFlightGuard {
    in_flight: Arc<AtomicUsize>,
    idle_notify: Arc<Notify>,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if self.in_flight.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.idle_notify.notify_waiters();
        }
    }
}

/// Headless effect dispatcher and message loop used by both `run_tui_loop` and integration tests.
pub struct TuiEffectRunner {
    backend: TuiBackend,
    tx: mpsc::UnboundedSender<AppMessage>,
    rx: mpsc::UnboundedReceiver<AppMessage>,
    stream_progress: bool,
    in_flight: Arc<AtomicUsize>,
    idle_notify: Arc<Notify>,
    active_serve: Arc<Mutex<Option<ServeSession>>>,
}

impl TuiEffectRunner {
    /// Creates a new [`TuiEffectRunner`] with live `SyncProgress` streaming enabled.
    pub fn new(backend: TuiBackend) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        Self {
            backend,
            tx,
            rx,
            stream_progress: true,
            in_flight: Arc::new(AtomicUsize::new(0)),
            idle_notify: Arc::new(Notify::new()),
            active_serve: Arc::new(Mutex::new(None)),
        }
    }

    /// Gracefully shuts down any active LAN P2P [`ServeSession`] before exiting.
    pub async fn shutdown_active_serve(&self) {
        let session = self.active_serve.lock().await.take();
        if let Some(session) = session {
            session.shutdown().await;
        }
    }

    /// Disables intermediate `SyncProgress` event streaming for this runner.
    pub fn without_progress(mut self) -> Self {
        self.stream_progress = false;
        self
    }

    /// Returns a clone of the message sender for injecting synthetic messages in tests.
    pub fn sender(&self) -> mpsc::UnboundedSender<AppMessage> {
        self.tx.clone()
    }

    /// Spawns non-blocking background work for `effect` and tracks it as in-flight.
    pub fn spawn(&self, effect: AppEffect) {
        self.in_flight.fetch_add(1, Ordering::SeqCst);
        let guard = InFlightGuard {
            in_flight: Arc::clone(&self.in_flight),
            idle_notify: Arc::clone(&self.idle_notify),
        };
        let progress_tx = self.stream_progress.then_some(&self.tx);
        spawn_effect_with_guard(
            &self.backend,
            &self.tx,
            progress_tx,
            Arc::clone(&self.active_serve),
            effect,
            guard,
        );
    }

    /// Spawns `effect` if `Some`.
    pub fn spawn_opt(&self, effect: Option<AppEffect>) {
        if let Some(effect) = effect {
            self.spawn(effect);
        }
    }

    /// Awaits the next [`AppMessage`] from any spawned effect.
    pub async fn recv(&mut self) -> Option<AppMessage> {
        self.rx.recv().await
    }

    /// Attempts to receive a queued [`AppMessage`] without waiting.
    pub fn try_recv(&mut self) -> Option<AppMessage> {
        self.rx.try_recv().ok()
    }

    /// Applies `first` and coalesces any already-queued messages before the next redraw.
    pub fn apply_and_coalesce(&mut self, app: &mut TuiApp, first: AppMessage) {
        self.spawn_opt(app.apply_message(first));
        while let Ok(next_msg) = self.rx.try_recv() {
            self.spawn_opt(app.apply_message(next_msg));
        }
    }

    /// Applies `msg`, records it in `report`, and spawns any resulting follow-up effect.
    fn record_and_apply(&self, app: &mut TuiApp, msg: AppMessage, report: &mut EffectDrainReport) {
        report.record(&msg);
        self.spawn_opt(app.apply_message(msg));
    }

    /// Dispatches `initial` (if any) and drives all resulting messages and follow-up effects until idle.
    pub async fn dispatch_until_idle(
        &mut self,
        app: &mut TuiApp,
        initial: Option<AppEffect>,
    ) -> EffectDrainReport {
        self.spawn_opt(initial);
        let mut report = EffectDrainReport::default();

        loop {
            while let Ok(msg) = self.rx.try_recv() {
                self.record_and_apply(app, msg, &mut report);
            }

            let notified = self.idle_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            if self.in_flight.load(Ordering::SeqCst) == 0 {
                if let Ok(msg) = self.rx.try_recv() {
                    self.record_and_apply(app, msg, &mut report);
                    continue;
                }
                break;
            }

            tokio::select! {
                maybe_msg = self.rx.recv() => {
                    if let Some(msg) = maybe_msg {
                        self.record_and_apply(app, msg, &mut report);
                    } else {
                        break;
                    }
                }
                _ = &mut notified => {}
            }
        }

        report
    }
}

fn build_progress_observer(
    progress_tx: Option<&mpsc::UnboundedSender<AppMessage>>,
    request_id: u64,
) -> Option<SyncObserver> {
    progress_tx.map(|ptx| {
        let ptx = ptx.clone();
        Arc::new(move |event: SyncProgressEvent| {
            let _ = ptx.send(AppMessage::SyncProgress { request_id, event });
        }) as SyncObserver
    })
}

fn spawn_effect_with_guard(
    backend: &TuiBackend,
    tx: &mpsc::UnboundedSender<AppMessage>,
    progress_tx: Option<&mpsc::UnboundedSender<AppMessage>>,
    active_serve: Arc<Mutex<Option<ServeSession>>>,
    effect: AppEffect,
    guard: InFlightGuard,
) {
    let backend = backend.clone();
    let tx = tx.clone();
    let progress_tx = progress_tx.cloned();
    tokio::spawn(async move {
        let _guard = guard;
        match effect {
            AppEffect::LoadSnapshot { request_id } => {
                let b = backend.clone();
                let result = tokio::task::spawn_blocking(move || {
                    b.load_library_data().map_err(|e| e.to_string())
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
                let _ = tx.send(AppMessage::SnapshotLoaded { request_id, result });
            }
            AppEffect::RunInteractiveSync { request_id, cancel } => {
                let observer = build_progress_observer(progress_tx.as_ref(), request_id);
                match backend.run_sync_interactive(observer, Some(cancel)).await {
                    Ok(TuiSyncOutcome::NeedsSeedReconcileConfirm(plan)) => {
                        let _ = tx.send(AppMessage::SyncNeedsSeedReconcile { request_id, plan });
                    }
                    Ok(TuiSyncOutcome::Completed(msg)) => {
                        send_sync_finished(&backend, &tx, request_id, Ok(msg)).await;
                    }
                    Err(err) => {
                        send_sync_finished(&backend, &tx, request_id, Err(err.to_string())).await;
                    }
                }
            }
            AppEffect::ApplySeedReconcileAndSync {
                request_id,
                plan,
                cancel,
            } => {
                let observer = build_progress_observer(progress_tx.as_ref(), request_id);
                let result = backend
                    .apply_seed_reconciliation_and_sync(*plan, observer, Some(cancel))
                    .await
                    .map_err(|e| e.to_string());
                send_sync_finished(&backend, &tx, request_id, result).await;
            }
            AppEffect::ProbeLibraryRoot { request_id, path } => {
                let probe = tokio::task::spawn_blocking(move || probe_library_root(&path))
                    .await
                    .unwrap_or_else(|e| LibraryRootProbe {
                        path: String::new(),
                        exists: false,
                        is_dir: false,
                        playlist_count: 0,
                        audio_file_count: 0,
                        error: Some(e.to_string()),
                    });
                let _ = tx.send(AppMessage::LibraryRootProbed { request_id, probe });
            }
            AppEffect::BrowseLibraryRoot {
                request_id,
                initial,
            } => {
                let result = backend.directory_picker.pick_directory(initial).await;
                let _ = tx.send(AppMessage::DirectoryPicked { request_id, result });
            }
            AppEffect::OnboardingInit { request_id, params } => {
                let lib_root = params.library_root.clone();
                let auth_backend = backend.clone();
                spawn_onboarding_auth(
                    &backend,
                    &tx,
                    request_id,
                    OnboardingMode::Init,
                    lib_root,
                    async move {
                        let adapters = auth_backend.session_adapters();
                        SyncSession::init_with(
                            auth_backend.store,
                            auth_backend.credentials,
                            InitOptions {
                                server_url: &params.server_url,
                                name: &params.device_name,
                                platform: &params.platform,
                                bootstrap_secret: &params.bootstrap_secret,
                                library_root: &params.library_root,
                            },
                            adapters,
                        )
                        .await
                        .map(|(_session, resp)| resp.catalog_seq)
                        .map_err(|e| e.to_string())
                    },
                )
                .await;
            }
            AppEffect::OnboardingPair { request_id, params } => {
                let lib_root = params.library_root.clone();
                let auth_backend = backend.clone();
                spawn_onboarding_auth(
                    &backend,
                    &tx,
                    request_id,
                    OnboardingMode::Pair,
                    lib_root,
                    async move {
                        let adapters = auth_backend.session_adapters();
                        SyncSession::pair_with(
                            auth_backend.store,
                            auth_backend.credentials,
                            PairOptions {
                                server_url: &params.server_url,
                                code: &params.code,
                                name: &params.device_name,
                                platform: &params.platform,
                                library_root: &params.library_root,
                            },
                            adapters,
                        )
                        .await
                        .map(|(_session, resp)| resp.catalog_seq)
                        .map_err(|e| e.to_string())
                    },
                )
                .await;
            }
            AppEffect::MintPairingCode {
                request_id,
                server_url,
            } => {
                let result = async {
                    let session = backend.open_session()?;
                    let minted = session.mint_pairing_code(None).await?;
                    let uri = build_pairing_uri(&server_url, &minted.code);
                    let qr_lines = build_qr_lines(&uri, true).unwrap_or_default();
                    Ok::<_, CoreError>(MintedPairQr {
                        code: minted.code,
                        uri,
                        expires_at: minted.expires_at,
                        qr_lines,
                        copied: false,
                    })
                }
                .await
                .map_err(|e| e.to_string());
                let _ = tx.send(AppMessage::PairingCodeMinted { request_id, result });
            }
            AppEffect::PickAndReplaceCoverArt {
                request_id,
                track_id,
                initial_dir,
            } => {
                let picked = backend.image_picker.pick_image(initial_dir).await;
                let (result, refreshed) = match picked {
                    Ok(None) => (Ok(None), None),
                    Err(err) => (Err(err), None),
                    Ok(Some(path)) => {
                        let b = backend.clone();
                        match tokio::task::spawn_blocking(move || {
                            let art = cover_art_from_file(&path)?;
                            let dims = parse_image_dimensions(&art.bytes)
                                .map(|d| format!("{}x{} · ", d.width, d.height))
                                .unwrap_or_default();
                            let summary = format!(
                                "Updated Cover Art ({dims}{} · {} bytes)",
                                art.mime_type,
                                art.bytes.len()
                            );
                            let session = b.open_session()?;
                            let warnings = session.update_track_tags(
                                track_id,
                                &[("cover_art_hash", Some(&art.art_hash))],
                                Some(&art),
                            )?;
                            let refreshed = b.load_library_data().map_err(|e| e.to_string());
                            Ok::<_, CoreError>((
                                CoverArtUpdateOutcome { summary, warnings },
                                refreshed,
                            ))
                        })
                        .await
                        {
                            Ok(Ok((outcome, refreshed))) => (Ok(Some(outcome)), Some(refreshed)),
                            Ok(Err(err)) => (Err(err.to_string()), None),
                            Err(err) => (Err(err.to_string()), None),
                        }
                    }
                };
                let _ = tx.send(AppMessage::CoverArtReplaced {
                    request_id,
                    result,
                    refreshed,
                });
            }
            AppEffect::OpenInExternalPlayer {
                request_id,
                local_paths,
            } => {
                let result = run_external_handoff(backend, local_paths, |launcher, target| {
                    launcher
                        .open_in_player(target)
                        .map(|name| format!("Opened in {name}"))
                })
                .await;
                let _ = tx.send(AppMessage::ExternalHandoffFinished { request_id, result });
            }
            AppEffect::ShowInFolder {
                request_id,
                local_paths,
            } => {
                let result = run_external_handoff(backend, local_paths, |launcher, target| {
                    launcher.show_in_folder(target)
                })
                .await;
                let _ = tx.send(AppMessage::ExternalHandoffFinished { request_id, result });
            }
            AppEffect::RefreshFleet { request_id } => {
                let result = refresh_fleet_snapshot(&backend).await;
                let _ = tx.send(AppMessage::FleetRefreshed { request_id, result });
            }
            AppEffect::StartLanServe { request_id } => {
                let result = start_lan_serve_effect(&backend, &active_serve).await;
                let _ = tx.send(AppMessage::LanServeStarted { request_id, result });
            }
            AppEffect::StopLanServe { request_id } => {
                let session = active_serve.lock().await.take();
                let addr = if let Some(session) = session {
                    let local_addr = session.local_addr;
                    session.shutdown().await;
                    Some(local_addr)
                } else {
                    None
                };
                let _ = tx.send(AppMessage::LanServeStopped {
                    request_id,
                    result: Ok(addr),
                });
            }
            AppEffect::RevokeDevice {
                request_id,
                device_id,
                device_name,
            } => {
                let result = async {
                    let session = backend.open_session()?;
                    session.revoke_device(device_id).await
                }
                .await
                .map_err(|e| e.to_string());
                let fleet = if result.is_ok() {
                    Some(refresh_fleet_snapshot(&backend).await)
                } else {
                    None
                };
                let _ = tx.send(AppMessage::DeviceRevoked {
                    request_id,
                    device_name,
                    result,
                    fleet,
                });
            }
            AppEffect::PlanSeedReconcile { request_id, cancel } => {
                let result = async {
                    let session = backend.open_session()?;
                    session
                        .plan_seed_reconciliation_with_options(None, Some(cancel))
                        .await
                        .map(Box::new)
                }
                .await
                .map_err(|e| e.to_string());
                let _ = tx.send(AppMessage::SeedReconcilePlanned { request_id, result });
            }
            AppEffect::RestoreTrashTrack {
                request_id,
                track_id,
                target_playlist_ids,
                label,
            } => {
                let result = async {
                    let session = backend.open_session()?;
                    session
                        .restore_trashed_track_to_playlists(track_id, &target_playlist_ids)
                        .await
                        .map(|res| res.warnings)
                }
                .await
                .map_err(|e| e.to_string());
                let refreshed = if result.is_ok() {
                    Some(reload_library_data(&backend).await)
                } else {
                    None
                };
                let _ = tx.send(AppMessage::TrashTrackRestored {
                    request_id,
                    label,
                    result,
                    refreshed,
                });
            }
            AppEffect::PurgeTrashEntry {
                request_id,
                track_id,
                label,
            } => {
                let b = backend.clone();
                let result = tokio::task::spawn_blocking(move || {
                    let session = b.open_session()?;
                    session.purge_trashed_track_now(track_id)
                })
                .await
                .unwrap_or_else(|e| Err(CoreError::Io(std::io::Error::other(e.to_string()))))
                .map_err(|e| e.to_string());
                let refreshed = if result.is_ok() {
                    Some(reload_library_data(&backend).await)
                } else {
                    None
                };
                let _ = tx.send(AppMessage::TrashEntryPurged {
                    request_id,
                    label,
                    result,
                    refreshed,
                });
            }
            AppEffect::ResolveConflict {
                request_id,
                conflict_id,
                action,
                label,
            } => {
                let result = async {
                    let session = backend.open_session()?;
                    session.resolve_conflict(conflict_id, action).await
                }
                .await
                .map_err(|e| e.to_string());
                let refreshed = if result.is_ok() {
                    Some(reload_library_data(&backend).await)
                } else {
                    None
                };
                let _ = tx.send(AppMessage::ConflictResolved {
                    request_id,
                    label,
                    action,
                    result,
                    refreshed,
                });
            }
            AppEffect::ConsolidateDuplicates {
                request_id,
                kept_track_id,
                dropped_track_ids,
                label,
            } => {
                let result = async {
                    let session = backend.open_session()?;
                    session
                        .consolidate_duplicates(kept_track_id, &dropped_track_ids)
                        .await
                }
                .await
                .map_err(|e| e.to_string());
                let refreshed = if result.is_ok() {
                    Some(reload_library_data(&backend).await)
                } else {
                    None
                };
                let _ = tx.send(AppMessage::DuplicatesConsolidated {
                    request_id,
                    label,
                    result,
                    refreshed,
                });
            }
            AppEffect::IgnoreDuplicatePair {
                request_id,
                track_a_id,
                track_b_id,
                label,
            } => {
                let result = async {
                    let session = backend.open_session()?;
                    session.ignore_duplicate_pair(track_a_id, track_b_id).await
                }
                .await
                .map_err(|e| e.to_string());
                let refreshed = if result.is_ok() {
                    Some(reload_library_data(&backend).await)
                } else {
                    None
                };
                let _ = tx.send(AppMessage::DuplicatePairIgnored {
                    request_id,
                    label,
                    result,
                    refreshed,
                });
            }
        }
    });
}

async fn reload_library_data(backend: &TuiBackend) -> Result<LibraryData, String> {
    let b = backend.clone();
    tokio::task::spawn_blocking(move || b.load_library_data().map_err(|e| e.to_string()))
        .await
        .unwrap_or_else(|e| Err(e.to_string()))
}

async fn refresh_fleet_snapshot(backend: &TuiBackend) -> Result<FleetSnapshot, String> {
    let session = backend.open_session().map_err(|e| e.to_string())?;
    let fleet = session
        .list_devices_with_seq()
        .await
        .map_err(|e| e.to_string())?;
    let discover_session = session.clone();
    let discovered = tokio::task::spawn_blocking(move || {
        discover_session
            .discover_lan_devices(Duration::from_millis(600))
            .unwrap_or_default()
    })
    .await
    .unwrap_or_default();
    let mut lan_devices: HashMap<Uuid, DiscoverySource> = HashMap::new();
    for dev in discovered {
        lan_devices.insert(dev.device_id, dev.source);
    }
    Ok(FleetSnapshot {
        devices: fleet.devices,
        current_seq: fleet.current_seq,
        lan_devices,
        fetched_at: Utc::now(),
    })
}

async fn start_lan_serve_effect(
    backend: &TuiBackend,
    active_serve: &Arc<Mutex<Option<ServeSession>>>,
) -> Result<super::sync_view::LanServeMeta, String> {
    let mut guard = active_serve.lock().await;
    if let Some(existing) = guard.as_ref() {
        return Ok(super::sync_view::LanServeMeta {
            local_addr: existing.local_addr,
            fingerprint: existing.fingerprint.clone(),
        });
    }
    let session = backend.open_session().map_err(|e| e.to_string())?;
    let serve = session
        .start_serve_session(ServeOptions {
            bind_addr: "0.0.0.0:0".parse().expect("valid socket addr"),
            advertise_addr: None,
            enable_mdns: true,
            register_tailscale_fallback: true,
        })
        .await
        .map_err(|e| e.to_string())?;
    let meta = super::sync_view::LanServeMeta {
        local_addr: serve.local_addr,
        fingerprint: serve.fingerprint.clone(),
    };
    *guard = Some(serve);
    Ok(meta)
}

async fn run_external_handoff<F>(
    backend: TuiBackend,
    local_paths: Vec<String>,
    op: F,
) -> Result<String, String>
where
    F: FnOnce(&dyn crate::tui::ports::ExternalLauncher, &std::path::Path) -> Result<String, String>
        + Send
        + 'static,
{
    tokio::task::spawn_blocking(move || {
        let lib_root = backend
            .store
            .get_library_root()
            .map_err(|e| e.to_string())?;
        let Some(target) = resolve_track_local_path(lib_root.as_deref(), &local_paths) else {
            return Err("No local audio file found for this Track".to_string());
        };
        op(&*backend.external_launcher, &target)
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()))
}

async fn send_sync_finished(
    backend: &TuiBackend,
    tx: &mpsc::UnboundedSender<AppMessage>,
    request_id: u64,
    result: Result<String, String>,
) {
    let (refreshed, probe) = load_data_and_registered_probe(backend).await;
    let _ = tx.send(AppMessage::SyncFinished {
        request_id,
        result,
        refreshed,
        probe,
    });
}

async fn spawn_onboarding_auth<F>(
    backend: &TuiBackend,
    tx: &mpsc::UnboundedSender<AppMessage>,
    request_id: u64,
    mode: OnboardingMode,
    library_root: PathBuf,
    auth_future: F,
) where
    F: Future<Output = Result<i64, String>>,
{
    let result = match std::fs::create_dir_all(&library_root) {
        Ok(()) => auth_future.await,
        Err(err) => Err(format!("Cannot prepare Library Root: {err}")),
    };
    let (refreshed, probe) = load_data_and_probe(backend, &library_root).await;
    let _ = tx.send(AppMessage::OnboardingAuthFinished {
        request_id,
        mode,
        result,
        refreshed,
        probe,
    });
}

async fn load_data_and_probe(
    backend: &TuiBackend,
    library_root: &std::path::Path,
) -> (Result<LibraryData, String>, LibraryRootProbe) {
    let b = backend.clone();
    let root = library_root.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let data = b.load_library_data().map_err(|e| e.to_string());
        let probe = probe_library_root(&root);
        (data, probe)
    })
    .await
    .unwrap_or_else(|e| {
        (
            Err(e.to_string()),
            LibraryRootProbe {
                path: library_root.to_string_lossy().into_owned(),
                exists: false,
                is_dir: false,
                playlist_count: 0,
                audio_file_count: 0,
                error: Some(e.to_string()),
            },
        )
    })
}

async fn load_data_and_registered_probe(
    backend: &TuiBackend,
) -> (Result<LibraryData, String>, Option<LibraryRootProbe>) {
    let b = backend.clone();
    tokio::task::spawn_blocking(move || {
        let data = b.load_library_data().map_err(|e| e.to_string());
        let probe = data
            .as_ref()
            .ok()
            .and_then(|d| d.library_root.as_deref())
            .map(probe_library_root);
        (data, probe)
    })
    .await
    .unwrap_or_else(|e| (Err(e.to_string()), None))
}
