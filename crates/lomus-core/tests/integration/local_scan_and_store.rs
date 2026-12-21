use lomus_core::{
    CatalogDeltaEntry, CatalogEntityType, CoreError, FsOps, LocalStore, LocalTrashEntry,
    MutationOp, PendingFsOpKind, RealFsOps, SyncMode, scan_library, scan_library_with_fs,
};
use std::fs;
use std::io;
use std::path::Path;
use std::time::Duration;
use tempfile::TempDir;
use uuid::Uuid;

fn write_minimal_flac(
    path: &Path,
    md5: [u8; 16],
    sample_rate: u32,
    channels: u8,
    bps: u8,
    total_samples: u64,
) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let mut buf = Vec::with_capacity(42);
    buf.extend_from_slice(b"fLaC");
    // Last metadata block (bit 7 = 1), type 0 = STREAMINFO, length = 34
    buf.extend_from_slice(&[0x80, 0x00, 0x00, 0x22]);
    // min_blocksize = 4096, max_blocksize = 4096
    buf.extend_from_slice(&4096u16.to_be_bytes());
    buf.extend_from_slice(&4096u16.to_be_bytes());
    // min_framesize = 0, max_framesize = 0
    buf.extend_from_slice(&[0u8; 6]);
    // Packed 64 bits: sample_rate (20b) | (channels-1) (3b) | (bps-1) (5b) | total_samples (36b)
    let packed: u64 = ((sample_rate as u64 & 0xFFFFF) << 44)
        | (((channels.saturating_sub(1) as u64) & 0x7) << 41)
        | (((bps.saturating_sub(1) as u64) & 0x1F) << 36)
        | (total_samples & 0x000F_FFFF_FFFF);
    buf.extend_from_slice(&packed.to_be_bytes());
    buf.extend_from_slice(&md5);
    fs::write(path, buf).unwrap();
}

#[test]
fn local_store_applies_migrations_with_wal_and_foreign_keys() {
    let tmp = TempDir::new().unwrap();
    let db_path = tmp.path().join("lomus.db");

    let store = LocalStore::open(&db_path).unwrap();
    assert_eq!(store.schema_version().unwrap(), 8);
    assert_eq!(store.journal_mode().unwrap().to_lowercase(), "wal");
    assert!(store.foreign_keys_enabled().unwrap());
    assert_eq!(store.get_last_pulled_seq().unwrap(), 0);
    assert_eq!(store.get_sync_mode().unwrap(), SyncMode::Auto);

    store.set_sync_mode(SyncMode::LocalOnly).unwrap();
    assert_eq!(store.get_sync_mode().unwrap(), SyncMode::LocalOnly);

    // Reopening is idempotent and preserves schema version and persisted sync_mode.
    drop(store);
    let reopened = LocalStore::open(&db_path).unwrap();
    assert_eq!(reopened.schema_version().unwrap(), 8);
    assert_eq!(reopened.get_sync_mode().unwrap(), SyncMode::LocalOnly);

    reopened.set_sync_mode(SyncMode::CloudOnly).unwrap();
    assert_eq!(reopened.get_sync_mode().unwrap(), SyncMode::CloudOnly);
}

#[test]
fn scan_library_hashes_flat_flacs_enqueues_outbox_and_skips_unchanged() {
    let tmp = TempDir::new().unwrap();
    let db_path = tmp.path().join("lomus.db");
    let lib_root = tmp.path().join("library");
    fs::create_dir_all(&lib_root).unwrap();

    let store = LocalStore::open(&db_path).unwrap();
    let device_id = Uuid::new_v4();
    store
        .set_device_registration(device_id, "http://127.0.0.1:8080", &lib_root)
        .unwrap();

    let md5_a: [u8; 16] = [
        0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff,
        0x01,
    ];
    write_minimal_flac(
        &lib_root.join("Favorites").join("01 - Horizon.flac"),
        md5_a,
        44100,
        2,
        16,
        88200,
    );
    // Same track placed in a second Playlist should reuse the same Track identity.
    write_minimal_flac(
        &lib_root.join("Roadtrip").join("01 - Horizon.flac"),
        md5_a,
        44100,
        2,
        16,
        88200,
    );
    // Files directly in Library Root or hidden directories must be ignored.
    write_minimal_flac(&lib_root.join("stray.flac"), md5_a, 44100, 2, 16, 88200);
    write_minimal_flac(
        &lib_root.join(".lomus").join("tmp").join("temp.flac"),
        md5_a,
        44100,
        2,
        16,
        88200,
    );

    let first_scan = scan_library(&store, &lib_root).unwrap();
    assert_eq!(first_scan.scanned_files, 2);
    assert_eq!(first_scan.hashed_files, 2);
    assert_eq!(first_scan.skipped_cached, 0);
    // 2 playlists + 1 unique track + 2 playlist memberships = 5 outbox mutations.
    assert_eq!(first_scan.enqueued_mutations, 5);

    let outbox = store.pending_outbox().unwrap();
    assert_eq!(outbox.len(), 5);
    assert!(outbox.iter().all(|item| item.base_version == 0));
    assert!(outbox.iter().all(|item| item.op == MutationOp::Upsert));

    let tracks_queued: Vec<_> = outbox
        .iter()
        .filter(|i| i.entity_type == CatalogEntityType::Track)
        .collect();
    assert_eq!(tracks_queued.len(), 1);
    assert_eq!(
        tracks_queued[0].payload["stream_hash"],
        "112233445566778899aabbccddeeff01"
    );
    assert_eq!(tracks_queued[0].payload["codec"], "flac");
    assert_eq!(tracks_queued[0].payload["duration_ms"], 2000);

    let playlists_queued: Vec<_> = outbox
        .iter()
        .filter(|i| i.entity_type == CatalogEntityType::Playlist)
        .collect();
    assert_eq!(playlists_queued.len(), 2);

    let memberships_queued: Vec<_> = outbox
        .iter()
        .filter(|i| i.entity_type == CatalogEntityType::PlaylistMembership)
        .collect();
    assert_eq!(memberships_queued.len(), 2);

    // Second scan with unchanged mtime/size skips hashing and enqueues nothing new.
    let second_scan = scan_library(&store, &lib_root).unwrap();
    assert_eq!(second_scan.scanned_files, 2);
    assert_eq!(second_scan.hashed_files, 0);
    assert_eq!(second_scan.skipped_cached, 2);
    assert_eq!(second_scan.enqueued_mutations, 0);
    assert_eq!(store.pending_outbox().unwrap().len(), 5);
}

