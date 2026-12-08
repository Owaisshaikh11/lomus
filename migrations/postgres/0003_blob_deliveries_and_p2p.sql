CREATE TABLE blob_deliveries (
    blob_kind TEXT NOT NULL CHECK (blob_kind IN ('track', 'cover_art')),
    blob_id TEXT NOT NULL,
    device_id UUID NOT NULL REFERENCES devices(device_id) ON DELETE CASCADE,
    state TEXT NOT NULL CHECK (state IN ('pending', 'delivered', 'not_needed')),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (blob_kind, blob_id, device_id)
);

CREATE INDEX idx_blob_deliveries_device_state
    ON blob_deliveries (device_id, state);

ALTER TABLE device_sync_state
    ADD COLUMN p2p_addr TEXT;
