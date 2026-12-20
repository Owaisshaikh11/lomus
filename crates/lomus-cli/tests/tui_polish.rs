mod common;

use chrono::{Duration, Utc};
use common::{TuiTestDriver, press, write_minimal_flac};
use crossterm::event::KeyCode;
use lomus_cli::DesktopCredentialStore;
use lomus_cli::tui::state::{ActiveView, HygieneTab, InputMode, ModalKind};
use lomus_cli::tui::theme::Theme;
use lomus_cli::tui::{TuiApp, TuiBackend};
use lomus_core::{
    CredentialStore, LocalStore, LocalTrashEntry, MemoryCatalogServer, MemoryDeviceDiscovery,
    SyncRunOptions,
};
use ratatui::style::Color;
use std::path::PathBuf;
use std::sync::Arc;
use tempfile::TempDir;
use uuid::Uuid;

fn seeded_backend() -> (TempDir, PathBuf, TuiBackend, Uuid) {
    let tmp = TempDir::new().unwrap();
    let lib_root = tmp.path().join("library");
    std::fs::create_dir_all(&lib_root).unwrap();
    let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
    let server = MemoryCatalogServer::new();
    let dev = server.register_device(Uuid::new_v4(), "Linux Studio", "linux");
    store
        .set_device_registration(dev.device_id, "http://127.0.0.1:8080", &lib_root)
        .unwrap();
    let creds: Arc<dyn CredentialStore> = Arc::new(DesktopCredentialStore::file_only(
        tmp.path().join("credentials.json"),
    ));
    creds.save_token(dev.device_id, "tok-polish").unwrap();

    let mut backend = TuiBackend::from_store(store, creds);
    backend.remote_override = Some(Arc::new(server.connect(dev.device_id)));
    backend.discovery_override = Some(Arc::new(MemoryDeviceDiscovery::new()));
    (tmp, lib_root, backend, dev.device_id)
}

#[test]
fn all_views_and_help_survive_edge_sizes_and_no_color() {
    let (_tmp, _lib_root, backend, _dev_id) = seeded_backend();
    let app = TuiApp::new(backend, Theme::new(true), 120, 36).unwrap();
    let mut driver = TuiTestDriver::new(app);

    let sizes: &[(u16, u16)] = &[
        (0, 0),
        (39, 11),
        (40, 12),
        (60, 24),
        (80, 24),
        (100, 30),
        (120, 36),
    ];

    let view_keys = [
        (KeyCode::Char('1'), ActiveView::Library),
        (KeyCode::Char('2'), ActiveView::SyncAndServe),
        (KeyCode::Char('3'), ActiveView::Hygiene),
        (KeyCode::Char('4'), ActiveView::DevicesAndTrash),
    ];

    let forbidden_terms = [
        "pending_fs_ops",
        "device_sync_state",
        "blob_deliveries",
        "ADR-0009",
        "SyncSession",
    ];

    for (key, expected_view) in view_keys {
        driver.press_key(press(key));
        assert_eq!(driver.app.active_view(), expected_view);

        for &(w, h) in sizes {
            let (text, buf) = driver.render_frame(w, h);
            if w == 39 && h == 11 {
                assert!(
                    text.contains("Terminal too small") || text.contains("40"),
                    "TooSmall guard missing at {w}x{h} on {expected_view:?}: {text}"
                );
            }
            if w > 0 && h > 0 {
                for cell in &buf.content {
                    assert_eq!(
                        cell.fg,
                        Color::Reset,
                        "NO_COLOR fg leak on {expected_view:?} at {w}x{h}"
                    );
                    assert_eq!(
                        cell.bg,
                        Color::Reset,
                        "NO_COLOR bg leak on {expected_view:?} at {w}x{h}"
                    );
                }
            }
            if w >= 60 {
                for forbidden in forbidden_terms {
                    assert!(
                        !text.contains(forbidden),
                        "internal term `{forbidden}` leaked on {expected_view:?} at {w}x{h}"
                    );
                }
            }
        }

        // Open `?` Help overlay and verify across key sizes.
        driver.press_key(press(KeyCode::Char('?')));
        for &(w, h) in &[(40, 12), (40, 16), (80, 24), (120, 36)] {
            let (text, buf) = driver.render_frame(w, h);
            for cell in &buf.content {
                assert_eq!(cell.fg, Color::Reset, "NO_COLOR fg leak in help at {w}x{h}");
                assert_eq!(cell.bg, Color::Reset, "NO_COLOR bg leak in help at {w}x{h}");
            }
            for forbidden in forbidden_terms {
                assert!(
                    !text.contains(forbidden),
                    "internal term `{forbidden}` leaked in help on {expected_view:?}"
                );
            }
        }
        driver.press_key(press(KeyCode::Esc));
    }
}

