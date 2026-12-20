mod modals;
mod panels;
mod render;

pub use panels::{TrashPaneCtx, render_trash_pane};
pub use render::{DevicesViewRenderCtx, render_devices_modal, render_devices_view};

use super::onboarding::MintedPairQr;
use super::state::{LibraryData, ModalKind};
use super::sync_view::FleetSnapshot;
use chrono::{DateTime, Utc};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use lomus_core::{DeviceInfo, LocalTrashEntry, SyncCancelToken, TRASH_RETENTION_DAYS};
use uuid::Uuid;

/// Active `.lomus/trash/` operation rendered in the View `4` status banner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrashBusyAction {
    Restore,
    Purge,
}

/// Focusable pane inside View `4` (`Devices & Trash`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DevicesFocus {
    #[default]
    Devices,
    Trash,
}

impl DevicesFocus {
    pub fn toggle(self) -> Self {
        match self {
            Self::Devices => Self::Trash,
            Self::Trash => Self::Devices,
        }
    }
}

/// Live state of the `[p] Pair New Device` QR modal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairQrModalState {
    Minting,
    Ready(MintedPairQr),
    Error(String),
}

/// Derived display row for a `<Library Root>/.lomus/trash/` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashEntryView {
    pub track_id: Uuid,
    pub canonical_filename: String,
    pub original_playlist: String,
    pub original_playlist_exists: bool,
    pub trashed_at: DateTime<Utc>,
    pub days_remaining: i64,
    pub byte_size: i64,
    pub trash_relative_path: String,
}

/// Effect/command emitted by View `4` key handlers for the root router to dispatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DevicesViewAction {
    None,
    MintPairingCode,
    CopyPairingUri(String),
    RevokeDevice {
        device_id: Uuid,
        device_name: String,
    },
    StartSeedReconcile,
    CancelSeedReconcile,
    RefreshFleet,
    RestoreTrash {
        track_id: Uuid,
        target_playlist_ids: Vec<Uuid>,
        label: String,
    },
    PurgeTrash {
        track_id: Uuid,
        label: String,
    },
    OpenModal(ModalKind),
    CloseModal,
    Status(String),
}

/// State and key/modal logic for View `4` (`Devices & Trash`).
#[derive(Debug, Clone, Default)]
pub struct DevicesViewWorkflow {
    pub focus: DevicesFocus,
    pub device_cursor: usize,
    pub trash_cursor: usize,
    pub pair_qr: Option<PairQrModalState>,
    pub seed_scanning: bool,
    pub seed_request_id: Option<u64>,
    pub seed_cancel: Option<SyncCancelToken>,
    pub revoking_device_id: Option<Uuid>,
    pub trash_busy_track: Option<Uuid>,
    pub trash_busy_action: Option<TrashBusyAction>,
    pub last_error: Option<String>,
    pub last_notice: Option<String>,
    pub pending_pair_request_id: Option<u64>,
}

impl DevicesViewWorkflow {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_busy(&self) -> bool {
        self.seed_scanning
            || self.revoking_device_id.is_some()
            || self.trash_busy_track.is_some()
            || matches!(self.pair_qr, Some(PairQrModalState::Minting))
    }

    pub fn has_live_pair_qr(&self) -> bool {
        matches!(self.pair_qr, Some(PairQrModalState::Ready(_)))
    }

    pub fn is_pair_qr_error(&self) -> bool {
        matches!(self.pair_qr, Some(PairQrModalState::Error(_)))
    }

    pub fn begin_seed_scan(&mut self, request_id: u64, cancel: SyncCancelToken) {
        self.seed_scanning = true;
        self.seed_request_id = Some(request_id);
        self.seed_cancel = Some(cancel);
        self.last_error = None;
        self.last_notice = None;
    }

