use super::help::centered_rect;
use super::shell::render_too_small_guard;
use super::state::{
    Breakpoint, InputMode, ModalKind, OnboardingFieldEditState, OnboardingFormField, TextInput,
};
use super::sync_progress::SyncLiveState;
use super::text::{
    display_width, sanitize_terminal_text, truncate_end_graphemes, truncate_middle_graphemes,
};
use super::theme::{Theme, glyphs};
use super::wordmark::{WORDMARK_ANIM_MS, cached_raster, render_wordmark};
use chrono::{DateTime, Utc};
use lomus_core::{SeedReconcilePlan, SeedReconcileSummary, is_supported_audio_file};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Padding, Paragraph, Wrap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Active stage in the First-Run Welcome & Device Onboarding flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnboardingStage {
    Welcome,
    Form,
    PostInitGate,
    DeviceReady,
}

/// Selected onboarding path in Stage 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnboardingMode {
    Pair,
    Init,
}

/// Target Device platform pill option.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnboardingPlatform {
    Linux,
    Windows,
}

impl OnboardingPlatform {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Linux => "linux",
            Self::Windows => "windows",
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::Linux => Self::Windows,
            Self::Windows => Self::Linux,
        }
    }
}

/// Non-blocking directory inspection summary for `<Library Root>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryRootProbe {
    pub path: String,
    pub exists: bool,
    pub is_dir: bool,
    pub playlist_count: usize,
    pub audio_file_count: usize,
    pub error: Option<String>,
}

impl LibraryRootProbe {
    pub fn summary_note(&self) -> String {
        if let Some(err) = &self.error {
            return format!("{} {}", glyphs::WARN, sanitize_terminal_text(err));
        }
        if !self.exists {
            return format!(
                "{} Directory will be created on connect",
                glyphs::LOCAL_ONLY
            );
        }
        if !self.is_dir {
            return format!("{} Path exists but is not a directory", glyphs::ERR);
        }
        if self.audio_file_count == 0 && self.playlist_count == 0 {
            return format!("{} Empty directory · ready for sync", glyphs::SYNCED);
        }
        format!(
            "{} {} Playlist{} · {} audio file{} detected",
            glyphs::CHECK_ON,
            self.playlist_count,
            if self.playlist_count == 1 { "" } else { "s" },
            self.audio_file_count,
            if self.audio_file_count == 1 { "" } else { "s" },
        )
    }
}

/// Minted pairing QR code + URI metadata displayed in Stage 3.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MintedPairQr {
    pub code: String,
    pub uri: String,
    pub expires_at: DateTime<Utc>,
    pub qr_lines: Vec<String>,
    pub copied: bool,
}

/// Stage 4 first-sync / Seed Reconciliation execution state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadySyncStatus {
    Idle,
    Planning,
    Syncing,
    Done(String),
    Error(String),
}

/// Full onboarding state owned by [`super::app::TuiApp`] while onboarding is active.
#[derive(Debug, Clone)]
pub struct OnboardingState {
    pub stage: OnboardingStage,
    pub mode: OnboardingMode,
    pub welcome_choice: usize,
    pub anim_started_at: Option<Instant>,
    pub anim_elapsed_ms: u64,
    pub anim_settled: bool,
    pub reduced_motion: bool,
    pub server_url: String,
    pub pairing_code: String,
    pub bootstrap_secret: String,
    pub device_name: String,
    pub platform: OnboardingPlatform,
    pub library_root: String,
    pub show_secret: bool,
    pub focused_field: OnboardingFormField,
    pub library_probe: Option<LibraryRootProbe>,
    pub browse_in_flight: bool,
    pub connect_in_flight: bool,
    pub inline_error: Option<String>,
    pub gate_choice: usize,
    pub credential_storage_label: String,
    pub mint_in_flight: bool,
    pub qr: Option<MintedPairQr>,
    pub qr_now: DateTime<Utc>,
    pub ready_choice: usize,
    pub sync_status: ReadySyncStatus,
    pub pending_reconcile_plan: Option<SeedReconcilePlan>,
    pub catalog_seq: i64,
    pub replayed_from_initialized: bool,
}

impl OnboardingState {
    pub fn new(
        no_color: bool,
        reduced_motion: bool,
        credential_storage_label: String,
        replayed_from_initialized: bool,
        existing_server_url: Option<String>,
        existing_library_root: Option<PathBuf>,
    ) -> Self {
        let static_intro = no_color || reduced_motion;
        let lib_root_path = existing_library_root.unwrap_or_else(default_library_root);
        let lib_root_str = lib_root_path.to_string_lossy().into_owned();
        Self {
            stage: OnboardingStage::Welcome,
            mode: OnboardingMode::Init,
            welcome_choice: 0,
            anim_started_at: (!static_intro).then(Instant::now),
            anim_elapsed_ms: if static_intro { WORDMARK_ANIM_MS } else { 0 },
            anim_settled: static_intro,
            reduced_motion: static_intro,
            server_url: existing_server_url.unwrap_or_default(),
            pairing_code: String::new(),
            bootstrap_secret: String::new(),
            device_name: default_device_name(),
            platform: default_platform(),
            library_root: lib_root_str,
            show_secret: false,
            focused_field: OnboardingFormField::ServerUrl,
            library_probe: None,
            browse_in_flight: false,
            connect_in_flight: false,
            inline_error: None,
            gate_choice: 0,
            credential_storage_label,
            mint_in_flight: false,
            qr: None,
            qr_now: Utc::now(),
            ready_choice: 0,
            sync_status: ReadySyncStatus::Idle,
            pending_reconcile_plan: None,
            catalog_seq: 0,
            replayed_from_initialized,
        }
    }

    pub fn settle_animation(&mut self) {
        self.anim_settled = true;
        self.anim_elapsed_ms = WORDMARK_ANIM_MS;
        self.anim_started_at = None;
    }

    /// Restarts the wordmark intro animation unless reduced motion is active.
    pub fn restart_animation(&mut self) {
        if self.reduced_motion {
            self.settle_animation();
        } else {
            self.anim_settled = false;
            self.anim_elapsed_ms = 0;
            self.anim_started_at = Some(Instant::now());
        }
    }

    /// Returns to Stage 1 Welcome, clearing transient errors and re-triggering the intro animation.
    pub fn return_to_welcome(&mut self) {
        self.stage = OnboardingStage::Welcome;
        self.inline_error = None;
        self.restart_animation();
    }

    /// Pre-fills blank `ServerUrl` and `BootstrapSecret` fields from explicit optional values.
    pub fn apply_env_prefill(&mut self, server_url: Option<&str>, bootstrap_secret: Option<&str>) {
        if self.server_url.trim().is_empty()
            && let Some(url) = server_url.map(str::trim).filter(|s| !s.is_empty())
        {
            self.server_url = url.to_string();
        }
        if self.bootstrap_secret.trim().is_empty()
            && let Some(secret) = bootstrap_secret.map(str::trim).filter(|s| !s.is_empty())
        {
            self.bootstrap_secret = secret.to_string();
        }
    }

    /// Pre-fills blank `ServerUrl` and `BootstrapSecret` from process env, falling back to `.env`.
    pub fn apply_env_defaults(&mut self) {
        let env_url = std::env::var("LOMUS_SERVER_URL").ok();
        let env_secret = std::env::var("LOMUS_BOOTSTRAP_SECRET").ok();
        self.apply_env_prefill(env_url.as_deref(), env_secret.as_deref());

        if (self.server_url.trim().is_empty() || self.bootstrap_secret.trim().is_empty())
            && let Ok(contents) = std::fs::read_to_string(".env")
        {
            let (dotenv_url, dotenv_secret) = parse_dotenv_onboarding_values(&contents);
            self.apply_env_prefill(dotenv_url.as_deref(), dotenv_secret.as_deref());
        }
    }