#[test]
fn scan_library_hashes_zero_md5_flac_via_pcm_fallback_and_rejects_empty_zero_md5() {
    let tmp = TempDir::new().unwrap();
    let db_path = tmp.path().join("lomus.db");
    let lib_root = tmp.path().join("library");
    let store = LocalStore::open(&db_path).unwrap();
    store
        .set_device_registration(Uuid::new_v4(), "http://127.0.0.1:8080", &lib_root)
        .unwrap();

    // Real FLAC with zeroed STREAMINFO MD5 succeeds via decoded PCM SHA-256 fallback.
    let fixture_flac = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("sample.flac");
    let mut bytes = fs::read(&fixture_flac).unwrap();
    for b in &mut bytes[26..42] {
        *b = 0;
    }
    let zero_real = lib_root.join("Favorites").join("zero_real.flac");
    fs::create_dir_all(zero_real.parent().unwrap()).unwrap();
    fs::write(&zero_real, bytes).unwrap();

    let summary = scan_library(&store, &lib_root).unwrap();
    assert_eq!(summary.scanned_files, 1);
    assert_eq!(summary.hashed_files, 1);
    let outbox = store.pending_outbox().unwrap();
    let track = outbox
        .iter()
        .find(|i| i.entity_type == CatalogEntityType::Track)
        .unwrap();
    assert_eq!(track.payload["codec"], "flac");
    assert_eq!(track.payload["stream_hash"].as_str().unwrap().len(), 64);

    // Header-only 42-byte FLAC with zero MD5 and no PCM frames returns AudioParse.
    write_minimal_flac(
        &lib_root.join("Favorites").join("zero_empty.flac"),
        [0u8; 16],
        44100,
        2,
        16,
        44100,
    );
    let err = scan_library(&store, &lib_root).unwrap_err();
    assert!(matches!(err, CoreError::AudioParse { .. }));
}

