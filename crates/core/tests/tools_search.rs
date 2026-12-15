//! Glob and Grep on the PC: ripgrep's rules (hidden and ignored files skipped, binary files
//! skipped) and the output formats of Claude Code's earlier Glob and Grep.

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use kapelle_core::model::Id;
use kapelle_core::machine::output::{Block, ToolOutput};
use kapelle_core::machine::tools::{ReadRecords, ToolContext, run_file_tool};
use serde_json::{Value, json};

struct Tree {
    _tmp: tempfile::TempDir,
    dir: std::path::PathBuf,
}

fn put(dir: &Path, rel: &str, bytes: &[u8], age_secs: u64) {
    let p = dir.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(&p, bytes).unwrap();
    let t = SystemTime::now() - Duration::from_secs(age_secs);
    fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
}

/// Older files have bigger ages.
fn tree() -> Tree {
    let tmp = tempfile::tempdir().unwrap();
    let dir = fs::canonicalize(tmp.path()).unwrap();
    put(&dir, ".gitignore", b"target/\n*.log\n", 900);
    put(&dir, "a.rs", b"fn alpha() {}\nlet Needle = 1;\nlast line\n", 500);
    put(&dir, "src/b.rs", b"one\ntwo needle\nthree\nfour\nfive\nsix needle\nseven\n", 300);
    put(&dir, "notes.txt", b"needle in a txt\n", 100);
    put(&dir, ".hidden/h.rs", b"needle hidden\n", 50);
    put(&dir, "target/t.rs", b"needle ignored\n", 40);
    put(&dir, "x.log", b"needle log\n", 30);
    put(&dir, "bin.dat", b"\0\0needle\0", 20);
    Tree { _tmp: tmp, dir }
}

fn run(t: &Tree, name: &str, input: Value) -> ToolOutput {
    let records = ReadRecords::default();
    let ctx = ToolContext { session: Id::new(), dir: &t.dir, records: &records };
    run_file_tool(name, &input, &ctx).expect("a file tool")
}

fn text(out: &ToolOutput) -> String {
    match &out.blocks[..] {
        [Block::Text(s)] => s.clone(),
        other => panic!("{other:?}"),
    }
}

fn ok(t: &Tree, name: &str, input: Value) -> String {
    let out = run(t, name, input);
    assert!(!out.is_error, "{}", text(&out));
    text(&out)
}

fn p(t: &Tree, rel: &str) -> String {
    t.dir.join(rel).display().to_string()
}

#[test]
fn glob_sorted_by_mtime_newest_first() {
    let t = tree();
    let got = ok(&t, "Glob", json!({"pattern": "**/*.rs"}));
    assert_eq!(got, format!("{}\n{}", p(&t, "src/b.rs"), p(&t, "a.rs")));
    let got = ok(&t, "Glob", json!({"pattern": "*.rs", "path": "src"}));
    assert_eq!(got, p(&t, "src/b.rs"));
}

#[test]
fn glob_honours_gitignore() {
    let t = tree();
    let got = ok(&t, "Glob", json!({"pattern": "**/*"}));
    assert!(!got.contains("target/") && !got.contains("x.log") && !got.contains(".hidden"), "{got}");
    assert!(got.contains("notes.txt") && got.contains("bin.dat"));
}

#[test]
fn glob_caps_at_100_with_truncation_note() {
    let t = tree();
    for i in 0..120 {
        put(&t.dir, &format!("many/f{i}.dat"), b"x", 1000 + i);
    }
    let got = ok(&t, "Glob", json!({"pattern": "many/*.dat"}));
    let lines: Vec<&str> = got.lines().collect();
    assert_eq!(lines.len(), 101);
    assert_eq!(lines[100], "(Results are truncated. Consider using a more specific path or pattern.)");
    assert!(lines[0].ends_with("f0.dat"));
}

#[test]
fn glob_no_match_says_no_files_found() {
    let t = tree();
    assert_eq!(ok(&t, "Glob", json!({"pattern": "**/*.zzz"})), "No files found");
}

