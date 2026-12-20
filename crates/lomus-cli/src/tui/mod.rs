pub mod app;
pub mod devices_view;
pub mod effect_runner;
pub mod help;
pub mod hygiene_view;
pub mod library;
pub mod onboarding;
pub mod ports;
pub mod shell;
pub mod state;
pub mod sync_coordinator;
pub mod sync_progress;
pub mod sync_summary;
pub mod sync_view;
pub mod text;
pub mod theme;
pub mod wordmark;

pub use app::{
    AppEffect, AppMessage, ClipboardPort, DirectoryPicker, TuiApp, TuiBackend, run_interactive_tui,
    run_interactive_tui_with_options,
};
pub use devices_view::{
    DevicesFocus, DevicesViewAction, DevicesViewWorkflow, PairQrModalState, TrashEntryView,
    TrashPaneCtx, build_trash_views, render_trash_pane,
};
pub use effect_runner::{EffectDrainReport, TuiEffectRunner};
pub use hygiene_view::{HygieneFocus, HygieneViewAction, HygieneViewWorkflow};
pub use ports::{
    ExternalLauncher, ImageFilePicker, RfdImageFilePicker, SystemExternalLauncher,
    resolve_track_local_path,
};
pub use state::{CoverArtSummary, HygieneTab, TrackEditField, TrackFieldEditState};
pub use sync_coordinator::{ActiveSync, SyncCoordinator, SyncOrigin};
pub use sync_view::{
    FleetRefreshState, FleetSnapshot, HygieneJumpTarget, LanServeMeta, LanServeStatus,
    SyncViewAction, SyncViewFocus, SyncViewWorkflow,
};
