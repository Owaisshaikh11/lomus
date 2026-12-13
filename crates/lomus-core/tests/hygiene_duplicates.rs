use chrono::{TimeZone, Utc};
use lomus_core::{
    CatalogDeltaEntry, CatalogEntityType, ConflictKind, DuplicateIgnore, DuplicateMatchReason,
    LocalStore, LocalTrashEntry, MissingTagField, MissingTagTier, MutationOp, Playlist,
    PlaylistMembership, SyncConflict, Track, TrackTag,
};
use tempfile::TempDir;
use uuid::Uuid;

fn make_track(
    track_id: Uuid,
    codec: &str,
    canonical_filename: &str,
    duration_ms: Option<i64>,
) -> Track {
    let ts = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
    Track {
        track_id,
        codec: codec.to_string(),
        stream_hash: format!("hash-{track_id}"),
        byte_size: 1_000_000,
        duration_ms,
        sample_rate_hz: Some(44_100),
        channels: Some(2),
        bit_depth: Some(16),
        canonical_filename: canonical_filename.to_string(),
        filename_edited_at: ts,
        filename_edited_by: Uuid::nil(),
        blob_state: "available".to_string(),
        date_added: ts,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    }
}

fn seed_deltas(
    store: &LocalStore,
    items: Vec<(CatalogEntityType, String, MutationOp, serde_json::Value)>,
) {
    let ts = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
    let deltas: Vec<CatalogDeltaEntry> = items
        .into_iter()
        .enumerate()
        .map(
            |(idx, (entity_type, entity_id, op, payload))| CatalogDeltaEntry {
                seq: (idx + 1) as i64,
                entity_type,
                entity_id,
                op,
                payload,
                origin_device_id: Uuid::nil(),
                created_at: ts,
            },
        )
        .collect();
    store
        .apply_deltas_and_advance_seq(&deltas, deltas.len() as i64)
        .unwrap();
}

fn seed_tracks(store: &LocalStore, tracks: &[Track]) {
    let items = tracks
        .iter()
        .map(|t| {
            (
                CatalogEntityType::Track,
                t.track_id.to_string(),
                MutationOp::Upsert,
                serde_json::to_value(t).unwrap(),
            )
        })
        .collect();
    seed_deltas(store, items);
}

fn tag_entry(
    track_id: Uuid,
    field: &str,
    value: Option<&str>,
) -> (CatalogEntityType, String, MutationOp, serde_json::Value) {
    let ts = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
    let tag = TrackTag {
        track_id,
        field_name: field.to_string(),
        field_value: value.map(str::to_string),
        edited_at: ts,
        edited_by: Uuid::nil(),
        version: 1,
    };
    (
        CatalogEntityType::TrackTag,
        format!("{track_id}:{field}"),
        MutationOp::Upsert,
        serde_json::to_value(tag).unwrap(),
    )
}

#[test]
fn duplicate_ignores_enforce_canonical_order_and_monotonic_crud() {
    let tmp = TempDir::new().unwrap();
    let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();

    let low_id = Uuid::from_u128(1);
    let high_id = Uuid::from_u128(2);
    seed_tracks(
        &store,
        &[
            make_track(low_id, "flac", "a.flac", Some(180_000)),
            make_track(high_id, "mp3", "a.mp3", Some(180_000)),
        ],
    );

    assert!(DuplicateIgnore::canonical_pair(low_id, low_id).is_err());
    assert_eq!(
        DuplicateIgnore::canonical_pair(high_id, low_id).unwrap(),
        (low_id, high_id)
    );

    let first_ts = Utc.with_ymd_and_hms(2026, 2, 1, 10, 0, 0).unwrap();
    let later_ts = Utc.with_ymd_and_hms(2026, 2, 2, 10, 0, 0).unwrap();

    // Pass IDs in reverse order; store must normalize to track_a_id < track_b_id.
    let ignore = DuplicateIgnore::new(high_id, low_id, first_ts).unwrap();
    assert_eq!(ignore.track_a_id, low_id);
    assert_eq!(ignore.track_b_id, high_id);
    store.record_duplicate_ignore(&ignore).unwrap();

    // Re-recording with a later timestamp keeps the original created_at monotonically.
    let duplicate_ignore = DuplicateIgnore::new(low_id, high_id, later_ts).unwrap();
    store.record_duplicate_ignore(&duplicate_ignore).unwrap();

    let listed = store.list_duplicate_ignores().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].track_a_id, low_id);
    assert_eq!(listed[0].track_b_id, high_id);
    assert_eq!(listed[0].created_at, first_ts);

    // Removal works regardless of argument order.
    let removed = store.remove_duplicate_ignore(high_id, low_id).unwrap();
    assert!(removed);
    assert!(store.list_duplicate_ignores().unwrap().is_empty());
    assert!(!store.remove_duplicate_ignore(low_id, high_id).unwrap());
}

