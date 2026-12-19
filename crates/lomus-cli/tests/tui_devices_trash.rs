mod common;

use chrono::{Duration, Utc};
use common::{TuiTestDriver, press, write_minimal_flac};
use crossterm::event::KeyCode;
use lomus_cli::DesktopCredentialStore;
use lomus_cli::tui::state::{ActiveView, InputMode, ModalKind};
use lomus_cli::tui::theme::Theme;
use lomus_cli::tui::{AppEffect, ClipboardPort, TuiApp, TuiBackend};
use lomus_core::{
    BatchTrackUpdate, CredentialStore, LocalStore, LocalTrashEntry, MemoryCatalogServer,
    MemoryDeviceDiscovery, RemoteFault, RemoteMethod, SyncRunOptions,
};
use ratatui::style::{Color, Modifier};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tempfile::TempDir;
use uuid::Uuid;

#[derive(Default)]
struct RecordingClipboard {
    copied: Mutex<Vec<String>>,
}

impl ClipboardPort for RecordingClipboard {
    fn write_text(&self, text: &str) -> Result<(), String> {
        self.copied.lock().unwrap().push(text.to_string());
        Ok(())
    }
}

fn memory_backend(
    server: &MemoryCatalogServer,
    name: &str,
    platform: &str,
) -> (TempDir, PathBuf, Uuid, TuiBackend, Arc<RecordingClipboard>) {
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

    let clipboard = Arc::new(RecordingClipboard::default());
    let mut backend = TuiBackend::from_store(store, creds);
    backend.remote_override = Some(Arc::new(server.connect(device.device_id)));
    backend.discovery_override = Some(Arc::new(MemoryDeviceDiscovery::new()));
    backend.clipboard = clipboard.clone();
    (tmp, lib_root, device.device_id, backend, clipboard)
}

#[tokio::test]
async fn view4_renders_devices_empty_trash_and_no_color_across_breakpoints() {
    let server = MemoryCatalogServer::new();
    let (_tmp, _lib, _id, backend, _clip) = memory_backend(&server, "Linux Studio", "linux");

    let app = TuiApp::new(backend, Theme::new(true), 120, 40).unwrap();
    let mut driver = TuiTestDriver::new(app);

    driver.press_and_drain(press(KeyCode::Char('4'))).await;
    assert_eq!(driver.app.active_view(), ActiveView::DevicesAndTrash);

    let (wide, buf) = driver.render_frame(120, 40);
    assert!(wide.contains("PAIRED DEVICES (1)"));
    assert!(wide.contains("Linux Studio (linux) [this device]"));
    assert!(wide.contains("No remote Devices paired yet"));
    assert!(wide.contains(".LOMUS/TRASH (0)"));
    assert!(wide.contains(".lomus/trash/ is empty"));
    for cell in &buf.content {
        assert_eq!(cell.fg, Color::Reset, "NO_COLOR must not emit fg color");
        assert_eq!(cell.bg, Color::Reset, "NO_COLOR must not emit bg color");
    }

    let medium = driver.render_text(96, 30);
    assert!(medium.contains("PAIRED DEVICES (1)"));
    assert!(medium.contains(".LOMUS/TRASH (0)"));

    let narrow = driver.render_text(60, 28);
    assert!(narrow.contains("Devices (1)"));
    assert!(narrow.contains("Trash (0)"));
    // Switch active tab on Narrow via `]`.
    driver.press_key(press(KeyCode::Char(']')));
    let narrow_trash = driver.render_text(60, 28);
    assert!(narrow_trash.contains(".lomus/trash/ is empty"));
}

