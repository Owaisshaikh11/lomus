use super::finish_tx;
use crate::error::CoreError;
use rusqlite::Connection;

const MIGRATIONS: &[(u32, &str)] = &[
    (
        1,
        include_str!("../../migrations/sqlite/0001_initial_local.sql"),
    ),
    (
        2,
        include_str!("../../migrations/sqlite/0002_tags_cover_art_and_fs_ops.sql"),
    ),
    (
        3,
        include_str!("../../migrations/sqlite/0003_p2p_and_pending_downloads.sql"),
    ),
    (
        4,
        include_str!("../../migrations/sqlite/0004_sync_conflicts.sql"),
    ),
    (
        5,
        include_str!("../../migrations/sqlite/0005_resurrection_conflicts.sql"),
    ),
    (
        6,
        include_str!("../../migrations/sqlite/0006_local_trash.sql"),
    ),
    (
        7,
        include_str!("../../migrations/sqlite/0007_duplicate_ignores.sql"),
    ),
    (
        8,
        include_str!("../../migrations/sqlite/0008_cover_art_dimensions.sql"),
    ),
];

pub(super) fn run_migrations(conn: &Connection) -> Result<(), CoreError> {
    conn.execute_batch("BEGIN IMMEDIATE;")?;
    let res = (|| -> Result<(), CoreError> {
        let current_version: u32 = conn.query_row("PRAGMA user_version;", [], |row| row.get(0))?;
        for &(version, sql) in MIGRATIONS {
            if version > current_version {
                conn.execute_batch(sql)?;
                conn.execute_batch(&format!("PRAGMA user_version = {version};"))?;
            }
        }
        Ok(())
    })();
    finish_tx(conn, res)
}
