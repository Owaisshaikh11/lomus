pub mod credentials;
pub mod domain;
pub mod error;
pub mod protocol;
pub mod scanner;
pub mod store;
pub mod sync;

pub use credentials::{CredentialStore, MemoryCredentialStore};
pub use domain::{
    CatalogEntityType, LocalFileRecord, MutationOp, Playlist, PlaylistMembership, ScanSummary,
    SyncMode, SyncOutboxItem, Track,
};
pub use error::CoreError;
pub use protocol::{
    ApiErrorBody, AppliedMutation, CatalogDeltaEntry, CatalogDeltasResponse,
    CatalogMutationsRequest, CatalogMutationsResponse, InitDeviceRequest, InitDeviceResponse,
    MutationItem,
};
pub use scanner::scan_library;
pub use store::LocalStore;
pub use sync::{InitOptions, SyncSummary, init_device, sync_device};
