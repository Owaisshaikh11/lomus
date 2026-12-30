/**
 * Static release & repository metadata (#158).
 * Zero client-side GitHub API fetches — update here when cutting a release.
 */
export const RELEASE = {
  version: 'v0.1.0',
  license: 'MIT',
  year: '2026',
  author: 'Owais Shaikh',
  repo: 'Owaisshaikh11/lomus',
  repoUrl: 'https://github.com/Owaisshaikh11/lomus',
  releaseUrl: 'https://github.com/Owaisshaikh11/lomus/releases/tag/v0.1.0',
  licenseUrl: 'https://github.com/Owaisshaikh11/lomus/blob/main/Cargo.toml',
  install: {
    linux: {
      label: 'Linux',
      target: 'x86_64-unknown-linux-musl',
      artifact: 'lomus-v0.1.0-x86_64-unknown-linux-musl.tar.gz',
      command:
        "curl --proto '=https' --tlsv1.2 -fsSL https://github.com/Owaisshaikh11/lomus/releases/latest/download/install.sh | sh",
      installPath: '~/.local/bin/lomus',
      scriptUrl: 'https://github.com/Owaisshaikh11/lomus/releases/latest/download/install.sh',
    },
    windows: {
      label: 'Windows',
      target: 'x86_64-pc-windows-msvc',
      artifact: 'lomus-v0.1.0-x86_64-pc-windows-msvc.zip',
      command:
        'irm https://github.com/Owaisshaikh11/lomus/releases/latest/download/install.ps1 | iex',
      installPath: '%LOCALAPPDATA%\\Programs\\lomus\\bin\\lomus.exe',
      scriptUrl: 'https://github.com/Owaisshaikh11/lomus/releases/latest/download/install.ps1',
    },
  },
  artifacts: [
    'install.sh',
    'install.ps1',
    'SHA256SUMS.txt',
    'release-manifest.json',
    'actions/attest@v4',
  ],
  facts: {
    s3EvictTtlDays: 7,
    nearDuplicateToleranceSec: 3,
    trashRetentionDays: 30,
  },
} as const;
