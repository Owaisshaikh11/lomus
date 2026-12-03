# Audio-Stream Track Identity

A **Track** is identified by `(audio format/codec, audio-stream hash)`—completely separated from embedded tags and **Playlist** file paths—because editing tags or adding a song to multiple **Playlists** must not trigger 30–150 MB audio re-transfers or split a song into divergent copies.

## Considered Options

- **Full-file SHA-256**: Simpler to compute, but any tag or cover-art edit changes the hash and forces a full audio re-transfer across **Devices**.
- **Decoded PCM hash alone**: Unifies identical audio across formats, but would conflate `.flac` and `.wav` copies when Lomus is bit-exact and never transcodes.