#[test]
fn detect_near_duplicates_handles_cross_format_same_format_duration_stem_and_ignores() {
    let tmp = TempDir::new().unwrap();
    let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
    let ts = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();

    // Cross-format pair with Unicode/case/whitespace differences and +2500ms duration diff.
    let flac_id = Uuid::from_u128(10);
    let mp3_id = Uuid::from_u128(11);
    // Same-format pair at exact +3000ms boundary vs separate +3001ms pair outside boundary.
    let same_a_id = Uuid::from_u128(20);
    let same_b_id = Uuid::from_u128(21);
    let far_a_id = Uuid::from_u128(22);
    let far_b_id = Uuid::from_u128(23);
    // Blank-tag filename stem fallback pair.
    let stem_a_id = Uuid::from_u128(30);
    let stem_b_id = Uuid::from_u128(31);
    // Distinct artists sharing filename stem must NOT match.
    let distinct_a_id = Uuid::from_u128(40);
    let distinct_b_id = Uuid::from_u128(41);
    // Tombstoned track must NOT surface.
    let deleted_id = Uuid::from_u128(50);

    let pl_fav = Uuid::from_u128(100);
    let pl_mix = Uuid::from_u128(101);
    let pl_deleted = Uuid::from_u128(102);

    let mut flac_track = make_track(flac_id, "flac", "Cafe Blue (FLAC).flac", Some(200_000));
    flac_track.byte_size = 20_000_000;
    flac_track.sample_rate_hz = Some(96_000);
    flac_track.bit_depth = Some(24);

    let mut mp3_track = make_track(mp3_id, "mp3", "Cafe Blue (320).mp3", Some(202_500));
    mp3_track.byte_size = 4_800_000;
    mp3_track.bit_depth = None;

    let mut deleted_track = make_track(deleted_id, "wav", "Cafe Blue.wav", Some(200_000));
    deleted_track.byte_size = 30_000_000;
    deleted_track.deleted_at = Some(ts);
    deleted_track.deleted_by = Some(Uuid::nil());

    let mut deltas = vec![
        (
            CatalogEntityType::Track,
            flac_id.to_string(),
            MutationOp::Upsert,
            serde_json::to_value(&flac_track).unwrap(),
        ),
        (
            CatalogEntityType::Track,
            mp3_id.to_string(),
            MutationOp::Upsert,
            serde_json::to_value(&mp3_track).unwrap(),
        ),
        (
            CatalogEntityType::Track,
            same_a_id.to_string(),
            MutationOp::Upsert,
            serde_json::to_value(make_track(same_a_id, "flac", "echo-a.flac", Some(150_000)))
                .unwrap(),
        ),
        (
            CatalogEntityType::Track,
            same_b_id.to_string(),
            MutationOp::Upsert,
            serde_json::to_value(make_track(same_b_id, "flac", "echo-b.flac", Some(153_000)))
                .unwrap(),
        ),
        (
            CatalogEntityType::Track,
            far_a_id.to_string(),
            MutationOp::Upsert,
            serde_json::to_value(make_track(far_a_id, "flac", "time-a.flac", Some(150_000)))
                .unwrap(),
        ),
        (
            CatalogEntityType::Track,
            far_b_id.to_string(),
            MutationOp::Upsert,
            serde_json::to_value(make_track(far_b_id, "flac", "time-b.flac", Some(153_001)))
                .unwrap(),
        ),
        (
            CatalogEntityType::Track,
            stem_a_id.to_string(),
            MutationOp::Upsert,
            serde_json::to_value(make_track(
                stem_a_id,
                "flac",
                "04 - Midnight City.flac",
                Some(240_000),
            ))
            .unwrap(),
        ),
        (
            CatalogEntityType::Track,
            stem_b_id.to_string(),
            MutationOp::Upsert,
            serde_json::to_value(make_track(
                stem_b_id,
                "opus",
                "04 - midnight   city.opus",
                Some(241_000),
            ))
            .unwrap(),
        ),
        (
            CatalogEntityType::Track,
            distinct_a_id.to_string(),
            MutationOp::Upsert,
            serde_json::to_value(make_track(
                distinct_a_id,
                "flac",
                "Intro.flac",
                Some(60_000),
            ))
            .unwrap(),
        ),
        (
            CatalogEntityType::Track,
            distinct_b_id.to_string(),
            MutationOp::Upsert,
            serde_json::to_value(make_track(distinct_b_id, "mp3", "Intro.mp3", Some(60_000)))
                .unwrap(),
        ),
        (
            CatalogEntityType::Track,
            deleted_id.to_string(),
            MutationOp::Tombstone,
            serde_json::to_value(&deleted_track).unwrap(),
        ),
        // Tags
        tag_entry(flac_id, "title", Some("Cafe\u{0301}  Blue")),
        tag_entry(flac_id, "artist", Some("  Miles   Davis ")),
        tag_entry(mp3_id, "title", Some("café blue")),
        tag_entry(mp3_id, "artist", Some("miles davis")),
        tag_entry(deleted_id, "title", Some("café blue")),
        tag_entry(deleted_id, "artist", Some("miles davis")),
        tag_entry(same_a_id, "title", Some("Echoes")),
        tag_entry(same_a_id, "artist", Some("Pink Floyd")),
        tag_entry(same_b_id, "title", Some("Echoes")),
        tag_entry(same_b_id, "artist", Some("Pink Floyd")),
        tag_entry(far_a_id, "title", Some("Time")),
        tag_entry(far_a_id, "artist", Some("Pink Floyd")),
        tag_entry(far_b_id, "title", Some("Time")),
        tag_entry(far_b_id, "artist", Some("Pink Floyd")),
        // Blank artist on stem_a, missing tags on stem_b -> stem fallback
        tag_entry(stem_a_id, "title", Some("Midnight City")),
        tag_entry(stem_a_id, "artist", Some("   ")),
        // Distinct artists sharing filename stem
        tag_entry(distinct_a_id, "title", Some("Intro")),
        tag_entry(distinct_a_id, "artist", Some("Band A")),
        tag_entry(distinct_b_id, "title", Some("Intro")),
        tag_entry(distinct_b_id, "artist", Some("Band B")),
    ];

    // Playlists & memberships (including tombstoned playlist and tombstoned membership).
    for (pid, name, deleted) in [
        (pl_fav, "Favorites", false),
        (pl_mix, "Road Mix", false),
        (pl_deleted, "Old", true),
    ] {
        deltas.push((
            CatalogEntityType::Playlist,
            pid.to_string(),
            if deleted {
                MutationOp::Tombstone
            } else {
                MutationOp::Upsert
            },
            serde_json::to_value(Playlist {
                playlist_id: pid,
                name: name.to_string(),
                name_edited_at: ts,
                name_edited_by: Uuid::nil(),
                version: 1,
                deleted_at: deleted.then_some(ts),
                deleted_by: deleted.then_some(Uuid::nil()),
            })
            .unwrap(),
        ));
    }
    for (pid, tid, deleted) in [
        (pl_fav, flac_id, false),
        (pl_mix, flac_id, false),
        (pl_deleted, flac_id, false),
        (pl_fav, mp3_id, true),
        (pl_mix, mp3_id, false),
    ] {
        deltas.push((
            CatalogEntityType::PlaylistMembership,
            format!("{pid}:{tid}"),
            if deleted {
                MutationOp::Tombstone
            } else {
                MutationOp::Upsert
            },
            serde_json::to_value(PlaylistMembership {
                playlist_id: pid,
                track_id: tid,
                added_at: ts,
                added_by: Uuid::nil(),
                version: 1,
                deleted_at: deleted.then_some(ts),
                deleted_by: deleted.then_some(Uuid::nil()),
            })
            .unwrap(),
        ));
    }
    seed_deltas(&store, deltas);

    let pairs = store.detect_near_duplicates().unwrap();
    let pair_ids: Vec<(Uuid, Uuid, DuplicateMatchReason)> = pairs
        .iter()
        .map(|p| (p.track_a.track_id, p.track_b.track_id, p.match_reason))
        .collect();

    assert_eq!(
        pair_ids,
        vec![
            (flac_id, mp3_id, DuplicateMatchReason::NormalizedTitleArtist),
            (
                same_a_id,
                same_b_id,
                DuplicateMatchReason::NormalizedTitleArtist
            ),
            (
                stem_a_id,
                stem_b_id,
                DuplicateMatchReason::CanonicalFilenameStem
            ),
        ]
    );

    // Verify comparison metadata on the cross-format pair.
    let cross = &pairs[0];
    assert_eq!(cross.track_a.codec, "flac");
    assert_eq!(cross.track_a.sample_rate_hz, Some(96_000));
    assert_eq!(cross.track_a.bit_depth, Some(24));
    assert_eq!(cross.track_a.byte_size, 20_000_000);
    assert_eq!(cross.track_a.estimated_bitrate_kbps, Some(800));
    assert_eq!(cross.track_a.canonical_filename, "Cafe Blue (FLAC).flac");
    assert_eq!(cross.track_a.playlist_count, 2);
    assert_eq!(
        cross
            .track_a
            .playlist_memberships
            .iter()
            .map(|m| m.playlist_name.as_str())
            .collect::<Vec<_>>(),
        vec!["Favorites", "Road Mix"]
    );

    assert_eq!(cross.track_b.codec, "mp3");
    assert_eq!(cross.track_b.estimated_bitrate_kbps, Some(189));
    assert_eq!(cross.track_b.playlist_count, 1);
    assert_eq!(
        cross.track_b.playlist_memberships[0].playlist_name,
        "Road Mix"
    );

    // Dismissing (flac_id, mp3_id) excludes it from detect_near_duplicates().
    store
        .record_duplicate_ignore(&DuplicateIgnore::new(mp3_id, flac_id, ts).unwrap())
        .unwrap();
    let after_ignore: Vec<(Uuid, Uuid)> = store
        .detect_near_duplicates()
        .unwrap()
        .into_iter()
        .map(|p| (p.track_a.track_id, p.track_b.track_id))
        .collect();
    assert_eq!(
        after_ignore,
        vec![(same_a_id, same_b_id), (stem_a_id, stem_b_id)]
    );
}

