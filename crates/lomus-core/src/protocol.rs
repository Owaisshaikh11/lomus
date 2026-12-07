use crate::domain::{CatalogEntityType, MutationOp};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Request body for `POST /devices/init`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InitDeviceRequest {
    pub name: String,
    pub platform: String,
    pub bootstrap_secret: String,
    pub tls_fingerprint: Option<String>,
}

/// Response body for `POST /devices/init`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InitDeviceResponse {
    pub device_id: Uuid,
    pub bearer_token: String,
    pub catalog_seq: i64,
}

/// Single mutation inside `POST /catalog/mutations`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MutationItem {
    pub entity_type: CatalogEntityType,
    pub entity_id: String,
    pub op: MutationOp,
    pub base_version: i64,
    pub payload: serde_json::Value,
}

/// Request body for `POST /catalog/mutations`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogMutationsRequest {
    pub idempotency_key: Uuid,
    pub mutations: Vec<MutationItem>,
}

/// Result of a single committed mutation returned by `POST /catalog/mutations`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedMutation {
    pub entity_type: CatalogEntityType,
    pub entity_id: String,
    pub seq: i64,
    pub new_version: i64,
}

/// Response body for `POST /catalog/mutations`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogMutationsResponse {
    pub batch_seq: i64,
    pub applied: Vec<AppliedMutation>,
}

/// Single ordered changelog entry returned by `GET /catalog/deltas`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogDeltaEntry {
    pub seq: i64,
    pub entity_type: CatalogEntityType,
    pub entity_id: String,
    pub op: MutationOp,
    pub payload: serde_json::Value,
    pub origin_device_id: Uuid,
    pub created_at: DateTime<Utc>,
}

/// Response body for `GET /catalog/deltas?since_seq=<n>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogDeltasResponse {
    pub current_seq: i64,
    pub deltas: Vec<CatalogDeltaEntry>,
}

/// Case-insensitive collision details returned on `409 Conflict` (`case_collision`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollisionErrorDetails {
    pub entity_type: CatalogEntityType,
    pub entity_id: String,
    pub colliding_name: String,
}

/// Structured error payload returned by `lomus-server`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiErrorBody {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collision: Option<CollisionErrorDetails>,
}
