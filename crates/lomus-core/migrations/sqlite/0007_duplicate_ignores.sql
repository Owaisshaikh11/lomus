-- Add synced duplicate_ignores table enforcing track_a_id < track_b_id.

CREATE TABLE duplicate_ignores (
    track_a_id TEXT NOT NULL REFERENCES tracks(track_id) ON DELETE CASCADE,
    track_b_id TEXT NOT NULL REFERENCES tracks(track_id) ON DELETE CASCADE,
    created_at TEXT NOT NULL,
    PRIMARY KEY (track_a_id, track_b_id),
    CHECK (track_a_id < track_b_id)
);