#[tokio::test]
async fn view4_mints_pairing_qr_copies_uri_and_handles_errors() {
    let server = MemoryCatalogServer::new();
    let (_tmp, _lib, _id, backend, clipboard) = memory_backend(&server, "Linux PC", "linux");

    let app = TuiApp::new(backend, Theme::new(false), 120, 40).unwrap();
    let mut driver = TuiTestDriver::new(app);
    driver.press_and_drain(press(KeyCode::Char('4'))).await;

    // Mint pairing code and render half-block QR modal.
    driver.press_and_drain(press(KeyCode::Char('p'))).await;
    assert_eq!(
        driver.app.mode(),
        &InputMode::ModalOverlay(ModalKind::PairDeviceQr)
    );
    assert!(
        driver.app.tick_interval().is_some(),
        "live QR modal should request countdown ticks"
    );

    let qr_screen = driver.render_text(120, 40);
    assert!(qr_screen.contains("Pair New Device"));
    assert!(qr_screen.contains("Server URL"));
    assert!(qr_screen.contains("Pairing Code"));
    assert!(qr_screen.contains("lomus://pair?"));
    assert!(qr_screen.contains("remaining"));
    assert!(
        qr_screen.contains('▀') || qr_screen.contains('▄') || qr_screen.contains('█'),
        "expected UTF-8 half-block QR glyphs"
    );

    // Narrow layout renders stacked QR modal cleanly.
    let qr_narrow = driver.render_text(60, 32);
    assert!(qr_narrow.contains("Pair New Device"));
    assert!(qr_narrow.contains("lomus://pair?"));

    // Copy URI to clipboard.
    driver.press_key(press(KeyCode::Char('c')));
    let copied = clipboard.copied.lock().unwrap().clone();
    assert_eq!(copied.len(), 1);
    assert!(copied[0].starts_with("lomus://pair?server=http"));
    assert!(driver.render_text(120, 40).contains("Copied URI"));

    // `q` closes the QR modal without quitting the app.
    driver.press_key(press(KeyCode::Char('q')));
    assert_eq!(driver.app.mode(), &InputMode::Browse);
    assert!(!driver.app.should_quit());

    // Error state surfaces cleanly without discarding roster state.
    server.inject_fault(RemoteFault::OnMethod {
        method: RemoteMethod::CreatePairingCode,
        fault: Box::new(RemoteFault::ServerError {
            status: 503,
            body: "server offline",
        }),
    });
    driver.press_and_drain(press(KeyCode::Char('p'))).await;
    let err_screen = driver.render_text(120, 40);
    assert!(err_screen.contains("Could not mint pairing code"));
    assert!(err_screen.contains("server offline"));
    assert!(err_screen.contains("Linux PC"));
}

#[tokio::test]
async fn view4_revokes_remote_device_with_cancel_default_and_blocks_self_revoke() {
    let server = MemoryCatalogServer::new();
    let (_tmp, _lib, _id, backend, _clip) = memory_backend(&server, "Linux Host", "linux");
    let laptop = server.register_device(Uuid::new_v4(), "Old Laptop", "windows");

    let app = TuiApp::new(backend, Theme::new(false), 120, 40).unwrap();
    let mut driver = TuiTestDriver::new(app);
    driver.press_and_drain(press(KeyCode::Char('4'))).await;
    let initial = driver.render_text(120, 40);
    assert!(initial.contains("Linux Host (linux) [this device]"));
    assert!(initial.contains("Old Laptop (windows)"));

    // Self-revoke is blocked before opening modal.
    driver.press_key(press(KeyCode::Char('x')));
    assert_eq!(driver.app.mode(), &InputMode::Browse);
    assert!(
        driver
            .render_text(120, 40)
            .contains("Cannot revoke this Device")
    );

    // Move to Old Laptop and open confirmation modal (defaults to [Cancel]).
    driver.press_key(press(KeyCode::Char('j')));
    driver.press_key(press(KeyCode::Char('x')));
    assert!(matches!(
        driver.app.mode(),
        InputMode::ModalOverlay(ModalKind::ConfirmRevokeDevice {
            device_id,
            confirm_focused: false,
            ..
        }) if *device_id == laptop.device_id
    ));
    let modal_text = driver.render_text(120, 40);
    assert!(modal_text.contains("Revoke Paired Device"));
    assert!(modal_text.contains("Old Laptop"));
    assert!(modal_text.contains("device_sync_state"));
    assert!(modal_text.contains("blob_deliveries"));

    // Enter on default [Cancel] keeps the device paired.
    driver.press_and_drain(press(KeyCode::Enter)).await;
    assert_eq!(driver.app.mode(), &InputMode::Browse);
    assert!(driver.render_text(120, 40).contains("Old Laptop"));

    // Error during revocation preserves roster.
    server.inject_fault(RemoteFault::OnMethod {
        method: RemoteMethod::RevokeDevice,
        fault: Box::new(RemoteFault::ServerError {
            status: 403,
            body: "revoke rejected",
        }),
    });
    driver.press_key(press(KeyCode::Char('x')));
    driver.press_key(press(KeyCode::Tab));
    driver.press_and_drain(press(KeyCode::Enter)).await;
    let after_err = driver.render_text(120, 40);
    assert!(after_err.contains("revoke rejected"));
    assert!(after_err.contains("Old Laptop"));

    // Confirm revocation removes device and refreshes fleet.
    driver.press_key(press(KeyCode::Char('x')));
    let modal_medium = driver.render_text(100, 30);
    assert!(modal_medium.contains("Revoke Paired Device"));
    driver.press_key(press(KeyCode::Tab));
    driver.press_and_drain(press(KeyCode::Enter)).await;
    let after_ok = driver.render_text(120, 40);
    assert!(after_ok.contains("Revoked Old Laptop"));
    assert!(after_ok.contains("PAIRED DEVICES (1)"));
    assert!(!after_ok.contains("Old Laptop (windows)"));
}

