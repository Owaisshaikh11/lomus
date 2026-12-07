CREATE TABLE local_state (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE tracks (
    track_id TEXT PRIMARY KEY,
    codec TEXT NOT NULL,
    stream_hash TEXT NOT NULL,
    byte_size INTEGER NOT NULL,
    duration_ms INTEGER,
    sample_rate_hz INTEGER,
    channels INTEGER,
    bit_depth INTEGER,
    canonical_filename TEXT NOT NULL,
    filename_edited_at TEXT NOT NULL,
    filename_edited_by TEXT NOT NULL,
    blob_state TEXT NOT NULL,
    date_added TEXT NOT NULL,
    version INTEGER NOT NULL,
    deleted_at TEXT,
    deleted_by TEXT,
    UNIQUE (codec, stream_hash)
);

CREATE UNIQUE INDEX tracks_active_canonical_filename_ci
    ON tracks (LOWER(canonical_filename))
    WHERE deleted_at IS NULL;

CREATE TABLE playlists (
    playlist_id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    name_edited_at TEXT NOT NULL,
    name_edited_by TEXT NOT NULL,
    version INTEGER NOT NULL,
    deleted_at TEXT,
    deleted_by TEXT
);

CREATE UNIQUE INDEX playlists_active_name_ci
    ON playlists (LOWER(name))
    WHERE deleted_at IS NULL;

CREATE TABLE playlist_memberships (
    playlist_id TEXT NOT NULL REFERENCES playlists(playlist_id),
    track_id TEXT NOT NULL REFERENCES tracks(track_id),
    added_at TEXT NOT NULL,
    added_by TEXT NOT NULL,
    version INTEGER NOT NULL,
    deleted_at TEXT,
    deleted_by TEXT,
    PRIMARY KEY (playlist_id, track_id)
);

CREATE TABLE local_files (
    relative_path TEXT PRIMARY KEY,
    playlist_name TEXT NOT NULL,
    filename TEXT NOT NULL,
    file_size INTEGER NOT NULL,
    mtime_ns INTEGER NOT NULL,
    codec TEXT NOT NULL,
    stream_hash TEXT NOT NULL,
    track_id TEXT REFERENCES tracks(track_id),
    last_seen_scan_id INTEGER NOT NULL
);

CREATE TABLE sync_outbox (
    outbox_id INTEGER PRIMARY KEY AUTOINCREMENT,
    idempotency_key TEXT NOT NULL UNIQUE,
    entity_type TEXT NOT NULL CHECK (entity_type IN ('playlist', 'track', 'playlist_membership')),
    entity_id TEXT NOT NULL,
    op TEXT NOT NULL CHECK (op IN ('upsert', 'tombstone')),
    base_version INTEGER NOT NULL,
    payload_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    last_error TEXT
);
