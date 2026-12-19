mod common;

use chrono::Utc;
use common::{TuiTestDriver, press};
use crossterm::event::KeyCode;
use lomus_cli::DesktopCredentialStore;
use lomus_cli::tui::state::{ActiveView, HygieneTab};
use lomus_cli::tui::theme::Theme;
use lomus_cli::tui::{AppMessage, FleetSnapshot, TuiApp, TuiBackend};
use lomus_core::{
    CredentialStore, DeviceInfo, DiscoverySource, LocalStore, MemoryCatalogServer,
    MemoryDeviceDiscovery, PendingFsOpPayload, RemoteFault, RemoteMethod, SyncMode,
};
use ratatui::style::Color;
use std::collections::HashMap;
use std::sync::Arc;
use tempfile::TempDir;
use uuid::Uuid;

fn memory_backend(
    server: &MemoryCatalogServer,
    discovery: Arc<MemoryDeviceDiscovery>,
    name: &str,
    platform: &str,
) -> (TempDir, Uuid, TuiBackend) {
    let tmp = TempDir::new().unwrap();
    let lib_root = tmp.path().join("library");
    std::fs::create_dir_all(&lib_root).unwrap();
    let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
    let device = server.register_device(Uuid::new_v4(), name, platform);
    store
        .set_device_registration(device.device_id, "http://127.0.0.1:8080", &lib_root)
        .unwrap();
    let creds: Arc<dyn CredentialStore> = Arc::new(DesktopCredentialStore::file_only(
        tmp.path().join("credentials.json"),
    ));
    creds.save_token(device.device_id, "tok-test").unwrap();

    let mut backend = TuiBackend::from_store(store, creds);
    backend.remote_override = Some(Arc::new(server.connect(device.device_id)));
    backend.discovery_override = Some(discovery);
    (tmp, device.device_id, backend)
}

fn sample_device(
    device_id: Uuid,
    name: &str,
    platform: &str,
    seq: i64,
    pending_blobs: i64,
    pending_bytes: i64,
) -> DeviceInfo {
    DeviceInfo {
        device_id,
        name: name.to_string(),
        platform: platform.to_string(),
        tls_fingerprint: Some("abcdef0123456789".to_string()),
        p2p_addr: None,
        last_pulled_seq: seq,
        last_sync_at: Some(Utc::now()),
        pending_blob_deliveries: pending_blobs,
        pending_blob_bytes: pending_bytes,
        last_seen_ip: Some("127.0.0.1".to_string()),
        created_at: Some(Utc::now()),
    }
}

