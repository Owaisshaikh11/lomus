# Product

<!-- impeccable:product-schema 1 -->

## Platform

adaptive

## Users

Lomus serves a single owner managing and listening to a personal offline lossless and compressed music library across three personal **Devices**:

- **Linux PC** (desktop terminal + Audacious)
- **Windows laptop** (desktop terminal + Audacious)
- **Android phone** (sideloaded Material 3 companion app + PowerAmp)

The owner performs active curation—organizing **Playlists**, editing embedded tags and **Catalog**-only metadata (`Rating`, `Notes`), triggering sync, and resolving **Sync Conflicts**, duplicates, missing tags, and **Tombstones**—equally across all three **Devices**. Neither the Desktop TUI nor the Android companion is a read-only viewer; both are full Operate-mode workbenches tailored to their input model (keyboard-first terminal vs. touch-first mobile/tablet).

## Product Purpose

Lomus keeps a personal multi-format offline music library bit-exactly synchronized across Linux, Windows, and Android without surrendering local file ownership, audio fidelity, battery life, or external player choice.

Existing sync tools either tie **Track** identity to mutable file paths and embedded headers (causing 30–150 MB audio re-transfers on every tag edit or **Playlist** move), run 24/7 background sync/VPN daemons that drain phone battery and conflict with Android's single-`VpnService` slot, break across ext4/NTFS/FAT filename rules and player file locks, or let concurrent edits, duplicates, and accidental deletions accumulate invisibly.

Success for Lomus means:

- Editing tags, `Rating`, `Notes`, or **Playlist Memberships** on any **Device** never re-transfers unchanged audio bytes.
- Sync runs strictly on demand (trigger-first) with full visibility into fleet health, **Sync Mode**, and transfer progress.
- Every **Playlist** stays a clean flat folder under `<Library Root>` playable directly offline in Audacious and PowerAmp.
- Concurrent offline edits, filename collisions, player file locks, and deletions never block sync or silently destroy audio or metadata.

## Positioning

Lomus combines four mechanisms that generic cloud drives, streaming lockers, and folder-mirroring tools do not unite:

1. **Audio-Stream Track Identity**: Every **Track** is identified by `(codec, audio-stream hash)`—FLAC `STREAMINFO` MD5 (with decoded PCM fallback when zero) and container-stripped audio-stream hashes for WAV, MP3, Opus, AAC, ALAC, and OGG—decoupled from embedded tags and **Playlist** paths, with one **Canonical Filename** shared across all **Playlist Memberships**.
2. **Flat-Folder Playlists with External Player Sovereignty**: Each **Playlist** is a physical one-level directory directly inside **Library Root** (`<Library Root>/<Playlist>/<Canonical Filename>`), consumed directly by Audacious and PowerAmp with zero `.m3u8` export or built-in playback lock-in.
3. **Hybrid Trigger-First $0/Month Topology**: A lightweight hosted control plane (`lomus-server` on Koyeb Free + Neon Free Postgres) holds the authoritative **Catalog** (`seq`-ordered deltas, LWW conflict audit, **Tombstones**, and fleet state), while 30–150 MB audio payloads move directly over LocalSend-style mDNS/DNS-SD HTTPS LAN P2P (with optional on-demand Tailscale Free fallback) when **Devices** meet on a network, falling back to transient Cloudflare R2 Free presigned staging with immediate delete-after-delivery when a target **Device** is offline.
4. **Non-Blocking Cross-OS Safety & Integrated Hygiene**: Deterministic 5-phase sync (**Local Scan**, **Pull Catalog Deltas**, **Merge & Conflict Resolution**, **Push Local Outbox**, **Blob Transfer & Ack**) pairs per-field LWW + edit-wins-over-delete resurrection with a synced **Sync Conflict** audit log, reversible 30-day `.lomus/trash/` **Tombstones**, cross-OS filename sanitization, `pending_fs_ops` lock deferral, and a unified 4-part **Hygiene** hub.

## Operating Context

