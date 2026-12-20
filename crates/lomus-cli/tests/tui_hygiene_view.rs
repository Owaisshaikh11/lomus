mod common;

use chrono::{Duration, Utc};
use common::{TuiTestDriver, press, spawn_test_server, write_minimal_flac};
use crossterm::event::KeyCode;
use lomus_cli::DesktopCredentialStore;
use lomus_cli::tui::state::{ActiveView, HygieneTab, InputMode, ModalKind, TrackEditField};
use lomus_cli::tui::theme::Theme;
use lomus_cli::tui::{TuiApp, TuiBackend};
use lomus_core::{
    BatchTrackUpdate, CatalogEntityType, ConflictKind, CoverArtData, CredentialStore, LocalStore,
    LocalTrashEntry, MemoryCatalogServer, MemoryDeviceDiscovery, SessionAdapters, SyncConflict,
    SyncRunOptions, SyncSession,
};
use ratatui::style::Color;
use sqlx::PgPool;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use tempfile::TempDir;
use uuid::Uuid;

fn memory_backend(
    server: &MemoryCatalogServer,
    name: &str,
    platform: &str,
) -> (TempDir, PathBuf, Uuid, TuiBackend) {
    let tmp = TempDir::new().unwrap();
    let lib_root = tmp.path().join("library");
    fs::create_dir_all(&lib_root).unwrap();
    let store = LocalStore::open(tmp.path().join("lomus.db")).unwrap();
    let device = server.register_device(Uuid::new_v4(), name, platform);
    store
        .set_device_registration(device.device_id, "http://127.0.0.1:8080", &lib_root)
        .unwrap();
    let creds: Arc<dyn CredentialStore> = Arc::new(DesktopCredentialStore::file_only(
        tmp.path().join("credentials.json"),
    ));
    creds.save_token(device.device_id, "tok-test").unwrap();

    let mut backend = TuiBackend::from_store(store, creds);
    backend.remote_override = Some(Arc::new(server.connect(device.device_id)));
    backend.discovery_override = Some(Arc::new(MemoryDeviceDiscovery::new()));
    (tmp, lib_root, device.device_id, backend)
}

async fn init_real_device(
    server_url: &str,
    secret: &str,
    name: &str,
    platform: &str,
) -> (TempDir, PathBuf, LocalStore, Arc<dyn CredentialStore>, Uuid) {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let lib_root = tmp.path().join("library");
    fs::create_dir_all(&lib_root).unwrap();

    lomus_cli::run_from_with_options(
        [
            "lomus",
            "--data-dir",
            data_dir.to_str().unwrap(),
            "init",
            "--server-url",
            server_url,
            "--name",
            name,
            "--platform",
            platform,
            "--library-root",
            lib_root.to_str().unwrap(),
            "--bootstrap-secret",
            secret,
        ],
        lomus_cli::CliRunOptions {
            use_os_keyring: false,
        },
    )
    .await
    .unwrap();

    let store = LocalStore::open(data_dir.join("lomus.db")).unwrap();
    let creds: Arc<dyn CredentialStore> = Arc::new(DesktopCredentialStore::file_only(
        data_dir.join("credentials.json"),
    ));
    let device_id = store.get_device_id().unwrap().unwrap();
    (tmp, lib_root, store, creds, device_id)
}

fn open_session(store: &LocalStore, creds: &Arc<dyn CredentialStore>) -> SyncSession {
    SyncSession::open_with(store.clone(), creds.clone(), SessionAdapters::default()).unwrap()
}

fn tag_update<'a>(updates: &'a [(&'a str, Option<&'a str>)]) -> BatchTrackUpdate<'a> {
    BatchTrackUpdate {
        add_playlist_ids: &[],
        remove_playlist_ids: &[],
        tag_updates: updates,
        tombstone: false,
    }
}

