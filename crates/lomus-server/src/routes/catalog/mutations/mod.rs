//! `POST /catalog/mutations` batch handler, transaction outcome persistence, and case-collision mapping.

mod cover_art;
mod membership;
mod playlist_and_track;
mod track_tag;

use super::lww::{MutationOutcome, insert_or_update_sync_conflict, persist_conflict_and_changelog};
use super::tombstone::{
    apply_membership_tombstone, apply_playlist_tombstone, apply_track_tombstone,
};
use super::{append_changelog, append_follow_ups, current_catalog_seq};
use crate::AppState;
use crate::auth::AuthenticatedDevice;
use crate::error::ServerError;
use crate::routes::blobs::delete_r2_objects;
use axum::Json;
use axum::extract::State;
use chrono::Utc;
use lomus_core::{
    AppliedMutation, CatalogEntityType, CatalogMutationsRequest, CatalogMutationsResponse,
    CoverArtBlob, MutationItem, MutationOp, Playlist, PlaylistMembership, SyncConflict, Track,
    TrackTag, validate_track_tag_field,
};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use cover_art::apply_cover_art_upsert;
use membership::apply_membership_upsert;
use playlist_and_track::{apply_playlist_upsert, apply_track_upsert};
use track_tag::apply_track_tag_upsert;

/// `POST /catalog/mutations` — applies an idempotent batch of **Catalog** mutations.
pub async fn post_mutations(
    State(state): State<AppState>,
    device: AuthenticatedDevice,
    Json(req): Json<CatalogMutationsRequest>,
) -> Result<Json<CatalogMutationsResponse>, ServerError> {
    if req.mutations.is_empty() {
        return Err(ServerError::bad_request(
            "empty_mutations",
            "mutations list must not be empty",
        ));
    }

    let mut tx = state.pool.begin().await?;

    if let Some(existing) = sqlx::query!(
        "SELECT device_id, response_payload FROM idempotency_keys WHERE idempotency_key = $1",
        req.idempotency_key
    )
    .fetch_optional(&mut *tx)
    .await?
    {
        if existing.device_id != device.device_id {
            return Err(ServerError::conflict(
                "idempotency_key_conflict",
                "idempotency_key belongs to another device",
            ));
        }
        let cached: CatalogMutationsResponse = serde_json::from_value(existing.response_payload)?;
        tx.commit().await?;
        return Ok(Json(cached));
    }

    let server_now = Utc::now();
    let mut applied = Vec::with_capacity(req.mutations.len());
    let mut r2_keys_to_delete = Vec::new();
    let mut latest_seq: i64 = 0;

    for item in &req.mutations {
        let outcome = dispatch_mutation_item(
            &mut tx,
            device.device_id,
            server_now,
            item,
            &mut r2_keys_to_delete,
        )
        .await?;

        let (seq, new_version) =
            persist_mutation_outcome(&mut tx, device.device_id, item, outcome).await?;
        latest_seq = latest_seq.max(seq);

        applied.push(AppliedMutation {
            entity_type: item.entity_type,
            entity_id: item.entity_id.clone(),
            seq,
            new_version,
        });
    }

    let batch_seq = latest_seq;
    let response = CatalogMutationsResponse { batch_seq, applied };
    let response_json = serde_json::to_value(&response)?;

    sqlx::query!(
        "INSERT INTO idempotency_keys (idempotency_key, device_id, response_seq, response_payload)
         VALUES ($1, $2, $3, $4)",
        req.idempotency_key,
        device.device_id,
        batch_seq,
        response_json,
    )
    .execute(&mut *tx)
    .await?;

    sqlx::query!(
        "UPDATE device_sync_state SET last_sync_at = now() WHERE device_id = $1",
        device.device_id,
    )
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    if !r2_keys_to_delete.is_empty()
        && let Some(r2) = state.r2.as_ref()
    {
        delete_r2_objects(r2, &r2_keys_to_delete).await;
    }

    Ok(Json(response))
}

