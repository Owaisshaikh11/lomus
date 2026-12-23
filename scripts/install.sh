#!/bin/sh
# Lomus CLI non-interactive installer (POSIX sh)
#
# Usage:
#   curl --proto '=https' --tlsv1.2 -fsSL https://github.com/Owaisshaikh11/lomus/releases/latest/download/install.sh | sh
#
# Safer two-step alternative:
#   curl --proto '=https' --tlsv1.2 -fsSL -o install.sh https://github.com/Owaisshaikh11/lomus/releases/latest/download/install.sh
#   less install.sh && sh install.sh
#
# Environment overrides:
#   LOMUS_INSTALL_DIR       Target directory for the `lomus` binary (default: $HOME/.local/bin)
#   LOMUS_NO_MODIFY_PATH=1  Skip updating shell profile files
#   LOMUS_INSTALL_BASE_URL  Override release download base URL (HTTPS required; http:// only for 127.0.0.1/localhost)
#   NO_COLOR                Non-empty disables ANSI colors and forces plain single-line output

set -eu

DEFAULT_BASE_URL="https://github.com/Owaisshaikh11/lomus/releases/latest/download"
TAGLINE="Your music, bit-exact across every device."
SUPPORTED_TARGET="x86_64-unknown-linux-musl"

tmp_dir=""
staged_bin=""

cleanup() {
    if [ -n "$staged_bin" ] && [ -e "$staged_bin" ]; then
        rm -f "$staged_bin"
    fi
    if [ -n "$tmp_dir" ] && [ -d "$tmp_dir" ]; then
        rm -rf "$tmp_dir"
    fi
}

trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

err() {
    printf 'error: %s\n' "$1" >&2
}

die() {
    err "$1"
    exit 1
}

is_localhost_http() {
    case "$1" in
        http://*)
            _rest="${1#http://}"
            _authority="${_rest%%/*}"
            _authority="${_authority%%\?*}"
            _authority="${_authority%%\#*}"
            case "$_authority" in
                127.0.0.1|localhost)
                    return 0
                    ;;
                127.0.0.1:*|localhost:*)
                    _port="${_authority#*:}"
                    case "$_port" in
                        ''|*[!0-9]*)
                            return 1
                            ;;
                        *)
                            return 0
                            ;;
                    esac
                    ;;
                *)
                    return 1
                    ;;
            esac
            ;;
        *)
            return 1
            ;;
    esac
}

validate_url() {
    url="$1"
    case "$url" in
        https://*)
            return 0
            ;;
        http://*)
            if [ -n "${LOMUS_INSTALL_BASE_URL:-}" ] && is_localhost_http "$url"; then
                return 0
            fi
            die "refusing insecure HTTP URL (HTTPS with TLS 1.2+ is required): $url"
            ;;
        *)
            die "unsupported URL scheme (expected https://): $url"
            ;;
    esac
}

detect_downloader() {
    if command -v curl >/dev/null 2>&1; then
        printf 'curl\n'
    elif command -v wget >/dev/null 2>&1; then
        printf 'wget\n'
    else
        die "neither curl nor wget was found on PATH; install one and re-run."
    fi
}

download_file() {
    dl_tool="$1"
    dl_url="$2"
    dl_out="$3"
    dl_optional="${4:-0}"

    validate_url "$dl_url"

    if [ "$dl_tool" = "curl" ]; then
        if is_localhost_http "$dl_url"; then
            if curl -fsSL "$dl_url" -o "$dl_out" 2>/dev/null; then
                return 0
            fi
        else
            if curl --proto '=https' --tlsv1.2 -fsSL "$dl_url" -o "$dl_out"; then
                return 0
            fi
        fi
    else
        if is_localhost_http "$dl_url"; then
            if wget -qO "$dl_out" "$dl_url"; then
                return 0
            fi
        else
            wget_help="$(wget --help 2>&1 || true)"
            if printf '%s\n' "$wget_help" | grep -q -- '--https-only' && \
               printf '%s\n' "$wget_help" | grep -q -- '--secure-protocol'; then
                if wget --https-only --secure-protocol=TLSv1_2 -qO "$dl_out" "$dl_url"; then
                    return 0
                fi
            else
                if wget -qO "$dl_out" "$dl_url"; then
                    return 0
                fi
            fi
        fi
    fi

    if [ "$dl_optional" = "1" ]; then
        rm -f "$dl_out"
        return 1
    fi
    die "failed to download $dl_url"
}

