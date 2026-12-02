# Product Requirements Document (PRD): Lomus *(Local Music Sync)*

**Project Name:** Lomus *(Working Title — derived from **Lo**cal **Mu**sic **S**ync)*  
**Author & Owner:** Owais Shaikh  
**Document Version:** 2.0 (Comprehensive Author & Engineering Spec)  
**Target Audience:** AI Coding Agents, Open-Source Contributors, and Technical Reviewers  
**Status:** Open-Source Production Blueprint  

---

## 1. Purpose & Executive Overview

I am building **Lomus**, a production-grade, open-source **personal offline music library management and synchronization platform**.

While I am designing Lomus primarily to solve my own multi-device music management problem, I want it engineered to the standards of a **real production application**—cleanly architected, strongly typed, well-tested, and well-documented so it also stands as a flagship open-source project on my engineering resume.

Lomus is **not** a music player and **not** a permanent cloud storage locker. Instead, it acts as the **central metadata brain and lossless sync orchestrator** for an offline music collection spread across multiple personal devices—currently a **Linux Desktop PC**, a **Windows Laptop**, and an **Android Phone**, all connected over my private **Tailscale** mesh network.

---

## 2. My Core Problem (Why I Am Building This)

I maintain an offline, audiophile-grade music collection (**~15.26 GB across 594 tracks**, ~99% lossless FLAC including 24-bit/96kHz Hi-Res masters) organized into local playlist directories (`Bollywood stuff`, `Next Shuffle`, and `Rock and Metal`). Playback is already solved by dedicated local players I prefer—**PowerAmp** on Android and **Audacious** on desktop. I also maintain a structured **Google Sheets** workbook (`Summary Dashboard`, per-playlist tabs, and `Duplicates & Audit`) for housekeeping and visibility.

Today, managing this library across devices is painful for five specific reasons:

1. **Manual Multi-Device File Shuffling:** I add only a couple of songs per week, yet every time I download a track on my phone or PC, I have to manually transfer the file to my other two devices and drop it into the right playlist folder.
2. **Manual Database & Spreadsheet Updates:** Every addition, deletion, or reorganization requires updating my catalog and Google Sheets separately by hand.
3. **Permanent Cloud Storage Is Impractical:** At 15+ GB and growing, storing the entire lossless library permanently in the cloud is expensive, slow, and defeats the purpose of keeping local offline copies on devices that already have storage.
4. **Devices Are Rarely Online Together:** When I download a track (e.g., *Blank Space*) on my phone, my PC and laptop are often powered off—or vice versa. A pure "everyone must be online at once" sync fails in daily life, yet I also do **not** want a 24/7 background daemon draining phone battery or desktop resources.
5. **Library Hygiene & Cross-OS Friction:** A full audit of my existing collection uncovered **16 cross-playlist overlaps**, **7 intra-folder duplicates** (including identical songs at mismatched qualities, e.g., 24-bit/96kHz vs. 16-bit/44.1kHz), **499 tracks missing `Genre`**, **91 missing `ISRC`**, untagged files, and Windows/Linux filename incompatibilities (`?`, `:`, `/`, case-sensitivity).

**What success looks like to me:**  
I open Lomus on my PC, laptop, or phone, tap **+ Add** (or run a CLI/TUI command), pick a song from Downloads, choose its playlist, and tap **Sync**. The exact, bit-for-bit identical audio file ends up in the right folder on all my devices—at maximum speed with zero quality degradation—while my hosted database, in-app dashboard, and Google Sheets housekeeping mirror stay 100% accurate automatically.

---

## 3. Product Philosophy & Explicit Non-Goals

