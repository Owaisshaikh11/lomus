set dotenv-load
set positional-arguments

[private]
default:
    @just --list

# ---------------------------------------------------------------------------
# Dev — Multi-device sandbox (.lomus-dev/<device>/)
# ---------------------------------------------------------------------------

[doc('Start Podman services, load .env, and run lomus-server')]
[group('dev')]
server *args:
    ./scripts/dev-server.sh "$@"

[doc('Run lomus-cli TUI in isolated .lomus-dev/<device>/ sandbox')]
[group('dev')]
tui device="a":
    @just cli-on "{{ device }}" tui

[doc('Run lomus-cli in isolated .lomus-dev/a/ sandbox (e.g. just cli sync --yes)')]
[group('dev')]
cli *args:
    @just cli-on a "$@"

[doc('Run lomus-cli in isolated .lomus-dev/<device>/ sandbox')]
[group('dev')]
cli-on device *args:
    #!/usr/bin/env bash
    set -euo pipefail
    dev="$1"
    shift
    root="{{ justfile_directory() }}/.lomus-dev/$dev"
    mkdir -p "$root/data" "$root/config" "$root/library"
    unset LOMUS_DATA_DIR
    export XDG_DATA_HOME="$root/data"
    export XDG_CONFIG_HOME="$root/config"
    export XDG_MUSIC_DIR="$root/library"
    export LOMUS_SERVER_URL="${LOMUS_SERVER_URL:-http://127.0.0.1:8080}"
    export LOMUS_DEVICE_NAME="lomus-dev-$dev"
    export LOMUS_DISABLE_OS_KEYRING=1
    exec cargo run -p lomus-cli -- "$@"

[doc('Seed .lomus-dev/<device>/library/ from ~/Music/my music-test/ or minimal FLACs')]
[group('dev')]
dev-seed device="a":
    #!/usr/bin/env bash
    set -euo pipefail
    dest="{{ justfile_directory() }}/.lomus-dev/{{ device }}/library"
    src="$HOME/Music/my music-test"
    mkdir -p "$dest"
    if [ -d "$src" ]; then
        cp -a "$src/." "$dest/"
        rm -rf "$dest/.lomus"
        echo "Seeded $dest from $src (read-only copy)"
    else
        write_minimal_flac() {
            local path="$1"
            local md5_hex="$2"
            mkdir -p "$(dirname "$path")"
            # 42-byte minimal FLAC: 'fLaC' + STREAMINFO (44100 Hz, 2 ch, 16-bit, 44100 samples) + 16-byte MD5
            printf 'fLaC\x80\x00\x00\x22\x10\x00\x10\x00\x00\x00\x00\x00\x00\x00\x0a\xc4\x42\xf0\x00\x00\xac\x44' > "$path"
            printf '%b' "$md5_hex" >> "$path"
        }
        write_minimal_flac "$dest/Playlist A/Track 01.flac" '\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01'
        write_minimal_flac "$dest/Playlist A/Track 02.flac" '\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02\x02'
        write_minimal_flac "$dest/Playlist B/Track 03.flac" '\x03\x03\x03\x03\x03\x03\x03\x03\x03\x03\x03\x03\x03\x03\x03\x03'
        echo "Seeded $dest with 3 minimal valid FLAC tracks"
    fi

[doc('Remove .lomus-dev/<device>/ (or all of .lomus-dev/ when device is empty)')]
[group('dev')]
dev-reset device="":
    #!/usr/bin/env bash
    set -euo pipefail
    base="{{ justfile_directory() }}/.lomus-dev"
    if [ -z "{{ device }}" ]; then
        rm -rf "$base"
        echo "Removed $base"
    else
        rm -rf "$base/{{ device }}"
        echo "Removed $base/{{ device }}"
    fi

# ---------------------------------------------------------------------------
# Test & Verification
# ---------------------------------------------------------------------------

[doc('Run full verification suite (./scripts/check.sh)')]
[group('test')]
check:
    ./scripts/check.sh

[doc('Run fast static checks (fmt, purity, clippy-allow, glossary)')]
[group('test')]
pre-commit:
    ./scripts/check.sh --pre-commit

[doc('Run lomus-core tests')]
[group('test')]
test-core:
    cargo test -p lomus-core

