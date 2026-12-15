//! Files attached to a message: saved under Kapelle's data folder, a folder
//! for each thread, and linked from the message's Markdown, one line each,
//! as `[name](<path> "size")`. Wherever the message's text goes its files go
//! with it; when it goes to the agent the links become a list of paths it
//! reads them from. See
//! `docs/superpowers/specs/2026-12-15-kapelle-attachments-design.md`.

use std::io::Write;
use std::ops::Range;
use std::path::{Path, PathBuf};

use pulldown_cmark::{Event, Parser, Tag};

use crate::files::{self, base64_decode};
use crate::model::AttachedFile;

/// A larger file isn't taken: one file for a project on another machine
/// goes over the link in one frame (16 MiB), and in the window's command
/// as base64.
pub const MAX_BYTES: usize = 10 * 1024 * 1024;

/// The name of the folder attached files are kept in, a folder each thread
/// below it: how a window, which doesn't know where the service keeps them,
/// tells their links.
pub const FOLDER: &str = "attached";

/// What comes before the list of attached files the agent is given.
pub const FOR_AGENT: &str = "Attached files (read them with your tools when you need them):";

/// A file written for a message.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub path: PathBuf,
    pub size: u64,
}

/// An attached file a message links to.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// Its name: the last part of its path.
    pub name: String,
    pub path: PathBuf,
    /// Its size as the link says it: `12.3 KB`.
    pub size: String,
}

/// A size for people: `512 B`, `12.3 KB`, `4.2 MB`.
pub fn size_text(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} B"),
        1_000..1_000_000 => format!("{:.1} KB", bytes as f64 / 1e3),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

/// A file name that stays one name in its folder and in a Markdown link:
/// only its last part, without slashes, angle brackets or control
/// characters; `file` when nothing is left.
pub fn clean_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = last.chars().map(|c| if c.is_control() || matches!(c, '<' | '>') { '_' } else { c }).collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() || cleaned.chars().all(|c| c == '.') { "file".into() } else { cleaned.into() }
}

/// `name` with ` (n)` before its extension.
fn numbered(name: &str, n: u32) -> String {
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => format!("{stem} ({n}).{extension}"),
        _ => format!("{name} ({n})"),
    }
}

/// Writes `file` into `dir` (a thread's folder, made if missing) under its
/// name, numbered if the folder has one so named, or says, in words for the
/// user, why it isn't taken.
pub fn save(dir: &Path, file: &AttachedFile) -> Result<Saved, String> {
    let name = clean_name(&file.name);
    let Some(bytes) = base64_decode(&file.data) else { return Err(format!("{name} didn't arrive whole; attach it again.")) };
    if bytes.len() > MAX_BYTES {
        return Err(format!("{name} is too large to attach ({}; {} at most).", size_text(bytes.len() as u64), size_text(MAX_BYTES as u64)));
    }
    let failed = |err: std::io::Error| format!("Kapelle couldn't save {name}: {err}");
    std::fs::create_dir_all(dir).map_err(failed)?;
    for n in 1.. {
        let path = dir.join(if n == 1 { name.clone() } else { numbered(&name, n) });
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut out) => {
                if let Err(err) = out.write_all(&bytes) {
                    let _ = std::fs::remove_file(&path);
                    return Err(failed(err));
                }
                return Ok(Saved { path, size: bytes.len() as u64 });
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(failed(err)),
        }
    }
    unreachable!("a free name is found")
}

/// Writes a file attached elsewhere into `dir` (a thread's folder, made if
/// missing) under its name, replacing one so named: on the machine a
/// project is on, which is sent each file again with each message that has
/// it. Its path, or why it couldn't be written, for the agent.
pub fn write_over(dir: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    if bytes.len() > MAX_BYTES {
        return Err(format!("it is too large ({}; {} at most)", size_text(bytes.len() as u64), size_text(MAX_BYTES as u64)));
    }
    let path = dir.join(clean_name(name));
    std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&path, bytes)).map_err(|err| format!("it couldn't be written to {}: {err}", path.display()))?;
    Ok(path)
}

/// Markdown's punctuation in `text` escaped, to show as it is in a link's words.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The Markdown that links attached files: one line each. In the path,
/// what Markdown would read as an escape or a character reference is
/// escaped itself.
pub fn markdown(saved: &[Saved]) -> String {
    let link = |file: &Saved| {
        let name = file.path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let path = file.path.display().to_string().replace('\\', "\\\\").replace('&', "\\&");
        format!("[{}](<{path}> \"{}\")", escaped(&name), size_text(file.size))
    };
    saved.iter().map(link).collect::<Vec<_>>().join("\n")
}

