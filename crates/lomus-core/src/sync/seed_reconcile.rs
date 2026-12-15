use super::fs_align::{
    align_local_playlist_dir, align_local_track_filenames, materialize_track_tags_on_disk,
    move_or_defer_file_to_trash, remove_or_defer_local_file,
};
use super::progress::{SyncPhase, SyncReporter};
use super::pull::{confirm_snapshot_deltas, materialize_pulled_deltas};
use super::{SyncContext, SyncDiskContext, load_sync_remote};
use crate::audio::{
    EMBEDDED_TAG_FIELDS, EmbeddedTags, inspect_audio_file, is_supported_audio_file,
};
use crate::blob_transfer::place_existing_track_into_missing_playlists;
use crate::credentials::CredentialStore;
use crate::domain::{BlobDeliveryState, BlobKind, LocalFileRecord, Playlist, Track};
use crate::error::CoreError;
use crate::fs_ops::FsOps;
use crate::protocol::{BlobAckItem, BlobsAckRequest, CatalogSnapshotResponse};
use crate::remote::CatalogRemote;
use crate::store::LocalStore;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use uuid::Uuid;

/// Pre-mutation summary presented to the user before seed reconciliation modifies disk.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SeedReconcileSummary {
    pub catalog_seq: i64,
    pub matched_tracks: usize,
    pub delivered_acks: usize,
    pub membership_additions: usize,
    pub membership_removals: usize,
    pub filename_alignments: usize,
    pub tag_alignments: usize,
    pub tombstoned_files: usize,
    pub unknown_files: usize,
    pub tombstoned_paths: Vec<String>,
    pub unknown_paths: Vec<String>,
}

impl fmt::Display for SeedReconcileSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "Seed reconciliation summary (catalog_seq={}):",
            self.catalog_seq
        )?;
        writeln!(
            f,
            "  Matched Tracks (zero audio download, mark delivered): {}",
            self.matched_tracks
        )?;
        writeln!(
            f,
            "  Playlist Membership alignments: +{} additions, -{} removals",
            self.membership_additions, self.membership_removals
        )?;
        writeln!(
            f,
            "  Canonical Filename / Playlist alignments: {}",
            self.filename_alignments
        )?;
        writeln!(f, "  Embedded tag alignments: {}", self.tag_alignments)?;
        writeln!(
            f,
            "  Tombstoned files -> .lomus/trash/: {}",
            self.tombstoned_files
        )?;
        for path in &self.tombstoned_paths {
            writeln!(f, "    - {path}")?;
        }
        write!(
            f,
            "  Unknown local files (left untouched): {}",
            self.unknown_files
        )?;
        for path in &self.unknown_paths {
            write!(f, "\n    - {path}")?;
        }
        Ok(())
    }
}

/// Result returned after confirmed seed reconciliation finishes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SeedReconcileOutcome {
    pub summary: SeedReconcileSummary,
    pub pulled_entries: usize,
    pub acked_blobs: usize,
    pub placed_memberships: usize,
    pub removed_memberships: usize,
    pub renamed_files: usize,
    pub retagged_files: usize,
    pub trashed_files: usize,
    pub deferred_fs_ops: usize,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
struct WalkedAudioPath {
    playlist_name: Option<String>,
    relative_path: String,
    filename: String,
    abs_path: PathBuf,
}

#[derive(Debug, Clone)]
struct LocalAudioEntry {
    relative_path: String,
    playlist_name: Option<String>,
    filename: String,
    abs_path: PathBuf,
    file_size: i64,
    mtime_ns: i64,
    codec: String,
    stream_hash: String,
    tags: EmbeddedTags,
    tags_digest: String,
}

#[derive(Debug, Clone)]
struct MatchedTrackPlan {
    track: Track,
    target_playlists: Vec<Playlist>,
    local_entries: Vec<LocalAudioEntry>,
}

#[derive(Debug, Clone)]
struct TombstonedEntryPlan {
    track: Track,
    entry: LocalAudioEntry,
}

