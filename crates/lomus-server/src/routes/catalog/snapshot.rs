use super::current_catalog_seq;
use super::lww::SyncConflictRow;
use crate::AppState;
use crate::auth::AuthenticatedDevice;
use crate::error::ServerError;
use axum::Json;
use axum::extract::State;
use lomus_core::{
    CatalogSnapshotResponse, CoverArtBlob, DuplicateIgnore, Playlist, PlaylistMembership, Track,
    TrackTag,
};

/// `GET /catalog/snapshot` — returns a consistent full snapshot of all live **Catalog** entities.
pub async fn get_snapshot(
    State(state): State<AppState>,
    device: AuthenticatedDevice,
) -> Result<Json<CatalogSnapshotResponse>, ServerError> {
    let mut tx = state.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *tx)
        .await?;

    let (_, current_seq) = current_catalog_seq(&mut tx).await?;

    let playlist_rows = sqlx::query!(
        "SELECT playlist_id, name, name_edited_at, name_edited_by, version, deleted_at, deleted_by
         FROM playlists
         WHERE deleted_at IS NULL
         ORDER BY playlist_id ASC"
    )
    .fetch_all(&mut *tx)
    .await?;
    let playlists = playlist_rows
        .into_iter()
        .map(|row| Playlist {
            playlist_id: row.playlist_id,
            name: row.name,
            name_edited_at: row.name_edited_at,
            name_edited_by: row.name_edited_by,
            version: row.version,
            deleted_at: row.deleted_at,
            deleted_by: row.deleted_by,
        })
        .collect();

    let track_rows = sqlx::query!(
        "SELECT track_id, codec, stream_hash, byte_size, duration_ms, sample_rate_hz,
                channels, bit_depth, canonical_filename, filename_edited_at, filename_edited_by,
                blob_state, date_added, version, deleted_at, deleted_by
         FROM tracks
         WHERE deleted_at IS NULL
         ORDER BY track_id ASC"
    )
    .fetch_all(&mut *tx)
    .await?;
    let tracks = track_rows
        .into_iter()
        .map(|row| Track {
            track_id: row.track_id,
            codec: row.codec,
            stream_hash: row.stream_hash,
            byte_size: row.byte_size,
            duration_ms: row.duration_ms,
            sample_rate_hz: row.sample_rate_hz,
            channels: row.channels,
            bit_depth: row.bit_depth,
            canonical_filename: row.canonical_filename,
            filename_edited_at: row.filename_edited_at,
            filename_edited_by: row.filename_edited_by,
            blob_state: row.blob_state,
            date_added: row.date_added,
            version: row.version,
            deleted_at: row.deleted_at,
            deleted_by: row.deleted_by,
        })
        .collect();

    let membership_rows = sqlx::query!(
        "SELECT pm.playlist_id, pm.track_id, pm.added_at, pm.added_by, pm.version,
                pm.deleted_at, pm.deleted_by
         FROM playlist_memberships pm
         JOIN playlists p ON p.playlist_id = pm.playlist_id AND p.deleted_at IS NULL
         JOIN tracks t ON t.track_id = pm.track_id AND t.deleted_at IS NULL
         WHERE pm.deleted_at IS NULL
         ORDER BY pm.playlist_id ASC, pm.track_id ASC"
    )
    .fetch_all(&mut *tx)
    .await?;
    let playlist_memberships = membership_rows
        .into_iter()
        .map(|row| PlaylistMembership {
            playlist_id: row.playlist_id,
            track_id: row.track_id,
            added_at: row.added_at,
            added_by: row.added_by,
            version: row.version,
            deleted_at: row.deleted_at,
            deleted_by: row.deleted_by,
        })
        .collect();

    let tag_rows = sqlx::query!(
        "SELECT tt.track_id, tt.field_name, tt.field_value, tt.edited_at, tt.edited_by, tt.version
         FROM track_tags tt
         JOIN tracks t ON t.track_id = tt.track_id
         WHERE t.deleted_at IS NULL
         ORDER BY tt.track_id ASC, tt.field_name ASC"
    )
    .fetch_all(&mut *tx)
    .await?;
    let track_tags = tag_rows
        .into_iter()
        .map(|row| TrackTag {
            track_id: row.track_id,
            field_name: row.field_name,
            field_value: row.field_value,
            edited_at: row.edited_at,
            edited_by: row.edited_by,
            version: row.version,
        })
        .collect();

    let cover_rows = sqlx::query!(
        "SELECT art_hash, mime_type, byte_size, r2_key, created_at
         FROM cover_art_blobs
         ORDER BY art_hash ASC"
    )
    .fetch_all(&mut *tx)
    .await?;
    let cover_art_blobs = cover_rows
        .into_iter()
        .map(|row| CoverArtBlob {
            art_hash: row.art_hash,
            mime_type: row.mime_type,
            byte_size: row.byte_size,
            r2_key: row.r2_key,
            created_at: row.created_at,
        })
        .collect();

    let conflict_rows = sqlx::query_as!(
        SyncConflictRow,
        "SELECT conflict_id, conflict_kind, entity_type, entity_id, track_id, playlist_id,
                field_name, winning_value, winning_edited_at, winning_device_id,
                losing_value, losing_edited_at, losing_device_id,
                created_at, resolved_at, resolution, resolved_by
         FROM sync_conflicts
         ORDER BY created_at ASC, conflict_id ASC"
    )
    .fetch_all(&mut *tx)
    .await?;
    let mut sync_conflicts = Vec::with_capacity(conflict_rows.len());
    for row in conflict_rows {
        sync_conflicts.push(row.into_sync_conflict()?);
    }

    let duplicate_ignore_rows = sqlx::query!(
        "SELECT di.track_a_id, di.track_b_id, di.created_at
         FROM duplicate_ignores di
         JOIN tracks ta ON ta.track_id = di.track_a_id AND ta.deleted_at IS NULL
         JOIN tracks tb ON tb.track_id = di.track_b_id AND tb.deleted_at IS NULL
         ORDER BY di.track_a_id ASC, di.track_b_id ASC"
    )
    .fetch_all(&mut *tx)
    .await?;
    let duplicate_ignores = duplicate_ignore_rows
        .into_iter()
        .map(|row| DuplicateIgnore {
            track_a_id: row.track_a_id,
            track_b_id: row.track_b_id,
            created_at: row.created_at,
        })
        .collect();

    sqlx::query!(
        "UPDATE device_sync_state SET last_sync_at = now() WHERE device_id = $1",
        device.device_id,
    )
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok(Json(CatalogSnapshotResponse {
        current_seq,
        playlists,
        tracks,
        playlist_memberships,
        track_tags,
        cover_art_blobs,
        sync_conflicts,
        duplicate_ignores,
    }))
}