/// `text` with the links of attached files after it, a blank line between;
/// before it instead if, after, the text's Markdown would take them in (a
/// code block left open). `root`: the folder threads' files are kept in.
pub fn attach(text: &str, saved: &[Saved], root: &Path) -> String {
    if saved.is_empty() {
        return text.to_string();
    }
    let links = markdown(saved);
    if text.trim().is_empty() {
        return links;
    }
    let after = format!("{}\n\n{links}", text.trim_end());
    let paths: Vec<PathBuf> = saved.iter().map(|file| file.path.clone()).collect();
    if found_in(&after, root).into_iter().map(|found| found.path).collect::<Vec<_>>() == paths {
        return after;
    }
    format!("{links}\n\n{text}")
}

/// The links in `text` that are a line of their own and have a title, with
/// where each is in it.
fn links(text: &str) -> Vec<(Range<usize>, Found)> {
    let alone = |range: &Range<usize>| {
        let start = text[..range.start].rfind('\n').map_or(0, |at| at + 1);
        let end = text[range.end..].find('\n').map_or(text.len(), |at| range.end + at);
        text[start..range.start].trim().is_empty() && text[range.end..end].trim().is_empty()
    };
    Parser::new(text)
        .into_offset_iter()
        .filter_map(|(event, range)| match event {
            Event::Start(Tag::Link { dest_url, title, .. }) if !title.is_empty() && alone(&range) => {
                let path = files::normalize(Path::new(dest_url.as_ref()));
                let name = path.file_name()?.to_string_lossy().into_owned();
                path.is_absolute().then(|| (range, Found { name, path, size: title.to_string() }))
            }
            _ => None,
        })
        .collect()
}

/// `text` without the links `which` picks, and those links: the lines they
/// were left out, and the blank lines at its ends.
fn take_out(text: &str, which: impl Fn(&Found) -> bool) -> (String, Vec<Found>) {
    let (mut kept, mut found, mut from) = (String::new(), Vec::new(), 0);
    for (range, link) in links(text) {
        if !which(&link) {
            continue;
        }
        let start = text[..range.start].rfind('\n').map_or(0, |at| at + 1);
        let end = text[range.end..].find('\n').map_or(text.len(), |at| range.end + at + 1);
        kept.push_str(&text[from..start]);
        from = end;
        found.push(link);
    }
    kept.push_str(&text[from..]);
    let kept = kept.trim_end();
    // Blank lines at the start go, a first line's indent stays.
    let start = kept.char_indices().take_while(|(_, c)| c.is_whitespace()).filter(|(_, c)| *c == '\n').last().map_or(0, |(at, _)| at + 1);
    (kept[start..].to_string(), found)
}

/// Whether `path` is a file in a thread's folder of `root`.
fn in_root(path: &Path, root: &Path) -> bool {
    path.parent().and_then(Path::parent) == Some(root)
}

/// The attached files a message links to, in order: its links of a line of
/// their own, with a title, to a file in a thread's folder in `root`. Any
/// other link is the user's own writing and nothing goes with the message.
pub fn found_in(text: &str, root: &Path) -> Vec<Found> {
    take_out(text, |found| in_root(&found.path, root)).1
}

/// A user message's text for the thread to show, and the attached files to
/// show apart from it. The window doesn't know where the service keeps
/// them, so they are told by the shape of their links: a title, and a path
/// whose folder's folder is named `attached`.
pub fn split(text: &str) -> (String, Vec<Found>) {
    take_out(text, |found| found.path.parent().and_then(Path::parent).and_then(Path::file_name).is_some_and(|name| name == FOLDER))
}

/// A message as the agent is given it: without the links of attached
/// files in `root`, and after it the list of them, each with where it is
/// for the agent (`place`, which says why when it isn't anywhere) .
pub fn for_agent(text: &str, root: &Path, place: impl Fn(&Found) -> Result<String, String>) -> String {
    let (rest, found) = take_out(text, |found| in_root(&found.path, root));
    if found.is_empty() {
        return text.to_string();
    }
    let lines = found.iter().map(|file| match place(file) {
        Ok(at) => format!("- {} ({}): {at}", file.name, file.size),
        Err(why) => format!("- {} ({}): not available, {why}", file.name, file.size),
    });
    let list = std::iter::once(FOR_AGENT.to_string()).chain(lines).collect::<Vec<_>>().join("\n");
    if rest.trim().is_empty() { list } else { format!("{rest}\n\n{list}") }
}

