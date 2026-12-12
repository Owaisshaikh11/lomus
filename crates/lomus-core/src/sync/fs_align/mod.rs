//! Disk alignment and sharing-violation recovery for `<Library Root>/<Playlist>/<Track>`
//! and `<Library Root>/.lomus/trash/`.

mod pending_ops;
mod rename;
mod tags;
mod trash;

pub(super) use pending_ops::drain_pending_fs_ops;
pub(super) use rename::{align_local_playlist_dir, align_local_track_filenames};
pub(crate) use tags::materialize_track_tags_on_disk;
pub(super) use trash::{
    delete_membership_local_file, restore_track_from_trash_if_needed, trash_or_delete_track_files,
};