async fn dispatch_mutation_item(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    server_now: chrono::DateTime<Utc>,
    item: &MutationItem,
    r2_keys_to_delete: &mut Vec<String>,
) -> Result<MutationOutcome<serde_json::Value>, ServerError> {
    match (item.op, item.entity_type) {
        (MutationOp::Upsert | MutationOp::Resurrect, CatalogEntityType::Playlist) => {
            let playlist: Playlist = serde_json::from_value(item.payload.clone())?;
            if playlist.playlist_id.to_string() != item.entity_id {
                return Err(ServerError::bad_request(
                    "entity_id_mismatch",
                    "playlist entity_id does not match payload.playlist_id",
                ));
            }
            apply_playlist_upsert(tx, device_id, item.base_version, server_now, &playlist)
                .await?
                .into_json()
        }
        (MutationOp::Upsert | MutationOp::Resurrect, CatalogEntityType::Track) => {
            let track: Track = serde_json::from_value(item.payload.clone())?;
            if track.track_id.to_string() != item.entity_id {
                return Err(ServerError::bad_request(
                    "entity_id_mismatch",
                    "track entity_id does not match payload.track_id",
                ));
            }
            apply_track_upsert(tx, device_id, item.base_version, server_now, &track)
                .await?
                .into_json()
        }
        (MutationOp::Upsert | MutationOp::Resurrect, CatalogEntityType::PlaylistMembership) => {
            let membership: PlaylistMembership = serde_json::from_value(item.payload.clone())?;
            if format!("{}:{}", membership.playlist_id, membership.track_id) != item.entity_id {
                return Err(ServerError::bad_request(
                    "entity_id_mismatch",
                    "playlist_membership entity_id must be '<playlist_id>:<track_id>'",
                ));
            }
            apply_membership_upsert(
                tx,
                device_id,
                item.op,
                item.base_version,
                server_now,
                &membership,
            )
            .await
        }
        (MutationOp::Upsert, CatalogEntityType::TrackTag) => {
            let tag: TrackTag = serde_json::from_value(item.payload.clone())?;
            if format!("{}:{}", tag.track_id, tag.field_name) != item.entity_id {
                return Err(ServerError::bad_request(
                    "entity_id_mismatch",
                    "track_tag entity_id must be '<track_id>:<field_name>'",
                ));
            }
            if let Err(msg) = validate_track_tag_field(&tag.field_name, tag.field_value.as_deref())
            {
                return Err(ServerError::bad_request("invalid_tag_field", msg));
            }
            apply_track_tag_upsert(tx, device_id, item.base_version, server_now, &tag)
                .await?
                .into_json()
        }
        (MutationOp::Upsert, CatalogEntityType::CoverArt) => {
            let art: CoverArtBlob = serde_json::from_value(item.payload.clone())?;
            if art.art_hash != item.entity_id {
                return Err(ServerError::bad_request(
                    "entity_id_mismatch",
                    "cover_art entity_id does not match payload.art_hash",
                ));
            }
            if art.byte_size <= 0 {
                return Err(ServerError::bad_request(
                    "invalid_cover_art",
                    "cover_art byte_size must be positive",
                ));
            }
            let updated = apply_cover_art_upsert(tx, device_id, &art).await?;
            Ok(MutationOutcome::Applied {
                payload: serde_json::to_value(&updated)?,
                new_version: 1,
                op: MutationOp::Upsert,
                conflicts: Vec::new(),
                follow_ups: Vec::new(),
            })
        }
        (MutationOp::Upsert, CatalogEntityType::SyncConflict) => {
            let conflict: SyncConflict = serde_json::from_value(item.payload.clone())?;
            if conflict.conflict_id.to_string() != item.entity_id {
                return Err(ServerError::bad_request(
                    "entity_id_mismatch",
                    "sync_conflict entity_id does not match payload.conflict_id",
                ));
            }
            let persisted = insert_or_update_sync_conflict(tx, &conflict).await?;
            Ok(MutationOutcome::Applied {
                payload: serde_json::to_value(&persisted)?,
                new_version: 1,
                op: MutationOp::Upsert,
                conflicts: Vec::new(),
                follow_ups: Vec::new(),
            })
        }
        (MutationOp::Tombstone, CatalogEntityType::PlaylistMembership) => {
            let membership: PlaylistMembership = serde_json::from_value(item.payload.clone())?;
            if format!("{}:{}", membership.playlist_id, membership.track_id) != item.entity_id {
                return Err(ServerError::bad_request(
                    "entity_id_mismatch",
                    "playlist_membership entity_id must be '<playlist_id>:<track_id>'",
                ));
            }
            apply_membership_tombstone(
                tx,
                device_id,
                item.base_version,
                server_now,
                &membership,
                r2_keys_to_delete,
            )
            .await
        }
        (MutationOp::Tombstone, CatalogEntityType::Playlist) => {
            let playlist: Playlist = serde_json::from_value(item.payload.clone())?;
            if playlist.playlist_id.to_string() != item.entity_id {
                return Err(ServerError::bad_request(
                    "entity_id_mismatch",
                    "playlist entity_id does not match payload.playlist_id",
                ));
            }
            apply_playlist_tombstone(
                tx,
                device_id,
                item.base_version,
                server_now,
                &playlist,
                r2_keys_to_delete,
            )
            .await
        }
        (MutationOp::Tombstone, CatalogEntityType::Track) => {
            let track: Track = serde_json::from_value(item.payload.clone())?;
            if track.track_id.to_string() != item.entity_id {
                return Err(ServerError::bad_request(
                    "entity_id_mismatch",
                    "track entity_id does not match payload.track_id",
                ));
            }
            apply_track_tombstone(
                tx,
                device_id,
                item.base_version,
                server_now,
                &track,
                r2_keys_to_delete,
            )
            .await
        }
        (MutationOp::Tombstone | MutationOp::Resurrect, _) => Err(ServerError::bad_request(
            "unsupported_op",
            "operation is only supported for playlist, track, and playlist_membership",
        )),
    }
}