/// Non-mutating seed reconciliation plan built from `GET /catalog/snapshot` and `<Library Root>`.
#[derive(Debug, Clone)]
pub struct SeedReconcilePlan {
    pub summary: SeedReconcileSummary,
    snapshot: CatalogSnapshotResponse,
    matched: Vec<MatchedTrackPlan>,
    tombstoned: Vec<TombstonedEntryPlan>,
}

/// Checks whether `<Library Root>` contains any supported audio files outside hidden `.*` directories.
pub(super) fn library_has_audio_files(library_root: &Path) -> Result<bool, CoreError> {
    Ok(!collect_library_audio_paths(library_root, true)?.is_empty())
}

/// Pulls `GET /catalog/snapshot`, audio-stream hashes `<Library Root>`, and builds a pre-mutation
/// confirmation plan without modifying disk or advancing `last_pulled_seq`.
pub async fn plan_seed_reconciliation(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
) -> Result<SeedReconcilePlan, CoreError> {
    let loaded = load_sync_remote(store, credentials)?;
    plan_seed_reconciliation_with(&loaded.library_root, &loaded.remote).await
}

pub(super) async fn plan_seed_reconciliation_with(
    library_root: &Path,
    remote: &dyn CatalogRemote,
) -> Result<SeedReconcilePlan, CoreError> {
    plan_seed_reconciliation_with_progress(library_root, remote, &SyncReporter::default()).await
}

pub(super) async fn plan_seed_reconciliation_with_progress(
    library_root: &Path,
    remote: &dyn CatalogRemote,
    reporter: &SyncReporter,
) -> Result<SeedReconcilePlan, CoreError> {
    reporter.check_cancelled()?;
    reporter.phase_start(
        SyncPhase::PlanningSeed,
        None,
        None,
        Some("Fetching Catalog snapshot…".to_string()),
    );
    let snapshot = remote.fetch_catalog_snapshot().await?;
    reporter.check_cancelled()?;
    let root = library_root.to_path_buf();
    let rep = reporter.clone();
    tokio::task::spawn_blocking(move || {
        build_plan_from_snapshot_with_progress(&root, snapshot, Some(&rep))
    })
    .await
    .map_err(|e| CoreError::Io(std::io::Error::other(e.to_string())))?
}

pub(super) fn build_plan_from_snapshot(
    library_root: &Path,
    snapshot: CatalogSnapshotResponse,
) -> Result<SeedReconcilePlan, CoreError> {
    build_plan_from_snapshot_with_progress(library_root, snapshot, None)
}