#[test]
fn local_store_sync_conflicts_pruning_and_cover_art_gc_protection() {
    use chrono::{Duration, Utc};
    use lomus_core::{
        CatalogDeltaEntry, ConflictKind, ConflictResolution, CoverArtBlob, MutationOp,
        SyncConflict, Track, TrackTag,
    };

    let tmp = TempDir::new().unwrap();
    let db_path = tmp.path().join("lomus.db");
    let lib_root = tmp.path().join("library");
    fs::create_dir_all(&lib_root).unwrap();

    let store = LocalStore::open(&db_path).unwrap();
    let dev_a = Uuid::new_v4();
    let dev_b = Uuid::new_v4();
    let track_id = Uuid::new_v4();
    let now = Utc::now();

    let winning_art = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let losing_art = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let orphan_art = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

    let track = Track {
        track_id,
        codec: "flac".to_string(),
        stream_hash: "11".repeat(16),
        byte_size: 1024,
        duration_ms: Some(1000),
        sample_rate_hz: Some(44100),
        channels: Some(2),
        bit_depth: Some(16),
        canonical_filename: "01 - Test.flac".to_string(),
        filename_edited_at: now,
        filename_edited_by: dev_a,
        blob_state: "delivered".to_string(),
        date_added: now,
        version: 1,
        deleted_at: None,
        deleted_by: None,
    };

    let tag = TrackTag {
        track_id,
        field_name: "cover_art_hash".to_string(),
        field_value: Some(winning_art.to_string()),
        edited_at: now,
        edited_by: dev_a,
        version: 2,
    };

    let unresolved_conflict = SyncConflict {
        conflict_id: Uuid::new_v4(),
        conflict_kind: ConflictKind::LwwCollision,
        entity_type: CatalogEntityType::TrackTag,
        entity_id: format!("{track_id}:cover_art_hash"),
        track_id: Some(track_id),
        playlist_id: None,
        field_name: "cover_art_hash".to_string(),
        winning_value: Some(winning_art.to_string()),
        winning_edited_at: Some(now),
        winning_device_id: Some(dev_a),
        losing_value: Some(losing_art.to_string()),
        losing_edited_at: Some(now - Duration::seconds(5)),
        losing_device_id: Some(dev_b),
        created_at: now,
        resolved_at: None,
        resolution: None,
        resolved_by: None,
    };

    let old_resolved_conflict = SyncConflict {
        conflict_id: Uuid::new_v4(),
        conflict_kind: ConflictKind::InitialDivergence,
        entity_type: CatalogEntityType::TrackTag,
        entity_id: format!("{track_id}:genre"),
        track_id: Some(track_id),
        playlist_id: None,
        field_name: "genre".to_string(),
        winning_value: Some("Ambient".to_string()),
        winning_edited_at: Some(now - Duration::days(35)),
        winning_device_id: Some(dev_a),
        losing_value: Some("Electronic".to_string()),
        losing_edited_at: Some(now - Duration::days(36)),
        losing_device_id: Some(dev_b),
        created_at: now - Duration::days(35),
        resolved_at: Some(now - Duration::days(31)),
        resolution: Some(ConflictResolution::AcceptWinner),
        resolved_by: Some(dev_a),
    };

    for hash in [winning_art, losing_art, orphan_art] {
        let art_path = lib_root.join(".lomus").join("art").join(hash);
        fs::create_dir_all(art_path.parent().unwrap()).unwrap();
        fs::write(&art_path, b"png-bytes").unwrap();
        store
            .record_cover_art_cached_path(hash, "image/png", 9, &art_path)
            .unwrap();
    }

    let deltas = vec![
        CatalogDeltaEntry {
            seq: 1,
            entity_type: CatalogEntityType::Track,
            entity_id: track_id.to_string(),
            op: MutationOp::Upsert,
            payload: serde_json::to_value(&track).unwrap(),
            origin_device_id: dev_a,
            created_at: now,
        },
        CatalogDeltaEntry {
            seq: 2,
            entity_type: CatalogEntityType::TrackTag,
            entity_id: format!("{track_id}:cover_art_hash"),
            op: MutationOp::Upsert,
            payload: serde_json::to_value(&tag).unwrap(),
            origin_device_id: dev_a,
            created_at: now,
        },
        CatalogDeltaEntry {
            seq: 3,
            entity_type: CatalogEntityType::SyncConflict,
            entity_id: unresolved_conflict.conflict_id.to_string(),
            op: MutationOp::Upsert,
            payload: serde_json::to_value(&unresolved_conflict).unwrap(),
            origin_device_id: dev_a,
            created_at: now,
        },
        CatalogDeltaEntry {
            seq: 4,
            entity_type: CatalogEntityType::SyncConflict,
            entity_id: old_resolved_conflict.conflict_id.to_string(),
            op: MutationOp::Upsert,
            payload: serde_json::to_value(&old_resolved_conflict).unwrap(),
            origin_device_id: dev_a,
            created_at: now,
        },
    ];
    store.apply_deltas_and_advance_seq(&deltas, 4).unwrap();

    // Unresolved conflicts vs all conflicts
    assert_eq!(store.list_sync_conflicts(false).unwrap().len(), 1);
    assert_eq!(store.list_sync_conflicts(true).unwrap().len(), 2);

    // Pruning removes >30-day resolved row but keeps unresolved row
    let pruned = store.prune_resolved_conflicts(now).unwrap();
    assert_eq!(pruned, 1);
    assert_eq!(store.list_sync_conflicts(true).unwrap().len(), 1);

    // Cover Art GC protects winning_art (live tag) & losing_art (unresolved conflict), deletes orphan_art
    let deleted = store.gc_local_cover_art(&lib_root).unwrap();
    assert_eq!(deleted, vec![orphan_art.to_string()]);
    assert!(
        lib_root
            .join(".lomus")
            .join("art")
            .join(winning_art)
            .exists()
    );
    assert!(
        lib_root
            .join(".lomus")
            .join("art")
            .join(losing_art)
            .exists()
    );
    assert!(
        !lib_root
            .join(".lomus")
            .join("art")
            .join(orphan_art)
            .exists()
    );

    // Once conflict is resolved, GC can delete losing_art
    let mut resolved = unresolved_conflict.clone();
    resolved.resolved_at = Some(now);
    resolved.resolution = Some(ConflictResolution::AcceptWinner);
    resolved.resolved_by = Some(dev_a);
    store
        .apply_deltas_and_advance_seq(
            &[CatalogDeltaEntry {
                seq: 5,
                entity_type: CatalogEntityType::SyncConflict,
                entity_id: resolved.conflict_id.to_string(),
                op: MutationOp::Upsert,
                payload: serde_json::to_value(&resolved).unwrap(),
                origin_device_id: dev_a,
                created_at: now,
            }],
            5,
        )
        .unwrap();
    let deleted_after = store.gc_local_cover_art(&lib_root).unwrap();
    assert_eq!(deleted_after, vec![losing_art.to_string()]);
    assert!(
        !lib_root
            .join(".lomus")
            .join("art")
            .join(losing_art)
            .exists()
    );
    let _ = CoverArtBlob {
        art_hash: winning_art.to_string(),
        mime_type: "image/png".to_string(),
        byte_size: 9,
        r2_key: None,
        created_at: now,
    };
}