    pub fn cancel_seed_scan(&mut self) -> Option<String> {
        if !self.seed_scanning {
            return None;
        }
        if let Some(cancel) = self.seed_cancel.take() {
            cancel.cancel();
        }
        self.seed_scanning = false;
        self.seed_request_id = None;
        let msg = "Match Local Files scan cancelled.".to_string();
        self.last_notice = Some(msg.clone());
        Some(msg)
    }

    pub fn take_seed_scan_if_current(&mut self, request_id: u64) -> bool {
        if self.seed_request_id != Some(request_id) {
            return false;
        }
        self.seed_scanning = false;
        self.seed_request_id = None;
        self.seed_cancel = None;
        true
    }

    pub fn on_seed_scan_failed(&mut self, err: &str) -> String {
        let msg = format!("Match Local Files scan failed: {err}");
        self.last_error = Some(msg.clone());
        msg
    }

    pub fn start_pair_mint_with_id(&mut self, request_id: u64) {
        self.pending_pair_request_id = Some(request_id);
        self.pair_qr = Some(PairQrModalState::Minting);
        self.last_error = None;
    }

    pub fn on_pair_code_minted(&mut self, request_id: u64, result: Result<MintedPairQr, String>) {
        if self.pending_pair_request_id != Some(request_id) {
            return;
        }
        self.pending_pair_request_id = None;
        match result {
            Ok(qr) => {
                self.pair_qr = Some(PairQrModalState::Ready(qr));
                self.last_error = None;
            }
            Err(err) => {
                self.pair_qr = Some(PairQrModalState::Error(err.clone()));
                self.last_error = Some(format!("Pairing code mint failed: {err}"));
            }
        }
    }

    pub fn mark_pair_uri_copied(&mut self) {
        if let Some(PairQrModalState::Ready(ref mut qr)) = self.pair_qr {
            qr.copied = true;
        }
    }

    pub fn close_pair_modal(&mut self) {
        self.pair_qr = None;
        self.pending_pair_request_id = None;
    }

    pub fn on_revoke_started(&mut self, device_id: Uuid) {
        self.revoking_device_id = Some(device_id);
        self.last_error = None;
        self.last_notice = None;
    }

    pub fn on_revoke_finished(
        &mut self,
        device_name: &str,
        result: Result<lomus_core::RevokeDeviceResponse, String>,
    ) -> String {
        self.revoking_device_id = None;
        match result {
            Ok(resp) => {
                let msg = format!(
                    "Revoked {device_name} (cleaned {} pending file(s), {} cloud file(s)).",
                    resp.cleaned_blob_deliveries, resp.cleaned_r2_objects
                );
                self.last_error = None;
                self.last_notice = Some(msg.clone());
                msg
            }
            Err(err) => {
                let msg = format!("Failed to revoke {device_name}: {err}");
                self.last_error = Some(msg.clone());
                msg
            }
        }
    }

    pub fn on_restore_started(&mut self, track_id: Uuid) {
        self.trash_busy_track = Some(track_id);
        self.trash_busy_action = Some(TrashBusyAction::Restore);
        self.last_error = None;
        self.last_notice = None;
    }

    pub fn on_restore_finished(
        &mut self,
        label: &str,
        result: Result<Vec<String>, String>,
    ) -> (bool, String) {
        self.trash_busy_track = None;
        self.trash_busy_action = None;
        match result {
            Ok(warnings) => {
                let msg = if warnings.is_empty() {
                    format!("Restored {label} from .lomus/trash/.")
                } else {
                    format!("Restored {label} with warning: {}", warnings.join(" · "))
                };
                self.last_error = None;
                self.last_notice = Some(msg.clone());
                (true, msg)
            }
            Err(err) => {
                let msg = format!("Failed to restore {label}: {err}");
                self.last_error = Some(msg.clone());
                (false, msg)
            }
        }
    }

    pub fn on_purge_started(&mut self, track_id: Uuid) {
        self.trash_busy_track = Some(track_id);
        self.trash_busy_action = Some(TrashBusyAction::Purge);
        self.last_error = None;
        self.last_notice = None;
    }

