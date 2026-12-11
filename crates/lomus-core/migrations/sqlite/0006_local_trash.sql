-- Track quarantined files in <Library Root>/.lomus/trash/ and expand pending_fs_ops kinds.

CREATE TABLE local_trash (
    trash_id INTEGER PRIMARY KEY AUTOINCREMENT,
    track_id TEXT NOT NULL UNIQUE,
    codec TEXT NOT NULL,
    stream_hash TEXT NOT NULL,
    original_relative_path TEXT NOT NULL,
    trash_relative_path TEXT NOT NULL UNIQUE,
    byte_size INTEGER NOT NULL,
    trashed_at TEXT NOT NULL
);

CREATE INDEX idx_local_trash_trashed_at ON local_trash(trashed_at ASC);

CREATE TABLE pending_fs_ops_v2 (
    op_id INTEGER PRIMARY KEY AUTOINCREMENT,
    op_kind TEXT NOT NULL CHECK (op_kind IN (
        'write_tags', 'rename_file', 'rename_dir', 'delete_file', 'move_to_trash'
    )),
    payload_json TEXT NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    last_error TEXT,
    created_at TEXT NOT NULL
);

INSERT INTO pending_fs_ops_v2 (
    op_id, op_kind, payload_json, attempts, last_error, created_at
)
SELECT op_id, op_kind, payload_json, attempts, last_error, created_at
FROM pending_fs_ops;

DROP TABLE pending_fs_ops;
ALTER TABLE pending_fs_ops_v2 RENAME TO pending_fs_ops;
