use clap::Parser;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use lomus_cli::tui::app::{AppEffect, AppMessage, spawn_effect, spawn_effect_with_progress};
use lomus_cli::tui::onboarding::{
    OnboardingStage, ReadySyncStatus, parse_dotenv_onboarding_values,
};
use lomus_cli::tui::state::{InputMode, ModalKind};
use lomus_cli::tui::theme::Theme;
use lomus_cli::tui::{ClipboardPort, DirectoryPicker, SyncOrigin, TuiApp, TuiBackend};
use lomus_cli::{Cli, Command, DesktopCredentialStore};
use lomus_core::{
    BatchTrackUpdate, CredentialStore, InitOptions, LocalStore, MemoryCatalogServer,
    MemoryDeviceDiscovery, RealFsOps, SessionAdapters, SyncPhase, SyncProgressEvent, SyncSession,
};
use lomus_server::{ServerConfig, router};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::style::Color;
use sqlx::PgPool;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::sync::mpsc;

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new_with_kind(code, KeyModifiers::NONE, KeyEventKind::Press)
}

fn ctrl(c: char) -> KeyEvent {
    KeyEvent::new_with_kind(KeyCode::Char(c), KeyModifiers::CONTROL, KeyEventKind::Press)
}

fn type_str(app: &mut TuiApp, s: &str) {
    for ch in s.chars() {
        app.handle_key_event(press(KeyCode::Char(ch)));
    }
}

async fn run_effects(backend: &TuiBackend, app: &mut TuiApp, initial: Option<AppEffect>) {
    let (tx, mut rx) = mpsc::unbounded_channel::<AppMessage>();
    let mut pending = 0usize;
    if let Some(effect) = initial {
        pending += 1;
        spawn_effect(backend, &tx, effect);
    }
    while pending > 0 {
        let msg = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
            .await
            .expect("timed out waiting for TuiApp AppEffect completion")
            .expect("AppMessage channel closed unexpectedly");
        pending -= 1;
        if let Some(follow_up) = app.apply_message(msg) {
            pending += 1;
            spawn_effect(backend, &tx, follow_up);
        }
    }
}

struct MockDirectoryPicker {
    chosen: Option<PathBuf>,
}

impl DirectoryPicker for MockDirectoryPicker {
    fn pick_directory(
        &self,
        _initial: Option<PathBuf>,
    ) -> Pin<Box<dyn Future<Output = Result<Option<PathBuf>, String>> + Send>> {
        let chosen = self.chosen.clone();
        Box::pin(async move { Ok(chosen) })
    }
}

fn render_frame(app: &TuiApp, width: u16, height: u16) -> (String, ratatui::buffer::Buffer) {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|frame| app.render(frame)).unwrap();
    let buf = terminal.backend().buffer().clone();
    let mut lines = Vec::with_capacity(height as usize);
    for y in 0..height {
        let mut row = String::with_capacity(width as usize);
        for x in 0..width {
            if let Some(cell) = buf.cell((x, y)) {
                row.push_str(cell.symbol());
            }
        }
        lines.push(row);
    }
    (lines.join("\n"), buf)
}

fn uninitialized_backend() -> (TempDir, TuiBackend) {
    let tmp = TempDir::new().unwrap();
    let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
    let creds: Arc<dyn CredentialStore> = Arc::new(DesktopCredentialStore::file_only(
        tmp.path().join("credentials.json"),
    ));
    (tmp, TuiBackend::from_store(store, creds))
}

fn initialized_backend() -> (TempDir, TuiBackend) {
    let tmp = TempDir::new().unwrap();
    let lib_root = tmp.path().join("library");
    std::fs::create_dir_all(&lib_root).unwrap();
    let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
    let device_id = uuid::Uuid::new_v4();
    store
        .set_device_registration(device_id, "http://127.0.0.1:8080", &lib_root)
        .unwrap();
    let creds: Arc<dyn CredentialStore> = Arc::new(DesktopCredentialStore::file_only(
        tmp.path().join("credentials.json"),
    ));
    creds.save_token(device_id, "tok-test").unwrap();
    (tmp, TuiBackend::from_store(store, creds))
}

#[test]
fn cli_entry_routes_bare_and_tui_welcome_flags() {
    let bare = Cli::try_parse_from(["lomus"]).unwrap();
    assert!(bare.is_tui_command());
    assert!(!bare.is_welcome_replay());

    let tui = Cli::try_parse_from(["lomus", "tui"]).unwrap();
    assert!(tui.is_tui_command());
    assert!(!tui.is_welcome_replay());

    let replay = Cli::try_parse_from(["lomus", "tui", "--welcome"]).unwrap();
    assert!(replay.is_tui_command());
    assert!(replay.is_welcome_replay());

    let sub = Cli::try_parse_from(["lomus", "sync"]).unwrap();
    assert!(!sub.is_tui_command());
    assert!(matches!(sub.command, Some(Command::Sync { .. })));
}

