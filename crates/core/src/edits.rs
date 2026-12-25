//! An agent's edit of a file before it lands: the file as it would be, and what the user's own
//! version of it answers the agent. Each tool's edit is made as that tool makes it: Claude Code's
//! `Edit` and `Write`, Kapelle's own of those names, Antigravity's `edit_file` and `write_file`, and
//! one file's part of a Codex patch.

use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};

/// Claude Code's own tools that change a file (Kapelle's, for a project on another computer, are
/// named `mcp__kapelle__…`).
pub const EDITS: [&str; 3] = ["Edit", "Write", "NotebookEdit"];

pub fn is_edit(tool: &str) -> bool {
    EDITS.contains(&tool)
}

/// Kapelle's own, as their approvals name them.
pub const KAPELLE_EDIT: &str = "mcp__kapelle__Edit";
pub const KAPELLE_WRITE: &str = "mcp__kapelle__Write";

/// Antigravity's own tools that change a file (agy 1.6.4).
pub const AGY_EDITS: [&str; 2] = [AGY_EDIT, AGY_WRITE];
const AGY_EDIT: &str = "edit_file";
const AGY_WRITE: &str = "write_file";

/// One file's part of a Codex patch, whose input is that change as Codex tells it: `{path, kind:
/// {type, move_path}, diff}`.
pub const PATCH: &str = "apply_patch";

/// The file an edit names.
pub fn path_of(input: &Value) -> Option<&str> {
    ["file_path", "notebook_path", "Path", "path", "TargetFile"].iter().find_map(|field| input[*field].as_str())
}

/// Where a file's part of a Codex patch puts the file, if it moves it.
pub fn moved_to(input: &Value) -> Option<&str> {
    input["kind"]["move_path"].as_str()
}

/// Whether a file's part of a Codex patch takes the file away.
pub fn deletes(input: &Value) -> bool {
    input["kind"]["type"] == "delete"
}

/// Whether what `tool` makes of a file is a text the user may change: not of a file it takes away
/// or moves.
pub fn is_text(tool: &str, input: &Value) -> bool {
    tool != PATCH || !deletes(input) && moved_to(input).is_none()
}

/// What an edit does to its file's text.
enum Change<'a> {
    Whole(&'a str),
    /// `line`: taking a line's text out takes its line break too, as Claude Code does it.
    Replace { old: &'a str, new: &'a str, every: bool, line: bool },
    Hunks(&'a str),
}

fn change<'a>(tool: &str, input: &'a Value) -> Result<Change<'a>, String> {
    let text = |field: &str| input[field].as_str();
    let whole = |field: &str| text(field).map(Change::Whole).ok_or_else(|| "The change doesn't say what to write.".to_string());
    let replace = |old: &str, new: &str, every: &str, line: bool| match (text(old), text(new)) {
        (Some(old), Some(new)) => Ok(Change::Replace { old, new, every: input[every].as_bool() == Some(true), line }),
        _ => Err("The change doesn't say what to replace.".to_string()),
    };
    match tool {
        "Write" | KAPELLE_WRITE => whole("content"),
        AGY_WRITE => whole("Content"),
        "Edit" => replace("old_string", "new_string", "replace_all", true),
        KAPELLE_EDIT => replace("old_string", "new_string", "replace_all", false),
        AGY_EDIT => replace("Target", "Replacement", "AllowMultiple", false),
        PATCH => match input["kind"]["type"].as_str() {
            Some("add") => whole("diff"),
            Some("delete") => Ok(Change::Whole("")),
            _ => text("diff").map(Change::Hunks).ok_or_else(|| "The change doesn't say what it changes.".to_string()),
        },
        "NotebookEdit" => Err("A notebook's cells can't be changed here.".into()),
        _ => Err("Kapelle can't tell what this makes of the file.".into()),
    }
}

