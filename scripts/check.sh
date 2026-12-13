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

tcp_reachable() {
  local port="$1"
  (echo > "/dev/tcp/127.0.0.1/${port}") >/dev/null 2>&1
}

ensure_service() {
  local name="$1"
  local container="$2"
  local port="$3"

  if ! tcp_reachable "$port"; then
    if command -v podman >/dev/null 2>&1 && podman container exists "$container" >/dev/null 2>&1; then
      echo "==> starting $container container"
      podman start "$container" >/dev/null
      sleep 1
    fi
  fi

  if ! tcp_reachable "$port"; then
    echo "ERROR: $name is not reachable at 127.0.0.1:$port (start $container with: podman start $container)" >&2
    exit 1
  fi
}

ensure_r2_env() {
  local required_vars=(
    LOMUS_R2_ENDPOINT
    LOMUS_R2_BUCKET
    LOMUS_R2_ACCESS_KEY_ID
    LOMUS_R2_SECRET_ACCESS_KEY
  )
  local missing_env=0
  local var

  for var in "${required_vars[@]}"; do
    if [ -z "${!var:-}" ]; then
      missing_env=1
      break
    fi
  done
  if [ "$missing_env" -eq 0 ]; then
    return 0
  fi

  if [ -f .env ]; then
    local missing_dotenv=0
    for var in "${required_vars[@]}"; do
      if ! grep -Eq "^[[:space:]]*${var}=[^[:space:]#]+" .env; then
        missing_dotenv=1
        break
      fi
    done
    if [ "$missing_dotenv" -eq 0 ]; then
      return 0
    fi
  fi

  echo "ERROR: .env or LOMUS_R2_* env vars (${required_vars[*]}) are required for cargo test --workspace" >&2
  exit 1
}

if [ "${1:-}" = "--pre-commit" ]; then
  run_static_checks
  exit 0
fi

if [ -z "$(git config --get core.hooksPath 2>/dev/null || true)" ] && [ -d .githooks ]; then
  git config core.hooksPath .githooks 2>/dev/null || true
fi

export DATABASE_URL="${DATABASE_URL:-postgres://postgres:postgres@127.0.0.1:5432/lomus_dev}"
# Cap parallel build/link jobs and test threads by default to avoid swap thrashing on 15-16 GiB hosts.
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-6}"
test_threads="${LOMUS_TEST_THREADS:-4}"

ensure_service "Postgres" "lomus-pg" 5432
ensure_service "RustFS S3" "lomus-s3" 9000

run_static_checks

echo "==> cargo clippy"
cargo clippy --workspace --all-targets -- -D warnings

echo "==> cargo sqlx prepare --check"
cargo sqlx prepare --check --workspace -- --all-targets

ensure_r2_env

export LOMUS_DISABLE_OS_KEYRING="${LOMUS_DISABLE_OS_KEYRING:-1}"

echo "==> cargo test --workspace (--test-threads=$test_threads, CARGO_BUILD_JOBS=$CARGO_BUILD_JOBS)"
cargo test --workspace -- --test-threads="$test_threads"
