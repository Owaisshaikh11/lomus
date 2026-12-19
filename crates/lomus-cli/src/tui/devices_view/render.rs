use super::panels::{
    DevicesPaneCtx, RestorePickerCtx, TrashPaneCtx, render_confirm_purge_modal,
    render_confirm_revoke_modal, render_devices_pane, render_pair_qr_modal,
    render_restore_playlist_picker_modal, render_trash_pane,
};
use super::{DevicesFocus, DevicesViewWorkflow, build_trash_views};
use crate::tui::state::{Breakpoint, LibraryData, ModalKind};
use crate::tui::sync_view::{FleetRefreshState, FleetSnapshot};
use crate::tui::text::truncate_end_graphemes;
use crate::tui::theme::{Theme, glyphs};
use chrono::Utc;
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

/// Borrowed inputs required to render View `4` (`Devices & Trash`).
pub struct DevicesViewRenderCtx<'a> {
    pub workflow: &'a DevicesViewWorkflow,
    pub fleet: Option<&'a FleetSnapshot>,
    pub fleet_refresh: &'a FleetRefreshState,
    pub data: &'a LibraryData,
    pub bp: Breakpoint,
    pub theme: Theme,
}

/// Renders View `4` (`Devices & Trash`) across `Wide`, `Medium`, and `Narrow` breakpoints.
pub fn render_devices_view(frame: &mut Frame<'_>, area: Rect, ctx: &DevicesViewRenderCtx<'_>) {
    let DevicesViewRenderCtx {
        workflow,
        fleet,
        fleet_refresh,
        data,
        bp,
        theme,
    } = *ctx;

    if area.width == 0 || area.height == 0 {
        return;
    }

    let now_utc = Utc::now();
    let trash_entries = build_trash_views(data, now_utc);

    // Optional single-line banner for Seed Reconciliation scanning, inline errors, or notices.
    let banner = if workflow.seed_scanning {
        Some((
            format!(
                "{} Scanning & matching Library Root against Catalog… (Esc cancels)",
                glyphs::SYNCING
            ),
            theme.info,
        ))
    } else if let Some(ref err) = workflow.last_error {
        Some((format!("{} {err}", glyphs::ERR), theme.status_error))
    } else if workflow.trash_busy_track.is_some() {
        Some((
            format!("{} Updating .lomus/trash/…", glyphs::SYNCING),
            theme.info,
        ))
    } else {
        workflow
            .last_notice
            .as_ref()
            .map(|n| (format!("{} {n}", glyphs::CHECK_ON), theme.status_synced))
    };

    let content_area = if let Some((msg, style)) = banner {
        let [banner_rect, body_rect] = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(1)])
            .areas(area);
        let text = truncate_end_graphemes(&msg, banner_rect.width as usize);
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(text, style))),
            banner_rect,
        );
        body_rect
    } else {
        area
    };

    match bp {
        Breakpoint::Wide => {
            let [left, right] = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(52), Constraint::Percentage(48)])
                .areas(content_area);
            render_devices_pane(
                frame,
                left,
                &DevicesPaneCtx {
                    fleet,
                    fleet_refresh,
                    current_device_id: data.device_id,
                    cursor: workflow.device_cursor,
                    revoking_device_id: workflow.revoking_device_id,
                    focused: workflow.focus == DevicesFocus::Devices,
                    bp,
                    now_utc,
                    theme,
                },
            );
            render_trash_pane(
                frame,
                right,
                &TrashPaneCtx {
                    entries: &trash_entries,
                    cursor: workflow.trash_cursor,
                    busy_track: workflow.trash_busy_track,
                    focused: workflow.focus == DevicesFocus::Trash,
                    bp,
                    theme,
                },
            );
        }
        Breakpoint::Medium => {
            let [top, bottom] = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Percentage(52), Constraint::Percentage(48)])
                .areas(content_area);
            render_devices_pane(
                frame,
                top,
                &DevicesPaneCtx {
                    fleet,
                    fleet_refresh,
                    current_device_id: data.device_id,
                    cursor: workflow.device_cursor,
                    revoking_device_id: workflow.revoking_device_id,
                    focused: workflow.focus == DevicesFocus::Devices,
                    bp,
                    now_utc,
                    theme,
                },
            );
            render_trash_pane(
                frame,
                bottom,
                &TrashPaneCtx {
                    entries: &trash_entries,
                    cursor: workflow.trash_cursor,
                    busy_track: workflow.trash_busy_track,
                    focused: workflow.focus == DevicesFocus::Trash,
                    bp,
                    theme,
                },
            );
        }
        Breakpoint::Narrow | Breakpoint::TooSmall => {
            let [tabs_rect, pane_rect] = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(1), Constraint::Min(1)])
                .areas(content_area);
            let dev_count = fleet.map_or(0, |f| f.devices.len());
            let dev_label = format!(" Devices ({dev_count}) ");
            let trash_label = format!(" Trash ({}) ", trash_entries.len());
            let tabs = Line::from(vec![
                Span::styled(
                    dev_label,
                    if workflow.focus == DevicesFocus::Devices {
                        theme.focused_row
                    } else {
                        theme.ink_muted
                    },
                ),
                Span::raw(" "),
                Span::styled(
                    trash_label,
                    if workflow.focus == DevicesFocus::Trash {
                        theme.focused_row
                    } else {
                        theme.ink_muted
                    },
                ),
                Span::styled("  [Tab / [ ]]", theme.ink_muted),
            ]);
            frame.render_widget(Paragraph::new(tabs), tabs_rect);
            match workflow.focus {
                DevicesFocus::Devices => render_devices_pane(
                    frame,
                    pane_rect,
                    &DevicesPaneCtx {
                        fleet,
                        fleet_refresh,
                        current_device_id: data.device_id,
                        cursor: workflow.device_cursor,
                        revoking_device_id: workflow.revoking_device_id,
                        focused: true,
                        bp,
                        now_utc,
                        theme,
                    },
                ),
                DevicesFocus::Trash => render_trash_pane(
                    frame,
                    pane_rect,
                    &TrashPaneCtx {
                        entries: &trash_entries,
                        cursor: workflow.trash_cursor,
                        busy_track: workflow.trash_busy_track,
                        focused: true,
                        bp,
                        theme,
                    },
                ),
            }
        }
    }
}