#[test]
fn glob_missing_path_is_an_error() {
    let t = tree();
    let out = run(&t, "Glob", json!({"pattern": "*", "path": "nope"}));
    assert!(out.is_error);
    assert!(text(&out).contains("does not exist"));
}

#[test]
fn grep_files_with_matches_default() {
    let t = tree();
    let got = ok(&t, "Grep", json!({"pattern": "needle"}));
    assert_eq!(got, format!("Found 2 files\n{}\n{}", p(&t, "notes.txt"), p(&t, "src/b.rs")));
}

#[test]
fn grep_content_mode_with_line_numbers_and_context() {
    let t = tree();
    let got = ok(&t, "Grep", json!({"pattern": "needle", "path": "src/b.rs", "output_mode": "content", "-C": 1}));
    let f = p(&t, "src/b.rs");
    let want = [
        format!("{f}-1-one"),
        format!("{f}:2:two needle"),
        format!("{f}-3-three"),
        "--".to_string(),
        format!("{f}-5-five"),
        format!("{f}:6:six needle"),
        format!("{f}-7-seven"),
    ];
    assert_eq!(got, want.join("\n"));
    let got = ok(&t, "Grep", json!({"pattern": "needle", "path": "src/b.rs", "output_mode": "content", "-n": false}));
    assert_eq!(got, format!("{f}:two needle\n{f}:six needle"));
    let got = ok(&t, "Grep", json!({"pattern": "needle", "path": "src/b.rs", "output_mode": "content", "-A": 1, "-B": 0}));
    assert!(got.contains(&format!("{f}-3-three")) && !got.contains("-1-one"));
}

#[test]
fn grep_count_mode() {
    let t = tree();
    let got = ok(&t, "Grep", json!({"pattern": "needle", "output_mode": "count"}));
    assert_eq!(got, format!("{}:1\n{}:2\n\nFound 3 total occurrences across 2 files.", p(&t, "notes.txt"), p(&t, "src/b.rs")));
}

#[test]
fn grep_case_insensitive() {
    let t = tree();
    let got = ok(&t, "Grep", json!({"pattern": "needle", "path": "a.rs", "output_mode": "content"}));
    assert_eq!(got, "No matches found");
    let got = ok(&t, "Grep", json!({"pattern": "needle", "path": "a.rs", "output_mode": "content", "-i": true}));
    assert_eq!(got, format!("{}:2:let Needle = 1;", p(&t, "a.rs")));
}

#[test]
fn grep_multiline() {
    let t = tree();
    let pat = r"alpha\(\) \{\}\nlet";
    let plain = run(&t, "Grep", json!({"pattern": pat}));
    assert!(plain.is_error || text(&plain).starts_with("No files found"), "{}", text(&plain));
    let got = ok(&t, "Grep", json!({"pattern": pat, "multiline": true}));
    assert_eq!(got, format!("Found 1 file\n{}", p(&t, "a.rs")));
    let got = ok(&t, "Grep", json!({"pattern": r"alpha.*Needle", "multiline": true, "output_mode": "content"}));
    assert_eq!(got, format!("{f}:1:fn alpha() {{}}\n{f}:2:let Needle = 1;", f = p(&t, "a.rs")));
}

#[test]
fn grep_type_and_glob_filters() {
    let t = tree();
    let got = ok(&t, "Grep", json!({"pattern": "needle", "type": "rust"}));
    assert_eq!(got, format!("Found 1 file\n{}", p(&t, "src/b.rs")));
    let got = ok(&t, "Grep", json!({"pattern": "needle", "glob": "*.txt"}));
    assert_eq!(got, format!("Found 1 file\n{}", p(&t, "notes.txt")));
    let out = run(&t, "Grep", json!({"pattern": "needle", "type": "nosuchtype"}));
    assert!(out.is_error);
}