#[test]
fn scan_library_detects_initial_divergence_picks_non_empty_then_newest_mtime_and_syncs_tags() {
    use lofty::config::WriteOptions;
    use lofty::file::{AudioFile, TaggedFileExt};
    use lofty::picture::{MimeType, Picture, PictureType};
    use lofty::probe::Probe;
    use lofty::tag::{Accessor, Tag};
    use lomus_core::{ConflictKind, inspect_audio_file};
    use sha2::{Digest, Sha256};
    use std::time::{Duration as StdDuration, UNIX_EPOCH};

    let tmp = TempDir::new().unwrap();
    let db_path = tmp.path().join("lomus.db");
    let lib_root = tmp.path().join("library");
    fs::create_dir_all(&lib_root).unwrap();

    let store = LocalStore::open(&db_path).unwrap();
    let device_id = Uuid::new_v4();
    store
        .set_device_registration(device_id, "http://127.0.0.1:8080", &lib_root)
        .unwrap();

    let fixture_flac = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("sample.flac");
    let copy_older = lib_root.join("Favorites").join("horizon.flac");
    let copy_newer = lib_root.join("Roadtrip").join("horizon.flac");
    fs::create_dir_all(copy_older.parent().unwrap()).unwrap();
    fs::create_dir_all(copy_newer.parent().unwrap()).unwrap();
    fs::copy(&fixture_flac, &copy_older).unwrap();
    fs::copy(&fixture_flac, &copy_newer).unwrap();

    let art_a = vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82, 0x01,
    ];
    let mut art_b = art_a.clone();
    *art_b.last_mut().unwrap() = 0x02;
    let art_a_hash = hex::encode(Sha256::digest(&art_a));
    let art_b_hash = hex::encode(Sha256::digest(&art_b));

    // Favorites/horizon.flac: older copy with title="Old Title", common artist, non-empty album, art_a
    {
        let mut tf = Probe::open(&copy_older)
            .unwrap()
            .guess_file_type()
            .unwrap()
            .read()
            .unwrap();
        let ptype = tf.primary_tag_type();
        if tf.tag(ptype).is_none() {
            tf.insert_tag(Tag::new(ptype));
        }
        let tag = tf.tag_mut(ptype).unwrap();
        tag.set_title("Old Title".to_string());
        tag.set_artist("Common Artist".to_string());
        tag.set_album("Older NonEmpty Album".to_string());
        tag.push_picture(
            Picture::unchecked(art_a.clone())
                .pic_type(PictureType::CoverFront)
                .mime_type(MimeType::Png)
                .build(),
        );
        tf.save_to_path(&copy_older, WriteOptions::default())
            .unwrap();
    }

    // Roadtrip/horizon.flac: newer copy with title="New Title", common artist, no album, genre="Ambient", art_b
    {
        let mut tf = Probe::open(&copy_newer)
            .unwrap()
            .guess_file_type()
            .unwrap()
            .read()
            .unwrap();
        let ptype = tf.primary_tag_type();
        if tf.tag(ptype).is_none() {
            tf.insert_tag(Tag::new(ptype));
        }
        let tag = tf.tag_mut(ptype).unwrap();
        tag.set_title("New Title".to_string());
        tag.set_artist("Common Artist".to_string());
        tag.set_genre("Ambient".to_string());
        tag.push_picture(
            Picture::unchecked(art_b.clone())
                .pic_type(PictureType::CoverFront)
                .mime_type(MimeType::Png)
                .build(),
        );
        tf.save_to_path(&copy_newer, WriteOptions::default())
            .unwrap();
    }

    fs::OpenOptions::new()
        .write(true)
        .open(&copy_older)
        .unwrap()
        .set_modified(UNIX_EPOCH + StdDuration::from_secs(1_700_000_000))
        .unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&copy_newer)
        .unwrap()
        .set_modified(UNIX_EPOCH + StdDuration::from_secs(1_700_001_000))
        .unwrap();

    scan_library(&store, &lib_root).unwrap();

    let conflicts = store.list_sync_conflicts(true).unwrap();
    assert!(!conflicts.is_empty());
    assert!(
        conflicts
            .iter()
            .all(|c| c.conflict_kind == ConflictKind::InitialDivergence)
    );
    // Identical field ("artist") must NOT produce a conflict.
    assert!(!conflicts.iter().any(|c| c.field_name == "artist"));

    // title: newest mtime wins ("New Title" beats "Old Title").
    let title_conflict = conflicts.iter().find(|c| c.field_name == "title").unwrap();
    assert_eq!(title_conflict.winning_value.as_deref(), Some("New Title"));
    assert_eq!(title_conflict.losing_value.as_deref(), Some("Old Title"));

    // album: non-empty wins even when coming from the older file.
    let album_conflict = conflicts.iter().find(|c| c.field_name == "album").unwrap();
    assert_eq!(
        album_conflict.winning_value.as_deref(),
        Some("Older NonEmpty Album")
    );
    assert_eq!(album_conflict.losing_value.as_deref(), None);

    // genre: non-empty wins.
    let genre_conflict = conflicts.iter().find(|c| c.field_name == "genre").unwrap();
    assert_eq!(genre_conflict.winning_value.as_deref(), Some("Ambient"));
    assert_eq!(genre_conflict.losing_value.as_deref(), None);

    // cover_art_hash: newest wins (art_b) AND both Cover Art blobs are cached & queued for revertability.
    let art_conflict = conflicts
        .iter()
        .find(|c| c.field_name == "cover_art_hash")
        .unwrap();
    assert_eq!(
        art_conflict.winning_value.as_deref(),
        Some(art_b_hash.as_str())
    );
    assert_eq!(
        art_conflict.losing_value.as_deref(),
        Some(art_a_hash.as_str())
    );
    assert!(store.load_cached_cover_art(&art_a_hash).unwrap().is_some());
    assert!(store.load_cached_cover_art(&art_b_hash).unwrap().is_some());

    let outbox = store.pending_outbox().unwrap();
    assert_eq!(
        outbox
            .iter()
            .filter(|i| i.entity_type == CatalogEntityType::SyncConflict)
            .count(),
        4
    );

    // Both copies on disk must converge onto the deterministic winning tags.
    let older_after = inspect_audio_file(&copy_older).unwrap();
    let newer_after = inspect_audio_file(&copy_newer).unwrap();
    assert_eq!(older_after.tags.title.as_deref(), Some("New Title"));
    assert_eq!(older_after.tags.artist.as_deref(), Some("Common Artist"));
    assert_eq!(
        older_after.tags.album.as_deref(),
        Some("Older NonEmpty Album")
    );
    assert_eq!(older_after.tags.genre.as_deref(), Some("Ambient"));
    assert_eq!(
        older_after
            .tags
            .cover_art
            .as_ref()
            .map(|c| c.art_hash.as_str()),
        Some(art_b_hash.as_str())
    );
    assert_eq!(newer_after.tags.title.as_deref(), Some("New Title"));
    assert_eq!(
        newer_after.tags.album.as_deref(),
        Some("Older NonEmpty Album")
    );
}

