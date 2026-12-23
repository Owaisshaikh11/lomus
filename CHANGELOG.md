# Changelog

All notable changes to Lomus will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0] - 2026-12-23

Initial public release of Lomus — a local-first, offline multi-device music library manager and sync tool.

### Added
- **Desktop TUI** — Full interactive terminal UI (`lomus` / `lomus tui`) with first-run welcome & onboarding, help overlay, and four focused views:
  - **Library:** Playlist browser, track list with search & batch selection, grouped track metadata editor, cover art picker, and external player/file handoffs.
  - **Sync & LAN Serve:** Fleet health overview, per-device sync status, sync mode selector, live transfer progress, and LAN P2P serving toggle.
  - **Hygiene:** Sync conflict resolution, near-duplicate detection & safe consolidation, tiered missing-tag audits, and trash management.
  - **Devices & Trash:** QR/text device pairing, device revocation, seed reconciliation confirmation, and `.lomus/trash/` inspection & restore.
- **Multi-Device Library Sync** — Multi-format audio track identity and atomic metadata syncing across devices, with three sync modes (`auto`, `local-only`, and `cloud-only`).
- **Direct LAN P2P & Cloud Staging** — Direct LAN peer transfer with mDNS discovery, plus Cloudflare R2 presigned staging with automatic cleanup after delivery.
- **USB/SSD Seed Reconciliation** — Reconcile pre-seeded local audio libraries against the catalog without redundant audio downloads.
- **Conflict Handling & Deletion Safety** — Last-write-wins field merging with clock-skew clamping, edit-wins-over-delete resurrection, `.lomus/trash/` quarantine with 30-day purge & reversible restore, and snapshot fallback for out-of-date devices.
- **On-Demand Cover Art** — Tracks-first downloads with on-demand cover art caching and conflict-safe art retention.
- **Device Security & Pairing** — OS-secure credential storage, short-lived QR/text pairing codes, TLS rotation, and device revocation.
- **Installers & Self-Updater** — Non-interactive user-space installers (`install.sh` for Linux, `install.ps1` for Windows) with SHA-256 verification and the `lomus update` command (with `--check`, `--json`, and package-manager guards).
- **Server Deployment Readiness** — `/healthz` endpoint, `PORT` configuration, and graceful shutdown for self-hosted and PaaS deployments.

### Changed
- **Sync Summaries & UI Copy** — Replaced raw mutation counts with human-readable sync summaries and plain-language status messages across the TUI.

### Fixed
- **OS Keyring Storage** — Base64url-encoded keyring secrets to prevent INI format corruption.
- **Hygiene & Conflict Reliability** — Filtered ignored duplicate entries against active tracks, hardened scanner rename locks and trash safety, and fixed no-op sync batch sequence reporting.
- **Transfer & Recovery Hardening** — Improved outbox recovery, R2 path-style compatibility, cover art live-reference protection, and delta materialization reliability.


