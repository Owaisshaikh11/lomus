-- Mirror sync_conflicts locally and permit sync_conflict entries in sync_outbox.

CREATE TABLE sync_conflicts (
    conflict_id TEXT PRIMARY KEY,
    conflict_kind TEXT NOT NULL CHECK (conflict_kind IN ('lww_collision', 'initial_divergence')),
    entity_type TEXT NOT NULL CHECK (entity_type IN ('track_tag', 'track', 'playlist')),
    entity_id TEXT NOT NULL,
    track_id TEXT REFERENCES tracks(track_id) ON DELETE CASCADE,
    playlist_id TEXT REFERENCES playlists(playlist_id) ON DELETE CASCADE,
    field_name TEXT NOT NULL,
    winning_value TEXT,
    winning_edited_at TEXT,
    winning_device_id TEXT,
    losing_value TEXT,
    losing_edited_at TEXT,
    losing_device_id TEXT,
    created_at TEXT NOT NULL,
    resolved_at TEXT,
    resolution TEXT CHECK (resolution IN ('accept_winner', 'revert_to_overwritten')),
    resolved_by TEXT
);

CREATE INDEX idx_sync_conflicts_unresolved
    ON sync_conflicts (created_at DESC)
    WHERE resolved_at IS NULL;

CREATE INDEX idx_sync_conflicts_resolved_at
    ON sync_conflicts (resolved_at ASC)
    WHERE resolved_at IS NOT NULL;

CREATE TABLE sync_outbox_v3 (
    outbox_id INTEGER PRIMARY KEY AUTOINCREMENT,
    idempotency_key TEXT NOT NULL UNIQUE,
    entity_type TEXT NOT NULL CHECK (entity_type IN (
        'playlist', 'track', 'playlist_membership', 'track_tag', 'cover_art', 'sync_conflict'
    )),
    entity_id TEXT NOT NULL,
    op TEXT NOT NULL CHECK (op IN ('upsert', 'tombstone')),
    base_version INTEGER NOT NULL,
    payload_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    last_error TEXT
);

INSERT INTO sync_outbox_v3 (
    outbox_id, idempotency_key, entity_type, entity_id, op,
    base_version, payload_json, created_at, attempts, last_error
)
SELECT
    outbox_id, idempotency_key, entity_type, entity_id, op,
    base_version, payload_json, created_at, attempts, last_error
FROM sync_outbox;

DROP TABLE sync_outbox;
ALTER TABLE sync_outbox_v3 RENAME TO sync_outbox;
CREATE INDEX idx_sync_outbox_created ON sync_outbox(outbox_id);