#[tokio::test]
async fn view4_seed_reconcile_shows_confirmation_summary_and_supports_cancel_and_apply() {
    let server = MemoryCatalogServer::new();
    let (_tmp, lib_root, _id, backend, _clip) = memory_backend(&server, "Linux Seed", "linux");

    // Seed an unknown audio file that Seed Reconciliation must leave untouched.
    let unknown_path = lib_root.join("Crate/UnknownTrack.flac");
    write_minimal_flac(&unknown_path, [9u8; 16]);

    let app = TuiApp::new(backend, Theme::new(false), 120, 40).unwrap();
    let mut driver = TuiTestDriver::new(app);
    driver.press_and_drain(press(KeyCode::Char('4'))).await;

    // Trigger Seed Reconciliation dry-run plan.
    driver.press_and_drain(press(KeyCode::Char('R'))).await;
    assert!(matches!(
        driver.app.mode(),
        InputMode::ModalOverlay(ModalKind::ConfirmSeedReconcile {
            summary,
            confirm_focused: false,
        }) if summary.unknown_files == 1
    ));
    let modal = driver.render_text(120, 40);
    assert!(modal.contains("Seed Reconciliation"));
    assert!(modal.contains("Matched Tracks"));
    assert!(modal.contains("Unknown files"));

    // Default Enter cancels without mutating disk.
    driver.press_and_drain(press(KeyCode::Enter)).await;
    assert_eq!(driver.app.mode(), &InputMode::Browse);
    assert!(unknown_path.exists());

    // Confirming applies reconciliation while keeping unknown file untouched.
    driver.press_and_drain(press(KeyCode::Char('R'))).await;
    driver.press_key(press(KeyCode::Tab));
    driver.press_and_drain(press(KeyCode::Enter)).await;
    assert_eq!(driver.app.mode(), &InputMode::Browse);
    assert!(unknown_path.exists());

    // In-flight seed scan: banner promises Esc cancel, `s` is blocked, and Esc cancels the token.
    let eff = driver.app.handle_key_event(press(KeyCode::Char('R')));
    let cancel_token = match eff {
        Some(AppEffect::PlanSeedReconcile { cancel, .. }) => cancel,
        other => panic!("expected PlanSeedReconcile effect, got {other:?}"),
    };
    let scanning_banner = driver.render_text(120, 40);
    assert!(scanning_banner.contains("Esc cancels"));
    assert!(
        driver
            .app
            .handle_key_event(press(KeyCode::Char('s')))
            .is_none()
    );
    assert!(!driver.app.sync().is_in_flight());
    assert!(driver.app.handle_key_event(press(KeyCode::Esc)).is_none());
    assert!(cancel_token.is_cancelled());
    let after_cancel = driver.render_text(120, 40);
    assert!(after_cancel.contains("cancelled"));
}