async fn persist_mutation_outcome(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    item: &MutationItem,
    outcome: MutationOutcome<serde_json::Value>,
) -> Result<(i64, i64), ServerError> {
    match outcome {
        MutationOutcome::Applied {
            payload,
            new_version,
            op,
            conflicts,
            follow_ups,
        } => {
            let mut max_seq = append_changelog(
                tx,
                item.entity_type,
                &item.entity_id,
                op,
                &payload,
                device_id,
            )
            .await?;
            if let Some(follow_up_seq) = append_follow_ups(tx, &follow_ups, device_id).await? {
                max_seq = max_seq.max(follow_up_seq);
            }
            for conflict in &conflicts {
                let conflict_seq = persist_conflict_and_changelog(tx, conflict, device_id).await?;
                max_seq = max_seq.max(conflict_seq);
            }
            Ok((max_seq, new_version))
        }
        MutationOutcome::KeptExisting {
            existing_version,
            conflicts,
            follow_ups,
        } => {
            let mut max_seq: i64 = append_follow_ups(tx, &follow_ups, device_id)
                .await?
                .unwrap_or_default();
            for conflict in &conflicts {
                let conflict_seq = persist_conflict_and_changelog(tx, conflict, device_id).await?;
                max_seq = max_seq.max(conflict_seq);
            }
            if max_seq == 0 {
                max_seq = current_catalog_seq(tx).await?.1;
            }
            Ok((max_seq, existing_version))
        }
    }
}

pub(crate) fn map_case_collision(
    err: sqlx::Error,
    entity_type: CatalogEntityType,
    entity_id: &str,
    colliding_name: &str,
) -> ServerError {
    if let Some(db_err) = err.as_database_error()
        && db_err.code().as_deref() == Some("23505")
        && matches!(
            db_err.constraint(),
            Some("playlists_active_name_ci" | "tracks_active_canonical_filename_ci")
        )
    {
        return ServerError::case_collision(
            entity_type,
            entity_id,
            colliding_name,
            db_err.message(),
        );
    }
    ServerError::Database(err)
}
