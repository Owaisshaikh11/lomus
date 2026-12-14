use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Strips ANSI CSI/OSC/ESC sequences and C0/C1 control characters from untrusted audio tags
/// or filenames so no external string can inject cursor moves or terminal escapes.
pub fn sanitize_terminal_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    let mut last_was_space = false;

    while let Some(ch) = chars.next() {
        if ch == '\x1B' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for next in chars.by_ref() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(next) = chars.next() {
                        if next == '\x07' {
                            break;
                        }
                        if next == '\x1B' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            }
            continue;
        }

        if matches!(ch, '\n' | '\r' | '\t') {
            if !out.is_empty() && !last_was_space {
                out.push(' ');
                last_was_space = true;
            }
            continue;
        }

        if ch <= '\x1F' || ch == '\x7F' || ('\u{0080}'..='\u{009F}').contains(&ch) {
            continue;
        }

        out.push(ch);
        last_was_space = ch == ' ';
    }

    out.trim_end().to_string()
}

/// Computes terminal display width across UAX #29 extended grapheme clusters.
pub fn display_width(input: &str) -> usize {
    input.graphemes(true).map(UnicodeWidthStr::width).sum()
}

/// Sanitizes and truncates `input` at the end (`prefix…`) on UAX #29 grapheme boundaries.
pub fn truncate_end_graphemes(input: &str, max_width: usize) -> String {
    let clean = sanitize_terminal_text(input);
    if max_width == 0 {
        return String::new();
    }
    if display_width(&clean) <= max_width {
        return clean;
    }
    if max_width == 1 {
        return "…".to_string();
    }

    let budget = max_width - 1;
    let mut out = String::new();
    let mut used = 0usize;
    for g in clean.graphemes(true) {
        let w = UnicodeWidthStr::width(g);
        if used + w > budget {
            break;
        }
        out.push_str(g);
        used += w;
    }
    out.push('…');
    out
}

/// Sanitizes and middle-ellipsizes `input` (`head…tail`) on UAX #29 grapheme boundaries so
/// extensions on **Canonical Filenames** (like `.flac`) stay visible.
pub fn truncate_middle_graphemes(input: &str, max_width: usize) -> String {
    let clean = sanitize_terminal_text(input);
    if max_width == 0 {
        return String::new();
    }
    if display_width(&clean) <= max_width {
        return clean;
    }
    if max_width == 1 {
        return "…".to_string();
    }

    let clusters: Vec<(&str, usize)> = clean
        .graphemes(true)
        .map(|g| (g, UnicodeWidthStr::width(g)))
        .collect();
    let available = max_width - 1;

    // Preserve extension / tail slightly more than head when odd, at least 5 columns when possible.
    let target_tail = available.div_ceil(2).min(available);
    let mut tail_start = clusters.len();
    let mut tail_width = 0usize;
    while tail_start > 0 {
        let (_, w) = clusters[tail_start - 1];
        if tail_width + w > target_tail && tail_start < clusters.len() {
            break;
        }
        if tail_width + w > available {
            break;
        }
        tail_width += w;
        tail_start -= 1;
    }

    let head_budget = available.saturating_sub(tail_width);
    let mut head_end = 0usize;
    let mut head_width = 0usize;
    while head_end < tail_start {
        let (_, w) = clusters[head_end];
        if head_width + w > head_budget {
            break;
        }
        head_width += w;
        head_end += 1;
    }

    let mut out = String::new();
    for (g, _) in &clusters[..head_end] {
        out.push_str(g);
    }
    out.push('…');
    for (g, _) in &clusters[tail_start..] {
        out.push_str(g);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_strips_ansi_osc_and_c0_c1_controls() {
        let raw = "\x1b[31mBlue\x1b[0m\x1b]0;EvilTitle\x07 \r\n\tTrain\u{0085}\u{009B}X";
        assert_eq!(sanitize_terminal_text(raw), "Blue TrainX");
    }

    #[test]
    fn truncate_end_respects_zwj_emoji_combining_and_cjk_widths() {
        let text = "Cafe\u{0301} 東京 👨‍👩‍👧‍👦 Noir";
        let truncated = truncate_end_graphemes(text, 10);
        assert!(display_width(&truncated) <= 10);
        assert!(truncated.ends_with('…'));

        assert_eq!(truncate_end_graphemes("abc", 0), "");
        assert_eq!(truncate_end_graphemes("abcd", 1), "…");
        assert_eq!(truncate_end_graphemes("abc", 3), "abc");
    }

    #[test]
    fn truncate_middle_keeps_extension_and_grapheme_boundaries() {
        let filename = "Miles Davis — Kind of Blue (東京 Mix).flac";
        let truncated = truncate_middle_graphemes(filename, 20);
        assert!(display_width(&truncated) <= 20);
        assert!(truncated.contains('…'));
        assert!(truncated.ends_with(".flac"));

        let zwj = "👨‍👩‍👧‍👦_family_audio_name_long.flac";
        let t2 = truncate_middle_graphemes(zwj, 14);
        assert!(display_width(&t2) <= 14);
        assert!(t2.ends_with(".flac"));
    }
}
