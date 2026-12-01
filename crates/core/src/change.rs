//! What a file change changed, as the chat shows it opened: the lines it
//! took out and put in, worked out from what the tool was given (Claude
//! Code's `Edit`, `Write` and `NotebookEdit`, and Kapelle's own), so that
//! every chat has it, old ones too.

use serde_json::Value;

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
    if let (Some(old), Some(new)) = (input["old_string"].as_str(), input["new_string"].as_str()) {
        return Some(Change { diff: lines(old, new), every: input["replace_all"].as_bool() == Some(true) });
    }
    // A notebook's deleted cell: what it held isn't said.
    let written = match input["content"].as_str() {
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

/// Whether `text` is a unified diff already: it has a hunk's header.
pub fn is_unified(text: &str) -> bool {
    text.lines().any(|line| line.starts_with("@@"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edit_keeps_its_unchanged_lines_as_context() {
        assert_eq!(lines("a\nb\nc\nd", "a\nB\nc\nd\ne"), " a\n-b\n+B\n c\n d\n+e");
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

    #[test]
    fn a_unified_diff_is_told_by_its_hunk_header() {
        assert!(is_unified("--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b"));
        assert!(!is_unified("The file has been updated."));
    }
}