    pub fn tick(&mut self, now: Instant) {
        if self.stage == OnboardingStage::Welcome && !self.anim_settled {
            if let Some(started) = self.anim_started_at {
                let elapsed = now.saturating_duration_since(started).as_millis() as u64;
                self.anim_elapsed_ms = elapsed.min(WORDMARK_ANIM_MS);
                if self.anim_elapsed_ms >= WORDMARK_ANIM_MS {
                    self.settle_animation();
                }
            } else {
                self.settle_animation();
            }
        }
        if self.stage == OnboardingStage::PostInitGate && self.qr.is_some() {
            self.qr_now = Utc::now();
        }
    }

    pub fn advance_animation_by(&mut self, delta: Duration) {
        if self.stage == OnboardingStage::Welcome && !self.anim_settled {
            self.anim_elapsed_ms = self
                .anim_elapsed_ms
                .saturating_add(delta.as_millis() as u64)
                .min(WORDMARK_ANIM_MS);
            if self.anim_elapsed_ms >= WORDMARK_ANIM_MS {
                self.settle_animation();
            }
        }
    }

    pub fn wordmark_progress(&self) -> f32 {
        if self.anim_settled {
            1.0
        } else {
            (self.anim_elapsed_ms as f32 / WORDMARK_ANIM_MS as f32).clamp(0.0, 1.0)
        }
    }

    pub fn needs_fast_tick(&self) -> bool {
        self.stage == OnboardingStage::Welcome && !self.anim_settled
    }

    pub fn needs_slow_tick(&self) -> bool {
        (self.stage == OnboardingStage::PostInitGate && self.qr.is_some())
            || self.connect_in_flight
            || self.mint_in_flight
            || matches!(
                self.sync_status,
                ReadySyncStatus::Planning | ReadySyncStatus::Syncing
            )
    }

    pub fn form_field_value(&self, field: OnboardingFormField) -> &str {
        match field {
            OnboardingFormField::ServerUrl => &self.server_url,
            OnboardingFormField::SecretOrCode => match self.mode {
                OnboardingMode::Pair => &self.pairing_code,
                OnboardingMode::Init => &self.bootstrap_secret,
            },
            OnboardingFormField::DeviceName => &self.device_name,
            OnboardingFormField::LibraryRoot => &self.library_root,
            OnboardingFormField::Platform
            | OnboardingFormField::Submit
            | OnboardingFormField::Back => "",
        }
    }

    pub fn set_form_field_value(&mut self, field: OnboardingFormField, value: String) {
        match field {
            OnboardingFormField::ServerUrl => self.server_url = value,
            OnboardingFormField::SecretOrCode => match self.mode {
                OnboardingMode::Pair => {
                    if let Some((parsed_server, parsed_code)) = parse_pairing_uri(&value) {
                        self.server_url = parsed_server;
                        self.pairing_code = parsed_code;
                    } else {
                        self.pairing_code = value;
                    }
                }
                OnboardingMode::Init => self.bootstrap_secret = value,
            },
            OnboardingFormField::DeviceName => self.device_name = value,
            OnboardingFormField::LibraryRoot => self.library_root = value,
            OnboardingFormField::Platform
            | OnboardingFormField::Submit
            | OnboardingFormField::Back => {}
        }
    }

    pub fn is_text_field(field: OnboardingFormField) -> bool {
        matches!(
            field,
            OnboardingFormField::ServerUrl
                | OnboardingFormField::SecretOrCode
                | OnboardingFormField::DeviceName
                | OnboardingFormField::LibraryRoot
        )
    }

    pub fn next_field(field: OnboardingFormField, forward: bool) -> OnboardingFormField {
        const ORDER: [OnboardingFormField; 7] = [
            OnboardingFormField::ServerUrl,
            OnboardingFormField::SecretOrCode,
            OnboardingFormField::DeviceName,
            OnboardingFormField::Platform,
            OnboardingFormField::LibraryRoot,
            OnboardingFormField::Submit,
            OnboardingFormField::Back,
        ];
        let idx = ORDER.iter().position(|&f| f == field).unwrap_or(0);
        if forward {
            ORDER[(idx + 1) % ORDER.len()]
        } else {
            ORDER[(idx + ORDER.len() - 1) % ORDER.len()]
        }
    }

    pub fn open_edit_session(&self, field: OnboardingFormField) -> OnboardingFieldEditState {
        let initial = self.form_field_value(field).to_string();
        OnboardingFieldEditState {
            field,
            input: TextInput::new(initial),
        }
    }

    pub fn validate_form(&self) -> Result<(), String> {
        let server = self.server_url.trim();
        if server.is_empty() || (!server.starts_with("http://") && !server.starts_with("https://"))
        {
            return Err("Server URL must start with http:// or https://".to_string());
        }
        match self.mode {
            OnboardingMode::Pair => {
                if self.pairing_code.trim().is_empty() {
                    return Err("Enter a one-time Pairing Code or lomus://pair URI".to_string());
                }
            }
            OnboardingMode::Init => {
                if self.bootstrap_secret.trim().is_empty() {
                    return Err("Enter the server LOMUS_BOOTSTRAP_SECRET".to_string());
                }
            }
        }
        if self.device_name.trim().is_empty() {
            return Err("Device Name cannot be empty".to_string());
        }
        if self.library_root.trim().is_empty() {
            return Err("Library Root path cannot be empty".to_string());
        }
        Ok(())
    }
}

/// Evaluates reduced motion preference from `LOMUS_REDUCED_MOTION` or `REDUCED_MOTION`.
pub fn is_reduced_motion_env() -> bool {
    ["LOMUS_REDUCED_MOTION", "REDUCED_MOTION"]
        .into_iter()
        .any(|key| std::env::var_os(key).is_some_and(|v| !v.is_empty() && v != "0"))
}

/// Auto-detects a clean default Device Name from OS environment or `/etc/hostname`.
pub fn default_device_name() -> String {
    for key in ["LOMUS_DEVICE_NAME", "HOSTNAME", "COMPUTERNAME"] {
        if let Ok(val) = std::env::var(key) {
            let trimmed = sanitize_terminal_text(val.trim());
            if !trimmed.is_empty() {
                return trimmed;
            }
        }
    }
    for path in ["/proc/sys/kernel/hostname", "/etc/hostname"] {
        if let Ok(raw) = fs::read_to_string(path) {
            let trimmed = sanitize_terminal_text(raw.trim());
            if !trimmed.is_empty() {
                return trimmed;
            }
        }
    }
    "lomus-desktop".to_string()
}

/// Auto-detects the default Platform pill (`linux` or `windows`).
pub fn default_platform() -> OnboardingPlatform {
    if cfg!(target_os = "windows") {
        OnboardingPlatform::Windows
    } else {
        OnboardingPlatform::Linux
    }
}

/// Auto-detects the OS music directory (`XDG_MUSIC_DIR`, `~/Music`, or `./Music`).
pub fn default_library_root() -> PathBuf {
    if let Ok(xdg_music) = std::env::var("XDG_MUSIC_DIR") {
        let trimmed = xdg_music.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    #[cfg(unix)]
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        if let Some(parsed) = read_xdg_user_music_dir(Path::new(&home)) {
            return parsed;
        }
        return PathBuf::from(home).join("Music");
    }
    #[cfg(windows)]
    if let Ok(profile) = std::env::var("USERPROFILE")
        && !profile.trim().is_empty()
    {
        return PathBuf::from(profile).join("Music");
    }
    PathBuf::from("Music")
}

