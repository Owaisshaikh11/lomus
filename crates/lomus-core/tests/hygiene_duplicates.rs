use chrono::{TimeZone, Utc};
use lomus_core::{
    CatalogDeltaEntry, CatalogEntityType, DuplicateIgnore, DuplicateMatchReason, LocalStore,
    MutationOp, Playlist, PlaylistMembership, Track, TrackTag,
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
