-- Add synced duplicate_ignores table and allow 'duplicate_ignore' in sync_outbox.

CREATE TABLE duplicate_ignores (
    track_a_id TEXT NOT NULL REFERENCES tracks(track_id) ON DELETE CASCADE,
    track_b_id TEXT NOT NULL REFERENCES tracks(track_id) ON DELETE CASCADE,
    created_at TEXT NOT NULL,
    PRIMARY KEY (track_a_id, track_b_id),
    CHECK (track_a_id < track_b_id)
);

CREATE TABLE sync_outbox_v5 (
    outbox_id INTEGER PRIMARY KEY AUTOINCREMENT,
    idempotency_key TEXT NOT NULL UNIQUE,
    entity_type TEXT NOT NULL CHECK (entity_type IN (
        'playlist', 'track', 'playlist_membership', 'track_tag', 'cover_art',
        'sync_conflict', 'duplicate_ignore'
    )),
    entity_id TEXT NOT NULL,
    op TEXT NOT NULL CHECK (op IN ('upsert', 'tombstone', 'resurrect')),
    base_version INTEGER NOT NULL,
    payload_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    last_error TEXT
);

INSERT INTO sync_outbox_v5
SELECT * FROM sync_outbox;

DROP TABLE sync_outbox;
ALTER TABLE sync_outbox_v5 RENAME TO sync_outbox;
CREATE INDEX idx_sync_outbox_created ON sync_outbox(outbox_id);
