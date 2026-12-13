use lomus_core::{
    CoreError, CoverArtData, EmbeddedTags, inspect_audio_file, is_supported_audio_file,
    write_tags_to_temp_and_verify,
};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn minimal_png_bytes() -> Vec<u8> {
    // Minimal valid 1x1 PNG header + chunks for Cover Art tag testing.
    vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ]
}

fn make_zero_md5_flac(src: &Path, dst: &Path) {
    let mut bytes = fs::read(src).unwrap();
    // Bytes 26..42 in a standard fLaC + STREAMINFO header hold the 16-byte MD5.
    assert_eq!(&bytes[0..4], b"fLaC");
    for b in &mut bytes[26..42] {
        *b = 0;
    }
    fs::write(dst, bytes).unwrap();
}

#[test]
fn recognizes_supported_extensions_and_distinguishes_all_seven_codecs() {
    for ext in ["flac", "FLAC", "wav", "mp3", "opus", "aac", "m4a", "ogg"] {
        assert!(is_supported_audio_file(Path::new(&format!("track.{ext}"))));
    }
    assert!(!is_supported_audio_file(Path::new("cover.jpg")));

    let cases = [
        ("sample.flac", "flac"),
        ("sample.wav", "wav"),
        ("sample.mp3", "mp3"),
        ("sample.opus", "opus"),
        ("sample.aac", "aac"),
        ("sample_alac.m4a", "alac"),
        ("sample.ogg", "ogg"),
    ];

    let mut seen_identities = HashSet::new();
    for (file, expected_codec) in cases {
        let info = inspect_audio_file(&fixture(file)).unwrap();
        assert_eq!(info.codec, expected_codec, "unexpected codec for {file}");
        assert!(!info.stream_hash.is_empty());
        assert!(info.sample_rate_hz.is_some());
        assert!(info.channels.is_some());
        assert!(
            seen_identities.insert((info.codec.clone(), info.stream_hash.clone())),
            "duplicate identity for {file}"
        );
    }

    // M4A-wrapped AAC and ADTS-wrapped AAC from the same stream share the same container-stripped hash.
    let aac_adts = inspect_audio_file(&fixture("sample.aac")).unwrap();
    let aac_m4a = inspect_audio_file(&fixture("sample.m4a")).unwrap();
    assert_eq!(aac_m4a.codec, "aac");
    assert_eq!(aac_m4a.stream_hash, aac_adts.stream_hash);
}

#[test]
fn zero_md5_flac_falls_back_to_decoded_pcm_stream_hash() {
    let tmp = TempDir::new().unwrap();
    let zero_flac = tmp.path().join("zero_md5.flac");
    make_zero_md5_flac(&fixture("sample.flac"), &zero_flac);

    let nonzero_info = inspect_audio_file(&fixture("sample.flac")).unwrap();
    let zero_info = inspect_audio_file(&zero_flac).unwrap();

    assert_eq!(zero_info.codec, "flac");
    // Decoded PCM SHA-256 fallback is 64 hex chars (distinct from 32-char STREAMINFO MD5).
    assert_eq!(zero_info.stream_hash.len(), 64);
    assert_ne!(zero_info.stream_hash, nonzero_info.stream_hash);

    // Editing tags on the zero-MD5 FLAC keeps the exact same decoded PCM stream_hash.
    let art = minimal_png_bytes();
    let art_hash = hex::encode(Sha256::digest(&art));
    let tags = EmbeddedTags {
        title: Some("Zero MD5 PCM".to_string()),
        artist: Some("Lomus".to_string()),
        cover_art: Some(CoverArtData {
            art_hash,
            mime_type: "image/png".to_string(),
            bytes: art,
        }),
        ..Default::default()
    };

    let tmp_out = write_tags_to_temp_and_verify(
        tmp.path(),
        &zero_flac,
        "flac",
        &zero_info.stream_hash,
        &tags,
    )
    .unwrap();
    let after = inspect_audio_file(&tmp_out).unwrap();
    assert_eq!(after.stream_hash, zero_info.stream_hash);
    assert_eq!(after.tags.title.as_deref(), Some("Zero MD5 PCM"));
    assert_eq!(after.tags.artist.as_deref(), Some("Lomus"));
    assert!(after.tags.cover_art.is_some());
}

