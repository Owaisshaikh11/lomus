# Cross-Platform Audio Tagging, Stream Hashing & Client Stack Research

*Research ticket: [#4](https://github.com/Owaisshaikh11/lomus/issues/4) (under map [#1](https://github.com/Owaisshaikh11/lomus/issues/1))*

## Executive Summary

- **Go vs. Rust for Desktop CLI/TUI:** Go (`CGO_ENABLED=0`) wins on effortless Linux/Windows static cross-compilation and TUI ergonomics (`charmbracelet/bubbletea`), **but** its native pure-Go tagging ecosystem is fragmented (`dhowden/tag` is **read-only**; writing requires combining `go-flac/go-flac` + `go-flac/flacvorbis`, `bogem/id3v2`, and an MP4 library, or embedding C++ TagLib via WebAssembly with `sentriz/go-taglib`). Rust (`lofty` + `ratatui` + `rfd`) provides unified, native read/write tagging across FLAC, MP3, M4A/MP4, WAV, and OGG in one crate, though static Linux (`musl`) requires `rfd`'s `xdg-portal` backend (D-Bus, no GTK3) and Windows cross-compilation requires `mingw-w64` or `cargo-xwin`.
- **Audio-Only Stream Hashing:** FLAC's mandatory `STREAMINFO` metadata block stores a 128-bit MD5 of unencoded PCM samples (IETF RFC 9639) that remains invariant across tag edits, **but** an all-zero MD5 (`0x00…00`) is spec-valid and means "unset" (common in piped/streamed encodes), requiring a PCM-decode fallback. Neither `dhowden/tag`, `sentriz/go-taglib`, nor `lofty` exposes `STREAMINFO` MD5 directly; use `go-flac/go-flac` (`StreamInfoBlock.AudioMD5`), Rust `metaflac` (`StreamInfo.md5`), or a direct 34-byte `STREAMINFO` header read. MP3, AAC, ALAC, and WAV carry no embedded audio-only checksum and require container-stripped frame/chunk hashing (or PCM decoding).
- **Android Companion App:** For a **sideloaded personal APK** paired with PowerAmp, declaring `MANAGE_EXTERNAL_STORAGE` avoids Storage Access Framework (`DocumentFile`) Binder IPC bottlenecks, preserves real POSIX paths for `MediaScannerConnection.scanFile()` and native tag/hash libraries, and would only be blocked by Google Play Console policy. On Android 14/15+, `foregroundServiceType="dataSync"` is constrained to **6 hours per 24-hour window** (reset when the app is foregrounded), which easily accommodates trigger-based 30–150 MB syncs if `Service.onTimeout()` is handled—or `JobScheduler.setUserInitiated(true)` avoids the FGS timeout entirely. For code sharing, `mozilla/uniffi-rs` + `cargo-ndk` (Rust) has a far cleaner FFI/type story than `gomobile bind` (`golang.org/x/mobile`), which restricts types to basic primitives/slices and forces JSON/Protobuf shims.

---

## 1. Desktop CLI/TUI Stack (Linux & Windows Single Static Binary)

### 1.1 Go Ecosystem

| Capability | Library / Mechanism | Status & Coverage | Primary Source |
| :--- | :--- | :--- | :--- |
| **Unified tag read** | `github.com/dhowden/tag` | **Read-only** (`Metadata` interface). Reads MP3 (ID3v1, ID3v2.2/2.3/2.4), MP4 (AAC/M4A/ALAC), OGG, FLAC, DSF. Exposes format-specific keys (e.g., `ISRC`) via `Raw() map[string]interface{}`. Does **not** write tags or expose FLAC `STREAMINFO` MD5. | [dhowden/tag](https://github.com/dhowden/tag) |
| **FLAC tag write + `STREAMINFO`** | `github.com/go-flac/go-flac/v2` + `github.com/go-flac/flacvorbis` | Pure Go, active (`v2.0.2`, updates in 2025). Reads/writes FLAC metadata blocks (Vorbis comments including `ISRC`) without touching audio frames. `File.GetStreamInfo()` returns `StreamInfoBlock` with `AudioMD5 []byte`. | [go-flac/go-flac](https://github.com/go-flac/go-flac), [go-flac/flacvorbis](https://github.com/go-flac/flacvorbis) |
| **MP3 tag write** | `github.com/bogem/id3v2/v2` | Pure Go (`v2.1.4`), reads/writes ID3v2.3 and ID3v2.4 frames (text, pictures, custom frames). MP3/ID3v2 only. | [bogem/id3v2](https://github.com/bogem/id3v2) |
| **MP4/M4A tag write** | `github.com/abema/go-mp4` / `go-mp4tag` | `abema/go-mp4` is a low-level ISOBMFF box parser/writer; `go-mp4tag` (original `Sorrow446/go-mp4tag` and community forks) wraps high-level M4A/MP4 tags. Format coverage is separate from FLAC/MP3. | [abema/go-mp4](https://pkg.go.dev/github.com/abema/go-mp4), [go-mp4tag](https://pkg.go.dev/github.com/Sorrow446/go-mp4tag) |
| **Unified zero-CGO R/W alternative** | `go.senan.xyz/taglib` (`sentriz/go-taglib`) | Pure Go (`CGO_ENABLED=0`) by embedding C++ **TagLib v2.1.1 compiled to WebAssembly (`taglib.wasm`)** executed via **wazero**. Thread-safe; reads/writes multi-valued tags (including `taglib.ISRC`), cover art, and `Properties` across MP3, FLAC, MP4/M4A, OGG/Opus, WAV, WMA. Tradeoffs: embeds `taglib.wasm` + `wazero` into binary size, and `Properties` does **not** expose FLAC `STREAMINFO` MD5. | [sentriz/go-taglib](https://github.com/sentriz/go-taglib), [pkg.go.dev](https://pkg.go.dev/go.senan.xyz/taglib) |
| **TUI** | `github.com/charmbracelet/bubbletea` | Pure Go Elm-architecture TUI; supports Linux terminals and Windows Terminal / ConHost virtual terminal sequences. | [charmbracelet/bubbletea](https://github.com/charmbracelet/bubbletea) |
| **Cross-compilation** | Go toolchain (`CGO_ENABLED=0`) | `GOOS=windows GOARCH=amd64 CGO_ENABLED=0 go build` and `GOOS=linux` emit single standalone static binaries with zero C cross-compilers or runtime DLLs. | Go toolchain |
| **Native OS file picker** | `github.com/ncruces/zenity` vs. `github.com/sqweek/dialog` | **`ncruces/zenity` is zero-CGO**: calls Win32 syscalls directly on Windows and shells out to `zenity`/`matedialog`/`qarma` on Linux (needs one installed at runtime, so keep a TUI path fallback). **`sqweek/dialog` requires CGO + GTK3 (`libgtk-3-dev`) on Linux**, breaking zero-CGO static cross-compilation. | [ncruces/zenity](https://github.com/ncruces/zenity), [sqweek/dialog](https://github.com/sqweek/dialog) |

### 1.2 Rust Ecosystem

| Capability | Crate | Status & Coverage | Primary Source |
| :--- | :--- | :--- | :--- |
| **Unified tag R/W** | `lofty` (`Serial-ATA/lofty-rs`) | Native pure-Rust read **and** write across **FLAC** (Vorbis Comments R/W; ID3v2 read-only), **MP3** (ID3v2/ID3v1/APE R/W), **MP4/M4A** (iTunes `ilst` R/W), **Ogg Vorbis/Opus/Speex** (Vorbis Comments R/W), **WAV** (ID3v2, RIFF INFO R/W), **AIFF**, **APE**, **DSF**, **WavPack**. Normalized `ItemKey::Isrc` works uniformly. **Gap:** `FileProperties` exposes duration, sample rate, channels, bit depth, and bitrates, but does **not** expose FLAC `STREAMINFO` MD5. | [lofty-rs](https://github.com/Serial-ATA/lofty-rs), [docs.rs/lofty](https://docs.rs/lofty) |
| **FLAC `STREAMINFO` MD5** | `metaflac` crate (or direct header parse) | `metaflac::block::StreamInfo` exposes `pub md5: Vec<u8>` directly (whereas `claxon::metadata::StreamInfo` omits the MD5 field). Alternatively, reading the fixed 34-byte `STREAMINFO` block directly requires ~15 lines of Rust. | [docs.rs/metaflac](https://docs.rs/metaflac), [docs.rs/claxon](https://docs.rs/claxon) |
| **TUI** | `ratatui` (`ratatui/ratatui`) + `crossterm` | Mature Rust TUI supporting Linux and Windows consoles via `crossterm`. | [ratatui.rs](https://ratatui.rs) |
| **Static cross-compilation** | `cargo` + `musl` / `mingw-w64` / `cargo-xwin` | Linux static builds via `x86_64-unknown-linux-musl` work cleanly for pure-Rust crates. Windows builds from Linux require either `x86_64-pc-windows-gnu` (`mingw-w64` + `-C target-feature=+crt-static`) or `cargo-xwin` for `x86_64-pc-windows-msvc`—more toolchain setup than Go. | Rust / Cargo |
| **Native OS file picker** | `rfd` (`PolyMeilex/rfd`) | Uses Win32 COM `IFileDialog` on Windows. On Linux, the default `gtk3` backend links C GTK3 libraries (impractical for static `musl` binaries); configuring `default-features = false, features = ["xdg-portal"]` uses pure-Rust D-Bus (`ashpd`/`zbus`) to talk to `xdg-desktop-portal` at runtime (compatible with `musl`, requires a desktop portal daemon on the host). | [PolyMeilex/rfd](https://github.com/PolyMeilex/rfd), [crates.io/crates/rfd](https://crates.io/crates/rfd) |

---

## 2. Audio-Only Stream Hashing Across Formats

### 2.1 FLAC (`STREAMINFO` Embedded MD5)
- **Specification (IETF RFC 9639):** The mandatory first metadata block (`STREAMINFO`) contains a 16-byte (128-bit) MD5 checksum (RFC 1321) of the **unencoded audio samples**, formatted as byte-aligned, signed two's-complement, little-endian, channel-interleaved PCM ([IETF RFC 9639](https://www.rfc-editor.org/rfc/rfc9639)).
- **Tag-Edit Invariance:** Because `STREAMINFO` hashes only unencoded PCM samples, editing `VORBIS_COMMENT`, `PICTURE`, or `PADDING` blocks does **not** alter `STREAMINFO.MD5`. Reading it is $O(1)$ (first 42 bytes of the file).
- **Critical Reliability Caveat (All-Zero MD5):** Per RFC 9639, an all-zero MD5 (`0x00000000000000000000000000000000`) means the MD5 signature was **not computed / unset** (common when encoding from `stdin`/pipes or streaming encoders). Clients **must** check for all-zero `STREAMINFO` MD5 and fall back to decoding the FLAC stream to PCM (e.g., via pure-Go `github.com/mewkiz/flac` or Rust `claxon`/`symphonia`) to compute the canonical RFC 9639 PCM MD5.

### 2.2 MP3, AAC/M4A, ALAC/M4A, and WAV
- **No Embedded Audio-Only Checksum:** Standard ID3v2/MPEG frames, ISO BMFF (`moov`/`mdat`) for AAC/ALAC, and RIFF WAVE headers do **not** contain an embedded audio-only checksum.
- **Two Implementation Options:**
  1. **Container-Stripped Elementary Stream / Chunk Hashing (fast, deterministic, zero-decode):**
     - **WAV (RIFF):** Hash only the `data` chunk payload bytes (ignoring `RIFF` size headers and `LIST`/`INFO`/`id3 ` metadata chunks).
     - **MP3:** Skip leading ID3v2 tag and trailing ID3v1 / APEv2 tags, hashing only the raw MPEG audio frame bytes. *(Caveat: an embedded Xing/LAME Info frame is a valid silent MPEG frame inside the audio stream; mutating LAME ReplayGain fields would change it unless excluded.)*
     - **MP4 / M4A (AAC & ALAC):** Metadata lives in `moov/udta/meta/ilst`, while encoded audio samples live in `mdat`. Rewriting tags in `moov` may shift `mdat`'s byte offset (updating `stco`/`co64` offset tables in `moov`) without changing audio sample bytes. Parsing `stsz`/`stco`/`co64` for the audio track (or hashing `mdat` when single-track) isolates audio packets from tag edits.
  2. **Decoded PCM Hashing (universal cross-format comparison):**
     - Decoding to canonical signed little-endian PCM (e.g., `ffmpeg -i input -vn -map 0:a:0 -f md5 -` or `ffmpeg -i input -map 0:a:0 -f streamhash -hash md5 -`, or pure-Rust `symphonia` + `md5`) strips all containers and tags (FFmpeg `md5` / `streamhash` muxer documentation; `-c copy` hashes raw encoded packet payloads without decoding).
     - **Tradeoffs:** Full CPU decode cost vs. $O(1)$ FLAC `STREAMINFO` read; additionally, for lossy codecs (MP3/AAC), different decoders can exhibit $\pm 1\text{ LSB}$ rounding differences, making container-stripped frame hashing preferable for cross-device identity of lossy files while using PCM MD5 for lossless verification.

---

## 3. Android Companion App Constraints & Architecture

### 3.1 Storage Access & PowerAmp Compatibility (Android 13 / 14 / 15+)

| Mechanism | Capabilities & PowerAmp Compatibility | Limitations & Policy Constraints | Primary Source |
| :--- | :--- | :--- | :--- |
| **`MANAGE_EXTERNAL_STORAGE` ("All files access")** | Grants direct `java.io.File` / `RandomAccessFile` R/W access to shared storage (excluding `Android/data/`). Allows direct native Go/Rust path I/O, fast directory walks, and calling `MediaScannerConnection.scanFile(context, paths, ...)` so **PowerAmp** indexes newly synced tracks immediately. | **Google Play Policy:** Restricted via the Permissions Declaration Form to core file managers, backup/restore, or antivirus apps—a personal music sync app will generally be rejected on Play Store. **Sideloading / personal APK:** Works directly once the user toggles *All files access* in system Settings. | Android Developers: *All files access* (`MANAGE_EXTERNAL_STORAGE`) |
| **Storage Access Framework (`ACTION_OPEN_DOCUMENT_TREE` / `DocumentFile`)** | Play-Store-compliant; user grants access to a specific music folder tree (the same model PowerAmp uses on Play Store builds). | **1. Slow IPC:** Every `DocumentFile` call (`getName()`, `length()`, `exists()`) executes a Binder IPC query to `ContentProvider`, stalling directory scans across hundreds of tracks unless rewritten with bulk `DocumentsContract` cursor projections and local caching.<br>**2. Restricted roots:** Cannot pick storage root or `Downloads` directory.<br>**3. No POSIX paths:** Exposes `content://` URIs, not `File` paths—breaking `jaudiotagger` (requires temp copy to `cacheDir`) and `MediaScannerConnection.scanFile()`, which requires filesystem paths (apps must use `MediaStore` URIs instead). | Android Developers: *Storage Access Framework*, *Scoped storage*, *MediaStore* |

**Takeaway:** Because Lomus targets personal devices (Linux PC, Windows Laptop, Android Phone), **sideloading an APK with `MANAGE_EXTERNAL_STORAGE`** is dramatically simpler and faster for PowerAmp folder parity and zero-copy native hashing/tagging.

### 3.2 Trigger-Based 30–150 MB Transfers When Screen Locks (Android 14 / 15+)

- **Android 14 (API 34) Mandatory FGS Types:** Every `ForegroundService` must declare `android:foregroundServiceType` (e.g., `dataSync`) and request `FOREGROUND_SERVICE_DATA_SYNC` in `AndroidManifest.xml` (plus pass the type in WorkManager `ForegroundInfo`); missing types throw `MissingForegroundServiceTypeException`. Play Console submissions also require video justification and forbid misusing `specialUse` for file sync/upload/download (Android Developers: *Foreground service types*).
- **Android 15 (API 35) `dataSync` 6-Hour Timeout:** All `dataSync` foreground services share a **6-hour cumulative quota per 24-hour period**. When exhausted, `Service.onTimeout(int, int)` fires and the service must call `stopSelf()` within seconds or crash with `ForegroundServiceDidNotStopWithinTimeoutException` (subsequent starts throw `ForegroundServiceStartNotAllowedException`). Bringing the app to the foreground resets the 6-hour timer (Android Developers: *Changes to foreground services in Android 15*).
  - *Fit for Lomus:* Trigger-based weekly syncs of a few 30–150 MB tracks initiated in the foreground finish in seconds/minutes—well within 6 hours/24h—provided `onTimeout()` is implemented cleanly.
- **`WorkManager` vs. `JobScheduler.setUserInitiated(true)`:**
  - `WorkManager.setExpedited()` is quota-limited once backgrounded, and `setForeground()` uses an internal `SystemForegroundService` subject to the same Android 15 `dataSync` timeout (handled via `STOP_REASON_FOREGROUND_SERVICE_TIMEOUT` in WorkManager 2.10+).
  - **User-Initiated Data Transfer Jobs** (`JobInfo.Builder.setUserInitiated(true)` introduced in Android 14 via `JobScheduler` + `RUN_USER_INITIATED_JOBS`) are purpose-built for user-triggered large transfers across network changes without the 6-hour `dataSync` FGS cap (Android Developers: *User-initiated data transfers*).

### 3.3 Tagging & Shared Core Options on Android

| Option | Tagging & Hashing Story | Tradeoffs | Primary Source |
| :--- | :--- | :--- | :--- |
| **Native Kotlin + `jaudiotagger`** | Pure Java (`bitbucket.org/ijabz/jaudiotagger`) with wide format support (FLAC, MP3, MP4/M4A, OGG, WAV). | Upstream uses `java.nio.file` (API 26+) and `java.awt`/`javax.imageio` (missing on Android), requiring Android forks (e.g., `Adonai/jaudiotagger-android`, `maxbruecken/jaudiotagger-android`). Coupled to `java.io.File`/`RandomAccessFile` (works cleanly with `MANAGE_EXTERNAL_STORAGE`; needs `cacheDir` temp copies under SAF). Does not share Go/Rust hashing or sync-plan code. | [ijabz/jaudiotagger](https://bitbucket.org/ijabz/jaudiotagger) |
| **Kotlin + Go core (`gomobile bind`)** | Compiles Go into `.aar` via Android NDK (`CGO_ENABLED=1`). | **High FFI friction:** `gobind` rejects unsigned ints (`uint*`), non-byte slices (`[]string`, `[]Struct`), `map[K]V`, and `interface{}` (requiring JSON/Protobuf marshaling); panics abort the process; goroutines don't map to Kotlin Coroutines; toolchain assumptions drift behind modern AGP/NDK. Embedding `sentriz/go-taglib` (`wazero` + `taglib.wasm`) inside `gomobile` adds redundant Wasm overhead on Android. | [golang.org/x/mobile/cmd/gomobile](https://pkg.go.dev/golang.org/x/mobile/cmd/gomobile), [golang/mobile](https://github.com/golang/mobile) |
| **Kotlin + Rust core (`uniffi-rs` + `cargo-ndk`)** | Actively maintained (used by Mozilla Firefox mobile). Generates idiomatic Kotlin data classes, sealed errors, and async wrappers over `lofty` + `metaflac` + shared sync/hash logic. | Requires `cargo-ndk`, `rustup` Android ABI targets, and JNA Gradle wiring; single shared core across Linux, Windows, and Android. | [mozilla/uniffi-rs](https://github.com/mozilla/uniffi-rs) |
| **Flutter (`audiotags` / `metadata_god` + `flutter_foreground_task`)** | Both `audiotags` and `metadata_god` already wrap **Rust `lofty` via `flutter_rust_bridge`** (`cargokit`); `flutter_foreground_task` supports `foregroundServiceType="dataSync"` on Android 14/15. | Pulls in Dart/Flutter engine and still requires Android manifest/Kotlin setup for `MANAGE_EXTERNAL_STORAGE`, `MediaScannerConnection`, and Tailscale/foreground lifecycle. | [erikas-taroza/audiotags](https://github.com/erikas-taroza/audiotags), [KRTirtho/metadata_god](https://github.com/KRTirtho/metadata_god), [flutter_foreground_task](https://pub.dev/packages/flutter_foreground_task) |