#[test]
fn scan_library_detects_missing_local_file_and_enqueues_membership_tombstone_while_ignoring_trash()
{
    let tmp = TempDir::new().unwrap();
    let lib = tmp.path().join("library");
    let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
    let device_id = Uuid::new_v4();
    store
        .set_device_registration(device_id, "http://127.0.0.1:0", &lib)
        .unwrap();

    let track_path = lib.join("Roadtrip").join("track.flac");
    write_minimal_flac(&track_path, [7u8; 16], 44_100, 2, 16, 44_100);
    // Files inside .lomus/trash/ must be ignored by Local Scan.
    write_minimal_flac(
        &lib.join(".lomus").join("trash").join("ignored.flac"),
        [8u8; 16],
        44_100,
        2,
        16,
        44_100,
    );

    let first = scan_library(&store, &lib).unwrap();
    assert_eq!(first.scanned_files, 1);

    let outbox = store.pending_outbox().unwrap();
    assert_eq!(outbox.len(), 3);
    // Simulate completed sync: apply server-confirmed versions (1) and clear outbox.
    let now = chrono::Utc::now();
    let deltas: Vec<CatalogDeltaEntry> = outbox
        .iter()
        .enumerate()
        .map(|(idx, item)| {
            let mut payload = item.payload.clone();
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("version".to_string(), serde_json::json!(1));
            }
            CatalogDeltaEntry {
                seq: (idx + 1) as i64,
                entity_type: item.entity_type,
                entity_id: item.entity_id.clone(),
                op: MutationOp::Upsert,
                payload,
                origin_device_id: device_id,
                created_at: now,
            }
        })
        .collect();
    store.apply_deltas_and_advance_seq(&deltas, 3).unwrap();
    let outbox_ids: Vec<i64> = outbox.iter().map(|i| i.outbox_id).collect();
    store.remove_outbox_items(&outbox_ids).unwrap();

    // Remove the file locally and re-scan.
    fs::remove_file(&track_path).unwrap();
    let second = scan_library(&store, &lib).unwrap();
    assert_eq!(second.scanned_files, 0);
    assert_eq!(second.enqueued_mutations, 1);

    let after_outbox = store.pending_outbox().unwrap();
    assert_eq!(after_outbox.len(), 1);
    assert_eq!(
        after_outbox[0].entity_type,
        CatalogEntityType::PlaylistMembership
    );
    assert_eq!(after_outbox[0].op, MutationOp::Tombstone);
    assert_eq!(after_outbox[0].base_version, 1);
    assert!(store.list_local_files().unwrap().is_empty());

    // Re-scanning does not enqueue duplicate tombstones.
    let third = scan_library(&store, &lib).unwrap();
    assert_eq!(third.enqueued_mutations, 0);
    assert_eq!(store.pending_outbox().unwrap().len(), 1);
}

#[test]
fn local_trash_retains_for_30_days_and_purges_expired_entries() {
    let tmp = TempDir::new().unwrap();
    let lib = tmp.path().join("library");
    let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
    let device_id = Uuid::new_v4();
    store
        .set_device_registration(device_id, "http://127.0.0.1:0", &lib)
        .unwrap();

    let track_id = Uuid::new_v4();
    let trash_rel = format!(".lomus/trash/{track_id}_track.flac");
    let trash_abs = lib.join(&trash_rel);
    write_minimal_flac(&trash_abs, [9u8; 16], 44_100, 2, 16, 44_100);

    let t0 = chrono::Utc::now();
    store
        .record_local_trash(&LocalTrashEntry {
            trash_id: 0,
            track_id,
            codec: "flac".to_string(),
            stream_hash: "hash-9".to_string(),
            original_relative_path: "Roadtrip/track.flac".to_string(),
            trash_relative_path: trash_rel.clone(),
            byte_size: 42,
            trashed_at: t0,
        })
        .unwrap();
    assert_eq!(store.list_local_trash().unwrap().len(), 1);

    // Within 30 days: must not purge.
    let purged_early = store
        .purge_local_trash(&lib, &RealFsOps, t0 + chrono::Duration::days(15))
        .unwrap();
    assert_eq!(purged_early, 0);
    assert!(trash_abs.exists());
    assert_eq!(store.list_local_trash().unwrap().len(), 1);

    // Past 30 days: file and local_trash record must both be purged.
    let purged_expired = store
        .purge_local_trash(&lib, &RealFsOps, t0 + chrono::Duration::days(31))
        .unwrap();
    assert_eq!(purged_expired, 1);
    assert!(!trash_abs.exists());
    assert!(store.list_local_trash().unwrap().is_empty());
}

struct RenameLockFsOps {
    locked_substr: &'static str,
}

impl FsOps for RenameLockFsOps {
    fn rename_file(&self, from: &Path, to: &Path) -> io::Result<()> {
        if from.to_string_lossy().contains(self.locked_substr)
            || to.to_string_lossy().contains(self.locked_substr)
        {
            return Err(io::Error::new(
                io::ErrorKind::ResourceBusy,
                "simulated file lock",
            ));
        }
        fs::rename(from, to)
    }

    fn rename_dir(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        fs::remove_file(path)
    }

    fn retry_delays(&self) -> Vec<Duration> {
        vec![Duration::from_millis(1)]
    }
}

