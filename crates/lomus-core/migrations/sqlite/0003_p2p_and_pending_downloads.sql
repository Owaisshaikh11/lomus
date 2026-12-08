CREATE TABLE pending_downloads (
    blob_kind TEXT NOT NULL CHECK (blob_kind IN ('track', 'cover_art')),
    blob_id TEXT NOT NULL,
    expected_hash TEXT NOT NULL,
    codec TEXT,
    total_bytes INTEGER,
    downloaded_bytes INTEGER NOT NULL DEFAULT 0,
    part_path TEXT NOT NULL,
    last_error TEXT,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (blob_kind, blob_id)
);

CREATE TABLE peer_devices (
    device_id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    platform TEXT NOT NULL,
    tls_fingerprint TEXT,
    p2p_addr TEXT,
    updated_at TEXT NOT NULL
);
