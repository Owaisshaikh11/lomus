use unicode_normalization::UnicodeNormalization;

/// Maximum UTF-8 byte length for a **Playlist** directory name.
pub const MAX_PLAYLIST_NAME_BYTES: usize = 64;

/// Maximum UTF-8 byte length for a **Track** **Canonical Filename** (including extension).
pub const MAX_CANONICAL_FILENAME_BYTES: usize = 180;

/// Sanitizes a **Playlist** directory name for Linux ext4, Windows NTFS, and Android FAT/FUSE.
pub fn sanitize_playlist_name(name: &str) -> String {
    sanitize_component(name, MAX_PLAYLIST_NAME_BYTES, false)
}

/// Sanitizes a **Track** **Canonical Filename** preserving its file extension.
pub fn sanitize_canonical_filename(filename: &str) -> String {
    sanitize_component(filename, MAX_CANONICAL_FILENAME_BYTES, true)
}

/// Disambiguates a sanitized **Playlist** name on case-insensitive collision using ` (2)`, ` (3)`, etc.
pub fn disambiguate_playlist_name<F>(sanitized: &str, is_taken_ci: F) -> String
where
    F: FnMut(&str) -> bool,
{
    disambiguate_with_cap(sanitized, MAX_PLAYLIST_NAME_BYTES, false, is_taken_ci)
}

/// Disambiguates a sanitized **Canonical Filename** on case-insensitive collision using ` (2)`, ` (3)`, etc.
pub fn disambiguate_canonical_filename<F>(sanitized: &str, is_taken_ci: F) -> String
where
    F: FnMut(&str) -> bool,
{
    disambiguate_with_cap(sanitized, MAX_CANONICAL_FILENAME_BYTES, true, is_taken_ci)
}

fn sanitize_component(input: &str, max_bytes: usize, preserve_extension: bool) -> String {
    // 1. Unicode NFC normalization.
    let nfc: String = input.nfc().collect();

    // 2. Replace forbidden characters (< > : " / \ | ? *, ASCII 0x00–0x1F) with '_'.
    let mut cleaned = String::with_capacity(nfc.len());
    for ch in nfc.chars() {
        if is_forbidden_char(ch) {
            cleaned.push('_');
        } else {
            cleaned.push(ch);
        }
    }

    // 3. Strip trailing spaces/dots (fallback '_').
    let trimmed = strip_trailing_spaces_dots_with_fallback(&cleaned);

    // 4. Prefix Windows reserved device names with '_'.
    let prefixed = prefix_windows_reserved(&trimmed);

    // 5. UTF-8 byte-boundary truncation (preserving extension for Canonical Filenames) +
    // 6. Re-strip trailing spaces/dots.
    truncate_and_restrip(&prefixed, max_bytes, preserve_extension)
}

fn is_forbidden_char(ch: char) -> bool {
    matches!(
        ch,
        '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '\x00'..='\x1F'
    )
}

fn strip_trailing_spaces_dots_with_fallback(s: &str) -> String {
    let trimmed = s.trim_end_matches([' ', '.']);
    if trimmed.is_empty() {
        "_".to_string()
    } else {
        trimmed.to_string()
    }
}

fn prefix_windows_reserved(s: &str) -> String {
    let base = s.split('.').next().unwrap_or(s);
    if is_windows_reserved_stem(base) {
        format!("_{s}")
    } else {
        s.to_string()
    }
}

fn is_windows_reserved_stem(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn split_stem_ext(s: &str, preserve_extension: bool, max_bytes: usize) -> (&str, &str) {
    if !preserve_extension {
        return (s, "");
    }
    if let Some(dot_idx) = s.rfind('.') {
        let stem = &s[..dot_idx];
        let ext_with_dot = &s[dot_idx..];
        if !stem.is_empty() && ext_with_dot.len() < max_bytes {
            return (stem, ext_with_dot);
        }
    }
    (s, "")
}

fn truncate_and_restrip(s: &str, max_bytes: usize, preserve_extension: bool) -> String {
    let (stem, ext) = split_stem_ext(s, preserve_extension, max_bytes);
    let max_stem_bytes = max_bytes.saturating_sub(ext.len());
    let was_truncated = stem.len() > max_stem_bytes;
    let truncated_stem = truncate_utf8(stem, max_stem_bytes);
    if ext.is_empty() || was_truncated {
        let cleaned_stem = strip_trailing_spaces_dots_with_fallback(truncated_stem);
        format!("{cleaned_stem}{ext}")
    } else {
        let combined = format!("{truncated_stem}{ext}");
        strip_trailing_spaces_dots_with_fallback(&combined)
    }
}

fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn disambiguate_with_cap<F>(
    sanitized: &str,
    max_bytes: usize,
    preserve_extension: bool,
    mut is_taken_ci: F,
) -> String
where
    F: FnMut(&str) -> bool,
{
    let base = sanitize_component(sanitized, max_bytes, preserve_extension);
    if !is_taken_ci(&base.to_lowercase()) {
        return base;
    }

    let (stem, ext) = split_stem_ext(&base, preserve_extension, max_bytes);
    let mut index: usize = 2;
    loop {
        let suffix = format!(" ({index})");
        let (active_stem, active_ext) = if ext.len() + suffix.len() >= max_bytes {
            (base.as_str(), "")
        } else {
            (stem, ext)
        };
        let max_stem_bytes = max_bytes.saturating_sub(active_ext.len() + suffix.len());
        let truncated_stem = truncate_utf8(active_stem, max_stem_bytes);
        let cleaned_stem = strip_trailing_spaces_dots_with_fallback(truncated_stem);
        let candidate = format!("{cleaned_stem}{suffix}{active_ext}");
        let candidate = if candidate.len() > max_bytes {
            let trimmed = truncate_utf8(&base, max_bytes.saturating_sub(suffix.len()));
            format!(
                "{}{suffix}",
                strip_trailing_spaces_dots_with_fallback(trimmed)
            )
        } else {
            candidate
        };
        if !is_taken_ci(&candidate.to_lowercase()) {
            return candidate;
        }
        index += 1;
    }
}
