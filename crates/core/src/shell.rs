//! Text put into a command line for `sh`.

/// `text` in single quotes, whatever it holds.
pub fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// `text` as one word: as it is when nothing in it needs quoting, else quoted.
pub fn word(text: &str) -> String {
    if !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:=,".contains(c)) {
        return text.to_owned();
    }
    quoted(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_is_quoted_only_when_it_has_to_be() {
        assert_eq!(word("/run/user/1000/kapelle/screens/a.bus"), "/run/user/1000/kapelle/screens/a.bus");
        assert_eq!(word("/home/me/my files/it's"), "'/home/me/my files/it'\\''s'");
        assert_eq!(word(""), "''");
        assert_eq!(quoted("plain"), "'plain'");
    }
}
