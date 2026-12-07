pub mod audio;
pub mod credentials;
pub mod domain;
pub mod error;
pub mod fs_ops;
pub mod protocol;
pub mod sanitize;
pub mod scanner;
pub mod store;
pub mod sync;

pub use audio::{
    AudioInspection, CoverArtData, EMBEDDED_TAG_FIELDS, EmbeddedTags, SUPPORTED_AUDIO_EXTENSIONS,
    inspect_audio_file, is_supported_audio_file, write_tags_to_temp_and_verify,
    write_tags_to_temp_and_verify_with_fs,
};

pub use credentials::{CredentialStore, MemoryCredentialStore};
pub use domain::{
    ALL_TRACK_TAG_FIELDS, CatalogEntityType, CoverArtBlob, LocalFileRecord, MutationOp,
    PendingFsOp, PendingFsOpKind, PendingFsOpPayload, Playlist, PlaylistMembership, ScanSummary,
    SyncOutboxItem, Track, TrackTag, validate_track_tag_field,
};
pub use error::CoreError;
pub use fs_ops::{FsOps, RealFsOps, is_os_sharing_violation, retry_on_sharing_violation};
pub use protocol::{
    ApiErrorBody, AppliedMutation, CatalogDeltaEntry, CatalogDeltasResponse,
    CatalogMutationsRequest, CatalogMutationsResponse, CollisionErrorDetails, InitDeviceRequest,
    InitDeviceResponse, MutationItem,
};
pub use sanitize::{
    MAX_CANONICAL_FILENAME_BYTES, MAX_PLAYLIST_NAME_BYTES, disambiguate_canonical_filename,
    disambiguate_playlist_name, sanitize_canonical_filename, sanitize_playlist_name,
};
pub use scanner::{scan_library, scan_library_with_fs};
pub use store::LocalStore;
pub use sync::{
    InitOptions, SyncSummary, init_device, sync_device, sync_device_with_fs, update_track_tags,
};
