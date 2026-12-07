CREATE TABLE track_tags (
    track_id TEXT NOT NULL REFERENCES tracks(track_id) ON DELETE CASCADE,
    field_name TEXT NOT NULL CHECK (field_name IN (
        'title', 'artist', 'album', 'album_artist',
        'track_number', 'disc_number', 'year', 'genre',
        'isrc', 'cover_art_hash', 'rating', 'notes'
    )),
    field_value TEXT,
    edited_at TEXT NOT NULL,
    edited_by TEXT NOT NULL,
    version INTEGER NOT NULL,
    PRIMARY KEY (track_id, field_name)
);

CREATE TABLE cover_art_blobs (
    art_hash TEXT PRIMARY KEY,
    mime_type TEXT NOT NULL,
    byte_size INTEGER NOT NULL,
    local_cached_path TEXT
);

ALTER TABLE local_files ADD COLUMN last_tags_digest TEXT NOT NULL DEFAULT '';

CREATE TABLE pending_fs_ops (
    op_id INTEGER PRIMARY KEY AUTOINCREMENT,
    op_kind TEXT NOT NULL CHECK (op_kind IN ('write_tags', 'rename_file', 'rename_dir')),
    payload_json TEXT NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    last_error TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE sync_outbox_v2 (
    outbox_id INTEGER PRIMARY KEY AUTOINCREMENT,
    idempotency_key TEXT NOT NULL UNIQUE,
    entity_type TEXT NOT NULL CHECK (entity_type IN ('playlist', 'track', 'playlist_membership', 'track_tag', 'cover_art')),
    entity_id TEXT NOT NULL,
    op TEXT NOT NULL CHECK (op IN ('upsert', 'tombstone')),
    base_version INTEGER NOT NULL,
    payload_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    last_error TEXT
);

INSERT INTO sync_outbox_v2 (
    outbox_id, idempotency_key, entity_type, entity_id, op,
    base_version, payload_json, created_at, attempts, last_error
)
SELECT
    outbox_id, idempotency_key, entity_type, entity_id, op,
    base_version, payload_json, created_at, attempts, last_error
FROM sync_outbox;

DROP TABLE sync_outbox;
ALTER TABLE sync_outbox_v2 RENAME TO sync_outbox;