/// Renders View `4`-owned modal overlays if `modal` is one of them.
pub fn render_devices_modal(
    frame: &mut Frame<'_>,
    area: Rect,
    modal: &ModalKind,
    workflow: &DevicesViewWorkflow,
    data: &LibraryData,
    bp: Breakpoint,
    theme: Theme,
) {
    match modal {
        ModalKind::PairDeviceQr => {
            render_pair_qr_modal(
                frame,
                area,
                workflow.pair_qr.as_ref(),
                data.server_url.as_deref().unwrap_or("—"),
                bp,
                theme,
            );
        }
        ModalKind::ConfirmRevokeDevice {
            device_id,
            device_name,
            platform,
            confirm_focused,
        } => {
            render_confirm_revoke_modal(
                frame,
                area,
                device_name,
                *device_id,
                platform,
                *confirm_focused,
                theme,
            );
        }
        ModalKind::ConfirmPurgeTrash {
            filename,
            original_playlist,
            byte_size,
            confirm_focused,
            ..
        } => {
            render_confirm_purge_modal(
                frame,
                area,
                filename,
                original_playlist,
                *byte_size,
                *confirm_focused,
                theme,
            );
        }
        ModalKind::RestoreTrashPlaylistPicker {
            filename,
            original_playlist,
            cursor,
            selected_playlist_ids,
            confirm_focused,
            ..
        } => {
            render_restore_playlist_picker_modal(
                frame,
                area,
                &RestorePickerCtx {
                    filename,
                    original_playlist,
                    data,
                    cursor: *cursor,
                    selected_playlist_ids,
                    confirm_focused: *confirm_focused,
                    theme,
                },
            );
        }
        _ => {}
    }
}