#[cfg(unix)]
fn read_xdg_user_music_dir(home: &Path) -> Option<PathBuf> {
    let config_home = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    let contents = fs::read_to_string(config_home.join("user-dirs.dirs")).ok()?;
    for line in contents.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("XDG_MUSIC_DIR=") {
            let unquoted = rest.trim().trim_matches('"').trim_matches('\'');
            if let Some(suffix) = unquoted.strip_prefix("$HOME/") {
                return Some(home.join(suffix));
            }
            if unquoted == "$HOME" {
                return Some(home.to_path_buf());
            }
            if !unquoted.is_empty() {
                return Some(PathBuf::from(unquoted));
            }
        }
    }
    None
}

/// Inspects `<Library Root>` off the render thread for Playlist folders and supported audio files.
pub fn probe_library_root(path: &Path) -> LibraryRootProbe {
    let path_str = path.to_string_lossy().into_owned();
    if path.as_os_str().is_empty() {
        return LibraryRootProbe {
            path: path_str,
            exists: false,
            is_dir: false,
            playlist_count: 0,
            audio_file_count: 0,
            error: Some("Enter a valid Library Root path".to_string()),
        };
    }
    if !path.exists() {
        return LibraryRootProbe {
            path: path_str,
            exists: false,
            is_dir: false,
            playlist_count: 0,
            audio_file_count: 0,
            error: None,
        };
    }
    if !path.is_dir() {
        return LibraryRootProbe {
            path: path_str,
            exists: true,
            is_dir: false,
            playlist_count: 0,
            audio_file_count: 0,
            error: None,
        };
    }

    let mut playlist_count = 0usize;
    let mut audio_file_count = 0usize;
    let entries = match fs::read_dir(path) {
        Ok(e) => e,
        Err(err) => {
            return LibraryRootProbe {
                path: path_str,
                exists: true,
                is_dir: true,
                playlist_count: 0,
                audio_file_count: 0,
                error: Some(format!("Cannot read directory: {err}")),
            };
        }
    };

    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with('.') {
            continue;
        }
        let child = entry.path();
        if child.is_dir() {
            playlist_count += 1;
            audio_file_count +=
                count_audio_files_bounded(&child, 50_000_usize.saturating_sub(audio_file_count));
        } else if is_supported_audio_file(&child) {
            audio_file_count += 1;
        }
    }

    LibraryRootProbe {
        path: path_str,
        exists: true,
        is_dir: true,
        playlist_count,
        audio_file_count,
        error: None,
    }
}

fn count_audio_files_bounded(dir: &Path, limit: usize) -> usize {
    if limit == 0 {
        return 0;
    }
    let mut count = 0usize;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(curr) = stack.pop() {
        let Ok(entries) = fs::read_dir(&curr) else {
            continue;
        };
        for entry in entries.flatten() {
            if count >= limit {
                return count;
            }
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if is_supported_audio_file(&p) {
                count += 1;
            }
        }
    }
    count
}

/// Parses `lomus://pair?server=...&code=...` (or `url=...`) into `(server_url, pairing_code)`.
pub fn parse_pairing_uri(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    let rest = trimmed.strip_prefix("lomus://pair?")?;
    let mut server = None;
    let mut code = None;
    for pair in rest.split('&') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        let decoded = percent_decode(v);
        match k {
            "server" | "url" if !decoded.is_empty() => server = Some(decoded),
            "code" if !decoded.is_empty() => code = Some(decoded),
            _ => {}
        }
    }
    match (server, code) {
        (Some(s), Some(c)) => Some((s, c)),
        _ => None,
    }
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Encodes a `lomus://pair?...` URI into UTF-8 `▀▄█` half-block lines.
pub fn build_qr_lines(uri: &str, quiet_zone: bool) -> Result<Vec<String>, String> {
    let qr = qrcode::QrCode::new(uri.as_bytes())
        .map_err(|err| format!("Failed encoding pairing URI into QR code: {err}"))?;
    let rendered = qr
        .render::<qrcode::render::unicode::Dense1x2>()
        .quiet_zone(quiet_zone)
        .build();
    Ok(rendered.lines().map(ToString::to_string).collect())
}

/// Renders the entire Onboarding flow (Stages 1–4 + modals + 1-row footer).
pub fn render_onboarding(
    frame: &mut Frame<'_>,
    state: &OnboardingState,
    mode: &InputMode,
    sync_progress: Option<&SyncLiveState>,
    theme: Theme,
) {
    let area = frame.area();
    if area.width == 0 || area.height == 0 {
        return;
    }

    let bp = Breakpoint::from_size(area.width, area.height);
    if bp == Breakpoint::TooSmall {
        render_too_small_guard(frame, area, theme);
        return;
    }

    let [body_area, footer_area] = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(3), Constraint::Length(1)])
        .areas(area);

    match state.stage {
        OnboardingStage::Welcome => render_stage_welcome(frame, body_area, state, bp, theme),
        OnboardingStage::Form => render_stage_form(frame, body_area, state, mode, bp, theme),
        OnboardingStage::PostInitGate => render_stage_post_init(frame, body_area, state, bp, theme),
        OnboardingStage::DeviceReady => {
            render_stage_ready(frame, body_area, state, sync_progress, bp, theme)
        }
    }

    render_onboarding_footer(frame, footer_area, state, mode, bp, theme);

    match mode {
        InputMode::ModalOverlay(ModalKind::ConfirmSeedReconcile {
            summary,
            confirm_focused,
        }) => {
            render_seed_reconcile_modal(frame, area, summary, *confirm_focused, theme);
        }
        InputMode::ModalOverlay(ModalKind::ConfirmCancelSync { confirm_focused }) => {
            render_cancel_sync_modal(
                frame,
                area,
                sync_progress.and_then(|p| p.active_phase.map(|ph| ph.label())),
                *confirm_focused,
                theme,
            );
        }
        _ => {}
    }
}

fn render_stage_welcome(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &OnboardingState,
    bp: Breakpoint,
    theme: Theme,
) {
    let Some(raster) = cached_raster(bp) else {
        return;
    };
    let wm_h = raster.spec.rows;
    let show_desc = area.height >= wm_h + 10;
    let gap_after_tag: u16 = if area.height >= wm_h + 13 {
        3
    } else if area.height >= wm_h + 10 {
        2
    } else {
        1
    };
    let choice_h: u16 = if show_desc { 5 } else { 2 };
    let total_h = wm_h + 1 + 1 + gap_after_tag + choice_h;
    let top_y = area.y + area.height.saturating_sub(total_h) / 2;

    let wm_area = Rect {
        x: area.x,
        y: top_y,
        width: area.width,
        height: wm_h.min(area.height),
    };
    render_wordmark(
        raster,
        wm_area,
        frame.buffer_mut(),
        state.wordmark_progress(),
        theme,
    );

    let tag_y = wm_area.y + wm_area.height + 1;
    if tag_y < area.y + area.height {
        let tagline = truncate_end_graphemes(
            "Your music, bit-exact across every device.",
            area.width.saturating_sub(2) as usize,
        );
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(tagline, theme.ink_secondary)))
                .alignment(Alignment::Center),
            Rect {
                x: area.x,
                y: tag_y,
                width: area.width,
                height: 1,
            },
        );
    }

    let choices_y = tag_y + 1 + gap_after_tag;
    if choices_y >= area.y + area.height {
        return;
    }

    let col_w = area.width.saturating_sub(4).min(56);
    let col_x = area.x + area.width.saturating_sub(col_w) / 2;
    let choices = [
        (
            "1. Initialize first Device",
            "Set up a new Catalog on your self-hosted server",
        ),
        (
            "2. Pair with an existing Device",
            "Scan or enter a one-time pairing code",
        ),
    ];

    let mut lines = Vec::new();
    for (idx, (title, desc)) in choices.iter().enumerate() {
        if idx > 0 && show_desc {
            lines.push(Line::default());
        }
        let selected = state.welcome_choice == idx;
        let prefix = if selected {
            format!("{} ", glyphs::FOCUS)
        } else {
            "   ".to_string()
        };
        let label = if selected {
            format!(
                " {} ",
                truncate_end_graphemes(title, col_w.saturating_sub(4) as usize)
            )
        } else {
            truncate_end_graphemes(title, col_w.saturating_sub(3) as usize)
        };
        let title_style = if selected {
            theme.focused_row
        } else {
            theme.ink_primary.add_modifier(Modifier::BOLD)
        };
        let prefix_style = if selected {
            theme.accent
        } else {
            theme.ink_muted
        };
        lines.push(Line::from(vec![
            Span::styled(prefix, prefix_style),
            Span::styled(label, title_style),
        ]));
        if show_desc {
            let desc_style = if selected {
                theme.ink_secondary
            } else {
                theme.ink_muted
            };
            lines.push(Line::from(vec![
                Span::raw("   "),
                Span::styled(
                    truncate_end_graphemes(desc, col_w.saturating_sub(3) as usize),
                    desc_style,
                ),
            ]));
        }
    }

    let avail_h = (area.y + area.height).saturating_sub(choices_y);
    frame.render_widget(
        Paragraph::new(lines),
        Rect {
            x: col_x,
            y: choices_y,
            width: col_w,
            height: avail_h,
        },
    );
}

