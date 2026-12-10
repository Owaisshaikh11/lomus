#!/usr/bin/env bash
set -euo pipefail

run_static_checks() {
  echo "==> cargo fmt --check"
  cargo fmt --check

  echo "==> lomus-core dependency purity check"
  if cargo tree -p lomus-core --depth 1 --prefix none | grep -Eq '^(axum|sqlx|ratatui|rfd|keyring) '; then
    echo "ERROR: banned UI/server/OS-keyring dependency found in lomus-core" >&2
    exit 1
  fi

  echo "==> clippy allow suppression check"
  if grep -rn -E 'allow\(clippy::' crates/; then
    echo "ERROR: allow(clippy::...) suppressions are banned in crates/ (refactor instead of suppressing)" >&2
    exit 1
  fi

  echo "==> glossary anti-term check"
  if grep -rnwi -E '\bsongs?\b|soft_delete|soft-delete|\bpeers?\b|\bin database\b' crates/ \
    || grep -rn -E '\b(Peer[A-Z]|peer_[a-z])|copy_divergence|_copy_' crates/; then
    echo "ERROR: GLOSSARY.md banned term found in crates/ (use Track / Tombstone / Device / Catalog / Playlist Membership)" >&2
    exit 1
  fi
}

ensure_service() {
  local name="$1"
  local container="$2"
  local port="$3"

  if ! (echo > "/dev/tcp/127.0.0.1/${port}") >/dev/null 2>&1; then
    if command -v podman >/dev/null 2>&1 && podman container exists "$container" >/dev/null 2>&1; then
      echo "==> starting $container container"
      podman start "$container" >/dev/null
      sleep 1
    fi
  fi

  if ! (echo > "/dev/tcp/127.0.0.1/${port}") >/dev/null 2>&1; then
    echo "ERROR: $name is not reachable at 127.0.0.1:$port (start $container with: podman start $container)" >&2
    exit 1
  fi
}

has_r2_env() {
  if [ -n "${LOMUS_R2_ENDPOINT:-}" ] && [ -n "${LOMUS_R2_BUCKET:-}" ] \
    && [ -n "${LOMUS_R2_ACCESS_KEY_ID:-}" ] && [ -n "${LOMUS_R2_SECRET_ACCESS_KEY:-}" ]; then
    return 0
  fi

  if [ -f .env ] \
    && grep -Eq '^[[:space:]]*LOMUS_R2_ENDPOINT=' .env \
    && grep -Eq '^[[:space:]]*LOMUS_R2_BUCKET=' .env \
    && grep -Eq '^[[:space:]]*LOMUS_R2_ACCESS_KEY_ID=' .env \
    && grep -Eq '^[[:space:]]*LOMUS_R2_SECRET_ACCESS_KEY=' .env; then
    return 0
  fi

  return 1
}

if [ "${1:-}" = "--pre-commit" ]; then
  run_static_checks
  exit 0
fi

if [ -z "$(git config --get core.hooksPath 2>/dev/null || true)" ] && [ -d .githooks ]; then
  git config core.hooksPath .githooks 2>/dev/null || true
fi

export DATABASE_URL="${DATABASE_URL:-postgres://postgres:postgres@127.0.0.1:5432/lomus_dev}"

ensure_service "Postgres" "lomus-pg" 5432
ensure_service "RustFS S3" "lomus-s3" 9000

run_static_checks

echo "==> cargo clippy"
cargo clippy --workspace --all-targets -- -D warnings

echo "==> cargo sqlx prepare --check"
cargo sqlx prepare --check --workspace -- --all-targets

if ! has_r2_env; then
  echo "ERROR: .env or LOMUS_R2_* env vars (LOMUS_R2_ENDPOINT, LOMUS_R2_BUCKET, LOMUS_R2_ACCESS_KEY_ID, LOMUS_R2_SECRET_ACCESS_KEY) are required for cargo test --workspace" >&2
  exit 1
fi

echo "==> cargo test --workspace"
cargo test --workspace
