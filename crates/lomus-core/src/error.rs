use crate::domain::BlobKind;
use std::path::PathBuf;
use thiserror::Error;

/// Errors returned by `lomus-core` storage, FLAC scanning, and sync operations.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("UUID parse error: {0}")]
    Uuid(#[from] uuid::Error),

    #[error("audio parse error for {path}: {message}")]
    AudioParse { path: PathBuf, message: String },

    #[error(
        "tag write failed stream-hash verification for {path}: expected {expected}, got {actual}"
    )]
    StreamHashMismatch {
        path: PathBuf,
        expected: String,
        actual: String,
    },

    #[error("invalid tag field or value: {0}")]
    InvalidTagField(String),

    #[error("invalid argument: {0}")]
    InvalidArgument(String),

    #[error("track {0} not found in local catalog")]
    TrackNotFound(uuid::Uuid),

    #[error("device is not initialized")]
    NotInitialized,

    #[error("seed reconciliation aborted by user")]
    ReconcileAborted,

    #[error("sync cancelled")]
    SyncCancelled,

    #[error("server returned status {status}: {body}")]
    ServerError { status: u16, body: String },

    #[error("conflict returned by server: {0}")]
    Conflict(String),

    #[error("TLS error: {0}")]
    Tls(String),

    #[error("P2P transfer error: {0}")]
    P2p(String),

    #[error("R2 cloud transfer error: {0}")]
    R2Transfer(String),

    #[error("device discovery error: {0}")]
    Discovery(String),

    #[error("credential store error: {0}")]
    CredentialStore(String),

    #[error(
        "downloaded {} blob {blob_id} failed hash verification: expected {expected}, got {actual}",
        blob_kind.as_str()
    )]
    BlobHashMismatch {
        blob_kind: BlobKind,
        blob_id: String,
        expected: String,
        actual: String,
    },
}
