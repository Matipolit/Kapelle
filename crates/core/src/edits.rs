//! An agent's edit of a file before it lands: the file as it would be, and what the user's own
//! version of it answers the agent. Claude Code's `Edit` and `Write`, made as it makes them.

use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};

/// Claude Code's own tools that change a file (Kapelle's, for a project on another computer, are
/// named `mcp__kapelle__…`).
pub const EDITS: [&str; 3] = ["Edit", "Write", "NotebookEdit"];

pub fn is_edit(tool: &str) -> bool {
    EDITS.contains(&tool)
}

/// The file an edit names.
pub fn path_of(input: &Value) -> Option<&str> {
    input["file_path"].as_str().or_else(|| input["notebook_path"].as_str())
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
    let after = match tool {
        "Write" => input["content"].as_str().ok_or("The change doesn't say what to write.")?.replace("\r\n", "\n"),
        "Edit" => {
            let (Some(old), Some(new)) = (input["old_string"].as_str(), input["new_string"].as_str()) else {
                return Err("The change doesn't say what to replace.".into());
            };
            let new = &new.replace("\r\n", "\n");
            // Taking a line's text out takes its line break too, as Claude Code does it.
            let whole = format!("{old}\n");
            let old = if new.is_empty() && !old.is_empty() && !old.ends_with('\n') && before.contains(&whole) { &whole } else { old };
            match (old, before.matches(old).count()) {
                ("", _) if before.is_empty() => new.to_string(),
                ("", _) => return Err("The change is of an empty file, and this one isn't.".into()),
                (_, 0) => return Err("What the change replaces isn't in the file.".into()),
                (_, 1) => before.replacen(old, new, 1),
                _ if input["replace_all"].as_bool() == Some(true) => before.replace(old, new),
                _ => return Err("What the change replaces is in the file more than once.".into()),
            }
        }
        _ => return Err("A notebook's cells can't be changed here.".into()),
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
    Outcome::Changed(if tool == "Write" {
        // Written as it is given, where an Edit keeps the file's line endings itself.
        let content = if proposal.crlf { text.replace('\n', "\r\n") } else { text.to_string() };
        json!({ "file_path": file, "content": content })
    } else {
        json!({ "file_path": file, "old_string": proposal.before, "new_string": text })
    })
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
        assert!(!place(&w, root.join("wider/x").to_str().unwrap()).starts_with(place(&w, "")));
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
