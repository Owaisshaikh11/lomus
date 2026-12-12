-- Add synced duplicate_ignores table and expand catalog_changelog entity_type check.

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
        'sync_conflict',
        'duplicate_ignore'
    ));

CREATE TABLE duplicate_ignores (
    track_a_id UUID NOT NULL REFERENCES tracks(track_id) ON DELETE CASCADE,
    track_b_id UUID NOT NULL REFERENCES tracks(track_id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (track_a_id, track_b_id),
    CHECK (track_a_id < track_b_id)
);