- **Equal Three-Device Curation & Listening**: The owner curates **Playlists**, edits tags/`Rating`/`Notes`, runs sync, and resolves **Hygiene** items equally on Linux PC, Windows laptop, and Android phone, while delegating actual listening to Audacious (desktop) and PowerAmp (Android).
- **External Tagging Ecosystem**: Tag edits made outside Lomus (Picard, Mp3tag, Kid3, Audacious, PowerAmp) are detected during **Local Scan** via normalized tag digests and merged into the **Catalog** alongside edits made inside Lomus's TUI and Android editor.
- **Network & Battery Realities**:
  - **On LAN / Wi-Fi**: **Devices** discover each other via mDNS/DNS-SD and transfer **Tracks** directly over catalog-fingerprint-verified HTTPS; Android supports an explicit **"Serve on LAN"** toggle backed by a short-lived `dataSync` `ForegroundService` so transfers survive screen lock without 24/7 daemons.
  - **Off-LAN / Separate Networks**: **Auto** falls back to Cloudflare R2 transient staging; **Cloud-Only** routes payloads via R2 presigned URLs; **Local-Only** syncs **Catalog** metadata immediately while deferring audio transfers until **Devices** meet on LAN.
  - **Initial Multi-GB Seeding**: Performed via manual USB/SSD copy followed by **Catalog**-authoritative seed reconciliation (`lomus reconcile` / first-sync detection) with zero network audio downloads for matched **Tracks**.
- **Runtime Environments**:
  - **Desktop TUI (`ratatui`)**: Runs across Linux terminal emulators/TTYs, Windows Terminal, SSH sessions, and terminal multiplexers (`>=120` cols 3-pane, `80–119` cols 2-pane + modal inspector, `<80` cols single-pane with `Tab` switching).
  - **Android Companion (Kotlin + Jetpack Compose)**: Sideloaded personal APK using `MANAGE_EXTERNAL_STORAGE` (behind a `LibraryStorage` boundary) for direct POSIX access via `lomus-core` (`uniffi-rs`) and `MediaScannerConnection.scanFile()` so PowerAmp immediately indexes changes.

## Capabilities and Constraints

### Core v1 Capabilities

- **Unified Sync & Status Dashboard**: Fleet health banner (*all in sync* vs. issues/lag), per-**Device** cards (`last_sync_at`, **Catalog** `seq` lag, pending `blob_deliveries`, live LAN reachability), persisted per-**Device** **Sync Mode** selector (**Auto**, **Local-Only**, **Cloud-Only**), **Sync Now** trigger, explicit **"Serve on LAN"** toggle, and direct jump links to **Sync Conflicts**, **Duplicates**, **Missing Tags**, and deferred `pending_fs_ops` file locks. (Default landing screen on Android; persistent top status bar + `2` shortcut on Desktop TUI.)
- **Top-Level Navigation**:
  - **Android**: 4-tab Material 3 `NavigationBar` (**Sync & Status**, **Library**, **Hygiene** with combined badge count, **Settings / Devices**), adapting to `NavigationRail` + list-detail panes on expanded `WindowSizeClass` screens.
  - **Desktop TUI**: Persistent top status bar + footer key hints across 4 numbered views (`1` Library, `2` Sync & LAN Serve, `3` Hygiene, `4` Devices & Trash) plus `?` keybinding help overlay.
- **Library Browser, Batch Editing & Track Editor**:
  - Physical **Playlist** folders plus a virtual **"All Tracks"** view (deduplicated by **Track** identity with **Playlist Membership** badges), live search/filter, and multi-select batch operations (`Space` in TUI, long-press on Android) for **Playlist Memberships** and shared tags.
  - Grouped **Track** detail/editor covering **Playlist Memberships** (multi-select checkboxes), **Catalog**-only personal fields (`Rating` 1–5 stars, `Notes`, read-only `Date Added`), and embedded tags (`Title`, `Artist`, `Album`, `Genre`, `Year`, **Canonical Filename**, `Cover Art`), plus **"Open in External Player"** and **"Show in Folder"** handoff.
  - `Cover Art` is rendered as a thumbnail with photo picker and side-by-side conflict comparison on Android, and strictly as dimensions/MIME/byte-size metadata in the Desktop TUI (avoiding fragile Sixel/Kitty terminal image protocols).
