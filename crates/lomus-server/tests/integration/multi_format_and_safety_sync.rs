use lofty::config::WriteOptions;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::probe::Probe;
use lofty::tag::{Accessor, ItemKey, Tag, items::Timestamp};
use lomus_core::{
    CoreError, CredentialStore, FsOps, InitOptions, LocalStore, MemoryCredentialStore, RealFsOps,
    SessionAdapters, SyncSession, inspect_audio_file,
};
use lomus_server::{ServerConfig, router};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;
use tempfile::TempDir;
use tokio::net::TcpListener;

async fn spawn_test_server(pool: PgPool, bootstrap_secret: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = router(
        pool,
        ServerConfig {
            bootstrap_secret: bootstrap_secret.to_string(),
            r2: None,
        },
    );
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("lomus-core")
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn copy_zero_md5_flac(dst: &Path) {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let mut bytes = fs::read(fixture_path("sample.flac")).unwrap();
    for b in &mut bytes[26..42] {
        *b = 0;
    }
    fs::write(dst, bytes).unwrap();
}

fn minimal_png_bytes() -> Vec<u8> {
    vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ]
}

struct SimulatedLockFsOps {
    locked_substr: String,
    locked: Arc<AtomicBool>,
    attempts: Arc<AtomicUsize>,
    fast_delays: bool,
}

impl FsOps for SimulatedLockFsOps {
    fn rename_file(&self, from: &Path, to: &Path) -> io::Result<()> {
        if to.to_string_lossy().contains(&self.locked_substr)
            || from.to_string_lossy().contains(&self.locked_substr)
        {
            self.attempts.fetch_add(1, Ordering::SeqCst);
            if self.locked.load(Ordering::SeqCst) {
                return Err(io::Error::new(
                    io::ErrorKind::ResourceBusy,
                    "simulated Audacious sharing violation",
                ));
            }
        }
        fs::rename(from, to)
    }

