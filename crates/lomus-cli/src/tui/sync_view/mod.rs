mod panels;
mod render;

pub use render::{SyncViewRenderCtx, render_sync_view};

use super::state::{HygieneTab, LibraryData};
use super::text::truncate_middle_graphemes;
use chrono::{DateTime, Utc};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use lomus_core::{
    DeviceInfo, DiscoverySource, HygieneSummary, PendingFsOp, PendingFsOpPayload, SyncMode,
};
use std::collections::HashMap;
use std::net::SocketAddr;
use uuid::Uuid;

/// Cached fleet telemetry fetched asynchronously from `CatalogRemote` + `DeviceDiscovery`.
#[derive(Debug, Clone)]
pub struct FleetSnapshot {
    pub devices: Vec<DeviceInfo>,
    pub current_seq: Option<i64>,
    pub lan_devices: HashMap<Uuid, DiscoverySource>,
    pub fetched_at: DateTime<Utc>,
}

/// Non-blocking refresh state for View `2` fleet telemetry.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum FleetRefreshState {
    #[default]
    Idle,
    Loading,
    Error(String),
}

/// Connection metadata returned when the embedded LAN P2P server starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanServeMeta {
    pub local_addr: SocketAddr,
    pub fingerprint: String,
}

/// Live state of the embedded HTTPS + mDNS LAN P2P server toggled with `L`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum LanServeStatus {
    #[default]
    Stopped,
    Starting,
    Active(LanServeMeta),
    Stopping,
}

impl LanServeStatus {
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Active(_))
    }

    pub fn is_transitioning(&self) -> bool {
        matches!(self, Self::Starting | Self::Stopping)
    }

    pub fn port(&self) -> Option<u16> {
        match self {
            Self::Active(meta) => Some(meta.local_addr.port()),
            _ => None,
        }
    }

    pub fn short_fingerprint(&self) -> Option<&str> {
        match self {
            Self::Active(meta) => {
                let end = meta
                    .fingerprint
                    .char_indices()
                    .nth(12)
                    .map_or(meta.fingerprint.len(), |(idx, _)| idx);
                Some(&meta.fingerprint[..end])
            }
            _ => None,
        }
    }
}

/// Focusable region inside View `2` (`Sync & LAN Serve`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SyncViewFocus {
    #[default]
    Controls,
    JumpLinks,
    PendingFsOps,
}

/// Actionable hygiene jump link displayed in View `2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HygieneJumpTarget {
    SyncConflicts,
    Duplicates,
    MissingCoreTags,
    IncompleteMetadata,
}

impl HygieneJumpTarget {
    pub const ALL: [Self; 4] = [
        Self::SyncConflicts,
        Self::Duplicates,
        Self::MissingCoreTags,
        Self::IncompleteMetadata,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::SyncConflicts => "Sync Conflicts",
            Self::Duplicates => "Duplicates",
            Self::MissingCoreTags => "Missing Core Tags",
            Self::IncompleteMetadata => "Incomplete Metadata",
        }
    }

    pub fn count(self, summary: &HygieneSummary) -> usize {
        match self {
            Self::SyncConflicts => summary.unresolved_conflicts.len(),
            Self::Duplicates => summary.duplicate_groups.len(),
            Self::MissingCoreTags => summary.missing_tags.missing_core_tags.len(),
            Self::IncompleteMetadata => summary.missing_tags.incomplete_metadata.len(),
        }
    }

    pub fn hygiene_tab(self) -> HygieneTab {
        match self {
            Self::SyncConflicts => HygieneTab::Conflicts,
            Self::Duplicates => HygieneTab::Duplicates,
            Self::MissingCoreTags | Self::IncompleteMetadata => HygieneTab::MissingTags,
        }
    }
}

/// Side-effect intent returned by [`SyncViewWorkflow::handle_browse_key`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncViewAction {
    None,
    PersistSyncMode(SyncMode),
    RefreshFleet,
    ToggleLanServe,
    JumpToHygiene(HygieneTab),
}

/// Derived LAN reachability badge state for a single fleet **Device** card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceLanStatus {
    Serving(SocketAddr),
    Mdns,
    Tailscale,
    Static,
    OfflineR2Ready,
}

/// Aggregated health verdict shown in View `2`'s top banner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FleetIssueSummary {
    pub catalog_seq: i64,
    pub total_issues: usize,
    pub lagging_devices: Vec<(String, i64)>,
    pub conflicts_count: usize,
    pub pending_fs_ops_count: usize,
}

/// Self-contained workflow state, key handling, and selectors for View `2` (`Sync & LAN Serve`).
#[derive(Debug, Clone, Default)]
pub struct SyncViewWorkflow {
    pub fleet: Option<FleetSnapshot>,
    pub refresh_state: FleetRefreshState,
    pub serve_status: LanServeStatus,
    pub focus: SyncViewFocus,
    pub selected_jump: usize,
    pub fs_ops_expanded: bool,
    pub fs_ops_scroll: usize,
}

