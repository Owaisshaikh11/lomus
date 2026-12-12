use crate::AppState;
use crate::auth::AuthenticatedDevice;
use crate::error::ServerError;
use axum::Json;
use axum::extract::State;
use chrono::{Duration, Utc};
use lomus_core::{CONFLICT_PRUNE_DAYS, PruneCatalogResponse};
use sqlx::{Postgres, Transaction};

/// `POST /catalog/prune` — prunes ack-gated **Catalog** **Tombstones** and `catalog_changelog`
/// entries behind `MIN(device_sync_state.last_pulled_seq)` with a 30-day minimum floor.
pub async fn post_prune_catalog(
    State(state): State<AppState>,
    _device: AuthenticatedDevice,
) -> Result<Json<PruneCatalogResponse>, ServerError> {
    let mut tx = state.pool.begin().await?;
    let result = prune_catalog_tx(&mut tx).await?;
    tx.commit().await?;
    Ok(Json(result))
}

async fn prune_catalog_tx(
    tx: &mut Transaction<'_, Postgres>,
) -> Result<PruneCatalogResponse, ServerError> {
    let retention = sqlx::query_scalar!(
        "SELECT pruned_through_seq FROM catalog_retention WHERE id = 1 FOR UPDATE"
    )
    .fetch_optional(&mut **tx)
    .await?
    .unwrap_or(0);

    let cutoff = Utc::now() - Duration::days(CONFLICT_PRUNE_DAYS);

    // Tombstones require every active (non-revoked) Device to have pulled past tombstone_seq.
    let min_all_devices_seq = sqlx::query_scalar!(
        "SELECT COALESCE(MIN(COALESCE(s.last_pulled_seq, 0)), 0)::BIGINT AS \"min_seq!\"
         FROM devices d
         LEFT JOIN device_sync_state s ON s.device_id = d.device_id
         WHERE d.revoked_at IS NULL"
    )
    .fetch_one(&mut **tx)
    .await?;

    // Changelog pruning is gated by active Devices seen within the 30-day window so a Device
    // offline >30 days does not hold changelog history unboundedly and instead falls back to 410 + snapshot.
    let min_recent_devices_seq = sqlx::query_scalar!(
        "SELECT COALESCE(MIN(COALESCE(s.last_pulled_seq, 0)), 0)::BIGINT AS \"min_seq!\"
         FROM devices d
         LEFT JOIN device_sync_state s ON s.device_id = d.device_id
         WHERE d.revoked_at IS NULL
           AND COALESCE(s.last_sync_at, d.created_at) >= $1",
        cutoff,
    )
    .fetch_one(&mut **tx)
    .await?;

    let mut pruned_tombstones: u64 = 0;

    // Fallback to `retention` when the tombstone changelog row was already pruned on an earlier
    // run, so offline Devices still below `pruned_through_seq` never lose tombstones prematurely.
    let deleted_memberships = sqlx::query!(
        "DELETE FROM playlist_memberships pm
         WHERE pm.deleted_at IS NOT NULL
           AND pm.deleted_at < $1
           AND COALESCE((
               SELECT MAX(c.seq)
               FROM catalog_changelog c
               WHERE c.entity_type = 'playlist_membership'
                 AND c.entity_id = (pm.playlist_id::text || ':' || pm.track_id::text)
                 AND c.op = 'tombstone'
           ), $3) <= $2",
        cutoff,
        min_all_devices_seq,
        retention,
    )
    .execute(&mut **tx)
    .await?;
    pruned_tombstones += deleted_memberships.rows_affected();

    let deleted_track_ids = sqlx::query_scalar!(
        "DELETE FROM tracks t
         WHERE t.deleted_at IS NOT NULL
           AND t.deleted_at < $1
           AND NOT EXISTS (
               SELECT 1 FROM playlist_memberships pm WHERE pm.track_id = t.track_id
           )
           AND COALESCE((
               SELECT MAX(c.seq)
               FROM catalog_changelog c
               WHERE c.entity_type = 'track'
                 AND c.entity_id = t.track_id::text
                 AND c.op = 'tombstone'
           ), $3) <= $2
         RETURNING t.track_id",
        cutoff,
        min_all_devices_seq,
        retention,
    )
    .fetch_all(&mut **tx)
    .await?;
    pruned_tombstones += deleted_track_ids.len() as u64;

    if !deleted_track_ids.is_empty() {
        let track_id_strs: Vec<String> = deleted_track_ids
            .iter()
            .map(std::string::ToString::to_string)
            .collect();
        sqlx::query!(
            "DELETE FROM blob_deliveries
             WHERE blob_kind = 'track' AND blob_id = ANY($1)",
            &track_id_strs,
        )
        .execute(&mut **tx)
        .await?;
        sqlx::query!(
            "DELETE FROM r2_staged_blobs
             WHERE blob_kind = 'track' AND blob_id = ANY($1)",
            &track_id_strs,
        )
        .execute(&mut **tx)
        .await?;
    }

    let deleted_playlists = sqlx::query!(
        "DELETE FROM playlists p
         WHERE p.deleted_at IS NOT NULL
           AND p.deleted_at < $1
           AND NOT EXISTS (
               SELECT 1 FROM playlist_memberships pm WHERE pm.playlist_id = p.playlist_id
           )
           AND COALESCE((
               SELECT MAX(c.seq)
               FROM catalog_changelog c
               WHERE c.entity_type = 'playlist'
                 AND c.entity_id = p.playlist_id::text
                 AND c.op = 'tombstone'
           ), $3) <= $2",
        cutoff,
        min_all_devices_seq,
        retention,
    )
    .execute(&mut **tx)
    .await?;
    pruned_tombstones += deleted_playlists.rows_affected();

    let pruned_seqs = sqlx::query_scalar!(
        "DELETE FROM catalog_changelog
         WHERE created_at < $1 AND seq <= $2
         RETURNING seq",
        cutoff,
        min_recent_devices_seq,
    )
    .fetch_all(&mut **tx)
    .await?;

    let pruned_changelog_entries = pruned_seqs.len() as u64;
    let max_pruned_seq = pruned_seqs.into_iter().max().unwrap_or(0);
    let new_pruned_through_seq = retention.max(max_pruned_seq);

    if new_pruned_through_seq > retention {
        sqlx::query!(
            "INSERT INTO catalog_retention (id, pruned_through_seq, updated_at)
             VALUES (1, $1, now())
             ON CONFLICT (id) DO UPDATE SET
                pruned_through_seq = GREATEST(catalog_retention.pruned_through_seq, EXCLUDED.pruned_through_seq),
                updated_at = now()",
            new_pruned_through_seq,
        )
        .execute(&mut **tx)
        .await?;
    }

    sqlx::query!("DELETE FROM idempotency_keys WHERE created_at < $1", cutoff,)
        .execute(&mut **tx)
        .await?;

    Ok(PruneCatalogResponse {
        pruned_changelog_entries,
        pruned_tombstones,
        pruned_through_seq: new_pruned_through_seq,
    })
}