fn render_compact_header(frame: &mut Frame<'_>, area: Rect, subtitle: &str, theme: Theme) -> u16 {
    if area.height == 0 {
        return 0;
    }
    let mut lines = vec![Line::from(Span::styled("L O M U S", theme.accent))];
    if area.height >= 2 {
        let rule_w = area.width.saturating_sub(4).min(23) as usize;
        lines.push(Line::from(Span::styled(
            "─".repeat(rule_w),
            theme.border_quiet,
        )));
    }
    if area.height >= 3 {
        let sub = truncate_end_graphemes(subtitle, area.width.saturating_sub(4) as usize);
        lines.push(Line::from(Span::styled(sub, theme.ink_muted)));
    }
    let used = lines.len() as u16;
    frame.render_widget(
        Paragraph::new(lines).alignment(Alignment::Center),
        Rect {
            x: area.x,
            y: area.y,
            width: area.width,
            height: used,
        },
    );
    used
}

fn render_stage_form(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &OnboardingState,
    mode: &InputMode,
    bp: Breakpoint,
    theme: Theme,
) {
    let subtitle = match state.mode {
        OnboardingMode::Pair => "Pair with an existing Device",
        OnboardingMode::Init => "Initialize first Device",
    };
    let top_pad: u16 = if area.height >= 26 { 1 } else { 0 };
    let header_area = Rect {
        x: area.x,
        y: area.y + top_pad,
        width: area.width,
        height: area.height.saturating_sub(top_pad),
    };
    let header_h = render_compact_header(frame, header_area, subtitle, theme);
    let form_w = match bp {
        Breakpoint::Wide | Breakpoint::Medium => area.width.saturating_sub(6).min(74),
        Breakpoint::Narrow => area.width.saturating_sub(2),
        Breakpoint::TooSmall => return,
    };

    let show_top_hint = area.height >= 21;
    let top_hint_used: u16 = if show_top_hint {
        let hint_y = header_area.y + header_h + 1;
        if hint_y < area.y + area.height {
            let hint_budget = form_w.saturating_sub(2) as usize;
            let hint = truncate_end_graphemes(stage2_field_hint(state), hint_budget);
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled("ℹ ", theme.info),
                    Span::styled(hint, theme.ink_secondary),
                ]))
                .alignment(Alignment::Center),
                Rect {
                    x: area.x,
                    y: hint_y,
                    width: area.width,
                    height: 1,
                },
            );
            2
        } else {
            0
        }
    } else {
        0
    };

    let after_header_gap: u16 = if area.height >= 22 { 1 } else { 0 };
    let form_y = header_area.y + header_h + top_hint_used + after_header_gap;
    if form_y >= area.y + area.height {
        return;
    }

    let form_x = area.x + area.width.saturating_sub(form_w) / 2;
    let label_w: usize = if form_w >= 54 { 21 } else { 15 };
    let val_w = (form_w as usize).saturating_sub(label_w + 1);
    let draw_all_hairlines = area.height >= 23;
    let sparse_fields = area.height >= 28;

    let active_edit = match mode {
        InputMode::OnboardingEdit(edit) => Some(edit),
        _ => None,
    };

    let mut lines: Vec<Line<'static>> = Vec::new();
    let fields = [
        OnboardingFormField::ServerUrl,
        OnboardingFormField::SecretOrCode,
        OnboardingFormField::DeviceName,
        OnboardingFormField::Platform,
        OnboardingFormField::LibraryRoot,
    ];

    for (field_idx, &field) in fields.iter().enumerate() {
        if sparse_fields && field_idx > 0 {
            lines.push(Line::default());
        }
        let is_focused = state.focused_field == field;
        let is_editing = active_edit.is_some_and(|e| e.field == field);
        let label = match field {
            OnboardingFormField::ServerUrl => "Server URL",
            OnboardingFormField::SecretOrCode => match state.mode {
                OnboardingMode::Pair => "Pairing Code",
                OnboardingMode::Init => "Bootstrap Secret",
            },
            OnboardingFormField::DeviceName => "Device Name",
            OnboardingFormField::Platform => "Platform",
            OnboardingFormField::LibraryRoot => "Library Root",
            _ => "",
        };

        let marker = if is_focused { glyphs::FOCUS } else { " " };
        // Always reserve at least 2 spaces of gutter between label and value column.
        let label_text = truncate_end_graphemes(label, label_w.saturating_sub(4));
        let pad_len = label_w
            .saturating_sub(2 + display_width(&label_text))
            .max(2);
        let label_span = Span::styled(
            format!("{marker} {label_text}{}", " ".repeat(pad_len)),
            if is_focused {
                theme.accent_soft
            } else {
                theme.ink_secondary
            },
        );

        match field {
            OnboardingFormField::Platform => {
                let lin_active = state.platform == OnboardingPlatform::Linux;
                let (lin_glyph, win_glyph) = if lin_active {
                    (glyphs::SYNCED, glyphs::LOCAL_ONLY)
                } else {
                    (glyphs::LOCAL_ONLY, glyphs::SYNCED)
                };
                let lin_style = if lin_active {
                    theme.accent_soft
                } else {
                    theme.ink_muted
                };
                let win_style = if !lin_active {
                    theme.accent_soft
                } else {
                    theme.ink_muted
                };
                lines.push(Line::from(vec![
                    label_span,
                    Span::styled(format!("{lin_glyph} linux"), lin_style),
                    Span::raw("   "),
                    Span::styled(format!("{win_glyph} windows"), win_style),
                    if is_focused && val_w > 24 {
                        Span::styled("  (←/→ toggle)", theme.ink_muted)
                    } else {
                        Span::raw("")
                    },
                ]));
                if draw_all_hairlines || is_focused {
                    lines.push(hairline_row(label_w, val_w, is_focused, theme));
                }
            }
            OnboardingFormField::SecretOrCode => {
                let raw_val = if let Some(edit) = active_edit.filter(|e| e.field == field) {
                    edit.input.value.as_str()
                } else {
                    state.form_field_value(field)
                };
                let toggle_badge = if state.show_secret {
                    "[hide]"
                } else {
                    "[show]"
                };
                let badge_len = toggle_badge.len() + 1;
                let text_budget = val_w.saturating_sub(badge_len);
                let mut row_spans = vec![label_span];
                let used = if raw_val.is_empty() {
                    let placeholder = match state.mode {
                        OnboardingMode::Pair => "6-char code or lomus://pair?...",
                        OnboardingMode::Init => "From server LOMUS_BOOTSTRAP_SECRET",
                    };
                    let ghost_budget = if is_editing {
                        text_budget.saturating_sub(1)
                    } else {
                        text_budget
                    };
                    let ghost = truncate_end_graphemes(placeholder, ghost_budget);
                    let w = display_width(&ghost) + usize::from(is_editing);
                    if is_editing {
                        row_spans.push(Span::styled("▏", theme.accent_soft));
                    }
                    row_spans.push(Span::styled(ghost, theme.ink_muted));
                    w
                } else if state.show_secret {
                    let sanitized = sanitize_terminal_text(raw_val);
                    let mut text =
                        truncate_end_graphemes(&sanitized, text_budget.saturating_sub(1));
                    if is_editing {
                        text.push('▏');
                    }
                    let w = display_width(&text);
                    row_spans.push(Span::styled(text, theme.ink_primary));
                    w
                } else {
                    let char_count = raw_val.chars().count();
                    let masked_len = char_count.min(text_budget.saturating_sub(1));
                    let mut masked = "•".repeat(masked_len);
                    if is_editing {
                        masked.push('▏');
                    }
                    let w = display_width(&masked);
                    row_spans.push(Span::styled(masked, theme.ink_primary));
                    w
                };
                let spacer = val_w.saturating_sub(used + badge_len);
                row_spans.push(Span::raw(" ".repeat(spacer)));
                row_spans.push(Span::styled(format!(" {toggle_badge}"), theme.info));
                lines.push(Line::from(row_spans));
                if draw_all_hairlines || is_focused {
                    lines.push(hairline_row(label_w, val_w, is_focused, theme));
                }
            }
            OnboardingFormField::LibraryRoot => {
                let raw_val = if let Some(edit) = active_edit.filter(|e| e.field == field) {
                    edit.input.value.as_str()
                } else {
                    state.form_field_value(field)
                };
                let browse_badge = if state.browse_in_flight {
                    "[Opening…]"
                } else {
                    "[Browse…]"
                };
                let badge_len = display_width(browse_badge) + 1;
                let text_budget = val_w.saturating_sub(badge_len);
                let sanitized = sanitize_terminal_text(raw_val);
                let mut text = truncate_middle_graphemes(&sanitized, text_budget.saturating_sub(1));
                if is_editing {
                    text.push('▏');
                }
                let used = display_width(&text);
                let spacer = val_w.saturating_sub(used + badge_len);
                lines.push(Line::from(vec![
                    label_span,
                    Span::styled(text, theme.ink_primary),
                    Span::raw(" ".repeat(spacer)),
                    Span::styled(format!(" {browse_badge}"), theme.info),
                ]));
                if draw_all_hairlines || is_focused {
                    lines.push(hairline_row(label_w, val_w, is_focused, theme));
                }
                if let Some(probe) = &state.library_probe {
                    let note = truncate_end_graphemes(&probe.summary_note(), val_w);
                    let note_style = if probe.error.is_some() || (probe.exists && !probe.is_dir) {
                        theme.status_warning
                    } else if probe.exists && probe.is_dir {
                        theme.status_synced
                    } else {
                        theme.ink_muted
                    };
                    lines.push(Line::from(vec![
                        Span::raw(" ".repeat(label_w)),
                        Span::styled(note, note_style),
                    ]));
                }
            }
            _ => {
                let raw_val = if let Some(edit) = active_edit.filter(|e| e.field == field) {
                    edit.input.value.as_str()
                } else {
                    state.form_field_value(field)
                };
                let mut row_spans = vec![label_span];
                if raw_val.is_empty() {
                    let placeholder = match field {
                        OnboardingFormField::ServerUrl => {
                            "e.g. http://127.0.0.1:8080 or https://music.example.com"
                        }
                        OnboardingFormField::DeviceName => "hostname",
                        _ => "",
                    };
                    let ghost_budget = if is_editing {
                        val_w.saturating_sub(1)
                    } else {
                        val_w
                    };
                    let ghost = truncate_end_graphemes(placeholder, ghost_budget);
                    if is_editing {
                        row_spans.push(Span::styled("▏", theme.accent_soft));
                    }
                    row_spans.push(Span::styled(ghost, theme.ink_muted));
                } else {
                    let sanitized = sanitize_terminal_text(raw_val);
                    let mut text = truncate_end_graphemes(&sanitized, val_w.saturating_sub(1));
                    if is_editing {
                        text.push('▏');
                    }
                    row_spans.push(Span::styled(text, theme.ink_primary));
                }
                lines.push(Line::from(row_spans));
                if draw_all_hairlines || is_focused {
                    lines.push(hairline_row(label_w, val_w, is_focused, theme));
                }
            }
        }
    }

    lines.push(Line::default());

    let submit_focused = state.focused_field == OnboardingFormField::Submit;
    let back_focused = state.focused_field == OnboardingFormField::Back;
    let submit_label = match state.mode {
        OnboardingMode::Pair => "Connect & Pair Device",
        OnboardingMode::Init => "Connect & Initialize Device",
    };
    let submit_style = if submit_focused {
        theme.focused_row
    } else {
        theme.accent_soft
    };
    let back_style = if back_focused {
        theme.focused_row
    } else {
        theme.ink_muted
    };
    lines.push(Line::from(vec![
        Span::styled(
            format!(
                "{} {submit_label}",
                if submit_focused { glyphs::FOCUS } else { " " }
            ),
            submit_style,
        ),
        Span::raw("    "),
        Span::styled(
            format!(
                "{} [Esc] Back",
                if back_focused { glyphs::FOCUS } else { " " }
            ),
            back_style,
        ),
    ]));

    if state.connect_in_flight {
        lines.push(Line::from(vec![
            Span::styled(format!("{} ", glyphs::SYNCING), theme.info),
            Span::styled("Connecting · verifying server TLS fingerprint…", theme.info),
        ]));
    } else if let Some(err) = &state.inline_error {
        let clean = truncate_end_graphemes(
            &sanitize_terminal_text(err),
            form_w.saturating_sub(3) as usize,
        );
        lines.push(Line::from(vec![
            Span::styled(format!("{} ", glyphs::ERR), theme.status_error),
            Span::styled(clean, theme.status_error),
        ]));
    }

    let avail_h = (area.y + area.height).saturating_sub(form_y);
    frame.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: false }),
        Rect {
            x: form_x,
            y: form_y,
            width: form_w,
            height: avail_h,
        },
    );
}

