-- Add sync_conflicts audit log and expand catalog_changelog entity_type check.

ALTER TABLE catalog_changelog
    DROP CONSTRAINT catalog_changelog_entity_type_check;

ALTER TABLE catalog_changelog
    ADD CONSTRAINT catalog_changelog_entity_type_check
    CHECK (entity_type IN (
        'playlist',
        'track',
        'playlist_membership',
        'track_tag',
        'cover_art',
        'sync_conflict'
    ));

CREATE TABLE sync_conflicts (
    conflict_id UUID PRIMARY KEY,
    conflict_kind TEXT NOT NULL CHECK (conflict_kind IN ('lww_collision', 'initial_divergence')),
    entity_type TEXT NOT NULL CHECK (entity_type IN ('track_tag', 'track', 'playlist')),
    entity_id TEXT NOT NULL,
    track_id UUID REFERENCES tracks(track_id) ON DELETE CASCADE,
    playlist_id UUID REFERENCES playlists(playlist_id) ON DELETE CASCADE,
    field_name TEXT NOT NULL,
    winning_value TEXT,
    winning_edited_at TIMESTAMPTZ,
    winning_device_id UUID REFERENCES devices(device_id),
    losing_value TEXT,
    losing_edited_at TIMESTAMPTZ,
    losing_device_id UUID REFERENCES devices(device_id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    resolved_at TIMESTAMPTZ,
    resolution TEXT CHECK (resolution IN ('accept_winner', 'revert_to_overwritten')),
    resolved_by UUID REFERENCES devices(device_id)
);

CREATE INDEX idx_sync_conflicts_unresolved
    ON sync_conflicts (created_at DESC)
    WHERE resolved_at IS NULL;

CREATE INDEX idx_sync_conflicts_resolved_at
    ON sync_conflicts (resolved_at ASC)
    WHERE resolved_at IS NOT NULL;

CREATE INDEX idx_sync_conflicts_cover_art_unresolved
    ON sync_conflicts (winning_value, losing_value)
    WHERE field_name = 'cover_art_hash' AND resolved_at IS NULL;