### Core Design Principles
- **Zero Quality Degradation:** Every transfer must be **byte-for-byte identical** to the source file. No re-encoding, no bitrate downsampling, and no lossy compression.
- **Maximum Transfer Speed:** Prioritize direct peer-to-peer local/Tailscale transfers, multi-stream concurrency, single-pass hashing, and avoiding full-file re-transfers when only metadata tags change.
- **Trigger-First (No 24/7 Background Drain):** Since I only add a few songs per week, clients sync cleanly when triggered by me rather than running heavy 24/7 background daemons.
- **Strong Central Backend, Thin Control Plane:** The hosted backend must be rock-solid, transactional, and authoritative for library state and sync coordination—while **never** proxying multi-megabyte audio streams through itself.
- **Zero-Cost Infrastructure ($0/month):** Hosting, database, and temporary staging must operate entirely within reliable free tiers.
- **Bring Your Own Player:** Folders remain clean, standard filesystem directories so **PowerAmp** and **Audacious** work without proprietary wrappers.

### Explicit Non-Goals
- **Not a Media Player:** No audio playback engine, equalizer, visualizer, or lyrics UI.
- **Not a Permanent Cloud Music Locker:** Never stores the full multi-GB library permanently online.
- **Not a Bulk Multi-GB Initial Seeding Tool:** Copying an initial 15+ GB library (or huge multi-GB playlists) onto a brand-new device is done manually via wired transfer (USB/SSD); Lomus is built to immediately recognize manually copied files and handle playlists + incremental syncs cleanly.
- **Not a Downloader / Scraper:** Only manages local files I already possess.

---

## 4. Transfer Architecture & Strategy (By Scenario)

Because speed, zero quality loss, and $0 infrastructure are top priorities, Lomus must support **three complementary transfer paths** depending on the situation:

| Scenario | Preferred Transfer Method | Why & Expected Behavior |
| :--- | :--- | :--- |
| **1. Online Devices on Private Mesh** *(Weekly Additions)* | **Direct Peer-to-Peer (P2P) over Tailscale** | Fastest possible wireless/LAN speed directly between `PC ↔ Laptop ↔ Phone` using Tailscale IPs with short-lived signed transfer tokens. Zero cloud bandwidth used. |
| **2. Target Device Is Offline** *(Weekly Additions)* | **Transient Online Pending Cache** *(Google Drive `_lomus_cache`)* | If an `Active` device is offline when I click Sync, *only* the newly added track(s) are uploaded directly by the client to a hidden folder on my free 15 GB Google Drive. Deleted automatically once all `Active` devices ACK (or after a 14-day max cap). |
| **3. Huge Multi-GB Playlists / New Device Bootstrap** | **Wired / Manual Copy-Paste + Instant DB Reconciliation** | For transferring GBs at once (or setting up a new device), I prefer wired USB/SSD copy-paste for maximum speed. Lomus scans the copied folder, matches existing tracks by cryptographic content hash, and reconciles them into the DB with **zero redundant network transfers**. |

### Critical Transfer & Cache Guarantees
- **Direct Client-to-Cache Uploads:** Clients upload/download pending cache files directly to/from Google Drive using backend-issued scoped upload/download handles—the hosted backend never buffers or proxies 50–100 MB FLAC files.
- **Manual Cache Purge:** From any device, I can view all files currently sitting in the online pending cache and click **Clear / Purge Cache** to delete them immediately and free online space.
- **P2P Recovery After Cache Purge:** If an online cached file is purged or expires before an outdated device syncs, the track remains safely in the central database marked `cache_purged (P2P available)`. The outdated device still sees what it is missing and can automatically—or manually via **Pull from Latest Device**—pull the exact file over Tailscale P2P from whichever online peer (`PC`, `Laptop`, or `Phone`) holds the latest copy (auto-selecting the fastest peer by default, or letting me pick one manually).
- **Audio vs. Tag Separation (Bandwidth Optimization):** Separate `audio_hash` (e.g., FLAC `STREAMINFO` PCM MD5) from `tag_hash`. If I fix missing `Genre` or `ISRC` tags on a 90 MB Hi-Res FLAC, devices that already have matching `audio_hash` patch the tags locally instead of re-transferring 90 MB of audio.
- **Cross-Playlist Overlap Reuse:** If I add an existing song to a second playlist, peers that already hold `file_hash` in another playlist copy (or optionally hardlink on desktop) the local file in milliseconds instead of re-downloading it.
- **Resumable & Atomic Transfers:** Transfers stream to temporary `.part` files using HTTP `Range` resume support, verify cryptographic hash integrity, and atomically rename into the playlist directory.

