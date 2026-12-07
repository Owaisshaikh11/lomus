#!/usr/bin/env bash
set -euo pipefail

export DATABASE_URL="${DATABASE_URL:-postgres://postgres:postgres@127.0.0.1:5432/lomus_dev}"

echo "==> cargo fmt --check"
cargo fmt --check

echo "==> cargo clippy"
cargo clippy --workspace --all-targets -- -D warnings

echo "==> lomus-core dependency purity check"
if cargo tree -p lomus-core --depth 1 --prefix none | grep -Eq '^(axum|sqlx|ratatui|rfd|keyring) '; then
  echo "ERROR: banned UI/server/OS-keyring dependency found in lomus-core" >&2
  exit 1
fi

echo "==> glossary anti-term check"
if grep -rnwi -E '\bsongs?\b|soft_delete|soft-delete' crates/; then
  echo "ERROR: GLOSSARY.md banned term found in crates/ (use Track / Tombstone)" >&2
  exit 1
fi

echo "==> cargo sqlx prepare --check"
cargo sqlx prepare --check --workspace -- --all-targets

echo "==> cargo test --workspace"
cargo test --workspace
