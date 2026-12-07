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

    #[error("FLAC metadata parse error for {path}: {message}")]
    FlacParse { path: PathBuf, message: String },

    #[error("FLAC file {path} has an all-zero STREAMINFO MD5 (PCM fallback not yet supported)")]
    ZeroStreamInfoMd5 { path: PathBuf },

    #[error("device is not initialized")]
    NotInitialized,

    #[error("server returned status {status}: {body}")]
    ServerError { status: u16, body: String },

    #[error("conflict returned by server: {0}")]
    Conflict(String),
}
