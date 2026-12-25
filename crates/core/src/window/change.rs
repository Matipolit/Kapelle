//! What a file change changed, as the chat shows it opened: the lines it
//! took out and put in, worked out from what the tool was given (Claude
//! Code's `Edit`, `Write` and `NotebookEdit`, and Kapelle's own), so that
//! every chat has it, old ones too.

use serde::Serialize;
use serde_json::Value;

/// Lines next to each other that were all taken out, or all put in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Run {
    /// Its first line, counted from 0, and how many.
    pub first: usize,
    pub count: usize,
    pub added: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    /// A unified diff's body: each line `+`, `-` or ` ` and the line.
    pub diff: String,
    /// Every occurrence of the old text was replaced, not just one.
    pub every: bool,
}

/// Past this many lines on both sides of what an edit changed, working out
/// which of them it kept would take too long: the lines between the kept
/// ends are shown as taken out, then put in.
const LIMIT: usize = 2000;

/// The change a file-changing tool's input asks for; `None` for an input
/// that isn't one (or was cut off, so it isn't JSON any more).
pub fn of_input(input: &str) -> Option<Change> {
    let input: Value = serde_json::from_str(input).ok()?;
    // What the user made of an edit before it landed: the diff itself (`edits::landed`).
    if let Some(landed) = input["landed"].as_str() {
        return Some(Change { diff: landed.to_string(), every: false });
    }
    if let (Some(old), Some(new)) = (input["old_string"].as_str(), input["new_string"].as_str()) {
        return Some(Change { diff: lines(old, new), every: input["replace_all"].as_bool() == Some(true) });
    }
    // Antigravity's.
    if let (Some(old), Some(new)) = (input["Target"].as_str(), input["Replacement"].as_str()) {
        return Some(Change { diff: lines(old, new), every: input["AllowMultiple"].as_bool() == Some(true) });
    }
    // A notebook's deleted cell: what it held isn't said.
    let written = match input["content"].as_str().or_else(|| input["Content"].as_str()) {
        Some(content) => content,
        None if input["edit_mode"].as_str() != Some("delete") => input["new_source"].as_str()?,
        None => return None,
    };
    Some(Change { diff: lines("", written), every: false })
}

/// `old` turned into `new`, line by line.
pub fn lines(old: &str, new: &str) -> String {
    let (old, new): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    // The lines at either end that it kept as they were.
    let start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let end = old[start..].iter().rev().zip(new[start..].iter().rev()).take_while(|(a, b)| a == b).count();
    let mut out = Vec::with_capacity(old.len() + new.len());
    out.extend(old[..start].iter().map(|line| format!(" {line}")));
    middle(&old[start..old.len() - end], &new[start..new.len() - end], &mut out);
    out.extend(old[old.len() - end..].iter().map(|line| format!(" {line}")));
    out.join("\n")
}

/// The lines `diff` puts in, in runs, by where they are in the new text: the first, counted from
/// 0, and how many.
pub fn put_in(diff: &str) -> Vec<(usize, usize)> {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (at, line) in diff.lines().filter(|line| !line.starts_with('-')).enumerate() {
        match runs.last_mut() {
            _ if !line.starts_with('+') => {}
            Some((first, count)) if *first + *count == at => *count += 1,
            _ => runs.push((at, 1)),
        }
    }
    runs
}

/// `diff` with only the lines it changes and `around` of those next to them; `@@` stands for what
/// is left out between.
pub fn near(diff: &str, around: usize) -> String {
    let lines: Vec<&str> = diff.lines().collect();
    let changed: Vec<usize> = (0..lines.len()).filter(|&at| !lines[at].starts_with(' ')).collect();
    let mut out: Vec<&str> = Vec::new();
    let mut shown = 0;
    for at in changed {
        let from = at.saturating_sub(around).max(shown);
        if from > shown && !out.is_empty() {
            out.push("@@");
        }
        let to = (at + around + 1).min(lines.len());
        // Up to this change; what is after it goes with the next, or ends it.
        out.extend(&lines[from.min(to)..to]);
        shown = shown.max(to);
    }
    out.join("\n")
}

/// What lies between the kept ends: the longest run of lines both have is
/// kept, and in each stretch between, what was taken out comes first.
fn middle(old: &[&str], new: &[&str], out: &mut Vec<String>) {
    if old.len() * new.len() > LIMIT * LIMIT {
        out.extend(old.iter().map(|line| format!("-{line}")));
        out.extend(new.iter().map(|line| format!("+{line}")));
        return;
    }
    // `lcs[i][j]`: the longest run in common of `old[i..]` and `new[j..]`.
    let mut lcs = vec![vec![0u32; new.len() + 1]; old.len() + 1];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            lcs[i][j] = if old[i] == new[j] { lcs[i + 1][j + 1] + 1 } else { lcs[i + 1][j].max(lcs[i][j + 1]) };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < old.len() || j < new.len() {
        if i < old.len() && j < new.len() && old[i] == new[j] {
            out.push(format!(" {}", old[i]));
            (i, j) = (i + 1, j + 1);
        } else if j == new.len() || (i < old.len() && lcs[i + 1][j] >= lcs[i][j + 1]) {
            out.push(format!("-{}", old[i]));
            i += 1;
        } else {
            out.push(format!("+{}", new[j]));
            j += 1;
        }
    }
}