#[test]
fn tiered_missing_tag_audit_classifies_core_vs_incomplete_and_skips_deleted() {
    let tmp = TempDir::new().unwrap();
    let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
    let ts = Utc.with_ymd_and_hms(2026, 2, 1, 10, 0, 0).unwrap();

    let pl_id = Uuid::from_u128(500);
    let complete_id = Uuid::from_u128(501);
    let no_core_id = Uuid::from_u128(502);
    let no_artist_id = Uuid::from_u128(503);
    let incomplete_id = Uuid::from_u128(504);
    let deleted_id = Uuid::from_u128(505);

    let mut deleted_track = make_track(deleted_id, "flac", "deleted.flac", Some(180_000));
    deleted_track.deleted_at = Some(ts);
    deleted_track.deleted_by = Some(Uuid::nil());

    let tracks = [
        make_track(complete_id, "flac", "complete.flac", Some(180_000)),
        make_track(no_core_id, "mp3", "no_core.mp3", Some(180_000)),
        make_track(no_artist_id, "flac", "no_artist.flac", Some(180_000)),
        make_track(incomplete_id, "m4a", "incomplete.m4a", Some(180_000)),
        deleted_track,
    ];

    let mut items = vec![(
        CatalogEntityType::Playlist,
        pl_id.to_string(),
        MutationOp::Upsert,
        serde_json::to_value(Playlist {
            playlist_id: pl_id,
            name: "Audit Mix".to_string(),
            name_edited_at: ts,
            name_edited_by: Uuid::nil(),
            version: 1,
            deleted_at: None,
            deleted_by: None,
        })
        .unwrap(),
    )];
    for t in &tracks {
        items.push((
            CatalogEntityType::Track,
            t.track_id.to_string(),
            MutationOp::Upsert,
            serde_json::to_value(t).unwrap(),
        ));
        items.push((
            CatalogEntityType::PlaylistMembership,
            format!("{pl_id}:{}", t.track_id),
            MutationOp::Upsert,
            serde_json::to_value(PlaylistMembership {
                playlist_id: pl_id,
                track_id: t.track_id,
                added_at: ts,
                added_by: Uuid::nil(),
                version: 1,
                deleted_at: t.deleted_at,
                deleted_by: t.deleted_by,
            })
            .unwrap(),
        ));
    }

    // Complete track has all core & metadata fields.
    for (f, v) in [
        ("title", "All Good"),
        ("artist", "Full Band"),
        ("album", "Complete LP"),
        ("genre", "Jazz"),
        ("year", "2024"),
        ("cover_art_hash", "art-complete"),
    ] {
        items.push(tag_entry(complete_id, f, Some(v)));
    }
    // Missing core: whitespace title, absent artist, no metadata.
    items.push(tag_entry(no_core_id, "title", Some("   ")));
    // Missing core: has title + all metadata, blank artist.
    for (f, v) in [
        ("title", "Solo Piece"),
        ("artist", ""),
        ("album", "LP"),
        ("genre", "Rock"),
        ("year", "2020"),
        ("cover_art_hash", "art-solo"),
    ] {
        items.push(tag_entry(no_artist_id, f, Some(v)));
    }
    // Incomplete metadata: has title + artist + album, missing genre, year, cover_art_hash.
    for (f, v) in [
        ("title", "Almost There"),
        ("artist", "Some Artist"),
        ("album", "Half LP"),
        ("cover_art_hash", "  "),
    ] {
        items.push(tag_entry(incomplete_id, f, Some(v)));
    }

    seed_deltas(&store, items);

    let audit = store.audit_missing_tags().unwrap();
    assert_eq!(audit.missing_core_tags.len(), 2);
    assert_eq!(audit.incomplete_metadata.len(), 1);

    let first_core = &audit.missing_core_tags[0];
    assert_eq!(first_core.track_id, no_artist_id);
    assert_eq!(first_core.tier, MissingTagTier::MissingCoreTags);
    assert_eq!(
        first_core.missing_core_fields,
        vec![MissingTagField::Artist]
    );
    assert!(first_core.missing_metadata_fields.is_empty());
    assert_eq!(
        first_core.playlist_memberships[0].playlist_name,
        "Audit Mix"
    );

    let second_core = &audit.missing_core_tags[1];
    assert_eq!(second_core.track_id, no_core_id);
    assert_eq!(second_core.tier, MissingTagTier::MissingCoreTags);
    assert_eq!(
        second_core.missing_core_fields,
        vec![MissingTagField::Title, MissingTagField::Artist]
    );
    assert_eq!(
        second_core.missing_metadata_fields,
        vec![
            MissingTagField::Album,
            MissingTagField::Genre,
            MissingTagField::Year,
            MissingTagField::CoverArt,
        ]
    );

    let inc = &audit.incomplete_metadata[0];
    assert_eq!(inc.track_id, incomplete_id);
    assert_eq!(inc.tier, MissingTagTier::IncompleteMetadata);
    assert!(inc.missing_core_fields.is_empty());
    assert_eq!(
        inc.missing_metadata_fields,
        vec![
            MissingTagField::Genre,
            MissingTagField::Year,
            MissingTagField::CoverArt,
        ]
    );
}