#[tokio::test]
async fn view2_renders_fleet_banner_device_cards_and_no_color_across_breakpoints() {
    let server = MemoryCatalogServer::new();
    let discovery = Arc::new(MemoryDeviceDiscovery::new());
    let (_tmp, linux_id, backend) = memory_backend(&server, discovery.clone(), "Linux PC", "linux");
    let win_dev = server.register_device(Uuid::new_v4(), "Windows laptop", "windows");
    let phone_dev = server.register_device(Uuid::new_v4(), "Android phone", "android");

    let app = TuiApp::new(backend, Theme::new(true), 120, 40).unwrap();
    let mut driver = TuiTestDriver::new(app);

    // Switch to View 2 triggers non-blocking fleet refresh.
    driver.press_and_drain(press(KeyCode::Char('2'))).await;
    assert_eq!(driver.app.active_view(), ActiveView::SyncAndServe);

    // Inject deterministic fleet snapshot including live LAN mDNS + Tailscale reachability.
    let mut lan_devices = HashMap::new();
    lan_devices.insert(win_dev.device_id, DiscoverySource::Mdns);
    lan_devices.insert(phone_dev.device_id, DiscoverySource::Tailscale);
    driver.app.apply_message(AppMessage::FleetRefreshed {
        request_id: u64::MAX,
        result: Ok(FleetSnapshot {
            devices: vec![
                sample_device(linux_id, "Linux PC", "linux", 12, 0, 0),
                sample_device(win_dev.device_id, "Windows laptop", "windows", 12, 0, 0),
                sample_device(phone_dev.device_id, "Android phone", "android", 12, 0, 0),
            ],
            current_seq: Some(12),
            lan_devices,
            fetched_at: Utc::now(),
        }),
    });

    // Wide (120×40) + NO_COLOR invariant.
    let (wide, buf) = driver.render_frame(120, 40);
    assert!(wide.contains("SYNC & LAN SERVE (View 2)"));
    assert!(wide.contains("ALL DEVICES IN SYNC"));
    assert!(wide.contains("Catalog seq 12"));
    assert!(wide.contains("Linux PC (linux) (this device)"));
    assert!(wide.contains("Windows laptop (windows)"));
    assert!(wide.contains("Android phone (android)"));
    assert!(wide.contains("LAN mDNS"));
    assert!(wide.contains("LAN Tailscale"));
    assert!(wide.contains("Zero pending blobs"));
    assert!(wide.contains("Sync Conflicts (0)"));
    for cell in &buf.content {
        assert_eq!(cell.fg, Color::Reset, "NO_COLOR must not emit fg color");
        assert_eq!(cell.bg, Color::Reset, "NO_COLOR must not emit bg color");
    }

    // Medium (96×30) & Narrow (60×28) render without panicking and keep core verdicts.
    let medium = driver.render_text(96, 30);
    assert!(medium.contains("ALL DEVICES IN SYNC"));
    assert!(medium.contains("Sync Mode"));

    let narrow = driver.render_text(60, 28);
    assert!(narrow.contains("ALL DEVICES IN SYNC"));
    assert!(narrow.contains("Sync Now"));
}

#[tokio::test]
async fn view2_shows_degraded_banner_cached_offline_error_and_expandable_pending_fs_ops() {
    let server = MemoryCatalogServer::new();
    let discovery = Arc::new(MemoryDeviceDiscovery::new());
    let (_tmp, linux_id, backend) = memory_backend(&server, discovery, "Linux PC", "linux");
    let win_id = Uuid::new_v4();

    // Seed a real player-locked pending_fs_op in SQLite before loading TuiApp.
    backend
        .store
        .enqueue_pending_fs_op(
            &PendingFsOpPayload::WriteTags {
                relative_path: "Ambient/Rain.flac".to_string(),
                track_id: Uuid::new_v4(),
            },
            3,
            "file locked by Audacious",
        )
        .unwrap();

    let app = TuiApp::new(backend, Theme::new(false), 120, 40).unwrap();
    let mut driver = TuiTestDriver::new(app);
    driver.press_and_drain(press(KeyCode::Char('2'))).await;

    // Seed cached fleet state where Windows laptop lags by +4 and has pending blobs.
    driver.app.apply_message(AppMessage::FleetRefreshed {
        request_id: u64::MAX,
        result: Ok(FleetSnapshot {
            devices: vec![
                sample_device(linux_id, "Linux PC", "linux", 10, 0, 0),
                sample_device(win_id, "Windows laptop", "windows", 6, 2, 4 * 1024 * 1024),
            ],
            current_seq: Some(10),
            lan_devices: HashMap::new(),
            fetched_at: Utc::now(),
        }),
    });

    // Inject control plane failure on next refresh and press `r`.
    server.inject_fault(RemoteFault::OnMethod {
        method: RemoteMethod::ListDevices,
        fault: Box::new(RemoteFault::ServerError {
            status: 503,
            body: "service unavailable",
        }),
    });
    driver.press_and_drain(press(KeyCode::Char('r'))).await;

    let collapsed = driver.render_text(120, 40);
    assert!(collapsed.contains("2 ISSUES"));
    assert!(collapsed.contains("Windows laptop lag +4"));
    assert!(collapsed.contains("1 pending_fs_ops"));
    assert!(collapsed.contains("Control plane unreachable (using cached state)"));
    assert!(collapsed.contains("Zero pending blobs"));
    assert!(collapsed.contains("2 pending blobs · 4.0 MB"));
    assert!(collapsed.contains("Offline / R2 ready"));
    assert!(collapsed.contains("Enter to expand"));

    // Tab twice to PendingFsOps drawer and expand with Enter.
    driver.press_key(press(KeyCode::Tab));
    driver.press_key(press(KeyCode::Tab));
    driver.press_key(press(KeyCode::Enter));

    let expanded = driver.render_text(120, 40);
    assert!(expanded.contains("WriteTags"));
    assert!(expanded.contains("Ambient/Rain.flac"));
    assert!(expanded.contains("attempts:3"));
    assert!(expanded.contains("file locked by Audacious"));
    assert!(expanded.contains("Automatically retried on next sync."));
}

