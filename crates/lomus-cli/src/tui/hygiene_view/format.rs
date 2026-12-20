use crate::tui::state::{LibraryData, TrackEditField};
use crate::tui::sync_view::format_bytes_short;
use lomus_core::{
    ConflictKind, DuplicateGroup, DuplicateMatchReason, DuplicateTrackSummary, MissingTagField,
    MissingTagTrackSummary, SyncConflict,
};
use std::collections::BTreeSet;
use uuid::Uuid;

/// Computed summary displayed in the duplicate consolidation confirmation modal.
#[derive(Debug, Clone)]
pub(super) struct ConsolidationPreview {
    pub kept_track_id: Uuid,
    pub kept_filename: String,
    pub dropped_track_ids: Vec<Uuid>,
    pub dropped_filenames: Vec<String>,
    pub merged_playlist_count: usize,
    pub backfill_fields: Vec<String>,
}

/// Safe UTF-8 prefix slice for short UUID / hash display.
pub(super) fn safe_id_prefix(raw: &str, max_bytes: usize) -> &str {
    let mut end = raw.len().min(max_bytes);
    while end > 0 && !raw.is_char_boundary(end) {
        end -= 1;
    }
    &raw[..end]
}

/// Ordered flat list of missing-tag Tracks: `MissingCoreTags` above `IncompleteMetadata`.
pub(super) fn ordered_missing_tag_tracks(data: &LibraryData) -> Vec<&MissingTagTrackSummary> {
    let audit = &data.hygiene_summary.missing_tags;
    let mut out =
        Vec::with_capacity(audit.missing_core_tags.len() + audit.incomplete_metadata.len());
    out.extend(audit.missing_core_tags.iter());
    out.extend(audit.incomplete_metadata.iter());
    out
}

/// Maps a missing-tag audit item to the first grouped editor target in View `1`.
pub(super) fn first_missing_editor_target(
    item: &MissingTagTrackSummary,
) -> (Option<TrackEditField>, bool) {
    let first = item
        .missing_core_fields
        .first()
        .or_else(|| item.missing_metadata_fields.first());
    match first {
        Some(MissingTagField::Title) => (Some(TrackEditField::Title), false),
        Some(MissingTagField::Artist) => (Some(TrackEditField::Artist), false),
        Some(MissingTagField::Album) => (Some(TrackEditField::Album), false),
        Some(MissingTagField::Genre) => (Some(TrackEditField::Genre), false),
        Some(MissingTagField::Year) => (Some(TrackEditField::Year), false),
        Some(MissingTagField::CoverArt) => (None, true),
        None => (Some(TrackEditField::Title), false),
    }
}

pub(super) fn conflict_kind_badge(kind: ConflictKind) -> &'static str {
    match kind {
        ConflictKind::LwwCollision => "[Latest wins]",
        ConflictKind::InitialDivergence => "[Initial]",
        ConflictKind::Resurrection => "[Restored]",
    }
}

pub(super) fn conflict_subject(conflict: &SyncConflict, data: &LibraryData) -> String {
    if let Some(tid) = conflict.track_id
        && let Some(tr) = data.tracks.iter().find(|t| t.track.track_id == tid)
    {
        return tr.track.canonical_filename.clone();
    }
    if let Some(pid) = conflict.playlist_id
        && let Some(p) = data
            .snapshot
            .playlists
            .iter()
            .find(|p| p.playlist_id == pid)
    {
        return p.name.clone();
    }
    let id = conflict.entity_id.to_string();
    format!(
        "{} {}",
        conflict.entity_type.as_str(),
        safe_id_prefix(&id, 8)
    )
}

pub(super) fn format_origin_device(dev_id: Option<Uuid>, local_device_id: Option<Uuid>) -> String {
    match dev_id {
        Some(d) if Some(d) == local_device_id => {
            let s = d.to_string();
            format!("this Device ({})", safe_id_prefix(&s, 8))
        }
        Some(d) => {
            let s = d.to_string();
            format!("Device {}", safe_id_prefix(&s, 8))
        }
        None => "unknown Device".to_string(),
    }
}

pub(super) fn format_conflict_value(
    field_name: &str,
    value: Option<&str>,
    data: &LibraryData,
) -> String {
    let Some(raw) = value else {
        return "(empty)".to_string();
    };
    if raw.trim().is_empty() {
        return "(empty)".to_string();
    }
    if field_name == "cover_art_hash" {
        return format_cover_art_hash_spec(raw, data);
    }
    raw.to_string()
}

fn format_cover_art_hash_spec(hash: &str, data: &LibraryData) -> String {
    if let Some(art) = data.cover_art_by_hash.get(hash) {
        let size = format_bytes_short(art.byte_size);
        let mime = short_mime(&art.mime_type);
        match art.dimensions {
            Some((w, h)) => format!("[{w}×{h} · {mime} · {size}]"),
            None => format!("[{mime} · {size}]"),
        }
    } else {
        format!("[cover {}…]", safe_id_prefix(hash, 10))
    }
}