sha256_file() {
    hash_target="$1"
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$hash_target" | awk '{print tolower($1)}'
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$hash_target" | awk '{print tolower($1)}'
    else
        die "neither sha256sum nor shasum was found on PATH; cannot verify archive checksum."
    fi
}

detect_target() {
    os_name="$(uname -s 2>/dev/null || printf 'unknown')"
    arch_name="$(uname -m 2>/dev/null || printf 'unknown')"

    case "$os_name" in
        Linux)
            case "$arch_name" in
                x86_64|amd64)
                    printf '%s\n' "$SUPPORTED_TARGET"
                    ;;
                *)
                    die "unsupported Linux architecture '$arch_name'. Prebuilt binaries are currently published only for $SUPPORTED_TARGET."
                    ;;
            esac
            ;;
        Darwin)
            die "macOS prebuilt binaries are not yet published. This release ships $SUPPORTED_TARGET (Linux) and x86_64-pc-windows-msvc (Windows)."
            ;;
        MINGW*|MSYS*|CYGWIN*)
            die "Windows shells should use install.ps1 instead: irm https://github.com/Owaisshaikh11/lomus/releases/latest/download/install.ps1 | iex"
            ;;
        *)
            die "unsupported operating system '$os_name' ($arch_name). Prebuilt binaries are currently published only for $SUPPORTED_TARGET."
            ;;
    esac
}

# Extracts version, target filename, and target sha256 from release-manifest.json
# without requiring jq or python3. Outputs: "<version>\t<filename>\t<sha256>".
parse_manifest() {
    manifest_file="$1"
    manifest_target="$2"

    awk -v target="$manifest_target" '
    function extract_string(haystack, key,    pat, rest, pos) {
        pat = "\"" key "\"[[:space:]]*:[[:space:]]*\""
        if (!match(haystack, pat)) return ""
        rest = substr(haystack, RSTART + RLENGTH)
        pos = index(rest, "\"")
        if (pos == 0) return ""
        return substr(rest, 1, pos - 1)
    }
    {
        doc = doc $0 " "
    }
    END {
        ver = extract_string(doc, "version")
        tpat = "\"" target "\"[[:space:]]*:[[:space:]]*\\{"
        if (!match(doc, tpat)) exit 2
        sec = substr(doc, RSTART + RLENGTH)
        close_pos = index(sec, "}")
        if (close_pos == 0) exit 2
        sec = substr(sec, 1, close_pos - 1)
        fname = extract_string(sec, "filename")
        sha = tolower(extract_string(sec, "sha256"))
        if (ver == "" || fname == "" || sha == "") exit 3
        print ver "\t" fname "\t" sha
    }
    ' "$manifest_file"
}

is_utf8_locale() {
    loc="${LC_ALL:-${LC_CTYPE:-${LANG:-}}}"
    case "$loc" in
        *UTF-8*|*utf-8*|*UTF8*|*utf8*)
            return 0
            ;;
        *)
            return 1
            ;;
    esac
}

detect_terminal_cols() {
    term_cols=0
    if [ -n "${COLUMNS:-}" ]; then
        case "$COLUMNS" in
            ''|*[!0-9]*|0)
                ;;
            *)
                term_cols="$COLUMNS"
                return 0
                ;;
        esac
    fi
    # Query stdout's winsize directly (no outer command substitution) via fd 3.
    # Under `curl | sh`, stdin is the pipe and ncurses `tput cols` can return a fake 80.
    if command -v stty >/dev/null 2>&1; then
        exec 3>&1
        s_cols="$(stty size <&3 2>/dev/null | awk '{print $2}' || true)"
        exec 3>&-
        case "$s_cols" in
            ''|*[!0-9]*|0)
                ;;
            *)
                term_cols="$s_cols"
                return 0
                ;;
        esac
        s_cols="$({ stty size </dev/tty; } 2>/dev/null | awk '{print $2}' || true)"
        case "$s_cols" in
            ''|*[!0-9]*|0)
                ;;
            *)
                term_cols="$s_cols"
                return 0
                ;;
        esac
    fi
    if [ -t 0 ] && command -v tput >/dev/null 2>&1; then
        t_cols="$(tput cols 2>/dev/null || true)"
        case "$t_cols" in
            ''|*[!0-9]*|0)
                ;;
            *)
                term_cols="$t_cols"
                return 0
                ;;
        esac
    fi
}