pub(super) fn build_plan_from_snapshot_with_progress(
    library_root: &Path,
    snapshot: CatalogSnapshotResponse,
    reporter: Option<&SyncReporter>,
) -> Result<SeedReconcilePlan, CoreError> {
    let local_entries = inspect_library_audio_entries_with_progress(library_root, reporter)?;

    let live_tracks_by_key: HashMap<(String, String), &Track> = snapshot
        .tracks
        .iter()
        .filter(|t| t.deleted_at.is_none())
        .map(|t| ((t.codec.clone(), t.stream_hash.clone()), t))
        .collect();
    let tombstoned_by_key: HashMap<(String, String), &Track> = snapshot
        .tombstoned_tracks
        .iter()
        .map(|t| ((t.codec.clone(), t.stream_hash.clone()), t))
        .collect();

    let live_playlists: HashMap<Uuid, &Playlist> = snapshot
        .playlists
        .iter()
        .filter(|p| p.deleted_at.is_none())
        .map(|p| (p.playlist_id, p))
        .collect();

    let mut target_playlists_by_track: HashMap<Uuid, Vec<Playlist>> = HashMap::new();
    for m in &snapshot.playlist_memberships {
        if m.deleted_at.is_none()
            && let Some(playlist) = live_playlists.get(&m.playlist_id)
        {
            target_playlists_by_track
                .entry(m.track_id)
                .or_default()
                .push((*playlist).clone());
        }
    }
    for list in target_playlists_by_track.values_mut() {
        list.sort_by(|a, b| a.name.cmp(&b.name));
        list.dedup_by_key(|p| p.playlist_id);
    }

    let mut catalog_tags_by_track: HashMap<Uuid, BTreeMap<String, Option<String>>> = HashMap::new();
    for tag in &snapshot.track_tags {
        if EMBEDDED_TAG_FIELDS.contains(&tag.field_name.as_str()) {
            catalog_tags_by_track
                .entry(tag.track_id)
                .or_default()
                .insert(tag.field_name.clone(), tag.field_value.clone());
        }
    }

    let mut matched_by_id: BTreeMap<Uuid, MatchedTrackPlan> = BTreeMap::new();
    let mut tombstoned = Vec::new();
    let mut unknown_paths = Vec::new();

    for entry in local_entries {
        let key = (entry.codec.clone(), entry.stream_hash.clone());
        if let Some(track) = live_tracks_by_key.get(&key) {
            let plan = matched_by_id
                .entry(track.track_id)
                .or_insert_with(|| MatchedTrackPlan {
                    track: (*track).clone(),
                    target_playlists: target_playlists_by_track
                        .get(&track.track_id)
                        .cloned()
                        .unwrap_or_default(),
                    local_entries: Vec::new(),
                });
            plan.local_entries.push(entry);
        } else if let Some(tomb) = tombstoned_by_key.get(&key) {
            tombstoned.push(TombstonedEntryPlan {
                track: (*tomb).clone(),
                entry,
            });
        } else {
            unknown_paths.push(entry.relative_path);
        }
    }

    let mut summary = SeedReconcileSummary {
        catalog_seq: snapshot.current_seq,
        matched_tracks: matched_by_id.len(),
        delivered_acks: matched_by_id.len(),
        tombstoned_files: tombstoned.len(),
        unknown_files: unknown_paths.len(),
        tombstoned_paths: tombstoned
            .iter()
            .map(|t| t.entry.relative_path.clone())
            .collect(),
        unknown_paths,
        ..SeedReconcileSummary::default()
    };

    for plan in matched_by_id.values() {
        let target_ci: HashSet<String> = plan
            .target_playlists
            .iter()
            .map(|p| p.name.to_lowercase())
            .collect();
        let mut present_ci: HashSet<String> = HashSet::new();
        let cat_tags = catalog_tags_by_track.get(&plan.track.track_id);

        let mut any_needs_tag_align = false;
        let mut any_needs_filename_align = false;

        for entry in &plan.local_entries {
            let in_target = entry
                .playlist_name
                .as_ref()
                .is_some_and(|pn| target_ci.contains(&pn.to_lowercase()));
            if in_target {
                if let Some(pn) = &entry.playlist_name {
                    present_ci.insert(pn.to_lowercase());
                    let exact_dir = plan
                        .target_playlists
                        .iter()
                        .find(|p| p.name.eq_ignore_ascii_case(pn))
                        .is_some_and(|p| p.name == *pn);
                    if !exact_dir || entry.filename != plan.track.canonical_filename {
                        summary.filename_alignments += 1;
                    }
                }
            } else {
                summary.membership_removals += 1;
                if entry.filename != plan.track.canonical_filename {
                    any_needs_filename_align = true;
                }
            }

            if tags_differ_from_catalog(&entry.tags, cat_tags) {
                any_needs_tag_align = true;
            }
        }

        let missing_targets = target_ci.difference(&present_ci).count();
        summary.membership_additions += missing_targets;
        if present_ci.is_empty() && missing_targets > 0 && any_needs_filename_align {
            summary.filename_alignments += 1;
        }
        if any_needs_tag_align {
            summary.tag_alignments += 1;
        }
    }

    Ok(SeedReconcilePlan {
        summary,
        snapshot,
        matched: matched_by_id.into_values().collect(),
        tombstoned,
    })
}

