use crate::domain::{
    DuplicateIgnore, LocalTrashEntry, Playlist, PlaylistMembership, SyncConflict, Track, TrackTag,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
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

/// Connected cluster of near-duplicate **Tracks** for multi-copy consolidation (ADR-0008).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateGroup {
    pub group_id: Uuid,
    pub tracks: Vec<DuplicateTrackSummary>,
    pub match_reasons: Vec<DuplicateMatchReason>,
    pub pairs: Vec<NearDuplicatePair>,
}

/// Severity tier for non-blocking missing-tag audits (ADR-0008).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissingTagTier {
    MissingCoreTags,
    IncompleteMetadata,
}

/// Audited tag field flagged by the tiered missing-tag audit (ADR-0008).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissingTagField {
    Title,
    Artist,
    Album,
    Genre,
    Year,
    CoverArt,
}

impl MissingTagField {
    /// Returns the canonical `track_tags.field_name` for this audited field.
    pub fn as_field_name(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Artist => "artist",
            Self::Album => "album",
            Self::Genre => "genre",
            Self::Year => "year",
            Self::CoverArt => "cover_art_hash",
        }
    }
}

/// Per-**Track** breakdown of missing core tags and incomplete metadata fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingTagTrackSummary {
    pub track_id: Uuid,
    pub canonical_filename: String,
    pub codec: String,
    pub tier: MissingTagTier,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub year: Option<String>,
    pub cover_art_hash: Option<String>,
    pub missing_core_fields: Vec<MissingTagField>,
    pub missing_metadata_fields: Vec<MissingTagField>,
    pub playlist_memberships: Vec<DuplicatePlaylistRef>,
}

/// Non-blocking tiered missing-tag audit results across active **Tracks**.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingTagAudit {
    pub missing_core_tags: Vec<MissingTagTrackSummary>,
    pub incomplete_metadata: Vec<MissingTagTrackSummary>,
}

/// Unified Library Hygiene query payload for CLI, TUI, and UniFFI consumers (ADR-0008).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HygieneSummary {
    pub unresolved_conflicts: Vec<SyncConflict>,
    pub duplicate_groups: Vec<DuplicateGroup>,
    pub missing_tags: MissingTagAudit,
    pub trash_entries: Vec<LocalTrashEntry>,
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
    genre: Option<String>,
    year: Option<String>,
    cover_art_hash: Option<String>,
}

fn build_tag_lookup(track_tags: &[TrackTag]) -> HashMap<Uuid, TrackTagFields> {
    let mut map: HashMap<Uuid, TrackTagFields> = HashMap::new();
    for tag in track_tags {
        let entry = map.entry(tag.track_id).or_default();
        match tag.field_name.as_str() {
            "title" => entry.title = tag.field_value.clone(),
            "artist" => entry.artist = tag.field_value.clone(),
            "album" => entry.album = tag.field_value.clone(),
            "genre" => entry.genre = tag.field_value.clone(),
            "year" => entry.year = tag.field_value.clone(),
            "cover_art_hash" => entry.cover_art_hash = tag.field_value.clone(),
            _ => {}
        }
    }
    map
}

