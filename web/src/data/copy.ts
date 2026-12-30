/**
 * Locked flagship `/` copy deck (#158).
 * Strict rules: zero cloud-provider names, zero "$0" pricing claims, canonical GLOSSARY nouns.
 */
import { RELEASE } from './release';

export const BAND_INDEX = [
  { id: 'top', code: '01', label: 'TOP' },
  { id: 'how-it-works', code: '02', label: 'HOW' },
  { id: 'sync', code: '03', label: 'SYNC' },
  { id: 'tui', code: '04', label: 'TUI' },
  { id: 'install', code: '05', label: 'INST' },
  { id: 'faq', code: '06', label: 'FAQ' },
  { id: 'get-lomus', code: '07', label: 'GET' },
  { id: 'colophon', code: '08', label: 'COL' },
] as const;

export const HERO_COPY = {
  eyebrow: '01 · LOCAL-FIRST LIBRARY SYNC',
  h1: 'Your music, bit-exact across every device.',
  subhead:
    'Open-source, local-first music library sync for Linux and Windows. Identifies tracks by their audio, not their filenames.',
  primaryCta: { label: 'Install Lomus', href: '#install' },
  secondaryCta: { label: 'Read docs', href: '/docs/' },
  platformNote: 'Linux · Windows · Android planned',
  datumLeft: `${RELEASE.license} · ${RELEASE.version}`,
  figHead: 'FIG 01 · LIBRARY MATRIX',
  figSize: '6 × 3',
  figMeta: [
    { key: 'IDENTITY', value: 'FLAC MD5 / SHA-256' },
    { key: 'STORAGE', value: 'Local SQLite Catalog' },
    { key: 'UPDATES', value: 'Atomic .lomus/tmp/' },
  ],
} as const;

export const HOW_IT_WORKS_COPY = {
  eyebrow: '02 · MECHANICS',
  h2: 'How Lomus works',
  lead: 'Your music folder stays a normal folder on disk. Lomus keeps tags, playlists, and audio matching across devices.',
  cards: [
    {
      kicker: '01 · WHAT LOMUS SEES',
      title: 'Reads your Library Root',
      body: 'Finds audio files inside flat Playlist folders and reads embedded tags and cover art.',
      index: '01 / 04',
      tag: '01 SCAN',
    },
    {
      kicker: '02 · WHAT STAYS UNTOUCHED',
      title: 'Audio stays bit-exact',
      body: 'Tracks are matched by audio-stream fingerprints (FLAC MD5 or SHA-256), never transcoded or renamed by accident.',
      index: '02 / 04',
      tag: '02 AUDIO',
    },
    {
      kicker: '03 · WHAT CHANGES SAFELY',
      title: 'Safe file updates',
      body: 'Writes tags and cross-OS filenames atomically via .lomus/tmp/. Removed files move to .lomus/trash/ for 30 days.',
      index: '03 / 04',
      tag: '03 ATOMIC',
    },
    {
      kicker: '04 · HOW CONFLICTS WORK',
      title: 'Conflicts stay visible',
      body: 'When two devices edit the same Track, the newer edit wins per field and the overwritten value is kept in Hygiene to review or revert.',
      index: '04 / 04',
      tag: '04 HYGIENE',
    },
  ],
} as const;