/// Runs [`plan_seed_reconciliation`], asks `confirm(&plan.summary)` before mutating disk,
/// and applies the plan only if confirmed (returning [`CoreError::ReconcileAborted`] if declined).
pub async fn reconcile_seed_library<F>(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    fs_ops: &dyn FsOps,
    confirm: F,
) -> Result<SeedReconcileOutcome, CoreError>
where
    F: FnOnce(&SeedReconcileSummary) -> bool,
{
    let loaded = load_sync_remote(store, credentials)?;
    let ctx = SyncContext::from_loaded(store, credentials, &loaded, fs_ops);
    reconcile_seed_library_with(&ctx, confirm).await
}

pub(super) async fn reconcile_seed_library_with<F>(
    ctx: &SyncContext<'_>,
    confirm: F,
) -> Result<SeedReconcileOutcome, CoreError>
where
    F: FnOnce(&SeedReconcileSummary) -> bool,
{
    let plan = plan_seed_reconciliation_with(ctx.library_root, ctx.remote).await?;
    if !confirm(&plan.summary) {
        return Err(CoreError::ReconcileAborted);
    }
    apply_seed_reconciliation_with_remote(ctx.store, ctx.library_root, ctx.fs_ops, ctx.remote, plan)
        .await
}

/// Applies a confirmed [`SeedReconcilePlan`] to disk, SQLite, and server `blob_deliveries`.
pub async fn apply_seed_reconciliation(
    store: &LocalStore,
    credentials: &dyn CredentialStore,
    fs_ops: &dyn FsOps,
    plan: SeedReconcilePlan,
) -> Result<SeedReconcileOutcome, CoreError> {
    let loaded = load_sync_remote(store, credentials)?;
    apply_seed_reconciliation_with_remote(store, &loaded.library_root, fs_ops, &loaded.remote, plan)
        .await
}

pub(super) async fn apply_seed_reconciliation_with_remote(
    store: &LocalStore,
    library_root: &Path,
    fs_ops: &dyn FsOps,
    remote: &dyn CatalogRemote,
    plan: SeedReconcilePlan,
) -> Result<SeedReconcileOutcome, CoreError> {
    apply_seed_reconciliation_with_progress(
        store,
        library_root,
        fs_ops,
        remote,
        plan,
        &SyncReporter::default(),
    )
    .await
}