#[tokio::test]
async fn view2_sync_mode_cycles_with_m_and_arrows_and_persists_to_sqlite() {
    let server = MemoryCatalogServer::new();
    let discovery = Arc::new(MemoryDeviceDiscovery::new());
    let (_tmp, _dev_id, backend) = memory_backend(&server, discovery, "Linux PC", "linux");
    let store = backend.store.clone();
    store.set_sync_mode(SyncMode::Auto).unwrap();

    let app = TuiApp::new(backend, Theme::new(false), 120, 40).unwrap();
    let mut driver = TuiTestDriver::new(app);
    driver.press_and_drain(press(KeyCode::Char('2'))).await;

    assert_eq!(store.get_sync_mode().unwrap(), SyncMode::Auto);
    driver.press_key(press(KeyCode::Char('m')));
    assert_eq!(store.get_sync_mode().unwrap(), SyncMode::LocalOnly);
    assert!(
        driver
            .render_text(120, 40)
            .contains("skip cloud R2 staging")
    );

    driver.press_key(press(KeyCode::Right));
    assert_eq!(store.get_sync_mode().unwrap(), SyncMode::CloudOnly);
    assert!(driver.render_text(120, 40).contains("Bypass LAN discovery"));

    driver.press_key(press(KeyCode::Left));
    assert_eq!(store.get_sync_mode().unwrap(), SyncMode::LocalOnly);

    driver.press_key(press(KeyCode::Char('m')));
    assert_eq!(store.get_sync_mode().unwrap(), SyncMode::CloudOnly);

    driver.press_key(press(KeyCode::Char('m')));
    assert_eq!(store.get_sync_mode().unwrap(), SyncMode::Auto);
}

#[tokio::test]
async fn view2_serve_on_lan_toggles_non_blocking_and_updates_top_bar() {
    let server = MemoryCatalogServer::new();
    let discovery = Arc::new(MemoryDeviceDiscovery::new());
    let (_tmp, _dev_id, backend) = memory_backend(&server, discovery, "Linux PC", "linux");

    let app = TuiApp::new(backend, Theme::new(false), 120, 40).unwrap();
    let mut driver = TuiTestDriver::new(app);
    driver.press_and_drain(press(KeyCode::Char('2'))).await;

    // Start LAN serve via `L`; dispatch_until_idle must return immediately while server stays up.
    driver.press_and_drain(press(KeyCode::Char('L'))).await;
    let port = driver
        .app
        .sync_view()
        .serve_status
        .port()
        .expect("LAN serve should be active with bound port");
    let serving_text = driver.render_text(120, 40);
    assert!(serving_text.contains(&format!("LAN ● :{port}")));
    assert!(serving_text.contains("Stop LAN"));
    assert!(serving_text.contains("tls:"));

    // Stop LAN serve via `L`.
    driver.press_and_drain(press(KeyCode::Char('L'))).await;
    assert_eq!(driver.app.sync_view().serve_status.port(), None);
    let stopped_text = driver.render_text(120, 40);
    assert!(stopped_text.contains("Serve on LAN (off)"));
    assert!(!stopped_text.contains(&format!("LAN ● :{port}")));
}