    pub fn on_purge_finished(
        &mut self,
        label: &str,
        result: Result<bool, String>,
    ) -> (bool, String) {
        self.trash_busy_track = None;
        self.trash_busy_action = None;
        match result {
            Ok(true) => {
                let msg = format!("Deleted {label} permanently from .lomus/trash/.");
                self.last_error = None;
                self.last_notice = Some(msg.clone());
                (true, msg)
            }
            Ok(false) => {
                let msg = format!("{label} was already removed from .lomus/trash/.");
                self.last_error = None;
                self.last_notice = Some(msg.clone());
                (true, msg)
            }
            Err(err) => {
                let msg = format!("Failed to delete {label}: {err}");
                self.last_error = Some(msg.clone());
                (false, msg)
            }
        }
    }

    pub fn clamp_cursors(&mut self, device_len: usize, trash_len: usize) {
        self.device_cursor = if device_len == 0 {
            0
        } else {
            self.device_cursor.min(device_len - 1)
        };
        self.trash_cursor = if trash_len == 0 {
            0
        } else {
            self.trash_cursor.min(trash_len - 1)
        };
    }

    pub fn selected_device<'a>(&self, fleet: Option<&'a FleetSnapshot>) -> Option<&'a DeviceInfo> {
        let devices = &fleet?.devices;
        devices.get(self.device_cursor)
    }

    pub fn handle_key(
        &mut self,
        key: KeyEvent,
        fleet: Option<&FleetSnapshot>,
        data: &LibraryData,
        now_utc: DateTime<Utc>,
    ) -> DevicesViewAction {
        if key.kind == KeyEventKind::Release {
            return DevicesViewAction::None;
        }
        let is_repeat = key.kind == KeyEventKind::Repeat;
        let device_len = fleet.map_or(0, |f| f.devices.len());
        let trash_len = build_trash_views(data, now_utc).len();
        self.clamp_cursors(device_len, trash_len);

        match key.code {
            KeyCode::Esc if !is_repeat && self.seed_scanning => {
                DevicesViewAction::CancelSeedReconcile
            }
            KeyCode::Tab
            | KeyCode::BackTab
            | KeyCode::Left
            | KeyCode::Right
            | KeyCode::Char('h')
            | KeyCode::Char('l')
            | KeyCode::Char('[')
            | KeyCode::Char(']') => {
                self.focus = self.focus.toggle();
                DevicesViewAction::None
            }
            KeyCode::Char('p') if !is_repeat => DevicesViewAction::MintPairingCode,
            KeyCode::Char('f') if !is_repeat => DevicesViewAction::RefreshFleet,
            KeyCode::Char('R') if !is_repeat => {
                if self.seed_scanning {
                    DevicesViewAction::Status(
                        "Match Local Files scan already in progress.".to_string(),
                    )
                } else {
                    self.last_error = None;
                    DevicesViewAction::StartSeedReconcile
                }
            }
            _ if self.focus == DevicesFocus::Trash => self.handle_trash_key(key, data, now_utc),
            KeyCode::Char('j') | KeyCode::Down => {
                if device_len > 0 {
                    self.device_cursor = (self.device_cursor + 1).min(device_len - 1);
                }
                DevicesViewAction::None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.device_cursor = self.device_cursor.saturating_sub(1);
                DevicesViewAction::None
            }
            KeyCode::Char('g') | KeyCode::Home => {
                self.device_cursor = 0;
                DevicesViewAction::None
            }
            KeyCode::Char('G') | KeyCode::End => {
                self.device_cursor = device_len.saturating_sub(1);
                DevicesViewAction::None
            }
            KeyCode::Char('x') if !is_repeat => {
                let Some(dev) = self.selected_device(fleet) else {
                    return DevicesViewAction::Status("No Device selected to revoke.".to_string());
                };
                if data.device_id == Some(dev.device_id) {
                    let msg = "Cannot revoke this Device — use another paired Device to revoke it."
                        .to_string();
                    self.last_error = Some(msg.clone());
                    return DevicesViewAction::Status(msg);
                }
                DevicesViewAction::OpenModal(ModalKind::ConfirmRevokeDevice {
                    device_id: dev.device_id,
                    device_name: dev.name.clone(),
                    platform: dev.platform.clone(),
                    confirm_focused: false,
                })
            }
            _ => DevicesViewAction::None,
        }
    }

    /// Handles navigation, restore (`r`), and purge (`D`) keys for the shared Trash pane.
    ///
    /// Used by both View `4` (`Devices & Trash`) and View `3` (`Hygiene` -> `Trash` sub-tab)
    /// so Trash cursor, busy state, error state, and modal flows remain identical.
    pub(crate) fn handle_trash_key(
        &mut self,
        key: KeyEvent,
        data: &LibraryData,
        now_utc: DateTime<Utc>,
    ) -> DevicesViewAction {
        if key.kind == KeyEventKind::Release {
            return DevicesViewAction::None;
        }
        let is_repeat = key.kind == KeyEventKind::Repeat;
        let trash = build_trash_views(data, now_utc);
        if trash.is_empty() {
            self.trash_cursor = 0;
        } else if self.trash_cursor >= trash.len() {
            self.trash_cursor = trash.len() - 1;
        }

        match key.code {
            KeyCode::Char('j') | KeyCode::Down => {
                if !trash.is_empty() {
                    self.trash_cursor = (self.trash_cursor + 1).min(trash.len() - 1);
                }
                DevicesViewAction::None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.trash_cursor = self.trash_cursor.saturating_sub(1);
                DevicesViewAction::None
            }
            KeyCode::Char('g') | KeyCode::Home => {
                self.trash_cursor = 0;
                DevicesViewAction::None
            }
            KeyCode::Char('G') | KeyCode::End => {
                self.trash_cursor = trash.len().saturating_sub(1);
                DevicesViewAction::None
            }
            KeyCode::Char('r') if !is_repeat => {
                let Some(entry) = trash.get(self.trash_cursor) else {
                    return DevicesViewAction::Status(".lomus/trash/ is empty.".to_string());
                };
                if self.trash_busy_track.is_some() {
                    return DevicesViewAction::Status(
                        "Another Trash action is in progress.".into(),
                    );
                }
                if entry.original_playlist_exists {
                    DevicesViewAction::RestoreTrash {
                        track_id: entry.track_id,
                        target_playlist_ids: Vec::new(),
                        label: entry.canonical_filename.clone(),
                    }
                } else {
                    let live_playlists = active_playlists(data);
                    if live_playlists.is_empty() {
                        let msg = "No active Playlists exist to restore this Track into — create one in Library first.".to_string();
                        self.last_error = Some(msg.clone());
                        return DevicesViewAction::Status(msg);
                    }
                    let preselected = if live_playlists.len() == 1 {
                        vec![live_playlists[0].0]
                    } else {
                        Vec::new()
                    };
                    DevicesViewAction::OpenModal(ModalKind::RestoreTrashPlaylistPicker {
                        track_id: entry.track_id,
                        filename: entry.canonical_filename.clone(),
                        original_playlist: entry.original_playlist.clone(),
                        cursor: 0,
                        selected_playlist_ids: preselected,
                        confirm_focused: true,
                    })
                }
            }
            KeyCode::Char('D') if !is_repeat => {
                let Some(entry) = trash.get(self.trash_cursor) else {
                    return DevicesViewAction::Status(".lomus/trash/ is empty.".to_string());
                };
                if self.trash_busy_track.is_some() {
                    return DevicesViewAction::Status(
                        "Another Trash action is in progress.".into(),
                    );
                }
                DevicesViewAction::OpenModal(ModalKind::ConfirmPurgeTrash {
                    track_id: entry.track_id,
                    filename: entry.canonical_filename.clone(),
                    original_playlist: entry.original_playlist.clone(),
                    byte_size: entry.byte_size,
                    confirm_focused: false,
                })
            }
            _ => DevicesViewAction::None,
        }
    }

    pub fn handle_modal_key(
        &mut self,
        modal: &mut ModalKind,
        key: KeyEvent,
        data: &LibraryData,
    ) -> DevicesViewAction {
        if key.kind == KeyEventKind::Release {
            return DevicesViewAction::None;
        }
        let is_repeat = key.kind == KeyEventKind::Repeat;

        match modal {
            ModalKind::PairDeviceQr => match key.code {
                KeyCode::Esc | KeyCode::Char('q') if !is_repeat => {
                    self.close_pair_modal();
                    DevicesViewAction::CloseModal
                }
                KeyCode::Char('c') if !is_repeat => {
                    if let Some(PairQrModalState::Ready(ref qr)) = self.pair_qr {
                        DevicesViewAction::CopyPairingUri(qr.uri.clone())
                    } else {
                        DevicesViewAction::None
                    }
                }
                KeyCode::Char('r') if !is_repeat => {
                    if matches!(self.pair_qr, Some(PairQrModalState::Error(_))) {
                        DevicesViewAction::MintPairingCode
                    } else {
                        DevicesViewAction::None
                    }
                }
                _ => DevicesViewAction::None,
            },
            ModalKind::ConfirmRevokeDevice {
                device_id,
                device_name,
                confirm_focused,
                ..
            } => handle_confirm_key(key.code, is_repeat, confirm_focused, || {
                DevicesViewAction::RevokeDevice {
                    device_id: *device_id,
                    device_name: device_name.clone(),
                }
            }),
            ModalKind::ConfirmPurgeTrash {
                track_id,
                filename,
                confirm_focused,
                ..
            } => handle_confirm_key(key.code, is_repeat, confirm_focused, || {
                DevicesViewAction::PurgeTrash {
                    track_id: *track_id,
                    label: filename.clone(),
                }
            }),
            ModalKind::RestoreTrashPlaylistPicker {
                track_id,
                filename,
                cursor,
                selected_playlist_ids,
                confirm_focused,
                ..
            } => {
                let playlists = active_playlists(data);
                if !playlists.is_empty() {
                    *cursor = (*cursor).min(playlists.len() - 1);
                }
                match key.code {
                    KeyCode::Esc if !is_repeat => DevicesViewAction::CloseModal,
                    KeyCode::Char('j') | KeyCode::Down if !playlists.is_empty() => {
                        *cursor = (*cursor + 1).min(playlists.len() - 1);
                        DevicesViewAction::None
                    }
                    KeyCode::Char('k') | KeyCode::Up => {
                        *cursor = cursor.saturating_sub(1);
                        DevicesViewAction::None
                    }
                    KeyCode::Char(' ') if !is_repeat => {
                        if let Some((pid, _)) = playlists.get(*cursor) {
                            if let Some(pos) = selected_playlist_ids.iter().position(|id| id == pid)
                            {
                                selected_playlist_ids.remove(pos);
                            } else {
                                selected_playlist_ids.push(*pid);
                            }
                        }
                        DevicesViewAction::None
                    }
                    KeyCode::Tab
                    | KeyCode::BackTab
                    | KeyCode::Left
                    | KeyCode::Right
                    | KeyCode::Char('h')
                    | KeyCode::Char('l') => {
                        *confirm_focused = !*confirm_focused;
                        DevicesViewAction::None
                    }
                    KeyCode::Enter if !is_repeat => {
                        if !*confirm_focused {
                            DevicesViewAction::CloseModal
                        } else if selected_playlist_ids.is_empty() {
                            let msg = "Select at least one Playlist with Space before restoring."
                                .to_string();
                            self.last_error = Some(msg.clone());
                            DevicesViewAction::Status(msg)
                        } else {
                            DevicesViewAction::RestoreTrash {
                                track_id: *track_id,
                                target_playlist_ids: selected_playlist_ids.clone(),
                                label: filename.clone(),
                            }
                        }
                    }
                    _ => DevicesViewAction::None,
                }
            }
            _ => DevicesViewAction::None,
        }
    }
}

