use lomus_cli::tui::state::Breakpoint;
use lomus_cli::tui::wordmark::{WordmarkRaster, cached_raster, compact_raster};
use std::fs;
use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn extract_block(script: &str, name: &str) -> Vec<String> {
    let begin = format!(">>> wordmark:{name}:begin");
    let end = format!("<<< wordmark:{name}:end");
    let mut inside = false;
    let mut lines = Vec::new();
    for line in script.lines() {
        if line.contains(&begin) {
            inside = true;
            continue;
        }
        if line.contains(&end) {
            inside = false;
            continue;
        }
        if inside {
            let start = line
                .find('"')
                .unwrap_or_else(|| panic!("missing opening quote in {name} line: {line}"));
            let finish = line
                .rfind('"')
                .unwrap_or_else(|| panic!("missing closing quote in {name} line: {line}"));
            assert!(finish > start, "empty quoted line in {name}: {line}");
            lines.push(line[start + 1..finish].to_string());
        }
    }
    assert!(!inside, "unclosed wordmark block {name}");
    assert!(!lines.is_empty(), "missing wordmark block {name}");
    lines
}

/// Strips raw ANSI CSI sequences and `${c0}`..`${c3}` / `${cr}` tokens while recording
/// the active lane token for every visible character position.
fn parse_rendered_row(raw: &str) -> (String, Vec<Option<u8>>) {
    let mut text = String::new();
    let mut lanes = Vec::new();
    let mut cur_lane: Option<u8> = None;
    let mut chars = raw.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for c in chars.by_ref() {
                if c == 'm' {
                    break;
                }
            }
            continue;
        }
        if ch == '$' && chars.peek() == Some(&'{') {
            let mut token = String::new();
            chars.next();
            for c in chars.by_ref() {
                if c == '}' {
                    break;
                }
                token.push(c);
            }
            match token.as_str() {
                "c0" => cur_lane = Some(0),
                "c1" => cur_lane = Some(1),
                "c2" => cur_lane = Some(2),
                "c3" => cur_lane = Some(3),
                "cr" => cur_lane = None,
                other => panic!("unexpected color token ${{{other}}} in installer wordmark"),
            }
            continue;
        }
        text.push(ch);
        lanes.push(if ch == ' ' { None } else { cur_lane });
    }

    (text, lanes)
}

fn assert_matches_raster(
    script_name: &str,
    block_name: &str,
    script: &str,
    raster: &WordmarkRaster,
) {
    let expected = raster.static_braille_rows();
    let actual_raw = extract_block(script, block_name);
    assert_eq!(
        actual_raw.len(),
        expected.len(),
        "{script_name} {block_name}: row count drift"
    );

    for (row_idx, (raw_line, (exp_text, exp_lanes))) in
        actual_raw.iter().zip(expected.iter()).enumerate()
    {
        let (act_text, act_lanes) = parse_rendered_row(raw_line);
        assert_eq!(
            act_text, *exp_text,
            "{script_name} {block_name} row {row_idx}: text drift"
        );
        assert_eq!(
            act_lanes, *exp_lanes,
            "{script_name} {block_name} row {row_idx}: lane color drift"
        );
    }
}

#[test]
fn installer_scripts_match_wordmark_static_output_verbatim() {
    let root = repo_root();
    let medium = cached_raster(Breakpoint::Medium).expect("medium raster");
    let compact = compact_raster();

    let install_sh = fs::read_to_string(root.join("scripts/install.sh")).expect("read install.sh");
    let install_ps1 =
        fs::read_to_string(root.join("scripts/install.ps1")).expect("read install.ps1");

    assert_matches_raster("install.sh", "medium", &install_sh, medium);
    assert_matches_raster("install.sh", "compact", &install_sh, compact);
    assert_matches_raster("install.ps1", "medium", &install_ps1, medium);
    assert_matches_raster("install.ps1", "compact", &install_ps1, compact);
}

#[test]
fn installer_scripts_are_noninteractive_and_use_exact_tagline() {
    let root = repo_root();
    let install_sh = fs::read_to_string(root.join("scripts/install.sh")).expect("read install.sh");
    let install_ps1 =
        fs::read_to_string(root.join("scripts/install.ps1")).expect("read install.ps1");

    let tagline = "Your music, bit-exact across every device.";
    let closing = "Next: run `lomus` to set up your first Device.";

    assert!(install_sh.contains(tagline));
    assert!(install_ps1.contains(tagline));
    assert!(install_sh.contains(closing));
    assert!(install_ps1.contains(closing));

    assert!(
        !install_sh.contains("read "),
        "install.sh must not contain interactive `read ` prompts"
    );
    assert!(
        !install_ps1.contains("Read-Host"),
        "install.ps1 must not contain interactive `Read-Host` prompts"
    );
}
