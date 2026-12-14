#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"

if [ -f .env ]; then
  set -a
  # shellcheck disable=SC1091
  . ./.env
  set +a
fi

if [ -z "${DATABASE_URL:-}" ] || [ -z "${LOMUS_BOOTSTRAP_SECRET:-}" ]; then
  echo "ERROR: DATABASE_URL and LOMUS_BOOTSTRAP_SECRET must be set (copy .env.example to .env)." >&2
  exit 1
fi

start_if_needed() {
  local container="$1"
  local port="$2"
  if ! (echo > "/dev/tcp/127.0.0.1/${port}") >/dev/null 2>&1; then
    if command -v podman >/dev/null 2>&1 && podman container exists "$container" >/dev/null 2>&1; then
      echo "==> starting $container container"
      podman start "$container" >/dev/null
      sleep 1
    fi
  fi
}

start_if_needed "lomus-pg" 5432
if [[ "${LOMUS_R2_ENDPOINT:-}" =~ ^https?://(127\.0\.0\.1|localhost):9000(/|$) ]]; then
  start_if_needed "lomus-s3" 9000
fi

exec cargo run -p lomus-server -- "$@"
