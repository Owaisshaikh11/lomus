use super::LocalStore;
use crate::domain::{
    CONFLICT_PRUNE_DAYS, CatalogEntityType, ConflictKind, ConflictResolution, SyncConflict,
};
use crate::error::CoreError;
use chrono::{DateTime, Duration, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

impl LocalStore {
    pub fn record_sync_conflict(&self, conflict: &SyncConflict) -> Result<(), CoreError> {
        self.with_tx(|conn| upsert_local_sync_conflict(conn, conflict))
    }

    pub fn get_sync_conflict(&self, conflict_id: Uuid) -> Result<Option<SyncConflict>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT conflict_id, conflict_kind, entity_type, entity_id, track_id, playlist_id,
                    field_name, winning_value, winning_edited_at, winning_device_id,
                    losing_value, losing_edited_at, losing_device_id,
                    created_at, resolved_at, resolution, resolved_by
             FROM sync_conflicts
             WHERE conflict_id = ?1",
        )?;
        stmt.query_row(params![conflict_id.to_string()], map_sync_conflict_row)
            .optional()
            .map_err(CoreError::from)
    }

    pub fn list_sync_conflicts(
        &self,
        include_resolved: bool,
    ) -> Result<Vec<SyncConflict>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        list_sync_conflicts_conn(&conn, include_resolved)
    }

    /// Prunes resolved `sync_conflicts` entries whose `resolved_at` is older than 30 days.
    pub fn prune_resolved_conflicts(&self, now: DateTime<Utc>) -> Result<usize, CoreError> {
        let cutoff = (now - Duration::days(CONFLICT_PRUNE_DAYS)).to_rfc3339();
        self.with_tx(|conn| {
            let deleted = conn.execute(
                "DELETE FROM sync_conflicts
                 WHERE resolved_at IS NOT NULL AND resolved_at < ?1",
                params![cutoff],
            )?;
            Ok(deleted)
        })
    }
}