#[test]
fn scan_library_locked_external_rename_and_non_ascii_playlist_tombstone_safety() {
    let tmp = TempDir::new().unwrap();
    let lib = tmp.path().join("library");
    let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
    let device_id = Uuid::new_v4();
    store
        .set_device_registration(device_id, "http://127.0.0.1:0", &lib)
        .unwrap();

    let kept_path = lib.join("Été").join("kept.flac");
    let del_path = lib.join("Été").join("other.flac");
    write_minimal_flac(&kept_path, [0x41; 16], 44_100, 2, 16, 44_100);
    write_minimal_flac(&del_path, [0x42; 16], 44_100, 2, 16, 44_100);

    let first = scan_library(&store, &lib).unwrap();
    assert_eq!(first.scanned_files, 2);

    // Clear initial outbox and mark tracks/memberships synced at v1 via CatalogDeltaEntry.
    let outbox = store.pending_outbox().unwrap();
    let now = chrono::Utc::now();
    let deltas: Vec<CatalogDeltaEntry> = outbox
        .iter()
        .enumerate()
        .map(|(idx, item)| {
            let mut payload = item.payload.clone();
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("version".to_string(), serde_json::json!(1));
            }
            CatalogDeltaEntry {
                seq: (idx + 1) as i64,
                entity_type: item.entity_type,
                entity_id: item.entity_id.clone(),
                op: MutationOp::Upsert,
                payload,
                origin_device_id: device_id,
                created_at: now,
            }
        })
        .collect();
    store
        .apply_deltas_and_advance_seq(&deltas, deltas.len() as i64)
        .unwrap();
    let ids: Vec<i64> = outbox.iter().map(|i| i.outbox_id).collect();
    store.remove_outbox_items(&ids).unwrap();

    // Externally rename kept.flac -> renamed_locked.flac while locked, AND delete other.flac
    // in the non-ASCII "Été" folder.
    let renamed_path = lib.join("Été").join("renamed_locked.flac");
    fs::rename(&kept_path, &renamed_path).unwrap();
    fs::remove_file(&del_path).unwrap();

    let lock_fs = RenameLockFsOps {
        locked_substr: "renamed_locked.flac",
    };
    let scan2 = scan_library_with_fs(&store, &lib, &lock_fs).unwrap();
    assert_eq!(scan2.deferred_fs_ops, 1);

    let pending_ops = store.list_pending_fs_ops().unwrap();
    assert_eq!(pending_ops.len(), 1);
    assert_eq!(pending_ops[0].op_kind, PendingFsOpKind::RenameFile);

    // Outbox must contain ONLY the tombstone for `other.flac`, NOT a false tombstone for `kept.flac`!
    let outbox2 = store.pending_outbox().unwrap();
    assert_eq!(outbox2.len(), 1);
    assert_eq!(
        outbox2[0].entity_type,
        CatalogEntityType::PlaylistMembership
    );
    assert_eq!(outbox2[0].op, MutationOp::Tombstone);

    let remaining_local: Vec<String> = store
        .list_local_files()
        .unwrap()
        .into_iter()
        .map(|lf| lf.relative_path)
        .collect();
    assert_eq!(remaining_local, vec!["Été/kept.flac".to_string()]);
}

fn minimal_png_with_dimensions(width: u32, height: u32) -> Vec<u8> {
    let mut png = Vec::new();
    png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    png.extend_from_slice(&13u32.to_be_bytes());
    png.extend_from_slice(b"IHDR");
    png.extend_from_slice(&width.to_be_bytes());
    png.extend_from_slice(&height.to_be_bytes());
    png.extend_from_slice(&[8, 2, 0, 0, 0]);
    png.extend_from_slice(&0u32.to_be_bytes()); // CRC placeholder
    png.extend_from_slice(&0u32.to_be_bytes());
    png.extend_from_slice(b"IEND");
    png.extend_from_slice(&0u32.to_be_bytes());
    png
}

