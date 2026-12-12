CREATE TABLE pairing_codes (
    code_id UUID PRIMARY KEY,
    code_hash TEXT NOT NULL UNIQUE,
    created_by UUID NOT NULL REFERENCES devices(device_id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL,
    used_at TIMESTAMPTZ,
    used_by UUID REFERENCES devices(device_id)
);

CREATE INDEX pairing_codes_expires_at_idx
    ON pairing_codes (expires_at)
    WHERE used_at IS NULL;

-- Allow a revoked/replaced Device's name to be reused when re-pairing.
ALTER TABLE devices DROP CONSTRAINT devices_name_key;
CREATE UNIQUE INDEX devices_active_name_unique
    ON devices (name)
    WHERE revoked_at IS NULL;