pub(super) async fn apply_seed_reconciliation_with_progress(
    store: &LocalStore,
    library_root: &Path,
    fs_ops: &dyn FsOps,
    remote: &dyn CatalogRemote,
    mut plan: SeedReconcilePlan,
    reporter: &SyncReporter,
) -> Result<SeedReconcileOutcome, CoreError> {
    reporter.check_cancelled()?;
    let total_items = plan.tombstoned.len() + plan.matched.len();
    reporter.phase_start(
        SyncPhase::ApplyingSeed,
        Some(total_items),
        None,
        Some("Applying Catalog snapshot…".to_string()),
    );
    let mut ctx = SyncDiskContext {
        store,
        library_root,
        fs_ops,
        deferred_count: 0,
        warnings: Vec::new(),
    };

    // 1. Apply snapshot to SQLite and confirm cursor with server (rebuilding plan if pruned mid-flight).
    let snapshot_deltas = store.apply_snapshot_and_advance_seq(&plan.snapshot)?;
    let (pulled_entries, post_deltas) =
        match confirm_snapshot_deltas(store, remote, plan.snapshot.current_seq).await? {
            Some(deltas) => (snapshot_deltas.len() + deltas.len(), deltas),
            None => {
                let fresh = remote.fetch_catalog_snapshot().await?;
                let fresh_deltas = store.apply_snapshot_and_advance_seq(&fresh)?;
                let extra = confirm_snapshot_deltas(store, remote, fresh.current_seq)
                    .await?
                    .unwrap_or_default();
                plan = tokio::task::spawn_blocking({
                    let lib_root = library_root.to_path_buf();
                    move || build_plan_from_snapshot(&lib_root, fresh)
                })
                .await
                .map_err(|e| CoreError::Io(std::io::Error::other(e.to_string())))??;
                (fresh_deltas.len() + extra.len(), extra)
            }
        };

    let total_items = plan.tombstoned.len() + plan.matched.len();
    let mut processed_items = 0usize;
    let mut outcome = SeedReconcileOutcome {
        summary: plan.summary.clone(),
        pulled_entries,
        ..SeedReconcileOutcome::default()
    };

    // 2. Move tombstoned local files to <Library Root>/.lomus/trash/ without resurrecting Tombstones.
    let mut touched_dirs: BTreeSet<PathBuf> = BTreeSet::new();
    for tomb in &plan.tombstoned {
        reporter.check_cancelled()?;
        reporter.phase_progress(
            SyncPhase::ApplyingSeed,
            processed_items,
            Some(total_items),
            0,
            None,
            Some(tomb.entry.relative_path.clone()),
        );
        processed_items += 1;
        let abs_path = library_root.join(&tomb.entry.relative_path);
        if !abs_path.exists() {
            continue;
        }
        record_touched_parent(library_root, &abs_path, &mut touched_dirs);

        if store
            .get_local_trash_for_track(tomb.track.track_id)?
            .is_none()
        {
            if move_or_defer_file_to_trash(
                &mut ctx,
                &tomb.track,
                &tomb.entry.relative_path,
                &tomb.entry.filename,
                tomb.entry.file_size,
            )? {
                outcome.trashed_files += 1;
            }
        } else {
            remove_or_defer_local_file(&mut ctx, &tomb.entry.relative_path)?;
        }
    }

    // 3. Align matched live Tracks to Catalog Playlists, Canonical Filenames, and embedded tags.
    let mut acks: Vec<BlobAckItem> = Vec::with_capacity(plan.matched.len());
    let mut aligned_playlists: HashSet<Uuid> = HashSet::new();

    for matched in &plan.matched {
        reporter.check_cancelled()?;
        let track = &matched.track;
        reporter.phase_progress(
            SyncPhase::ApplyingSeed,
            processed_items,
            Some(total_items),
            0,
            None,
            Some(track.canonical_filename.clone()),
        );
        processed_items += 1;
        acks.push(BlobAckItem {
            blob_kind: BlobKind::Track,
            blob_id: track.track_id.to_string(),
            state: BlobDeliveryState::Delivered,
        });

        cache_matching_cover_art_if_present(
            store,
            library_root,
            track.track_id,
            &matched.local_entries,
        )?;

        let target_by_ci: HashMap<String, &Playlist> = matched
            .target_playlists
            .iter()
            .map(|p| (p.name.to_lowercase(), p))
            .collect();
        let target_names: Vec<String> = matched
            .target_playlists
            .iter()
            .map(|p| p.name.clone())
            .collect();

        // Register any existing Playlist Membership file in a target Playlist first, then align directory/filename.
        let mut source_path: Option<PathBuf> = None;
        let mut to_remove_rel: Vec<String> = Vec::new();

        for entry in &matched.local_entries {
            if !entry.abs_path.exists() {
                continue;
            }
            if source_path.is_none() {
                source_path = Some(entry.abs_path.clone());
            }

            if let Some(pn) = &entry.playlist_name
                && let Some(target_pl) = target_by_ci.get(&pn.to_lowercase())
            {
                store.record_local_file_entry(&LocalFileRecord {
                    relative_path: entry.relative_path.clone(),
                    playlist_name: pn.clone(),
                    filename: entry.filename.clone(),
                    file_size: entry.file_size,
                    mtime_ns: entry.mtime_ns,
                    codec: track.codec.clone(),
                    stream_hash: track.stream_hash.clone(),
                    track_id: Some(track.track_id),
                    last_tags_digest: entry.tags_digest.clone(),
                    last_seen_scan_id: 0,
                })?;

                if pn != &target_pl.name && aligned_playlists.insert(target_pl.playlist_id) {
                    align_local_playlist_dir(&mut ctx, target_pl)?;
                }
                if entry.filename != track.canonical_filename || pn != &target_pl.name {
                    outcome.renamed_files += 1;
                }
            } else {
                to_remove_rel.push(entry.relative_path.clone());
                record_touched_parent(library_root, &entry.abs_path, &mut touched_dirs);
            }
        }

        align_local_track_filenames(&mut ctx, track.track_id)?;

        // Update source_path to an aligned target placement if one now exists.
        if let Some((resolved, _)) =
            store.resolve_local_track_path(library_root, &track.track_id.to_string())?
        {
            source_path = Some(resolved);
        }

        if let Some(src) = source_path.as_deref()
            && !target_names.is_empty()
        {
            let before_count = track_local_files(store, track)?.len();
            place_existing_track_into_missing_playlists(&mut ctx, track, src, &target_names)?;
            let after_count = track_local_files(store, track)?.len();
            outcome.placed_memberships += after_count.saturating_sub(before_count);
        }

        // Remove placements in non-Catalog Playlists / nested paths AFTER target placements exist.
        for rel in to_remove_rel {
            remove_or_defer_local_file(&mut ctx, &rel)?;
            outcome.removed_memberships += 1;
        }

        let before_digests: Vec<String> = track_local_files(store, track)?
            .into_iter()
            .map(|lf| lf.last_tags_digest)
            .collect();
        materialize_track_tags_on_disk(&mut ctx, track.track_id)?;
        let after_digests: Vec<String> = track_local_files(store, track)?
            .into_iter()
            .map(|lf| lf.last_tags_digest)
            .collect();
        if before_digests != after_digests {
            outcome.retagged_files += after_digests.len();
        }
    }

    // Apply any deltas that arrived concurrently while the snapshot was fetched.
    if !post_deltas.is_empty() {
        materialize_pulled_deltas(&mut ctx, &post_deltas)?;
    }

    // Clean up now-empty directories up toward <Library Root> (leaves dirs with unknown files intact).
    remove_empty_ancestor_dirs(library_root, &touched_dirs);

    // 4. Mark matched live Tracks as `delivered` in server `blob_deliveries`.
    if !acks.is_empty() {
        let resp = remote.ack_blobs(&BlobsAckRequest { acks }).await?;
        outcome.acked_blobs = resp.updated;
    }

    outcome.deferred_fs_ops = ctx.deferred_count;
    outcome.warnings = ctx.warnings;
    reporter.phase_done(
        SyncPhase::ApplyingSeed,
        processed_items,
        Some(total_items),
        0,
        None,
    );
    Ok(outcome)
}