#[test]
fn unified_hygiene_summary_groups_duplicates_and_aggregates_conflicts_tags_and_trash() {
    let tmp = TempDir::new().unwrap();
    let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
    let ts = Utc.with_ymd_and_hms(2026, 2, 1, 10, 0, 0).unwrap();

    // 3-track duplicate cluster + 2-track duplicate cluster.
    let a = Uuid::from_u128(10);
    let b = Uuid::from_u128(20);
    let c = Uuid::from_u128(30);
    let d = Uuid::from_u128(40);
    let e = Uuid::from_u128(50);

    let tracks = [
        make_track(a, "flac", "trio.flac", Some(200_000)),
        make_track(b, "mp3", "trio.mp3", Some(201_000)),
        make_track(c, "m4a", "trio.m4a", Some(199_500)),
        make_track(d, "flac", "duo.flac", Some(150_000)),
        make_track(e, "opus", "duo.opus", Some(150_500)),
    ];

    let mut items = Vec::new();
    for t in &tracks {
        items.push((
            CatalogEntityType::Track,
            t.track_id.to_string(),
            MutationOp::Upsert,
            serde_json::to_value(t).unwrap(),
        ));
    }
    for id in [a, b, c] {
        items.push(tag_entry(id, "title", Some("Trio Tune")));
        items.push(tag_entry(id, "artist", Some("Trio Artist")));
    }
    for id in [d, e] {
        items.push(tag_entry(id, "title", Some("Duo Tune")));
        items.push(tag_entry(id, "artist", Some("Duo Artist")));
    }

    let unresolved_id = Uuid::from_u128(901);
    let resolved_id = Uuid::from_u128(902);
    items.push((
        CatalogEntityType::SyncConflict,
        unresolved_id.to_string(),
        MutationOp::Upsert,
        serde_json::to_value(SyncConflict {
            conflict_id: unresolved_id,
            conflict_kind: ConflictKind::LwwCollision,
            entity_type: CatalogEntityType::TrackTag,
            entity_id: format!("{a}:album"),
            track_id: Some(a),
            playlist_id: None,
            field_name: "album".to_string(),
            winning_value: Some("Album A".to_string()),
            winning_edited_at: Some(ts),
            winning_device_id: Some(Uuid::from_u128(1)),
            losing_value: Some("Album B".to_string()),
            losing_edited_at: Some(ts),
            losing_device_id: Some(Uuid::from_u128(2)),
            created_at: ts,
            resolved_at: None,
            resolution: None,
            resolved_by: None,
        })
        .unwrap(),
    ));
    items.push((
        CatalogEntityType::SyncConflict,
        resolved_id.to_string(),
        MutationOp::Upsert,
        serde_json::to_value(SyncConflict {
            conflict_id: resolved_id,
            conflict_kind: ConflictKind::LwwCollision,
            entity_type: CatalogEntityType::TrackTag,
            entity_id: format!("{d}:album"),
            track_id: Some(d),
            playlist_id: None,
            field_name: "album".to_string(),
            winning_value: Some("D1".to_string()),
            winning_edited_at: Some(ts),
            winning_device_id: Some(Uuid::from_u128(1)),
            losing_value: Some("D2".to_string()),
            losing_edited_at: Some(ts),
            losing_device_id: Some(Uuid::from_u128(2)),
            created_at: ts,
            resolved_at: Some(ts),
            resolution: Some(lomus_core::ConflictResolution::AcceptWinner),
            resolved_by: Some(Uuid::from_u128(1)),
        })
        .unwrap(),
    ));
    seed_deltas(&store, items);

    let trashed_id = Uuid::from_u128(777);
    store
        .record_local_trash(&LocalTrashEntry {
            trash_id: 0,
            track_id: trashed_id,
            codec: "mp3".to_string(),
            stream_hash: "trash-hash".to_string(),
            original_relative_path: "Mix/old.mp3".to_string(),
            trash_relative_path: format!(".lomus/trash/{trashed_id}_old.mp3"),
            byte_size: 123_456,
            trashed_at: ts,
        })
        .unwrap();

    let summary = store.query_hygiene_summary().unwrap();
    assert_eq!(summary.unresolved_conflicts.len(), 1);
    assert_eq!(summary.unresolved_conflicts[0].conflict_id, unresolved_id);
    assert_eq!(summary.duplicate_groups.len(), 2);
    assert_eq!(summary.duplicate_groups[0].group_id, a);
    assert_eq!(
        summary.duplicate_groups[0]
            .tracks
            .iter()
            .map(|t| t.track_id)
            .collect::<Vec<_>>(),
        vec![a, b, c]
    );
    assert_eq!(summary.duplicate_groups[0].pairs.len(), 3);
    assert_eq!(
        summary.duplicate_groups[0].match_reasons,
        vec![DuplicateMatchReason::NormalizedTitleArtist]
    );
    assert_eq!(summary.duplicate_groups[1].group_id, d);
    assert_eq!(
        summary.duplicate_groups[1]
            .tracks
            .iter()
            .map(|t| t.track_id)
            .collect::<Vec<_>>(),
        vec![d, e]
    );
    assert_eq!(summary.missing_tags.incomplete_metadata.len(), 5);
    assert!(summary.missing_tags.missing_core_tags.is_empty());
    assert_eq!(summary.trash_entries.len(), 1);
    assert_eq!(summary.trash_entries[0].track_id, trashed_id);
}
