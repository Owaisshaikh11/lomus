use crate::domain::{DuplicateIgnore, Playlist, PlaylistMembership, Track, TrackTag};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

/// Maximum duration difference (milliseconds) for near-duplicate **Track** matching (ADR-0008).
pub const NEAR_DUPLICATE_DURATION_TOLERANCE_MS: i64 = 3_000;

/// Active **Playlist Membership** reference exposed on a near-duplicate candidate **Track**.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicatePlaylistRef {
    pub playlist_id: Uuid,
    pub playlist_name: String,
}

/// Side-by-side comparison metadata for a near-duplicate candidate **Track**.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateTrackSummary {
    pub track_id: Uuid,
    pub canonical_filename: String,
    pub codec: String,
    pub byte_size: i64,
    pub duration_ms: Option<i64>,
    pub estimated_bitrate_kbps: Option<u32>,
    pub sample_rate_hz: Option<i32>,
    pub channels: Option<i16>,
    pub bit_depth: Option<i16>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub playlist_count: usize,
    pub playlist_memberships: Vec<DuplicatePlaylistRef>,
}

/// Signal that surfaced a near-duplicate **Track** pair (ADR-0008).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DuplicateMatchReason {
    NormalizedTitleArtist,
    CanonicalFilenameStem,
}

/// Candidate near-duplicate pair ordered canonically with `track_a.track_id < track_b.track_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NearDuplicatePair {
    pub track_a: DuplicateTrackSummary,
    pub track_b: DuplicateTrackSummary,
    pub match_reason: DuplicateMatchReason,
}

struct PreparedTrack<'a> {
    track: &'a Track,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    norm_title: Option<String>,
    norm_artist: Option<String>,
    norm_stem: Option<String>,
}

impl<'a> PreparedTrack<'a> {
    fn has_complete_title_artist(&self) -> bool {
        self.norm_title.is_some() && self.norm_artist.is_some()
    }
}

/// Detects cross-format and same-format near-duplicate pairs from active **Catalog** entities,
/// excluding any pairs dismissed in `duplicate_ignores`.
pub fn detect_near_duplicates_in_catalog(
    tracks: &[Track],
    track_tags: &[TrackTag],
    playlists: &[Playlist],
    memberships: &[PlaylistMembership],
    ignores: &[DuplicateIgnore],
) -> Vec<NearDuplicatePair> {
    let active_tracks: Vec<&Track> = tracks.iter().filter(|t| t.deleted_at.is_none()).collect();
    if active_tracks.len() < 2 {
        return Vec::new();
    }

    let tag_lookup = build_tag_lookup(track_tags);
    let playlist_lookup = build_playlist_lookup(playlists, memberships);
    let ignored_pairs: HashSet<(Uuid, Uuid)> = ignores
        .iter()
        .filter_map(|ig| DuplicateIgnore::canonical_pair(ig.track_a_id, ig.track_b_id).ok())
        .collect();

    let prepared: Vec<PreparedTrack<'_>> = active_tracks
        .into_iter()
        .map(|track| prepare_track(track, tag_lookup.get(&track.track_id)))
        .collect();

    let mut title_artist_buckets: HashMap<(&str, &str), Vec<usize>> = HashMap::new();
    let mut stem_buckets: HashMap<&str, Vec<usize>> = HashMap::new();

    for (idx, item) in prepared.iter().enumerate() {
        if let (Some(title), Some(artist)) =
            (item.norm_title.as_deref(), item.norm_artist.as_deref())
        {
            title_artist_buckets
                .entry((title, artist))
                .or_default()
                .push(idx);
        }
        if let Some(stem) = item.norm_stem.as_deref() {
            stem_buckets.entry(stem).or_default().push(idx);
        }
    }

    let mut matched: HashMap<(Uuid, Uuid), DuplicateMatchReason> = HashMap::new();

    for indices in title_artist_buckets.values() {
        collect_bucket_matches(
            indices,
            &prepared,
            &ignored_pairs,
            DuplicateMatchReason::NormalizedTitleArtist,
            false,
            &mut matched,
        );
    }

    for indices in stem_buckets.values() {
        collect_bucket_matches(
            indices,
            &prepared,
            &ignored_pairs,
            DuplicateMatchReason::CanonicalFilenameStem,
            true,
            &mut matched,
        );
    }

    let summaries: HashMap<Uuid, DuplicateTrackSummary> = prepared
        .iter()
        .map(|p| {
            let refs = playlist_lookup
                .get(&p.track.track_id)
                .cloned()
                .unwrap_or_default();
            (p.track.track_id, build_summary(p, refs))
        })
        .collect();

    let mut pairs: Vec<NearDuplicatePair> = matched
        .into_iter()
        .map(|((low_id, high_id), reason)| NearDuplicatePair {
            track_a: summaries[&low_id].clone(),
            track_b: summaries[&high_id].clone(),
            match_reason: reason,
        })
        .collect();

    pairs.sort_by_key(|p| (p.track_a.track_id, p.track_b.track_id));
    pairs
}