[doc('Run lomus-cli TUI integration tests')]
[group('test')]
test-tui:
    cargo test -p lomus-cli --test tui_onboarding --test tui_shell_library --test tui_track_editor --test tui_sync_view --test tui_hygiene_view --test tui_devices_trash --test tui_polish

# ---------------------------------------------------------------------------
# Services & Environment
# ---------------------------------------------------------------------------

[doc('Start lomus-pg and lomus-s3 Podman containers')]
[group('services')]
services-up:
    #!/usr/bin/env bash
    set -euo pipefail
    if ! command -v podman >/dev/null 2>&1; then
        echo "ERROR: podman not found on PATH" >&2
        exit 1
    fi
    for container in lomus-pg lomus-s3; do
        if podman container exists "$container" >/dev/null 2>&1; then
            echo "==> starting $container"
            podman start "$container" >/dev/null
        else
            echo "ERROR: Podman container '$container' does not exist" >&2
            exit 1
        fi
    done

[doc('Stop lomus-pg and lomus-s3 Podman containers')]
[group('services')]
services-down:
    #!/usr/bin/env bash
    set -euo pipefail
    if ! command -v podman >/dev/null 2>&1; then
        echo "ERROR: podman not found on PATH" >&2
        exit 1
    fi
    for container in lomus-pg lomus-s3; do
        if podman container exists "$container" >/dev/null 2>&1; then
            echo "==> stopping $container"
            podman stop "$container" >/dev/null || true
        fi
    done

[doc('Verify .env, podman, and local Postgres/RustFS ports (5432, 9000)')]
[group('services')]
doctor:
    #!/usr/bin/env bash
    set -euo pipefail
    root="{{ justfile_directory() }}"
    failed=0

    if [ ! -f "$root/.env" ]; then
        echo "[fail] .env missing at $root/.env (copy .env.example to .env)"
        failed=1
    else
        echo "[ok]   .env exists"
        required_vars=(
            DATABASE_URL
            LOMUS_BOOTSTRAP_SECRET
            LOMUS_R2_ENDPOINT
            LOMUS_R2_BUCKET
            LOMUS_R2_ACCESS_KEY_ID
            LOMUS_R2_SECRET_ACCESS_KEY
        )
        for var in "${required_vars[@]}"; do
            if [ -n "${!var:-}" ] || grep -Eq "^[[:space:]]*${var}=[^[:space:]#]+" "$root/.env"; then
                echo "[ok]   $var is set"
            else
                echo "[fail] $var missing or empty in .env"
                failed=1
            fi
        done
    fi

    if command -v podman >/dev/null 2>&1; then
        echo "[ok]   podman is available"
        for container in lomus-pg lomus-s3; do
            if podman container exists "$container" >/dev/null 2>&1; then
                state="$(podman inspect -f '{{{{.State.Status}}' "$container" 2>/dev/null || echo unknown)"
                if [ "$state" = "running" ]; then
                    echo "[ok]   container $container is running"
                else
                    echo "[fail] container $container is $state (run: just services-up)"
                    failed=1
                fi
            else
                echo "[fail] container $container does not exist"
                failed=1
            fi
        done
    else
        echo "[fail] podman not found on PATH"
        failed=1
    fi

    check_port() {
        local label="$1"
        local port="$2"
        if (echo > "/dev/tcp/127.0.0.1/${port}") >/dev/null 2>&1; then
            echo "[ok]   127.0.0.1:$port ($label) is reachable"
        else
            echo "[fail] 127.0.0.1:$port ($label) is not reachable"
            failed=1
        fi
    }
    check_port "Postgres" 5432
    check_port "RustFS S3" 9000

    exit "$failed"

# ---------------------------------------------------------------------------
# Website (isolated web/ workspace — Node >= 22 + pnpm)
# ---------------------------------------------------------------------------

# Start the Astro dev server for web/
[group('web')]
web-dev:
    cd "{{ justfile_directory() }}/web" && pnpm dev

# Build the static website into web/dist/
[group('web')]
web-build:
    cd "{{ justfile_directory() }}/web" && pnpm build

# Run format check, astro check, and static build in web/
[group('web')]
web-check:
    cd "{{ justfile_directory() }}/web" && pnpm check

# Check for upstream updates to curated skills in web/ (read-only)
[group('web')]
web-skills-check:
    cd "{{ justfile_directory() }}/web" && npx --yes skills check --json