impl SyncViewWorkflow {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn begin_refresh(&mut self) {
        self.refresh_state = FleetRefreshState::Loading;
    }

    pub fn apply_refresh_result(&mut self, result: Result<FleetSnapshot, String>) {
        match result {
            Ok(snapshot) => {
                self.fleet = Some(snapshot);
                self.refresh_state = FleetRefreshState::Idle;
            }
            Err(err) => {
                self.refresh_state = FleetRefreshState::Error(err);
            }
        }
    }

    pub fn handle_browse_key(
        &mut self,
        key: KeyEvent,
        current_mode: SyncMode,
        pending_ops_len: usize,
    ) -> SyncViewAction {
        let is_repeat = key.kind == KeyEventKind::Repeat;
        match key.code {
            KeyCode::Tab if !is_repeat => {
                self.focus = match self.focus {
                    SyncViewFocus::Controls => SyncViewFocus::JumpLinks,
                    SyncViewFocus::JumpLinks => SyncViewFocus::PendingFsOps,
                    SyncViewFocus::PendingFsOps => SyncViewFocus::Controls,
                };
                SyncViewAction::None
            }
            KeyCode::BackTab if !is_repeat => {
                self.focus = match self.focus {
                    SyncViewFocus::Controls => SyncViewFocus::PendingFsOps,
                    SyncViewFocus::JumpLinks => SyncViewFocus::Controls,
                    SyncViewFocus::PendingFsOps => SyncViewFocus::JumpLinks,
                };
                SyncViewAction::None
            }
            KeyCode::Char('m') if !is_repeat => {
                SyncViewAction::PersistSyncMode(next_sync_mode(current_mode))
            }
            KeyCode::Char('L') if !is_repeat => SyncViewAction::ToggleLanServe,
            KeyCode::Char('r') if !is_repeat => SyncViewAction::RefreshFleet,
            KeyCode::Left | KeyCode::Char('h') if self.focus == SyncViewFocus::Controls => {
                SyncViewAction::PersistSyncMode(prev_sync_mode(current_mode))
            }
            KeyCode::Right | KeyCode::Char('l') if self.focus == SyncViewFocus::Controls => {
                SyncViewAction::PersistSyncMode(next_sync_mode(current_mode))
            }
            KeyCode::Down | KeyCode::Char('j') => match self.focus {
                SyncViewFocus::Controls => {
                    self.focus = SyncViewFocus::JumpLinks;
                    self.selected_jump = 0;
                    SyncViewAction::None
                }
                SyncViewFocus::JumpLinks => {
                    if self.selected_jump + 1 < HygieneJumpTarget::ALL.len() {
                        self.selected_jump += 1;
                    } else {
                        self.focus = SyncViewFocus::PendingFsOps;
                    }
                    SyncViewAction::None
                }
                SyncViewFocus::PendingFsOps => {
                    if self.fs_ops_expanded && self.fs_ops_scroll + 1 < pending_ops_len {
                        self.fs_ops_scroll += 1;
                    }
                    SyncViewAction::None
                }
            },
            KeyCode::Up | KeyCode::Char('k') => match self.focus {
                SyncViewFocus::Controls => SyncViewAction::None,
                SyncViewFocus::JumpLinks => {
                    if self.selected_jump > 0 {
                        self.selected_jump -= 1;
                    } else {
                        self.focus = SyncViewFocus::Controls;
                    }
                    SyncViewAction::None
                }
                SyncViewFocus::PendingFsOps => {
                    if self.fs_ops_expanded && self.fs_ops_scroll > 0 {
                        self.fs_ops_scroll -= 1;
                    } else {
                        self.focus = SyncViewFocus::JumpLinks;
                        self.selected_jump = HygieneJumpTarget::ALL.len().saturating_sub(1);
                    }
                    SyncViewAction::None
                }
            },
            KeyCode::Enter | KeyCode::Char(' ') if !is_repeat => match self.focus {
                SyncViewFocus::Controls => {
                    SyncViewAction::PersistSyncMode(next_sync_mode(current_mode))
                }
                SyncViewFocus::JumpLinks => {
                    let target = HygieneJumpTarget::ALL
                        .get(self.selected_jump)
                        .copied()
                        .unwrap_or(HygieneJumpTarget::SyncConflicts);
                    SyncViewAction::JumpToHygiene(target.hygiene_tab())
                }
                SyncViewFocus::PendingFsOps => {
                    self.fs_ops_expanded = !self.fs_ops_expanded;
                    if !self.fs_ops_expanded {
                        self.fs_ops_scroll = 0;
                    }
                    SyncViewAction::None
                }
            },
            _ => SyncViewAction::None,
        }
    }

    pub fn catalog_seq(&self, data: &LibraryData) -> i64 {
        if let Some(fleet) = &self.fleet {
            if let Some(seq) = fleet.current_seq {
                return seq;
            }
            let max_dev = fleet
                .devices
                .iter()
                .map(|d| d.last_pulled_seq)
                .max()
                .unwrap_or(0);
            return max_dev.max(data.last_pulled_seq);
        }
        data.last_pulled_seq
    }