/// Shared keyboard handler for destructive two-button confirmation modals.
fn handle_confirm_key(
    code: KeyCode,
    is_repeat: bool,
    confirm_focused: &mut bool,
    on_confirm: impl FnOnce() -> DevicesViewAction,
) -> DevicesViewAction {
    match code {
        KeyCode::Esc if !is_repeat => DevicesViewAction::CloseModal,
        KeyCode::Tab
        | KeyCode::BackTab
        | KeyCode::Left
        | KeyCode::Right
        | KeyCode::Char('h')
        | KeyCode::Char('l') => {
            *confirm_focused = !*confirm_focused;
            DevicesViewAction::None
        }
        KeyCode::Enter if !is_repeat => {
            if *confirm_focused {
                on_confirm()
            } else {
                DevicesViewAction::CloseModal
            }
        }
        _ => DevicesViewAction::None,
    }
}

/// Lists active `(playlist_id, name)` pairs sorted case-insensitively.
pub(super) fn active_playlists(data: &LibraryData) -> Vec<(Uuid, String)> {
    let mut items: Vec<(Uuid, String)> = data
        .snapshot
        .playlists
        .iter()
        .filter(|p| p.deleted_at.is_none())
        .map(|p| (p.playlist_id, p.name.clone()))
        .collect();
    items.sort_by_key(|(_, name)| name.to_lowercase());
    items
}