fn track_local_files(store: &LocalStore, track: &Track) -> Result<Vec<LocalFileRecord>, CoreError> {
    Ok(store
        .list_local_files()?
        .into_iter()
        .filter(|lf| lf.codec == track.codec && lf.stream_hash == track.stream_hash)
        .collect())
}

fn record_touched_parent(
    library_root: &Path,
    file_path: &Path,
    touched_dirs: &mut BTreeSet<PathBuf>,
) {
    let mut cur = file_path.parent();
    while let Some(dir) = cur {
        if dir == library_root {
            break;
        }
        touched_dirs.insert(dir.to_path_buf());
        cur = dir.parent();
    }
}

fn remove_empty_ancestor_dirs(library_root: &Path, touched_dirs: &BTreeSet<PathBuf>) {
    let mut sorted: Vec<&PathBuf> = touched_dirs.iter().collect();
    sorted.sort_by_key(|a| std::cmp::Reverse(a.components().count()));
    for dir in sorted {
        if *dir != library_root && dir.exists() {
            let _ = fs::remove_dir(dir);
        }
    }
}

fn cache_matching_cover_art_if_present(
    store: &LocalStore,
    library_root: &Path,
    track_id: Uuid,
    entries: &[LocalAudioEntry],
) -> Result<(), CoreError> {
    let desired_hash = store
        .list_track_tags(track_id)?
        .into_iter()
        .find(|t| t.field_name == "cover_art_hash")
        .and_then(|t| t.field_value);
    let Some(expected_hash) = desired_hash else {
        return Ok(());
    };
    if store.load_cached_cover_art(&expected_hash)?.is_some() {
        return Ok(());
    }
    for entry in entries {
        if let Some(art) = &entry.tags.cover_art
            && art.art_hash == expected_hash
        {
            store.cache_cover_art(library_root, art)?;
            break;
        }
    }
    Ok(())
}