fn short_mime(mime: &str) -> String {
    let m = mime.trim().to_ascii_lowercase();
    match m.as_str() {
        "image/jpeg" | "image/jpg" => "JPEG".to_string(),
        "image/png" => "PNG".to_string(),
        "image/webp" => "WebP".to_string(),
        _ => m.strip_prefix("image/").unwrap_or(&m).to_ascii_uppercase(),
    }
}

pub(super) fn duplicate_reason_label(reason: DuplicateMatchReason) -> &'static str {
    match reason {
        DuplicateMatchReason::NormalizedTitleArtist => "(Title, Artist) ±3s",
        DuplicateMatchReason::CanonicalFilenameStem => "Filename stem",
    }
}

pub(super) fn missing_field_label(field: MissingTagField) -> &'static str {
    match field {
        MissingTagField::Title => "Title",
        MissingTagField::Artist => "Artist",
        MissingTagField::Album => "Album",
        MissingTagField::Genre => "Genre",
        MissingTagField::Year => "Year",
        MissingTagField::CoverArt => "Cover Art",
    }
}

pub(super) fn format_audio_spec(tr: &DuplicateTrackSummary) -> String {
    let sr = tr
        .sample_rate_hz
        .map(|hz| format!("{:.1} kHz", hz as f64 / 1000.0))
        .unwrap_or_else(|| "—".to_string());
    let br = tr
        .estimated_bitrate_kbps
        .map(|kbps| format!("{kbps} kbps"))
        .unwrap_or_else(|| "—".to_string());
    match tr.bit_depth {
        Some(bits) => format!("{sr}/{bits}-bit · {br}"),
        None => format!("{sr} · {br}"),
    }
}

/// Formats core (`Title`/`Artist`) completeness separately from extended `Album` metadata.
pub(super) fn format_tag_completeness(tr: &DuplicateTrackSummary) -> String {
    let is_set = |v: &Option<String>| v.as_deref().is_some_and(|s| !s.trim().is_empty());
    let core = u8::from(is_set(&tr.title)) + u8::from(is_set(&tr.artist));
    let album = if is_set(&tr.album) {
        "Album"
    } else {
        "no Album"
    };
    format!("{core}/2 core · {album}")
}

pub(super) fn select_ignore_pair(
    group: &DuplicateGroup,
    keep_cursor: usize,
) -> Option<(&DuplicateTrackSummary, &DuplicateTrackSummary)> {
    if group.tracks.len() < 2 {
        return None;
    }
    let idx_a = keep_cursor.min(group.tracks.len() - 1);
    let idx_b = if idx_a == 0 { 1 } else { 0 };
    Some((&group.tracks[idx_a], &group.tracks[idx_b]))
}

pub(super) fn build_consolidation_preview(
    group: &DuplicateGroup,
    keep_cursor: usize,
    data: &LibraryData,
) -> Option<ConsolidationPreview> {
    if group.tracks.len() < 2 {
        return None;
    }
    let idx = keep_cursor.min(group.tracks.len() - 1);
    let kept = &group.tracks[idx];
    let dropped: Vec<&DuplicateTrackSummary> = group
        .tracks
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != idx)
        .map(|(_, t)| t)
        .collect();

    let kept_playlists: BTreeSet<Uuid> = kept
        .playlist_memberships
        .iter()
        .map(|p| p.playlist_id)
        .collect();
    let mut all_playlists = kept_playlists.clone();
    for d in &dropped {
        for p in &d.playlist_memberships {
            all_playlists.insert(p.playlist_id);
        }
    }
    let merged_playlist_count = all_playlists.difference(&kept_playlists).count();

    let kept_row = data
        .tracks
        .iter()
        .find(|r| r.track.track_id == kept.track_id);
    let mut backfill_fields: Vec<String> = Vec::new();
    for field in [
        "title",
        "artist",
        "album",
        "genre",
        "year",
        "cover_art_hash",
    ] {
        let kept_blank = kept_row
            .and_then(|r| r.tag(field))
            .is_none_or(|v| v.trim().is_empty());
        if !kept_blank {
            continue;
        }
        let donor_has = dropped.iter().any(|d| {
            data.tracks
                .iter()
                .find(|r| r.track.track_id == d.track_id)
                .and_then(|r| r.tag(field))
                .is_some_and(|v| !v.trim().is_empty())
        });
        if donor_has {
            backfill_fields.push(if field == "cover_art_hash" {
                "Cover Art".to_string()
            } else {
                field.to_string()
            });
        }
    }

    Some(ConsolidationPreview {
        kept_track_id: kept.track_id,
        kept_filename: kept.canonical_filename.clone(),
        dropped_track_ids: dropped.iter().map(|d| d.track_id).collect(),
        dropped_filenames: dropped
            .iter()
            .map(|d| d.canonical_filename.clone())
            .collect(),
        merged_playlist_count,
        backfill_fields,
    })
}