#[tokio::test]
async fn view2_jump_links_navigate_to_matching_hygiene_tab_and_help_overlay() {
    let server = MemoryCatalogServer::new();
    let discovery = Arc::new(MemoryDeviceDiscovery::new());
    let (_tmp, _dev_id, backend) = memory_backend(&server, discovery, "Linux PC", "linux");

    let app = TuiApp::new(backend, Theme::new(false), 120, 40).unwrap();
    let mut driver = TuiTestDriver::new(app);
    driver.press_and_drain(press(KeyCode::Char('2'))).await;

    // Help overlay shows View 2 shortcuts.
    driver.press_key(press(KeyCode::Char('?')));
    let help = driver.render_text(120, 40);
    assert!(help.contains("SYNC & LAN SERVE VIEW (2)"));
    assert!(help.contains("m / ← / →"));
    assert!(help.contains("Toggle embedded HTTPS + mDNS LAN P2P server"));
    driver.press_key(press(KeyCode::Esc));

    // Jump 0: Sync Conflicts → HygieneTab::Conflicts.
    driver.press_key(press(KeyCode::Tab));
    driver.press_key(press(KeyCode::Enter));
    assert_eq!(driver.app.active_view(), ActiveView::Hygiene);
    assert_eq!(driver.app.hygiene_tab(), HygieneTab::Conflicts);
    assert!(
        driver
            .render_text(120, 40)
            .contains("Active tab: Conflicts")
    );

    // Jump 1: Duplicates → HygieneTab::Duplicates.
    driver.press_and_drain(press(KeyCode::Char('2'))).await;
    driver.press_key(press(KeyCode::Char('j')));
    driver.press_key(press(KeyCode::Enter));
    assert_eq!(driver.app.active_view(), ActiveView::Hygiene);
    assert_eq!(driver.app.hygiene_tab(), HygieneTab::Duplicates);
    assert!(
        driver
            .render_text(120, 40)
            .contains("Active tab: Duplicates")
    );

    // Jump 2: Missing Core Tags → HygieneTab::MissingTags.
    driver.press_and_drain(press(KeyCode::Char('2'))).await;
    driver.press_key(press(KeyCode::Char('j')));
    driver.press_key(press(KeyCode::Enter));
    assert_eq!(driver.app.active_view(), ActiveView::Hygiene);
    assert_eq!(driver.app.hygiene_tab(), HygieneTab::MissingTags);
    assert!(
        driver
            .render_text(120, 40)
            .contains("Active tab: Missing Tags")
    );

    // Jump 3: Incomplete Metadata → HygieneTab::MissingTags.
    driver.press_and_drain(press(KeyCode::Char('2'))).await;
    driver.press_key(press(KeyCode::Char('j')));
    driver.press_key(press(KeyCode::Enter));
    assert_eq!(driver.app.active_view(), ActiveView::Hygiene);
    assert_eq!(driver.app.hygiene_tab(), HygieneTab::MissingTags);
    assert!(
        driver
            .render_text(120, 40)
            .contains("Incomplete Metadata: 0")
    );
}

#[tokio::test]
async fn view2_unreachable_without_cache_does_not_claim_all_in_sync() {
    let server = MemoryCatalogServer::new();
    let discovery = Arc::new(MemoryDeviceDiscovery::new());
    let (_tmp, _dev_id, backend) = memory_backend(&server, discovery, "Linux PC", "linux");

    server.inject_fault(RemoteFault::OnMethod {
        method: RemoteMethod::ListDevices,
        fault: Box::new(RemoteFault::ServerError {
            status: 503,
            body: "service unavailable",
        }),
    });

    let app = TuiApp::new(backend, Theme::new(false), 120, 40).unwrap();
    let mut driver = TuiTestDriver::new(app);
    driver.press_and_drain(press(KeyCode::Char('2'))).await;

    let text = driver.render_text(120, 40);
    assert!(!text.contains("ALL DEVICES IN SYNC"));
    assert!(text.contains("FLEET STATUS UNAVAILABLE"));
    assert!(text.contains("Control plane unreachable"));
}