setup_colors() {
    c0=""
    c1=""
    c2=""
    cr=""
    c_accent=""
    c_ok=""
    c_warn=""
    c_dim=""

    if [ "$use_color" = "1" ]; then
        cr="$(printf '\033[0m')"
        case "${COLORTERM:-}" in
            truecolor|24bit)
                # Braun Nocturne palette (DESIGN.md)
                c0="$(printf '\033[38;2;62;123;255m')"
                c1="$(printf '\033[38;2;94;168;255m')"
                c2="$(printf '\033[38;2;110;123;242m')"
                c_accent="$(printf '\033[38;2;94;168;255m')"
                c_ok="$(printf '\033[38;2;78;154;101m')"
                c_warn="$(printf '\033[38;2;224;165;38m')"
                c_dim="$(printf '\033[38;2;110;119;135m')"
                ;;
            *)
                # 16-color ANSI fallback (theme.rs slots)
                c0="$(printf '\033[34m')"
                c1="$(printf '\033[94m')"
                c2="$(printf '\033[36m')"
                c_accent="$(printf '\033[94m')"
                c_ok="$(printf '\033[32m')"
                c_warn="$(printf '\033[33m')"
                c_dim="$(printf '\033[2m')"
                ;;
        esac
    fi
}

print_medium_wordmark() {
    # >>> wordmark:medium:begin
    printf '%s\n' " ${c0}⡄${c1}⡄${c2}⡄${cr}                                                            "
    printf '%s\n' " ${c0}⡇${c1}⡇${c2}⡇${cr}                                                            "
    printf '%s\n' " ${c0}⡇${c1}⡇${c2}⡇${cr}         ${c0}⣀⠤⠤⠤⢤⡀${cr}      ${c0}⣀⠤⠤⠤⠤⣀${cr} ${c0}⢀⡠⠤⠤⠤⣀${cr}     ${c0}⢠${c1}⢠${c2}⢠${cr}     ${c2}⢠${c1}⢠${c0}⢠${cr}   ${c2}⣀⠤⠤⠤⣀${cr}  "
    printf '%s\n' " ${c0}⡇${c1}⡇${c2}⡇${cr}       ${c0}⡠${c1}⢪${c2}⢔⡩⠭⠭⣑${c1}⢮⡳${c0}⡀${cr}  ${c0}⢠${c1}⢎⠕${c2}⡪⠭⠭⣕${c1}⢮${c0}⡷${c1}⡡${c2}⢚⠭⠭⢍⡲${c1}⡕${c0}⣄${cr}   ${c0}⢸${c1}⢸${c2}⢸${cr}     ${c2}⢸${c1}⢸${c0}⢸${cr} ${c2}⢠⢊${c1}⢔⡪⠭⢝⡒${cr}  "
    printf '%s\n' " ${c0}⡇${c1}⡇${c2}⡇${cr}      ${c0}⢰${c1}⢡${c2}⢣⠋${cr}   ${c2}⠈⢣${c1}⢱${c0}⢹${cr}  ${c0}⡎${c1}⡎${c2}⡜${cr}    ${c2}⢫${c1}⢻${c2}⢱⠁${cr}   ${c2}⢱${c1}⢸${c0}⠸⡀${cr}  ${c0}⢸${c1}⢸${c2}⢸${cr}     ${c2}⢸${c1}⢸${c0}⢸${cr} ${c2}⠸⡸${c1}⣜${c0}⠤⣀${cr}    "
    printf '%s\n' " ${c0}⡇${c1}⡇${c2}⡇${cr}      ${c0}⢸${c1}⢸${c2}⢸${cr}     ${c2}⢨⢂${c1}⢇${c0}⠇${cr} ${c0}⡇${c1}⡇${c2}⡇${cr}    ${c2}⢸${c1}⢸${c0}⢸${cr}    ${c2}⢸${c1}⢸${cr} ${c0}⡇${cr}  ${c0}⢸${c1}⢸${c2}⢸${cr}     ${c2}⢸${c1}⢸${c0}⢸${cr}  ${c2}⠙⠪⣕⡢${c1}⢝${c0}⠢⡀${cr} "
    printf '%s\n' " ${c0}⡇${c1}⡇${c2}⡇${cr}      ${c0}⠘${c1}⡜${c2}⣌⢆${cr}   ${c2}⢀⠜${c1}⡜${c0}⡸${cr}  ${c0}⡇${c1}⡇${c2}⡇${cr}    ${c2}⢸${c1}⢸${c0}⢸${cr}    ${c2}⢸${c1}⢸${cr} ${c0}⡇${cr}  ${c0}⠸${c1}⡘${c2}⡜⢄${cr}   ${c2}⢀⠜${c1}⡜${c0}⡸${cr}  ${c2}⣀${cr}  ${c2}⠉⡆${c1}⡣${c0}⡱${cr} "
    printf '%s\n' " ${c0}⡇${c1}⣇${c2}⣓⣒⣒⣒⣒⣒⡂${cr} ${c0}⠘${c1}⢮⡓${c2}⠭⢕⡩⠵${c1}⣊${c0}⠜⠁${cr}  ${c0}⡇${c1}⡇${c2}⡇${cr}    ${c2}⢸${c1}⢸${c0}⢸${cr}    ${c2}⢸${c1}⢸${cr} ${c0}⡇${cr}   ${c0}⠑${c1}⢌⠢${c2}⢕⣒⣒⠥${c1}⢊${c0}⠔⠁${cr} ${c0}⢀${c1}⡲${c2}⠭⠭⠭${c1}⢒⡵${c0}⠃${cr} "
    printf '%s\n' " ${c0}⠓⠒⠒⠒⠒⠒⠒⠒⠂${cr}   ${c0}⠈⠉⠒⠊⠉${cr}     ${c0}⠃${c1}⠃${c2}⠃${cr}    ${c2}⠘${c1}⠘${c0}⠘${cr}    ${c2}⠘${c1}⠘${cr} ${c0}⠃${cr}     ${c0}⠉⠒⠒⠒⠊⠁${cr}    ${c0}⠈⠉⠉⠉⠁${cr}   "
    # <<< wordmark:medium:end
}

