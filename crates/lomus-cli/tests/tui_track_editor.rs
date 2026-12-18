mod common;

use common::{TuiTestDriver, press, render_text, type_str, write_minimal_flac};
use crossterm::event::KeyCode;
use lomus_cli::tui::library::track_editor::{TrackInspectorRow, track_inspector_rows};
use lomus_cli::tui::state::{ActiveView, InputMode, ModalKind, NoticeSeverity, TrackEditField};
use lomus_cli::tui::theme::Theme;
use lomus_cli::tui::{ExternalLauncher, ImageFilePicker, TuiApp, TuiBackend};
use lomus_core::{
    CredentialStore, FsOps, LocalStore, MemoryCredentialStore, MemoryDeviceDiscovery, RealFsOps,
    SessionAdapters, SyncMode, SyncSession,
};
use std::collections::VecDeque;
use std::fs;
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;
use uuid::Uuid;

/// Minimal valid PNG header with arbitrary dimensions (enough for header parsing & MIME sniffing).
fn minimal_png(width: u32, height: u32) -> Vec<u8> {
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    out.extend_from_slice(&13u32.to_be_bytes());
    out.extend_from_slice(b"IHDR");
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&[8, 2, 0, 0, 0]);
    // Minimal CRC + IEND chunk
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(b"IEND");
    out.extend_from_slice(&[0xAE, 0x42, 0x60, 0x82]);
    out
}

#[derive(Default)]
struct MockImagePicker {
    queue: Mutex<VecDeque<Result<Option<PathBuf>, String>>>,
}

impl MockImagePicker {
    fn with_results(results: Vec<Result<Option<PathBuf>, String>>) -> Arc<Self> {
        Arc::new(Self {
            queue: Mutex::new(results.into_iter().collect()),
        })
    }
}

impl ImageFilePicker for MockImagePicker {
    fn pick_image(
        &self,
        _initial: Option<PathBuf>,
    ) -> Pin<Box<dyn Future<Output = Result<Option<PathBuf>, String>> + Send>> {
        let next = self.queue.lock().unwrap().pop_front().unwrap_or(Ok(None));
        Box::pin(async move { next })
    }
}

#[derive(Default)]
struct SpyLauncher {
    played: Mutex<Vec<PathBuf>>,
    revealed: Mutex<Vec<PathBuf>>,
    fail_with: Mutex<Option<String>>,
}

impl ExternalLauncher for SpyLauncher {
    fn open_in_player(&self, path: &Path) -> Result<String, String> {
        if let Some(err) = self.fail_with.lock().unwrap().clone() {
            return Err(err);
        }
        self.played.lock().unwrap().push(path.to_path_buf());
        Ok("Audacious".to_string())
    }

    fn show_in_folder(&self, path: &Path) -> Result<String, String> {
        if let Some(err) = self.fail_with.lock().unwrap().clone() {
            return Err(err);
        }
        self.revealed.lock().unwrap().push(path.to_path_buf());
        Ok("Opened containing folder".to_string())
    }
}

struct LockedRenameFsOps;

impl FsOps for LockedRenameFsOps {
    fn rename_file(&self, _from: &Path, _to: &Path) -> io::Result<()> {
        Err(io::Error::from_raw_os_error(16)) // EBUSY sharing violation
    }

    fn rename_dir(&self, from: &Path, to: &Path) -> io::Result<()> {
        RealFsOps.rename_dir(from, to)
    }

    fn retry_delays(&self) -> Vec<Duration> {
        Vec::new()
    }

    fn is_sharing_violation(&self, err: &io::Error) -> bool {
        err.raw_os_error() == Some(16) || RealFsOps.is_sharing_violation(err)
    }
}

struct EditorHarness {
    tmp: TempDir,
    lib_root: PathBuf,
    store: LocalStore,
    backend: TuiBackend,
}