#[tokio::test]
async fn view3_empty_states_subtab_switching_breakpoints_and_no_color() {
    let server = MemoryCatalogServer::new();
    let (_tmp, _lib, _id, backend) = memory_backend(&server, "Linux Studio", "linux");

    let app = TuiApp::new(backend, Theme::new(true), 120, 40).unwrap();
    let mut driver = TuiTestDriver::new(app);

    driver.press_key(press(KeyCode::Char('3')));
    assert_eq!(driver.app.active_view(), ActiveView::Hygiene);
    assert_eq!(driver.app.hygiene_tab(), HygieneTab::Conflicts);

    let (wide, buf) = driver.render_frame(120, 40);
    assert!(wide.contains("[Conflicts (0)]"));
    assert!(wide.contains("[Duplicates (0)]"));
    assert!(wide.contains("[Missing Tags (0)]"));
    assert!(wide.contains("[Trash (0)]"));
    assert!(wide.contains("No unresolved Sync Conflicts"));
    for cell in &buf.content {
        assert_eq!(cell.fg, Color::Reset, "NO_COLOR must not emit fg color");
        assert_eq!(cell.bg, Color::Reset, "NO_COLOR must not emit bg color");
    }

    driver.press_key(press(KeyCode::Char(']')));
    assert_eq!(driver.app.hygiene_tab(), HygieneTab::Duplicates);
    assert!(
        driver
            .render_text(120, 40)
            .contains("No near-duplicates detected")
    );

    driver.press_key(press(KeyCode::Char(']')));
    assert_eq!(driver.app.hygiene_tab(), HygieneTab::MissingTags);
    assert!(
        driver
            .render_text(120, 40)
            .contains("All Tracks have core and extended metadata")
    );

    driver.press_key(press(KeyCode::Char(']')));
    assert_eq!(driver.app.hygiene_tab(), HygieneTab::Trash);
    assert!(
        driver
            .render_text(120, 40)
            .contains(".lomus/trash/ is empty")
    );

    driver.press_key(press(KeyCode::Char('[')));
    assert_eq!(driver.app.hygiene_tab(), HygieneTab::MissingTags);

    let medium = driver.render_text(96, 30);
    assert!(medium.contains("MISSING TAGS (0)"));
    let narrow = driver.render_text(60, 28);
    assert!(narrow.contains("MISSING TAGS (0)"));
}

