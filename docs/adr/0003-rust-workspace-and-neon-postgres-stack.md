# Rust Workspace and Neon Postgres Stack

Lomus v1 uses a single Rust Cargo workspace (`lomus-core`, `lomus-server`, and `lomus-cli`) backed by **Neon Free Postgres** with **`sqlx`** (`sqlx::migrate!` and `.sqlx/` offline query cache) for the hosted **Catalog** on **Koyeb Free**, and embedded SQLite (`rusqlite` `bundled`) on each desktop **Device** for local file-hash indexing and offline **Catalog** caching. Rust (`lofty` + `metaflac` with PCM-decode fallback, `ratatui` + `crossterm`, `clap`, `axum`/`rustls`/`mdns-sd`, and `rfd`) provides unified native read/write audio tagging, exact stream hashing, and single-binary Linux/Windows distribution without Wasm shims, while keeping `lomus-core` reusable for Android via `uniffi-rs`.

## Considered Options

- **Go + Bubble Tea (`sentriz/go-taglib` + `wazero`)**: Offers superior TUI component ergonomics and effortless `CGO_ENABLED=0` cross-compilation, but Go's `dhowden/tag` is read-only—requiring either fragmented format-specific tag writers or embedding C++ TagLib via WebAssembly—and `gomobile bind` imposes heavy FFI friction if sharing core logic with Android.
- **Turso Free (libSQL/SQLite) for the Catalog**: Provides a larger free storage tier than Neon's 0.5 GB, but **Catalog** metadata is small and relational, making standard PostgreSQL's strict constraints, transactions, and `pg_dump` portability preferable over SQLite/libSQL concurrency and driver quirks.
- **`sea-orm` / `diesel`**: Adds ORM abstraction overhead unnecessary for a ~5–8 table **Catalog** schema well served by compile-time checked SQL in `sqlx`.

## Consequences

- Static Linux (`x86_64-unknown-linux-musl`) desktop builds use `rfd`'s `xdg-portal` backend (D-Bus) to avoid a GTK3 runtime dependency, while Windows releases (`x86_64-pc-windows-msvc` / `gnu`) cross-compile via `cargo-xwin` or `mingw-w64`.
- `lomus-core` must remain free of OS-specific UI, filesystem-dialog, and server dependencies so `lomus-cli`, `lomus-server`, and a potential Android `uniffi-rs` binding crate can all depend on it directly.
