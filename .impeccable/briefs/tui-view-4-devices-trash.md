# Surface Brief: View 4 — Devices & Trash

- **Target:** `lomus tui` View `4` (`Devices & Trash`) — #42
- **Mode:** `Operate`
- **Breakpoints:** `Wide` (`>=120`: left Devices & Seed Reconcile + right QR/Confirm & Trash split), `Medium` (`80–119`: stacked/2-pane with modal QR/confirm), `Narrow` (`<80`: single-pane vertical sections via `Tab` / `[` `]`)

## Purpose & Job

Own **Device** lifecycle and local safety recovery in one place: minting single-use terminal QR pairing codes, revoking wiped/replaced **Devices** so R2 and **Tombstone** cleanup never stall, running USB/SSD bulk-copy **Seed Reconciliation** behind an explicit pre-mutation confirmation summary, and managing 30-day `<Library Root>/.lomus/trash/` recovery.

## Sections, Interaction & Safety Flows

1. **Paired Devices & QR Onboarding**:
   - **Device Roster**: Lists paired **Devices** (`name`, `platform`, `tls_fingerprint` short hash, `last_sync_at`, active/current marker).
   - **Pair New Device (`p`)**: Calls `POST /devices/pairing-codes` and renders a centered modal (or right-hand pairing card on `Wide`) containing:
     - UTF-8 half-block (`▀`, `▄`, `█`, ` `) terminal QR code (with quiet-zone margin) encoding server URL + single-use pairing token.
     - Plaintext fallback beside/below QR (`Server URL`, `Code: XXXX-XXXX`, `Expires in 04:59` live countdown) for headless/SSH copy-paste or Android manual entry.
   - **Revoke Device (`x`)**: Opens a centered destructive confirmation dialog naming the exact **Device**, warning that its bearer token is invalidated and its `device_sync_state` + pending `blob_deliveries` rows are removed so **R2** and **Tombstone** GC stay unblocked. Default focus sits on `[Cancel]`.
2. **USB/SSD Seed Reconciliation (`R`)**:
   - Action button/key `R` (`Reconcile Library Root`) runs local stream-hashing against the pulled **Catalog** snapshot non-blockingly (`◐ Scanning & matching local files against Catalog…`).
   - **Mandatory Pre-Mutation Confirmation Summary**: Before moving, renaming, or re-tagging a single file on disk, presents a crisp numeric & sample breakdown:
     - `Matched Tracks (zero network download): N`
     - `Playlist Membership / Canonical Filename / tag alignments: N`
     - `Tombstoned files moved to .lomus/trash/ (30-day safe): N`
     - `Unknown files left untouched: N`
   - Requires explicit `[Apply Reconciliation]` confirmation (default focus `[Cancel]` when **Tombstone** moves > 0, or explicit `[Confirm]` / `[Esc]` cancel).
3. **30-Day `.lomus/trash/` Recovery (shared state with View `3`)**:
   - Lists `<Library Root>/.lomus/trash/` **Tombstones**: **Canonical Filename** (middle-ellipsized), original **Playlist(s)**, `deleted_at`, days remaining until automatic 30-day purge (`14d left`), and byte size.
   - Actions:
     - `[r] Restore to Playlist(s)`: Restores the audio file back into its recorded **Playlist(s)** (or lets the owner pick target **Playlist(s)** if original was deleted) and clears/resurrects the **Catalog** **Tombstone** safely.
     - `[D] Purge Now`: Destructive confirmation modal (`"Permanently delete <Canonical Filename> (<size>)? This cannot be undone."`, default `[Cancel]`).
4. **Empty / Error States**:
   - Empty Trash: `"○ .lomus/trash/ is empty (deleted Tracks are retained here for 30 days)."`
   - Pairing error (server unreachable): `"✗ Could not mint pairing code — check lomus-server connectivity in [2] Sync."`

## Direction contract

- **THESIS:** Pair low-friction terminal QR onboarding and **Device** revocation with non-destructive pre-mutation confirmation gates for USB/SSD **Seed Reconciliation** and 30-day `.lomus/trash/` recovery, refusing blind disk mutations or silent permanent deletes.
- **OWN-WORLD:** Archival Liner Notes on `Color::Reset` canvas; half-block monochrome QR matrix (`▀▄█`) alongside tabular pairing codes, `status-error` (`✗`) destructive confirmation sheets defaulting to `[Cancel]`, and `┏━┓` heavy focus borders.
- **STORY:** The owner presses `p` to scan a QR code from their Android phone, revokes an old laptop cleanly with `x`, verifies exact matched/tombstoned counts before applying a USB seed reconciliation, and restores or purges trashed **Tracks** with confidence.
- **FIRST VIEWPORT:** Left/Top: Paired **Devices** roster + `[Pair New Device (p)]` + `[Revoke (x)]` + `[Seed Reconcile (R)]`; Right/Bottom: `.lomus/trash/` 30-day recovery table (`Canonical Filename`, `Original Playlist`, `Expires`, `Size`) with `[Restore (r)]` and `[Purge (D)]`.
- **FORM:** Split Administration & Recovery Workbench with Gated Confirmation Sheets (Position 1 for Device & Trash management). `seed: none (unavailable)`.
- **FINISH:** unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance
