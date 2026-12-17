use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use lomus_cli::tui::SyncOrigin;
use lomus_cli::tui::app::{
    AppEffect, AppMessage, TuiApp, TuiBackend, spawn_effect, spawn_effect_with_progress,
};
use lomus_cli::tui::state::{ActiveView, InputMode, LibraryPane, ModalKind, Notice};
use lomus_cli::tui::theme::Theme;
use lomus_core::{
    CoreError, CredentialStore, FsOps, LocalStore, MemoryCatalogServer, MemoryCredentialStore,
    MemoryDeviceDiscovery, RealFsOps, SessionAdapters, SyncMode, SyncPhase, SyncProgressEvent,
    SyncSession,
};
use lomus_server::{ServerConfig, router};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::style::Color;
use sqlx::PgPool;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use uuid::Uuid;

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn repeat(code: KeyCode) -> KeyEvent {
    KeyEvent::new_with_kind(code, KeyModifiers::NONE, KeyEventKind::Repeat)
}

fn type_str(app: &mut TuiApp, text: &str) {
    for ch in text.chars() {
        app.handle_key_event(press(KeyCode::Char(ch)));
    }
}

fn render_text(app: &TuiApp, width: u16, height: u16) -> String {
    let backend = TestBackend::new(width, height);
    let mut term = Terminal::new(backend).unwrap();
    term.draw(|f| app.render(f)).unwrap();
    let buf = term.backend().buffer();
    let mut out = String::new();
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            out.push_str(buf[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

fn write_minimal_flac(path: &Path, md5: [u8; 16]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let mut buf = Vec::with_capacity(42);
    buf.extend_from_slice(b"fLaC");
    buf.extend_from_slice(&[0x80, 0x00, 0x00, 0x22]);
    buf.extend_from_slice(&4096u16.to_be_bytes());
    buf.extend_from_slice(&4096u16.to_be_bytes());
    buf.extend_from_slice(&[0u8; 6]);
    let packed: u64 = (44100u64 << 44) | (1u64 << 41) | (15u64 << 36) | 44100u64;
    buf.extend_from_slice(&packed.to_be_bytes());
    buf.extend_from_slice(&md5);
    fs::write(path, buf).unwrap();
}

struct TuiHarness {
    _tmp: TempDir,
    lib_root: std::path::PathBuf,
    store: LocalStore,
    server: MemoryCatalogServer,
    backend: TuiBackend,
}

impl TuiHarness {
    fn uninitialized() -> Self {
        let tmp = TempDir::new().unwrap();
        let lib_root = tmp.path().join("library");
        let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
        let creds = Arc::new(MemoryCredentialStore::new());
        let backend = TuiBackend::from_store(store.clone(), creds);
        Self {
            _tmp: tmp,
            lib_root,
            store,
            server: MemoryCatalogServer::new(),
            backend,
        }
    }

    fn seeded() -> Self {
        let tmp = TempDir::new().unwrap();
        let device_id = Uuid::new_v4();
        let lib_root = tmp.path().join("library");
        fs::create_dir_all(&lib_root).unwrap();

        let server = MemoryCatalogServer::new();
        server.register_device(device_id, "desktop", "linux");
        let remote = Arc::new(server.connect(device_id));

        let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
        store
            .set_device_registration(device_id, "https://memory.catalog.test", &lib_root)
            .unwrap();
        store.set_sync_mode(SyncMode::LocalOnly).unwrap();

        let creds = Arc::new(MemoryCredentialStore::new());
        creds.save_token(device_id, "mem-token").unwrap();

        write_minimal_flac(&lib_root.join("Ambient").join("drift.flac"), [0x01; 16]);
        write_minimal_flac(&lib_root.join("Ambient").join("mist.flac"), [0x02; 16]);
        write_minimal_flac(&lib_root.join("Jazz").join("blue_train.flac"), [0x03; 16]);
        write_minimal_flac(&lib_root.join("Jazz").join("so_what.flac"), [0x04; 16]);

        let session = SyncSession::open_with(
            store.clone(),
            creds.clone(),
            SessionAdapters {
                remote: Some(remote.clone()),
                fs_ops: Arc::new(RealFsOps),
                discovery: Arc::new(MemoryDeviceDiscovery::new()),
                ..SessionAdapters::default()
            },
        )
        .unwrap();
        session.scan_library().unwrap();

        let mut backend = TuiBackend::from_store(store.clone(), creds);
        backend.remote_override = Some(remote);
        backend.discovery_override = Some(Arc::new(MemoryDeviceDiscovery::new()));

        Self {
            _tmp: tmp,
            lib_root,
            store,
            server,
            backend,
        }
    }
}

#[test]
fn uninitialized_renders_inline_guidance_and_handles_all_breakpoints_including_0x0() {
    let h = TuiHarness::uninitialized();
    let mut app = TuiApp::new(h.backend, Theme::new(false), 120, 40).unwrap();

    for (w, h_rows) in [(140, 40), (100, 30), (60, 24)] {
        app.handle_resize(w, h_rows);
        let text = render_text(&app, w, h_rows);
        assert!(
            text.contains("Your music, bit-exact across every device."),
            "width={w}"
        );
    }

    // 0x0 must never panic.
    let zero = render_text(&app, 0, 0);
    assert!(zero.is_empty());

    // Below 40x12 renders too-small guard and q still quits cleanly.
    app.handle_resize(35, 10);
    let tiny = render_text(&app, 35, 10);
    assert!(tiny.contains("Terminal too small"));
    app.handle_key_event(press(KeyCode::Char('q')));
    assert!(app.should_quit);
}

#[test]
fn shell_tabs_help_overlay_scroll_and_exact_cursor_restoration() {
    let h = TuiHarness::seeded();
    let mut app = TuiApp::new(h.backend, Theme::new(false), 140, 40).unwrap();

    // Move Track cursor down twice.
    app.handle_key_event(press(KeyCode::Char('j')));
    app.handle_key_event(press(KeyCode::Char('j')));
    assert_eq!(app.library().track_cursor(), 2);

    // Tab views 2, 3, 4 render honest read-only summaries.
    app.handle_key_event(press(KeyCode::Char('2')));
    assert_eq!(app.active_view, ActiveView::SyncAndServe);
    assert!(render_text(&app, 140, 40).contains("SYNC & LAN SERVE"));

    app.handle_key_event(press(KeyCode::Char('3')));
    assert_eq!(app.active_view, ActiveView::Hygiene);
    assert!(render_text(&app, 140, 40).contains("HYGIENE"));

    app.handle_key_event(press(KeyCode::Char('4')));
    assert_eq!(app.active_view, ActiveView::DevicesAndTrash);
    assert!(render_text(&app, 140, 40).contains("DEVICES & TRASH"));

    app.handle_key_event(press(KeyCode::Char('1')));
    assert_eq!(app.active_view, ActiveView::Library);

    // Open '?' Help Overlay: context-first order puts TRACKS PANE before GLOBAL SHELL.
    app.handle_key_event(press(KeyCode::Char('?')));
    let help_frame = render_text(&app, 140, 40);
    let tracks_pos = help_frame.find("TRACKS PANE (FOCUSED)").unwrap();
    let global_pos = help_frame.find("GLOBAL SHELL").unwrap();
    assert!(tracks_pos < global_pos);

    // Scroll Help and close via Esc, verifying exact cursor & focus restored.
    app.handle_key_event(press(KeyCode::Char('j')));
    app.handle_key_event(press(KeyCode::Esc));
    assert_eq!(app.mode, InputMode::Browse);
    assert_eq!(app.library().track_cursor(), 2);

    // Re-open Help and verify 'q' closes Help cleanly without quitting the app.
    app.handle_key_event(press(KeyCode::Char('?')));
    assert!(matches!(
        app.mode,
        InputMode::ModalOverlay(ModalKind::Help { .. })
    ));
    app.handle_key_event(press(KeyCode::Char('q')));
    assert_eq!(app.mode, InputMode::Browse);
    assert!(!app.should_quit);
}

#[test]
fn strict_input_isolation_and_live_filter() {
    let h = TuiHarness::seeded();
    let mut app = TuiApp::new(h.backend, Theme::new(false), 140, 40).unwrap();
    assert_eq!(app.library().filtered_track_indices().len(), 4);

    // Enter Filter mode; typing 'q', 'j', 's', '1' must never quit, move cursor, sync, or switch tab!
    app.handle_key_event(press(KeyCode::Char('/')));
    assert_eq!(app.mode, InputMode::Filter);
    type_str(&mut app, "qjs1");
    assert!(!app.should_quit);
    assert_eq!(app.active_view, ActiveView::Library);
    assert!(!app.sync.is_in_flight());
    assert_eq!(app.library().filter_query(), "qjs1");
    assert_eq!(app.library().filtered_track_indices().len(), 0);

    // Esc clears filter cleanly.
    app.handle_key_event(press(KeyCode::Esc));
    assert_eq!(app.mode, InputMode::Browse);
    assert_eq!(app.library().filtered_track_indices().len(), 4);

    // Filter for "blue" and Keep with Enter.
    app.handle_key_event(press(KeyCode::Char('/')));
    type_str(&mut app, "blue");
    app.handle_key_event(press(KeyCode::Enter));
    assert_eq!(app.mode, InputMode::Browse);
    assert_eq!(app.library().filtered_track_indices().len(), 1);
    let view = render_text(&app, 140, 40);
    assert!(view.contains("blue_train.flac"));
}

#[test]
fn playlist_crud_modals_64b_preview_and_cancel_default_safety() {
    let h = TuiHarness::seeded();
    let mut app = TuiApp::new(h.backend, Theme::new(false), 140, 40).unwrap();

    // Focus Playlists pane and open Create modal.
    app.handle_key_event(press(KeyCode::Tab));
    app.handle_key_event(press(KeyCode::Char('n')));
    type_str(&mut app, "Nocturne / Beats?");
    let modal_view = render_text(&app, 140, 40);
    assert!(modal_view.contains("Nocturne _ Beats_"));
    assert!(modal_view.contains("/64B)"));
    assert!(!app.should_quit); // typing 'n'/'q' inside modal didn't quit!

    app.handle_key_event(press(KeyCode::Enter));
    assert!(h.lib_root.join("Nocturne _ Beats_").is_dir());

    // Rename newly created Playlist (currently focused).
    app.handle_key_event(press(KeyCode::Char('r')));
    // Clear existing text with backspaces.
    for _ in 0..20 {
        app.handle_key_event(press(KeyCode::Backspace));
    }
    type_str(&mut app, "Late Night");
    app.handle_key_event(press(KeyCode::Enter));
    assert!(h.lib_root.join("Late Night").is_dir());

    // Delete Playlist confirmation defaults to [ Cancel ]!
    app.handle_key_event(press(KeyCode::Char('d')));
    assert!(matches!(
        app.mode,
        InputMode::ModalOverlay(ModalKind::ConfirmTombstonePlaylist {
            confirm_focused: false,
            ..
        })
    ));
    // Pressing Enter immediately cancels without deleting!
    app.handle_key_event(press(KeyCode::Enter));
    assert_eq!(app.mode, InputMode::Browse);
    assert!(h.lib_root.join("Late Night").is_dir());

    // Re-open Delete modal, Tab to [ Move to Trash ], Enter confirms!
    app.handle_key_event(press(KeyCode::Char('d')));
    app.handle_key_event(press(KeyCode::Tab));
    app.handle_key_event(press(KeyCode::Enter));
    assert!(!h.lib_root.join("Late Night").exists());
}

#[test]
fn space_ignores_repeat_and_morphing_batch_editor_applies_across_breakpoints() {
    let h = TuiHarness::seeded();
    let mut app = TuiApp::new(h.backend, Theme::new(false), 140, 40).unwrap();

    // Tracks sort alphabetically: 0=blue_train.flac, 1=drift.flac, 2=mist.flac, 3=so_what.flac.
    // Repeat Space must not toggle!
    app.handle_key_event(repeat(KeyCode::Char(' ')));
    assert!(app.library().selected_track_ids().is_empty());

    // Select drift.flac (1) and mist.flac (2) via Press Space -> Wide pane morphs into Batch Editor!
    app.handle_key_event(press(KeyCode::Char('j')));
    app.handle_key_event(press(KeyCode::Char(' ')));
    app.handle_key_event(press(KeyCode::Char('j')));
    app.handle_key_event(press(KeyCode::Char(' ')));
    assert_eq!(app.library().selected_track_ids().len(), 2);
    assert!(app.library().batch_panel_active());

    let wide_view = render_text(&app, 140, 40);
    assert!(wide_view.contains("BATCH EDITOR (2 Tracks)"));

    // Tab into Morphing Batch Editor (cursor 0 = first Playlist "Ambient", 1 = "Jazz", 2 = Artist).
    app.handle_key_event(press(KeyCode::Tab));
    // Move down to Jazz and toggle Checked.
    app.handle_key_event(press(KeyCode::Char('j')));
    app.handle_key_event(press(KeyCode::Char(' ')));
    // Move down to Artist tag field, press Enter -> InputMode::EditField.
    app.handle_key_event(press(KeyCode::Char('j')));
    app.handle_key_event(press(KeyCode::Enter));
    assert!(matches!(app.mode, InputMode::EditField(_)));
    // Modal input isolation inside EditField: q/j///s stay inside text buffer and do not trigger global shortcuts!
    type_str(&mut app, "q/s j ");
    assert!(!app.should_quit);
    assert!(!app.sync.is_in_flight());
    let edit_frame = render_text(&app, 140, 40);
    assert!(edit_frame.contains("[EDIT]"));
    // Discard unsaved field edit with Esc and re-enter with clean Miles Davis value.
    app.handle_key_event(press(KeyCode::Esc));
    assert_eq!(app.mode, InputMode::Browse);
    app.handle_key_event(press(KeyCode::Enter));
    type_str(&mut app, "Miles Davis");
    // Tab commits Artist and advances to Album tag field!
    app.handle_key_event(press(KeyCode::Tab));
    assert!(matches!(
        app.mode,
        InputMode::EditField(ref e) if e.field == lomus_cli::tui::state::BatchTagField::Album
    ));
    type_str(&mut app, "Kind of Blue");
    app.handle_key_event(press(KeyCode::Enter));

    // Apply with 'a'.
    app.handle_key_event(press(KeyCode::Char('a')));

    // Verify local copy appeared under Jazz/ and tags applied to both tracks in store!
    assert!(h.lib_root.join("Jazz").join("drift.flac").exists());
    assert!(h.lib_root.join("Jazz").join("mist.flac").exists());
    let snap = h.store.effective_library_snapshot().unwrap();
    let miles_count = snap
        .track_tags
        .iter()
        .filter(|t| t.field_name == "artist" && t.field_value.as_deref() == Some("Miles Davis"))
        .count();
    assert_eq!(miles_count, 2);

    // Resize to Medium (100x30) and press 'b' -> opens DetailDrawer Batch modal!
    app.handle_resize(100, 30);
    app.handle_key_event(press(KeyCode::Char('b')));
    assert_eq!(app.mode, InputMode::ModalOverlay(ModalKind::DetailDrawer));
    let medium_drawer = render_text(&app, 100, 30);
    assert!(medium_drawer.contains("BATCH EDITOR (2 Tracks)"));
}

#[tokio::test]
async fn async_sync_with_server_and_monotonic_request_id_discards_stale_snapshot() {
    let h = TuiHarness::seeded();
    let mut app = TuiApp::new(h.backend.clone(), Theme::new(false), 140, 40).unwrap();

    // Newer snapshot arrives first at request_id = 5.
    let fresh_data = h.backend.load_library_data().unwrap();
    app.apply_message(AppMessage::SnapshotLoaded {
        request_id: 5,
        result: Ok(fresh_data),
    });
    assert_eq!(app.latest_snapshot_req_id, 5);

    // Stale snapshot at request_id = 2 with empty library MUST be discarded!
    app.apply_message(AppMessage::SnapshotLoaded {
        request_id: 2,
        result: Ok(Default::default()),
    });
    assert_eq!(app.data.tracks.len(), 4);

    // Trigger background sync via 's'.
    let effect = app.handle_key_event(press(KeyCode::Char('s'))).unwrap();
    assert!(matches!(effect, AppEffect::RunInteractiveSync { .. }));
    assert!(app.sync.is_in_flight());

    let (tx, mut rx) = mpsc::unbounded_channel();
    spawn_effect(&app.backend, &tx, effect);
    let msg = rx.recv().await.unwrap();
    app.apply_message(msg);

    assert!(!app.sync.is_in_flight());
    assert!(app.data.last_pulled_seq > 0);
    assert_eq!(app.data.pending_outbox_count, 0);
    assert_eq!(h.server.snapshot().tracks.len(), 4);
}

#[test]
fn no_color_renders_reset_colors_only_and_keeps_glyphs() {
    let h = TuiHarness::seeded();
    let app = TuiApp::new(h.backend, Theme::new(true), 140, 40).unwrap();
    let backend = TestBackend::new(140, 40);
    let mut term = Terminal::new(backend).unwrap();
    term.draw(|f| app.render(f)).unwrap();

    let buf = term.backend().buffer();
    let mut saw_focus = false;
    let mut saw_diamond = false;
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            let cell = &buf[(x, y)];
            assert_eq!(cell.fg, Color::Reset, "fg at ({x},{y})");
            assert_eq!(cell.bg, Color::Reset, "bg at ({x},{y})");
            if cell.symbol() == "▸" {
                saw_focus = true;
            }
            if cell.symbol() == "◆" {
                saw_diamond = true;
            }
        }
    }
    assert!(saw_focus);
    assert!(saw_diamond);
}

#[test]
fn single_track_inspector_playlist_membership_toggle_and_narrow_drawer() {
    let h = TuiHarness::seeded();
    let mut app = TuiApp::new(h.backend, Theme::new(false), 140, 40).unwrap();

    // Focused Track 0 is blue_train.flac (in Jazz, NOT in Ambient).
    // Tab once -> Inspector pane; Ambient is row 0; press Enter -> adds Ambient membership & copies file!
    app.handle_key_event(press(KeyCode::Tab));
    app.handle_key_event(press(KeyCode::Enter));
    assert!(h.lib_root.join("Ambient").join("blue_train.flac").is_file());

    // Resize to Narrow (60x24) -> [p] opens NarrowPlaylistDrawer, Esc closes cleanly.
    app.handle_resize(60, 24);
    app.handle_key_event(press(KeyCode::Char('p')));
    assert_eq!(
        app.mode,
        InputMode::ModalOverlay(ModalKind::NarrowPlaylistDrawer)
    );
    let drawer = render_text(&app, 60, 24);
    assert!(drawer.contains("All Tracks"));
    app.handle_key_event(press(KeyCode::Esc));
    assert_eq!(app.mode, InputMode::Browse);
}

#[test]
fn cli_entrypoint_dispatches_bare_and_tui_while_preserving_subcommands() {
    use clap::Parser;
    use lomus_cli::{Cli, Command};

    let bare = Cli::try_parse_from(["lomus"]).unwrap();
    assert!(bare.is_tui_command());
    assert!(bare.command.is_none());

    let explicit = Cli::try_parse_from(["lomus", "--data-dir", "/tmp/lomus-test", "tui"]).unwrap();
    assert!(explicit.is_tui_command());
    assert!(matches!(
        explicit.command,
        Some(Command::Tui { welcome: false })
    ));
    assert_eq!(
        explicit.data_dir.as_deref(),
        Some(Path::new("/tmp/lomus-test"))
    );

    let sync_cmd = Cli::try_parse_from(["lomus", "sync"]).unwrap();
    assert!(!sync_cmd.is_tui_command());
}

#[derive(Default)]
struct LockingRenameFsOps {
    lock_renames: AtomicBool,
}

impl FsOps for LockingRenameFsOps {
    fn rename_file(&self, from: &Path, to: &Path) -> io::Result<()> {
        RealFsOps.rename_file(from, to)
    }

    fn is_sharing_violation(&self, err: &io::Error) -> bool {
        err.kind() == io::ErrorKind::PermissionDenied || RealFsOps.is_sharing_violation(err)
    }

    fn retry_delays(&self) -> Vec<std::time::Duration> {
        vec![std::time::Duration::ZERO]
    }

    fn rename_dir(&self, from: &Path, to: &Path) -> io::Result<()> {
        if self.lock_renames.load(Ordering::SeqCst) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "locked by external player",
            ));
        }
        RealFsOps.rename_dir(from, to)
    }
}

