//! Offline **Catalog** SQLite mirror, delta/snapshot ingest preserving `sync_outbox`, and local file index.

mod outbox;
mod queries;
mod snapshot;

pub(crate) use outbox::{enqueue_outbox, extract_outbox_entity_sets, read_pending_outbox};
pub(crate) use queries::{
    get_playlist_tx, get_track_tx, list_tracks_conn, track_exists_tx, upsert_local_cover_art,
    upsert_local_file_tx, upsert_local_track_tag,
};
