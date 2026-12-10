use lomus_core::{CatalogEntityType, CoreError, LocalStore, MutationOp, SyncMode, scan_library};
use std::fs;
use std::path::Path;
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
    assert_eq!(store.schema_version().unwrap(), 4);
    assert_eq!(store.journal_mode().unwrap().to_lowercase(), "wal");
    assert!(store.foreign_keys_enabled().unwrap());
    assert_eq!(store.get_last_pulled_seq().unwrap(), 0);
    assert_eq!(store.get_sync_mode().unwrap(), SyncMode::Auto);

    store.set_sync_mode(SyncMode::LocalOnly).unwrap();
    assert_eq!(store.get_sync_mode().unwrap(), SyncMode::LocalOnly);

    // Reopening is idempotent and preserves schema version and persisted sync_mode.
    drop(store);
    let reopened = LocalStore::open(&db_path).unwrap();
    assert_eq!(reopened.schema_version().unwrap(), 4);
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