impl EditorHarness {
    fn seeded(fs_ops: Arc<dyn FsOps>) -> Self {
        let tmp = TempDir::new().unwrap();
        let device_id = Uuid::new_v4();
        let lib_root = tmp.path().join("library");
        fs::create_dir_all(&lib_root).unwrap();

        let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
        store
            .set_device_registration(device_id, "https://memory.catalog.test", &lib_root)
            .unwrap();
        store.set_sync_mode(SyncMode::LocalOnly).unwrap();

        let creds = Arc::new(MemoryCredentialStore::new());
        creds.save_token(device_id, "mem-token").unwrap();

        write_minimal_flac(&lib_root.join("Ambient").join("drift.flac"), [0x01; 16]);
        write_minimal_flac(&lib_root.join("Jazz").join("blue_train.flac"), [0x02; 16]);

        let session = SyncSession::open_with(
            store.clone(),
            creds.clone(),
            SessionAdapters {
                remote: None,
                fs_ops: Arc::new(RealFsOps),
                discovery: Arc::new(MemoryDeviceDiscovery::new()),
                ..SessionAdapters::default()
            },
        )
        .unwrap();
        session.scan_library().unwrap();

        let mut backend = TuiBackend::from_store(store.clone(), creds);
        backend.fs_ops = fs_ops;
        backend.discovery_override = Some(Arc::new(MemoryDeviceDiscovery::new()));

        Self {
            tmp,
            lib_root,
            store,
            backend,
        }
    }
}

fn inspector_row_index(app: &TuiApp, target: TrackInspectorRow) -> usize {
    track_inspector_rows(app.data())
        .iter()
        .position(|r| *r == target)
        .unwrap_or_else(|| panic!("row {target:?} not found in inspector"))
}

fn move_inspector_to(app: &mut TuiApp, target: TrackInspectorRow) {
    app.handle_key_event(press(KeyCode::Home));
    let idx = inspector_row_index(app, target);
    for _ in 0..idx {
        app.handle_key_event(press(KeyCode::Down));
    }
}