#[test]
fn on_demand_cover_art_scan_skips_cache_records_dims_and_gc_prunes_redundant_files() {
    use chrono::Utc;
    use lomus_core::{
        ConflictKind, EmbeddedTags, PendingFsOpPayload, SyncConflict, Track, cover_art_from_bytes,
        inspect_audio_file, write_tags_to_temp_and_verify,
    };

    let tmp = TempDir::new().unwrap();
    let lib = tmp.path().join("Music");
    let db = tmp.path().join("lomus.db");
    let store = LocalStore::open(&db).unwrap();
    let device_id = Uuid::new_v4();
    store
        .set_device_registration(device_id, "http://127.0.0.1:0", &lib)
        .unwrap();

    let png_bytes = minimal_png_with_dimensions(640, 480);
    let art = cover_art_from_bytes(png_bytes).unwrap();
    let flac_path = lib.join("Chill").join("embedded.flac");
    write_minimal_flac(&flac_path, [0x44; 16], 44_100, 2, 16, 44_100);
    let initial = inspect_audio_file(&flac_path).unwrap();
    let tags = EmbeddedTags {
        title: Some("Embedded".to_string()),
        cover_art: Some(art.clone()),
        ..EmbeddedTags::default()
    };
    let tmp_tagged = write_tags_to_temp_and_verify(
        &lib,
        &flac_path,
        &initial.codec,
        &initial.stream_hash,
        &tags,
    )
    .unwrap();
    fs::rename(&tmp_tagged, &flac_path).unwrap();

    // 1. Normal scan indexes metadata + dimensions without writing `.lomus/art/<hash>`.
    let _ = scan_library(&store, &lib).unwrap();
    let art_cache_path = lib.join(".lomus").join("art").join(&art.art_hash);
    assert!(
        !art_cache_path.exists(),
        "untouched embedded art must not be copied into .lomus/art/"
    );
    let blobs = store.list_cover_art_blobs().unwrap();
    assert_eq!(blobs.len(), 1);
    assert_eq!(blobs[0].0.art_hash, art.art_hash);
    assert!(blobs[0].1.is_none());
    assert_eq!(
        store
            .list_cover_art_dimensions()
            .unwrap()
            .get(&art.art_hash),
        Some(&(640, 480))
    );
    assert!(store.has_local_cover_art(&lib, &art.art_hash).unwrap());
    let extracted = store
        .load_local_cover_art(&lib, &art.art_hash)
        .unwrap()
        .expect("on-demand extraction must return verified embedded art");
    assert_eq!(extracted.bytes, art.bytes);

    // Promote outbox rows into local catalog tables so GC sees live track_tags.
    let now = Utc::now();
    let mut track_id = None;
    let outbox = store.pending_outbox().unwrap();
    let deltas: Vec<CatalogDeltaEntry> = outbox
        .iter()
        .enumerate()
        .map(|(i, item)| {
            if item.entity_type == CatalogEntityType::Track {
                let t: Track = serde_json::from_value(item.payload.clone()).unwrap();
                track_id = Some(t.track_id);
            }
            CatalogDeltaEntry {
                seq: (i + 1) as i64,
                entity_type: item.entity_type,
                entity_id: item.entity_id.clone(),
                op: MutationOp::Upsert,
                payload: item.payload.clone(),
                origin_device_id: device_id,
                created_at: now,
            }
        })
        .collect();
    store
        .apply_deltas_and_advance_seq(&deltas, deltas.len() as i64)
        .unwrap();
    let ids: Vec<i64> = outbox.iter().map(|i| i.outbox_id).collect();
    store.remove_outbox_items(&ids).unwrap();
    let track_id = track_id.unwrap();

    // 2. Simulate an upgrade from v7 with a pre-existing `.lomus/art/<hash>` file and NULL width/height.
    fs::create_dir_all(art_cache_path.parent().unwrap()).unwrap();
    fs::write(&art_cache_path, &art.bytes).unwrap();
    store
        .record_cover_art_cached_path(
            &art.art_hash,
            &art.mime_type,
            art.bytes.len() as i64,
            &art_cache_path,
        )
        .unwrap();
    let raw_conn = rusqlite::Connection::open(&db).unwrap();
    raw_conn
        .execute(
            "UPDATE cover_art_blobs SET width = NULL, height = NULL WHERE art_hash = ?1",
            rusqlite::params![art.art_hash],
        )
        .unwrap();
    drop(raw_conn);
    assert!(store.list_cover_art_dimensions().unwrap().is_empty());

    // 3. A pending WriteTags op on the track protects its cache copy from Tier 2 pruning.
    let op_id = store
        .enqueue_pending_fs_op(
            &PendingFsOpPayload::WriteTags {
                relative_path: "Chill/embedded.flac".to_string(),
                track_id,
            },
            1,
            "locked",
        )
        .unwrap();
    let pruned_locked = store.gc_local_cover_art(&lib).unwrap();
    assert!(pruned_locked.is_empty());
    assert!(art_cache_path.exists());
    store.remove_pending_fs_op(op_id).unwrap();

    // 4. An unresolved sync_conflict protects the art from Tier 2 pruning.
    let conflict = SyncConflict {
        conflict_id: Uuid::new_v4(),
        conflict_kind: ConflictKind::InitialDivergence,
        entity_type: CatalogEntityType::TrackTag,
        entity_id: format!("{track_id}:cover_art_hash"),
        track_id: Some(track_id),
        playlist_id: None,
        field_name: "cover_art_hash".to_string(),
        winning_value: Some(art.art_hash.clone()),
        winning_device_id: Some(device_id),
        winning_edited_at: Some(now),
        losing_value: Some("deadbeef".repeat(8)),
        losing_device_id: Some(Uuid::new_v4()),
        losing_edited_at: Some(now),
        resolved_at: None,
        resolution: None,
        resolved_by: None,
        created_at: now,
    };
    store.record_sync_conflict(&conflict).unwrap();
    assert!(store.gc_local_cover_art(&lib).unwrap().is_empty());
    assert!(art_cache_path.exists());
    let mut resolved = conflict;
    resolved.resolved_at = Some(now);
    store.record_sync_conflict(&resolved).unwrap();

    // 5. Once unpinned and verified embedded, GC backfills (width, height), unlinks `.lomus/art/<hash>`,
    //    clears local_cached_path, AND keeps the cover_art_blobs row intact.
    let pruned = store.gc_local_cover_art(&lib).unwrap();
    assert_eq!(pruned, vec![art.art_hash.clone()]);
    assert!(!art_cache_path.exists());
    let blobs_after = store.list_cover_art_blobs().unwrap();
    assert_eq!(blobs_after.len(), 1);
    assert!(blobs_after[0].1.is_none());
    assert_eq!(
        store
            .list_cover_art_dimensions()
            .unwrap()
            .get(&art.art_hash),
        Some(&(640, 480))
    );
}

