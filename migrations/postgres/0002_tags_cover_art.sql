CREATE TABLE cover_art_blobs (
    art_hash TEXT PRIMARY KEY,
    mime_type TEXT NOT NULL,
    byte_size BIGINT NOT NULL CHECK (byte_size > 0),
    r2_key TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE track_tags (
    track_id UUID NOT NULL REFERENCES tracks(track_id) ON DELETE CASCADE,
    field_name TEXT NOT NULL CHECK (field_name IN (
        'title', 'artist', 'album', 'album_artist',
        'track_number', 'disc_number', 'year', 'genre',
        'isrc', 'cover_art_hash', 'rating', 'notes'
    )),
    field_value TEXT,
    edited_at TIMESTAMPTZ NOT NULL,
    edited_by UUID NOT NULL REFERENCES devices(device_id),
    version BIGINT NOT NULL DEFAULT 1,
    PRIMARY KEY (track_id, field_name)
);

CREATE INDEX idx_track_tags_field
    ON track_tags (field_name)
    WHERE field_value IS NOT NULL;

ALTER TABLE catalog_changelog
    DROP CONSTRAINT IF EXISTS catalog_changelog_entity_type_check;

ALTER TABLE catalog_changelog
    ADD CONSTRAINT catalog_changelog_entity_type_check
    CHECK (entity_type IN ('playlist', 'track', 'playlist_membership', 'track_tag', 'cover_art'));