/// Builds display rows for `.lomus/trash/` entries ordered by soonest expiry first.
pub fn build_trash_views(data: &LibraryData, now_utc: DateTime<Utc>) -> Vec<TrashEntryView> {
    let live_playlist_names: std::collections::HashSet<String> = data
        .snapshot
        .playlists
        .iter()
        .filter(|p| p.deleted_at.is_none())
        .map(|p| p.name.to_lowercase())
        .collect();

    let mut rows: Vec<TrashEntryView> = data
        .hygiene_summary
        .trash_entries
        .iter()
        .map(|entry| trash_entry_view(entry, &live_playlist_names, now_utc))
        .collect();
    rows.sort_by_key(|row| (row.days_remaining, row.canonical_filename.to_lowercase()));
    rows
}

fn trash_entry_view(
    entry: &LocalTrashEntry,
    live_playlist_names: &std::collections::HashSet<String>,
    now_utc: DateTime<Utc>,
) -> TrashEntryView {
    let mut parts = entry.original_relative_path.split('/');
    let first = parts.next().unwrap_or("");
    let original_playlist = if entry.original_relative_path.contains('/') && !first.is_empty() {
        first.to_string()
    } else {
        "(unknown)".to_string()
    };
    let canonical_filename = entry
        .original_relative_path
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(&entry.trash_relative_path)
        .to_string();
    let original_playlist_exists = original_playlist != "(unknown)"
        && live_playlist_names.contains(&original_playlist.to_lowercase());
    let age_days = (now_utc - entry.trashed_at).num_days().max(0);
    let days_remaining = (TRASH_RETENTION_DAYS - age_days).max(0);

    TrashEntryView {
        track_id: entry.track_id,
        canonical_filename,
        original_playlist,
        original_playlist_exists,
        trashed_at: entry.trashed_at,
        days_remaining,
        byte_size: entry.byte_size,
        trash_relative_path: entry.trash_relative_path.clone(),
    }
}

/// Returns the first `n` characters of a TLS fingerprint for compact display.
pub(super) fn fingerprint_prefix(fp: Option<&str>) -> String {
    match fp {
        Some(raw) if !raw.is_empty() => raw.chars().take(12).collect(),
        _ => "—".to_string(),
    }
}