#[tokio::test]
async fn narrow_tab_cycling_membership_badges_hygiene_count_and_grapheme_truncation() {
    let h = TuiHarness::seeded();
    // Add a long Unicode Canonical Filename to verify TestBackend middle-ellipsize preservation.
    let long_name = "01 - Très Lǒng Track Name For Terminal Width Boundary Check (Live).flac";
    write_minimal_flac(&h.lib_root.join("Ambient").join(long_name), [0x55; 16]);
    let session = SyncSession::open_with(
        h.store.clone(),
        h.backend.credentials.clone(),
        SessionAdapters {
            remote: h.backend.remote_override.clone(),
            ..SessionAdapters::default()
        },
    )
    .unwrap();
    session.scan_library().unwrap();
    session.sync().await.unwrap();

    let fs_mock = Arc::new(LockingRenameFsOps::default());
    let mut backend = h.backend.clone();
    backend.fs_ops = fs_mock.clone();

    let mut app = TuiApp::new(backend, Theme::new(false), 120, 40).unwrap();

    // Wide 120: Hygiene(5) count, [NORMAL] footer pill, All Tracks Playlist Membership badges, and middle-ellipsized filename.
    let wide_120 = render_text(&app, 120, 40);
    assert!(wide_120.contains("[3] Hygiene(5)"));
    assert!(wide_120.contains("[NORMAL]"));
    assert!(wide_120.contains("[Ambient]"));
    assert!(wide_120.contains("[Jazz]"));
    assert!(wide_120.contains("…") && wide_120.contains(".flac"));

    // Medium 100 still renders Membership badges in Tracks list.
    let med_100 = render_text(&app, 100, 30);
    assert!(med_100.contains("[Ambient]") || med_100.contains("[Jazz]"));

    // Narrow 60x24: collapsed top bar ([1] Lib, [3] Hyg(5), [4] Dev), 1-row breadcrumb, Tab cycles Tracks -> Inspector -> Playlists.
    app.handle_resize(60, 24);
    let narrow_tracks = render_text(&app, 60, 24);
    assert!(narrow_tracks.contains("[1] Lib"));
    assert!(narrow_tracks.contains("[3] Hyg(5)"));
    assert!(
        narrow_tracks.contains("Playlists ›  Tracks  ›  Inspector")
            || (narrow_tracks.contains("Playlists")
                && narrow_tracks.contains("Tracks")
                && narrow_tracks.contains("Inspector"))
    );
    assert!(narrow_tracks.contains("[Ambient]") || narrow_tracks.contains("[Jazz]"));

    app.handle_key_event(press(KeyCode::Tab));
    assert_eq!(app.library().focus(), LibraryPane::Inspector);
    let narrow_insp = render_text(&app, 60, 24);
    assert!(narrow_insp.contains("TRACK INSPECTOR"));

    app.handle_key_event(press(KeyCode::Tab));
    assert_eq!(app.library().focus(), LibraryPane::Playlists);
    let narrow_pl = render_text(&app, 60, 24);
    assert!(narrow_pl.contains("All Tracks"));

    // Move to custom Playlist ("Ambient") and trigger deferred-lock rename -> surfaces warning banner!
    app.handle_key_event(press(KeyCode::Char('j')));
    fs_mock.lock_renames.store(true, Ordering::SeqCst);
    app.handle_key_event(press(KeyCode::Char('r')));
    type_str(&mut app, " Locked");
    app.handle_key_event(press(KeyCode::Enter));
    let warn_frame = render_text(&app, 120, 40);
    assert!(warn_frame.contains("Deferred folder rename"));
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn tui_syncs_with_real_lomus_server_over_http(pool: PgPool) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app_router = router(
        pool.clone(),
        ServerConfig {
            bootstrap_secret: "tui-secret".to_string(),
            r2: None,
        },
    );
    tokio::spawn(async move {
        axum::serve(listener, app_router).await.unwrap();
    });
    let server_url = format!("http://{addr}");

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let lib_root = tmp.path().join("library");
    fs::create_dir_all(&lib_root).unwrap();
    write_minimal_flac(&lib_root.join("Ambient").join("rain.flac"), [0x77; 16]);

    lomus_cli::run_from_with_options(
        [
            "lomus",
            "--data-dir",
            data_dir.to_str().unwrap(),
            "init",
            "--server-url",
            &server_url,
            "--name",
            "tui-pc",
            "--platform",
            "linux",
            "--library-root",
            lib_root.to_str().unwrap(),
            "--bootstrap-secret",
            "tui-secret",
        ],
        lomus_cli::CliRunOptions {
            use_os_keyring: false,
        },
    )
    .await
    .unwrap();

    let store = LocalStore::open(data_dir.join("lomus.db")).unwrap();
    let creds: Arc<dyn CredentialStore> = Arc::new(lomus_cli::DesktopCredentialStore::file_only(
        data_dir.join("credentials.json"),
    ));
    let session =
        SyncSession::open_with(store.clone(), creds.clone(), SessionAdapters::default()).unwrap();
    session.scan_library().unwrap();

    let backend = TuiBackend::from_store(store, creds);
    let mut app = TuiApp::new(backend, Theme::new(false), 120, 40).unwrap();
    let before = render_text(&app, 120, 40);
    assert!(before.contains("rain.flac"));
    assert!(app.data.pending_outbox_count > 0);
    assert!(before.contains("Outbox"));

    let effect = app.handle_key_event(press(KeyCode::Char('s'))).unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    spawn_effect(&app.backend, &tx, effect);
    let msg = rx.recv().await.unwrap();
    app.apply_message(msg);

    let after = render_text(&app, 120, 40);
    assert!(after.contains("Synced"));
    assert_eq!(app.data.pending_outbox_count, 0);
    assert!(app.data.last_pulled_seq > 0);
}