#[test]
fn narrow_hygiene_breadcrumb_and_view4_footer_and_help_wrapped_scroll() {
    let (_tmp, _lib_root, backend, _dev_id) = seeded_backend();
    let app = TuiApp::new(backend, Theme::new(true), 40, 16).unwrap();
    let mut driver = TuiTestDriver::new(app);

    // View 3 Hygiene on Narrow shows ultra-compact sub-tabs at 40 cols and compact at 60 cols.
    driver.press_key(press(KeyCode::Char('3')));
    let hygiene_40 = driver.render_text(40, 16);
    assert_eq!(driver.app.hygiene_tab(), HygieneTab::Conflicts);
    assert!(
        hygiene_40.contains("Conf(0)"),
        "missing Conf(0):\n{hygiene_40}"
    );
    assert!(
        hygiene_40.contains("Dup(0)"),
        "missing Dup(0):\n{hygiene_40}"
    );
    assert!(
        hygiene_40.contains("Tags(0)"),
        "missing Tags(0):\n{hygiene_40}"
    );
    assert!(
        hygiene_40.contains("Trash(0)"),
        "missing Trash(0):\n{hygiene_40}"
    );
    assert!(hygiene_40.contains("Queue"));
    assert!(hygiene_40.contains("Detail"));
    let hygiene_60 = driver.render_text(60, 20);
    assert!(hygiene_60.contains("[Conf (0)]"));
    assert!(hygiene_60.contains("[Trash (0)]"));

    // View 2 Sync & LAN Serve on 40x20 uses ultra-compact mode labels without clipping.
    driver.press_key(press(KeyCode::Char('2')));
    let view2_40 = driver.render_text(40, 20);
    assert!(view2_40.contains("Local"), "missing Local:\n{view2_40}");
    assert!(view2_40.contains("Cloud"), "missing Cloud:\n{view2_40}");

    // View 4 footer advertises `f Refresh` on Wide.
    driver.press_key(press(KeyCode::Char('4')));
    let view4_wide = driver.render_text(120, 30);
    assert!(view4_wide.contains("f Refresh"));

    // Help overlay on Narrow uses compact title and scrolls past unwrapped line count.
    driver.press_key(press(KeyCode::Char('?')));
    let help_top = driver.render_text(40, 16);
    assert!(help_top.contains(" Help ("));
    for _ in 0..80 {
        driver.press_key(press(KeyCode::Char('j')));
    }
    let help_bottom = driver.render_text(40, 16);
    assert!(
        help_bottom.contains("Quit cleanly"),
        "wrapped scroll did not reach bottom of help overlay on Narrow:\n{help_bottom}"
    );
    driver.press_key(press(KeyCode::Esc));
}

#[tokio::test]
async fn view4_modals_do_not_panic_at_minimum_40x12_and_picker_scrolls() {
    let (_tmp, lib_root, backend, _dev_id) = seeded_backend();

    // Seed 10 live playlists + 1 tombstoned playlist containing a trashed track
    // so `r` opens RestoreTrashPlaylistPicker with enough entries to verify scrolling.
    let session = backend.open_session().unwrap();
    for idx in 1..=10 {
        session
            .create_playlist(&format!("Playlist {idx:02}"))
            .unwrap();
    }
    let drop_pl = session.create_playlist("OldCrate").unwrap();
    write_minimal_flac(&lib_root.join("OldCrate/Beta.flac"), [2u8; 16]);
    session.scan_library().unwrap();
    session.sync_with(SyncRunOptions::default()).await.unwrap();

    let beta = backend
        .store
        .list_tracks()
        .unwrap()
        .into_iter()
        .find(|t| t.canonical_filename.contains("Beta"))
        .unwrap();
    session.tombstone_playlist(drop_pl.playlist_id).unwrap();
    session.sync_with(SyncRunOptions::default()).await.unwrap();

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
            trash_relative_path: trash_beta_rel,
            byte_size: 42,
            trashed_at: Utc::now() - Duration::days(2),
        })
        .unwrap();

    let app = TuiApp::new(backend, Theme::new(false), 120, 36).unwrap();
    let mut driver = TuiTestDriver::new(app);
    driver.press_and_drain(press(KeyCode::Char('4'))).await;

    // Focus Trash pane and open RestoreTrashPlaylistPicker via `r`.
    driver.press_key(press(KeyCode::Tab));
    driver.press_key(press(KeyCode::Char('r')));
    assert!(matches!(
        driver.app.mode(),
        InputMode::ModalOverlay(ModalKind::RestoreTrashPlaylistPicker { .. })
    ));

    // Move cursor to the bottom playlist and verify picker renders safely at 40x12 and scrolls.
    for _ in 0..9 {
        driver.press_key(press(KeyCode::Char('j')));
    }
    let min_text = driver.render_text(40, 12);
    assert!(
        min_text.contains("[ Cancel ]"),
        "missing Cancel:\n{min_text}"
    );
    assert!(
        min_text.contains("[ Restore ]"),
        "missing Restore:\n{min_text}"
    );
    let cancel_pos = min_text.find("[ Cancel ]").unwrap();
    let restore_pos = min_text.find("[ Restore ]").unwrap();
    assert!(
        cancel_pos < restore_pos,
        "Restore modal must place [ Cancel ] before [ Restore ]"
    );

    let taller = driver.render_text(60, 16);
    assert!(
        taller.contains("Playlist 10"),
        "picker must scroll to show focused cursor item:\n{taller}"
    );

    driver.press_key(press(KeyCode::Esc));

    // Confirm Pair QR modal renders safely at 40x12 without clamp panics.
    driver.press_and_drain(press(KeyCode::Char('p'))).await;
    assert_eq!(
        driver.app.mode(),
        &InputMode::ModalOverlay(ModalKind::PairDeviceQr)
    );
    let qr_text = driver.render_text(40, 12);
    assert!(qr_text.contains("Pair New Device"));
}