#[test]
fn returning_user_gate_routes_uninitialized_to_welcome_and_initialized_to_library() {
    let (_tmp1, uninit_backend) = uninitialized_backend();
    let app_uninit = TuiApp::new(uninit_backend, Theme::new(false), 120, 40).unwrap();
    assert!(app_uninit.is_onboarding());
    let (text_uninit, _) = render_frame(&app_uninit, 120, 40);
    assert!(text_uninit.contains("Your music, bit-exact across every device."));
    assert!(text_uninit.contains("1. Initialize first Device"));
    assert!(text_uninit.contains("2. Pair with an existing Device"));
    assert!(!text_uninit.contains("replay"));
    assert!(!text_uninit.contains("[NORMAL]"));
    // Option 1 description and Option 2 title must be separated by a blank spacer row.
    let uninit_lines: Vec<&str> = text_uninit.lines().collect();
    let desc1_row = uninit_lines
        .iter()
        .position(|l| l.contains("Set up a new Catalog"))
        .expect("Option 1 description row");
    let opt2_row = uninit_lines
        .iter()
        .position(|l| l.contains("2. Pair with an existing Device"))
        .expect("Option 2 row");
    assert!(opt2_row >= desc1_row + 2);

    let (_tmp2, init_backend) = initialized_backend();
    let app_init = TuiApp::new(init_backend.clone(), Theme::new(false), 120, 40).unwrap();
    assert!(!app_init.is_onboarding());
    let (text_init, _) = render_frame(&app_init, 120, 40);
    assert!(text_init.contains("[1] Library"));

    let app_replay =
        TuiApp::new_with_options(init_backend, Theme::new(false), 120, 40, true, false).unwrap();
    assert!(app_replay.is_onboarding());
}

#[test]
fn stage1_wordmark_breakpoints_animation_skip_no_color_and_size_guards() {
    let (_tmp, backend) = uninitialized_backend();
    let mut app =
        TuiApp::new_with_options(backend.clone(), Theme::new(false), 128, 40, false, false)
            .unwrap();

    // Initially mid-animation at t=0: not yet settled, pressing Enter skips/settles without submitting.
    assert!(!app.onboarding_animation_settled());
    app.handle_key_event(press(KeyCode::Enter));
    assert!(app.onboarding_animation_settled());
    let (settled_text, _) = render_frame(&app, 128, 40);
    assert!(settled_text.contains("Your music, bit-exact across every device."));
    assert!(!settled_text.contains("Server URL"));
    assert!(!settled_text.contains("replay"));
    assert!(!settled_text.contains("[NORMAL]"));

    // Pressing 'r' on settled Welcome does not replay animation (production removal).
    app.handle_key_event(press(KeyCode::Char('r')));
    assert!(app.onboarding_animation_settled());

    // Wide (>=120): Braille characters present.
    let (wide_text, _) = render_frame(&app, 128, 40);
    assert!(
        wide_text
            .chars()
            .any(|c| ('\u{2800}'..='\u{28FF}').contains(&c))
    );
    assert!(wide_text.contains("Your music, bit-exact across every device."));

    // Medium (80..119): Braille characters present.
    app.handle_resize(90, 30);
    let (med_text, _) = render_frame(&app, 90, 30);
    assert!(
        med_text
            .chars()
            .any(|c| ('\u{2800}'..='\u{28FF}').contains(&c))
    );

    // Narrow (<80): Half-block fallback (▀▄█), no Braille wordmark.
    app.handle_resize(60, 24);
    let (narrow_text, _) = render_frame(&app, 60, 24);
    assert!(narrow_text.chars().any(|c| matches!(c, '▀' | '▄' | '█')));
    assert!(
        !narrow_text
            .chars()
            .any(|c| ('\u{2800}'..='\u{28FF}').contains(&c))
    );

    // Returning from Stage 2 Form back to Welcome restarts the intro animation.
    app.handle_resize(128, 40);
    app.handle_key_event(press(KeyCode::Enter)); // into Stage 2 [EDIT]
    app.handle_key_event(press(KeyCode::Esc)); // Stage 2 [NORMAL]
    app.handle_key_event(press(KeyCode::Esc)); // back to Stage 1 Welcome
    assert!(!app.onboarding_animation_settled());
    app.handle_key_event(press(KeyCode::Enter));
    assert!(app.onboarding_animation_settled());

    // 0x0 never panics.
    let (zero_text, _) = render_frame(&app, 0, 0);
    assert!(zero_text.is_empty());

    // <40x12 renders guard and q quits cleanly.
    app.handle_resize(38, 11);
    let (tiny_text, _) = render_frame(&app, 38, 11);
    assert!(tiny_text.contains("Terminal too small"));
    app.handle_key_event(press(KeyCode::Char('q')));
    assert!(app.should_quit);

    // NO_COLOR and reduced_motion both start settled and NO_COLOR emits Color::Reset only.
    let app_nocolor =
        TuiApp::new_with_options(backend.clone(), Theme::new(true), 120, 40, false, false).unwrap();
    assert!(app_nocolor.onboarding_animation_settled());
    let (_nc_text, nc_buf) = render_frame(&app_nocolor, 120, 40);
    for cell in nc_buf.content() {
        assert_eq!(cell.fg, Color::Reset);
        assert_eq!(cell.bg, Color::Reset);
    }

    let app_reduced =
        TuiApp::new_with_options(backend, Theme::new(false), 120, 40, false, true).unwrap();
    assert!(app_reduced.onboarding_animation_settled());
}