print_compact_wordmark() {
    # >>> wordmark:compact:begin
    printf '%s\n' "${c0}⢠${c1}⢠${cr}                                              "
    printf '%s\n' "${c0}⢸${c1}⢸${cr}       ${c0}⢀⣀⠤⢄⣀${cr}     ${c0}⣀⡠⠤⣀${cr}  ${c0}⣀⠤⢄⣀${cr}   ${c0}⢠${c1}⢠${cr}     ${c1}⡄${c0}⡄${cr}  ${c1}⣀⣀⣀${cr}  "
    printf '%s\n' "${c0}⢸${c1}⢸${cr}      ${c0}⡴${c1}⡩⠒⠉⠙⠲⡕${c0}⣄${cr} ${c0}⢀${c1}⢞⠕⠊⠉⠲⣵⣮⠖⠉⠙⠢⡱${c0}⡀${cr} ${c0}⢸${c1}⢸${cr}     ${c1}⡇${c0}⡇${cr} ${c1}⡎⡕${c0}⠒⠒${c1}⠁${cr} "
    printf '%s\n' "${c0}⢸${c1}⢸${cr}     ${c0}⢰${c1}⢱⠁${cr}    ${c1}⢸${c0}⢸${cr} ${c0}⢸${c1}⢸${cr}    ${c1}⢹${c0}⢱${cr}    ${c1}⡇${c0}⡇${cr} ${c0}⢸${c1}⢸${cr}     ${c1}⡇${c0}⡇${cr} ${c1}⠑⠭⣒${c0}⠤⡀${cr} "
    printf '%s\n' "${c0}⢸${c1}⢸${cr}      ${c0}⢧${c1}⡣⣀${cr} ${c1}⢀⣠⢎${c0}⠎${cr} ${c0}⢸${c1}⢸${cr}    ${c1}⢸${c0}⢸${cr}    ${c1}⡇${c0}⡇${cr} ${c0}⠘${c1}⣜⢆⡀${cr} ${c1}⢀⡰⣣${c0}⠃${cr} ${c1}⢄⣀⣀⠵${c0}⡸${cr} "
    printf '%s\n' "${c0}⠸${c1}⠬⠭⠭⠭⠭⠭⠅${cr} ${c0}⠉⠒${c1}⠫⠕${c0}⠒⠁${cr}  ${c0}⠸${c1}⠸${cr}    ${c1}⠸${c0}⠸${cr}    ${c1}⠇${c0}⠇${cr}  ${c0}⠈⠓${c1}⠭⠭⠭${c0}⠚⠁${cr} ${c0}⠈⠑⠒⠒⠉${cr}  "
    # <<< wordmark:compact:end
}