- **4-Part Hygiene Hub & Trash Recovery**:
  - **Sync Conflicts** (`lww_collision` and `initial_divergence`) with **Accept Winner** and **Revert to Overwritten Value** (retaining overwritten `Cover Art` blobs until resolved or 30-day pruned).
  - **Duplicates** (cross-format and same-format near-duplicates matched on normalized `(Title, Artist)` within ±3s duration or **Canonical Filename** stem) with side-by-side codec, bitrate/sample rate, size, and **Playlist** count, plus **"Consolidate & Keep Selected"** and synced **"Not a Duplicate"** (`duplicate_ignores`).
  - **Missing Tags** tiered into **Missing Core Tags** (`Title` or `Artist` blank) and **Incomplete Metadata** (`Album`, `Genre`, `Year`, or `Cover Art` missing), jumping directly to the **Track** editor.
  - **Trash** recovery for 30-day `.lomus/trash/` **Tombstones** with **Restore to Playlist(s)** and **Purge Now**.
- **Device Onboarding & Credential Hygiene**: `lomus init` bootstrap, single-use QR/code pairing (`lomus pair` and Android equivalent), **Device** list/revocation cleaning up `device_sync_state` and `blob_deliveries`, OS-secure credential storage (Linux Secret Service with `0600` fallback, Windows Credential Manager/DPAPI, Android Keystore + `EncryptedSharedPreferences`), and R2 keys restricted exclusively to `lomus-server`.

### Technical & Domain Constraints

- **Terminology Integrity**: All UI copy, code, SQL, and documentation strictly follow `GLOSSARY.md` (**Device**, **Library Root**, **Playlist**, **Track**, **Playlist Membership**, **Catalog**, **Tombstone**, **Sync Conflict**—never `song`, `soft_delete`, `peer`, or `client`).
- **Cross-OS Filesystem Safety**: Deterministic NFC normalization, Windows/Android forbidden-character replacement, Windows reserved-name prefixing, 64-byte **Playlist** / 180-byte **Canonical Filename** UTF-8 caps, ` (2)` case-collision disambiguation synced back to Linux, atomic `.lomus/tmp/` tag writes verified by stream hash, `.part` HTTP `Range` downloads, and 3-attempt retry + `pending_fs_ops` deferral on player locks.
- **$0/Month Infrastructure Envelope**: Neon Free Postgres (0.5 GB—metadata and `Cover Art` SHA-256 hashes only, never audio/image bytes), Koyeb Free (512 MB RAM, 100 GB egress—never proxy blobs), Cloudflare R2 Free (10 GB transient staging with ack-gated deletion and LRU/TTL guard).
- **Core Purity & UI Craft**: `lomus-core` owns domain, sync, audio, and P2P logic free of OS UI/server crates; UI surfaces must satisfy `Operate`-mode standards, `tui-design`/`ratatui-tui`, `mobile-android-design`/`edge-to-edge`/`android-jetpack-compose`, and `impeccable` `critique`, `audit`, `harden`, and `polish` gates.

### Explicitly Out of Scope (Lomus v1)

- Built-in audio playback (delegated strictly to Audacious and PowerAmp)
- Google Sheets mirror or separate web dashboard
- `.m3u8` playlist export (external players read flat **Playlist** folders directly)
- Per-**Device** selective **Playlist** subscriptions (all 3 **Devices** mirror the full **Playlist** set)
- Automated MusicBrainz / AcoustID tag enrichment
- Permanent cloud audio locker or over-the-air multi-GB initial seeding
- Multi-user / SaaS accounts
- Google Play Store distribution or Storage Access Framework (`DocumentFile`) adapter (v1 ships as a sideloaded personal APK with `MANAGE_EXTERNAL_STORAGE` behind `LibraryStorage`)

