#![allow(dead_code)]

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use lomus_cli::DesktopCredentialStore;
use lomus_cli::tui::{
    AppEffect, AppMessage, EffectDrainReport, TuiApp, TuiBackend, TuiEffectRunner,
};
use lomus_core::{CredentialStore, LocalStore};
use lomus_server::{ServerConfig, router};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use sqlx::PgPool;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::sync::mpsc;

pub fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new_with_kind(code, KeyModifiers::NONE, KeyEventKind::Press)
}

pub fn ctrl(c: char) -> KeyEvent {
    KeyEvent::new_with_kind(KeyCode::Char(c), KeyModifiers::CONTROL, KeyEventKind::Press)
}

pub fn repeat(code: KeyCode) -> KeyEvent {
    KeyEvent::new_with_kind(code, KeyModifiers::NONE, KeyEventKind::Repeat)
}

pub fn type_str(app: &mut TuiApp, text: &str) {
    for ch in text.chars() {
        app.handle_key_event(press(KeyCode::Char(ch)));
    }
}

pub fn render_frame(app: &TuiApp, width: u16, height: u16) -> (String, Buffer) {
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

pub fn render_text(app: &TuiApp, width: u16, height: u16) -> String {
    render_frame(app, width, height).0
}

pub fn write_minimal_flac(path: &Path, md5: [u8; 16]) {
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

pub async fn spawn_test_server(pool: PgPool, secret: &str) -> String {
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

pub fn uninitialized_backend() -> (TempDir, TuiBackend) {
    let tmp = TempDir::new().unwrap();
    let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
    let creds: Arc<dyn CredentialStore> = Arc::new(DesktopCredentialStore::file_only(
        tmp.path().join("credentials.json"),
    ));
    (tmp, TuiBackend::from_store(store, creds))
}

pub fn initialized_backend() -> (TempDir, TuiBackend) {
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

/// Headless TUI test harness pairing [`TuiApp`] with [`TuiEffectRunner`].
pub struct TuiTestDriver {
    pub app: TuiApp,
    pub runner: TuiEffectRunner,
}

impl TuiTestDriver {
    pub fn new(app: TuiApp) -> Self {
        let runner = TuiEffectRunner::new(app.backend().clone());
        Self { app, runner }
    }

    pub fn without_progress(mut self) -> Self {
        self.runner = self.runner.without_progress();
        self
    }

    pub fn press_key(&mut self, key: KeyEvent) -> Option<AppEffect> {
        self.app.handle_key_event(key)
    }

    pub fn type_str(&mut self, text: &str) {
        type_str(&mut self.app, text);
    }

    pub fn render_frame(&self, width: u16, height: u16) -> (String, Buffer) {
        render_frame(&self.app, width, height)
    }

    pub fn render_text(&self, width: u16, height: u16) -> String {
        render_text(&self.app, width, height)
    }

    pub fn spawn_effect(&self, effect: AppEffect) {
        self.runner.spawn(effect);
    }

    pub fn sender(&self) -> mpsc::UnboundedSender<AppMessage> {
        self.runner.sender()
    }

    pub async fn dispatch_until_idle(&mut self, initial: Option<AppEffect>) -> EffectDrainReport {
        tokio::time::timeout(
            Duration::from_secs(10),
            self.runner.dispatch_until_idle(&mut self.app, initial),
        )
        .await
        .expect("timed out waiting for TuiEffectRunner to drain")
    }

    pub async fn press_and_drain(&mut self, key: KeyEvent) -> EffectDrainReport {
        let effect = self.press_key(key);
        self.dispatch_until_idle(effect).await
    }

    pub async fn step_next_message(&mut self) -> Option<AppEffect> {
        let msg = tokio::time::timeout(Duration::from_secs(10), self.runner.recv())
            .await
            .expect("timed out waiting for next AppMessage")
            .expect("AppMessage channel closed unexpectedly");
        self.app.apply_message(msg)
    }
}