fn collect_bucket_matches(
    indices: &[usize],
    prepared: &[PreparedTrack<'_>],
    ignored_pairs: &HashSet<(Uuid, Uuid)>,
    reason: DuplicateMatchReason,
    require_blank_tag_fallback: bool,
    out: &mut HashMap<(Uuid, Uuid), DuplicateMatchReason>,
) {
    if indices.len() < 2 {
        return;
    }
    for (pos, &i) in indices.iter().enumerate() {
        for &j in &indices[pos + 1..] {
            let a = &prepared[i];
            let b = &prepared[j];
            if require_blank_tag_fallback
                && a.has_complete_title_artist()
                && b.has_complete_title_artist()
            {
                continue;
            }
            if !within_duration_tolerance(a.track.duration_ms, b.track.duration_ms) {
                continue;
            }
            let Ok(key) = DuplicateIgnore::canonical_pair(a.track.track_id, b.track.track_id)
            else {
                continue;
            };
            if ignored_pairs.contains(&key) || out.contains_key(&key) {
                continue;
            }
            out.insert(key, reason);
        }
    }
}

fn prepare_track<'a>(track: &'a Track, tags: Option<&TrackTagFields>) -> PreparedTrack<'a> {
    let title = tags.and_then(|t| t.title.clone());
    let artist = tags.and_then(|t| t.artist.clone());
    let album = tags.and_then(|t| t.album.clone());
    let norm_title = title.as_deref().and_then(normalize_hygiene_text);
    let norm_artist = artist.as_deref().and_then(normalize_hygiene_text);
    let norm_stem = Path::new(&track.canonical_filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .and_then(normalize_hygiene_text);

    PreparedTrack {
        track,
        title,
        artist,
        album,
        norm_title,
        norm_artist,
        norm_stem,
    }
}

#[derive(Default)]
struct TrackTagFields {
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
}

fn build_tag_lookup(track_tags: &[TrackTag]) -> HashMap<Uuid, TrackTagFields> {
    let mut map: HashMap<Uuid, TrackTagFields> = HashMap::new();
    for tag in track_tags {
        let entry = map.entry(tag.track_id).or_default();
        match tag.field_name.as_str() {
            "title" => entry.title = tag.field_value.clone(),
            "artist" => entry.artist = tag.field_value.clone(),
            "album" => entry.album = tag.field_value.clone(),
            _ => {}
        }
    }
    map
}

fn build_playlist_lookup(
    playlists: &[Playlist],
    memberships: &[PlaylistMembership],
) -> HashMap<Uuid, Vec<DuplicatePlaylistRef>> {
    let active_playlists: HashMap<Uuid, &str> = playlists
        .iter()
        .filter(|p| p.deleted_at.is_none())
        .map(|p| (p.playlist_id, p.name.as_str()))
        .collect();

    let mut by_track: HashMap<Uuid, Vec<DuplicatePlaylistRef>> = HashMap::new();
    for m in memberships {
        if m.deleted_at.is_some() {
            continue;
        }
        let Some(&playlist_name) = active_playlists.get(&m.playlist_id) else {
            continue;
        };
        by_track
            .entry(m.track_id)
            .or_default()
            .push(DuplicatePlaylistRef {
                playlist_id: m.playlist_id,
                playlist_name: playlist_name.to_string(),
            });
    }

    for refs in by_track.values_mut() {
        refs.sort_by(|a, b| {
            a.playlist_name
                .cmp(&b.playlist_name)
                .then_with(|| a.playlist_id.cmp(&b.playlist_id))
        });
    }
    by_track
}

fn build_summary(
    prepared: &PreparedTrack<'_>,
    playlist_memberships: Vec<DuplicatePlaylistRef>,
) -> DuplicateTrackSummary {
    let track = prepared.track;
    DuplicateTrackSummary {
        track_id: track.track_id,
        canonical_filename: track.canonical_filename.clone(),
        codec: track.codec.clone(),
        byte_size: track.byte_size,
        duration_ms: track.duration_ms,
        estimated_bitrate_kbps: estimate_bitrate_kbps(track.byte_size, track.duration_ms),
        sample_rate_hz: track.sample_rate_hz,
        channels: track.channels,
        bit_depth: track.bit_depth,
        title: prepared.title.clone(),
        artist: prepared.artist.clone(),
        album: prepared.album.clone(),
        playlist_count: playlist_memberships.len(),
        playlist_memberships,
    }
}

fn normalize_hygiene_text(raw: &str) -> Option<String> {
    let nfc: String = raw.nfc().collect();
    let collapsed: String = nfc
        .split_whitespace()
        .map(|part| part.to_lowercase())
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.is_empty() {
        None
    } else {
        Some(collapsed)
    }
}

fn within_duration_tolerance(a: Option<i64>, b: Option<i64>) -> bool {
    match (a, b) {
        (Some(da), Some(db)) => (da - db).abs() <= NEAR_DUPLICATE_DURATION_TOLERANCE_MS,
        (None, None) => true,
        _ => false,
    }
}

fn estimate_bitrate_kbps(byte_size: i64, duration_ms: Option<i64>) -> Option<u32> {
    let dur = duration_ms?;
    if byte_size <= 0 || dur <= 0 {
        return None;
    }
    let kbps = (byte_size as i128 * 8) / (dur as i128);
    u32::try_from(kbps).ok()
}
