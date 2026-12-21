pub mod audio;
pub mod blob_transfer;
pub mod cover_art;
pub mod credentials;
pub mod domain;
pub mod error;
pub mod fs_ops;
pub mod hygiene;
pub mod p2p;
pub mod protocol;
pub mod remote;
pub mod remote_memory;
pub mod sanitize;
pub mod scanner;
pub mod store;
pub mod sync;

pub use audio::{
    AudioInspection, CoverArtData, EMBEDDED_TAG_FIELDS, EmbeddedTags, SUPPORTED_AUDIO_EXTENSIONS,
    extract_embedded_cover_art, inspect_audio_file, inspect_audio_file_with_ext,
    is_supported_audio_file, write_tags_to_temp_and_verify, write_tags_to_temp_and_verify_with_fs,
};

pub use cover_art::{
    ImageDimensions, MAX_COVER_ART_BYTES, cover_art_from_bytes, cover_art_from_file,
    parse_image_dimensions, read_image_dimensions_from_file, sniff_image_mime,
};
pub use credentials::{CredentialStore, MemoryCredentialStore, TlsIdentity};
pub use domain::{
    ALL_TRACK_TAG_FIELDS, BatchTrackUpdate, BatchTrackUpdateResult, BlobDeliveryState, BlobKind,
    CONFLICT_PRUNE_DAYS, CatalogEntityType, ConflictKind, ConflictResolution, CoverArtBlob,
    DEFAULT_MAX_CLOCK_SKEW_SECS, DuplicateIgnore, LibrarySnapshot, LocalFileRecord,
    LocalTrashEntry, MutationOp, PendingDownload, PendingFsOp, PendingFsOpKind, PendingFsOpPayload,
    Playlist, PlaylistMembership, RenamePlaylistResult, RenameTrackFilenameResult,
    RestoreTrashedTrackResult, ScanSummary, SyncConflict, SyncMode, SyncOutboxItem,
    TRASH_RETENTION_DAYS, Track, TrackTag, truncate_utc_micros, validate_track_tag_field,
};
pub use error::CoreError;
pub use fs_ops::{FsOps, RealFsOps, is_os_sharing_violation, retry_on_sharing_violation};
pub use hygiene::{
    DuplicateGroup, DuplicateMatchReason, DuplicatePlaylistRef, DuplicateTrackSummary,
    HygieneSummary, MissingTagAudit, MissingTagField, MissingTagTier, MissingTagTrackSummary,
    NEAR_DUPLICATE_DURATION_TOLERANCE_MS, NearDuplicatePair, audit_missing_tags_in_catalog,
    detect_near_duplicates_in_catalog, group_near_duplicates,
};
pub use p2p::{
    DeviceAnnouncement, DeviceDiscovery, DiscoveredDevice, DiscoveryRegistration, DiscoverySource,
    LOMUS_MDNS_SERVICE_TYPE, MdnsDeviceDiscovery, MemoryDeviceDiscovery, P2P_PROTOCOL_VERSION,
    P2pServerConfig, P2pServerHandle, ServeOptions, ServeSession, build_pinned_https_client,
    build_rustls_server_config, cert_sha256_fingerprint, detect_lan_ipv4, detect_tailscale_ip,
    device_https_base_url, ensure_tls_identity, generate_tls_identity, is_tailscale_ip,
    parse_http_range, start_p2p_server, start_serve_session,
};
pub use protocol::{
    ApiErrorBody, AppliedMutation, BlobAckItem, BlobsAckRequest, BlobsAckResponse,
    CatalogDeltaEntry, CatalogDeltasResponse, CatalogMutationsRequest, CatalogMutationsResponse,
    CatalogSnapshotResponse, CollisionErrorDetails, ConsolidateDuplicatesRequest,
    ConsolidateDuplicatesResponse, CoverArtGcResponse, CreatePairingCodeRequest,
    CreatePairingCodeResponse, DeleteDuplicateIgnoreResponse, DeviceInfo, DevicesListResponse,
    DuplicateIgnoreRequest, DuplicateIgnoreResponse, InitDeviceRequest, InitDeviceResponse,
    MutationItem, P2pHealthResponse, PairDeviceRequest, PendingBlobSource, PendingBlobsResponse,
    PresignBlobRequest, PresignDownloadResponse, PresignUploadResponse, PresignUploadStatus,
    PruneCatalogResponse, PruneConflictsResponse, ResolveConflictRequest, ResolveConflictResponse,
    RestoreTrashedTrackResponse, RevokeDeviceResponse, RotateTlsFingerprintRequest,
    StageCompleteRequest, StageCompleteResponse, StagingNeededBlob, UpdateDeviceEndpointRequest,
    normalize_pairing_code,
};
pub use remote::{
    BoxFuture, CatalogDeltasFetch, CatalogRemote, DeviceRegistration, HttpCatalogRemote,
    HttpDeviceRegistration, HttpRetryPolicy, PushMutationsOutcome,
};
pub use remote_memory::{MemoryCatalogRemote, MemoryCatalogServer, RemoteFault, RemoteMethod};
pub use sanitize::{
    MAX_CANONICAL_FILENAME_BYTES, MAX_PLAYLIST_NAME_BYTES, disambiguate_canonical_filename,
    disambiguate_playlist_name, sanitize_canonical_filename, sanitize_playlist_name,
};
pub use scanner::{scan_library, scan_library_with_fs};
pub use store::LocalStore;
pub use sync::{
    InitOptions, PairOptions, SeedReconcileOutcome, SeedReconcilePlan, SeedReconcileSummary,
    SessionAdapters, SyncCancelToken, SyncObserver, SyncOutcome, SyncPhase, SyncProgressEvent,
    SyncRunOptions, SyncSession, SyncSummary, TransferRetryPolicy, build_pairing_uri,
};