/// The stretches of lines a diff took out or put in, for tinting. A
/// unified diff's file headers (`--- a/x` then `+++ b/x`) aren't changes;
/// a diff of Kapelle's own has none, so there `--- ` is a removed `-- `.
pub fn runs(diff: &str) -> Vec<Run> {
    let lines: Vec<&str> = diff.lines().collect();
    let unified = is_unified(diff);
    let header = |at: usize| {
        unified
            && match lines[at] {
                line if line.starts_with("--- ") => lines.get(at + 1).is_some_and(|next| next.starts_with("+++ ")),
                line if line.starts_with("+++ ") => at > 0 && lines[at - 1].starts_with("--- "),
                _ => false,
            }
    };
    let mut out: Vec<Run> = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        let added = match line.as_bytes().first() {
            Some(b'+') => true,
            Some(b'-') => false,
            _ => continue,
        };
        if header(at) {
            continue;
        }
        match out.last_mut() {
            Some(run) if run.added == added && run.first + run.count == at => run.count += 1,
            _ => out.push(Run { first: at, count: 1, added }),
        }
    }
    out
}

/// Whether `text` is a unified diff already: it has a hunk's header.
pub fn is_unified(text: &str) -> bool {
    text.lines().any(|line| line.starts_with("@@"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn antigravitys_edits_are_changes_too() {
        assert_eq!(of_input(r#"{"Path": "a", "Target": "a\nb", "Replacement": "a\nc"}"#).unwrap().diff, " a\n-b\n+c");
        assert_eq!(of_input(r#"{"Path": "a", "Content": "new"}"#).unwrap().diff, "+new");
    }

    #[test]
    fn an_edit_keeps_its_unchanged_lines_as_context() {
        assert_eq!(lines("a\nb\nc\nd", "a\nB\nc\nd\ne"), " a\n-b\n+B\n c\n d\n+e");
    }

    #[test]
    fn lines_put_in_are_told_by_their_place_in_the_new_text() {
        assert_eq!(put_in(" a\n-b\n+B\n+C\n d\n-e\n+f"), [(1, 2), (4, 1)]);
        assert_eq!(put_in(" a\n-b"), []);
    }

    #[test]
    fn only_what_is_near_a_change_is_kept() {
        assert_eq!(near(" a\n b\n c\n-d\n+e\n f\n g\n h", 1), " c\n-d\n+e\n f");
        assert_eq!(near("-a\n b\n c\n d\n e\n+f", 1), "-a\n b\n@@\n e\n+f");
        assert_eq!(near("-a\n b\n c\n+f", 1), "-a\n b\n c\n+f", "nothing is left out");
        assert_eq!(near(" a\n b", 2), "");
    }

    #[test]
    fn removed_lines_come_before_added_ones() {
        assert_eq!(lines("x\ny", "p\nq"), "-x\n-y\n+p\n+q");
    }

    #[test]
    fn deleting_and_inserting_have_no_context_line() {
        assert_eq!(lines("gone\nalso gone\n", ""), "-gone\n-also gone");
        assert_eq!(lines("", "new\n"), "+new");
    }

    #[test]
    fn past_the_size_limit_the_middle_is_removed_then_added() {
        // Same first and last line, everything between different: the ends
        // stay context even without the whole diff.
        let old: String = (0..3000).map(|n| format!("o{n}\n")).collect();
        let new: String = (0..3000).map(|n| format!("n{n}\n")).collect();
        let out = lines(&format!("top\n{old}end"), &format!("top\n{new}end"));
        assert!(out.starts_with(" top\n-o0\n"));
        assert!(out.contains("\n-o2999\n+n0\n"));
        assert!(out.ends_with("+n2999\n end"));
    }

    #[test]
    fn the_tools_inputs_are_read_by_their_keys() {
        let edit = of_input(r#"{"file_path": "a.rs", "old_string": "a\nb", "new_string": "a\nc", "replace_all": false}"#).unwrap();
        assert_eq!((edit.diff.as_str(), edit.every), (" a\n-b\n+c", false));
        assert!(of_input(r#"{"file_path": "a.rs", "old_string": "a", "new_string": "b", "replace_all": true}"#).unwrap().every);
        assert_eq!(of_input(r#"{"file_path": "a.rs", "content": "one\ntwo\n"}"#).unwrap().diff, "+one\n+two");
        assert_eq!(of_input(r#"{"notebook_path": "n.ipynb", "new_source": "x = 1"}"#).unwrap().diff, "+x = 1");
        assert_eq!(of_input(r#"{"notebook_path": "n.ipynb", "edit_mode": "delete", "cell_id": "3"}"#), None);
        assert_eq!(of_input(r#"{"file_path": "a.rs"}"#), None);
        assert_eq!(of_input("{\n  \"content\": \"cut off\n… (truncated)"), None);
    }

    fn run(first: usize, count: usize, added: bool) -> Run {
        Run { first, count, added }
    }

    #[test]
    fn lines_of_one_kind_together_are_one_run() {
        assert_eq!(runs(" a\n-b\n-c\n+B\n d\n+e"), [run(1, 2, false), run(3, 1, true), run(5, 1, true)]);
        assert_eq!(runs(" kept"), []);
    }

    #[test]
    fn a_removed_comment_is_a_change_not_a_header() {
        // `-- ` taken out and put in, as SQL's and Lua's comments are.
        assert_eq!(runs(" select 1;\n--- old note\n+-- new note"), [run(1, 1, false), run(2, 1, true)]);
        assert_eq!(runs("+++ x"), [run(0, 1, true)]);
    }

    #[test]
    fn a_unified_diffs_file_headers_are_not_changes() {
        let diff = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n-a\n--- b\n+c\n end";
        assert_eq!(runs(diff), [run(4, 2, false), run(6, 1, true)]);
    }
}