export const SYNC_COPY = {
  eyebrow: '03 · RELAY ARCHITECTURE',
  h2: 'How a Track travels',
  lead: "Direct over your local network when both devices are online, or staged briefly through an S3-compatible bucket when they aren't.",
  modes: [
    {
      id: 'auto',
      label: 'auto',
      description:
        'Tries direct LAN transfer first. If the other Device is away, stages the file in an S3-compatible bucket and deletes it after delivery.',
    },
    {
      id: 'local-only',
      label: 'local-only',
      description:
        'Direct LAN transfer only (encrypted with pinned TLS). No audio leaves your local network.',
    },
    {
      id: 'cloud-only',
      label: 'cloud-only',
      description:
        'Routes transfers through your S3-compatible bucket and skips local network discovery.',
    },
  ],
  nodes: {
    source: { title: 'Library Root', meta: 'Playlist folders' },
    hash: { title: 'Audio Hash', meta: 'FLAC MD5 / SHA-256' },
    lan: { title: 'LAN P2P', meta: 'Pinned TLS · mDNS' },
    cloud: { title: 'S3 Staging', meta: 'Deleted after sync · 7d TTL' },
    merge: { title: 'Merge', meta: 'Per-field' },
    write: { title: 'Atomic Write', meta: '.lomus/tmp/ → rename' },
    bypassed: 'BYPASSED',
    fallback: 'FALLBACK',
  },
  steps: [
    { num: '01', label: 'Match the audio' },
    { num: '02', label: 'Choose the path' },
    { num: '03', label: 'Merge edits' },
    { num: '04', label: 'Write safely' },
  ],
} as const;

export const TUI_COPY = {
  eyebrow: '04 · DESKTOP INTERFACE',
  h2: 'A keyboard-first terminal UI',
  note: 'Runs on Linux and Windows today. Android companion app is planned, not shipped yet.',
  steps: [
    {
      id: 'library',
      key: '[1]',
      label: 'Library',
      caption: 'Browse Playlists, search Tracks, edit metadata in bulk, and update cover art.',
    },
    {
      id: 'sync',
      key: '[2]',
      label: 'Sync',
      caption:
        'See Device status, pick a sync mode, watch transfer progress, and serve files over LAN.',
    },
    {
      id: 'hygiene',
      key: '[3]',
      label: 'Hygiene',
      caption:
        'Resolve Sync Conflicts, review near-duplicates (±3s), audit missing tags, and inspect Trash.',
    },
    {
      id: 'devices',
      key: '[4]',
      label: 'Devices',
      caption:
        'Pair a new Device with a QR code, revoke access, and reconcile pre-copied drives without re-downloading.',
    },
  ],
} as const;

export const INSTALL_COPY = {
  eyebrow: '05 · INSTALLATION',
  h2: 'Install Lomus',
  lead: 'Single binary for Linux and Windows with checksum verification and built-in updates.',
  meta: `SHA-256 verified · ${RELEASE.version} · lomus update`,
  patchbayTitle: 'PATCH BAY',
  patchbayCuePointer: '↕ Hover & scroll · or click',
  patchbayCueTouch: 'Tap tiles',
} as const;

export const FAQ_GROUPS = [
  {
    label: '01 · Why Lomus',
    items: [
      {
        q: 'Why not Syncthing, rsync, or Dropbox?',
        a: 'File sync tools move whole files whenever a tag changes and break when folders are renamed. Lomus tracks the audio stream separately from tags and Playlists, so metadata edits merge cleanly without re-copying audio.',
      },
      {
        q: 'Why hash audio instead of filenames?',
        a: 'Because filenames, folders, and ID3/Vorbis tags change all the time. Using the FLAC STREAMINFO MD5 (or a container-stripped SHA-256 for other formats) lets Lomus recognize the same recording after a rename, re-tag, or USB drive move.',
      },
      {
        q: "Why isn't there a built-in music player?",
        a: 'Lomus keeps your Library Root clean and lets you hand tracks off to whatever player you already prefer. Keeping playback out keeps the binary small and focused on library integrity.',
      },
    ],
  },
  {
    label: '02 · Your files & privacy',
    items: [
      {
        q: 'Will Lomus alter audio bytes or delete files silently?',
        a: 'No. Lomus never transcodes audio, stages file changes through .lomus/tmp/ before replacing them, and moves deleted files into .lomus/trash/ for 30 days so you can restore them.',
      },
      {
        q: 'What happens if two Devices edit the same Track?',
        a: "Edits merge per field using the newer timestamp (with clock-skew clamping), and edits beat deletions so work isn't lost. Overwritten values are saved in Hygiene where you can inspect or revert them.",
      },
      {
        q: 'Is the S3-compatible bucket a permanent backup?',
        a: "No. It is only temporary transit staging when two Devices can't reach each other directly on the LAN. Once the receiving Device confirms delivery, the staged file is deleted (with a 7-day automatic eviction cap).",
      },
    ],
  },
  {
    label: '03 · Running & limits',
    items: [
      {
        q: "What does it run on, how is it hosted, and what's the license?",
        a: "Lomus is MIT-licensed. The v0.1.0 release ships Linux and Windows x86_64 binaries; macOS/ARM64 aren't packaged yet, and the Android app is planned. To sync across networks, you self-host the small sync server with Postgres and an S3-compatible bucket—provider guides live in the docs.",
      },
    ],
  },
] as const;