print_banner() {
    banner_ver="$1"
    if [ "$banner_mode" = "medium" ]; then
        printf '\n'
        print_medium_wordmark
        printf '\n %sLomus v%s%s %s— %s%s\n\n' "$c_accent" "$banner_ver" "$cr" "$c_dim" "$TAGLINE" "$cr"
    elif [ "$banner_mode" = "compact" ]; then
        printf '\n'
        print_compact_wordmark
        printf '\n%sLomus v%s%s %s— %s%s\n\n' "$c_accent" "$banner_ver" "$cr" "$c_dim" "$TAGLINE" "$cr"
    else
        printf '◆ Lomus v%s — %s\n' "$banner_ver" "$TAGLINE"
    fi
}

print_status() {
    st_kind="$1"
    st_label="$2"
    st_detail="$3"
    case "$st_kind" in
        step)
            printf '%s▸%s %-10s %s\n' "$c_accent" "$cr" "$st_label" "$st_detail"
            ;;
        ok)
            printf '%s●%s %-10s %s\n' "$c_ok" "$cr" "$st_label" "$st_detail"
            ;;
        warn)
            printf '%s▲%s %-10s %s\n' "$c_warn" "$cr" "$st_label" "$st_detail"
            ;;
    esac
}

escape_dquote() {
    # shellcheck disable=SC2016 # Literal $ and backtick patterns for sed, not expansion.
    printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g; s/\$/\\$/g; s/`/\\`/g'
}

normalize_dir() {
    _d="$1"
    while [ "$_d" != "/" ] && [ "${_d%/}" != "$_d" ]; do
        _d="${_d%/}"
    done
    printf '%s' "$_d"
}

path_contains_dir() {
    _needle="$1"
    _old_ifs="${IFS-}"
    IFS=:
    for _entry in ${PATH:-}; do
        if [ "$(normalize_dir "$_entry")" = "$_needle" ]; then
            IFS="$_old_ifs"
            return 0
        fi
    done
    IFS="$_old_ifs"
    return 1
}