/// Where `path`, as an agent working in `folder` names it, really is: its links followed, as far as
/// it is there; the rest of it, of a file or folder not made yet, as it is written.
pub fn place(folder: &Path, path: &str) -> PathBuf {
    let mut at = PathBuf::from("/");
    for part in folder.join(path).components() {
        match part {
            Component::ParentDir => drop(at.pop()),
            Component::Normal(name) => {
                at.push(name);
                at = std::fs::canonicalize(&at).unwrap_or(at);
            }
            _ => {}
        }
    }
    at
}

/// Where the entry `path` names is: as `place`, but a link itself, not what it leads to. What a file
/// is deleted or moved by.
pub fn entry(folder: &Path, path: &str) -> PathBuf {
    let whole = folder.join(path);
    match (whole.parent(), whole.file_name()) {
        (Some(parent), Some(name)) => place(parent, "").join(name),
        _ => place(folder, path),
    }
}

/// Whether `tool` with `input` puts its text, or nothing, in place of all its file holds, whatever
/// that is by then: what is replaced in a file has to be there still. Not Claude Code's own `Write`,
/// which it refuses itself over a file that changed since it read it.
pub fn is_whole(tool: &str, input: &Value) -> bool {
    match tool {
        "Write" => false,
        KAPELLE_WRITE | AGY_WRITE => true,
        PATCH => input["kind"]["type"] != "update",
        // Nothing Kapelle knows of it says otherwise.
        _ => change(tool, input).is_err(),
    }
}

/// A file and what an edit would make of it, both with `\n` line endings.
#[derive(Clone, Debug, PartialEq)]
pub struct Proposal {
    pub before: String,
    pub after: String,
    /// The first line that differs, counted from 0.
    pub first_line: usize,
    /// The file's lines end in `\r\n`.
    pub crlf: bool,
}

/// What `tool` with `input` would make of `file` (its bytes now; `None`: there is no such file).
/// `Err` says, for the user, why its text can't be shown to be changed here.
pub fn propose(tool: &str, input: &Value, file: Option<&[u8]>) -> Result<Proposal, String> {
    let text = std::str::from_utf8(file.unwrap_or_default()).map_err(|_| "The file isn't UTF-8 text.")?;
    // How Claude Code takes these isn't known: what is typed might not land as typed.
    if text.starts_with('\u{feff}') {
        return Err("The file starts with a byte order mark.".into());
    }
    let breaks = text.matches('\n').count();
    let crlf = breaks > 0 && text.matches("\r\n").count() == breaks;
    if text.contains('\r') && !crlf {
        return Err("The file's lines end in more than one way.".into());
    }
    let before = text.replace("\r\n", "\n");
    // How agy ends the lines it puts into such a file isn't known.
    if crlf && AGY_EDITS.contains(&tool) {
        return Err("The file's lines end in \\r\\n.".into());
    }
    let after = match change(tool, input)? {
        Change::Whole(text) => text.replace("\r\n", "\n"),
        Change::Hunks(diff) => patched(&before, &diff.replace("\r\n", "\n")).ok_or("The change doesn't fit the file as it is now.")?,
        Change::Replace { old, new, every, line } => {
            let new = &new.replace("\r\n", "\n");
            let whole = format!("{old}\n");
            let old = if line && new.is_empty() && !old.is_empty() && !old.ends_with('\n') && before.contains(&whole) { &whole } else { old };
            match (old, before.matches(old).count()) {
                ("", _) if before.is_empty() => new.to_string(),
                ("", _) => return Err("The change is of an empty file, and this one isn't.".into()),
                (_, 0) => return Err("What the change replaces isn't in the file.".into()),
                (_, 1) => before.replacen(old, new, 1),
                _ if every => before.replace(old, new),
                _ => return Err("What the change replaces is in the file more than once.".into()),
            }
        }
    };
    let first_line = before.split('\n').zip(after.split('\n')).take_while(|(a, b)| a == b).count();
    Ok(Proposal { before, after, first_line, crlf })
}