---

## 5. Proposed Tech Stack *(Non-Final Baseline)*

> **Note for AI Agents & Contributors:** The stack below represents my **current proposed direction**, chosen for performance, cross-platform reach, single-binary simplicity, and resume/production value. Clean interfaces should be maintained so individual components (e.g., storage provider, database driver, or mobile UI) remain swappable if a better choice emerges during design.

### 5.1 Backend & Control Plane *(Core Priority — Must Be Strong)*
- **Language & Runtime:** **Go** (1.22+ standard library `net/http` or `chi`) — chosen for low memory footprint (~15–30 MB RAM on free tiers), strong concurrency, clean error handling, and rock-solid stability.
- **API Contract:** **OpenAPI 3.1** specification (`api/openapi.yaml`) as the single source of truth, generating typed server interfaces and client DTOs.
- **Database:** **SQLite (WAL mode via `modernc.org/sqlite` or Turso/libSQL)** or **PostgreSQL (`pgx` + `sqlc` on Neon Free Tier)** — enforced with type-safe queries (`sqlc`), versioned migrations, and strict transactional integrity.
- **External Integrations (Behind Clean Interfaces):**
  - `CacheStorageProvider`: Google Drive OAuth2 (`drive.file` scope) for `_lomus_cache` transient staging (swappable with S3/Cloudflare R2).
  - `HousekeepingMirror`: Google Sheets API (`spreadsheets` scope) for async, coalesced one-way mirroring to my Google Sheets workbook.
- **Free Hosting Target ($0/month):**
  - **Primary option:** **Oracle Cloud Always Free VM** (always-on, zero cold starts, joined directly to my Tailscale network).
  - **Zero-card fallback:** **Render / Koyeb Free Web Service** + **Neon (Free Postgres)** or **Turso (Free libSQL)**, using a lightweight client pre-warm `/healthz` ping on app launch to eliminate perceived cold starts.

### 5.2 Desktop CLI & TUI *(Linux PC + Windows Laptop)*
- **Stack:** **Go** (`cobra` for CLI + `Charmbracelet Bubble Tea` / `Lip Gloss` for interactive TUI).
- **Why:** Compiles to a single zero-CGO static binary for both **Linux** and **Windows** (`GOOS=windows`), handles native tag parsing directly (`dhowden/tag` + FLAC `STREAMINFO` MD5 reader, avoiding slow `ffprobe` subprocess loops), and invokes native OS file dialogs (`zenity`/Portal on Linux, Explorer picker on Windows) with a TUI path fallback.
- **Role:** Runs interactive dashboard/browser/audit UI, acts as an on-demand Tailscale HTTP blob server during active sync sessions, and protects against Windows filename restrictions and Audacious file locks.

### 5.3 Mobile Companion App *(Android — Paired with PowerAmp)*
- **Stack:** **Native Kotlin + Jetpack Compose** (with `OkHttp` + embedded `Ktor` local blob server active only during sync, and `jaudiotagger` or `gomobile`-compiled Go core for shared hashing/tag logic). *(Flutter remains a secondary fallback only if iOS support becomes required later.)*
- **Why Native Android:** Direct `MANAGE_EXTERNAL_STORAGE` folder access, reliable Android **Foreground Service** so large Hi-Res transfers don't die when the screen locks, and `MediaScannerConnection.scanFile()` integration so **PowerAmp** indexes newly synced tracks instantly.

---

## 6. Core Functional Requirements

### 6.1 Hosted Library Brain & In-App Dashboard
The hosted backend is the **master source of truth** for the entire catalog (tracks, playlists, device states, audit flags, and personal `Rating` / `Notes`). Both the Desktop TUI and Android app must display:
- **Library Dashboard:** Total tracks, total GB, total listening hours, Hi-Res track count, format breakdown, and metadata gap counts (missing `Genre`, `ISRC`, untagged files).
- **Device Sync Health:** Live reachability (online/offline over Tailscale), device role, subscribed playlists, last-synced timestamp, and pending delta count for every enrolled device.
- **Pending Cache Monitor:** List of files currently in `_lomus_cache`, total cache size, and which `Active` devices have/haven't confirmed receipt.
- **Catalog Browser & Annotations:** Search, sort, and filter tracks by playlist, quality, or flag; edit `Rating` and `Notes` directly inside the app.

