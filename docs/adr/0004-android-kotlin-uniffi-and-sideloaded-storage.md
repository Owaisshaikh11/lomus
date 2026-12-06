# Android Kotlin, UniFFI, and Sideloaded Storage

The Lomus Android companion app uses **Native Kotlin + Jetpack Compose** calling the shared Rust **`lomus-core`** crate via **`mozilla/uniffi-rs`** (`cargo-ndk`), distributed as a **sideloaded personal APK** declaring **`MANAGE_EXTERNAL_STORAGE`**, and runs active trigger-first sync sessions inside a short-lived **`ForegroundService` (`foregroundServiceType="dataSync"`)** with graceful `Service.onTimeout()` handling. This gives `lomus-core` direct POSIX filesystem access to `<Library Root>/<Playlist>/<track>` for in-place stream hashing and `lofty` tag editing without temp-file copies, lets PowerAmp read the synced **Library Root** directly (with immediate `MediaScannerConnection.scanFile()` indexing), and keeps the process alive across screen locks whether downloading or serving 30–150 MB **Tracks** over LAN P2P.

## Considered Options

- **Pure Kotlin (`jaudiotagger-android`) without Rust FFI**: Avoids `cargo-ndk` and NDK cross-compilation in Gradle, but duplicates audio-stream hashing, tag normalization, sync-planning, and LocalSend-style P2P protocol logic separately from `lomus-core`.
- **Flutter + `flutter_rust_bridge`**: Wraps `lomus-core` in Dart, but adds Flutter engine overhead while still requiring native Kotlin/platform-channel code for `MANAGE_EXTERNAL_STORAGE`, `MediaScannerConnection`, and Android 14/15 foreground transfer services, with no iOS or Flutter desktop target needed.
- **Storage Access Framework (`DocumentFile` / `ACTION_OPEN_DOCUMENT_TREE`)**: Google Play–compliant, but Binder IPC slows directory scans and `content://` URIs force copying 30–150 MB files into `cacheDir` for Rust/native tag and hash operations, plus lack clean atomic in-place replacement.
- **`JobScheduler.setUserInitiated(true)`**: Avoids Android 15's 6-hour/24h `dataSync` foreground-service quota, but targets client-initiated upload/download jobs rather than keeping a local LAN P2P HTTP/mDNS server alive while another **Device** pulls **Tracks** from the phone.

## Consequences

- Android builds require `cargo-ndk` and Rust Android ABI targets in the build/CI pipeline, and the app is distributed via GitHub Releases / `adb install` rather than the Google Play Store.
- Kotlin should access the **Library Root** through a thin `LibraryStorage` abstraction boundary so a SAF adapter could be swapped in later without rewriting **Catalog** sync, UI, or networking logic.
