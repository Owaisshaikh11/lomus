CREATE TABLE devices (
    device_id UUID PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    platform TEXT NOT NULL,
    token_hash TEXT NOT NULL UNIQUE,
    tls_fingerprint TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    revoked_at TIMESTAMPTZ
);

CREATE TABLE tracks (
    track_id UUID PRIMARY KEY,
    codec TEXT NOT NULL,
    stream_hash TEXT NOT NULL,
    byte_size BIGINT NOT NULL,
    duration_ms BIGINT,
    sample_rate_hz INT,
    channels SMALLINT,
    bit_depth SMALLINT,
    canonical_filename TEXT NOT NULL,
    filename_edited_at TIMESTAMPTZ NOT NULL,
    filename_edited_by UUID NOT NULL REFERENCES devices(device_id),
    blob_state TEXT NOT NULL DEFAULT 'pending',
    date_added TIMESTAMPTZ NOT NULL DEFAULT now(),
    version BIGINT NOT NULL DEFAULT 1,
    deleted_at TIMESTAMPTZ,
    deleted_by UUID REFERENCES devices(device_id),
    UNIQUE (codec, stream_hash)
);

CREATE UNIQUE INDEX tracks_active_canonical_filename_ci
    ON tracks (LOWER(canonical_filename))
    WHERE deleted_at IS NULL;

CREATE TABLE playlists (
    playlist_id UUID PRIMARY KEY,
    name TEXT NOT NULL,
    name_edited_at TIMESTAMPTZ NOT NULL,
    name_edited_by UUID NOT NULL REFERENCES devices(device_id),
    version BIGINT NOT NULL DEFAULT 1,
    deleted_at TIMESTAMPTZ,
    deleted_by UUID REFERENCES devices(device_id)
);

CREATE UNIQUE INDEX playlists_active_name_ci
    ON playlists (LOWER(name))
    WHERE deleted_at IS NULL;

CREATE TABLE playlist_memberships (
    playlist_id UUID NOT NULL REFERENCES playlists(playlist_id),
    track_id UUID NOT NULL REFERENCES tracks(track_id),
    added_at TIMESTAMPTZ NOT NULL,
    added_by UUID NOT NULL REFERENCES devices(device_id),
    version BIGINT NOT NULL DEFAULT 1,
    deleted_at TIMESTAMPTZ,
    deleted_by UUID REFERENCES devices(device_id),
    PRIMARY KEY (playlist_id, track_id)
);

CREATE TABLE catalog_changelog (
    seq BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    entity_type TEXT NOT NULL CHECK (entity_type IN ('playlist', 'track', 'playlist_membership')),
    entity_id TEXT NOT NULL,
    op TEXT NOT NULL CHECK (op IN ('upsert', 'tombstone', 'resurrect')),
    payload JSONB NOT NULL,
    origin_device_id UUID NOT NULL REFERENCES devices(device_id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE device_sync_state (
    device_id UUID PRIMARY KEY REFERENCES devices(device_id),
    last_pulled_seq BIGINT NOT NULL DEFAULT 0,
    last_sync_at TIMESTAMPTZ,
    last_seen_ip TEXT
);

CREATE TABLE idempotency_keys (
    idempotency_key UUID PRIMARY KEY,
    device_id UUID NOT NULL REFERENCES devices(device_id),
    response_seq BIGINT NOT NULL,
    response_payload JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
