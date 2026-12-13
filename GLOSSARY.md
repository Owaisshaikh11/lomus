# Lomus

Personal offline music library management and lossless multi-device synchronization system across a Linux PC, Windows laptop, and Android phone.

## Language

**Device**:
One of the owner's personal hardware endpoints (Linux PC, Windows laptop, or Android phone) participating in Lomus synchronization.
_Avoid_: Client, peer, node

**Library Root**:
The top-level local directory on a **Device** that contains all synced **Playlist** folders.
_Avoid_: Music folder, vault, base directory

**Playlist**:
A flat, one-level filesystem directory directly inside a **Library Root** containing audio files for direct consumption by external local players.
_Avoid_: Album, `.m3u8`, smart playlist, subfolder

**Track**:
A single logical audio recording in a specific format, identified by its audio stream rather than its embedded tags or **Playlist** placement.
_Avoid_: Song, file, item

**Playlist Membership**:
The association placing a **Track** inside a **Playlist**, represented on disk as a file with the **Track**'s canonical filename.
_Avoid_: Copy, playlist item, link

**Catalog**:
Lomus's synchronized library index holding **Track** identities, **Playlist Memberships**, cached tag metadata, and personal fields (`Rating`, `Notes`, `Date Added`).
_Avoid_: Database, manifest, registry

**Tombstone**:
A deletion marker in the **Catalog** recording that a **Track** (or **Playlist Membership**) was intentionally removed, preventing offline **Devices** from re-uploading it as new.
_Avoid_: Soft delete, archive, dead record

**Sync Conflict**:
A logged record created when two **Devices** make concurrent offline edits to the same **Track** field or delete-versus-edit the same **Track**, preserving auditability after automatic resolution.
_Avoid_: Merge error, collision alert, warning

**Sync Session**:
An authenticated **Device**'s active coordination lifecycle against the **Catalog** and **Library Root**, executing trigger-first synchronization, library hygiene, and **Device** management under one identity.
_Avoid_: Client handle, connection, daemon
