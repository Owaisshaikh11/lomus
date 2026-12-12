use crate::domain::{
    CatalogEntityType, MutationOp, Playlist, PlaylistMembership, SyncOutboxItem, Track, TrackTag,
};
use crate::error::CoreError;
use crate::store::{LocalStore, parse_dt};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, params};
use std::collections::HashSet;
use uuid::Uuid;

impl LocalStore {
    pub fn pending_outbox(&self) -> Result<Vec<SyncOutboxItem>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        read_pending_outbox(&conn)
    }

    pub fn remove_outbox_items(&self, outbox_ids: &[i64]) -> Result<(), CoreError> {
        if outbox_ids.is_empty() {
            return Ok(());
        }
        self.with_tx(|conn| {
            let mut stmt = conn.prepare("DELETE FROM sync_outbox WHERE outbox_id = ?1")?;
            for &id in outbox_ids {
                stmt.execute(params![id])?;
            }
            Ok(())
        })
    }

    pub fn record_outbox_error(
        &self,
        outbox_ids: &[i64],
        error_message: &str,
    ) -> Result<(), CoreError> {
        if outbox_ids.is_empty() {
            return Ok(());
        }
        self.with_tx(|conn| {
            let mut stmt = conn.prepare(
                "UPDATE sync_outbox
                 SET attempts = attempts + 1,
                     last_error = ?2
                 WHERE outbox_id = ?1",
            )?;
            for &id in outbox_ids {
                stmt.execute(params![id, error_message])?;
            }
            Ok(())
        })
    }
}

pub(crate) fn enqueue_outbox(
    conn: &Connection,
    entity_type: CatalogEntityType,
    entity_id: &str,
    op: MutationOp,
    base_version: i64,
    payload: serde_json::Value,
    created_at: DateTime<Utc>,
) -> Result<(), CoreError> {
    let idempotency_key = Uuid::new_v4();
    conn.execute(
        "INSERT INTO sync_outbox (
            idempotency_key, entity_type, entity_id, op, base_version, payload_json, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            idempotency_key.to_string(),
            entity_type.as_str(),
            entity_id,
            op.as_str(),
            base_version,
            serde_json::to_string(&payload)?,
            created_at.to_rfc3339(),
        ],
    )?;
    Ok(())
}

pub(crate) fn read_pending_outbox(conn: &Connection) -> Result<Vec<SyncOutboxItem>, CoreError> {
    let mut stmt = conn.prepare(
        "SELECT outbox_id, idempotency_key, entity_type, entity_id, op,
                base_version, payload_json, created_at, attempts, last_error
         FROM sync_outbox
         ORDER BY outbox_id ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, i64>(5)?,
            row.get::<_, String>(6)?,
            row.get::<_, String>(7)?,
            row.get::<_, i64>(8)?,
            row.get::<_, Option<String>>(9)?,
        ))
    })?;

    let mut items = Vec::new();
    for row in rows {
        let (
            outbox_id,
            idempotency_key,
            entity_type,
            entity_id,
            op,
            base_version,
            payload_json,
            created_at,
            attempts,
            last_error,
        ) = row?;
        items.push(SyncOutboxItem {
            outbox_id,
            idempotency_key: Uuid::parse_str(&idempotency_key)?,
            entity_type: CatalogEntityType::parse(&entity_type).ok_or_else(|| {
                CoreError::Sqlite(rusqlite::Error::FromSqlConversionFailure(
                    2,
                    rusqlite::types::Type::Text,
                    format!("unknown entity_type: {entity_type}").into(),
                ))
            })?,
            entity_id,
            op: MutationOp::parse(&op).ok_or_else(|| {
                CoreError::Sqlite(rusqlite::Error::FromSqlConversionFailure(
                    4,
                    rusqlite::types::Type::Text,
                    format!("unknown op: {op}").into(),
                ))
            })?,
            base_version,
            payload: serde_json::from_str(&payload_json)?,
            created_at: parse_dt(&created_at)?,
            attempts,
            last_error,
        });
    }
    Ok(items)
}

pub(crate) struct OutboxEntitySets {
    pub playlists: HashSet<Uuid>,
    pub tracks: HashSet<Uuid>,
    pub memberships: HashSet<(Uuid, Uuid)>,
    pub tags: HashSet<(Uuid, String)>,
}

pub(crate) fn extract_outbox_entity_sets(outbox: &[SyncOutboxItem]) -> OutboxEntitySets {
    let mut playlists = HashSet::new();
    let mut tracks = HashSet::new();
    let mut memberships = HashSet::new();
    let mut tags = HashSet::new();

    for item in outbox {
        match item.entity_type {
            CatalogEntityType::Playlist => {
                if let Ok(p) = serde_json::from_value::<Playlist>(item.payload.clone()) {
                    playlists.insert(p.playlist_id);
                }
            }
            CatalogEntityType::Track => {
                if let Ok(t) = serde_json::from_value::<Track>(item.payload.clone()) {
                    tracks.insert(t.track_id);
                }
            }
            CatalogEntityType::PlaylistMembership => {
                if let Ok(m) = serde_json::from_value::<PlaylistMembership>(item.payload.clone()) {
                    memberships.insert((m.playlist_id, m.track_id));
                    tracks.insert(m.track_id);
                }
            }
            CatalogEntityType::TrackTag => {
                if let Ok(tag) = serde_json::from_value::<TrackTag>(item.payload.clone()) {
                    tracks.insert(tag.track_id);
                    tags.insert((tag.track_id, tag.field_name));
                }
            }
            CatalogEntityType::CoverArt | CatalogEntityType::SyncConflict => {}
        }
    }

    OutboxEntitySets {
        playlists,
        tracks,
        memberships,
        tags,
    }
}