#[tokio::test]
async fn stage2_form_navigation_edit_isolation_uri_parse_picker_probe_and_validation() {
    let (tmp, base_backend) = uninitialized_backend();
    let picked_dir = tmp.path().join("picked-music");
    let playlist_dir = picked_dir.join("Roadtrip");
    std::fs::create_dir_all(&playlist_dir).unwrap();
    std::fs::write(playlist_dir.join("01-track.flac"), b"flac").unwrap();
    std::fs::write(
        playlist_dir.join("Roadtrip.m3u8"),
        b"#EXTM3U\n01-track.flac\n",
    )
    .unwrap();

    let backend = base_backend.with_directory_picker(Arc::new(MockDirectoryPicker {
        chosen: Some(picked_dir.clone()),
    }));

    let mut app =
        TuiApp::new_with_options(backend.clone(), Theme::new(false), 120, 40, false, true).unwrap();

    // Default choice 0 on Welcome opens Initialize first Device!
    let default_eff = app.handle_key_event(press(KeyCode::Enter));
    assert!(matches!(
        default_eff,
        Some(AppEffect::ProbeLibraryRoot { .. })
    ));
    run_effects(&backend, &mut app, default_eff).await;
    let (t_default_init, _) = render_frame(&app, 120, 40);
    assert!(t_default_init.contains("Initialize first Device"));
    assert!(t_default_init.contains("Bootstrap Secret   From server LOMUS_BOOTSTRAP_SECRET"));
    assert!(t_default_init.contains("ℹ Address of your self-hosted lomus-server"));
    assert!(t_default_init.contains("▏e.g. http://127.0.0.1:8080"));

    // Verify dotenv parsing helper handles quoted/unquoted, export, and comments.
    let (dotenv_url, dotenv_secret) = parse_dotenv_onboarding_values(
        "# comment\nexport LOMUS_SERVER_URL=\"http://127.0.0.1:8080\"\nLOMUS_BOOTSTRAP_SECRET='dev-secret' # trailing\n",
    );
    assert_eq!(dotenv_url.as_deref(), Some("http://127.0.0.1:8080"));
    assert_eq!(dotenv_secret.as_deref(), Some("dev-secret"));

    // Esc out of [EDIT] -> [NORMAL], then Esc back to Stage 1 Welcome.
    app.handle_key_event(press(KeyCode::Esc));
    app.handle_key_event(press(KeyCode::Esc));

    // Verify env prefill helper populates blank fields and respects already-entered values.
    if let Some(onboarding) = app.onboarding.as_mut() {
        onboarding.apply_env_prefill(Some("http://127.0.0.1:8080"), Some("env-secret"));
        assert_eq!(onboarding.server_url, "http://127.0.0.1:8080");
        assert_eq!(onboarding.bootstrap_secret, "env-secret");
        onboarding.server_url.clear();
        onboarding.bootstrap_secret.clear();
    }

    // Choose "2. Pair with an existing Device" -> opens Stage 2 in Pair mode.
    app.handle_key_event(press(KeyCode::Char('2')));
    let eff = app.handle_key_event(press(KeyCode::Enter));
    assert!(matches!(eff, Some(AppEffect::ProbeLibraryRoot { .. })));
    run_effects(&backend, &mut app, eff).await;

    let (t0, _) = render_frame(&app, 120, 40);
    assert!(t0.contains("Pair with an existing Device"));
    assert!(t0.contains("Server URL"));
    assert!(t0.contains("Pairing Code"));
    assert!(t0.contains("Device Name"));
    assert!(t0.contains("Platform"));
    assert!(t0.contains("Library Root"));
    assert!(t0.contains("[EDIT]"));

    // Modal EditField isolation: printable keys q, j, k, /, s, 1-4, ? must insert literally.
    type_str(&mut app, "https://qjk/s1234?");
    assert!(!app.should_quit);
    assert!(app.is_onboarding());
    let (t_iso, _) = render_frame(&app, 120, 40);
    assert!(t_iso.contains("https://qjk/s1234?"));
    assert!(!t_iso.contains("Keyboard Shortcuts"));

    // First Esc discards uncommitted edit and drops from [EDIT] to [NORMAL].
    app.handle_key_event(press(KeyCode::Esc));
    let (t_esc, _) = render_frame(&app, 120, 40);
    assert!(t_esc.contains("[NORMAL]"));
    assert!(!t_esc.contains("https://qjk/s1234?"));

    // Re-enter edit on ServerUrl, enter URL, Tab to SecretOrCode, check mask + Ctrl+R reveal.
    app.handle_key_event(press(KeyCode::Enter));
    type_str(&mut app, "http://placeholder:8080");
    app.handle_key_event(press(KeyCode::Tab));

    // Now editing Pairing Code (masked by default).
    type_str(&mut app, "SECRET1");
    let (t_masked, _) = render_frame(&app, 120, 40);
    assert!(t_masked.contains("[show]"));
    assert!(!t_masked.contains("SECRET1"));

    // Ctrl+R reveals secret while still in [EDIT].
    app.handle_key_event(ctrl('r'));
    let (t_shown, _) = render_frame(&app, 120, 40);
    assert!(t_shown.contains("[hide]"));
    assert!(t_shown.contains("SECRET1"));

    // Replace with lomus://pair URI and Tab away -> parses Server URL + Pairing Code automatically!
    for _ in 0..7 {
        app.handle_key_event(press(KeyCode::Backspace));
    }
    type_str(
        &mut app,
        "lomus://pair?server=https%3A%2F%2Fpair.example.com&code=PAIR-7788",
    );
    app.handle_key_event(press(KeyCode::Tab)); // now editing Device Name

    let (t_parsed, _) = render_frame(&app, 120, 40);
    assert!(t_parsed.contains("https://pair.example.com"));
    assert!(t_parsed.contains("PAIR-7788"));

    // Tab to Platform (non-text field -> drops to [NORMAL]), toggle with Right/Left.
    app.handle_key_event(press(KeyCode::Tab));
    let (t_plat1, _) = render_frame(&app, 120, 40);
    assert!(t_plat1.contains("[NORMAL]"));
    app.handle_key_event(press(KeyCode::Right));
    let (t_plat2, _) = render_frame(&app, 120, 40);
    assert_ne!(t_plat1, t_plat2);

    // Move to LibraryRoot (j) and trigger mock DirectoryPicker with 'b' -> probes picked dir!
    app.handle_key_event(press(KeyCode::Char('j')));
    let browse_eff = app.handle_key_event(press(KeyCode::Char('b')));
    assert!(matches!(
        browse_eff,
        Some(AppEffect::BrowseLibraryRoot { .. })
    ));
    run_effects(&backend, &mut app, browse_eff).await;

    let (t_probed, _) = render_frame(&app, 120, 40);
    assert!(t_probed.contains("picked-music"));
    assert!(t_probed.contains("1 audio file detected"));

    // Validation error when Server URL is cleared preserves Pairing Code & Device Name!
    // Navigate back to ServerUrl via BackTab/k, clear it, navigate to Submit, press Enter.
    for _ in 0..4 {
        app.handle_key_event(press(KeyCode::Char('k')));
    }
    app.handle_key_event(press(KeyCode::Enter));
    for _ in 0..30 {
        app.handle_key_event(press(KeyCode::Backspace));
    }
    app.handle_key_event(press(KeyCode::Enter)); // commits empty ServerUrl -> [NORMAL]
    for _ in 0..5 {
        app.handle_key_event(press(KeyCode::Char('j')));
    }
    app.handle_key_event(press(KeyCode::Enter)); // activates Submit

    let (t_err, _) = render_frame(&app, 120, 40);
    assert!(t_err.contains("✗ Server URL must start with http:// or https://"));
    assert!(t_err.contains("PAIR-7788"));

    // Esc in [NORMAL] Stage 2 returns to Stage 1 Welcome; pressing 1 + Enter opens Init.
    app.handle_key_event(press(KeyCode::Esc));
    let (t_back, _) = render_frame(&app, 120, 40);
    assert!(t_back.contains("Your music, bit-exact across every device."));

    app.handle_key_event(press(KeyCode::Char('1')));
    let init_eff = app.handle_key_event(press(KeyCode::Enter));
    run_effects(&backend, &mut app, init_eff).await;
    let (t_init_form, _) = render_frame(&app, 120, 40);
    assert!(t_init_form.contains("Bootstrap Secret"));
    assert!(t_init_form.contains("Connect & Initialize Device"));
}