### 6.2 "+ Add Track" Ingest Workflow
- Clicking **+ Add** opens the native OS file/media picker (Linux, Windows, Android; single or multi-select).
- Prompts for target playlist (or allows creating a new playlist inline).
- **Moves** selected file(s) from Downloads into `<library_root>/<Playlist>/` by default (with an explicit **Copy** toggle).
- Sanitizes filenames to be 100% compatible across Linux, Windows, and Android (no `? : * " < > |`, no case-only collisions).
- Reads tags + hashes in a single pass, warns (non-blocking) if a duplicate exists in the same or another playlist, flags missing tags, refreshes PowerAmp on Android, registers the track in the central DB, and initiates sync.

### 6.3 Multi-Device Lifecycle & Enrollment
- **Add Device (`+ Add Device`):** Generates a short-lived one-time pairing code / QR code from an existing device. The new device enrolls, sets a nickname (`PC`, `Laptop`, `Phone`, `Tablet`), points to its local music folder, and immediately reconciles manually copied files without re-transferring existing tracks.
- **Playlist Subscriptions per Device:** Configure each device to sync **All Playlists** or **Selected Playlists Only** (for lower-storage devices).
- **Device Roles & Retention:**
  - `Active`: Primary devices; the Online Pending Cache waits for all `Active` devices to ACK before auto-deleting staged songs.
  - `Secondary`: On-demand devices; do not block Online Pending Cache cleanup, catching up via Direct Tailscale P2P when online with an `Active` peer.
  - `Retired`: Decommissioned devices; immediately cleared from pending ACKs.
  - **Max Cache Retention (14 days default):** Unclaimed staged songs expire from Google Drive after 14 days and transition cleanly to `cache_purged (P2P available)`.

### 6.4 Playlist Lifecycle Management
- **Create Playlist:** Creates the folder across all `All Playlists` devices, registers it in the central DB, and adds a corresponding tab in Google Sheets.
- **Rename Playlist:** Atomically renames the playlist in the central DB, renames local folders across subscribed devices, and renames the Google Sheets tab—with zero audio re-transfers.
- **Delete Playlist (Guarded):** Blocks deleting non-empty playlists unless the user explicitly chooses to move all tracks to another playlist or move them to the 30-day Trash.

### 6.5 Safe Deletions, Duplicates & Google Sheets Mirror
- **Tombstone Deletions & 30-Day Trash:** Deleting a track records an explicit tombstone in the central DB and moves the local file to `.lomus-trash/` (auto-purged after 30 days). Offline devices never erase newly added tracks or resurrect deleted ones.
- **Quality-Aware Duplicate & Metadata Audit:** Flags bit-identical duplicates (via FLAC PCM MD5) and multi-quality versions (`24-bit/96kHz` vs. `16-bit/44.1kHz`) side by side, plus missing `Genre` / `ISRC` / untagged tracks, with safe cleanup actions.
- **Google Sheets Housekeeping Mirror:** One-way asynchronous mirror from the Platform DB to Google Sheets (`Summary Dashboard`, playlist tabs, `Duplicates & Audit`), coalescing batch changes so Sheets stays accurate without slowing down syncs.

---

## 7. Production & Open-Source Engineering Standards

Because I want Lomus built as a **resume-worthy, production-grade open-source project**, implementation must adhere to these engineering practices:

1. **Strong Backend Architecture:**
   - Clean separation between domain/sync engine, HTTP transport, persistence (`sqlc` + migrations), and external adapters (`DriveCache`, `SheetsMirror`).
   - Idempotent sync endpoints (`POST /v1/sync/plan`, `POST /v1/sync/ack`), delta-versioning (`since_version`), optimistic locking on track edits, and transactional state transitions.
2. **Security on a Private Mesh:**
   - Peer blob servers bind strictly to the Tailscale interface (`100.64.0.0/10`), never `0.0.0.0`.
   - Peer-to-peer downloads authenticate using short-lived, scope-limited HMAC tokens issued by the central backend.
   - Pairing uses one-time expiring tokens; device credentials are stored securely (OS keyring / Android Keystore).
