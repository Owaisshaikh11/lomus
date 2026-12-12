use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use lomus_core::{ApiErrorBody, CatalogEntityType, CollisionErrorDetails};
use thiserror::Error;

/// HTTP/API error returned by `lomus-server` handlers.
#[derive(Debug, Error)]
pub enum ServerError {
    #[error("{message}")]
    BadRequest { code: String, message: String },

    #[error("{message}")]
    Unauthorized { code: String, message: String },

    #[error("{message}")]
    Forbidden { code: String, message: String },

    #[error("{message}")]
    Conflict {
        code: String,
        message: String,
        collision: Option<CollisionErrorDetails>,
    },

    #[error("{message}")]
    NotFound { code: String, message: String },

    #[error("{message}")]
    Gone { code: String, message: String },

    #[error("{message}")]
    TooManyRequests {
        code: String,
        message: String,
        retry_after_secs: u64,
    },

    #[error("{message}")]
    Upstream { code: String, message: String },

    #[error("{message}")]
    Config { code: String, message: String },

    #[error("{message}")]
    ServiceUnavailable { code: String, message: String },

    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

impl ServerError {
    pub fn bad_request(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::BadRequest {
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn unauthorized(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Unauthorized {
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn forbidden(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Forbidden {
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn conflict(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Conflict {
            code: code.into(),
            message: message.into(),
            collision: None,
        }
    }

    pub fn not_found(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::NotFound {
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn gone(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Gone {
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn too_many_requests(
        code: impl Into<String>,
        message: impl Into<String>,
        retry_after_secs: u64,
    ) -> Self {
        Self::TooManyRequests {
            code: code.into(),
            message: message.into(),
            retry_after_secs,
        }
    }

    pub fn upstream(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Upstream {
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn config(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Config {
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn service_unavailable(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::ServiceUnavailable {
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn case_collision(
        entity_type: CatalogEntityType,
        entity_id: impl Into<String>,
        colliding_name: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self::Conflict {
            code: "case_collision".to_string(),
            message: message.into(),
            collision: Some(CollisionErrorDetails {
                entity_type,
                entity_id: entity_id.into(),
                colliding_name: colliding_name.into(),
            }),
        }
    }
}

impl IntoResponse for ServerError {
    fn into_response(self) -> Response {
        let retry_after = match &self {
            Self::TooManyRequests {
                retry_after_secs, ..
            } => Some(*retry_after_secs),
            _ => None,
        };
        let (status, code, message, collision) = match self {
            Self::BadRequest { code, message } => (StatusCode::BAD_REQUEST, code, message, None),
            Self::Unauthorized { code, message } => (StatusCode::UNAUTHORIZED, code, message, None),
            Self::Forbidden { code, message } => (StatusCode::FORBIDDEN, code, message, None),
            Self::Conflict {
                code,
                message,
                collision,
            } => (StatusCode::CONFLICT, code, message, collision),
            Self::NotFound { code, message } => (StatusCode::NOT_FOUND, code, message, None),
            Self::Gone { code, message } => (StatusCode::GONE, code, message, None),
            Self::TooManyRequests { code, message, .. } => {
                (StatusCode::TOO_MANY_REQUESTS, code, message, None)
            }
            Self::Upstream { code, message } => (StatusCode::BAD_GATEWAY, code, message, None),
            Self::Config { code, message } => {
                (StatusCode::INTERNAL_SERVER_ERROR, code, message, None)
            }
            Self::ServiceUnavailable { code, message } => {
                (StatusCode::SERVICE_UNAVAILABLE, code, message, None)
            }
            Self::Database(err) => {
                if let Some(db_err) = err.as_database_error()
                    && db_err.code().as_deref() == Some("23505")
                {
                    let constraint = db_err.constraint().unwrap_or("");
                    let code = match constraint {
                        "devices_name_key" | "devices_active_name_unique" => "device_name_taken",
                        "playlists_active_name_ci" | "tracks_active_canonical_filename_ci" => {
                            "case_collision"
                        }
                        "tracks_codec_stream_hash_key" => "duplicate_track_stream",
                        "playlists_pkey"
                        | "tracks_pkey"
                        | "playlist_memberships_pkey"
                        | "track_tags_pkey" => "version_conflict",
                        _ => "unique_violation",
                    };
                    return (
                        StatusCode::CONFLICT,
                        Json(ApiErrorBody {
                            code: code.to_string(),
                            message: db_err.message().to_string(),
                            collision: None,
                        }),
                    )
                        .into_response();
                }
                tracing::error!(error = %err, "database error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal_error".to_string(),
                    "internal server error".to_string(),
                    None,
                )
            }
            Self::Json(err) => (
                StatusCode::BAD_REQUEST,
                "invalid_json".to_string(),
                err.to_string(),
                None,
            ),
        };

        let mut resp = (
            status,
            Json(ApiErrorBody {
                code,
                message,
                collision,
            }),
        )
            .into_response();
        if let Some(secs) = retry_after
            && let Ok(val) = secs.to_string().parse()
        {
            resp.headers_mut()
                .insert(axum::http::header::RETRY_AFTER, val);
        }
        resp
    }
}