fn stage2_field_hint(state: &OnboardingState) -> &'static str {
    match state.focused_field {
        OnboardingFormField::ServerUrl => {
            "Address of your self-hosted lomus-server (or set LOMUS_SERVER_URL)"
        }
        OnboardingFormField::SecretOrCode => match state.mode {
            OnboardingMode::Init => {
                "Admin secret from server LOMUS_BOOTSTRAP_SECRET env (1st device only)"
            }
            OnboardingMode::Pair => "Enter 6-char code or paste a full lomus://pair?... URI",
        },
        OnboardingFormField::DeviceName => "Friendly name shown in your Catalog Devices list",
        OnboardingFormField::Platform => "Host OS platform recorded for this Device",
        OnboardingFormField::LibraryRoot => {
            "Audio folder on disk (stored independently from --data-dir)"
        }
        OnboardingFormField::Submit | OnboardingFormField::Back => match state.mode {
            OnboardingMode::Init => {
                "First-time setup registers this Device using your server bootstrap secret"
            }
            OnboardingMode::Pair => {
                "Pair using a one-time code minted from an already-initialized Device"
            }
        },
    }
}

/// Parses `LOMUS_SERVER_URL` and `LOMUS_BOOTSTRAP_SECRET` from a `.env` file body.
pub fn parse_dotenv_onboarding_values(contents: &str) -> (Option<String>, Option<String>) {
    let mut server_url = None;
    let mut bootstrap_secret = None;
    for raw_line in contents.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let line = trimmed
            .strip_prefix("export")
            .filter(|rest| rest.chars().next().is_some_and(char::is_whitespace))
            .map(str::trim_start)
            .unwrap_or(trimmed);
        let Some((key, raw_val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = parse_dotenv_scalar(raw_val);
        if val.is_empty() {
            continue;
        }
        match key {
            "LOMUS_SERVER_URL" => server_url = Some(val),
            "LOMUS_BOOTSTRAP_SECRET" => bootstrap_secret = Some(val),
            _ => {}
        }
    }
    (server_url, bootstrap_secret)
}

fn parse_dotenv_scalar(raw_val: &str) -> String {
    let val = raw_val.trim();
    if let Some(rest) = val.strip_prefix('"')
        && let Some((inner, _)) = rest.split_once('"')
    {
        return inner.to_string();
    }
    if let Some(rest) = val.strip_prefix('\'')
        && let Some((inner, _)) = rest.split_once('\'')
    {
        return inner.to_string();
    }
    // Strip inline `# comment` on unquoted values.
    val.split_once(" #")
        .map_or(val, |(head, _)| head)
        .trim()
        .to_string()
}

fn hairline_row(label_w: usize, val_w: usize, focused: bool, theme: Theme) -> Line<'static> {
    let style = if focused {
        theme.accent_soft
    } else {
        theme.border_quiet
    };
    Line::from(vec![
        Span::raw(" ".repeat(label_w)),
        Span::styled("─".repeat(val_w.max(1)), style),
    ])
}

