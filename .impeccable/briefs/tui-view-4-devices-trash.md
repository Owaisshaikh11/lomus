# Surface Brief: View 4 — Devices & Trash

- **Target:** `lomus tui` View `4` (`Devices & Trash`) — #42
- **Mode:** `Operate`
- **Breakpoints:** Inherits `Wide` (2-pane split), `Medium` (stacked/2-pane + modal QR/Confirm), and `Narrow` (single-pane with `Tab` / `[` `]`) from [DESIGN.md](../../DESIGN.md)

## Scope & Job

Manage paired **Device** lifecycles (terminal QR pairing, revocation), USB/SSD **Seed Reconciliation** behind an explicit pre-mutation confirmation gate, and 30-day `<Library Root>/.lomus/trash/` **Tombstone** recovery.

## Sections, Safety Flows & States

1. **Paired Devices & QR Onboarding**:
   - Lists paired **Devices** (`name`, `platform`, `tls_fingerprint` / `tls_cert_fingerprint` prefix, `last_sync_at`, current-device badge).
   - **`[p] Pair New Device`**: Mints a single-use pairing code and opens a modal/card showing a UTF-8 half-block (`▀▄█ `) QR code with quiet zone alongside copyable `Server URL`, one-time token, and live expiry countdown.
   - **`[x] Revoke Device`**: Opens a destructive confirmation modal (default `[Cancel]`) naming the exact **Device** and noting token invalidation plus `device_sync_state` / `blob_deliveries` cleanup so R2 and **Tombstone** GC never stall.
2. **USB/SSD Seed Reconciliation (`R`)**:
   - Triggers non-blocking local stream-hashing (`◐ Scanning & matching Library Root against Catalog…`) and halts before any disk mutation at a **Pre-Mutation Confirmation Summary**:
     - `Matched Tracks (zero download): N`
     - `Playlist Membership / Canonical Filename / tag alignments: N`
     - `Tombstoned files moved to .lomus/trash/ (30-day safe): N`
     - `Unknown files left untouched: N`
   - Requires explicit `[Apply Reconciliation]` or `[Cancel]` (default `[Cancel]` whenever **Tombstone** moves > 0).
3. **30-Day `.lomus/trash/` Recovery (shared component with View `3`)**:
   - Lists **Canonical Filename**, original **Playlist(s)**, `deleted_at`, days remaining before 30-day purge, and byte size.
   - `[r] Restore to Playlist(s)` restores the file and clears/resurrects the **Tombstone** (prompting for target **Playlist** if the original no longer exists); `[D] Purge Now` requires explicit confirmation (`[Cancel]` default).
4. **Empty / Loading / Error States**:
   - *Empty*: `"○ .lomus/trash/ is empty (deleted Tracks remain recoverable for 30 days)."` / `"No remote Devices paired yet — press p to pair."`
   - *Loading*: `◐ Minting pairing code…`, `◐ Hashing Library Root for Seed Reconciliation…`, or `◐ Restoring Track…` with responsive `Esc` cancel on pending confirmations.
   - *Error*: Inline recoverable alerts naming the failure for pairing mint timeout/offline server, **Device** revocation rejection, Seed Reconciliation read/permission error, or Trash restore/purge lock (`pending_fs_ops` deferral or OS error) without discarding roster state.

## Direction contract

- **THESIS:** Gate every destructive **Device** revocation, USB **Seed Reconciliation** disk rewrite, and Trash purge behind explicit counts and target confirmations while keeping QR pairing copy-pasteable over SSH.
- **OWN-WORLD:** Archival Liner Notes (`DESIGN.md` tokens, half-block monochrome QR matrix, `status-error` confirmation sheets defaulting to `[Cancel]`, heavy active focus border).
- **STORY:** The owner hits `p` to scan a QR code on Android, revokes an old laptop safely with `x`, verifies exact matched and tombstoned counts before applying USB seed reconciliation, and restores or purges `.lomus/trash/` entries cleanly.
- **FIRST VIEWPORT:** Left/Top: Paired **Devices** roster + `[Pair New Device (p)]` + `[Revoke (x)]` + `[Seed Reconcile (R)]`; Right/Bottom: `.lomus/trash/` recovery table (`Canonical Filename`, `Playlist`, `Expires`, `Size`) with `[Restore (r)]` and `[Purge (D)]`.
- **FORM:** Split Administration & Recovery Workbench with Gated Confirmation Sheets (Position 1 for Device & Trash management). `seed: none (unavailable)`.
- **FINISH:** unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance (no raster assets in Desktop TUI)