/// What the text the user leaves answers the agent.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// It is the agent's own.
    AsWritten,
    /// It is the file as it was: nothing is to change.
    Kept,
    /// The tool's input, to make it so.
    Changed(Value),
}

/// The outcome of `text` in place of what `proposal`, made of `tool` with `input`, would make.
pub fn outcome(tool: &str, input: &Value, proposal: &Proposal, text: &str) -> Outcome {
    if text == proposal.after {
        return Outcome::AsWritten;
    }
    // An empty text over nothing is an empty file to be made, unless there is one already.
    if text == proposal.before && !text.is_empty() {
        return Outcome::Kept;
    }
    let file = &input["file_path"];
    Outcome::Changed(match tool {
        // Written as it is given, where an Edit keeps the file's line endings itself.
        "Write" | KAPELLE_WRITE => json!({ "file_path": file, "content": with_endings(text, proposal.crlf) }),
        // Put over the agent's own by its hook, field by field.
        AGY_WRITE => json!({ "Content": text }),
        AGY_EDIT => json!({ "Target": proposal.before, "Replacement": text }),
        // Written by Kapelle.
        PATCH => json!({ "path": input["path"], "content": text }),
        _ => json!({ "file_path": file, "old_string": proposal.before, "new_string": text }),
    })
}

/// `text`, which has `\n`, with the line endings of its file.
pub fn with_endings(text: &str, crlf: bool) -> String {
    if crlf { text.replace('\n', "\r\n") } else { text.to_string() }
}

/// `before` with the hunks of the unified diff `diff` made in it; `None` if one doesn't fit: each is
/// looked for where it says it is, else where its lines are, if that is one place only.
fn patched(before: &str, diff: &str) -> Option<String> {
    let lines: Vec<&str> = before.split_inclusive('\n').collect();
    let mut out = String::new();
    // How many of `lines` are in `out`, or taken out.
    let mut done = 0;
    let mut hunks: Vec<(usize, Vec<(char, String)>)> = Vec::new();
    for line in diff.split_inclusive('\n') {
        let bare = line.strip_suffix('\n').unwrap_or(line);
        if let Some(header) = bare.strip_prefix("@@") {
            // `@@ -12,3 +12,4 @@`: the first line it is about, counted from 1; for one that only
            // puts lines in, the line before them.
            let old = header.trim_start().strip_prefix('-')?.split([' ', '@']).next()?;
            let (first, count) = old.split_once(',').unwrap_or((old, "1"));
            let first: usize = first.parse().ok()?;
            hunks.push((if count == "0" { first } else { first.saturating_sub(1) }, Vec::new()));
            continue;
        }
        let Some((_, hunk)) = hunks.last_mut() else {
            // The file's headers.
            continue;
        };
        match bare.chars().next() {
            // "\ No newline at end of file", of the line before.
            Some('\\') => drop(hunk.last_mut()?.1.pop()),
            Some(kind @ (' ' | '-' | '+')) => hunk.push((kind, format!("{}\n", &bare[1..]))),
            // An empty line whose space was trimmed.
            None => hunk.push((' ', "\n".into())),
            _ => return None,
        }
    }
    for (first, hunk) in hunks {
        let old: Vec<&str> = hunk.iter().filter(|(kind, _)| *kind != '+').map(|(_, line)| line.as_str()).collect();
        // The file's last line may have no break where the diff's has.
        let same = |line: &str, wanted: &str| line == wanted || line.trim_end_matches('\n') == wanted.trim_end_matches('\n');
        let fits = |at: usize| at >= done && at + old.len() <= lines.len() && lines[at..].iter().zip(&old).all(|(line, wanted)| same(line, wanted));
        let at = if fits(first) {
            first
        } else {
            let mut places = (done..=lines.len()).filter(|at| !old.is_empty() && fits(*at));
            let only = places.next()?;
            if places.next().is_some() {
                return None;
            }
            only
        };
        out.extend(lines[done..at].iter().copied());
        done = at;
        for (kind, line) in &hunk {
            match kind {
                '-' => done += 1,
                ' ' => {
                    out.push_str(lines[done]);
                    done += 1;
                }
                _ => {
                    // After a last line that had no break.
                    if !out.is_empty() && !out.ends_with('\n') {
                        out.push('\n');
                    }
                    out.push_str(line);
                }
            }
        }
    }
    out.extend(lines[done..].iter().copied());
    Some(out)
}

