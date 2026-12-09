CREATE TABLE r2_staged_blobs (
    blob_kind TEXT NOT NULL CHECK (blob_kind IN ('track', 'cover_art')),
    blob_id TEXT NOT NULL,
    r2_key TEXT NOT NULL UNIQUE,
    byte_size BIGINT NOT NULL CHECK (byte_size > 0),
    staged_by UUID NOT NULL REFERENCES devices(device_id),
    staged_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_accessed_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (blob_kind, blob_id)
);

CREATE INDEX idx_r2_staged_blobs_lru
    ON r2_staged_blobs (last_accessed_at ASC);

CREATE INDEX idx_r2_staged_blobs_staged_at
    ON r2_staged_blobs (staged_at ASC);
