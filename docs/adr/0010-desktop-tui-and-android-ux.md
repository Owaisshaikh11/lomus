# Desktop TUI and Android Playlist Browser UX

Lomus v1 delivers two **Operate**-mode, craft-first interfaces—a keyboard-driven **`ratatui` Desktop TUI** (Linux/Windows) and a **Material 3 Jetpack Compose Android app**—built around the owner's repeated workflows (trigger-first sync, fleet health visibility, **Playlist** browsing, metadata/`Rating`/`Notes` editing, and library hygiene) while leaving audio playback to Audacious and PowerAmp.

1. **Unified Fleet Health & Sync Dashboard (**Sync & Status**)**:
   - **Android** opens on **Sync & Status** (phone-first control hub); **Desktop TUI** opens on **Library** with a persistent top status bar and one-key jump (`2`) to **Sync & Status**.
   - **Sync & Status** presents: (a) an overall health banner (*all in sync* vs. *N issues / Device behind*), (b) per-**Device** fleet cards (Linux PC, Windows laptop, Android phone) showing last sync time, **Catalog** `seq` lag, pending `blob_deliveries`, and live LAN reachability, (c) a first-class **Sync Mode** selector (**Auto**, **Local-Only**, **Cloud-Only**) beside **Sync Now** and an explicit **"Serve on LAN"** toggle (backed by Android's `dataSync` `ForegroundService` so the phone can serve screen-locked), and (d) direct jump links to **Sync Conflicts**, **Duplicates**, **Missing Tags**, and non-blocking `pending_fs_ops` file-lock deferrals.
2. **Top-Level Navigation & Information Architecture**:
   - **Android**: 4-tab Material 3 `NavigationBar` (**Sync & Status**, **Library**, **Hygiene** with combined badge count, **Settings / Devices**), adapting to `NavigationRail` + list-detail panes on expanded `WindowSizeClass` screens, with edge-to-edge insets, Dynamic Color (Android 12+), and 48dp minimum touch targets.
   - **Desktop TUI**: Persistent top status bar + footer key hints with numbered view tabs (`1` Library, `2` Sync & LAN Serve, `3` Hygiene, `4` Devices & Trash) and a `?` help overlay.
3. **Library Browser, Metadata Editor & External Player Handoff**:
   - Both interfaces expose physical **Playlist** folders plus a virtual **"All Tracks"** view (deduplicated by **Track** identity with **Playlist Membership** badges), live search/filter, and multi-select batch operations (`Space` in TUI, long-press on Android) for **Playlist Membership** changes and batch tag edits.
   - **Track** detail/editor groups **Playlist Memberships** (multi-select checkboxes), **Catalog**-only personal fields (`Rating` 1–5 stars, `Notes`, read-only `Date Added`), and embedded tags (`Title`, `Artist`, `Album`, `Genre`, `Year`, **Canonical Filename**, and `Cover Art`—rendered as a thumbnail with photo picker on Android, and as dimensions/format/size metadata in TUI to avoid fragile terminal image protocols), plus an **"Open in External Player"** / **"Show in Folder"** handoff.
4. **Hygiene Hub & Trash Recovery**:
   - **Hygiene** unifies **Conflicts** (`lww_collision` and `initial_divergence` with **Accept Winner** / **Revert to Overwritten Value** and side-by-side `Cover Art` comparison on Android), **Duplicates** (side-by-side codec/bitrate/size/**Playlist** count with **"Consolidate & Keep Selected"** and **"Not a Duplicate"**), **Missing Tags** (tiered **Missing Core Tags** / **Incomplete Metadata** jumping straight to the **Track** editor), and 30-day `.lomus/trash/` **Trash** recovery (**Restore to Playlist(s)** / **Purge Now**).
5. **TUI Ergonomics & Terminal Safety**:
   - Responsive breakpoints: Wide (`>= 120 cols`) 3-pane (**Playlists** | **Tracks** | **Track** inspector), Medium (`80–119 cols`) 2-pane with modal inspector, Narrow (`< 80 cols`) single-pane with `Tab` switching.
   - Respect `NO_COLOR` and user terminal backgrounds with semantic color slots, monochrome-safe focus markers, grapheme-safe truncation for **Canonical Filenames**, and strict modal input isolation so printable keys in filters/editors never fire global shortcuts (`q`, `j`, `/`, `s`).

## Considered Options

- **Separate Devices tab instead of unified Sync & Status dashboard**: Splits fleet lag, pending deliveries, and sync controls across two screens, hiding whether all 3 **Devices** are actually healthy at a glance.
- **Physical Playlist folders only (no virtual "All Tracks" or batch editing)**: Forces manual per-**Playlist** hunting when a **Track** belongs to multiple **Playlists** or needs bulk tag/membership updates.
- **Terminal image protocols (Sixel/Kitty) for TUI Cover Art**: Adds visual flair on select terminals, but breaks across Windows Terminal/SSH/multiplexers and distracts from fast keyboard scanning.

## Consequences

- Implementation of both UIs must follow `impeccable` (**Operate**-mode craft, clear visual hierarchy, intentional typography/spacing, honest empty/loading/error states, zero generic AI-slop chrome), `mobile-android-design` + `edge-to-edge` on Android, and `tui-design` on Desktop.
- `lomus-core` / `lomus-server` APIs must expose per-**Device** `last_pulled_seq` and pending `blob_deliveries` counts so **Sync & Status** can render real-time fleet health.