#[test]
fn grep_head_limit_and_offset() {
    let t = tree();
    let f = p(&t, "src/b.rs");
    let got = ok(&t, "Grep", json!({"pattern": "needle", "output_mode": "content", "head_limit": 1}));
    assert_eq!(got, format!("{}:1:needle in a txt", p(&t, "notes.txt")));
    let got = ok(&t, "Grep", json!({"pattern": "needle", "output_mode": "content", "offset": 1, "head_limit": 1}));
    assert_eq!(got, format!("{f}:2:two needle"));
    let got = ok(&t, "Grep", json!({"pattern": "needle", "head_limit": 1, "offset": 1}));
    assert_eq!(got, format!("Found 1 file\n{f}"));
    let got = ok(&t, "Grep", json!({"pattern": "needle", "output_mode": "count", "head_limit": 1}));
    assert_eq!(got, format!("{}:1\n\nFound 1 total occurrence across 1 file.", p(&t, "notes.txt")));
}

#[test]
fn grep_skips_binary_files() {
    let t = tree();
    let got = ok(&t, "Grep", json!({"pattern": "needle", "glob": "*.dat"}));
    assert_eq!(got, "No files found");
}

#[test]
fn grep_honours_gitignore() {
    let t = tree();
    let got = ok(&t, "Grep", json!({"pattern": "needle", "output_mode": "content"}));
    assert!(!got.contains("ignored") && !got.contains("hidden") && !got.contains("needle log"), "{got}");
}

#[test]
fn grep_bad_regex_and_missing_path_are_errors() {
    let t = tree();
    let out = run(&t, "Grep", json!({"pattern": "(unclosed"}));
    assert!(out.is_error && text(&out).starts_with("Invalid regex pattern"), "{}", text(&out));
    let out = run(&t, "Grep", json!({"pattern": "x", "path": "/no/such/dir"}));
    assert!(out.is_error && text(&out).contains("does not exist"));
}

#[test]
fn grep_long_lines_are_replaced_and_output_is_capped() {
    let t = tree();
    let long = format!("needle {} needle", "x".repeat(600));
    put(&t.dir, "long.txt", format!("{long}\nshort needle\n{}\n", "y".repeat(700)).as_bytes(), 10);
    let f = p(&t, "long.txt");
    let got = ok(&t, "Grep", json!({"pattern": "needle", "path": "long.txt", "output_mode": "content", "-A": 2}));
    assert_eq!(got, format!("{f}:1:[Omitted long line with 2 matches]\n{f}:2:short needle\n{f}-3-[Omitted long context line]"));
    // 3 000 matching lines of 80 bytes pass the 100 000 cap.
    let many: String = (0..3000).map(|i| format!("needle {i:070}\n")).collect();
    put(&t.dir, "many.txt", many.as_bytes(), 10);
    let got = ok(&t, "Grep", json!({"pattern": "needle", "path": "many.txt", "output_mode": "content"}));
    assert!(got.len() <= 100_100 && got.len() > 90_000, "{}", got.len());
    assert!(got.ends_with("\n(Results are truncated. Use head_limit or a narrower pattern.)"));
    // With a head_limit that fits, no note.
    let got = ok(&t, "Grep", json!({"pattern": "needle", "path": "many.txt", "output_mode": "content", "head_limit": 5}));
    assert_eq!(got.lines().count(), 5);
    assert!(!got.contains("truncated"));
}

#[test]
fn star_does_not_cross_a_slash() {
    let t = tree();
    put(&t.dir, "src/deep/c.rs", b"needle\n", 5);
    let got = ok(&t, "Glob", json!({"pattern": "src/*.rs"}));
    assert_eq!(got, p(&t, "src/b.rs"));
    let got = ok(&t, "Glob", json!({"pattern": "src/**/*.rs"}));
    assert_eq!(got, format!("{}\n{}", p(&t, "src/deep/c.rs"), p(&t, "src/b.rs")));
    let got = ok(&t, "Grep", json!({"pattern": "needle", "glob": "src/*.rs"}));
    assert_eq!(got, format!("Found 1 file\n{}", p(&t, "src/b.rs")));
}