/// What a result's `structuredPatch` says landed, as `window::change` writes a diff: its hunks,
/// parted by `@@`.
pub fn landed(patch: &Value) -> Option<String> {
    let hunks: Vec<String> = patch
        .as_array()?
        .iter()
        .filter_map(|hunk| {
            let lines: Vec<&str> = hunk["lines"].as_array()?.iter().filter_map(Value::as_str).collect();
            Some(lines.join("\n"))
        })
        .collect();
    (!hunks.is_empty()).then(|| hunks.join("\n@@\n"))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn edit(old: &str, new: &str) -> Value {
        json!({ "file_path": "/w/a.rs", "old_string": old, "new_string": new, "replace_all": false })
    }

    fn made(tool: &str, input: &Value, file: &str) -> Proposal {
        propose(tool, input, Some(file.as_bytes())).unwrap()
    }

    #[test]
    fn an_edit_is_made_as_claude_code_makes_it() {
        let p = made("Edit", &edit("two", "2\n2"), "one\ntwo\nthree");
        assert_eq!((p.before.as_str(), p.after.as_str(), p.first_line), ("one\ntwo\nthree", "one\n2\n2\nthree", 1));
        let mut all = edit("a", "b");
        assert!(propose("Edit", &all, Some(b"a a")).is_err(), "there twice: it would be refused");
        all["replace_all"] = json!(true);
        assert_eq!(made("Edit", &all, "a a").after, "b b");
        assert!(propose("Edit", &edit("none", "x"), Some(b"a")).is_err());
        assert!(propose("Edit", &edit("a", "b"), None).is_err(), "no such file");
        // The first line that differs, not the first the edit names.
        assert_eq!(made("Edit", &edit("x\ny\nz", "x\ny\nq"), "x\ny\nz").first_line, 2);
    }

    /// Tried live (2.1.355): a line's text taken out takes its line break too.
    #[test]
    fn text_taken_out_takes_its_line_break() {
        assert_eq!(made("Edit", &edit("two", ""), "one\ntwo\nthree\n").after, "one\nthree\n");
        assert_eq!(made("Edit", &edit("two\n", ""), "one\ntwo\n\nthree\n").after, "one\n\nthree\n", "no more than it names");
        assert_eq!(made("Edit", &edit("two", ""), "one\ntwo").after, "one\n", "there is none to take");
        assert_eq!(made("Edit", &edit(" two", ""), "one two three").after, "one three");
    }

    #[test]
    fn a_write_is_the_whole_file() {
        let write = json!({ "file_path": "/w/a.rs", "content": "new\n" });
        let p = made("Write", &write, "old\n");
        assert_eq!((p.before.as_str(), p.after.as_str()), ("old\n", "new\n"));
        let p = propose("Write", &write, None).unwrap();
        assert_eq!((p.before.as_str(), p.after.as_str(), p.first_line), ("", "new\n", 0));
    }

    #[test]
    fn an_empty_old_string_makes_a_file_or_fills_an_empty_one() {
        assert_eq!(propose("Edit", &edit("", "new"), None).unwrap().after, "new");
        assert_eq!(made("Edit", &edit("", "new"), "").after, "new");
        assert!(propose("Edit", &edit("", "new"), Some(b"old")).is_err());
    }

    #[test]
    fn what_has_no_editor() {
        for (tool, input, file) in [
            ("NotebookEdit", json!({ "notebook_path": "/w/a.ipynb", "new_source": "x" }), &b"{}"[..]),
            ("Edit", edit("a", "b"), b"a\xff"),
            ("Edit", edit("a", "b"), b"a\r\nb\n"),
            ("Edit", edit("a", "b"), "\u{feff}a".as_bytes()),
        ] {
            let why = propose(tool, &input, Some(file)).unwrap_err();
            assert!(why.ends_with('.') && why.len() > 10, "{why}");
        }
    }

    #[test]
    fn the_text_says_the_outcome() {
        let input = edit("two", "2");
        let p = made("Edit", &input, "one\ntwo\n");
        assert_eq!(outcome("Edit", &input, &p, "one\n2\n"), Outcome::AsWritten);
        assert_eq!(outcome("Edit", &input, &p, "one\ntwo\n"), Outcome::Kept);
        assert!(matches!(outcome("Edit", &input, &p, "mine"), Outcome::Changed(_)));
        // An empty file made instead of one with something in it isn't a refusal.
        let write = json!({ "file_path": "/w/a.rs", "content": "new" });
        let p = propose("Write", &write, None).unwrap();
        let Outcome::Changed(input) = outcome("Write", &write, &p, "") else { panic!() };
        assert_eq!(input["content"], "");
    }

    #[test]
    fn a_changed_edit_replaces_the_whole_file() {
        let mut input = edit("a", "b");
        input["replace_all"] = json!(true);
        let p = made("Edit", &input, "a\na");
        let Outcome::Changed(sent) = outcome("Edit", &input, &p, "c\na") else { panic!() };
        assert_eq!(sent, json!({ "file_path": "/w/a.rs", "old_string": "a\na", "new_string": "c\na" }));
        let write = json!({ "file_path": "/w/a.rs", "content": "new\n" });
        let p = made("Write", &write, "old\n");
        assert_eq!(outcome("Write", &write, &p, "mine\n"), Outcome::Changed(json!({ "file_path": "/w/a.rs", "content": "mine\n" })));
        // The file isn't there, or is empty: an Edit has nothing to replace but nothing.
        let input = edit("", "new");
        let p = propose("Edit", &input, None).unwrap();
        assert_eq!(outcome("Edit", &input, &p, "mine"), Outcome::Changed(json!({ "file_path": "/w/a.rs", "old_string": "", "new_string": "mine" })));
    }

    #[test]
    fn line_endings() {
        let input = edit("two", "2");
        let p = made("Edit", &input, "one\r\ntwo\r\n");
        assert_eq!((p.before.as_str(), p.after.as_str(), p.crlf), ("one\ntwo\n", "one\n2\n", true));
        let Outcome::Changed(sent) = outcome("Edit", &input, &p, "one\nmine\n") else { panic!() };
        assert_eq!((sent["old_string"].as_str(), sent["new_string"].as_str()), (Some("one\ntwo\n"), Some("one\nmine\n")));
        let write = json!({ "file_path": "/w/a.rs", "content": "new\n" });
        let p = made("Write", &write, "one\r\n");
        let Outcome::Changed(sent) = outcome("Write", &write, &p, "mine\ntwo") else { panic!() };
        assert_eq!(sent["content"], "mine\r\ntwo");
    }

    #[test]
    fn ends_are_kept() {
        let input = edit("b", "c");
        let p = made("Edit", &input, "a\nb");
        assert_eq!(p.after, "a\nc");
        let Outcome::Changed(sent) = outcome("Edit", &input, &p, "") else { panic!() };
        assert_eq!(sent["new_string"], "");
    }

    #[test]
    fn a_patch_is_a_diff() {
        let patch = json!([{ "oldStart": 1, "oldLines": 2, "newStart": 1, "newLines": 2, "lines": [" a", "-b", "+c"] }]);
        assert_eq!(landed(&patch).unwrap(), " a\n-b\n+c");
        let two = json!([{ "lines": ["-a"] }, { "oldStart": 9, "oldLines": 1, "newStart": 8, "newLines": 1, "lines": ["+b"] }]);
        assert_eq!(landed(&two).unwrap(), "-a\n@@\n+b");
        assert_eq!(landed(&json!([])), None);
        assert_eq!(landed(&Value::Null), None);
    }

    #[test]
    fn a_file_is_where_its_links_lead() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("w/src")).unwrap();
        std::fs::create_dir(root.join("away")).unwrap();
        std::os::unix::fs::symlink(root.join("away"), root.join("w/out")).unwrap();
        std::os::unix::fs::symlink(root.join("w"), root.join("in")).unwrap();
        let w = root.join("w");
        for (path, at) in [("src/a.rs", "w/src/a.rs"), ("src/new/../b.rs", "w/src/b.rs"), ("../c", "c"), ("out/d", "away/d"), ("out/../e", "e"), ("", "w")] {
            assert_eq!(place(&w, path), root.join(at), "{path}");
        }
        assert_eq!(place(&root.join("in"), "src/a.rs"), root.join("w/src/a.rs"));
        assert_eq!(place(&w, root.join("in/x").to_str().unwrap()), root.join("w/x"));
        // A link that is deleted is the link.
        std::fs::write(w.join("real.md"), "x").unwrap();
        std::os::unix::fs::symlink("real.md", w.join("link.md")).unwrap();
        assert_eq!((place(&w, "link.md"), entry(&w, "link.md")), (w.join("real.md"), w.join("link.md")));
        assert_eq!(entry(&root.join("in"), "src/../link.md"), w.join("link.md"));
        assert!(!place(&w, root.join("wider/x").to_str().unwrap()).starts_with(place(&w, "")));
    }

    fn patch(kind: &str, diff: &str) -> Value {
        json!({ "path": "/w/a.rs", "kind": { "type": kind, "move_path": null }, "diff": diff })
    }

    #[test]
    fn a_codex_patch_is_made_file_by_file() {
        let file = "one\ntwo\nthree\nfour\nfive\nsix\nseven\n";
        let after = |diff: &str, file: &str| propose(PATCH, &patch("update", diff), Some(file.as_bytes())).map(|p| p.after);
        assert_eq!(after("@@ -1,2 +1,2 @@\n-one\n+1\n two\n@@ -6,2 +6,3 @@\n six\n+6.5\n seven\n", file).unwrap(), "1\ntwo\nthree\nfour\nfive\nsix\n6.5\nseven\n");
        // Lines above it came or went since: found by what it says, if it is there once.
        assert_eq!(after("@@ -2,2 +2,2 @@\n-six\n+6\n seven\n", file).unwrap(), "one\ntwo\nthree\nfour\nfive\n6\nseven\n");
        assert!(after("@@ -9,1 +9,1 @@\n-a\n+b\n", "a\nx\na\n").is_err(), "in two places");
        assert!(after("@@ -1,1 +1,1 @@\n-gone\n+b\n", file).is_err());
        // Only putting in; into an empty file; and ends without a line break.
        assert_eq!(after("@@ -1,0 +2,1 @@\n+1.5\n", file).unwrap(), "one\n1.5\ntwo\nthree\nfour\nfive\nsix\nseven\n");
        assert_eq!(after("@@ -0,0 +1,1 @@\n+new\n", "").unwrap(), "new\n");
        assert_eq!(after("@@ -1,2 +1,2 @@\n a\n-b\n\\ No newline at end of file\n+c\n\\ No newline at end of file\n", "a\nb").unwrap(), "a\nc");
        assert_eq!(after("@@ -2,1 +2,2 @@\n b\n+c\n", "a\nb").unwrap(), "a\nb\nc\n");
        // Its lines keep their endings.
        let p = propose(PATCH, &patch("update", "@@ -1,1 +1,1 @@\n-a\n+b\n"), Some(b"a\r\nc\r\n")).unwrap();
        assert_eq!((p.after.as_str(), p.crlf, with_endings(&p.after, p.crlf).as_str()), ("b\nc\n", true, "b\r\nc\r\n"));
        let p = propose(PATCH, &patch("update", "@@ -1,1 +1,1 @@\r\n-a\r\n+b\r\n"), Some(b"a\r\nc\r\n")).unwrap();
        assert_eq!(p.after, "b\nc\n", "said with the file's own endings");
        let new = patch("add", "new\ntext\n");
        assert_eq!(propose(PATCH, &new, None).unwrap().after, "new\ntext\n");
        let p = propose(PATCH, &new, None).unwrap();
        assert_eq!(outcome(PATCH, &new, &p, "mine\n"), Outcome::Changed(json!({ "path": "/w/a.rs", "content": "mine\n" })));
        let gone = patch("delete", "old\n");
        assert_eq!(propose(PATCH, &gone, Some(b"old\n")).unwrap().after, "");
        assert!(deletes(&gone) && !is_text(PATCH, &gone) && is_text(PATCH, &new) && is_text("Edit", &gone));
        let moved = json!({ "path": "/w/a.rs", "kind": { "type": "update", "move_path": "/w/b.rs" }, "diff": "" });
        assert_eq!((moved_to(&moved), is_text(PATCH, &moved)), (Some("/w/b.rs"), false));
        assert_eq!(propose(PATCH, &moved, Some(b"a\n")).unwrap().after, "a\n");
    }

    #[test]
    fn what_goes_over_a_whole_file() {
        assert!(!is_whole("Write", &json!({})), "Claude Code sees to that");
        assert!(is_whole(KAPELLE_WRITE, &json!({})) && is_whole(PATCH, &patch("add", "")) && is_whole(PATCH, &patch("delete", "")) && is_whole("replace_file_content", &json!({})));
        assert!(!is_whole("Edit", &edit("a", "b")) && !is_whole(PATCH, &patch("update", "")));
    }

    #[test]
    fn antigravitys_edits() {
        let input = json!({ "Path": "/w/a.rs", "Target": "two", "Replacement": "" });
        let p = made(AGY_EDIT, &input, "one\ntwo\nthree\n");
        assert_eq!(p.after, "one\n\nthree\n", "its line break stays");
        assert_eq!(outcome(AGY_EDIT, &input, &p, "mine"), Outcome::Changed(json!({ "Target": "one\ntwo\nthree\n", "Replacement": "mine" })));
        let write = json!({ "Path": "/w/b.rs", "Content": "x" });
        let p = propose(AGY_WRITE, &write, None).unwrap();
        assert_eq!((path_of(&write), p.after.as_str(), outcome(AGY_WRITE, &write, &p, "y")), (Some("/w/b.rs"), "x", Outcome::Changed(json!({ "Content": "y" }))));
        assert!(propose(AGY_EDIT, &input, Some(b"two\r\n")).is_err());
    }

    #[test]
    fn kapelles_own_edits_take_no_line_break_with_them() {
        assert_eq!(made(KAPELLE_EDIT, &edit("two", ""), "one\ntwo\nthree\n").after, "one\n\nthree\n");
        let write = json!({ "file_path": "/w/a.rs", "content": "new\n" });
        let p = made(KAPELLE_WRITE, &write, "one\r\n");
        let Outcome::Changed(sent) = outcome(KAPELLE_WRITE, &write, &p, "mine\n") else { panic!() };
        assert_eq!(sent["content"], "mine\r\n");
    }

    #[test]
    fn only_claude_codes_own_edits_are_edits() {
        assert!(is_edit("Edit") && is_edit("Write") && is_edit("NotebookEdit"));
        assert!(!is_edit("Bash") && !is_edit("mcp__kapelle__Edit") && !is_edit("Read"));
        assert_eq!(path_of(&edit("a", "b")), Some("/w/a.rs"));
        assert_eq!(path_of(&json!({ "notebook_path": "/n" })), Some("/n"));
        assert_eq!(path_of(&json!({})), None);
    }
}
