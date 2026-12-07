use lomus_core::{
    MAX_CANONICAL_FILENAME_BYTES, MAX_PLAYLIST_NAME_BYTES, disambiguate_canonical_filename,
    disambiguate_playlist_name, sanitize_canonical_filename, sanitize_playlist_name,
};
use std::collections::HashSet;

#[test]
fn sanitize_normalizes_nfd_to_nfc_and_replaces_forbidden_chars() {
    // "e\u{0301}" (NFD) -> "\u{00e9}" (NFC), forbidden chars -> '_'
    let raw_playlist = "Cafe\u{0301} <2026>: \"Mix\" / \\ | ? *\x00\x1f";
    assert_eq!(
        sanitize_playlist_name(raw_playlist),
        "Caf\u{00e9} _2026__ _Mix_ _ _ _ _ ___"
    );

    let raw_file = "01 - A<b>c:d\"e/f\\g|h?i*j\x07.flac";
    assert_eq!(
        sanitize_canonical_filename(raw_file),
        "01 - A_b_c_d_e_f_g_h_i_j_.flac"
    );
}

#[test]
fn sanitize_strips_trailing_spaces_and_dots_with_underscore_fallback() {
    assert_eq!(sanitize_playlist_name("Chill   ...  "), "Chill");
    assert_eq!(sanitize_playlist_name("...   "), "_");
    assert_eq!(sanitize_playlist_name(""), "_");
    assert_eq!(sanitize_canonical_filename("track.flac   .."), "track.flac");
    assert_eq!(sanitize_canonical_filename("..."), "_");
}

#[test]
fn sanitize_prefixes_windows_reserved_device_names() {
    for name in [
        "CON", "con", "PRN", "aux", "NUL", "COM1", "com9", "LPT1", "lpt9",
    ] {
        assert_eq!(sanitize_playlist_name(name), format!("_{name}"));
        assert_eq!(
            sanitize_canonical_filename(&format!("{name}.flac")),
            format!("_{name}.flac")
        );
    }

    // COM0 / LPT0 / CONSOLE are not Windows reserved names.
    assert_eq!(sanitize_playlist_name("COM0"), "COM0");
    assert_eq!(sanitize_playlist_name("CONSOLE"), "CONSOLE");
    assert_eq!(sanitize_canonical_filename("LPT0.wav"), "LPT0.wav");
}

#[test]
fn sanitize_truncates_on_utf8_boundaries_and_restrips_trailing_spaces_and_dots() {
    // 25 four-byte emoji = 100 bytes; cap at 64B must keep 16 emoji (64B) without splitting codepoints.
    let emojis: String = "🎵".repeat(25);
    let playlist = sanitize_playlist_name(&emojis);
    assert_eq!(playlist.len(), 64);
    assert_eq!(playlist, "🎵".repeat(16));

    // Trailing spaces exposed by 64B truncation must be re-stripped.
    let spaced = format!("{}     tail", "a".repeat(60));
    let sanitized_spaced = sanitize_playlist_name(&spaced);
    assert!(sanitized_spaced.len() <= MAX_PLAYLIST_NAME_BYTES);
    assert_eq!(sanitized_spaced, "a".repeat(60));

    // Canonical Filename capped at 180B preserving extension and UTF-8 boundary.
    let long_file = format!("{}ééé.flac", "x".repeat(174));
    let sanitized_file = sanitize_canonical_filename(&long_file);
    assert!(sanitized_file.len() <= MAX_CANONICAL_FILENAME_BYTES);
    assert!(sanitized_file.ends_with(".flac"));
    // 174 + 5 (".flac") = 179 <= 180, so no partial 2-byte 'é' (would be 181 > 180).
    assert_eq!(sanitized_file, format!("{}.flac", "x".repeat(174)));
}

#[test]
fn disambiguate_appends_incrementing_suffix_case_insensitively_within_byte_caps() {
    let mut existing: HashSet<String> = ["favorites", "favorites (2)"]
        .into_iter()
        .map(str::to_string)
        .collect();

    let next_playlist =
        disambiguate_playlist_name("Favorites", |cand| existing.contains(&cand.to_lowercase()));
    assert_eq!(next_playlist, "Favorites (3)");
    existing.insert(next_playlist.to_lowercase());

    // Even a 64-byte playlist name stays <= 64 bytes after adding " (2)".
    let max_playlist = "p".repeat(64);
    let mut max_existing = HashSet::from([max_playlist.clone()]);
    let disambig_max_pl = disambiguate_playlist_name(&max_playlist, |cand| {
        max_existing.contains(&cand.to_lowercase())
    });
    assert!(disambig_max_pl.len() <= MAX_PLAYLIST_NAME_BYTES);
    assert!(disambig_max_pl.ends_with(" (2)"));
    max_existing.insert(disambig_max_pl.to_lowercase());

    // Track disambiguation inserts " (2)" before extension and stays <= 180 bytes.
    let existing_tracks =
        HashSet::from(["horizon.flac".to_string(), "horizon (2).flac".to_string()]);
    let disambig_track = disambiguate_canonical_filename("Horizon.flac", |cand| {
        existing_tracks.contains(&cand.to_lowercase())
    });
    assert_eq!(disambig_track, "Horizon (3).flac");

    let max_track = format!("{}.flac", "t".repeat(175));
    assert_eq!(max_track.len(), 180);
    let max_track_set = HashSet::from([max_track.clone()]);
    let disambig_max_track = disambiguate_canonical_filename(&max_track, |cand| {
        max_track_set.contains(&cand.to_lowercase())
    });
    assert!(disambig_max_track.len() <= MAX_CANONICAL_FILENAME_BYTES);
    assert!(disambig_max_track.ends_with(" (2).flac"));

    // Pathological oversized extension still respects the 180-byte cap when disambiguated.
    let huge_ext_track = format!("a.{}", "e".repeat(178));
    assert_eq!(huge_ext_track.len(), 180);
    let huge_ext_set = HashSet::from([huge_ext_track.clone()]);
    let disambig_huge_ext = disambiguate_canonical_filename(&huge_ext_track, |cand| {
        huge_ext_set.contains(&cand.to_lowercase())
    });
    assert!(disambig_huge_ext.len() <= MAX_CANONICAL_FILENAME_BYTES);
    assert!(disambig_huge_ext.ends_with(" (2)"));
}