#[test]
fn grouped_inspector_edits_catalog_and_embedded_tags_and_shows_date_added() {
    let h = EditorHarness::seeded(Arc::new(RealFsOps));
    let mut app = TuiApp::new(h.backend, Theme::new(false), 140, 48).unwrap();

    // Focus Inspector pane.
    app.handle_key_event(press(KeyCode::Tab));
    let screen = render_text(&app, 140, 48);
    assert!(screen.contains("PLAYLIST MEMBERSHIPS"));
    assert!(screen.contains("CATALOG FIELDS"));
    assert!(screen.contains("EMBEDDED TAGS"));
    assert!(screen.contains("COVER ART & HANDOFFS"));
    assert!(screen.contains("Added"));
    assert!(screen.contains("[No Cover Art]"));
    assert!(screen.contains("[Replace Cover Art]"));
    assert!(screen.contains("[Open in External Player]"));
    assert!(screen.contains("[Show in Folder]"));

    // Toggle Playlist membership row 0 (Ambient) on blue_train.flac (sorted first).
    app.handle_key_event(press(KeyCode::Enter));
    assert!(h.lib_root.join("Ambient").join("blue_train.flac").is_file());

    // Edit Rating: set 4, increment to 5, decrement to 4, commit with Enter.
    move_inspector_to(
        &mut app,
        TrackInspectorRow::CatalogField(TrackEditField::Rating),
    );
    app.handle_key_event(press(KeyCode::Enter));
    assert!(matches!(app.mode(), InputMode::EditTrackField(_)));
    app.handle_key_event(press(KeyCode::Char('4')));
    app.handle_key_event(press(KeyCode::Right));
    app.handle_key_event(press(KeyCode::Left));
    app.handle_key_event(press(KeyCode::Enter));
    assert_eq!(*app.mode(), InputMode::Browse);

    let track_id = app
        .library()
        .focused_track(app.data())
        .unwrap()
        .track
        .track_id;
    let screen_after_rating = render_text(&app, 140, 48);
    assert!(screen_after_rating.contains("★★★★☆ (4/5)"));

    // Edit Notes via Tab advancement from Rating -> Notes.
    move_inspector_to(
        &mut app,
        TrackInspectorRow::CatalogField(TrackEditField::Rating),
    );
    app.handle_key_event(press(KeyCode::Enter));
    app.handle_key_event(press(KeyCode::Tab));
    assert!(matches!(
        app.mode(),
        InputMode::EditTrackField(e) if e.field == TrackEditField::Notes
    ));
    type_str(&mut app, "Late night favorite");
    app.handle_key_event(press(KeyCode::Enter));

    // Edit embedded tags: Title, Artist, Album, Genre, Year.
    for (field, value) in [
        (TrackEditField::Title, "Blue Train"),
        (TrackEditField::Artist, "John Coltrane"),
        (TrackEditField::Album, "Blue Train"),
        (TrackEditField::Genre, "Jazz"),
        (TrackEditField::Year, "1958"),
    ] {
        move_inspector_to(&mut app, TrackInspectorRow::TagField(field));
        app.handle_key_event(press(KeyCode::Enter));
        type_str(&mut app, value);
        app.handle_key_event(press(KeyCode::Enter));
    }

    let snap = h.store.effective_library_snapshot().unwrap();
    let tag_val = |name: &str| {
        snap.track_tags
            .iter()
            .find(|t| t.track_id == track_id && t.field_name == name)
            .and_then(|t| t.field_value.clone())
    };
    assert_eq!(tag_val("rating").as_deref(), Some("4"));
    assert_eq!(tag_val("notes").as_deref(), Some("Late night favorite"));
    assert_eq!(tag_val("title").as_deref(), Some("Blue Train"));
    assert_eq!(tag_val("artist").as_deref(), Some("John Coltrane"));
    assert_eq!(tag_val("album").as_deref(), Some("Blue Train"));
    assert_eq!(tag_val("genre").as_deref(), Some("Jazz"));
    assert_eq!(tag_val("year").as_deref(), Some("1958"));

    // Clear Rating with '0'.
    move_inspector_to(
        &mut app,
        TrackInspectorRow::CatalogField(TrackEditField::Rating),
    );
    app.handle_key_event(press(KeyCode::Enter));
    app.handle_key_event(press(KeyCode::Char('0')));
    app.handle_key_event(press(KeyCode::Enter));
    let snap2 = h.store.effective_library_snapshot().unwrap();
    let cleared = snap2
        .track_tags
        .iter()
        .find(|t| t.track_id == track_id && t.field_name == "rating")
        .and_then(|t| t.field_value.clone());
    assert_eq!(cleared, None);
}

#[test]
fn modal_input_isolation_inside_track_edit_fields() {
    let h = EditorHarness::seeded(Arc::new(RealFsOps));
    let launcher = Arc::new(SpyLauncher::default());
    let backend = h.backend.with_external_launcher(launcher.clone());
    let mut app = TuiApp::new(backend, Theme::new(false), 140, 48).unwrap();

    app.handle_key_event(press(KeyCode::Tab));
    move_inspector_to(&mut app, TrackInspectorRow::TagField(TrackEditField::Title));
    app.handle_key_event(press(KeyCode::Enter));
    let tricky = "q/s jko f 1234";
    type_str(&mut app, tricky);

    assert!(!app.should_quit());
    assert_eq!(app.active_view(), ActiveView::Library);
    assert!(matches!(app.mode(), InputMode::EditTrackField(_)));
    assert!(launcher.played.lock().unwrap().is_empty());
    assert!(launcher.revealed.lock().unwrap().is_empty());

    app.handle_key_event(press(KeyCode::Enter));
    let track = app.library().focused_track(app.data()).unwrap();
    assert_eq!(track.tag("title"), Some(tricky));

    // Esc discards unsaved edits.
    move_inspector_to(
        &mut app,
        TrackInspectorRow::CatalogField(TrackEditField::Notes),
    );
    app.handle_key_event(press(KeyCode::Enter));
    type_str(&mut app, "discard me");
    app.handle_key_event(press(KeyCode::Esc));
    assert_eq!(*app.mode(), InputMode::Browse);
    assert_eq!(
        app.library()
            .focused_track(app.data())
            .unwrap()
            .tag("notes"),
        None
    );
}