#[tokio::test]
async fn browse_sync_live_strip_view2_phase_refresh_and_cancel_modal() {
    let harness = TuiHarness::seeded();
    let mut app = TuiApp::new(harness.backend.clone(), Theme::new(false), 120, 40).unwrap();

    // Establish active filter, track cursor, selection, and Batch panel before starting sync.
    app.handle_key_event(press(KeyCode::Char('/')));
    type_str(&mut app, "blue");
    app.handle_key_event(press(KeyCode::Enter));
    let selected_id = app.data.tracks[app.library().filtered_track_indices()[0]]
        .track
        .track_id;
    app.handle_key_event(press(KeyCode::Char(' ')));
    app.handle_key_event(press(KeyCode::Char('b')));
    assert!(app.is_batch_mode());
    assert_eq!(app.library().filter_query(), "blue");
    assert!(app.library().selected_track_ids().contains(&selected_id));

    // Press 's' to initiate background sync while keeping RunInteractiveSync in flight.
    let eff = app.handle_key_event(press(KeyCode::Char('s'))).unwrap();
    assert!(matches!(eff, AppEffect::RunInteractiveSync { .. }));
    let req_id = app.sync.active_request_id().expect("active sync req_id");

    // Emit determinate DownloadingTracks event -> Top Bar badge + 1-line Strip in View 1,
    // and triggers the initial non-blocking LoadSnapshot live refresh.
    let initial_refresh = app.apply_message(AppMessage::SyncProgress {
        request_id: req_id,
        event: SyncProgressEvent {
            phase: SyncPhase::DownloadingTracks,
            items_done: 1,
            items_total: Some(2),
            bytes_done: 512 * 1024,
            bytes_total: Some(1024 * 1024),
            current_item: Some("Ambient/\x1b[31mlive\x07/rain.flac".to_string()),
            phase_completed: false,
        },
    });
    assert!(matches!(
        initial_refresh,
        Some(AppEffect::LoadSnapshot { .. })
    ));
    let view1 = render_text(&app, 120, 40);
    assert!(view1.contains("Tracks"));
    assert!(view1.contains("50%"));
    assert!(view1.contains("Ambient/live/rain.flac"));
    assert!(!view1.contains('\x1b'));
    assert!(!view1.contains('\x07'));

    // Higher-priority Warning notice overrides the 1-line Live Progress Strip cleanly.
    app.notice = Some(Notice::warning("Disk nearly full"));
    let warned = render_text(&app, 120, 40);
    assert!(warned.contains("Disk nearly full"));
    app.notice = None;

    // Switching to View 2 renders full Sync Status Card alongside metadata.
    app.handle_key_event(press(KeyCode::Char('2')));
    let view2 = render_text(&app, 120, 40);
    assert!(view2.contains("SYNC & LAN SERVE (View 2)"));
    assert!(view2.contains("Downloading Tracks"));
    assert!(view2.contains("50%"));
    app.handle_key_event(press(KeyCode::Char('1')));

    // Completing a major phase while a LoadSnapshot is still in flight queues a single coalesced
    // follow-up refresh rather than piling concurrent SQLite reads, then dispatches on completion.
    let coalesced = app.apply_message(AppMessage::SyncProgress {
        request_id: req_id,
        event: SyncProgressEvent {
            phase: SyncPhase::ScanningLibrary,
            items_done: 4,
            items_total: Some(4),
            bytes_done: 0,
            bytes_total: None,
            current_item: None,
            phase_completed: true,
        },
    });
    assert!(coalesced.is_none());

    let initial_snap_req_id = match initial_refresh.as_ref() {
        Some(AppEffect::LoadSnapshot { request_id }) => *request_id,
        _ => panic!("expected LoadSnapshot"),
    };
    let (tx, mut rx) = mpsc::unbounded_channel();
    spawn_effect_with_progress(&app.backend, &tx, Some(&tx), initial_refresh.unwrap());
    let snap_msg = rx.recv().await.unwrap();
    let queued_refresh = app.apply_message(snap_msg);
    assert!(matches!(
        queued_refresh,
        Some(AppEffect::LoadSnapshot { .. })
    ));

    spawn_effect_with_progress(&app.backend, &tx, Some(&tx), queued_refresh.unwrap());
    let snap_msg2 = rx.recv().await.unwrap();
    assert!(app.apply_message(snap_msg2).is_none());
    assert!(app.is_batch_mode());
    assert_eq!(app.library().filter_query(), "blue");
    assert!(app.library().selected_track_ids().contains(&selected_id));

    // Esc clears active filter first; once filter is empty, Esc during in-flight sync opens ConfirmCancelSync.
    app.handle_key_event(press(KeyCode::Esc));
    assert!(app.library().filter_query().is_empty());
    assert!(matches!(app.mode, InputMode::Browse));
    app.handle_key_event(press(KeyCode::Esc));
    assert!(matches!(
        app.mode,
        InputMode::ModalOverlay(ModalKind::ConfirmCancelSync {
            confirm_focused: false
        })
    ));
    app.handle_key_event(press(KeyCode::Esc));
    assert!(matches!(app.mode, InputMode::Browse));

    // q opens ConfirmCancelSync ([Keep Syncing] default); Tab + Enter sets cancel token and awaits clean SyncCancelled quit.
    let cancel_token = app.sync.active_cancel_token().cloned().unwrap();
    app.handle_key_event(press(KeyCode::Char('q')));
    assert!(matches!(
        app.mode,
        InputMode::ModalOverlay(ModalKind::ConfirmCancelSync {
            confirm_focused: false
        })
    ));
    app.handle_key_event(press(KeyCode::Tab));
    app.handle_key_event(press(KeyCode::Enter));
    assert!(cancel_token.is_cancelled());
    assert!(!app.should_quit);

    let refreshed = app.backend.load_library_data().map_err(|e| e.to_string());
    app.apply_message(AppMessage::SyncFinished {
        request_id: req_id,
        result: Err(CoreError::SyncCancelled.to_string()),
        refreshed,
        probe: None,
    });
    assert!(app.should_quit);
    // An older in-flight LoadSnapshot reply arriving after SyncFinished must be ignored.
    assert!(initial_snap_req_id < app.latest_snapshot_req_id);
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn tui_sync_streams_live_progress_with_spawn_effect_with_progress(pool: PgPool) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app_router = router(
        pool.clone(),
        ServerConfig {
            bootstrap_secret: "tui-stream-secret".to_string(),
            r2: None,
        },
    );
    tokio::spawn(async move {
        axum::serve(listener, app_router).await.unwrap();
    });
    let server_url = format!("http://{addr}");

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let lib_root = tmp.path().join("library");
    fs::create_dir_all(&lib_root).unwrap();
    write_minimal_flac(
        &lib_root.join("Ambient").join("live_stream.flac"),
        [0x79; 16],
    );

    lomus_cli::run_from_with_options(
        [
            "lomus",
            "--data-dir",
            data_dir.to_str().unwrap(),
            "init",
            "--server-url",
            &server_url,
            "--name",
            "tui-stream-pc",
            "--platform",
            "linux",
            "--library-root",
            lib_root.to_str().unwrap(),
            "--bootstrap-secret",
            "tui-stream-secret",
        ],
        lomus_cli::CliRunOptions {
            use_os_keyring: false,
        },
    )
    .await
    .unwrap();

    let store = LocalStore::open(data_dir.join("lomus.db")).unwrap();
    let creds: Arc<dyn CredentialStore> = Arc::new(lomus_cli::DesktopCredentialStore::file_only(
        data_dir.join("credentials.json"),
    ));
    let backend = TuiBackend::from_store(store, creds);
    let mut app = TuiApp::new(backend, Theme::new(false), 120, 40).unwrap();

    let effect = app.handle_key_event(press(KeyCode::Char('s'))).unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    spawn_effect_with_progress(&app.backend, &tx, Some(&tx), effect);

    let mut seen_progress = 0usize;
    while app.sync.is_in_flight() {
        let msg = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv())
            .await
            .expect("timeout waiting for RunSync live progress")
            .expect("channel closed");
        if matches!(msg, AppMessage::SyncProgress { .. }) {
            seen_progress += 1;
        }
        if let Some(follow_up) = app.apply_message(msg) {
            spawn_effect_with_progress(&app.backend, &tx, Some(&tx), follow_up);
        }
    }

    assert!(
        seen_progress > 0,
        "expected SyncProgress stream during RunSync"
    );
    let after = render_text(&app, 120, 40);
    assert!(after.contains("Synced"));
    assert!(after.contains("live_stream.flac"));
}