#[tokio::test]
async fn view3_cover_art_conflict_formats_dimensions_mime_and_size() {
    let server = MemoryCatalogServer::new();
    let (_tmp, lib_root, dev_id, backend) = memory_backend(&server, "Linux Studio", "linux");

    let track_path = lib_root.join("Rock").join("anthem.flac");
    write_minimal_flac(&track_path, [0x41; 16]);
    let session = SyncSession::open_with(
        backend.store.clone(),
        backend.credentials.clone(),
        SessionAdapters {
            remote: backend.remote_override.clone(),
            discovery: Arc::new(MemoryDeviceDiscovery::new()),
            ..SessionAdapters::default()
        },
    )
    .unwrap();
    session.scan_library().unwrap();
    let snap = backend.store.effective_library_snapshot().unwrap();
    let tid = snap.tracks[0].track_id;

    let hash_a = "aaaa111122223333";
    let hash_b = "bbbb444455556666";
    backend
        .store
        .cache_cover_art(
            &lib_root,
            &CoverArtData {
                art_hash: hash_a.to_string(),
                mime_type: "image/jpeg".to_string(),
                bytes: vec![0xFF; 20480],
            },
        )
        .unwrap();
    backend
        .store
        .cache_cover_art(
            &lib_root,
            &CoverArtData {
                art_hash: hash_b.to_string(),
                mime_type: "image/png".to_string(),
                bytes: vec![0x89; 51200],
            },
        )
        .unwrap();
    backend
        .store
        .record_sync_conflict(&SyncConflict {
            conflict_id: Uuid::new_v4(),
            conflict_kind: ConflictKind::LwwCollision,
            entity_type: CatalogEntityType::TrackTag,
            entity_id: tid.to_string(),
            track_id: Some(tid),
            playlist_id: None,
            field_name: "cover_art_hash".to_string(),
            winning_value: Some(hash_a.to_string()),
            winning_edited_at: Some(Utc::now()),
            winning_device_id: Some(dev_id),
            losing_value: Some(hash_b.to_string()),
            losing_edited_at: Some(Utc::now() - Duration::minutes(2)),
            losing_device_id: Some(Uuid::new_v4()),
            created_at: Utc::now(),
            resolved_at: None,
            resolution: None,
            resolved_by: None,
        })
        .unwrap();

    let app = TuiApp::new(backend, Theme::new(false), 120, 40).unwrap();
    let mut driver = TuiTestDriver::new(app);
    driver.press_key(press(KeyCode::Char('3')));

    let screen = driver.render_text(120, 40);
    assert!(
        screen.contains("[Latest wins]"),
        "expected [Latest wins] badge: {screen}"
    );
    assert!(
        screen.contains("[JPEG · 20.0 KB]"),
        "expected formatted winning cover art spec: {screen}"
    );
    assert!(
        screen.contains("[PNG · 50.0 KB]"),
        "expected formatted losing cover art spec: {screen}"
    );
    assert!(
        !screen.contains(hash_a),
        "should not expose raw cover art hash"
    );
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn view3_conflicts_resolve_accept_and_revert_against_real_server(pool: PgPool) {
    let secret = "hygiene-conflicts-secret";
    let server_url = spawn_test_server(pool, secret).await;

    let (_tmp_a, lib_a, store_a, creds_a, _dev_a) =
        init_real_device(&server_url, secret, "Desk A", "linux").await;
    let (_tmp_b, _lib_b, store_b, creds_b, dev_b) =
        init_real_device(&server_url, secret, "Desk B", "linux").await;

    // Seed a single track from Desk A and pull it onto Desk B.
    write_minimal_flac(&lib_a.join("Ambient").join("drift.flac"), [0x21; 16]);
    let sess_a = open_session(&store_a, &creds_a);
    let sess_b = open_session(&store_b, &creds_b);
    sess_a.scan_library().unwrap();
    sess_a.sync_with(SyncRunOptions::default()).await.unwrap();
    sess_b.sync_with(SyncRunOptions::default()).await.unwrap();

    let tid = store_a.effective_library_snapshot().unwrap().tracks[0].track_id;

    // Create real lww_collisions on BOTH `title` (to test Revert `r`) and `album` (to test Accept Winner `a`).
    sess_a
        .batch_update_tracks(
            &[tid],
            &tag_update(&[("title", Some("Drift (A)")), ("album", Some("Ocean (A)"))]),
        )
        .unwrap();
    sess_a.sync_with(SyncRunOptions::default()).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    sess_b
        .batch_update_tracks(
            &[tid],
            &tag_update(&[("title", Some("Drift (B)")), ("album", Some("Ocean (B)"))]),
        )
        .unwrap();
    sess_b.sync_with(SyncRunOptions::default()).await.unwrap();
    sess_a.sync_with(SyncRunOptions::default()).await.unwrap();

    let server_conflicts = store_a.list_sync_conflicts(false).unwrap();
    assert!(
        server_conflicts.len() >= 2,
        "expected 2 real lww_collision sync conflicts from Desk A/B divergence, got {}",
        server_conflicts.len()
    );
    let title_conflict = server_conflicts
        .iter()
        .find(|c| c.field_name == "title")
        .unwrap()
        .clone();
    let album_conflict = server_conflicts
        .iter()
        .find(|c| c.field_name == "album")
        .unwrap()
        .clone();

    // Record an `initial_divergence` conflict locally so the queue displays both [LWW] and [Initial].
    let artist_conflict = SyncConflict {
        conflict_id: Uuid::new_v4(),
        conflict_kind: ConflictKind::InitialDivergence,
        entity_type: CatalogEntityType::TrackTag,
        entity_id: tid.to_string(),
        track_id: Some(tid),
        playlist_id: None,
        field_name: "artist".to_string(),
        winning_value: Some("Artist Winner".to_string()),
        winning_edited_at: Some(Utc::now()),
        winning_device_id: Some(dev_b),
        losing_value: Some("Artist Overwritten".to_string()),
        losing_edited_at: Some(Utc::now() - Duration::minutes(5)),
        losing_device_id: None,
        created_at: Utc::now(),
        resolved_at: None,
        resolution: None,
        resolved_by: None,
    };
    store_a.record_sync_conflict(&artist_conflict).unwrap();

    let backend = TuiBackend::from_store(store_a.clone(), creds_a);
    let mut driver = TuiTestDriver::new(TuiApp::new(backend, Theme::new(false), 120, 40).unwrap());
    driver.press_key(press(KeyCode::Char('3')));

    let screen = driver.render_text(120, 40);
    assert!(
        screen.contains("[Latest wins]"),
        "expected [Latest wins] badge: {screen}"
    );
    assert!(
        screen.contains("[Initial]"),
        "expected [Initial] badge: {screen}"
    );
    assert!(
        screen.contains("Winning Value") && screen.contains("Overwritten Value"),
        "expected side-by-side diff headers: {screen}"
    );

    // Move cursor to the `title` lww_collision and revert it via `r` -> POST /conflicts/{id}/resolve.
    let title_idx = store_a
        .list_sync_conflicts(false)
        .unwrap()
        .iter()
        .position(|c| c.conflict_id == title_conflict.conflict_id)
        .unwrap();
    driver.press_key(press(KeyCode::Char('g')));
    for _ in 0..title_idx {
        driver.press_key(press(KeyCode::Char('j')));
    }
    driver.press_and_drain(press(KeyCode::Char('r'))).await;

    let resolved_title = store_a
        .get_sync_conflict(title_conflict.conflict_id)
        .unwrap()
        .unwrap();
    assert!(
        resolved_title.resolved_at.is_some(),
        "title conflict must be resolved on real lomus-server"
    );
    if let Some(expected_val) = title_conflict.losing_value {
        sess_a.sync_with(SyncRunOptions::default()).await.unwrap();
        let snap = store_a.effective_library_snapshot().unwrap();
        let tag_val = snap
            .track_tags
            .iter()
            .find(|t| t.track_id == tid && t.field_name == "title")
            .and_then(|t| t.field_value.clone());
        assert_eq!(tag_val.as_deref(), Some(expected_val.as_str()));
    }

    // Move cursor to the `album` lww_collision and Accept Winner via `a` -> POST /conflicts/{id}/resolve.
    let album_idx = store_a
        .list_sync_conflicts(false)
        .unwrap()
        .iter()
        .position(|c| c.conflict_id == album_conflict.conflict_id)
        .unwrap();
    driver.press_key(press(KeyCode::Char('g')));
    for _ in 0..album_idx {
        driver.press_key(press(KeyCode::Char('j')));
    }
    driver.press_and_drain(press(KeyCode::Char('a'))).await;

    let resolved_album = store_a
        .get_sync_conflict(album_conflict.conflict_id)
        .unwrap()
        .unwrap();
    assert!(
        resolved_album.resolved_at.is_some(),
        "album conflict must be accepted on real lomus-server"
    );
    if let Some(expected_val) = album_conflict.winning_value {
        sess_a.sync_with(SyncRunOptions::default()).await.unwrap();
        let snap = store_a.effective_library_snapshot().unwrap();
        let tag_val = snap
            .track_tags
            .iter()
            .find(|t| t.track_id == tid && t.field_name == "album")
            .and_then(|t| t.field_value.clone());
        assert_eq!(tag_val.as_deref(), Some(expected_val.as_str()));
    }
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn view3_duplicates_consolidate_ignore_and_missing_tags_jump_to_view1(pool: PgPool) {
    let secret = "hygiene-dups-secret";
    let server_url = spawn_test_server(pool, secret).await;

    let (_tmp, lib_root, store, creds, _dev_id) =
        init_real_device(&server_url, secret, "Studio", "linux").await;
    let sess = open_session(&store, &creds);

    // Pair 1 (Consolidate): same (Title, Artist), Track 2 has extra tags to backfill.
    write_minimal_flac(&lib_root.join("Rock").join("echo_master.flac"), [0x31; 16]);
    write_minimal_flac(&lib_root.join("Car").join("echo_copy.flac"), [0x32; 16]);
    // Pair 2 (Not a Duplicate): same (Title, Artist).
    write_minimal_flac(&lib_root.join("Rock").join("twin_a.flac"), [0x41; 16]);
    write_minimal_flac(&lib_root.join("Car").join("twin_b.flac"), [0x42; 16]);
    // Missing Core Tags track.
    write_minimal_flac(
        &lib_root.join("Inbox").join("untitled_demo.flac"),
        [0x51; 16],
    );

    sess.scan_library().unwrap();
    let snap = store.effective_library_snapshot().unwrap();
    let find_tid = |name: &str| {
        snap.tracks
            .iter()
            .find(|t| t.canonical_filename == name)
            .unwrap()
            .track_id
    };
    let echo_master = find_tid("echo_master.flac");
    let echo_copy = find_tid("echo_copy.flac");
    let twin_a = find_tid("twin_a.flac");
    let twin_b = find_tid("twin_b.flac");
    let untitled = find_tid("untitled_demo.flac");

    sess.batch_update_tracks(
        &[echo_master],
        &tag_update(&[("title", Some("Echoes")), ("artist", Some("Pink"))]),
    )
    .unwrap();
    sess.batch_update_tracks(
        &[echo_copy],
        &tag_update(&[
            ("title", Some("Echoes")),
            ("artist", Some("Pink")),
            ("album", Some("Meddle")),
            ("genre", Some("Prog")),
        ]),
    )
    .unwrap();
    sess.batch_update_tracks(
        &[twin_a, twin_b],
        &tag_update(&[
            ("title", Some("Twin Track")),
            ("artist", Some("Duo")),
            ("album", Some("Mirror")),
            ("genre", Some("Indie")),
            ("year", Some("2025")),
        ]),
    )
    .unwrap();
    sess.sync_with(SyncRunOptions::default()).await.unwrap();

    let backend = TuiBackend::from_store(store.clone(), creds);
    let mut driver = TuiTestDriver::new(TuiApp::new(backend, Theme::new(false), 120, 40).unwrap());
    driver.press_key(press(KeyCode::Char('3')));
    driver.press_key(press(KeyCode::Char(']')));
    assert_eq!(driver.app.hygiene_tab(), HygieneTab::Duplicates);

    let dup_screen = driver.render_text(120, 40);
    assert!(dup_screen.contains("DUPLICATES (2)"), "got: {dup_screen}");
    assert!(dup_screen.contains("2 Tracks"), "got: {dup_screen}");
    assert!(
        !dup_screen.contains("files ·"),
        "unexpected 'files' label: {dup_screen}"
    );
    assert!(
        dup_screen.contains("[KEEP]") && dup_screen.contains("[DROP]"),
        "got: {dup_screen}"
    );
    assert!(
        dup_screen.contains("/2 core"),
        "expected 2-core completeness label: {dup_screen}"
    );
    assert!(dup_screen.contains("FLAC") && dup_screen.contains("44.1 kHz"));
    assert!(dup_screen.contains("Playlist"));

    // Confirm modal defaults to [Cancel].
    driver.press_key(press(KeyCode::Char('c')));
    assert!(matches!(
        driver.app.mode(),
        InputMode::ModalOverlay(ModalKind::ConfirmConsolidateDuplicates {
            confirm_focused: false,
            ..
        })
    ));
    let modal_text = driver.render_text(120, 40);
    assert!(modal_text.contains("[ Cancel ]") && modal_text.contains("[ Consolidate ]"));
    assert!(
        modal_text.contains("Tab Switch Button · Enter Confirm"),
        "expected accurate modal footer hint: {modal_text}"
    );
    // Enter on default Cancel aborts safely.
    driver.press_key(press(KeyCode::Enter));
    assert_eq!(driver.app.mode(), &InputMode::Browse);
    assert_eq!(
        store
            .query_hygiene_summary()
            .unwrap()
            .duplicate_groups
            .len(),
        2
    );

    // Consolidate for real against lomus-server.
    driver.press_key(press(KeyCode::Char('c')));
    driver.press_key(press(KeyCode::Tab));
    driver.press_and_drain(press(KeyCode::Enter)).await;
    assert_eq!(
        store
            .query_hygiene_summary()
            .unwrap()
            .duplicate_groups
            .len(),
        1
    );

    // Mark the remaining pair "Not a Duplicate" via `n`.
    driver.press_and_drain(press(KeyCode::Char('n'))).await;
    assert_eq!(
        store
            .query_hygiene_summary()
            .unwrap()
            .duplicate_groups
            .len(),
        0
    );
    assert_eq!(store.list_duplicate_ignores().unwrap().len(), 1);

    // Switch to Missing Tags sub-tab (`]`).
    driver.press_key(press(KeyCode::Char(']')));
    assert_eq!(driver.app.hygiene_tab(), HygieneTab::MissingTags);
    let missing_screen = driver.render_text(120, 40);
    assert!(
        missing_screen.contains("MISSING CORE TAGS"),
        "expected Missing Core Tags section: {missing_screen}"
    );
    assert!(
        missing_screen.contains("INCOMPLETE METADATA"),
        "expected Incomplete Metadata section: {missing_screen}"
    );
    let core_pos = missing_screen.find("MISSING CORE TAGS").unwrap();
    let inc_pos = missing_screen.find("INCOMPLETE METADATA").unwrap();
    assert!(
        core_pos < inc_pos,
        "Missing Core Tags must appear above Incomplete Metadata"
    );

    // Pressing Enter jumps directly to View 1 focused on `untitled_demo.flac` with Title editor open.
    driver.press_key(press(KeyCode::Enter));
    assert_eq!(driver.app.active_view(), ActiveView::Library);
    match driver.app.mode() {
        InputMode::EditTrackField(edit) => {
            assert_eq!(edit.track_id, untitled);
            assert_eq!(edit.field, TrackEditField::Title);
        }
        other => panic!("expected EditTrackField on Title, got {other:?}"),
    }
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn view3_trash_tab_shares_view4_restore_and_purge_against_real_server(pool: PgPool) {
    let secret = "hygiene-trash-secret";
    let server_url = spawn_test_server(pool, secret).await;

    let (_tmp, lib_root, store, creds, _dev_id) =
        init_real_device(&server_url, secret, "Studio", "linux").await;
    let sess = open_session(&store, &creds);

    write_minimal_flac(&lib_root.join("Vault").join("recover_me.flac"), [0x61; 16]);
    write_minimal_flac(&lib_root.join("Vault").join("purge_me.flac"), [0x62; 16]);
    sess.scan_library().unwrap();
    sess.sync_with(SyncRunOptions::default()).await.unwrap();

    let snap = store.effective_library_snapshot().unwrap();
    let recover_t = snap
        .tracks
        .iter()
        .find(|t| t.canonical_filename == "recover_me.flac")
        .unwrap()
        .clone();
    let purge_t = snap
        .tracks
        .iter()
        .find(|t| t.canonical_filename == "purge_me.flac")
        .unwrap()
        .clone();

    // Tombstone both tracks and move local files into `.lomus/trash/`.
    sess.batch_update_tracks(
        &[recover_t.track_id, purge_t.track_id],
        &BatchTrackUpdate {
            add_playlist_ids: &[],
            remove_playlist_ids: &[],
            tag_updates: &[],
            tombstone: true,
        },
    )
    .unwrap();
    sess.sync_with(SyncRunOptions::default()).await.unwrap();
    let trash_dir = lib_root.join(".lomus").join("trash");
    fs::create_dir_all(&trash_dir).unwrap();
    for (tr, rel, age_days) in [
        (&recover_t, "Vault/recover_me.flac", 2),
        (&purge_t, "Vault/purge_me.flac", 1),
    ] {
        let trash_rel = format!(".lomus/trash/{}", tr.canonical_filename);
        let trash_abs = lib_root.join(&trash_rel);
        write_minimal_flac(&trash_abs, [0x63; 16]);
        store
            .record_local_trash(&LocalTrashEntry {
                trash_id: 0,
                track_id: tr.track_id,
                codec: tr.codec.clone(),
                stream_hash: tr.stream_hash.clone(),
                original_relative_path: rel.to_string(),
                trash_relative_path: trash_rel,
                byte_size: 42,
                trashed_at: Utc::now() - Duration::days(age_days),
            })
            .unwrap();
    }

    let backend = TuiBackend::from_store(store.clone(), creds);
    let mut driver = TuiTestDriver::new(TuiApp::new(backend, Theme::new(false), 120, 40).unwrap());

    // Open View 3 -> Trash sub-tab (`[` wraps directly from Conflicts to Trash).
    driver.press_key(press(KeyCode::Char('3')));
    driver.press_key(press(KeyCode::Char('[')));
    assert_eq!(driver.app.hygiene_tab(), HygieneTab::Trash);

    let screen = driver.render_text(120, 40);
    assert!(screen.contains(".LOMUS/TRASH (2)"), "got: {screen}");
    assert!(screen.contains("recover_me.flac"));
    assert!(screen.contains("purge_me.flac"));

    // Restore first entry (oldest expiry: recover_me.flac).
    driver.press_and_drain(press(KeyCode::Char('r'))).await;
    assert_eq!(store.list_local_trash().unwrap().len(), 1);
    assert_eq!(
        store.list_local_trash().unwrap()[0].track_id,
        purge_t.track_id
    );

    // Purge remaining entry via `D` modal (default Cancel first, then confirm).
    driver.press_key(press(KeyCode::Char('D')));
    assert!(matches!(
        driver.app.mode(),
        InputMode::ModalOverlay(ModalKind::ConfirmPurgeTrash {
            confirm_focused: false,
            ..
        })
    ));
    driver.press_key(press(KeyCode::Enter));
    assert_eq!(store.list_local_trash().unwrap().len(), 1);

    driver.press_key(press(KeyCode::Char('D')));
    driver.press_key(press(KeyCode::Tab));
    driver.press_and_drain(press(KeyCode::Enter)).await;
    assert_eq!(store.list_local_trash().unwrap().len(), 0);
}