fn render_stage_post_init(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &OnboardingState,
    bp: Breakpoint,
    theme: Theme,
) {
    let top_pad: u16 = if area.height >= 26 { 1 } else { 0 };
    let header_area = Rect {
        x: area.x,
        y: area.y + top_pad,
        width: area.width,
        height: area.height.saturating_sub(top_pad),
    };
    let header_h = render_compact_header(
        frame,
        header_area,
        "Catalog initialized · Add another Device",
        theme,
    );
    let body_y = header_area.y + header_h + 1;
    if body_y >= area.y + area.height {
        return;
    }

    let content_w = match bp {
        Breakpoint::Wide => area.width.saturating_sub(6).min(88),
        Breakpoint::Medium => area.width.saturating_sub(4).min(76),
        Breakpoint::Narrow => area.width.saturating_sub(2),
        Breakpoint::TooSmall => return,
    };
    let content_x = area.x + area.width.saturating_sub(content_w) / 2;
    let avail_h = (area.y + area.height).saturating_sub(body_y);

    let mut top_lines = vec![
        Line::from(vec![
            Span::styled(format!("{} ", glyphs::SYNCED), theme.status_synced),
            Span::styled(
                format!(
                    "First Device initialized · TLS identity saved to {}",
                    state.credential_storage_label
                ),
                theme.ink_primary,
            ),
        ]),
        Line::default(),
    ];

    let choices = [
        (
            "Pair another Device now",
            "Generate a one-time QR code for your Android phone or second laptop",
        ),
        ("Continue to Library & Sync", ""),
    ];
    for (idx, (title, desc)) in choices.iter().enumerate() {
        let selected = state.gate_choice == idx;
        top_lines.push(Line::from(vec![
            Span::styled(
                if selected {
                    format!("{} ", glyphs::FOCUS)
                } else {
                    "  ".to_string()
                },
                if selected {
                    theme.accent
                } else {
                    theme.ink_muted
                },
            ),
            Span::styled(
                (*title).to_string(),
                if selected {
                    theme.accent_soft
                } else {
                    theme.ink_primary
                },
            ),
        ]));
        if !desc.is_empty() && avail_h >= 10 {
            top_lines.push(Line::from(vec![
                Span::raw("  "),
                Span::styled(
                    truncate_end_graphemes(desc, content_w.saturating_sub(2) as usize),
                    theme.ink_muted,
                ),
            ]));
        }
    }

    if state.mint_in_flight {
        top_lines.push(Line::default());
        top_lines.push(Line::from(vec![
            Span::styled(format!("{} ", glyphs::SYNCING), theme.info),
            Span::styled("Minting single-use pairing code…", theme.info),
        ]));
    } else if let Some(err) = &state.inline_error {
        top_lines.push(Line::default());
        top_lines.push(Line::from(vec![
            Span::styled(format!("{} ", glyphs::ERR), theme.status_error),
            Span::styled(
                truncate_end_graphemes(
                    &sanitize_terminal_text(err),
                    content_w.saturating_sub(3) as usize,
                ),
                theme.status_error,
            ),
        ]));
    }

    let top_h = (top_lines.len() as u16).min(avail_h);
    frame.render_widget(
        Paragraph::new(top_lines),
        Rect {
            x: content_x,
            y: body_y,
            width: content_w,
            height: top_h,
        },
    );

    let Some(qr) = &state.qr else {
        return;
    };

    let qr_y = body_y + top_h + 1;
    if qr_y >= area.y + area.height {
        return;
    }
    let qr_h = (area.y + area.height).saturating_sub(qr_y);

    let remaining_secs = (qr.expires_at - state.qr_now).num_seconds();
    let expiry_line = if remaining_secs <= 0 {
        Line::from(vec![
            Span::styled(format!("{} ", glyphs::ERR), theme.status_error),
            Span::styled(
                "Expired · press Enter to mint a new code",
                theme.status_error,
            ),
        ])
    } else {
        let mm = remaining_secs / 60;
        let ss = remaining_secs % 60;
        Line::from(vec![
            Span::styled(format!("{} ", glyphs::SYNCING), theme.info),
            Span::styled(format!("{mm:02}:{ss:02} remaining"), theme.ink_primary),
        ])
    };

    let copy_label = if qr.copied {
        format!("{} Copied URI", glyphs::CHECK_ON)
    } else {
        "[c] Copy URI".to_string()
    };

    let qr_w = qr
        .qr_lines
        .iter()
        .map(|l| display_width(l))
        .max()
        .unwrap_or(0) as u16;

    if bp != Breakpoint::Narrow && content_w >= qr_w + 28 && qr_h >= 6 {
        let [left_qr, right_meta] = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(qr_w + 2), Constraint::Min(24)])
            .areas(Rect {
                x: content_x,
                y: qr_y,
                width: content_w,
                height: qr_h,
            });
        let qr_para_lines: Vec<Line<'_>> = qr
            .qr_lines
            .iter()
            .map(|l| Line::from(Span::styled(l.as_str(), theme.ink_primary)))
            .collect();
        frame.render_widget(Paragraph::new(qr_para_lines), left_qr);

        let meta_w = right_meta.width as usize;
        let meta_lines = vec![
            Line::from(vec![
                Span::styled("Pairing Code  ", theme.ink_muted),
                Span::styled(sanitize_terminal_text(&qr.code), theme.accent_soft),
            ]),
            Line::from(vec![
                Span::styled("Pair URI      ", theme.ink_muted),
                Span::styled(
                    truncate_end_graphemes(&qr.uri, meta_w.saturating_sub(14)),
                    theme.ink_secondary,
                ),
            ]),
            Line::from(vec![
                Span::styled("Expiry        ", theme.ink_muted),
                expiry_line.spans[0].clone(),
                expiry_line.spans[1].clone(),
            ]),
            Line::default(),
            Line::from(vec![
                Span::styled(
                    copy_label,
                    if qr.copied {
                        theme.status_synced
                    } else {
                        theme.info
                    },
                ),
                Span::raw("   "),
                Span::styled("[Enter] Continue to Library & Sync", theme.accent_soft),
            ]),
        ];
        frame.render_widget(Paragraph::new(meta_lines), right_meta);
    } else {
        let mut stacked = vec![
            Line::from(vec![
                Span::styled("Code: ", theme.ink_muted),
                Span::styled(sanitize_terminal_text(&qr.code), theme.accent_soft),
                Span::raw("  "),
                expiry_line.spans[0].clone(),
                expiry_line.spans[1].clone(),
            ]),
            Line::from(Span::styled(
                truncate_end_graphemes(&qr.uri, content_w as usize),
                theme.ink_secondary,
            )),
            Line::from(vec![
                Span::styled(copy_label, theme.info),
                Span::raw("  "),
                Span::styled("[Enter] Continue", theme.accent_soft),
            ]),
        ];
        if qr_h > stacked.len() as u16 + 2 {
            for line in &qr.qr_lines {
                stacked.push(Line::from(Span::styled(
                    truncate_end_graphemes(line, content_w as usize),
                    theme.ink_primary,
                )));
            }
        }
        frame.render_widget(
            Paragraph::new(stacked),
            Rect {
                x: content_x,
                y: qr_y,
                width: content_w,
                height: qr_h,
            },
        );
    }
}