#[test]
fn canonical_filename_sanitization_preview_and_collision_disambiguation() {
    let h = EditorHarness::seeded(Arc::new(RealFsOps));
    let mut app = TuiApp::new(h.backend, Theme::new(false), 140, 48).unwrap();

    app.handle_key_event(press(KeyCode::Tab));
    move_inspector_to(
        &mut app,
        TrackInspectorRow::TagField(TrackEditField::CanonicalFilename),
    );
    app.handle_key_event(press(KeyCode::Enter));

    // Clear existing filename and type cross-OS illegal characters.
    for _ in 0..30 {
        app.handle_key_event(press(KeyCode::Backspace));
    }
    type_str(&mut app, "My:Bad*Name?.flac");
    let preview_screen = render_text(&app, 140, 48);
    assert!(preview_screen.contains("sanitized"));

    app.handle_key_event(press(KeyCode::Enter));
    let renamed = app
        .library()
        .focused_track(app.data())
        .unwrap()
        .track
        .canonical_filename
        .clone();
    assert!(!renamed.contains(':'));
    assert!(!renamed.contains('*'));
    assert!(!renamed.contains('?'));
    assert!(renamed.ends_with(".flac"));
    assert!(app.notice().unwrap().text.contains("sanitized"));

    // Now collide case-insensitively with drift.flac.
    move_inspector_to(
        &mut app,
        TrackInspectorRow::TagField(TrackEditField::CanonicalFilename),
    );
    app.handle_key_event(press(KeyCode::Enter));
    for _ in 0..40 {
        app.handle_key_event(press(KeyCode::Backspace));
    }
    type_str(&mut app, "DRIFT.FLAC");
    app.handle_key_event(press(KeyCode::Enter));

    let deduped = app
        .library()
        .focused_track(app.data())
        .unwrap()
        .track
        .canonical_filename
        .clone();
    assert!(
        deduped.contains("(2)"),
        "expected collision suffix, got {deduped}"
    );
    assert!(app.notice().unwrap().text.contains("disambiguated"));
}

#[tokio::test]
async fn cover_art_metadata_display_and_rfd_replacement_and_error_recovery() {
    let h = EditorHarness::seeded(Arc::new(RealFsOps));
    let good_png = h.tmp.path().join("cover.png");
    fs::write(&good_png, minimal_png(640, 480)).unwrap();
    let bad_file = h.tmp.path().join("bad.txt");
    fs::write(&bad_file, b"not an image").unwrap();

    let picker =
        MockImagePicker::with_results(vec![Ok(Some(good_png)), Ok(None), Ok(Some(bad_file))]);
    let backend = h.backend.with_image_picker(picker);
    let app = TuiApp::new(backend, Theme::new(false), 140, 48).unwrap();
    let mut driver = TuiTestDriver::new(app);

    driver.press_key(press(KeyCode::Tab));
    move_inspector_to(&mut driver.app, TrackInspectorRow::ReplaceCoverArt);
    driver.press_and_drain(press(KeyCode::Enter)).await;

    let screen = driver.render_text(140, 48);
    assert!(
        screen.contains("640x480 · image/png"),
        "expected Cover Art spec in inspector:\n{screen}"
    );
    assert!(!driver.app.library().is_cover_art_busy());
    let snap = h.store.effective_library_snapshot().unwrap();
    assert_eq!(snap.cover_art_blobs.len(), 1);
    assert_eq!(snap.cover_art_blobs[0].mime_type, "image/png");

    // Cancel picker -> recoverable info notice, Cover Art stays intact.
    move_inspector_to(&mut driver.app, TrackInspectorRow::ReplaceCoverArt);
    driver.press_and_drain(press(KeyCode::Enter)).await;
    assert_eq!(driver.app.notice().unwrap().severity, NoticeSeverity::Info);
    assert!(driver.render_text(140, 48).contains("640x480 · image/png"));

    // Invalid image -> recoverable error notice, Cover Art stays intact.
    move_inspector_to(&mut driver.app, TrackInspectorRow::ReplaceCoverArt);
    driver.press_and_drain(press(KeyCode::Enter)).await;
    assert_eq!(driver.app.notice().unwrap().severity, NoticeSeverity::Error);
    assert!(driver.render_text(140, 48).contains("640x480 · image/png"));
}

