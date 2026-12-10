use super::{LocalStore, parse_dt};
use crate::domain::{PendingFsOp, PendingFsOpKind, PendingFsOpPayload};
use crate::error::CoreError;
use chrono::Utc;
use rusqlite::{Connection, params};

impl LocalStore {
    pub fn list_pending_fs_ops(&self) -> Result<Vec<PendingFsOp>, CoreError> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT op_id, op_kind, payload_json, attempts, last_error, created_at
             FROM pending_fs_ops
             ORDER BY op_id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, String>(5)?,
            ))
        })?;
        let mut ops = Vec::new();
        for row in rows {
            let (op_id, op_kind, payload_json, attempts, last_error, created_at) = row?;
            ops.push(PendingFsOp {
                op_id,
                op_kind: PendingFsOpKind::parse(&op_kind).ok_or_else(|| {
                    CoreError::Sqlite(rusqlite::Error::FromSqlConversionFailure(
                        1,
                        rusqlite::types::Type::Text,
                        format!("unknown op_kind: {op_kind}").into(),
                    ))
                })?,
                payload: serde_json::from_str(&payload_json)?,
                attempts,
                last_error,
                created_at: parse_dt(&created_at)?,
            });
        }
        Ok(ops)
    }

    pub fn enqueue_pending_fs_op(
        &self,
        payload: &PendingFsOpPayload,
        attempts: i64,
        last_error: &str,
    ) -> Result<i64, CoreError> {
        let now = Utc::now().to_rfc3339();
        self.with_tx(|conn| enqueue_pending_fs_op_tx(conn, payload, attempts, last_error, &now))
    }

    pub fn remove_pending_fs_op(&self, op_id: i64) -> Result<(), CoreError> {
        self.with_tx(|conn| {
            conn.execute(
                "DELETE FROM pending_fs_ops WHERE op_id = ?1",
                params![op_id],
            )?;
            Ok(())
        })
    }

    pub fn record_pending_fs_op_error(
        &self,
        op_id: i64,
        attempts_delta: i64,
        last_error: &str,
    ) -> Result<(), CoreError> {
        self.with_tx(|conn| {
            conn.execute(
                "UPDATE pending_fs_ops
                 SET attempts = attempts + ?2,
                     last_error = ?3
                 WHERE op_id = ?1",
                params![op_id, attempts_delta, last_error],
            )?;
            Ok(())
        })
    }
}

pub(crate) fn enqueue_pending_fs_op_tx(
    conn: &Connection,
    payload: &PendingFsOpPayload,
    attempts: i64,
    last_error: &str,
    created_at: &str,
) -> Result<i64, CoreError> {
    conn.execute(
        "INSERT INTO pending_fs_ops (op_kind, payload_json, attempts, last_error, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            payload.kind().as_str(),
            serde_json::to_string(payload)?,
            attempts,
            last_error,
            created_at,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}
