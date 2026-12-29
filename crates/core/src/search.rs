//! Finding threads by what was said in them: the user's messages and the agents' replies, read
//! from the database at each search. An index would have to be kept in step with it, and about
//! 12 MB of messages are read in a fraction of a second (`PERF_LEDGER.md`).

use std::path::Path;

use rusqlite::{Connection, OpenFlags};

use crate::protocol::Found;
use crate::store::StoreResult;

/// How many characters of a message are shown where it was found, and how many of them before
/// the first word found.
const LINE: usize = 120;
const BEFORE: usize = 16;

/// Each message of the user and each reply of a thread's own agent (not a subagent's), a thread's
/// newest first. Which words they hold isn't asked here: SQLite tells letters' cases in ASCII only.
const MESSAGES: &str = "SELECT thread, id, json_extract(body, '$.body.text') FROM items
     WHERE json_extract(body, '$.body.kind') IN ('userMessage', 'assistantMessage') AND json_extract(body, '$.parent') IS NULL
     ORDER BY thread, position DESC";

/// The words a search is for, in lower case.
pub fn words_of(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_lowercase).collect()
}

/// The threads of the database at `path` with a message that holds all of `words`, each by its
/// newest. `None` once `go_on` says no: it is asked for every message.
pub fn search(path: &Path, words: &[String], go_on: impl Fn() -> bool) -> StoreResult<Option<Vec<Found>>> {
    let mut found: Vec<Found> = Vec::new();
    if words.is_empty() {
        return Ok(Some(found));
    }
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    let mut messages = db.prepare(MESSAGES)?;
    let mut rows = messages.query([])?;
    let mut last = String::new();
    while let Some(row) = rows.next()? {
        if !go_on() {
            return Ok(None);
        }
        let thread = row.get_ref(0)?.as_str().unwrap_or_default();
        if thread == last {
            continue;
        }
        let Some(line) = row.get_ref(2)?.as_str().ok().and_then(|text| line_around(text, words)) else { continue };
        if let (Ok(id), Ok(item)) = (thread.parse(), row.get_ref(1)?.as_str().unwrap_or_default().parse()) {
            last = thread.to_owned();
            found.push(Found { thread: id, item, line });
        }
    }
    Ok(Some(found))
}

/// What `text` says around the first of `words` (in lower case) in it, on one line, `…` where it
/// was cut; `None` unless it holds them all.
pub fn line_around(text: &str, words: &[String]) -> Option<String> {
    let lower = text.to_lowercase();
    let first = words.iter().map(|word| lower.find(word.as_str())).collect::<Option<Vec<usize>>>()?.into_iter().min()?;
    // Where that is in the text itself: a letter's lower case may be longer or shorter.
    let mut passed = 0;
    let at = text.char_indices().find(|(_, c)| {
        passed += c.to_lowercase().map(char::len_utf8).sum::<usize>();
        passed > first
    });
    let (before, after) = text.split_at(at.map_or(text.len(), |(at, _)| at));
    let (before, after) = (on_one_line(before), on_one_line(after));
    let before = before.trim_start();
    let mut kept = before;
    if let Some((cut, _)) = before.char_indices().rev().nth(BEFORE) {
        // Whole words, if there is one.
        let end = &before[cut..];
        kept = end.find(' ').map(|space| &end[space + 1..]).filter(|words| !words.is_empty()).unwrap_or(&end[end.chars().next().map_or(0, char::len_utf8)..]);
    }
    let room = LINE - kept.chars().count();
    let mut line: String = if kept.len() < before.len() { "…".into() } else { String::new() };
    line.push_str(kept);
    line.extend(after.trim_end().chars().take(room));
    if after.trim_end().chars().count() > room {
        line.push('…');
    }
    Some(line)
}

/// `text` with each run of spaces and line breaks made one space, without Markdown's marks for
/// bold and code.
fn on_one_line(text: &str) -> String {
    let mut line = String::with_capacity(text.len());
    for c in text.replace("**", "").chars().filter(|c| *c != '`') {
        match c.is_whitespace() {
            false => line.push(c),
            true if line.ends_with(' ') => {}
            true => line.push(' '),
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, words: &str) -> Option<String> {
        line_around(text, &words_of(words))
    }

    #[test]
    fn a_message_holds_every_word_in_any_case_and_order() {
        assert_eq!(line("Jadę do Łodzi, a ŁÓDŹ czeka", "łódź jadę").as_deref(), Some("Jadę do Łodzi, a ŁÓDŹ czeka"));
        assert_eq!(line("Jadę do Łodzi", "łódź"), None);
        assert_eq!(line("one two", "two three"), None);
        // `%` and `_` are only themselves.
        assert_eq!(line("100 of them", "100%"), None);
        assert_eq!(line("at 100% now", "100%").as_deref(), Some("at 100% now"));
        assert_eq!(line("axb", "a_b"), None);
    }

    #[test]
    fn no_words_find_nothing() {
        assert!(words_of("  \n ").is_empty());
        assert_eq!(line("anything", " "), None);
    }

    #[test]
    fn the_line_is_cut_around_the_first_word_found() {
        let text = format!("{}needle in\n\n  the {}", "before ".repeat(30), "after ".repeat(50));
        let found = line(&text, "NEEDLE").unwrap();
        assert!(found.starts_with('…') && found.ends_with('…'), "{found}");
        assert!(found.contains("needle in the after"), "on one line: {found}");
        assert!(found.chars().count() <= LINE + 2, "{found}");
        assert!(found.starts_with("…before before needle"), "whole words, the one found in sight: {found}");
        assert_eq!(line("short needle", "needle").as_deref(), Some("short needle"), "nothing cut, nothing marked");
        // One word longer than what is kept before.
        assert_eq!(line("a-word-that-is-very-long/needle", "needle").as_deref(), Some("…at-is-very-long/needle"));
    }

    #[test]
    fn the_line_leaves_out_markdowns_marks() {
        assert_eq!(line("the **bold** `code` needle", "needle").as_deref(), Some("the bold code needle"));
        assert_eq!(line("needle 2*3 and **more**", "needle").as_deref(), Some("needle 2*3 and more"));
    }

    #[test]
    #[ignore = "measures on the database named by KAPELLE_SEARCH_DB; only reads it"]
    fn how_long_a_search_takes() {
        let Some(path) = std::env::var_os("KAPELLE_SEARCH_DB") else { return };
        for words in ["the", "worktree", "nothing-says-this"] {
            for _ in 0..3 {
                let began = std::time::Instant::now();
                let found = search(Path::new(&path), &words_of(words), || true).unwrap().unwrap();
                eprintln!("{words}: {} threads in {:.0} ms", found.len(), began.elapsed().as_secs_f64() * 1000.0);
            }
        }
    }

    #[test]
    fn letters_that_change_length_in_lower_case_dont_shift_the_cut() {
        // `İ` is two bytes, and three in lower case.
        let text = format!("{} needle żółw", "İ".repeat(100));
        let found = line(&text, "needle").unwrap();
        assert!(found.ends_with("needle żółw"), "{found}");
        assert!(line(&"İ".repeat(5), "i").is_some());
    }
}