fn non_blank_tag(raw: Option<&String>) -> Option<String> {
    raw.map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Classifies active **Tracks** into Missing Core Tags (`Title` or `Artist` blank) vs.
/// Incomplete Metadata (`Album`, `Genre`, `Year`, or `Cover Art` missing) without blocking sync.
pub fn audit_missing_tags_in_catalog(
    tracks: &[Track],
    track_tags: &[TrackTag],
    playlists: &[Playlist],
    memberships: &[PlaylistMembership],
) -> MissingTagAudit {
    let tag_lookup = build_tag_lookup(track_tags);
    let playlist_lookup = build_playlist_lookup(playlists, memberships);

    let mut audit = MissingTagAudit::default();

    for track in tracks.iter().filter(|t| t.deleted_at.is_none()) {
        let tags = tag_lookup.get(&track.track_id);
        let title = non_blank_tag(tags.and_then(|t| t.title.as_ref()));
        let artist = non_blank_tag(tags.and_then(|t| t.artist.as_ref()));
        let album = non_blank_tag(tags.and_then(|t| t.album.as_ref()));
        let genre = non_blank_tag(tags.and_then(|t| t.genre.as_ref()));
        let year = non_blank_tag(tags.and_then(|t| t.year.as_ref()));
        let cover_art_hash = non_blank_tag(tags.and_then(|t| t.cover_art_hash.as_ref()));

        let mut missing_core_fields = Vec::new();
        if title.is_none() {
            missing_core_fields.push(MissingTagField::Title);
        }
        if artist.is_none() {
            missing_core_fields.push(MissingTagField::Artist);
        }

        let mut missing_metadata_fields = Vec::new();
        if album.is_none() {
            missing_metadata_fields.push(MissingTagField::Album);
        }
        if genre.is_none() {
            missing_metadata_fields.push(MissingTagField::Genre);
        }
        if year.is_none() {
            missing_metadata_fields.push(MissingTagField::Year);
        }
        if cover_art_hash.is_none() {
            missing_metadata_fields.push(MissingTagField::CoverArt);
        }

        let tier = if !missing_core_fields.is_empty() {
            MissingTagTier::MissingCoreTags
        } else if !missing_metadata_fields.is_empty() {
            MissingTagTier::IncompleteMetadata
        } else {
            continue;
        };

        let summary = MissingTagTrackSummary {
            track_id: track.track_id,
            canonical_filename: track.canonical_filename.clone(),
            codec: track.codec.clone(),
            tier,
            title,
            artist,
            album,
            genre,
            year,
            cover_art_hash,
            missing_core_fields,
            missing_metadata_fields,
            playlist_memberships: playlist_lookup
                .get(&track.track_id)
                .cloned()
                .unwrap_or_default(),
        };

        match tier {
            MissingTagTier::MissingCoreTags => audit.missing_core_tags.push(summary),
            MissingTagTier::IncompleteMetadata => audit.incomplete_metadata.push(summary),
        }
    }

    let sort_key = |s: &MissingTagTrackSummary| (s.canonical_filename.to_lowercase(), s.track_id);
    audit.missing_core_tags.sort_by_key(sort_key);
    audit.incomplete_metadata.sort_by_key(sort_key);
    audit
}

/// Groups connected near-duplicate pairs into deterministic **DuplicateGroup** clusters.
pub fn group_near_duplicates(pairs: &[NearDuplicatePair]) -> Vec<DuplicateGroup> {
    if pairs.is_empty() {
        return Vec::new();
    }

    let mut adj: HashMap<Uuid, Vec<usize>> = HashMap::new();
    let mut summaries: HashMap<Uuid, DuplicateTrackSummary> = HashMap::new();
    for (idx, pair) in pairs.iter().enumerate() {
        adj.entry(pair.track_a.track_id).or_default().push(idx);
        adj.entry(pair.track_b.track_id).or_default().push(idx);
        summaries
            .entry(pair.track_a.track_id)
            .or_insert_with(|| pair.track_a.clone());
        summaries
            .entry(pair.track_b.track_id)
            .or_insert_with(|| pair.track_b.clone());
    }

    let mut visited_tracks: HashSet<Uuid> = HashSet::new();
    let mut track_ids: Vec<Uuid> = summaries.keys().copied().collect();
    track_ids.sort();

    let mut groups = Vec::new();
    for start_id in track_ids {
        if !visited_tracks.insert(start_id) {
            continue;
        }
        let mut queue = vec![start_id];
        let mut component_tracks: BTreeSet<Uuid> = BTreeSet::from([start_id]);
        let mut component_pair_indices: BTreeSet<usize> = BTreeSet::new();

        while let Some(curr) = queue.pop() {
            if let Some(edge_indices) = adj.get(&curr) {
                for &idx in edge_indices {
                    component_pair_indices.insert(idx);
                    let pair = &pairs[idx];
                    for next in [pair.track_a.track_id, pair.track_b.track_id] {
                        if visited_tracks.insert(next) {
                            component_tracks.insert(next);
                            queue.push(next);
                        }
                    }
                }
            }
        }

        let tracks: Vec<DuplicateTrackSummary> = component_tracks
            .iter()
            .map(|id| summaries[id].clone())
            .collect();
        let group_id = tracks[0].track_id;
        let mut group_pairs: Vec<NearDuplicatePair> = component_pair_indices
            .iter()
            .map(|&idx| pairs[idx].clone())
            .collect();
        group_pairs.sort_by_key(|p| (p.track_a.track_id, p.track_b.track_id));

        let mut reasons = Vec::new();
        for reason in [
            DuplicateMatchReason::NormalizedTitleArtist,
            DuplicateMatchReason::CanonicalFilenameStem,
        ] {
            if group_pairs.iter().any(|p| p.match_reason == reason) {
                reasons.push(reason);
            }
        }

        groups.push(DuplicateGroup {
            group_id,
            tracks,
            match_reasons: reasons,
            pairs: group_pairs,
        });
    }

    groups.sort_by_key(|g| g.group_id);
    groups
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