#[test]
fn grep_glob_lists_braces_and_negation() {
    let t = tree();
    let got = ok(&t, "Grep", json!({"pattern": "needle", "glob": "*.{rs,txt}"}));
    assert_eq!(got, format!("Found 2 files\n{}\n{}", p(&t, "notes.txt"), p(&t, "src/b.rs")));
    let got = ok(&t, "Grep", json!({"pattern": "needle", "glob": "*.txt,*.rs"}));
    assert!(got.starts_with("Found 2 files"), "{got}");
    let got = ok(&t, "Grep", json!({"pattern": "needle", "glob": "*.rs *.txt !src/*"}));
    assert_eq!(got, format!("Found 1 file\n{}", p(&t, "notes.txt")));
    let got = ok(&t, "Grep", json!({"pattern": "needle", "glob": "!*.txt"}));
    assert!(!got.contains("notes.txt") && got.contains("b.rs"), "{got}");
}

#[test]
fn glob_brace_list() {
    let t = tree();
    let got = ok(&t, "Glob", json!({"pattern": "**/*.{rs,txt}"}));
    assert_eq!(got.lines().count(), 3);
}

#[test]
fn grep_plurals() {
    let t = tree();
    let got = ok(&t, "Grep", json!({"pattern": "needle", "path": "notes.txt", "output_mode": "count"}));
    assert_eq!(got, format!("{}:1\n\nFound 1 total occurrence across 1 file.", p(&t, "notes.txt")));
    let got = ok(&t, "Grep", json!({"pattern": "needle", "path": "src/b.rs", "output_mode": "count"}));
    assert!(got.ends_with("Found 2 total occurrences across 1 file."), "{got}");
}

#[test]
fn glob_absolute_patterns() {
    let t = tree();
    let under = format!("{}/**/*.rs", t.dir.display());
    let got = ok(&t, "Glob", json!({"pattern": under}));
    assert_eq!(got, format!("{}\n{}", p(&t, "src/b.rs"), p(&t, "a.rs")));
    let got = ok(&t, "Glob", json!({"pattern": format!("{}/*.rs", t.dir.display())}));
    assert_eq!(got, p(&t, "a.rs"));
    // Outside the search root: its own leading folder is the root.
    let other = tree();
    let got = ok(&t, "Glob", json!({"pattern": format!("{}/src/*.rs", other.dir.display()), "path": "src"}));
    assert_eq!(got, p(&other, "src/b.rs"));
}

#[test]
fn grep_anchors_without_multiline() {
    let t = tree();
    let got = ok(&t, "Grep", json!({"pattern": "^two", "path": "src/b.rs", "output_mode": "content"}));
    assert_eq!(got, format!("{}:2:two needle", p(&t, "src/b.rs")));
    let got = ok(&t, "Grep", json!({"pattern": "needle$", "path": "src/b.rs", "output_mode": "count"}));
    assert!(got.contains(":2\n"), "{got}");
    let got = ok(&t, "Grep", json!({"pattern": "^needle$", "path": "src/b.rs"}));
    assert_eq!(got, "No files found");
}

#[test]
fn unreadable_files_are_counted() {
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    use std::os::unix::fs::PermissionsExt;
    let t = tree();
    put(&t.dir, "secret.txt", b"needle\n", 5);
    fs::set_permissions(t.dir.join("secret.txt"), fs::Permissions::from_mode(0)).unwrap();
    let got = ok(&t, "Grep", json!({"pattern": "needle", "glob": "*.txt"}));
    assert_eq!(got, format!("Found 1 file\n{}\n(1 file couldn't be read.)", p(&t, "notes.txt")));
    fs::set_permissions(t.dir.join("secret.txt"), fs::Permissions::from_mode(0o644)).unwrap();
}