#[tokio::test]
async fn view4_trash_restore_and_purge_with_confirmation_and_playlist_picker() {
    let server = MemoryCatalogServer::new();
    let (_tmp, lib_root, _id, backend, _clip) = memory_backend(&server, "Linux Trash", "linux");

    // Create two playlists and two tracks, sync, then tombstone both so they land in `.lomus/trash/`.
    let session = backend.open_session().unwrap();
    let keep_pl = session.create_playlist("Keepers").unwrap();
    let drop_pl = session.create_playlist("OldCrate").unwrap();
    write_minimal_flac(&lib_root.join("Keepers/Alpha.flac"), [1u8; 16]);
    write_minimal_flac(&lib_root.join("OldCrate/Beta.flac"), [2u8; 16]);
    session.scan_library().unwrap();
    session.sync_with(SyncRunOptions::default()).await.unwrap();

    let tracks = backend.store.list_tracks().unwrap();
    let alpha = tracks
        .iter()
        .find(|t| t.canonical_filename.contains("Alpha"))
        .unwrap()
        .clone();
    let beta = tracks
        .iter()
        .find(|t| t.canonical_filename.contains("Beta"))
        .unwrap()
        .clone();

    // Tombstone Alpha (Keepers still exists) and tombstone OldCrate (cascades Beta to trash).
    session
        .batch_update_tracks(
            &[alpha.track_id],
            &BatchTrackUpdate {
                tombstone: true,
                ..Default::default()
            },
        )
        .unwrap();
    session.tombstone_playlist(drop_pl.playlist_id).unwrap();
    session.sync_with(SyncRunOptions::default()).await.unwrap();

    // Ensure Beta has a deterministic local_trash entry for inspection & fallback picker testing.
    let trash_beta_rel = format!(".lomus/trash/{}.flac", beta.track_id);
    if !lib_root.join(&trash_beta_rel).exists() {
        write_minimal_flac(&lib_root.join(&trash_beta_rel), [2u8; 16]);
    }
    backend
        .store
        .record_local_trash(&LocalTrashEntry {
            trash_id: 0,
            track_id: beta.track_id,
            codec: "flac".to_string(),
            stream_hash: beta.stream_hash.clone(),
            original_relative_path: format!("OldCrate/{}", beta.canonical_filename),
            trash_relative_path: trash_beta_rel.clone(),
            byte_size: 42,
            trashed_at: Utc::now() - Duration::days(2),
        })
        .unwrap();

    // Also add a third local trash entry to test Purge Now confirm/cancel.
    let gamma_id = Uuid::new_v4();
    let gamma_rel = format!(".lomus/trash/{gamma_id}.flac");
    write_minimal_flac(&lib_root.join(&gamma_rel), [3u8; 16]);
    backend
        .store
        .record_local_trash(&LocalTrashEntry {
            trash_id: 0,
            track_id: gamma_id,
            codec: "flac".to_string(),
            stream_hash: "c".repeat(32),
            original_relative_path: "Keepers/Gamma.flac".to_string(),
            trash_relative_path: gamma_rel.clone(),
            byte_size: 2048,
            trashed_at: Utc::now(),
        })
        .unwrap();

    let app = TuiApp::new(backend.clone(), Theme::new(false), 120, 40).unwrap();
    let mut driver = TuiTestDriver::new(app);
    driver.press_and_drain(press(KeyCode::Char('4'))).await;

    // Focus Trash pane via Tab (also verify NO_COLOR renders populated Trash rows).
    driver.press_key(press(KeyCode::Tab));
    let screen = driver.render_text(120, 40);
    assert!(screen.contains("OldCrate (deleted)"));
    assert!(screen.contains("28d left"));
    let no_color_app = TuiApp::new(backend.clone(), Theme::new(true), 100, 30).unwrap();
    let mut nc_driver = TuiTestDriver::new(no_color_app);
    nc_driver.press_and_drain(press(KeyCode::Char('4'))).await;
    nc_driver.press_key(press(KeyCode::Tab));
    let nc_screen = nc_driver.render_text(100, 30);
    assert!(nc_screen.contains("OldCrate (deleted)"));
    assert!(nc_screen.contains("28d left"));

    // Beta is oldest (28d left), so `r` opens the target Playlist picker modal.
    driver.press_key(press(KeyCode::Char('r')));
    assert!(matches!(
        driver.app.mode(),
        InputMode::ModalOverlay(ModalKind::RestoreTrashPlaylistPicker {
            track_id,
            ..
        }) if *track_id == beta.track_id
    ));
    let picker = driver.render_text(120, 40);
    assert!(picker.contains("Restore to Playlist(s)"));
    assert!(picker.contains("Keepers"));

    // Verify Medium/Narrow breakpoints render populated Trash cleanly.
    let picker_narrow = driver.render_text(72, 24);
    assert!(picker_narrow.contains("Restore to Playlist(s)"));

    // Confirm restore to Keepers (only live playlist, preselected; `[ Restore ]` default).
    driver.press_and_drain(press(KeyCode::Enter)).await;
    assert_eq!(driver.app.mode(), &InputMode::Browse);
    assert!(
        backend
            .store
            .get_local_trash_for_track(beta.track_id)
            .unwrap()
            .is_none(),
        "restored track should leave local_trash"
    );
    assert!(
        backend
            .store
            .list_playlist_memberships()
            .unwrap()
            .iter()
            .any(|m| m.track_id == beta.track_id
                && m.playlist_id == keep_pl.playlist_id
                && m.deleted_at.is_none()),
        "Beta should be restored into Keepers"
    );

    // Move to Gamma and test Purge Now confirmation default [Cancel] then confirm.
    let before_purge = driver.render_text(120, 40);
    if !before_purge.contains("▸ Gamma") {
        driver.press_key(press(KeyCode::Char('j')));
    }
    driver.press_key(press(KeyCode::Char('D')));
    assert!(matches!(
        driver.app.mode(),
        InputMode::ModalOverlay(ModalKind::ConfirmPurgeTrash {
            track_id,
            confirm_focused: false,
            ..
        }) if *track_id == gamma_id
    ));
    let purge_modal = driver.render_text(120, 40);
    assert!(purge_modal.contains("Purge Trash Entry Now"));
    assert!(purge_modal.contains("Gamma.flac"));

    // Enter on default [Cancel] keeps Gamma intact.
    driver.press_and_drain(press(KeyCode::Enter)).await;
    assert!(lib_root.join(&gamma_rel).exists());

    // Tab -> Enter confirms permanent purge.
    driver.press_key(press(KeyCode::Char('D')));
    driver.press_key(press(KeyCode::Tab));
    driver.press_and_drain(press(KeyCode::Enter)).await;
    assert!(!lib_root.join(&gamma_rel).exists());
    assert!(
        backend
            .store
            .get_local_trash_for_track(gamma_id)
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn view4_help_overlay_documents_actions() {
    let server = MemoryCatalogServer::new();
    let (_tmp, _lib, _id, backend, _clip) = memory_backend(&server, "Linux Help", "linux");

    let app = TuiApp::new(backend, Theme::new(false), 120, 40).unwrap();
    let mut driver = TuiTestDriver::new(app);
    driver.press_and_drain(press(KeyCode::Char('4'))).await;

    driver.press_key(press(KeyCode::Char('?')));
    let help = driver.render_text(120, 40);
    assert!(help.contains("DEVICES & TRASH VIEW (4)"));
    assert!(help.contains("pairing code"));
    assert!(help.contains("Seed Reconciliation"));
    assert!(help.contains("Restore selected"));
    assert!(help.contains("Purge selected"));
    driver.press_key(press(KeyCode::Esc));
    assert_eq!(driver.app.mode(), &InputMode::Browse);
}

#[tokio::test]
async fn view4_renders_platform_icons_selection_highlight_and_state_badges() {
    // Default plain-text fallback tags across OS + Linux distros.
    let server = MemoryCatalogServer::new();
    let (_tmp, _lib, _id, backend, _clip) = memory_backend(&server, "Omarchy Box", "omarchy");
    server.register_device(Uuid::new_v4(), "Pixel Phone", "android");
    server.register_device(Uuid::new_v4(), "Work Laptop", "windows");
    server.register_device(Uuid::new_v4(), "Arch Rig", "linux-arch");
    server.register_device(Uuid::new_v4(), "Nix Server", "nixos");
    server.register_device(Uuid::new_v4(), "Debian NAS", "debian");

    let app = TuiApp::new(backend, Theme::new(false), 120, 40).unwrap();
    let mut driver = TuiTestDriver::new(app);
    driver.press_and_drain(press(KeyCode::Char('4'))).await;

    let text = driver.render_text(120, 40);
    assert!(text.contains("[OMR] Omarchy Box (omarchy) [this device]"));
    assert!(text.contains("[AND] Pixel Phone (android)"));
    assert!(text.contains("[WIN] Work Laptop (windows)"));
    assert!(text.contains("[ARC] Arch Rig (linux-arch)"));
    assert!(text.contains("[NIX] Nix Server (nixos)"));
    assert!(text.contains("[DEB] Debian NAS (debian)"));
    assert!(text.contains("never synced"));

    // Narrow omits redundant `(platform)` suffix while keeping icon and name.
    let narrow = driver.render_text(60, 28);
    assert!(narrow.contains("[OMR] Omarchy Box [this device]"));
    assert!(!narrow.contains("Omarchy Box (omarchy)"));

    // Nerd Font mode renders OS/distro glyphs and highlights the selected icon uniformly.
    let server_nf = MemoryCatalogServer::new();
    let (_tmp2, _lib2, _id2, backend_nf, _clip2) =
        memory_backend(&server_nf, "Omarchy Box", "omarchy");
    server_nf.register_device(Uuid::new_v4(), "Work Laptop", "windows");
    server_nf.register_device(Uuid::new_v4(), "Pixel Phone", "android");
    server_nf.register_device(Uuid::new_v4(), "Arch Rig", "arch");
    server_nf.register_device(Uuid::new_v4(), "Nix Server", "nixos");

    let app_nf = TuiApp::new(backend_nf, Theme::with_options(false, true), 120, 40).unwrap();
    let mut driver_nf = TuiTestDriver::new(app_nf);
    driver_nf.press_and_drain(press(KeyCode::Char('4'))).await;

    let (nf_text, nf_buf) = driver_nf.render_frame(120, 40);
    assert!(nf_text.contains("\u{f303} Omarchy Box (omarchy) [this device]"));
    assert!(nf_text.contains("\u{f17a} Work Laptop (windows)"));
    assert!(nf_text.contains("\u{f17b} Pixel Phone (android)"));
    assert!(nf_text.contains("\u{f303} Arch Rig (arch)"));
    assert!(nf_text.contains("\u{f313} Nix Server (nixos)"));

    // First device row is selected & focused, so its icon cell carries REVERSED | BOLD.
    let icon_cell = nf_buf
        .content
        .iter()
        .find(|c| c.symbol() == "\u{f303}")
        .expect("omarchy arch icon cell must be rendered");
    assert!(icon_cell.modifier.contains(Modifier::REVERSED));
    assert!(icon_cell.modifier.contains(Modifier::BOLD));

    // Move to the Windows laptop and verify the Revoke modal carries the Windows icon too.
    for _ in 0..4 {
        driver_nf.press_key(press(KeyCode::Char('j')));
        let cur = driver_nf.render_text(120, 40);
        if cur.contains("▸ \u{f17a} Work Laptop") {
            break;
        }
    }
    driver_nf.press_key(press(KeyCode::Char('x')));
    let modal = driver_nf.render_text(120, 40);
    assert!(modal.contains("Revoke Paired Device"));
    assert!(modal.contains("Device: \u{f17a} Work Laptop (windows)"));
}
