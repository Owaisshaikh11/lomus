mod deltas;
mod lww;
mod mutations;
mod prune;
mod resurrect;
mod snapshot;
mod tombstone;

pub use deltas::{DeltasQuery, get_deltas};
pub(crate) use lww::SyncConflictRow;
pub(crate) use mutations::map_case_collision;
pub use mutations::post_mutations;
pub use prune::post_prune_catalog;
pub use snapshot::get_snapshot;

use crate::error::ServerError;
use lomus_core::{CatalogEntityType, MutationOp};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

pub(crate) async fn append_changelog(
    tx: &mut Transaction<'_, Postgres>,
    entity_type: CatalogEntityType,
    entity_id: &str,
    op: MutationOp,
    payload: &serde_json::Value,
    origin_device_id: Uuid,
) -> Result<i64, ServerError> {
    let seq = sqlx::query_scalar!(
        "INSERT INTO catalog_changelog (entity_type, entity_id, op, payload, origin_device_id)
         VALUES ($1, $2, $3, $4, $5)
         RETURNING seq",
        entity_type.as_str(),
        entity_id,
        op.as_str(),
        payload,
        origin_device_id,
    )
    .fetch_one(&mut **tx)
    .await?;
    Ok(seq)
}

async fn append_follow_ups(
    tx: &mut Transaction<'_, Postgres>,
    follow_ups: &[lww::CatalogFollowUp],
    origin_device_id: Uuid,
) -> Result<Option<i64>, ServerError> {
    let mut last_seq = None;
    for follow_up in follow_ups {
        let seq = append_changelog(
            tx,
            follow_up.entity_type,
            &follow_up.entity_id,
            follow_up.op,
            &follow_up.payload,
            origin_device_id,
        )
        .await?;
        last_seq = Some(seq);
    }
    Ok(last_seq)
}