## Brand Commitments

- **Product Name**: **Lomus**
- **Copy Voice**: Crisp, direct, technical-utility **Operate**-mode language using `GLOSSARY.md` terms accurately and consistently across CLI, Desktop TUI, and Android.
- **Visual Assets**: No existing logo, icon, or wordmark assets are committed yet; future surface work must keep claims grounded in verified project state without fabricating assets or metrics.

## Evidence on Hand

- **Authoritative Domain & Architecture Docs**: `GLOSSARY.md`, `CODING_STANDARDS.md`, `docs/adr/0001`–`0010`, and GitHub Issue `#14` (`Lomus v1 Implementation Specification`).
- **Existing Codebase**:
  - `crates/lomus-core/`: Domain/sanitization, audio-stream hashing & `lofty`/`metaflac` tagging, SQLite `rusqlite` store/migrations, 5-phase sync engine, LAN P2P HTTPS/mDNS transport, and real FLAC/WAV/MP3/Opus/AAC/ALAC/OGG test fixtures (`crates/lomus-core/tests/fixtures/`).
  - `crates/lomus-server/`: Postgres migrations (`migrations/`) and `axum` control plane (`src/routes/`).
  - `crates/lomus-cli/`: CLI subcommand entrypoint (`src/`).
- **Absences**: No `DESIGN.md`, rendered UI comps, `ratatui` TUI views, Android Kotlin/Gradle codebase, or brand graphic assets exist yet.

## Product Principles

1. **Equal Curation Parity Across All Three Devices**: Linux PC, Windows laptop, and Android phone are equally capable workbenches for **Playlist** management, metadata/`Rating`/`Notes` editing, and **Hygiene** resolution, adapted cleanly to keyboard-driven TUI and touch-driven Material 3 ergonomics.
2. **Trigger-First Sovereignty & Zero Idle Waste**: Sync and LAN serving run only on explicit owner action with transparent **Sync Mode** control, zero 24/7 background daemons, and transient cloud staging that cleans up on delivery.
3. **Non-Blocking Safety & Reversible Recovery**: Concurrent edits (`lww_collision`, `initial_divergence`), player file locks (`pending_fs_ops`), and deletions (**Tombstones** backed by 30-day `.lomus/trash/`) never stall a sync session or silently lose audio or metadata.
4. **Bit-Exact Track Identity, Thin Metadata Sync**: **Track** identity stays bound to `(codec, stream_hash)` across tag edits and **Playlist Membership** changes, while flat **Playlist** folders keep Audacious and PowerAmp working offline without proprietary exports.
5. **Operate-Mode Precision Over Decorative Chrome**: Every screen prioritizes dense scannability, honest fleet/transfer/error states, strict modal safety, and zero generic filler UI.

## Accessibility & Inclusion

- **Library Scale**: Designed around a personal library baseline of **1,000–5,000 Tracks**, ensuring instant local filtering, scanning, and batch selection remain responsive on both desktop terminals and mobile hardware.
- **Language & Script Support**: English UI copy with full Unicode support for international **Track** metadata, **Playlist** names, and **Canonical Filenames** (NFC-normalized and grapheme-safe truncated in TUI layouts).
- **Desktop TUI Accessibility & Terminal Safety**:
  - Honor `NO_COLOR` and preserve the user's terminal background through semantic color slots.
  - Pair status colors with monochrome-safe symbols and focus indicators so state is never communicated by color alone.
  - Enforce strict modal input isolation so printable keys typed in search/filter/editor fields never fire global shortcuts (`q`, `j`, `/`, `s`).
- **Android Companion Accessibility**:
  - Meet Material 3 `>=48×48 dp` minimum touch targets with `>=8 dp` spacing.
  - Use `sp` typography units honoring system font scaling (verified at `1.3x+` without clipped labels).
  - Provide complete TalkBack content descriptions/semantic roles, respect the system Remove Animations preference, support Dynamic Color (Android 12+) with accessible light and dark themes, and honor edge-to-edge system bar / IME insets and predictive Back navigation.
