//! Only the probe writes a file's probe: `video_file_media.media_info` (the
//! JSON of vod's `MediaInfo`, which the transcode of a large Matroska file
//! reads its last frames from) and `video_files.probed_at`.
//!
//! The probe (`crates/scan/src/probe.rs`, `probe_and_save`) sets both and
//! saves them with the file row and its tracks in one transaction
//! (`Store::save_video_file`). The scan (`crates/scan/src/walk.rs`) clears
//! both when the file changes. `Store::note_probe_tried` adds one key to the
//! stored JSON, the note that the current prober failed on the file, and
//! leaves the probe as it is. These tests read the workspace's product code
//! and fail when another writer appears, so that it is checked against that
//! rule.
use std::path::{Path, PathBuf};

/// The workspace root.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The product Rust files of the moss crates: not vod (which has no moss
/// database), and no test file, test directory or test helper.
fn product_files() -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut dirs = vec![root().join("src"), root().join("crates")];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("read dir") {
            let path = entry.expect("dir entry").path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if path.is_dir() {
                let skip = matches!(
                    name.as_str(),
                    "tests" | "testing" | "target" | "vod" | "benches" | "examples"
                );
                if !skip {
                    dirs.push(path);
                }
                continue;
            }
            // `*_tests.rs`, `app_tests_*.rs`, `tests.rs`, `testing.rs`.
            let test_file = name.contains("_tests") || name.starts_with("test");
            if !name.ends_with(".rs") || test_file {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("read source");
            let rel = path
                .strip_prefix(root())
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, without_test_modules(&text)));
        }
    }
    assert!(
        out.iter().any(|(rel, _)| rel == "crates/scan/src/probe.rs"),
        "the walk found the probe"
    );
    out
}

/// `text` up to its first inline test module (`#[cfg(test)]` then `mod`).
fn without_test_modules(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let end = lines
        .iter()
        .enumerate()
        .find(|(i, line)| {
            line.trim() == "#[cfg(test)]"
                && lines.get(i + 1).is_some_and(|next| {
                    let next = next.trim_start();
                    (next.starts_with("mod ") || next.starts_with("pub mod "))
                        && next.ends_with('{')
                })
        })
        .map_or(lines.len(), |(i, _)| i);
    lines[..end].join("\n")
}

/// The product files with a match of `pattern`, sorted.
fn files_matching(pattern: &str) -> Vec<String> {
    let re = regex::Regex::new(pattern).unwrap();
    let mut found: Vec<String> = product_files()
        .into_iter()
        .filter(|(_, text)| re.is_match(text))
        .map(|(rel, _)| rel)
        .collect();
    found.sort();
    found
}

/// SQL that writes `video_file_media` is in the store's file write only.
#[test]
fn only_the_file_write_writes_the_stored_probe() {
    assert_eq!(
        files_matching(r"(?i)(insert\s+into|update|delete\s+from)\s+video_file_media\b"),
        ["crates/catalog/src/store.rs"]
    );
}

/// The file write (which writes `media_info` and `probed_at` from the file
/// it is given) is called by the probe and the scan only.
#[test]
fn only_the_probe_and_the_scan_save_a_file() {
    assert_eq!(
        files_matching(r"\.(save_video_file|add_video_file)\s*\("),
        ["crates/scan/src/probe.rs", "crates/scan/src/walk.rs"]
    );
}

/// Only the probe sets a file's probe, and only the scan clears it.
#[test]
fn only_the_probe_sets_the_probe_of_a_file() {
    assert_eq!(
        files_matching(r"\.media_info\s*=[^=]"),
        ["crates/scan/src/probe.rs"]
    );
    assert_eq!(
        files_matching(r"\.media_info\.clear\(\)"),
        ["crates/scan/src/walk.rs"]
    );
    assert_eq!(
        files_matching(r"\.probed_at\s*=[^=]"),
        ["crates/scan/src/probe.rs", "crates/scan/src/walk.rs"]
    );
    // SQL that sets `probed_at`: the file write's UPDATE (its INSERT lists the
    // column in FILE_TABLE_COLS, in the same file).
    assert_eq!(
        files_matching(r"(?i)\bprobed_at\s*=\s*(\?|\$\d|NULL)"),
        ["crates/catalog/src/store.rs"]
    );
}