export const GET_LOMUS_COPY = {
  eyebrow: '07 · GET LOMUS',
  h2: 'Keep every copy bit-exact.',
  body: 'Single-binary releases for Linux and Windows with SHA256SUMS.txt, build provenance attestations, and a local SQLite Catalog.',
  primaryCta: { label: `Install ${RELEASE.version}`, href: '#install' },
  secondaryCta: { label: 'Read the docs', href: '/docs/' },
  platforms: 'Linux · Windows · Android planned',
  bays: [
    { label: 'GitHub', sub: 'Owaisshaikh11/lomus', href: RELEASE.repoUrl, external: true },
    { label: 'Docs', sub: 'Setup & CLI', href: '/docs/', external: false },
    { label: 'Releases', sub: RELEASE.version, href: RELEASE.releaseUrl, external: true },
  ],
  cliTabs: [
    {
      id: 'sync',
      label: 'Sync',
      foot: 'lomus sync --yes',
      copyText: 'lomus sync --yes',
      lines: [
        { k: 'cmd', text: '$ lomus sync --yes' },
        { k: 'meta', text: 'mode:     auto (lan → s3 staging)' },
        { k: 'meta', text: 'scanned:  4 playlists · 128 tracks · 0 errors' },
        { k: 'str', text: 'lan:      workstation ↔ laptop (pinned tls)' },
        { k: 'key', text: 'pushed:   2 metadata updates · 1 new track' },
        { k: 'num', text: 'hygiene:  3 items awaiting review' },
        { k: 'str', text: 'done' },
      ],
    },
    {
      id: 'devices',
      label: 'Devices',
      foot: 'lomus devices list',
      copyText: 'lomus devices list',
      lines: [
        { k: 'cmd', text: '$ lomus devices list' },
        { k: 'meta', text: 'ID      NAME         OS       ENDPOINT           TLS' },
        { k: 'flag', text: 'd-01a4  workstation  linux    music.example.com  4a9c…' },
        { k: 'flag', text: 'd-02f8  laptop       windows  lan · mDNS         81b2…' },
        { k: 'meta', text: '2 active · 0 revoked' },
      ],
    },
    {
      id: 'update',
      label: 'Update',
      foot: 'lomus update --check',
      copyText: 'lomus update --check',
      lines: [
        { k: 'cmd', text: '$ lomus update --check' },
        { k: 'meta', text: 'current:  v0.1.0 (x86_64-unknown-linux-musl)' },
        { k: 'meta', text: 'latest:   v0.1.0 (releases/tag/v0.1.0)' },
        { k: 'str', text: 'verify:   SHA256SUMS.txt · attestations' },
        { k: 'str', text: 'status:   up to date (exit 0)' },
      ],
    },
  ],
} as const;

export const PROMPT_04C_COPY = {
  eyebrow: 'MOTION',
  body: 'Prefer less motion? Keep the page still.',
  goLabel: 'Go still',
  dismissLabel: 'Keep moving',
  ackMsg: 'STILL · Toggle anytime in footer',
  undoLabel: 'Undo',
  syncStill: 'Still mode on · Lives here',
  syncRestored: 'Restored · Lives here',
} as const;