#[test]
fn container_stripped_hashing_and_temp_tag_writes_preserve_stream_hash_across_formats() {
    let tmp = TempDir::new().unwrap();
    let art = minimal_png_bytes();
    let art_hash = hex::encode(Sha256::digest(&art));

    let desired_tags = EmbeddedTags {
        title: Some("Horizon".to_string()),
        artist: Some("The Waves".to_string()),
        album: Some("Daylight".to_string()),
        album_artist: Some("The Waves".to_string()),
        track_number: Some("3".to_string()),
        disc_number: Some("1".to_string()),
        year: Some("2025".to_string()),
        genre: Some("Ambient".to_string()),
        isrc: Some("USRC17607839".to_string()),
        cover_art: Some(CoverArtData {
            art_hash: art_hash.clone(),
            mime_type: "image/png".to_string(),
            bytes: art,
        }),
    };

    for (name, expected_codec) in [
        ("sample.flac", "flac"),
        ("sample.wav", "wav"),
        ("sample.mp3", "mp3"),
        ("sample.opus", "opus"),
        ("sample.m4a", "aac"),
        ("sample.aac", "aac"),
        ("sample_alac.m4a", "alac"),
        ("sample.ogg", "ogg"),
    ] {
        let local_copy = tmp.path().join(name);
        fs::copy(fixture(name), &local_copy).unwrap();

        let before = inspect_audio_file(&local_copy).unwrap();
        assert_eq!(before.codec, expected_codec);

        let verified_tmp = write_tags_to_temp_and_verify(
            tmp.path(),
            &local_copy,
            &before.codec,
            &before.stream_hash,
            &desired_tags,
        )
        .unwrap();
        assert!(verified_tmp.starts_with(tmp.path().join(".lomus").join("tmp")));

        let after = inspect_audio_file(&verified_tmp).unwrap();
        assert_eq!(
            after.stream_hash, before.stream_hash,
            "stream_hash drifted after tag write for {name}"
        );
        assert_ne!(after.tags_digest, before.tags_digest);
        assert_eq!(after.tags.title.as_deref(), Some("Horizon"));
        assert_eq!(after.tags.artist.as_deref(), Some("The Waves"));
        assert_eq!(after.tags.album.as_deref(), Some("Daylight"));
        assert_eq!(after.tags.track_number.as_deref(), Some("3"));
        assert_eq!(after.tags.year.as_deref(), Some("2025"));
        assert_eq!(after.tags.genre.as_deref(), Some("Ambient"));
        assert_eq!(after.tags.album_artist.as_deref(), Some("The Waves"));
        assert_eq!(after.tags.disc_number.as_deref(), Some("1"));
        assert_eq!(after.tags.isrc.as_deref(), Some("USRC17607839"));
        assert_eq!(
            after.tags.cover_art.as_ref().map(|c| c.art_hash.as_str()),
            Some(art_hash.as_str())
        );
    }
}

#[test]
fn write_tags_rejects_stream_hash_mismatch_and_cleans_up_temp_file() {
    let tmp = TempDir::new().unwrap();
    let local_copy = tmp.path().join("sample.mp3");
    fs::copy(fixture("sample.mp3"), &local_copy).unwrap();

    let tags = EmbeddedTags {
        title: Some("Corrupted".to_string()),
        ..Default::default()
    };

    let err = write_tags_to_temp_and_verify(
        tmp.path(),
        &local_copy,
        "mp3",
        "0000000000000000000000000000000000000000000000000000000000000000",
        &tags,
    )
    .unwrap_err();

    assert!(matches!(err, CoreError::StreamHashMismatch { .. }));
    let tmp_dir = tmp.path().join(".lomus").join("tmp");
    let remaining: Vec<_> = fs::read_dir(&tmp_dir)
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert!(remaining.is_empty(), "temp file was not cleaned up");
}
