# Cross-OS Filesystem Safety, Collision Disambiguation, and Player Locking

Lomus v1 enforces a deterministic, cross-OS filesystem safety contract across **Linux PC**, **Windows laptop**, and **Android phone** so every **Playlist** directory and **Track** **Canonical Filename** is valid on ext4, NTFS, and Android FAT/FUSE, and active playback in Audacious or PowerAmp never corrupts files or aborts sync:

1. **Deterministic Sanitization & Length Caps**: `lomus-core` normalizes **Playlist** names and **Canonical Filenames** to Unicode **NFC**, replaces Windows/Android-forbidden characters (`< > : " / \ | ? *` and ASCII `0x00–0x1F`) with `_`, strips trailing spaces and dots (falling back to `_` if empty), and prefixes Windows reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`, with or without extensions) with `_`. Names are capped at **64 UTF-8 bytes** for **Playlist** directories and **180 UTF-8 bytes** for **Canonical Filenames** (truncating on a valid UTF-8 boundary, preserving the file extension, and re-stripping trailing spaces/dots) so `<Library Root>/<Playlist>/<track>` stays safely under Windows's 260-character `MAX_PATH`. On Linux, any newly scanned file or folder whose name changes under sanitization is immediately renamed locally so all 3 **Devices** share the exact same name.
2. **Case-Insensitive Collision Disambiguation**: When a **Track** or **Playlist** created or renamed on case-sensitive Linux collides case-insensitively with an existing **Catalog** entry (or fails a **Catalog** push on `UNIQUE (LOWER(...))`), `lomus-core` automatically disambiguates the newer entry by appending ` (2)` (incrementing `(3)`, etc., before the extension for **Tracks**), renames the Linux file/folder to match, and surfaces a visible notice.
3. **Atomic Tag Writes & MediaStore Refresh**: `lomus-core` never mutates embedded tags in-place. Tag edits are written to a temp file in `<Library Root>/.lomus/tmp/`, verified against the **Track**'s audio-stream hash, and atomically renamed over the target path (same-filesystem rename). On Android, `MediaScannerConnection.scanFile()` is invoked on both old and new paths after tag writes, renames, or **Tombstone** trash moves.
4. **Deferred Player File-Lock Recovery**: When a tag write, rename, or **Tombstone** move to `.lomus/trash/` hits a sharing violation (e.g., Audacious holding an open file handle on Windows, or a transient OS media scanner lock), `lomus-core` retries briefly (3 attempts over ~1 second) and, if still locked, records the operation in local SQLite (`pending_fs_ops`), completes the rest of the sync session, surfaces a non-blocking warning in the CLI/TUI, and retries on the next sync.

## Considered Options

- **Reject/quarantine invalid or case-colliding names on Linux**: Avoids auto-renaming local files, but stalls trigger-first sync until the user manually fixes filenames.
- **In-place tag editing via `lofty`**: Simpler with no temp-file copy, but risks corrupting audio headers or crashing Audacious/PowerAmp mid-playback on Linux/Android.
- **Abort sync on Windows `ERROR_SHARING_VIOLATION`**: Guarantees immediate filesystem consistency, but blocks all unrelated **Tracks** and **Playlists** whenever a single song is playing in Audacious.

## Consequences

- `lomus-core` owns a single pure-Rust sanitization/disambiguation module used by **Local Scan**, **Catalog** push conflict handling, and CLI/TUI/Android rename actions.
- Local SQLite (`migrations/sqlite/`) includes a `pending_fs_ops` table drained at the start of each sync session before new **Local Scan** diffs are computed.