/// A message as a handed history shows it: its attached files listed by
/// name, size and path (on the computer the service runs on) after it.
pub fn for_history(text: &str) -> String {
    let (rest, found) = split(text);
    if found.is_empty() {
        return text.to_string();
    }
    let files = found.iter().map(|file| format!("{} ({}) at {}", file.name, file.size, file.path.display())).collect::<Vec<_>>().join("; ");
    let line = format!("[Attached files: {files}]");
    if rest.trim().is_empty() { line } else { format!("{rest}\n{line}") }
}

/// Where an attached file is on this computer, for the agent: its path, if
/// it is still there.
pub fn here(found: &Found) -> Result<String, String> {
    if found.path.is_file() { Ok(found.path.display().to_string()) } else { Err("it was deleted from Kapelle's folder".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::base64;

    fn file(name: &str, bytes: &[u8]) -> AttachedFile {
        AttachedFile { name: name.into(), data: base64(bytes) }
    }

    #[test]
    fn sizes_read_as_people_say_them() {
        assert_eq!(size_text(0), "0 B");
        assert_eq!(size_text(999), "999 B");
        assert_eq!(size_text(12_345), "12.3 KB");
        assert_eq!(size_text(MAX_BYTES as u64), "10.5 MB");
    }

    #[test]
    fn names_stay_one_name() {
        assert_eq!(clean_name("report.pdf"), "report.pdf");
        assert_eq!(clean_name("../../etc/passwd"), "passwd");
        assert_eq!(clean_name("C:\\Users\\me\\a b.txt"), "a b.txt");
        assert_eq!(clean_name("a<b>\nc"), "a_b__c");
        assert_eq!(clean_name(".."), "file");
        assert_eq!(clean_name("dir/"), "file");
        assert_eq!(clean_name("  "), "file");
    }

    #[test]
    fn files_are_saved_under_their_names() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().join("attached").join("t");
        let a = save(&dir, &file("notes.txt", b"hello")).unwrap();
        assert_eq!(a, Saved { path: dir.join("notes.txt"), size: 5 });
        assert_eq!(std::fs::read(&a.path).unwrap(), b"hello");
        assert_eq!(save(&dir, &file("notes.txt", b"again")).unwrap().path, dir.join("notes (2).txt"));
        assert_eq!(save(&dir, &file("notes.txt", b"")).unwrap(), Saved { path: dir.join("notes (3).txt"), size: 0 });
        assert_eq!(save(&dir, &file("Makefile", b"")).unwrap().path, dir.join("Makefile"));
        assert_eq!(save(&dir, &file("Makefile", b"")).unwrap().path, dir.join("Makefile (2)"));
    }

    #[test]
    fn files_are_checked() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().join("t");
        let big = save(&dir, &file("big.bin", &vec![0; MAX_BYTES + 1])).unwrap_err();
        assert_eq!(big, "big.bin is too large to attach (10.5 MB; 10.5 MB at most).");
        let broken = AttachedFile { name: "a.txt".into(), data: "%%%".into() };
        assert!(save(&dir, &broken).unwrap_err().contains("didn't arrive whole"));
        assert!(!dir.exists());
        assert!(save(&dir, &file("ok.bin", &vec![0; MAX_BYTES])).is_ok());
    }

    #[test]
    fn files_from_elsewhere_replace_their_namesakes() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().join("attached").join("t");
        assert_eq!(write_over(&dir, "../a.txt", b"one").unwrap(), dir.join("a.txt"));
        assert_eq!(write_over(&dir, "a.txt", b"two").unwrap(), dir.join("a.txt"));
        assert_eq!(std::fs::read(dir.join("a.txt")).unwrap(), b"two");
        assert!(write_over(&dir, "big", &vec![0; MAX_BYTES + 1]).unwrap_err().contains("too large"));
    }

    #[test]
    fn links_come_after_the_text_and_are_found_again() {
        let root = Path::new("/d/attached");
        let saved = [Saved { path: root.join("t/a [1].txt"), size: 12_345 }, Saved { path: root.join("t/b.log"), size: 3 }];
        let text = attach("look  \n", &saved, root);
        assert_eq!(text, "look\n\n[a \\[1\\]\\.txt](</d/attached/t/a [1].txt> \"12.3 KB\")\n[b\\.log](</d/attached/t/b.log> \"3 B\")");
        let found = found_in(&text, root);
        assert_eq!(found, [
            Found { name: "a [1].txt".into(), path: root.join("t/a [1].txt"), size: "12.3 KB".into() },
            Found { name: "b.log".into(), path: root.join("t/b.log"), size: "3 B".into() },
        ]);
        assert_eq!(attach(" ", &saved[1..], root), "[b\\.log](</d/attached/t/b.log> \"3 B\")");
        assert_eq!(attach("look", &[], root), "look");
        // A code block left open would take them in: they go first.
        let open = "this fails:\n```\nTraceback";
        let text = attach(open, &saved[1..], root);
        assert_eq!(text, format!("[b\\.log](</d/attached/t/b.log> \"3 B\")\n\n{open}"));
        assert_eq!(found_in(&text, root).len(), 1);
    }

    #[test]
    fn a_name_markdown_would_read_otherwise_is_found_as_it_is() {
        let root = Path::new("/d/attached");
        for name in ["x&amp;y.txt", "a\\*b.txt", "&#65;.log", "[a](b).txt"] {
            let saved = [Saved { path: root.join("t").join(name), size: 1 }];
            let found = found_in(&attach("look", &saved, root), root);
            assert_eq!(found.iter().map(|found| found.path.clone()).collect::<Vec<_>>(), [root.join("t").join(name)], "{name}");
            assert_eq!(found[0].name, name);
        }
    }

    #[test]
    fn only_links_of_their_own_to_the_folder_are_attachments() {
        let root = Path::new("/d/attached");
        let text = "see [this](</d/attached/t/a.txt> \"1 B\") here\n\n\
                    [a](</d/attached/t/b.txt>)\n[c](</elsewhere/t/c.txt> \"1 B\")\n[d](</d/attached/d.txt> \"1 B\")\n\
                    `[e](</d/attached/t/e.txt> \"1 B\")`\n\n[f](</d/attached/t/f.txt> \"1 B\")";
        let found: Vec<String> = found_in(text, root).into_iter().map(|found| found.name).collect();
        assert_eq!(found, ["f.txt"]);
        // The window goes by the folder's name.
        let shown: Vec<String> = split(text).1.into_iter().map(|found| found.name).collect();
        assert_eq!(shown, ["f.txt"]);
        assert_eq!(split("[x](</any/attached/t/x.csv> \"2 B\")").1[0].path, Path::new("/any/attached/t/x.csv"));
    }

    #[test]
    fn the_thread_shows_the_text_without_its_files() {
        let root = Path::new("/d/attached");
        let saved = [Saved { path: root.join("t/a.txt"), size: 1 }];
        assert_eq!(split(&attach("look\n\n    code", &saved, root)), ("look\n\n    code".into(), found_in(&markdown(&saved), root)));
        assert_eq!(split(&attach("", &saved, root)).0, "");
        assert_eq!(split(&attach("x\n```\nopen", &saved, root)).0, "x\n```\nopen");
        assert_eq!(split("plain text").0, "plain text");
    }

    #[test]
    fn a_history_names_the_files() {
        let root = Path::new("/d/attached");
        let saved = [Saved { path: root.join("t/a.txt"), size: 1 }, Saved { path: root.join("t/b.pdf"), size: 2_000 }];
        assert_eq!(for_history(&attach("look", &saved, root)), "look\n[Attached files: a.txt (1 B) at /d/attached/t/a.txt; b.pdf (2.0 KB) at /d/attached/t/b.pdf]");
        assert_eq!(for_history(&markdown(&saved[..1])), "[Attached files: a.txt (1 B) at /d/attached/t/a.txt]");
        assert_eq!(for_history("plain"), "plain");
    }

    #[test]
    fn the_agent_is_given_a_list_of_paths() {
        let root = Path::new("/d/attached");
        let saved = [Saved { path: root.join("t/a.txt"), size: 1 }, Saved { path: root.join("t/gone.pdf"), size: 2_000 }];
        let text = attach("read these", &saved, root);
        let place = |found: &Found| if found.name == "a.txt" { Ok(found.path.display().to_string()) } else { Err("it was deleted".into()) };
        assert_eq!(
            for_agent(&text, root, place),
            format!("read these\n\n{FOR_AGENT}\n- a.txt (1 B): /d/attached/t/a.txt\n- gone.pdf (2.0 KB): not available, it was deleted")
        );
        assert_eq!(for_agent(&markdown(&saved[..1]), root, place), format!("{FOR_AGENT}\n- a.txt (1 B): /d/attached/t/a.txt"));
        assert_eq!(for_agent("no files [x](</d/attached/t/a.txt>)", root, place), "no files [x](</d/attached/t/a.txt>)");
        // Elsewhere, the agent is told the other machine's path.
        let there = |found: &Found| Ok(format!("/home/pc/.local/share/kapelle/attached/t/{}", found.name));
        assert!(for_agent(&text, root, there).ends_with("- gone.pdf (2.0 KB): /home/pc/.local/share/kapelle/attached/t/gone.pdf"));
    }
}