pub(crate) fn list_sync_conflicts_conn(
    conn: &Connection,
    include_resolved: bool,
) -> Result<Vec<SyncConflict>, CoreError> {
    let sql = if include_resolved {
        "SELECT conflict_id, conflict_kind, entity_type, entity_id, track_id, playlist_id,
                field_name, winning_value, winning_edited_at, winning_device_id,
                losing_value, losing_edited_at, losing_device_id,
                created_at, resolved_at, resolution, resolved_by
         FROM sync_conflicts
         ORDER BY created_at DESC, conflict_id ASC"
    } else {
        "SELECT conflict_id, conflict_kind, entity_type, entity_id, track_id, playlist_id,
                field_name, winning_value, winning_edited_at, winning_device_id,
                losing_value, losing_edited_at, losing_device_id,
                created_at, resolved_at, resolution, resolved_by
         FROM sync_conflicts
         WHERE resolved_at IS NULL
         ORDER BY created_at DESC, conflict_id ASC"
    };
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map([], map_sync_conflict_row)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

pub(crate) fn upsert_local_sync_conflict(
    conn: &Connection,
    conflict: &SyncConflict,
) -> Result<(), CoreError> {
    conn.execute(
        "INSERT INTO sync_conflicts (
            conflict_id, conflict_kind, entity_type, entity_id, track_id, playlist_id,
            field_name, winning_value, winning_edited_at, winning_device_id,
            losing_value, losing_edited_at, losing_device_id,
            created_at, resolved_at, resolution, resolved_by
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
         ON CONFLICT(conflict_id) DO UPDATE SET
            conflict_kind = excluded.conflict_kind,
            entity_type = excluded.entity_type,
            entity_id = excluded.entity_id,
            track_id = excluded.track_id,
            playlist_id = excluded.playlist_id,
            field_name = excluded.field_name,
            winning_value = excluded.winning_value,
            winning_edited_at = excluded.winning_edited_at,
            winning_device_id = excluded.winning_device_id,
            losing_value = excluded.losing_value,
            losing_edited_at = excluded.losing_edited_at,
            losing_device_id = excluded.losing_device_id,
            resolved_at = COALESCE(excluded.resolved_at, sync_conflicts.resolved_at),
            resolution = COALESCE(excluded.resolution, sync_conflicts.resolution),
            resolved_by = COALESCE(excluded.resolved_by, sync_conflicts.resolved_by)",
        params![
            conflict.conflict_id.to_string(),
            conflict.conflict_kind.as_str(),
            conflict.entity_type.as_str(),
            conflict.entity_id,
            conflict.track_id.map(|id| id.to_string()),
            conflict.playlist_id.map(|id| id.to_string()),
            conflict.field_name,
            conflict.winning_value,
            conflict.winning_edited_at.map(|dt| dt.to_rfc3339()),
            conflict.winning_device_id.map(|id| id.to_string()),
            conflict.losing_value,
            conflict.losing_edited_at.map(|dt| dt.to_rfc3339()),
            conflict.losing_device_id.map(|id| id.to_string()),
            conflict.created_at.to_rfc3339(),
            conflict.resolved_at.map(|dt| dt.to_rfc3339()),
            conflict.resolution.map(|r| r.as_str().to_string()),
            conflict.resolved_by.map(|id| id.to_string()),
        ],
    )?;
    Ok(())
}

fn map_sync_conflict_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SyncConflict> {
    let parse_uuid_col = |idx: usize, raw: String| -> rusqlite::Result<Uuid> {
        Uuid::parse_str(&raw).map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(
                idx,
                rusqlite::types::Type::Text,
                Box::new(err),
            )
        })
    };
    let parse_opt_uuid = |idx: usize, raw: Option<String>| -> rusqlite::Result<Option<Uuid>> {
        raw.map(|v| parse_uuid_col(idx, v)).transpose()
    };
    let parse_dt_col = |idx: usize, raw: String| -> rusqlite::Result<DateTime<Utc>> {
        DateTime::parse_from_rfc3339(&raw)
            .map(|dt| dt.with_timezone(&Utc))
            .map_err(|err| {
                rusqlite::Error::FromSqlConversionFailure(
                    idx,
                    rusqlite::types::Type::Text,
                    Box::new(err),
                )
            })
    };
    let parse_opt_dt =
        |idx: usize, raw: Option<String>| -> rusqlite::Result<Option<DateTime<Utc>>> {
            raw.map(|v| parse_dt_col(idx, v)).transpose()
        };

    let conflict_id = parse_uuid_col(0, row.get::<_, String>(0)?)?;
    let kind_raw = row.get::<_, String>(1)?;
    let conflict_kind = ConflictKind::parse(&kind_raw).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            1,
            rusqlite::types::Type::Text,
            format!("unknown conflict_kind: {kind_raw}").into(),
        )
    })?;
    let entity_raw = row.get::<_, String>(2)?;
    let entity_type = CatalogEntityType::parse(&entity_raw).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            2,
            rusqlite::types::Type::Text,
            format!("unknown entity_type: {entity_raw}").into(),
        )
    })?;
    let entity_id = row.get::<_, String>(3)?;
    let track_id = parse_opt_uuid(4, row.get::<_, Option<String>>(4)?)?;
    let playlist_id = parse_opt_uuid(5, row.get::<_, Option<String>>(5)?)?;
    let field_name = row.get::<_, String>(6)?;
    let winning_value = row.get::<_, Option<String>>(7)?;
    let winning_edited_at = parse_opt_dt(8, row.get::<_, Option<String>>(8)?)?;
    let winning_device_id = parse_opt_uuid(9, row.get::<_, Option<String>>(9)?)?;
    let losing_value = row.get::<_, Option<String>>(10)?;
    let losing_edited_at = parse_opt_dt(11, row.get::<_, Option<String>>(11)?)?;
    let losing_device_id = parse_opt_uuid(12, row.get::<_, Option<String>>(12)?)?;
    let created_at = parse_dt_col(13, row.get::<_, String>(13)?)?;
    let resolved_at = parse_opt_dt(14, row.get::<_, Option<String>>(14)?)?;
    let resolution = row
        .get::<_, Option<String>>(15)?
        .map(|raw| {
            ConflictResolution::parse(&raw).ok_or_else(|| {
                rusqlite::Error::FromSqlConversionFailure(
                    15,
                    rusqlite::types::Type::Text,
                    format!("unknown resolution: {raw}").into(),
                )
            })
        })
        .transpose()?;
    let resolved_by = parse_opt_uuid(16, row.get::<_, Option<String>>(16)?)?;

    Ok(SyncConflict {
        conflict_id,
        conflict_kind,
        entity_type,
        entity_id,
        track_id,
        playlist_id,
        field_name,
        winning_value,
        winning_edited_at,
        winning_device_id,
        losing_value,
        losing_edited_at,
        losing_device_id,
        created_at,
        resolved_at,
        resolution,
        resolved_by,
    })
}
