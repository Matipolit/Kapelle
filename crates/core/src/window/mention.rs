//! Naming a file of the project in a message with `@`: the word being typed, the paths it may
//! mean, and how the one taken is written.

use std::ops::Range;

/// The word the caret is in, if it begins with `@`: its bytes, `@` and all. An `@` inside a word
/// (an address) begins none.
pub fn word(text: &str, caret: usize) -> Option<Range<usize>> {
    let before = &text[..caret];
    let start = before.rfind(char::is_whitespace).map_or(0, |at| at + before[at..].chars().next().map_or(0, char::len_utf8));
    let at = start + (before[start..].len() - before[start..].trim_start_matches(['(', '[', '{', '"', '\'']).len());
    if !before[at..].starts_with('@') {
        return None;
    }
    let ends = |c: char| c.is_whitespace() || matches!(c, ')' | ']' | '}' | '"' | '\'' | ',' | ';');
    Some(at..text[caret..].find(ends).map_or(text.len(), |end| caret + end))
}

/// Up to `most` of `paths` (a folder's ends in `/`) that `query` may mean, likeliest first: those
/// whose name begins with it, whose name holds it, then whose path does, the shorter before the
/// longer, in any letter case. Nothing typed: what is at the top. A path typed whole: none, there
/// is nothing left to complete; but a folder with its `/`: itself, then what is in it.
pub fn matching<'a>(paths: &'a [String], query: &str, most: usize) -> Vec<&'a str> {
    if query.is_empty() {
        return paths.iter().map(String::as_str).filter(|path| !path.trim_end_matches('/').contains('/')).take(most).collect();
    }
    if !query.ends_with('/') && paths.iter().any(|path| path.trim_end_matches('/') == query) {
        return Vec::new();
    }
    let wanted = query.to_lowercase();
    let likely = |path: &str| {
        let path = path.to_lowercase();
        let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
        if path == wanted {
            Some(0)
        } else if name.starts_with(&wanted) {
            Some(1)
        } else if name.contains(&wanted) {
            Some(2)
        } else if path.starts_with(&wanted) {
            Some(3)
        } else {
            path.contains(&wanted).then_some(4)
        }
    };
    let mut found: Vec<(u8, usize, &str)> = paths.iter().filter_map(|path| Some((likely(path)?, path.len(), path.as_str()))).collect();
    found.sort_unstable();
    found.into_iter().take(most).map(|(_, _, path)| path).collect()
}

/// How `path` is named in a message: in quotes when it has a space, which would end it.
pub fn written(path: &str) -> String {
    if path.contains(char::is_whitespace) { format!("@\"{path}\"") } else { format!("@{path}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|path| path.to_string()).collect()
    }

    /// The word at the end of `text`.
    fn at_end(text: &str) -> Option<&str> {
        word(text, text.len()).map(|range| &text[range])
    }

    #[test]
    fn a_word_begins_with_an_at_sign() {
        assert_eq!(at_end("@"), Some("@"));
        assert_eq!(at_end("look at @src/ma"), Some("@src/ma"));
        assert_eq!(at_end("zażółć:\n@ma"), Some("@ma"));
        assert_eq!(at_end("(@ma"), Some("@ma"));
        // An address, a word that is over, none at all.
        for none in ["me@example.com", "@main.rs ", "@main.rs is", "main", ""] {
            assert_eq!(at_end(none), None, "{none:?}");
        }
        // The whole word, with the caret in it; none with the caret before it.
        assert_eq!(word("see @main.rs now", 7), Some(4..12));
        assert_eq!(word("see @main.rs now", 4), None);
        assert_eq!(word("see @main.rs now", 14), None);
    }

    #[test]
    fn the_likeliest_come_first() {
        let known = paths(&["Cargo.toml", "docs/", "docs/domain/", "docs/domain/notes.md", "src/", "src/main.rs", "src/app/", "src/app/main.rs", "tests/Mainland.txt"]);
        // A name that begins with it, one that holds it, then a path that does; the shorter first.
        assert_eq!(matching(&known, "main", 50), ["src/main.rs", "src/app/main.rs", "tests/Mainland.txt", "docs/domain/", "docs/domain/notes.md"]);
        assert_eq!(matching(&known, "MAIN.R", 50), ["src/main.rs", "src/app/main.rs"]);
        assert_eq!(matching(&known, "main", 2).len(), 2);
        // Folders in it name the way.
        assert_eq!(matching(&known, "app/ma", 50), ["src/app/main.rs"]);
        // A folder typed whole is itself first, then what is in it.
        assert_eq!(matching(&known, "src/", 50), ["src/", "src/app/", "src/main.rs", "src/app/main.rs"]);
        assert!(matching(&known, "Override", 50).is_empty());
    }

    #[test]
    fn nothing_typed_offers_the_top_of_the_project() {
        let known = paths(&["Cargo.toml", "src/", "src/main.rs"]);
        assert_eq!(matching(&known, "", 50), ["Cargo.toml", "src/"]);
    }

    #[test]
    fn a_path_typed_whole_offers_nothing() {
        // So that Enter sends the message.
        let known = paths(&["src/", "src/main.rs", "src/main.rs.bak"]);
        assert!(matching(&known, "src/main.rs", 50).is_empty());
        assert!(matching(&known, "src", 50).is_empty(), "a folder without its slash too");
    }

    #[test]
    fn a_path_is_written_so_that_it_ends_where_it_does() {
        assert_eq!(written("src/main.rs"), "@src/main.rs");
        assert_eq!(written("src/ui/"), "@src/ui/");
        assert_eq!(written("my notes.md"), "@\"my notes.md\"");
    }
}