fn tags_differ_from_catalog(
    local: &EmbeddedTags,
    catalog: Option<&BTreeMap<String, Option<String>>>,
) -> bool {
    for (field, local_val) in local.to_field_pairs() {
        let cat_val = catalog
            .and_then(|m| m.get(field))
            .and_then(|v| v.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if local_val.as_deref() != cat_val {
            return true;
        }
    }
    false
}

fn collect_library_audio_paths(
    library_root: &Path,
    stop_after_one: bool,
) -> Result<Vec<WalkedAudioPath>, CoreError> {
    if !library_root.exists() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    walk_audio_paths_rec(library_root, library_root, 0, stop_after_one, &mut out)?;
    out.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    Ok(out)
}

fn walk_audio_paths_rec(
    root: &Path,
    dir: &Path,
    depth: usize,
    stop_after_one: bool,
    out: &mut Vec<WalkedAudioPath>,
) -> Result<(), CoreError> {
    for entry in fs::read_dir(dir)? {
        if stop_after_one && !out.is_empty() {
            return Ok(());
        }
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let ft = entry.file_type()?;
        let path = entry.path();
        if ft.is_dir() {
            walk_audio_paths_rec(root, &path, depth + 1, stop_after_one, out)?;
        } else if ft.is_file() && is_supported_audio_file(&path) {
            let rel = path
                .strip_prefix(root)
                .map_err(|err| CoreError::InvalidArgument(err.to_string()))?;
            let relative_path = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join("/");
            let playlist_name = if depth == 1 {
                dir.file_name().map(|s| s.to_string_lossy().to_string())
            } else {
                None
            };
            out.push(WalkedAudioPath {
                playlist_name,
                relative_path,
                filename: name,
                abs_path: path,
            });
        }
    }
    Ok(())
}

fn inspect_library_audio_entries_with_progress(
    library_root: &Path,
    reporter: Option<&SyncReporter>,
) -> Result<Vec<LocalAudioEntry>, CoreError> {
    if let Some(r) = reporter {
        r.check_cancelled()?;
    }
    let raw_paths = collect_library_audio_paths(library_root, false)?;
    let total = raw_paths.len();
    if let Some(r) = reporter {
        r.phase_progress(SyncPhase::PlanningSeed, 0, Some(total), 0, None, None);
    }
    let mut entries = Vec::with_capacity(total);
    for (idx, walked) in raw_paths.into_iter().enumerate() {
        if let Some(r) = reporter {
            r.check_cancelled()?;
            r.phase_progress(
                SyncPhase::PlanningSeed,
                idx,
                Some(total),
                0,
                None,
                Some(walked.relative_path.clone()),
            );
        }
        let meta = fs::metadata(&walked.abs_path)?;
        let file_size = meta.len() as i64;
        let mtime_ns = meta
            .modified()?
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as i64)
            .unwrap_or(0);
        let info = inspect_audio_file(&walked.abs_path)?;
        entries.push(LocalAudioEntry {
            relative_path: walked.relative_path,
            playlist_name: walked.playlist_name,
            filename: walked.filename,
            abs_path: walked.abs_path,
            file_size,
            mtime_ns,
            codec: info.codec,
            stream_hash: info.stream_hash,
            tags: info.tags,
            tags_digest: info.tags_digest,
        });
    }
    if let Some(r) = reporter {
        r.phase_done(SyncPhase::PlanningSeed, total, Some(total), 0, None);
    }
    Ok(entries)
}