#[test]
fn gc_protects_pending_outbox_cover_art_and_ignores_tombstoned_sources() {
    use chrono::Utc;
    use lomus_core::{
        ConflictKind, EmbeddedTags, PendingFsOpPayload, SyncConflict, Track, TrackTag,
        cover_art_from_bytes, inspect_audio_file, write_tags_to_temp_and_verify,
    };

    let tmp = TempDir::new().unwrap();
    let lib = tmp.path().join("lib");
    let db = tmp.path().join("lomus.db");
    fs::create_dir_all(lib.join("Chill")).unwrap();

    let store = LocalStore::open(&db).unwrap();
    let device_id = Uuid::new_v4();
    store
        .set_device_registration(device_id, "http://127.0.0.1:8080", &lib)
        .unwrap();

    let art = cover_art_from_bytes(minimal_png_with_dimensions(320, 240)).unwrap();
    let track_path = lib.join("Chill").join("tombstoned.flac");
    write_minimal_flac(&track_path, [0x55; 16], 44_100, 2, 16, 44_100);
    let initial = inspect_audio_file(&track_path).unwrap();
    let tags = EmbeddedTags {
        title: Some("Tombstoned".to_string()),
        cover_art: Some(art.clone()),
        ..EmbeddedTags::default()
    };
    let temp_flac = write_tags_to_temp_and_verify(
        &lib,
        &track_path,
        &initial.codec,
        &initial.stream_hash,
        &tags,
    )
    .unwrap();
    fs::rename(&temp_flac, &track_path).unwrap();

    // Case 1: Tombstoned track still on disk must NOT let Tier 2 GC prune `.lomus/art/<hash>`.
    lomus_core::scan_library(&store, &lib).unwrap();
    let now = Utc::now();
    let outbox = store.pending_outbox().unwrap();
    let mut track_opt = None;
    let deltas: Vec<CatalogDeltaEntry> = outbox
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let mut payload = item.payload.clone();
            if item.entity_type == CatalogEntityType::Track {
                let mut t: Track = serde_json::from_value(payload).unwrap();
                t.deleted_at = Some(now);
                track_opt = Some(t.clone());
                payload = serde_json::to_value(&t).unwrap();
            }
            CatalogDeltaEntry {
                seq: (i + 1) as i64,
                entity_type: item.entity_type,
                entity_id: item.entity_id.clone(),
                op: MutationOp::Upsert,
                payload,
                origin_device_id: device_id,
                created_at: now,
            }
        })
        .collect();
    store
        .apply_deltas_and_advance_seq(&deltas, deltas.len() as i64)
        .unwrap();
    let outbox_ids: Vec<i64> = outbox.iter().map(|i| i.outbox_id).collect();
    store.remove_outbox_items(&outbox_ids).unwrap();
    let track = track_opt.unwrap();

    // Before caching: live source queries ignore the tombstoned track, while load_local_cover_art
    // can still extract it for duplicate consolidation before `.lomus/trash/` move completes.
    assert!(
        store
            .list_local_cover_art_sources(&lib, &art.art_hash)
            .unwrap()
            .is_empty()
    );
    assert!(!store.has_local_cover_art(&lib, &art.art_hash).unwrap());
    assert!(
        store
            .load_local_cover_art(&lib, &art.art_hash)
            .unwrap()
            .is_some()
    );

    let cache_path = store.cache_cover_art(&lib, &art).unwrap();
    assert!(cache_path.is_file());
    // Protect from Tier 1 via an unresolved conflict; combined with empty live source queries above,
    // Tier 2 never treats a tombstoned track as a live source that authorizes pruning `.lomus/art/`.
    let conflict = SyncConflict {
        conflict_id: Uuid::new_v4(),
        conflict_kind: ConflictKind::InitialDivergence,
        entity_type: CatalogEntityType::TrackTag,
        entity_id: format!("{}:cover_art_hash", track.track_id),
        track_id: Some(track.track_id),
        playlist_id: None,
        field_name: "cover_art_hash".to_string(),
        winning_value: None,
        winning_device_id: Some(device_id),
        winning_edited_at: Some(now),
        losing_value: Some(art.art_hash.clone()),
        losing_device_id: Some(Uuid::new_v4()),
        losing_edited_at: Some(now),
        resolved_at: None,
        resolution: None,
        resolved_by: None,
        created_at: now,
    };
    store.record_sync_conflict(&conflict).unwrap();
    assert!(store.gc_local_cover_art(&lib).unwrap().is_empty());
    assert!(cache_path.is_file());

    // Case 2: Tier 1 GC must NOT delete a cached art blob referenced only by `sync_outbox` + pending `WriteTags`.
    let outbox_art =
        lomus_core::cover_art_from_bytes(minimal_png_with_dimensions(128, 128)).unwrap();
    let outbox_cache_path = store.cache_cover_art(&lib, &outbox_art).unwrap();
    let outbox_tag = TrackTag {
        track_id: track.track_id,
        field_name: "cover_art_hash".to_string(),
        field_value: Some(outbox_art.art_hash.clone()),
        edited_at: now,
        edited_by: device_id,
        version: 1,
    };
    let raw_conn = rusqlite::Connection::open(&db).unwrap();
    raw_conn
        .execute(
            "INSERT INTO sync_outbox (idempotency_key, entity_type, entity_id, op, base_version, payload_json, created_at)
             VALUES (?1, 'track_tag', ?2, 'upsert', 0, ?3, ?4)",
            rusqlite::params![
                Uuid::new_v4().to_string(),
                format!("{}:cover_art_hash", track.track_id),
                serde_json::to_string(&outbox_tag).unwrap(),
                now.to_rfc3339(),
            ],
        )
        .unwrap();
    drop(raw_conn);
    let op_id = store
        .enqueue_pending_fs_op(
            &PendingFsOpPayload::WriteTags {
                relative_path: "Chill/tombstoned.flac".to_string(),
                track_id: track.track_id,
            },
            1,
            "locked",
        )
        .unwrap();

    let pruned = store.gc_local_cover_art(&lib).unwrap();
    assert!(!pruned.contains(&outbox_art.art_hash));
    assert!(outbox_cache_path.is_file());

    // Once pending outbox + WriteTags are cleared, Tier 1 removes the unreferenced blob cleanly.
    let new_outbox_ids: Vec<i64> = store
        .pending_outbox()
        .unwrap()
        .into_iter()
        .map(|i| i.outbox_id)
        .collect();
    store.remove_outbox_items(&new_outbox_ids).unwrap();
    store.remove_pending_fs_op(op_id).unwrap();
    let pruned_after = store.gc_local_cover_art(&lib).unwrap();
    assert!(pruned_after.contains(&outbox_art.art_hash));
    assert!(!outbox_cache_path.exists());
}