fn render_stage_ready(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &OnboardingState,
    sync_progress: Option<&SyncLiveState>,
    bp: Breakpoint,
    theme: Theme,
) {
    let top_pad: u16 = if area.height >= 26 { 1 } else { 0 };
    let header_area = Rect {
        x: area.x,
        y: area.y + top_pad,
        width: area.width,
        height: area.height.saturating_sub(top_pad),
    };
    let header_h = render_compact_header(frame, header_area, "Device ready", theme);
    let body_y = header_area.y + header_h + 1;
    if body_y >= area.y + area.height {
        return;
    }

    let content_w = match bp {
        Breakpoint::Wide | Breakpoint::Medium => area.width.saturating_sub(6).min(78),
        Breakpoint::Narrow => area.width.saturating_sub(2),
        Breakpoint::TooSmall => return,
    };
    let content_x = area.x + area.width.saturating_sub(content_w) / 2;
    let avail_h = (area.y + area.height).saturating_sub(body_y);
    let body_rect = Rect {
        x: content_x,
        y: body_y,
        width: content_w,
        height: avail_h,
    };

    if !matches!(state.sync_status, ReadySyncStatus::Idle) {
        render_stage_ready_sync_card(frame, body_rect, state, sync_progress, bp, theme);
        return;
    }

    let max_w = content_w as usize;
    let probe_note = state
        .library_probe
        .as_ref()
        .map(LibraryRootProbe::summary_note)
        .unwrap_or_else(|| "Directory checked".to_string());

    let catalog_label = if state.catalog_seq > 0 {
        format!(
            "remote seq {} · Seed Reconciliation pending",
            state.catalog_seq
        )
    } else {
        "seq 0 · Seed Reconciliation pending".to_string()
    };

    let mut lines = vec![
        Line::from(vec![
            Span::styled(format!("{} ", glyphs::SYNCED), theme.status_synced),
            Span::styled(
                truncate_end_graphemes(
                    &format!("Device ready · {} checked", state.library_root),
                    max_w.saturating_sub(3),
                ),
                theme.ink_primary,
            ),
        ]),
        Line::default(),
        Line::from(vec![
            Span::styled("Device        ", theme.ink_muted),
            Span::styled(
                truncate_end_graphemes(
                    &format!("{} ({})", state.device_name, state.platform.as_str()),
                    max_w.saturating_sub(14),
                ),
                theme.ink_primary,
            ),
        ]),
        Line::from(vec![
            Span::styled("Library Root  ", theme.ink_muted),
            Span::styled(
                truncate_middle_graphemes(&state.library_root, max_w.saturating_sub(14)),
                theme.ink_primary,
            ),
        ]),
        Line::from(vec![
            Span::styled("Detected      ", theme.ink_muted),
            Span::styled(
                truncate_end_graphemes(&probe_note, max_w.saturating_sub(14)),
                theme.ink_secondary,
            ),
        ]),
        Line::from(vec![
            Span::styled("Catalog       ", theme.ink_muted),
            Span::styled(
                truncate_end_graphemes(&catalog_label, max_w.saturating_sub(14)),
                theme.ink_secondary,
            ),
        ]),
        Line::default(),
    ];

    let actions = [
        "[Enter] Run First Sync / Seed Reconciliation",
        "[l] Open Library (View 1)",
    ];
    for (idx, label) in actions.iter().enumerate() {
        let selected = state.ready_choice == idx;
        lines.push(Line::from(vec![
            Span::styled(
                if selected {
                    format!("{} ", glyphs::FOCUS)
                } else {
                    "  ".to_string()
                },
                if selected {
                    theme.accent
                } else {
                    theme.ink_muted
                },
            ),
            Span::styled(
                truncate_end_graphemes(label, max_w.saturating_sub(2)),
                if selected {
                    theme.accent_soft
                } else {
                    theme.ink_primary
                },
            ),
        ]));
    }

    if let Some(note) = &state.inline_error {
        lines.push(Line::default());
        lines.push(Line::from(vec![
            Span::styled(format!("{} ", glyphs::WARN), theme.status_warning),
            Span::styled(
                truncate_end_graphemes(&sanitize_terminal_text(note), max_w.saturating_sub(3)),
                theme.status_warning,
            ),
        ]));
    }

    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), body_rect);
}

fn render_stage_ready_sync_card(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &OnboardingState,
    sync_progress: Option<&SyncLiveState>,
    bp: Breakpoint,
    theme: Theme,
) {
    let title = match &state.sync_status {
        ReadySyncStatus::Planning | ReadySyncStatus::Syncing => " FIRST-RUN SYNC ",
        ReadySyncStatus::Done(_) => " SYNC COMPLETE ",
        ReadySyncStatus::Error(_) => " SYNC INTERRUPTED ",
        ReadySyncStatus::Idle => " FIRST-RUN SYNC ",
    };
    let (border_type, border_style) = theme.pane_border(true);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Span::styled(title, theme.accent));

    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let max_w = inner.width as usize;
    let compact = bp == Breakpoint::Narrow || inner.height < 14;
    let now = Instant::now();
    let mut lines = if let Some(progress) = sync_progress {
        progress.render_status_card_lines(max_w, compact, now, theme)
    } else {
        vec![Line::from(vec![
            Span::styled(format!("{} ", glyphs::SYNCING), theme.info),
            Span::styled("Synchronizing Catalog & Library Root…", theme.info),
        ])]
    };

    lines.push(Line::default());
    match &state.sync_status {
        ReadySyncStatus::Planning | ReadySyncStatus::Syncing => {
            lines.push(Line::from(vec![
                Span::styled(format!("{} ", glyphs::FOCUS), theme.accent),
                Span::styled("[b] Run in Background & Open Library", theme.accent_soft),
                Span::styled("   ", theme.ink_muted),
                Span::styled("[q] Cancel & Quit", theme.ink_secondary),
            ]));
        }
        ReadySyncStatus::Done(msg) => {
            let clean_msg = truncate_end_graphemes(&sanitize_terminal_text(msg), max_w);
            if sync_progress.is_none() {
                lines.push(Line::from(Span::styled(clean_msg, theme.status_synced)));
            }
            let probe_summary = state
                .library_probe
                .as_ref()
                .map(LibraryRootProbe::summary_note)
                .unwrap_or_else(|| format!("Catalog seq {}", state.catalog_seq));
            lines.push(Line::from(Span::styled(
                truncate_end_graphemes(
                    &format!("Catalog seq {} · {}", state.catalog_seq, probe_summary),
                    max_w,
                ),
                theme.ink_secondary,
            )));
            lines.push(Line::default());
            lines.push(Line::from(vec![
                Span::styled(format!("{} ", glyphs::FOCUS), theme.accent),
                Span::styled("[Enter] Open Library (View 1)", theme.accent_soft),
            ]));
        }
        ReadySyncStatus::Error(err) => {
            if sync_progress.is_none() {
                lines.push(Line::from(vec![
                    Span::styled(format!("{} ", glyphs::ERR), theme.status_error),
                    Span::styled(
                        truncate_end_graphemes(
                            &sanitize_terminal_text(err),
                            max_w.saturating_sub(3),
                        ),
                        theme.status_error,
                    ),
                ]));
            }
            lines.push(Line::from(Span::styled(
                truncate_end_graphemes(
                    "Any tracks already scanned to local Catalog are preserved.",
                    max_w,
                ),
                theme.ink_muted,
            )));
            lines.push(Line::default());
            lines.push(Line::from(vec![
                Span::styled(format!("{} ", glyphs::FOCUS), theme.accent),
                Span::styled("[Enter] Retry Sync", theme.accent_soft),
                Span::styled("   ", theme.ink_muted),
                Span::styled("[l] Open Library anyway", theme.ink_primary),
            ]));
        }
        ReadySyncStatus::Idle => {}
    }

    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