profile_contains_dir() {
    _file="$1"
    _needle="$2"
    _escaped="$3"
    LOMUS_RAW="$_needle" LOMUS_ESC="$_escaped" awk '
    function has_token(line, needle,    idx, before, after) {
        if (needle == "") return 0
        while ((idx = index(line, needle)) > 0) {
            before = (idx == 1) ? "" : substr(line, idx - 1, 1)
            after = substr(line, idx + length(needle), 1)
            if ((before == "" || before ~ /[ \t"'\'':=]/) &&
                (after == "" || after ~ /[ \t"'\'':\/]/)) {
                if (after == "/" && substr(line, idx + length(needle) + 1, 1) !~ /[ \t"'\'':]/) {
                    line = substr(line, idx + length(needle))
                    continue
                }
                return 1
            }
            line = substr(line, idx + length(needle))
        }
        return 0
    }
    BEGIN {
        raw = ENVIRON["LOMUS_RAW"]
        esc = ENVIRON["LOMUS_ESC"]
    }
    {
        if ($0 ~ /^[[:space:]]*#/) next
        if ($0 !~ /PATH|fish_add_path/) next
        if (has_token($0, raw) || has_token($0, esc)) found = 1
    }
    END { exit (found ? 0 : 1) }
    ' "$_file"
}

update_path_profile() {
    dir_to_add="$(normalize_dir "$1")"
    if path_contains_dir "$dir_to_add"; then
        return 0
    fi

    if [ "${LOMUS_NO_MODIFY_PATH:-0}" = "1" ]; then
        print_status warn "PATH" "$dir_to_add is not on PATH (skipped profile edit: LOMUS_NO_MODIFY_PATH=1)"
        return 0
    fi

    if [ -z "${HOME:-}" ]; then
        print_status warn "PATH" "$dir_to_add is not on PATH; add it to your shell profile manually."
        return 0
    fi

    escaped_dir="$(escape_dquote "$dir_to_add")"
    shell_name="$(basename "${SHELL:-sh}")"
    case "$shell_name" in
        fish)
            profile_file="$HOME/.config/fish/config.fish"
            path_line="fish_add_path -- \"$escaped_dir\""
            ;;
        zsh)
            profile_file="${ZDOTDIR:-$HOME}/.zshrc"
            path_line="export PATH=\"$escaped_dir:\$PATH\""
            ;;
        bash)
            if [ -f "$HOME/.bashrc" ]; then
                profile_file="$HOME/.bashrc"
            elif [ -f "$HOME/.bash_profile" ]; then
                profile_file="$HOME/.bash_profile"
            else
                profile_file="$HOME/.profile"
            fi
            path_line="export PATH=\"$escaped_dir:\$PATH\""
            ;;
        *)
            profile_file="$HOME/.profile"
            path_line="export PATH=\"$escaped_dir:\$PATH\""
            ;;
    esac

    if [ -f "$profile_file" ] && profile_contains_dir "$profile_file" "$dir_to_add" "$escaped_dir"; then
        print_status warn "PATH" "$dir_to_add already configured in $profile_file (restart shell to reload)"
        return 0
    fi

    profile_dir="$(dirname "$profile_file")"
    if mkdir -p "$profile_dir" 2>/dev/null && \
       printf '\n# Added by Lomus installer\n%s\n' "$path_line" >> "$profile_file" 2>/dev/null; then
        print_status warn "PATH" "added $dir_to_add to $profile_file (restart shell or source it to use lomus)"
    else
        print_status warn "PATH" "could not update $profile_file; add $dir_to_add to PATH manually."
    fi
}

main() {
    base_url="${LOMUS_INSTALL_BASE_URL:-$DEFAULT_BASE_URL}"
    base_url="${base_url%/}"
    install_dir="${LOMUS_INSTALL_DIR:-${HOME:-}/.local/bin}"

    if [ -z "${LOMUS_INSTALL_DIR:-}" ] && [ -z "${HOME:-}" ]; then
        die "HOME is unset; specify LOMUS_INSTALL_DIR explicitly."
    fi

    use_color="0"
    banner_mode="plain"
    if [ -t 1 ] && [ -z "${NO_COLOR:-}" ] && [ "${TERM:-}" != "dumb" ] && is_utf8_locale; then
        detect_terminal_cols
        if [ "$term_cols" -ge 68 ]; then
            use_color="1"
            banner_mode="medium"
        elif [ "$term_cols" -ge 50 ]; then
            use_color="1"
            banner_mode="compact"
        fi
    fi
    setup_colors

    target="$(detect_target)"
    dl_tool="$(detect_downloader)"

    tmp_dir="$(mktemp -d "${TMPDIR:-/tmp}/lomus-install.XXXXXX")"
    manifest_path="$tmp_dir/release-manifest.json"
    sums_path="$tmp_dir/SHA256SUMS.txt"

    download_file "$dl_tool" "$base_url/release-manifest.json" "$manifest_path" 0

    manifest_row="$(parse_manifest "$manifest_path" "$target")" || \
        die "release-manifest.json does not contain a valid entry for target '$target'."

    version="$(printf '%s\n' "$manifest_row" | awk -F '\t' '{print $1}')"
    archive_name="$(printf '%s\n' "$manifest_row" | awk -F '\t' '{print $2}')"
    expected_sha="$(printf '%s\n' "$manifest_row" | awk -F '\t' '{print $3}')"

    if ! printf '%s\n' "$version" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$'; then
        die "invalid version in release-manifest.json: $version"
    fi
    case "$archive_name" in
        */*|*..*|"")
            die "unsafe archive filename in release-manifest.json: $archive_name"
            ;;
        "lomus-v${version}-${target}.tar.gz")
            ;;
        *)
            die "unexpected archive filename '$archive_name' for version $version and target $target"
            ;;
    esac
    if ! printf '%s\n' "$expected_sha" | grep -Eq '^[0-9a-f]{64}$'; then
        die "invalid SHA-256 digest in release-manifest.json for $archive_name"
    fi

    print_banner "$version"
    print_status step "Platform" "$target"
    print_status step "Download" "$archive_name"

    archive_path="$tmp_dir/$archive_name"
    download_file "$dl_tool" "$base_url/$archive_name" "$archive_path" 0

    actual_sha="$(sha256_file "$archive_path")"
    if [ "$actual_sha" != "$expected_sha" ]; then
        die "SHA-256 mismatch for $archive_name (expected $expected_sha, got $actual_sha). Aborting without installing."
    fi

    # Cross-check SHA256SUMS.txt when available on the release endpoint.
    if download_file "$dl_tool" "$base_url/SHA256SUMS.txt" "$sums_path" 1; then
        sums_sha="$(awk -v f="$archive_name" '$2 == f { print tolower($1); exit }' "$sums_path")"
        if [ -z "$sums_sha" ]; then
            die "SHA256SUMS.txt does not list $archive_name."
        fi
        if [ "$sums_sha" != "$expected_sha" ]; then
            die "SHA256SUMS.txt disagrees with release-manifest.json for $archive_name (manifest $expected_sha, SHA256SUMS.txt $sums_sha)."
        fi
        print_status ok "Verified" "SHA-256 matched manifest & SHA256SUMS.txt"
    else
        print_status ok "Verified" "SHA-256 matched release-manifest.json"
    fi

    if ! command -v tar >/dev/null 2>&1; then
        die "tar was not found on PATH; cannot extract $archive_name."
    fi

    if tar -tzf "$archive_path" | grep -Eq '^/|(^|/)\.\.(/|$)'; then
        die "refusing to extract archive with unsafe path entries."
    fi

    extract_dir="$tmp_dir/extract"
    mkdir -p "$extract_dir"
    tar -xzf "$archive_path" -C "$extract_dir"

    extracted_bin="$extract_dir/lomus"
    if [ ! -f "$extracted_bin" ] || [ -L "$extracted_bin" ]; then
        die "archive $archive_name did not contain a regular 'lomus' binary at its root."
    fi
    chmod 0755 "$extracted_bin"

    if ! reported_version="$("$extracted_bin" --version 2>/dev/null)"; then
        die "smoke check failed: '$extracted_bin --version' exited non-zero."
    fi
    expected_version="lomus $version"
    if [ "$reported_version" != "$expected_version" ]; then
        die "smoke check failed: expected '$expected_version' from '--version', got '$reported_version'."
    fi

    mkdir -p "$install_dir"
    staged_bin="$(mktemp "$install_dir/.lomus.tmp.XXXXXX")"
    cp "$extracted_bin" "$staged_bin"
    chmod 0755 "$staged_bin"
    dest_bin="$install_dir/lomus"
    mv -f "$staged_bin" "$dest_bin"
    staged_bin=""

    print_status ok "Installed" "$dest_bin"
    update_path_profile "$install_dir"
    # shellcheck disable=SC2016 # Literal backticks around command name, not command substitution.
    printf '\nNext: run `lomus` to set up your first Device.\n'
}

main "$@"
