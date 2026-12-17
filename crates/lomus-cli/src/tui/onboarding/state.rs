use super::super::state::{OnboardingFieldEditState, OnboardingFormField, TextInput};
use super::super::text::sanitize_terminal_text;
use super::super::theme::glyphs;
use super::super::wordmark::WORDMARK_ANIM_MS;
use chrono::{DateTime, Utc};
use lomus_core::is_supported_audio_file;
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
    Syncing,
    Done(String),
    Error(String),
}

/// Full onboarding state owned by [`super::OnboardingWorkflow`] while onboarding is active.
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
            || matches!(self.sync_status, ReadySyncStatus::Syncing)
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