#[tokio::test]
async fn view2_sync_now_trigger_and_overflow_devices_and_helpers() {
    use lomus_cli::tui::sync_view::{
        LanServeMeta, LanServeStatus, format_pending_fs_op_path_truncated,
    };
    use lomus_core::{PendingFsOp, PendingFsOpKind};

    // Non-ASCII fingerprint must never panic when slicing short_fingerprint.
    let status = LanServeStatus::Active(LanServeMeta {
        local_addr: "127.0.0.1:8443".parse().unwrap(),
        fingerprint: "éééééééééééééééé".to_string(),
    });
    assert_eq!(status.short_fingerprint().unwrap().chars().count(), 12);

    // RenameFile truncates each path independently so both extensions survive.
    let rename_op = PendingFsOp {
        op_id: 1,
        op_kind: PendingFsOpKind::RenameFile,
        payload: PendingFsOpPayload::RenameFile {
            track_id: Some(Uuid::new_v4()),
            from_relative_path: "Very Long Artist Name/Very Long Album Title/01_track.flac"
                .to_string(),
            to_relative_path: "Another Very Long Artist/Another Long Album/01_track.flac"
                .to_string(),
        },
        attempts: 2,
        last_error: Some("locked".to_string()),
        created_at: Utc::now(),
    };
    let truncated = format_pending_fs_op_path_truncated(&rename_op, 36);
    assert!(truncated.contains(".flac →"), "got: {truncated}");
    assert!(truncated.ends_with(".flac"), "got: {truncated}");

    let server = MemoryCatalogServer::new();
    let discovery = Arc::new(MemoryDeviceDiscovery::new());
    let (_tmp, linux_id, backend) = memory_backend(&server, discovery, "Linux PC", "linux");
    let app = TuiApp::new(backend, Theme::new(false), 120, 40).unwrap();
    let mut driver = TuiTestDriver::new(app);
    driver.press_and_drain(press(KeyCode::Char('2'))).await;

    // Seed 5 registered Devices to verify Medium and Narrow overflow indicators.
    let devices: Vec<DeviceInfo> = (0..5)
        .map(|i| {
            let id = if i == 0 { linux_id } else { Uuid::new_v4() };
            sample_device(id, &format!("Device {i}"), "linux", 5, 0, 0)
        })
        .collect();
    driver.app.apply_message(AppMessage::FleetRefreshed {
        request_id: u64::MAX,
        result: Ok(FleetSnapshot {
            devices,
            current_seq: Some(5),
            lan_devices: HashMap::new(),
            fetched_at: Utc::now(),
        }),
    });
    assert!(
        driver
            .render_text(96, 30)
            .contains("+2 more registered Device(s)")
    );
    assert!(
        driver
            .render_text(60, 28)
            .contains("+2 more registered Device(s)")
    );

    // Pressing `s` triggers RunInteractiveSync non-blockingly from View 2 and renders LIVE TRANSFER card.
    let eff = driver.app.handle_key_event(press(KeyCode::Char('s')));
    assert!(matches!(
        eff,
        Some(lomus_cli::tui::AppEffect::RunInteractiveSync { .. })
    ));
    let req_id = driver
        .app
        .sync()
        .active_request_id()
        .expect("active sync req_id");
    driver.app.apply_message(AppMessage::SyncProgress {
        request_id: req_id,
        event: lomus_core::SyncProgressEvent {
            phase: lomus_core::SyncPhase::DownloadingTracks,
            items_done: 1,
            items_total: Some(2),
            bytes_done: 512 * 1024,
            bytes_total: Some(1024 * 1024),
            current_item: Some("Ambient/Rain.flac".to_string()),
            phase_completed: false,
        },
    });
    let live = driver.render_text(120, 40);
    assert!(live.contains("LIVE TRANSFER"));
    assert!(live.contains("Downloading Tracks"));
    assert!(live.contains("50%"));
    assert!(live.contains("Ambient/Rain.flac"));
}
