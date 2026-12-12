use crate::error::ServerError;
use lomus_core::{BlobKind, CoverArtBlob};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

pub(super) async fn apply_cover_art_upsert(
    tx: &mut Transaction<'_, Postgres>,
    device_id: Uuid,
    art: &CoverArtBlob,
) -> Result<CoverArtBlob, ServerError> {
    let row = sqlx::query!(
        "INSERT INTO cover_art_blobs (art_hash, mime_type, byte_size, r2_key)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT(art_hash) DO UPDATE SET
            mime_type = excluded.mime_type,
            byte_size = excluded.byte_size
         RETURNING art_hash, mime_type, byte_size, r2_key, created_at",
        art.art_hash,
        art.mime_type,
        art.byte_size,
        art.r2_key,
    )
    .fetch_one(&mut **tx)
    .await?;

    record_blob_deliveries_for_upsert(tx, BlobKind::CoverArt, &row.art_hash, device_id).await?;

    Ok(CoverArtBlob {
        art_hash: row.art_hash,
        mime_type: row.mime_type,
        byte_size: row.byte_size,
        r2_key: row.r2_key,
        created_at: row.created_at,
    })
}

pub(super) async fn record_blob_deliveries_for_upsert(
    tx: &mut Transaction<'_, Postgres>,
    blob_kind: BlobKind,
    blob_id: &str,
    origin_device_id: Uuid,
) -> Result<(), ServerError> {
    let kind_str = blob_kind.as_str();
    sqlx::query!(
        "INSERT INTO blob_deliveries (blob_kind, blob_id, device_id, state, updated_at)
         VALUES ($1, $2, $3, 'delivered', now())
         ON CONFLICT (blob_kind, blob_id, device_id) DO UPDATE SET
            state = 'delivered',
            updated_at = now()",
        kind_str,
        blob_id,
        origin_device_id,
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        "INSERT INTO blob_deliveries (blob_kind, blob_id, device_id, state, updated_at)
         SELECT $1, $2, d.device_id, 'pending', now()
         FROM devices d
         WHERE d.revoked_at IS NULL
           AND d.device_id <> $3
         ON CONFLICT (blob_kind, blob_id, device_id) DO NOTHING",
        kind_str,
        blob_id,
        origin_device_id,
    )
    .execute(&mut **tx)
    .await?;

    Ok(())
}