#[derive(Default)]
struct SpyClipboard {
    recorded: Mutex<Vec<String>>,
}

impl ClipboardPort for SpyClipboard {
    fn write_text(&self, text: &str) -> Result<(), String> {
        self.recorded.lock().unwrap().push(text.to_string());
        Ok(())
    }
}

fn write_minimal_flac(path: &Path, md5: [u8; 16]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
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
    std::fs::write(path, buf).unwrap();
}

async fn spawn_test_server(pool: PgPool, secret: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app_router = router(
        pool,
        ServerConfig {
            bootstrap_secret: secret.to_string(),
            r2: None,
        },
    );
    tokio::spawn(async move {
        axum::serve(listener, app_router).await.unwrap();
    });
    format!("http://{addr}")
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn stage2_init_stage3_qr_gate_clipboard_and_stage4_clean_sync(pool: PgPool) {
    let server_url = spawn_test_server(pool, "boot-secret-81").await;
    let (tmp, base_backend) = uninitialized_backend();
    let lib_root = tmp.path().join("init-music");
    std::fs::create_dir_all(&lib_root).unwrap();

    let spy_clip = Arc::new(SpyClipboard::default());
    let backend = base_backend
        .with_credential_storage_label(false)
        .with_directory_picker(Arc::new(MockDirectoryPicker {
            chosen: Some(lib_root.clone()),
        }))
        .with_clipboard(spy_clip.clone());

    let mut app =
        TuiApp::new_with_options(backend.clone(), Theme::new(false), 120, 40, false, true).unwrap();

    // Default choice 0 ("1. Initialize first Device") -> opens Stage 2 in Init mode directly.
    let enter_form = app.handle_key_event(press(KeyCode::Enter));
    run_effects(&backend, &mut app, enter_form).await;

    // Fill ServerUrl + wrong secret + LibraryRoot via Ctrl+O picker.
    type_str(&mut app, &server_url);
    app.handle_key_event(press(KeyCode::Tab));
    type_str(&mut app, "wrong-secret");
    let browse_eff = app.handle_key_event(ctrl('o'));
    run_effects(&backend, &mut app, browse_eff).await;

    // Move from LibraryRoot to Submit ('j') and submit invalid secret -> preserves typed URL!
    app.handle_key_event(press(KeyCode::Char('j')));
    let bad_submit = app.handle_key_event(press(KeyCode::Enter));
    assert!(matches!(bad_submit, Some(AppEffect::OnboardingInit { .. })));
    run_effects(&backend, &mut app, bad_submit).await;

    let (t_bad, _) = render_frame(&app, 120, 40);
    assert!(t_bad.contains("✗ "));
    assert!(t_bad.contains(&server_url));
    assert!(t_bad.contains("init-music"));

    // Navigate up to Bootstrap Secret (4x k), replace with correct secret, resubmit.
    for _ in 0..4 {
        app.handle_key_event(press(KeyCode::Char('k')));
    }
    app.handle_key_event(press(KeyCode::Enter));
    for _ in 0..16 {
        app.handle_key_event(press(KeyCode::Backspace));
    }
    type_str(&mut app, "boot-secret-81");
    app.handle_key_event(press(KeyCode::Enter)); // [NORMAL]
    for _ in 0..4 {
        app.handle_key_event(press(KeyCode::Char('j')));
    }
    let good_submit = app.handle_key_event(press(KeyCode::Enter));
    assert!(matches!(
        good_submit,
        Some(AppEffect::OnboardingInit { .. })
    ));
    run_effects(&backend, &mut app, good_submit).await;

    // Lands in Stage 3 Post-Init Gate confirming credential backend.
    let (t_gate, _) = render_frame(&app, 120, 40);
    assert!(t_gate.contains("First Device initialized · TLS identity saved to local 0600 file"));
    assert!(t_gate.contains("Pair another Device now"));
    assert!(t_gate.contains("Continue to Library & Sync"));

    // Activate "Pair another Device now" -> real mint_pairing_code against lomus-server.
    let mint_eff = app.handle_key_event(press(KeyCode::Enter));
    assert!(matches!(mint_eff, Some(AppEffect::MintPairingCode { .. })));
    run_effects(&backend, &mut app, mint_eff).await;

    let (t_qr, _) = render_frame(&app, 120, 40);
    assert!(t_qr.chars().any(|c| matches!(c, '▀' | '▄' | '█')));
    assert!(t_qr.contains("Pairing Code"));
    assert!(t_qr.contains("lomus://pair?"));
    assert!(t_qr.contains("remaining"));
    assert!(t_qr.contains("[c] Copy URI"));

    // Narrow breakpoint renders compact copyable URI fallback without panicking.
    app.handle_resize(60, 24);
    let (t_qr_narrow, _) = render_frame(&app, 60, 24);
    assert!(t_qr_narrow.contains("lomus://pair?"));
    app.handle_resize(120, 40);

    // Press 'c' -> copies URI via ClipboardPort spy and marks UI Copied.
    app.handle_key_event(press(KeyCode::Char('c')));
    {
        let clips = spy_clip.recorded.lock().unwrap();
        assert_eq!(clips.len(), 1);
        assert!(clips[0].starts_with("lomus://pair?"));
    }
    let (t_copied, _) = render_frame(&app, 120, 40);
    assert!(t_copied.contains("Copied URI"));

    // Advance to "Continue to Library & Sync" -> transitions to Stage 4 Device Ready.
    app.handle_key_event(press(KeyCode::Char('j')));
    app.handle_key_event(press(KeyCode::Enter));
    let (t_ready, _) = render_frame(&app, 120, 40);
    assert!(t_ready.contains("Device ready"));
    assert!(t_ready.contains("Run First Sync / Seed Reconciliation"));
    assert!(!t_ready.contains("replay"));
    assert!(!t_ready.contains("[NORMAL]"));

    // Press Enter on clean empty Library -> runs interactive sync without Confirm modal.
    let sync_eff = app.handle_key_event(press(KeyCode::Enter));
    assert!(matches!(
        sync_eff,
        Some(AppEffect::RunInteractiveSync { .. })
    ));
    run_effects(&backend, &mut app, sync_eff).await;

    // Press 'l' -> opens View 1 (Library).
    app.handle_key_event(press(KeyCode::Char('l')));
    assert!(!app.is_onboarding());
    let (t_lib, _) = render_frame(&app, 120, 40);
    assert!(t_lib.contains("[1] Library"));
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn stage2_pair_and_stage4_seed_reconcile_cancel_default_and_apply(pool: PgPool) {
    let server_url = spawn_test_server(pool, "boot-secret-81").await;

    // Seed Device 1 with 1 active track (dawn.flac) + 1 tombstoned track (obsolete.flac).
    let tmp1 = TempDir::new().unwrap();
    let lib1 = tmp1.path().join("lib1");
    std::fs::create_dir_all(&lib1).unwrap();
    let dawn_md5 = [0x11; 16];
    let obsolete_md5 = [0x22; 16];
    write_minimal_flac(&lib1.join("Ambient").join("dawn.flac"), dawn_md5);
    write_minimal_flac(&lib1.join("Ambient").join("obsolete.flac"), obsolete_md5);

    let store1 = LocalStore::open(tmp1.path().join("lomus1.db")).unwrap();
    let creds1: Arc<dyn CredentialStore> = Arc::new(DesktopCredentialStore::file_only(
        tmp1.path().join("creds1.json"),
    ));
    let (session1, _resp) = SyncSession::init(
        store1.clone(),
        creds1,
        InitOptions {
            server_url: &server_url,
            name: "seed-host",
            platform: "linux",
            bootstrap_secret: "boot-secret-81",
            library_root: &lib1,
        },
    )
    .await
    .unwrap();
    session1.scan_library().unwrap();
    session1.sync().await.unwrap();

    let obsolete_id = store1
        .list_tracks()
        .unwrap()
        .into_iter()
        .find(|t| t.canonical_filename == "obsolete.flac")
        .expect("obsolete track in Device 1 store")
        .track_id;
    session1
        .batch_update_tracks(
            &[obsolete_id],
            &BatchTrackUpdate {
                tombstone: true,
                ..BatchTrackUpdate::default()
            },
        )
        .unwrap();
    session1.sync().await.unwrap();

    let minted = session1.mint_pairing_code(None).await.unwrap();

    // Device 2 pre-places identical files on disk before onboarding.
    let (tmp2, base_backend2) = uninitialized_backend();
    let lib2 = tmp2.path().join("lib2");
    let dawn2 = lib2.join("Ambient").join("dawn.flac");
    let obsolete2 = lib2.join("Ambient").join("obsolete.flac");
    write_minimal_flac(&dawn2, dawn_md5);
    write_minimal_flac(&obsolete2, obsolete_md5);

    let backend2 = base_backend2.with_directory_picker(Arc::new(MockDirectoryPicker {
        chosen: Some(lib2.clone()),
    }));
    let mut app =
        TuiApp::new_with_options(backend2.clone(), Theme::new(false), 120, 40, false, true)
            .unwrap();

    // Choose "2. Pair with an existing Device" -> fill ServerUrl + Pairing Code + LibraryRoot via Ctrl+O.
    app.handle_key_event(press(KeyCode::Char('2')));
    let enter_form = app.handle_key_event(press(KeyCode::Enter));
    run_effects(&backend2, &mut app, enter_form).await;
    type_str(&mut app, &server_url);
    app.handle_key_event(press(KeyCode::Tab));
    type_str(&mut app, &minted.code);
    let browse_eff = app.handle_key_event(ctrl('o'));
    run_effects(&backend2, &mut app, browse_eff).await;

    // Submit -> real pair_device skips Stage 3 and lands directly in Stage 4 Device Ready!
    app.handle_key_event(press(KeyCode::Char('j')));
    let pair_eff = app.handle_key_event(press(KeyCode::Enter));
    assert!(matches!(pair_eff, Some(AppEffect::OnboardingPair { .. })));
    run_effects(&backend2, &mut app, pair_eff).await;

    let (t_ready, _) = render_frame(&app, 120, 40);
    assert!(t_ready.contains("Device ready"));
    assert!(t_ready.contains("2 audio files detected"));
    assert!(t_ready.contains("Seed Reconciliation pending"));
    assert!(!t_ready.contains("synced"));
    assert!(!t_ready.contains("Pair another Device now"));

    // Press Enter -> RunInteractiveSync opens ADR-0009 modal with [Cancel] default focus.
    let plan_eff = app.handle_key_event(press(KeyCode::Enter));
    assert!(matches!(
        plan_eff,
        Some(AppEffect::RunInteractiveSync { .. })
    ));
    run_effects(&backend2, &mut app, plan_eff).await;

    let (t_modal, _) = render_frame(&app, 120, 40);
    assert!(t_modal.contains("Confirm Seed Reconciliation (ADR-0009)"));
    assert!(t_modal.contains("Matched Tracks (zero download):  1"));
    assert!(t_modal.contains("Tombstoned -> .lomus/trash/:     1"));
    assert!(t_modal.contains("[Cancel]"));
    assert!(t_modal.contains("[Apply Reconciliation]"));

    // Pressing Enter immediately aborts ([Cancel] is default focus) with zero disk/DB mutation.
    let cancel_eff = app.handle_key_event(press(KeyCode::Enter));
    assert!(cancel_eff.is_none());
    assert!(obsolete2.exists());
    assert_eq!(app.data.last_pulled_seq, 0);

    // Re-trigger Seed Reconciliation, switch focus to [Apply Reconciliation], confirm!
    let replan_eff = app.handle_key_event(press(KeyCode::Enter));
    run_effects(&backend2, &mut app, replan_eff).await;
    app.handle_key_event(press(KeyCode::Tab));
    let apply_eff = app.handle_key_event(press(KeyCode::Enter));
    assert!(matches!(
        apply_eff,
        Some(AppEffect::ApplySeedReconcileAndSync { .. })
    ));
    run_effects(&backend2, &mut app, apply_eff).await;

    assert!(dawn2.exists());
    assert!(!obsolete2.exists());
    assert!(app.data.last_pulled_seq > 0);

    // Open Library (View 1) and confirm dawn.flac appears!
    app.handle_key_event(press(KeyCode::Char('l')));
    assert!(!app.is_onboarding());
    let (t_lib, _) = render_frame(&app, 120, 40);
    assert!(t_lib.contains("dawn.flac"));
    assert!(!t_lib.contains("obsolete.flac"));
}

#[test]
fn stage4_sync_status_card_sanitization_no_color_and_breakpoints() {
    let (_tmp, backend) = initialized_backend();
    let mut app =
        TuiApp::new_with_options(backend, Theme::new(false), 120, 40, true, true).unwrap();
    app.onboarding.as_mut().unwrap().stage = OnboardingStage::DeviceReady;

    // Trigger Stage 4 first sync -> RunInteractiveSync owned by SyncCoordinator.
    let eff = app.handle_key_event(press(KeyCode::Enter));
    assert!(matches!(eff, Some(AppEffect::RunInteractiveSync { .. })));
    let req_id = app
        .sync
        .active_request_id()
        .expect("active sync request_id");
    assert!(
        app.onboarding
            .as_ref()
            .is_none_or(|o| !o.has_auth_request_in_flight())
    );

    let (t_plan, _) = render_frame(&app, 120, 40);
    assert!(t_plan.contains("FIRST-RUN SYNC"));
    assert!(t_plan.contains("[b] Run in Background & Open Library"));

    // Stream determinate ScanningLibrary progress with malicious ANSI & control bytes.
    app.apply_message(AppMessage::SyncProgress {
        request_id: req_id,
        event: SyncProgressEvent {
            phase: SyncPhase::ScanningLibrary,
            items_done: 5,
            items_total: Some(10),
            bytes_done: 0,
            bytes_total: None,
            current_item: Some(
                "Ambient/\x1b[31msecret\x07/very-long-track-title-name-for-middle-ellipsis.flac"
                    .to_string(),
            ),
            phase_completed: false,
        },
    });

    let (t_scan, _) = render_frame(&app, 120, 40);
    assert!(t_scan.contains("FIRST-RUN SYNC"));
    assert!(t_scan.contains("Scanning & hashing Library Root"));
    assert!(t_scan.contains("50%"));
    assert!(t_scan.contains('\u{2588}') && t_scan.contains('\u{2591}'));
    assert!(t_scan.contains("Ambient/secret/"));
    assert!(!t_scan.contains('\x1b'));
    assert!(!t_scan.contains('\x07'));

    // Verify Narrow (45x24), minimum (40x12) with NO_COLOR, and 0x0 never panic.
    app.handle_resize(45, 24);
    let (t_narrow, _) = render_frame(&app, 45, 24);
    assert!(t_narrow.contains("FIRST-RUN SYNC"));
    assert!(t_narrow.contains("50%"));

    let (_tmp_nc, backend_nc) = initialized_backend();
    let mut app_nc =
        TuiApp::new_with_options(backend_nc, Theme::new(true), 40, 12, true, true).unwrap();
    app_nc.onboarding.as_mut().unwrap().stage = OnboardingStage::DeviceReady;
    let _ = app_nc.handle_key_event(press(KeyCode::Enter));
    let (t_min, buf_min) = render_frame(&app_nc, 40, 12);
    assert!(t_min.contains("FIRST-RUN SYNC"));
    for y in 0..12 {
        for x in 0..40 {
            let fg = buf_min.cell((x, y)).unwrap().fg;
            assert!(
                matches!(fg, Color::Reset),
                "NO_COLOR violated at ({x},{y}): {fg:?}"
            );
        }
    }

    let mut term_zero = Terminal::new(TestBackend::new(0, 0)).unwrap();
    term_zero.draw(|f| app_nc.render(f)).unwrap();
}

#[test]
fn stage4_background_handoff_b_and_l_preserves_progress_and_scanned_tracks() {
    let (tmp, base_backend) = uninitialized_backend();
    let lib_root = tmp.path().join("library");
    write_minimal_flac(
        &lib_root.join("Ambient").join("early_scan.flac"),
        [0x51; 16],
    );

    let device_id = uuid::Uuid::new_v4();
    let server = MemoryCatalogServer::new();
    server.register_device(device_id, "desktop", "linux");
    let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
    store
        .set_device_registration(device_id, "https://memory.catalog.test", &lib_root)
        .unwrap();
    let creds: Arc<dyn CredentialStore> = Arc::new(DesktopCredentialStore::file_only(
        tmp.path().join("credentials.json"),
    ));
    creds.save_token(device_id, "tok-handoff").unwrap();

    // Scan local Library while last_pulled_seq is still 0 (mid-onboarding before completion).
    let session = SyncSession::open_with(
        store.clone(),
        creds.clone(),
        SessionAdapters {
            remote: Some(Arc::new(server.connect(device_id))),
            fs_ops: Arc::new(RealFsOps),
            discovery: Arc::new(MemoryDeviceDiscovery::new()),
            ..SessionAdapters::default()
        },
    )
    .unwrap();
    session.scan_library().unwrap();
    drop(base_backend);

    let backend = TuiBackend::from_store(store, creds);
    let mut app =
        TuiApp::new_with_options(backend, Theme::new(false), 120, 40, true, true).unwrap();
    app.onboarding.as_mut().unwrap().stage = OnboardingStage::DeviceReady;

    // Start interactive sync -> emit live ScanningLibrary progress, then hand off via [b].
    let eff = app.handle_key_event(press(KeyCode::Enter));
    assert!(eff.is_some());
    assert!(
        app.onboarding
            .as_ref()
            .is_none_or(|o| !o.has_auth_request_in_flight())
    );
    let req_id = app.sync.active_request_id().expect("active sync req id");
    assert_eq!(app.sync.active_origin(), Some(SyncOrigin::Onboarding));
    app.apply_message(AppMessage::SyncProgress {
        request_id: req_id,
        event: SyncProgressEvent {
            phase: SyncPhase::ScanningLibrary,
            items_done: 1,
            items_total: Some(3),
            bytes_done: 0,
            bytes_total: None,
            current_item: Some("Ambient/early_scan.flac".to_string()),
            phase_completed: false,
        },
    });

    assert!(app.handle_key_event(press(KeyCode::Char('b'))).is_none());
    assert!(!app.is_onboarding());
    assert!(
        app.onboarding
            .as_ref()
            .is_none_or(|o| !o.has_auth_request_in_flight())
    );
    assert_eq!(app.sync.active_request_id(), Some(req_id));
    assert_eq!(app.sync.active_origin(), Some(SyncOrigin::Background));
    assert!(
        app.data
            .tracks
            .iter()
            .any(|t| { t.local_paths.iter().any(|p| p.contains("early_scan.flac")) })
    );

    let (t_shell, _) = render_frame(&app, 120, 40);
    assert!(t_shell.contains("early_scan.flac"));
    assert!(t_shell.contains("Hashing") || t_shell.contains("33%"));

    // Terminal SyncFinished routes cleanly into background completion.
    let refreshed = app.backend.load_library_data().map_err(|e| e.to_string());
    app.apply_message(AppMessage::SyncFinished {
        request_id: req_id,
        result: Ok("Synced ok".to_string()),
        refreshed,
        probe: None,
    });
    assert!(!app.sync.is_in_flight());
    assert!(render_frame(&app, 120, 40).0.contains("Synced ok"));

    // Verify [l] also performs background handoff when in Stage 4 Syncing.
    let mut app_l =
        TuiApp::new_with_options(app.backend.clone(), Theme::new(false), 120, 40, true, true)
            .unwrap();
    app_l.onboarding.as_mut().unwrap().stage = OnboardingStage::DeviceReady;
    let _ = app_l.handle_key_event(press(KeyCode::Enter));
    let req_l = app_l.sync.active_request_id().expect("req_l");
    assert_eq!(app_l.sync.active_origin(), Some(SyncOrigin::Onboarding));
    assert!(app_l.handle_key_event(press(KeyCode::Char('l'))).is_none());
    assert!(!app_l.is_onboarding());
    assert_eq!(app_l.sync.active_request_id(), Some(req_l));
    assert_eq!(app_l.sync.active_origin(), Some(SyncOrigin::Background));
}

#[test]
fn stage4_mid_sync_error_recovery_and_cancel_modal() {
    let (_tmp, backend) = initialized_backend();
    let mut app =
        TuiApp::new_with_options(backend, Theme::new(false), 120, 40, true, true).unwrap();
    app.onboarding.as_mut().unwrap().stage = OnboardingStage::DeviceReady;

    let _ = app.handle_key_event(press(KeyCode::Enter));
    let req_id = app.sync.active_request_id().unwrap();
    let cancel_token = app.sync.active_cancel_token().cloned().unwrap();

    // q opens ConfirmCancelSync with [Keep Syncing] default; Enter leaves sync alive.
    assert!(app.handle_key_event(press(KeyCode::Char('q'))).is_none());
    assert!(matches!(
        app.mode,
        InputMode::ModalOverlay(ModalKind::ConfirmCancelSync {
            confirm_focused: false
        })
    ));
    let (t_modal, _) = render_frame(&app, 120, 40);
    assert!(t_modal.contains("Sync in Progress"));
    assert!(t_modal.contains("[Keep Syncing]"));
    assert!(t_modal.contains("[Cancel & Quit]"));
    app.handle_key_event(press(KeyCode::Enter));
    assert!(!cancel_token.is_cancelled());
    assert!(!app.should_quit);

    // Mid-sync non-cancel error preserves scanned data and presents Retry / Open Library.
    app.apply_message(AppMessage::SyncProgress {
        request_id: req_id,
        event: SyncProgressEvent {
            phase: SyncPhase::PullingCatalog,
            items_done: 0,
            items_total: None,
            bytes_done: 0,
            bytes_total: None,
            current_item: Some("Waiting on server snapshot…".to_string()),
            phase_completed: false,
        },
    });
    let refreshed = app.backend.load_library_data().map_err(|e| e.to_string());
    app.apply_message(AppMessage::SyncFinished {
        request_id: req_id,
        result: Err("connection reset by server".to_string()),
        refreshed,
        probe: None,
    });
    let (t_err, _) = render_frame(&app, 120, 40);
    assert!(t_err.contains("SYNC INTERRUPTED"));
    assert!(t_err.contains("connection reset by server"));
    assert!(t_err.contains("[Enter] Retry Sync"));
    assert!(t_err.contains("[l] Open Library anyway"));

    // Retrying via Enter starts a fresh sync, then Esc -> Tab -> Enter triggers cancel token + second q force-quits.
    let retry_eff = app.handle_key_event(press(KeyCode::Enter));
    assert!(retry_eff.is_some());
    let retry_token = app.sync.active_cancel_token().cloned().unwrap();
    app.handle_key_event(press(KeyCode::Esc));
    app.handle_key_event(press(KeyCode::Tab));
    app.handle_key_event(press(KeyCode::Enter));
    assert!(retry_token.is_cancelled());
    assert!(!app.should_quit);

    // Second q force-quits immediately without blocking on cooperative cancellation.
    app.handle_key_event(press(KeyCode::Char('q')));
    assert!(app.should_quit);
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn stage4_live_progress_streaming_with_spawn_effect_with_progress(pool: PgPool) {
    let server_url = spawn_test_server(pool, "boot-secret-progress").await;
    let tmp = TempDir::new().unwrap();
    let lib_root = tmp.path().join("library");
    write_minimal_flac(&lib_root.join("Ambient").join("streamed.flac"), [0x88; 16]);

    let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
    let creds: Arc<dyn CredentialStore> = Arc::new(DesktopCredentialStore::file_only(
        tmp.path().join("credentials.json"),
    ));
    let (_session, _device_id) = SyncSession::init(
        store.clone(),
        creds.clone(),
        InitOptions {
            server_url: &server_url,
            name: "stage4-live-pc",
            platform: "linux",
            library_root: &lib_root,
            bootstrap_secret: "boot-secret-progress",
        },
    )
    .await
    .unwrap();

    let backend = TuiBackend::from_store(store, creds);
    let mut app =
        TuiApp::new_with_options(backend.clone(), Theme::new(false), 120, 40, true, true).unwrap();
    app.onboarding.as_mut().unwrap().stage = OnboardingStage::DeviceReady;

    let initial = app.handle_key_event(press(KeyCode::Enter)).unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel::<AppMessage>();
    spawn_effect_with_progress(&backend, &tx, Some(&tx), initial);

    let mut progress_count = 0usize;
    let mut finished = false;
    while !finished {
        let msg = tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv())
            .await
            .expect("timeout waiting for Stage 4 streaming progress")
            .expect("progress channel closed");
        if matches!(msg, AppMessage::SyncProgress { .. }) {
            progress_count += 1;
        }
        if let Some(follow_up) = app.apply_message(msg) {
            spawn_effect_with_progress(&backend, &tx, Some(&tx), follow_up);
        }
        finished = matches!(
            app.onboarding.as_ref().map(|o| &o.sync_status),
            Some(ReadySyncStatus::Done(_))
        );
    }

    assert!(
        progress_count > 0,
        "expected live SyncProgress messages from spawn_effect_with_progress"
    );
    let (t_done, _) = render_frame(&app, 120, 40);
    assert!(t_done.contains("SYNC COMPLETE"));
    assert!(t_done.contains("[Enter] Open Library (View 1)"));

    app.handle_key_event(press(KeyCode::Enter));
    assert!(!app.is_onboarding());
    let (t_lib, _) = render_frame(&app, 120, 40);
    assert!(t_lib.contains("streamed.flac"));
}