#[tokio::test]
async fn background_sync_triggers_seed_reconcile_modal_and_applies_on_confirm() {
    let server = MemoryCatalogServer::new();
    let discovery = Arc::new(MemoryDeviceDiscovery::new());

    // Device A seeds 1 track into the catalog.
    let tmp_a = TempDir::new().unwrap();
    let lib_a = tmp_a.path().join("lib_a");
    fs::create_dir_all(&lib_a).unwrap();
    write_minimal_flac(&lib_a.join("Favorites").join("Anthem.flac"), [0x77; 16]);
    let dev_a_id = Uuid::new_v4();
    server.register_device(dev_a_id, "device-a", "linux");
    let store_a = LocalStore::open(tmp_a.path().join("a.db")).unwrap();
    store_a
        .set_device_registration(dev_a_id, "https://memory.catalog.test", &lib_a)
        .unwrap();
    store_a.set_sync_mode(SyncMode::LocalOnly).unwrap();
    let creds_a: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::new());
    creds_a.save_token(dev_a_id, "tok-a").unwrap();
    let session_a = SyncSession::open_with(
        store_a,
        creds_a,
        SessionAdapters {
            remote: Some(Arc::new(server.connect(dev_a_id))),
            fs_ops: Arc::new(RealFsOps),
            discovery: discovery.clone(),
            ..SessionAdapters::default()
        },
    )
    .unwrap();
    session_a.scan_library().unwrap();
    session_a.sync().await.unwrap();

    // Device B is already initialized (last_pulled_seq == 0) with a pre-placed USB seed file on disk.
    let tmp_b = TempDir::new().unwrap();
    let lib_b = tmp_b.path().join("lib_b");
    let seed_file = lib_b.join("USB_Dump").join("01_wrong_name.flac");
    write_minimal_flac(&seed_file, [0x77; 16]);
    let dev_b_id = Uuid::new_v4();
    server.register_device(dev_b_id, "device-b", "linux");
    let store_b = LocalStore::open(tmp_b.path().join("b.db")).unwrap();
    store_b
        .set_device_registration(dev_b_id, "https://memory.catalog.test", &lib_b)
        .unwrap();
    store_b.set_sync_mode(SyncMode::LocalOnly).unwrap();
    let creds_b: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::new());
    creds_b.save_token(dev_b_id, "tok-b").unwrap();

    let mut backend_b = TuiBackend::from_store(store_b, creds_b);
    backend_b.remote_override = Some(Arc::new(server.connect(dev_b_id)));
    backend_b.discovery_override = Some(discovery);
    let mut app = TuiApp::new(backend_b, Theme::new(false), 120, 40).unwrap();
    assert!(!app.is_onboarding());

    // Pressing 's' in Library invokes sync_interactive -> ConfirmSeedReconcile modal!
    let eff = app.handle_key_event(press(KeyCode::Char('s'))).unwrap();
    assert!(matches!(eff, AppEffect::RunInteractiveSync { .. }));
    assert_eq!(app.sync.active_origin(), Some(SyncOrigin::Background));
    let (tx, mut rx) = mpsc::unbounded_channel();
    spawn_effect(&app.backend, &tx, eff);
    let msg = rx.recv().await.unwrap();
    assert!(app.apply_message(msg).is_none());
    assert!(matches!(
        app.mode,
        InputMode::ModalOverlay(ModalKind::ConfirmSeedReconcile {
            confirm_focused: false,
            ..
        })
    ));
    assert!(app.sync.has_pending_reconcile_plan());

    // Pressing Enter on default [Cancel] aborts without mutating disk or seq.
    assert!(app.handle_key_event(press(KeyCode::Enter)).is_none());
    assert!(seed_file.is_file());
    assert_eq!(app.data.last_pulled_seq, 0);
    assert!(!app.sync.has_pending_reconcile_plan());

    // Re-trigger 's', switch focus to [Apply Reconciliation], and confirm!
    let eff2 = app.handle_key_event(press(KeyCode::Char('s'))).unwrap();
    spawn_effect(&app.backend, &tx, eff2);
    let msg2 = rx.recv().await.unwrap();
    app.apply_message(msg2);
    app.handle_key_event(press(KeyCode::Tab));
    let apply_eff = app.handle_key_event(press(KeyCode::Enter)).unwrap();
    assert!(matches!(
        apply_eff,
        AppEffect::ApplySeedReconcileAndSync { .. }
    ));
    spawn_effect(&app.backend, &tx, apply_eff);
    let done_msg = rx.recv().await.unwrap();
    app.apply_message(done_msg);

    assert!(!app.sync.is_in_flight());
    assert!(app.data.last_pulled_seq > 0);
    assert!(lib_b.join("Favorites").join("Anthem.flac").is_file());
    assert!(!seed_file.exists());
}
