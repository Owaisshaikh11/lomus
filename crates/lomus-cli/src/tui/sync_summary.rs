use lomus_core::SyncSummary;

fn pluralize<'a>(count: usize, singular: &'a str, plural: &'a str) -> String {
    if count == 1 {
        format!("{count} {singular}")
    } else {
        format!("{count} {plural}")
    }
}

pub(crate) fn format_sync_summary_message(summary: &SyncSummary) -> String {
    let files = summary.transferred_blobs();
    let mut msg = if let Some(reconcile) = &summary.seed_reconcile {
        let mut s = format!(
            "Matched {} · {} moved to Trash",
            pluralize(reconcile.summary.matched_tracks, "track", "tracks"),
            reconcile.trashed_files,
        );
        if files > 0 {
            s.push_str(&format!(
                " · transferred {}",
                pluralize(files, "file", "files")
            ));
        }
        s
    } else {
        let mut parts: Vec<String> = Vec::new();
        if summary.tracks_synced > 0 {
            parts.push(pluralize(summary.tracks_synced, "track", "tracks"));
            if summary.playlists_synced > 0 {
                parts.push(pluralize(summary.playlists_synced, "playlist", "playlists"));
            }
            if summary.tag_edits_synced > 0 {
                parts.push(pluralize(summary.tag_edits_synced, "tag edit", "tag edits"));
            }
        } else {
            if summary.tag_edits_synced > 0 {
                parts.push(pluralize(summary.tag_edits_synced, "tag edit", "tag edits"));
            }
            if summary.playlists_synced > 0 {
                parts.push(format!(
                    "{} updated",
                    pluralize(summary.playlists_synced, "playlist", "playlists")
                ));
            }
        }
        if summary.memberships_synced > 0
            && summary.tracks_synced == 0
            && summary.playlists_synced == 0
        {
            parts.push(pluralize(
                summary.memberships_synced,
                "playlist change",
                "playlist changes",
            ));
        }
        if files > 0 {
            parts.push(format!("transferred {}", pluralize(files, "file", "files")));
        }
        if parts.is_empty() {
            if summary.pushed_mutations > 0 || summary.pulled_deltas > 0 {
                "Synced · library updated".to_string()
            } else {
                "Synced · up to date".to_string()
            }
        } else {
            format!("Synced · {}", parts.join(", "))
        }
    };
    append_sync_warnings(&mut msg, summary.deferred_fs_ops, &summary.warnings);
    msg
}

fn append_sync_warnings(out: &mut String, deferred_fs_ops: usize, warnings: &[String]) {
    if deferred_fs_ops > 0 {
        out.push_str(&format!(
            " · {} deferred",
            pluralize(deferred_fs_ops, "file move", "file moves")
        ));
    }
    for w in warnings {
        out.push_str(&format!(" · Warning: {w}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lomus_core::{SeedReconcileOutcome, SeedReconcileSummary};

    #[test]
    fn formats_track_and_playlist_sync_without_raw_mutation_counts() {
        let summary = SyncSummary {
            pushed_mutations: 240,
            pulled_deltas: 240,
            tracks_synced: 21,
            playlists_synced: 3,
            memberships_synced: 21,
            last_pulled_seq: 240,
            ..Default::default()
        };
        assert_eq!(
            format_sync_summary_message(&summary),
            "Synced · 21 tracks, 3 playlists"
        );
    }

    #[test]
    fn formats_metadata_only_sync_with_tags_and_playlist_update() {
        let summary = SyncSummary {
            pushed_mutations: 4,
            playlists_synced: 1,
            tag_edits_synced: 3,
            ..Default::default()
        };
        assert_eq!(
            format_sync_summary_message(&summary),
            "Synced · 3 tag edits, 1 playlist updated"
        );
    }

    #[test]
    fn formats_membership_only_sync() {
        let summary = SyncSummary {
            pushed_mutations: 1,
            memberships_synced: 1,
            ..Default::default()
        };
        assert_eq!(
            format_sync_summary_message(&summary),
            "Synced · 1 playlist change"
        );
    }

    #[test]
    fn formats_up_to_date_and_blob_transfers() {
        assert_eq!(
            format_sync_summary_message(&SyncSummary::default()),
            "Synced · up to date"
        );
        let with_files = SyncSummary {
            tracks_synced: 2,
            staged_blobs: 1,
            downloaded_tracks: 1,
            downloaded_cover_arts: 1,
            deferred_fs_ops: 2,
            ..Default::default()
        };
        assert_eq!(
            format_sync_summary_message(&with_files),
            "Synced · 2 tracks, transferred 3 files · 2 file moves deferred"
        );
    }

    #[test]
    fn formats_seed_reconcile_plain_language() {
        let summary = SyncSummary {
            seed_reconcile: Some(SeedReconcileOutcome {
                summary: SeedReconcileSummary {
                    matched_tracks: 5,
                    ..Default::default()
                },
                pulled_entries: 12,
                acked_blobs: 0,
                placed_memberships: 0,
                removed_memberships: 0,
                renamed_files: 0,
                retagged_files: 0,
                trashed_files: 1,
                deferred_fs_ops: 0,
                warnings: Vec::new(),
            }),
            downloaded_cover_arts: 1,
            ..Default::default()
        };
        assert_eq!(
            format_sync_summary_message(&summary),
            "Matched 5 tracks · 1 moved to Trash · transferred 1 file"
        );
    }
}