    pub fn issue_summary(&self, data: &LibraryData) -> FleetIssueSummary {
        let catalog_seq = self.catalog_seq(data);
        let mut lagging_devices = Vec::new();
        if let Some(fleet) = &self.fleet {
            for dev in &fleet.devices {
                let lag = catalog_seq.saturating_sub(dev.last_pulled_seq);
                if lag > 0 {
                    lagging_devices.push((dev.name.clone(), lag));
                }
            }
        }
        let conflicts_count = data.hygiene_summary.unresolved_conflicts.len();
        let pending_fs_ops_count = data.pending_fs_ops_count.max(data.pending_fs_ops.len());
        let total_issues = lagging_devices.len() + conflicts_count + pending_fs_ops_count;
        FleetIssueSummary {
            catalog_seq,
            total_issues,
            lagging_devices,
            conflicts_count,
            pending_fs_ops_count,
        }
    }

    pub fn device_lan_status(
        &self,
        dev: &DeviceInfo,
        self_device_id: Option<Uuid>,
    ) -> DeviceLanStatus {
        if Some(dev.device_id) == self_device_id
            && let LanServeStatus::Active(meta) = &self.serve_status
        {
            return DeviceLanStatus::Serving(meta.local_addr);
        }
        if let Some(fleet) = &self.fleet
            && let Some(source) = fleet.lan_devices.get(&dev.device_id)
        {
            return match source {
                DiscoverySource::Mdns => DeviceLanStatus::Mdns,
                DiscoverySource::Tailscale => DeviceLanStatus::Tailscale,
                DiscoverySource::Static => DeviceLanStatus::Static,
            };
        }
        DeviceLanStatus::OfflineR2Ready
    }
}

pub fn next_sync_mode(mode: SyncMode) -> SyncMode {
    match mode {
        SyncMode::Auto => SyncMode::LocalOnly,
        SyncMode::LocalOnly => SyncMode::CloudOnly,
        SyncMode::CloudOnly => SyncMode::Auto,
    }
}

pub fn prev_sync_mode(mode: SyncMode) -> SyncMode {
    match mode {
        SyncMode::Auto => SyncMode::CloudOnly,
        SyncMode::LocalOnly => SyncMode::Auto,
        SyncMode::CloudOnly => SyncMode::LocalOnly,
    }
}

pub fn sync_mode_label(mode: SyncMode) -> &'static str {
    match mode {
        SyncMode::Auto => "Auto",
        SyncMode::LocalOnly => "Local-Only",
        SyncMode::CloudOnly => "Cloud-Only",
    }
}

pub fn sync_mode_consequence(mode: SyncMode) -> &'static str {
    match mode {
        SyncMode::Auto => {
            "Prefer direct LAN transfer; fall back to cloud storage when Devices are offline."
        }
        SyncMode::LocalOnly => "Direct LAN only; skip cloud storage uploads and downloads.",
        SyncMode::CloudOnly => {
            "Skip LAN discovery; upload and download files via cloud storage only."
        }
    }
}

pub fn format_relative_age(ts: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let secs = now.signed_duration_since(ts).num_seconds().max(0);
    if secs < 10 {
        "just now".to_string()
    } else if secs < 60 {
        format!("{secs}s ago")
    } else if secs < 3600 {
        format!("{}m ago", secs / 60)
    } else if secs < 86_400 {
        format!("{}h ago", secs / 3600)
    } else {
        format!("{}d ago", secs / 86_400)
    }
}

pub fn format_bytes_short(bytes: i64) -> String {
    if bytes <= 0 {
        return "0 B".to_string();
    }
    let b = bytes as f64;
    if b < 1024.0 {
        format!("{bytes} B")
    } else if b < 1024.0 * 1024.0 {
        format!("{:.1} KB", b / 1024.0)
    } else if b < 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} MB", b / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", b / (1024.0 * 1024.0 * 1024.0))
    }
}

pub fn format_pending_fs_op_path_truncated(op: &PendingFsOp, budget: usize) -> String {
    match &op.payload {
        PendingFsOpPayload::WriteTags { relative_path, .. }
        | PendingFsOpPayload::DeleteFile { relative_path } => {
            truncate_middle_graphemes(relative_path, budget)
        }
        PendingFsOpPayload::MoveToTrash {
            from_relative_path, ..
        } => truncate_middle_graphemes(from_relative_path, budget),
        PendingFsOpPayload::RenameFile {
            from_relative_path,
            to_relative_path,
            ..
        } => {
            let side = budget.saturating_sub(3) / 2;
            format!(
                "{} → {}",
                truncate_middle_graphemes(from_relative_path, side.max(8)),
                truncate_middle_graphemes(to_relative_path, side.max(8))
            )
        }
        PendingFsOpPayload::RenameDir { from_name, to_name } => {
            let side = budget.saturating_sub(5) / 2;
            format!(
                "{}/ → {}/",
                truncate_middle_graphemes(from_name, side.max(6)),
                truncate_middle_graphemes(to_name, side.max(6))
            )
        }
    }
}