3. **Reliability & Edge-Case Hardening:**
   - File-lock awareness (retry cleanly if Audacious or PowerAmp holds a file handle).
   - Graceful handling of partial transfers, network drops mid-FLAC, case-insensitive filesystems (Windows/Android vs. Linux), and clock skew (rely on monotonic server versions, never raw client wall clocks, for conflict ordering).
4. **Testing & CI Quality:**
   - Unit tests covering the sync-plan state machine, tombstone reconciliation, duplicate ranking, and cross-OS filename normalization.
   - Integration tests running full multi-device sync simulations (PC ↔ Laptop ↔ Phone, offline cache staging, manual purge + P2P fallback) against temporary directories and mock storage adapters.
   - Automated CI pipeline (linting, race-detector tests `go test -race`, cross-compilation checks for Linux, Windows, and Android).
5. **Observability & Developer Experience:**
   - Structured JSON logging on the backend, `/healthz` and `/readyz` endpoints, clear CLI exit codes, `--dry-run` support on destructive/sync commands, and thorough `README.md` + architecture docs for open-source contributors.

---

## 8. Phased Delivery Roadmap

- **Phase 1 — Rock-Solid Backend & Desktop MVP:** OpenAPI spec, Go backend (`sqlc` + migrations + sync state machine + tests), Google Sheets one-way mirror, and Desktop CLI/TUI (Linux & Windows) with `+ Add`, playlist/device management, audit view, and direct Tailscale P2P sync.
- **Phase 2 — Transient Cache & Android Companion:** Google Drive `_lomus_cache` direct client staging + 14-day retention + manual Purge & P2P recovery; Kotlin + Jetpack Compose Android app with QR pairing, native media picker, PowerAmp `MediaScanner` integration, and Foreground Service transfers.
- **Phase 3 — Hygiene Automation & Open-Source Polish:** Optional pre-sync metadata enrichment (MusicBrainz/AcoustID for missing `Genre`/`ISRC`), one-click duplicate quality cleanup, relative `.m3u8` export for Audacious/PowerAmp, and full contributor documentation + release binaries.

---

## 9. Success Criteria

1. **Speed & Zero Loss:** Adding and syncing a 50 MB Hi-Res FLAC over Tailscale P2P completes in seconds with **100% cryptographic bit-exact fidelity** and zero audio degradation.
2. **True $0/month Operation:** Runs permanently on free-tier infrastructure, with online pending cache trending back to **0 MB** after `Active` devices sync.
3. **Zero Manual Chores:** No manual USB copying for weekly additions, no manual Google Sheets edits, and instant wired bulk-copy recognition when onboarding new hardware.
4. **Production & Resume Quality:** Clean modular Go backend, full automated test suite passing with `-race`, deterministic sync state machine, and polished open-source documentation.

---

## 10. Openness to New Ideas & No-Fluff Improvements

**For AI Agents & Contributors Reading This Spec:**  
While this PRD defines my exact core problem and baseline architecture, **I am actively open to better technical approaches, workflow optimizations, and genuinely useful new features**—provided they align with the product philosophy and add **zero fluff**.

Any proposed change or new feature should pass four simple checks before being built:
1. **Solves the Core Problem Better:** Does it make syncing faster, safer, or simpler across my PC, laptop, and phone?
2. **Zero Bloat / Zero Scope Creep:** Does it respect the Non-Goals (no built-in media player, no permanent bulk cloud storage, no 24/7 battery-draining background services)?
3. **Preserves `$0/month` & Bit-Exact Fidelity:** Does it keep infrastructure free and audio 100% lossless?
4. **Production-Grade Quality:** Can it be implemented cleanly behind well-tested, maintainable interfaces?

*Examples of welcome no-fluff proposals include:* smarter delta protocols, faster native tag/hash pipelines, better Windows/Android edge-case protections, zero-config LAN/Tailscale discovery tricks, or pre-sync metadata hygiene helpers that save manual effort.