pub(super) fn render_seed_reconcile_modal(
    frame: &mut Frame<'_>,
    area: Rect,
    summary: &SeedReconcileSummary,
    confirm_focused: bool,
    theme: Theme,
) {
    let popup_w = area.width.saturating_sub(4).clamp(36, 72);
    let popup_h = area.height.saturating_sub(4).clamp(12, 22);
    let popup = centered_rect(area, popup_w, popup_h);
    frame.render_widget(Clear, popup);

    let (border_type, border_style) = theme.pane_border(true);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Span::styled(
            " Confirm Seed Reconciliation (ADR-0009) ",
            theme.status_warning,
        ));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let mut lines = vec![
        Line::from(Span::styled(
            format!(
                "Catalog seq {} matches existing Library Root files:",
                summary.catalog_seq
            ),
            theme.ink_primary,
        )),
        Line::default(),
        Line::from(format!(
            "  Matched Tracks (zero download):  {}",
            summary.matched_tracks
        )),
        Line::from(format!(
            "  Playlist Membership alignments:  +{} / -{}",
            summary.membership_additions, summary.membership_removals
        )),
        Line::from(format!(
            "  Canonical Filename alignments:   {}",
            summary.filename_alignments
        )),
        Line::from(format!(
            "  Embedded tag alignments:         {}",
            summary.tag_alignments
        )),
        Line::from(vec![
            Span::styled("  Tombstoned -> .lomus/trash/:     ", theme.status_warning),
            Span::styled(summary.tombstoned_files.to_string(), theme.status_warning),
        ]),
        Line::from(format!(
            "  Unknown files (untouched):       {}",
            summary.unknown_files
        )),
    ];

    for path in summary.tombstoned_paths.iter().take(2) {
        lines.push(Line::from(Span::styled(
            truncate_middle_graphemes(&format!("    trash: {path}"), inner.width as usize),
            theme.ink_muted,
        )));
    }

    lines.push(Line::default());
    let cancel_style = if !confirm_focused {
        theme.focused_row
    } else {
        theme.ink_secondary
    };
    let apply_style = if confirm_focused {
        theme.focused_row
    } else {
        theme.status_warning
    };
    lines.push(Line::from(vec![
        Span::styled(" [Cancel] ", cancel_style),
        Span::raw("   "),
        Span::styled(" [Apply Reconciliation] ", apply_style),
    ]));

    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

pub(super) fn render_cancel_sync_modal(
    frame: &mut Frame<'_>,
    area: Rect,
    active_phase: Option<&str>,
    confirm_focused: bool,
    theme: Theme,
) {
    let popup_w = area.width.saturating_sub(4).clamp(36, 62);
    let popup_h = area.height.saturating_sub(4).clamp(8, 11);
    let popup = centered_rect(area, popup_w, popup_h);
    frame.render_widget(Clear, popup);

    let (border_type, border_style) = theme.pane_border(true);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(border_style)
        .padding(Padding::horizontal(1))
        .title(Span::styled(" Sync in Progress ", theme.status_warning));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let phase_text = active_phase.unwrap_or("Synchronizing Catalog & Library Root");
    let lines = vec![
        Line::from(Span::styled(
            truncate_end_graphemes(&format!("Active phase: {phase_text}"), inner.width as usize),
            theme.ink_primary,
        )),
        Line::from(Span::styled(
            "Cancel cleanly after the current file/transfer and quit?",
            theme.ink_secondary,
        )),
        Line::default(),
        Line::from(vec![
            Span::styled(
                " [Keep Syncing] ",
                if !confirm_focused {
                    theme.focused_row
                } else {
                    theme.ink_secondary
                },
            ),
            Span::raw("   "),
            Span::styled(
                " [Cancel & Quit] ",
                if confirm_focused {
                    theme.focused_row
                } else {
                    theme.status_warning
                },
            ),
        ]),
    ];

    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn render_onboarding_footer(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &OnboardingState,
    mode: &InputMode,
    bp: Breakpoint,
    theme: Theme,
) {
    let show_mode_pill = state.stage == OnboardingStage::Form || !matches!(mode, InputMode::Browse);
    let pill = if show_mode_pill {
        format!(" {} ", mode.footer_pill())
    } else {
        String::new()
    };
    let (hints, right) = match state.stage {
        OnboardingStage::Welcome => {
            let h = if bp == Breakpoint::Narrow {
                "1–2 select · Enter continue"
            } else {
                "1–2 / ↑↓ select · Enter continue · q quit"
            };
            let r = if state.replayed_from_initialized {
                "l Library · ? Help"
            } else {
                "? Help"
            };
            (h, r)
        }
        OnboardingStage::Form => match mode {
            InputMode::OnboardingEdit(_) => (
                "Type value · Tab Next · Ctrl+R Show · Ctrl+O Browse",
                "Esc Done",
            ),
            _ => (
                "Tab/j/k Move · Enter Edit/Connect · v Show · b Browse",
                "Esc Back",
            ),
        },
        OnboardingStage::PostInitGate => ("↑↓ select · Enter confirm · c copy URI", "Esc Back"),
        OnboardingStage::DeviceReady => match state.sync_status {
            ReadySyncStatus::Planning | ReadySyncStatus::Syncing => {
                ("b Run in Background & Open Library · ? Help", "q Cancel")
            }
            ReadySyncStatus::Done(_) => ("Enter Open Library · l Library · ? Help", "q Quit"),
            ReadySyncStatus::Error(_) => ("Enter Retry Sync · l Open Library · ? Help", "q Quit"),
            ReadySyncStatus::Idle => ("Enter Seed Reconciliation · l Open Library", "q Quit"),
        },
    };

    let right_str = format!(" {right} ");
    let pill_gap = if pill.is_empty() { 1 } else { 2 };
    let reserved = display_width(&pill) + display_width(&right_str) + pill_gap;
    let center_budget = (area.width as usize).saturating_sub(reserved);
    let center = truncate_end_graphemes(hints, center_budget);
    let center_pad = center_budget.saturating_sub(display_width(&center));

    let mut spans = Vec::new();
    if !pill.is_empty() {
        spans.push(Span::styled(pill, theme.batch_badge));
        spans.push(Span::raw(" "));
    } else {
        spans.push(Span::raw(" "));
    }
    spans.push(Span::styled(center, theme.ink_muted));
    spans.push(Span::raw(" ".repeat(center_pad)));
    spans.push(Span::styled(right_str, theme.keycap));
    let line = Line::from(spans);
    frame.render_widget(Paragraph::new(line), area);
}
