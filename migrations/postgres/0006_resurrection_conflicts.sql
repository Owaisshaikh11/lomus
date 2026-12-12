-- Allow resurrection notices and playlist_membership references in sync_conflicts.

ALTER TABLE sync_conflicts
    DROP CONSTRAINT sync_conflicts_conflict_kind_check;

ALTER TABLE sync_conflicts
    ADD CONSTRAINT sync_conflicts_conflict_kind_check
    CHECK (conflict_kind IN ('lww_collision', 'initial_divergence', 'resurrection'));

ALTER TABLE sync_conflicts
    DROP CONSTRAINT sync_conflicts_entity_type_check;

ALTER TABLE sync_conflicts
    ADD CONSTRAINT sync_conflicts_entity_type_check
    CHECK (entity_type IN ('track_tag', 'track', 'playlist', 'playlist_membership'));