#[tokio::test]
async fn external_player_and_show_in_folder_handoffs() {
    let h = EditorHarness::seeded(Arc::new(RealFsOps));
    let launcher = Arc::new(SpyLauncher::default());
    let backend = h.backend.with_external_launcher(launcher.clone());
    let app = TuiApp::new(backend, Theme::new(false), 140, 48).unwrap();
    let mut driver = TuiTestDriver::new(app);

    // Quick shortcuts `o` and `f` in Tracks pane.
    driver.press_and_drain(press(KeyCode::Char('o'))).await;
    driver.press_and_drain(press(KeyCode::Char('f'))).await;
    assert_eq!(launcher.played.lock().unwrap().len(), 1);
    assert_eq!(launcher.revealed.lock().unwrap().len(), 1);
    assert!(launcher.played.lock().unwrap()[0].ends_with("Jazz/blue_train.flac"));

    // Inspector action rows + Medium DetailDrawer handoff.
    driver.app.handle_resize(100, 32);
    driver.press_key(press(KeyCode::Char('i')));
    assert_eq!(
        *driver.app.mode(),
        InputMode::ModalOverlay(ModalKind::DetailDrawer)
    );
    driver.press_and_drain(press(KeyCode::Char('o'))).await;
    driver.press_and_drain(press(KeyCode::Char('f'))).await;
    assert_eq!(launcher.played.lock().unwrap().len(), 2);
    assert_eq!(launcher.revealed.lock().unwrap().len(), 2);

    // Recoverable error when launcher fails.
    *launcher.fail_with.lock().unwrap() = Some("Audacious crashed".to_string());
    driver.press_and_drain(press(KeyCode::Char('o'))).await;
    assert_eq!(driver.app.notice().unwrap().severity, NoticeSeverity::Error);
    assert!(
        driver
            .app
            .notice()
            .unwrap()
            .text
            .contains("Audacious crashed")
    );
}

#[test]
fn locked_file_defers_to_pending_fs_ops_with_warning_notice() {
    let h = EditorHarness::seeded(Arc::new(LockedRenameFsOps));
    let mut app = TuiApp::new(h.backend, Theme::new(false), 140, 48).unwrap();

    app.handle_key_event(press(KeyCode::Tab));
    move_inspector_to(
        &mut app,
        TrackInspectorRow::TagField(TrackEditField::CanonicalFilename),
    );
    app.handle_key_event(press(KeyCode::Enter));
    for _ in 0..30 {
        app.handle_key_event(press(KeyCode::Backspace));
    }
    type_str(&mut app, "locked_track.flac");
    app.handle_key_event(press(KeyCode::Enter));

    assert_eq!(app.notice().unwrap().severity, NoticeSeverity::Warning);
    assert!(app.data().pending_fs_ops_count >= 1);
    let pending = h.store.list_pending_fs_ops().unwrap();
    assert!(!pending.is_empty());

    let screen = render_text(&app, 140, 48);
    assert!(screen.contains("Pending FS"));
}
