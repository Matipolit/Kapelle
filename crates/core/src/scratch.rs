//! Scratch chats: chats with no project, each in a folder of its own,
//! named as T3 Code names them: `<date>-<first words>-<short id>`.

use std::io;
use std::path::{Path, PathBuf};

use crate::model::{Id, Ts};

/// How many of the first message's words go into a folder's name.
const WORDS: usize = 5;
/// How many bytes of a folder's name the words take at most, so that a long
/// word (a pasted hash, a sentence without spaces) can't make a name longer
/// than a file system allows (255 bytes).
const WORD_BYTES: usize = 60;

/// `<date>-<at most 5 words of text>-<short>`, the words cut to 60 bytes;
/// `chat` when it has no words.
pub fn folder_name(date: &str, text: &str, short: &str) -> String {
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).take(WORDS).collect();
    let mut words = words.join("-");
    if words.len() > WORD_BYTES {
        let cut = (0..=WORD_BYTES).rev().find(|at| words.is_char_boundary(*at)).unwrap_or(0);
        words.truncate(cut);
        words.truncate(words.trim_end_matches('-').len());
    }
    if words.is_empty() {
        words = "chat".into();
    }
    format!("{date}-{words}-{short}")
}

/// `YYYY-MM-DD` of `at` in the local time zone.
pub fn local_date(at: Ts) -> String {
    let seconds = at.div_euclid(1000) as libc::time_t;
    // SAFETY: `tm` is plain data, filled in by `localtime_r`.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&seconds, &mut tm) }.is_null() {
        return "0000-00-00".into();
    }
    format!("{:04}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday)
}

/// Makes a new, empty folder for `thread`'s chat under `root`.
/// Its short id is the first 8 hex digits of `thread`'s; if that name is
/// taken, of a new id, so two chats never share a folder.
pub fn make_folder(root: &Path, at: Ts, text: &str, thread: Id) -> io::Result<PathBuf> {
    std::fs::create_dir_all(root)?;
    let date = local_date(at);
    let mut id = thread;
    let mut tries = 0;
    loop {
        let folder = root.join(folder_name(&date, text, &id.to_string()[..8]));
        match std::fs::create_dir(&folder) {
            Ok(()) => return Ok(folder),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists && tries < 8 => {
                tries += 1;
                id = Id::new();
            }
            Err(err) => return Err(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" {
        fn tzset();
    }

    #[test]
    fn a_folder_is_named_like_t3s() {
        assert_eq!(
            folder_name("2026-11-26", "Please check if my LG TV is on, thanks!", "3afed489"),
            "2026-11-26-please-check-if-my-lg-3afed489"
        );
    }

    #[test]
    fn letters_beyond_ascii_stay() {
        assert_eq!(
            folder_name("2026-11-26", "Dlaczego Teams się zawiesza?", "00dcbdc1"),
            "2026-11-26-dlaczego-teams-się-zawiesza-00dcbdc1"
        );
    }

    #[test]
    fn a_message_with_no_words() {
        assert_eq!(folder_name("2026-11-26", "??? !!", "0c644f65"), "2026-11-26-chat-0c644f65");
    }

    #[test]
    fn a_long_word_is_cut_to_fit() {
        let name = folder_name("2026-11-26", &format!("{} what is this?", "a1".repeat(150)), "0c644f65");
        assert_eq!(name, format!("2026-11-26-{}-0c644f65", "a1".repeat(30)));
    }

    #[test]
    fn a_sentence_without_spaces_is_cut_on_a_character() {
        // 3 bytes a character: 20 of them fill the 60 bytes.
        let name = folder_name("2026-11-26", &"日本語".repeat(40), "0c644f65");
        assert_eq!(name, format!("2026-11-26-{}-0c644f65", "日本語".repeat(40).chars().take(20).collect::<String>()));
    }

    #[test]
    fn the_date_is_local() {
        let before = std::env::var_os("TZ");
        // SAFETY: no other test in this crate reads the time zone.
        unsafe {
            std::env::set_var("TZ", "Europe/Warsaw");
            tzset();
        }
        // 2026-11-25 23:30 UTC is 00:30 on the 26th in Warsaw.
        let date = local_date(1_795_649_400_000);
        unsafe {
            match before {
                Some(tz) => std::env::set_var("TZ", tz),
                None => std::env::remove_var("TZ"),
            }
            tzset();
        }
        assert_eq!(date, "2026-11-26");
    }

    #[test]
    fn an_existing_folder_draws_another_id() {
        let root = tempfile::tempdir().unwrap();
        let thread = Id::new();
        let first = make_folder(root.path(), 0, "hello", thread).unwrap();
        let second = make_folder(root.path(), 0, "hello", thread).unwrap();
        assert_ne!(first, second);
        assert!(first.is_dir() && second.is_dir());
        assert!(first.file_name().unwrap().to_str().unwrap().ends_with(&thread.to_string()[..8]));
    }
}
