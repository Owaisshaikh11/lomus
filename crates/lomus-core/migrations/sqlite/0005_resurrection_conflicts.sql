-- Allow resurrection notices in sync_conflicts and 'resurrect' op in sync_outbox.

CREATE TABLE sync_conflicts_v2 (
    conflict_id TEXT PRIMARY KEY,
    conflict_kind TEXT NOT NULL CHECK (conflict_kind IN ('lww_collision', 'initial_divergence', 'resurrection')),
    entity_type TEXT NOT NULL CHECK (entity_type IN ('track_tag', 'track', 'playlist', 'playlist_membership')),
    entity_id TEXT NOT NULL,
    track_id TEXT,
    playlist_id TEXT,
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

INSERT INTO sync_conflicts_v2
SELECT * FROM sync_conflicts;

DROP TABLE sync_conflicts;
ALTER TABLE sync_conflicts_v2 RENAME TO sync_conflicts;

CREATE INDEX idx_sync_conflicts_unresolved
    ON sync_conflicts (created_at DESC)
    WHERE resolved_at IS NULL;

CREATE INDEX idx_sync_conflicts_resolved_at
    ON sync_conflicts (resolved_at ASC)
    WHERE resolved_at IS NOT NULL;

CREATE TABLE sync_outbox_v4 (
    outbox_id INTEGER PRIMARY KEY AUTOINCREMENT,
    idempotency_key TEXT NOT NULL UNIQUE,
    entity_type TEXT NOT NULL CHECK (entity_type IN (
        'playlist', 'track', 'playlist_membership', 'track_tag', 'cover_art', 'sync_conflict'
    )),
    entity_id TEXT NOT NULL,
    op TEXT NOT NULL CHECK (op IN ('upsert', 'tombstone', 'resurrect')),
    base_version INTEGER NOT NULL,
    payload_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    last_error TEXT
);

INSERT INTO sync_outbox_v4
SELECT * FROM sync_outbox;

DROP TABLE sync_outbox;
ALTER TABLE sync_outbox_v4 RENAME TO sync_outbox;
CREATE INDEX idx_sync_outbox_created ON sync_outbox(outbox_id);