    fn rename_dir(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    fn retry_delays(&self) -> Vec<Duration> {
        if self.fast_delays {
            vec![
                Duration::from_millis(5),
                Duration::from_millis(5),
                Duration::from_millis(5),
            ]
        } else {
            RealFsOps.retry_delays()
        }
    }
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn syncs_all_seven_codecs_and_zero_md5_flac_as_distinct_tracks(pool: PgPool) {
    let base_url = spawn_test_server(pool, "secret").await;
    let tmp = TempDir::new().unwrap();
    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    fs::create_dir_all(lib_a.join("Formats")).unwrap();
    fs::create_dir_all(&lib_b).unwrap();

    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let creds: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::new());

    let (session_a, _) = SyncSession::init(
        store_a,
        Arc::clone(&creds),
        InitOptions {
            server_url: &base_url,
            name: "linux-pc",
            platform: "linux",
            bootstrap_secret: "secret",
            library_root: &lib_a,
        },
    )
    .await
    .unwrap();
    let (session_b, _) = SyncSession::init(
        store_b,
        Arc::clone(&creds),
        InitOptions {
            server_url: &base_url,
            name: "windows-laptop",
            platform: "windows",
            bootstrap_secret: "secret",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();

    for (src, dst_name) in [
        ("sample.flac", "01.flac"),
        ("sample.wav", "02.wav"),
        ("sample.mp3", "03.mp3"),
        ("sample.opus", "04.opus"),
        ("sample.aac", "05.aac"),
        ("sample_alac.m4a", "06.m4a"),
        ("sample.ogg", "07.ogg"),
    ] {
        fs::copy(fixture_path(src), lib_a.join("Formats").join(dst_name)).unwrap();
    }
    copy_zero_md5_flac(&lib_a.join("Formats").join("08_zero.flac"));

    let sum_a = session_a.sync().await.unwrap();
    assert_eq!(sum_a.scan.scanned_files, 8);
    assert_eq!(sum_a.scan.hashed_files, 8);

    session_b.sync().await.unwrap();
    let tracks_b = session_b.store().list_tracks().unwrap();
    assert_eq!(tracks_b.len(), 8);

    let codecs: HashSet<_> = tracks_b.iter().map(|t| t.codec.as_str()).collect();
    assert_eq!(
        codecs,
        HashSet::from(["flac", "wav", "mp3", "opus", "aac", "alac", "ogg"])
    );
    let flac_tracks: Vec<_> = tracks_b.iter().filter(|t| t.codec == "flac").collect();
    assert_eq!(flac_tracks.len(), 2);
    assert_ne!(flac_tracks[0].stream_hash, flac_tracks[1].stream_hash);
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn external_tag_edits_and_catalog_rating_notes_sync_atomically_with_zero_audio_transfer(
    pool: PgPool,
) {
    let base_url = spawn_test_server(pool, "secret").await;
    let tmp = TempDir::new().unwrap();
    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    fs::create_dir_all(lib_a.join("Jazz")).unwrap();
    fs::create_dir_all(lib_b.join("Jazz")).unwrap();

    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let creds: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::new());

    let (session_a, _) = SyncSession::init(
        store_a,
        Arc::clone(&creds),
        InitOptions {
            server_url: &base_url,
            name: "linux-pc",
            platform: "linux",
            bootstrap_secret: "secret",
            library_root: &lib_a,
        },
    )
    .await
    .unwrap();
    let (session_b, _) = SyncSession::init(
        store_b,
        Arc::clone(&creds),
        InitOptions {
            server_url: &base_url,
            name: "android-phone",
            platform: "android",
            bootstrap_secret: "secret",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();

    let path_a = lib_a.join("Jazz").join("Blue.mp3");
    let path_b = lib_b.join("Jazz").join("Blue.mp3");
    fs::copy(fixture_path("sample.mp3"), &path_a).unwrap();
    fs::copy(fixture_path("sample.mp3"), &path_b).unwrap();

    let initial_info = inspect_audio_file(&path_a).unwrap();
    session_a.sync().await.unwrap();
    session_b.sync().await.unwrap();

    let track = session_a.store().list_tracks().unwrap().pop().unwrap();
    let original_date_added = track.date_added;
    let mtime_before_catalog_edit = fs::metadata(&path_a).unwrap().modified().unwrap();

    // Rating outside 1..=5 must be rejected.
    let bad_rating = session_a.update_track_tags(track.track_id, &[("rating", Some("6"))], None);
    assert!(matches!(bad_rating, Err(CoreError::InvalidTagField(_))));

    // Catalog-only Rating & Notes must NOT touch the audio file on disk.
    session_a
        .update_track_tags(
            track.track_id,
            &[
                ("rating", Some("5")),
                ("notes", Some("Late night stereo rip")),
            ],
            None,
        )
        .unwrap();
    assert_eq!(
        fs::metadata(&path_a).unwrap().modified().unwrap(),
        mtime_before_catalog_edit
    );

    // Simulate an external tagger (Picard / Mp3tag / Kid3) modifying embedded tags + Cover Art.
    let art = minimal_png_bytes();
    let art_hash = hex::encode(Sha256::digest(&art));
    {
        let mut tf = Probe::open(&path_a)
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
        tag.set_title("Blue in Green".to_string());
        tag.set_artist("Miles Davis".to_string());
        tag.set_album("Kind of Blue".to_string());
        tag.insert_text(ItemKey::AlbumArtist, "Miles Davis".to_string());
        tag.set_track(3);
        tag.set_disk(1);
        tag.set_date(Timestamp {
            year: 1959,
            ..Default::default()
        });
        tag.set_genre("Modal Jazz".to_string());
        tag.insert_text(ItemKey::Isrc, "USSM15900123".to_string());
        tag.push_picture(
            Picture::unchecked(art.clone())
                .pic_type(PictureType::CoverFront)
                .mime_type(MimeType::Png)
                .build(),
        );
        tf.save_to_path(&path_a, WriteOptions::default()).unwrap();
    }

    // Sync Device A: adopts external tag edits + pushes only metadata deltas (zero Track upsert!).
    let sum_a2 = session_a.sync().await.unwrap();
    assert!(sum_a2.scan.adopted_tag_edits >= 9);
    assert!(sum_a2.pushed_mutations >= 11);

    // Sync Device B: pulls metadata deltas and atomically updates Blue.mp3 on disk via .lomus/tmp/.
    let sum_b2 = session_b.sync().await.unwrap();
    assert!(sum_b2.pulled_deltas >= 11);
    assert_eq!(sum_b2.pushed_mutations, 0);

    let b_after = inspect_audio_file(&path_b).unwrap();
    assert_eq!(b_after.stream_hash, initial_info.stream_hash);
    assert_eq!(b_after.tags.title.as_deref(), Some("Blue in Green"));
    assert_eq!(b_after.tags.artist.as_deref(), Some("Miles Davis"));
    assert_eq!(b_after.tags.album.as_deref(), Some("Kind of Blue"));
    assert_eq!(b_after.tags.album_artist.as_deref(), Some("Miles Davis"));
    assert_eq!(b_after.tags.track_number.as_deref(), Some("3"));
    assert_eq!(b_after.tags.disc_number.as_deref(), Some("1"));
    assert_eq!(b_after.tags.year.as_deref(), Some("1959"));
    assert_eq!(b_after.tags.genre.as_deref(), Some("Modal Jazz"));
    assert_eq!(b_after.tags.isrc.as_deref(), Some("USSM15900123"));

    // Rating, Notes, and Cover Art metadata synced in Catalog/SQLite; Date Added unchanged.
    let b_tags: HashMap<_, _> = session_b
        .store()
        .list_track_tags(track.track_id)
        .unwrap()
        .into_iter()
        .map(|t| (t.field_name, t.field_value))
        .collect();
    assert_eq!(b_tags.get("rating").and_then(|v| v.as_deref()), Some("5"));
    assert_eq!(
        b_tags.get("notes").and_then(|v| v.as_deref()),
        Some("Late night stereo rip")
    );
    assert_eq!(
        b_tags.get("cover_art_hash").and_then(|v| v.as_deref()),
        Some(art_hash.as_str())
    );
    assert_eq!(
        session_b.store().list_tracks().unwrap()[0].date_added,
        original_date_added
    );
    assert!(!session_b.store().list_cover_art_blobs().unwrap().is_empty());

    // Repeating sync on Device B skips the rewritten file without re-hashing or re-pushing.
    let sum_b3 = session_b.sync().await.unwrap();
    assert_eq!(sum_b3.scan.skipped_cached, 1);
    assert_eq!(sum_b3.scan.hashed_files, 0);
    assert_eq!(sum_b3.pushed_mutations, 0);
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn illegal_long_and_colliding_names_sanitize_and_disambiguate_across_409_conflicts(
    pool: PgPool,
) {
    let base_url = spawn_test_server(pool, "secret").await;
    let tmp = TempDir::new().unwrap();
    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    fs::create_dir_all(&lib_a).unwrap();
    fs::create_dir_all(&lib_b).unwrap();

    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let creds: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::new());

    let (session_a, _) = SyncSession::init(
        store_a,
        Arc::clone(&creds),
        InitOptions {
            server_url: &base_url,
            name: "linux-pc",
            platform: "linux",
            bootstrap_secret: "secret",
            library_root: &lib_a,
        },
    )
    .await
    .unwrap();
    let (session_b, _) = SyncSession::init(
        store_b,
        Arc::clone(&creds),
        InitOptions {
            server_url: &base_url,
            name: "windows-laptop",
            platform: "windows",
            bootstrap_secret: "secret",
            library_root: &lib_b,
        },
    )
    .await
    .unwrap();

    // 1. Device A scans illegal/reserved/long names: renamed locally on disk and synced cleanly.
    let bad_playlist = lib_a.join("CON");
    fs::create_dir_all(&bad_playlist).unwrap();
    let long_illegal_file = format!("AUX: {}?.mp3", "x".repeat(190));
    fs::copy(
        fixture_path("sample.mp3"),
        bad_playlist.join(&long_illegal_file),
    )
    .unwrap();

    let sum_a = session_a.sync().await.unwrap();
    assert_eq!(sum_a.scan.sanitized_renames, 2);
    assert!(lib_a.join("_CON").exists());
    assert!(!lib_a.join("CON").exists());

    let tracks_a = session_a.store().list_tracks().unwrap();
    assert_eq!(tracks_a.len(), 1);
    assert!(tracks_a[0].canonical_filename.len() <= 180);
    assert!(tracks_a[0].canonical_filename.ends_with(".mp3"));
    assert!(!tracks_a[0].canonical_filename.contains(':'));
    assert!(!tracks_a[0].canonical_filename.contains('?'));

    // 2. Concurrent case-collision & 409 recovery:
    // Device A creates "Favorites/Horizon.wav".
    fs::create_dir_all(lib_a.join("Favorites")).unwrap();
    fs::copy(
        fixture_path("sample.wav"),
        lib_a.join("Favorites").join("Horizon.wav"),
    )
    .unwrap();

    // Device B scans offline "favorites/horizon.wav" (a distinct WAV recording)
    // BEFORE Device A pushes, so Device B's outbox holds "favorites" and "horizon.wav" when A pushes!
    fs::create_dir_all(lib_b.join("favorites")).unwrap();
    let mut wav_b_bytes = fs::read(fixture_path("sample.wav")).unwrap();
    let last_idx = wav_b_bytes.len() - 1;
    wav_b_bytes[last_idx] ^= 0x01;
    fs::write(lib_b.join("favorites").join("horizon.wav"), wav_b_bytes).unwrap();
    session_b.scan_library().unwrap();

    // Now Device A syncs first, claiming "Favorites" and "Horizon.wav" on the server.
    session_a.sync().await.unwrap();

    // Device B syncs: even though its outbox already held "favorites" & "horizon.wav",
    // collision handling disambiguates them to "favorites (2)" & "horizon (2).wav" (or triggers 409 recovery)
    // and renames B's disk entries cleanly.
    let sum_b = session_b.sync().await.unwrap();
    assert!(
        sum_b.warnings.iter().any(|w| w.contains("Disambiguated")),
        "expected collision notice in warnings: {:?}",
        sum_b.warnings
    );
    assert!(lib_b.join("favorites (2)").join("horizon (2).wav").exists());
    assert!(!lib_b.join("favorites").exists());

    let b_playlists: HashSet<_> = session_b
        .store()
        .list_playlists()
        .unwrap()
        .into_iter()
        .map(|p| p.name)
        .collect();
    assert!(b_playlists.contains("Favorites"));
    assert!(b_playlists.contains("favorites (2)"));
}

#[sqlx::test(migrations = "../../migrations/postgres")]
async fn sharing_violation_retries_defers_to_pending_fs_ops_and_drains_next_sync(pool: PgPool) {
    let base_url = spawn_test_server(pool, "secret").await;
    let tmp = TempDir::new().unwrap();
    let lib_a = tmp.path().join("lib_a");
    let lib_b = tmp.path().join("lib_b");
    fs::create_dir_all(lib_a.join("Mix")).unwrap();
    fs::create_dir_all(lib_b.join("Mix")).unwrap();

    let store_a = LocalStore::open(tmp.path().join("a.db")).unwrap();
    let store_b = LocalStore::open(tmp.path().join("b.db")).unwrap();
    let creds: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::new());
    let locked_flag = Arc::new(AtomicBool::new(false));
    let attempts = Arc::new(AtomicUsize::new(0));
    let sim_fs: Arc<dyn FsOps> = Arc::new(SimulatedLockFsOps {
        locked_substr: "locked_track.mp3".to_string(),
        locked: Arc::clone(&locked_flag),
        attempts: Arc::clone(&attempts),
        fast_delays: true,
    });

    let (session_a, _) = SyncSession::init(
        store_a,
        Arc::clone(&creds),
        InitOptions {
            server_url: &base_url,
            name: "linux-pc",
            platform: "linux",
            bootstrap_secret: "secret",
            library_root: &lib_a,
        },
    )
    .await
    .unwrap();
    let (session_b, _) = SyncSession::init_with(
        store_b,
        Arc::clone(&creds),
        InitOptions {
            server_url: &base_url,
            name: "windows-laptop",
            platform: "windows",
            bootstrap_secret: "secret",
            library_root: &lib_b,
        },
        SessionAdapters {
            fs_ops: sim_fs,
            ..SessionAdapters::default()
        },
    )
    .await
    .unwrap();

    fs::copy(
        fixture_path("sample.mp3"),
        lib_a.join("Mix").join("locked_track.mp3"),
    )
    .unwrap();
    fs::copy(
        fixture_path("sample.ogg"),
        lib_a.join("Mix").join("unlocked_track.ogg"),
    )
    .unwrap();
    fs::copy(
        fixture_path("sample.mp3"),
        lib_b.join("Mix").join("locked_track.mp3"),
    )
    .unwrap();
    fs::copy(
        fixture_path("sample.ogg"),
        lib_b.join("Mix").join("unlocked_track.ogg"),
    )
    .unwrap();

    session_a.sync().await.unwrap();
    session_b.sync().await.unwrap();

    // Device A edits tags on both Tracks (including consecutive offline edits on the same field) and pushes.
    let tracks_a = session_a.store().list_tracks().unwrap();
    let locked_track = tracks_a
        .iter()
        .find(|t| t.canonical_filename == "locked_track.mp3")
        .unwrap();
    let unlocked_track = tracks_a
        .iter()
        .find(|t| t.canonical_filename == "unlocked_track.ogg")
        .unwrap();

    session_a
        .update_track_tags(
            locked_track.track_id,
            &[("title", Some("Draft Title")), ("genre", Some("Synth"))],
            None,
        )
        .unwrap();
    session_a
        .update_track_tags(
            locked_track.track_id,
            &[("title", Some("Unlocked Later"))],
            None,
        )
        .unwrap();
    session_a
        .update_track_tags(
            unlocked_track.track_id,
            &[("title", Some("Synced Immediately"))],
            None,
        )
        .unwrap();
    session_a.sync().await.unwrap();

    // Device B syncs while Audacious holds an active file lock on `locked_track.mp3`.
    attempts.store(0, Ordering::SeqCst);
    locked_flag.store(true, Ordering::SeqCst);

    let sum_deferred = session_b.sync().await.unwrap();
    // 1 initial attempt + 3 retries = 4 attempts before deferring.
    assert_eq!(attempts.load(Ordering::SeqCst), 4);
    assert_eq!(sum_deferred.deferred_fs_ops, 1);
    assert!(!sum_deferred.warnings.is_empty());
    assert_eq!(session_b.store().list_pending_fs_ops().unwrap().len(), 1);

    // Unrelated `unlocked_track.ogg` succeeded in the same sync session.
    let unlocked_b = inspect_audio_file(&lib_b.join("Mix").join("unlocked_track.ogg")).unwrap();
    assert_eq!(unlocked_b.tags.title.as_deref(), Some("Synced Immediately"));
    // Locked file still retains old tags on disk.
    let locked_b_while_locked =
        inspect_audio_file(&lib_b.join("Mix").join("locked_track.mp3")).unwrap();
    assert_ne!(
        locked_b_while_locked.tags.title.as_deref(),
        Some("Unlocked Later")
    );

    // Release the player lock and run next sync: pending_fs_ops drains at the start of sync.
    locked_flag.store(false, Ordering::SeqCst);
    let sum_recovered = session_b.sync().await.unwrap();
    assert_eq!(sum_recovered.drained_fs_ops, 1);
    assert_eq!(sum_recovered.deferred_fs_ops, 0);
    assert!(session_b.store().list_pending_fs_ops().unwrap().is_empty());

    let locked_b_after = inspect_audio_file(&lib_b.join("Mix").join("locked_track.mp3")).unwrap();
    assert_eq!(locked_b_after.tags.title.as_deref(), Some("Unlocked Later"));
    assert_eq!(locked_b_after.tags.genre.as_deref(), Some("Synth"));
    assert_eq!(locked_b_after.stream_hash, locked_track.stream_hash);
}
