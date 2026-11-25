//! Files an agent points at, for the reader: finding the file a link
//! means, reading it, and quoting a passage of it back into a message.
//! Nothing here writes.

use std::io::Read;
use std::path::{Component, Path, PathBuf};

use crate::protocol::FileBody;

/// A larger file isn't shown.
pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// The file a link means, and the line it points at.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub path: PathBuf,
    pub line: Option<u32>,
}

/// Finds the file `target` means, as written in a chat: `src/ui.rs:42`,
/// `/abs/a.md`, `~/notes.md`, `file:///a%20b.md#L12`. A relative path is
/// in `project`. The filesystem isn't looked at.
pub fn resolve_target(project: &Path, home: &Path, target: &str) -> Target {
    let mut text = target.trim();
    let mut line = None;
    // `#L12` is a line; any other fragment is a place in a page, not part of the name.
    if let Some((before, fragment)) = text.rsplit_once('#')
        && !before.is_empty()
    {
        line = fragment.strip_prefix('L').and_then(|number| number.parse::<u32>().ok());
        text = before;
    }
    let url = text.strip_prefix("file://");
    let mut text = url.unwrap_or(text);
    // `:line` or `:line:column` after the name.
    for _ in 0..2 {
        match text.rsplit_once(':') {
            Some((before, digits)) if !before.is_empty() && !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) => {
                line = digits.parse().ok();
                text = before;
            }
            _ => break,
        }
    }
    let name = if url.is_some() { percent_decode(text) } else { text.to_string() };
    let path = match name.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => project.join(name),
    };
    Target { path: normalize(&path), line: line.filter(|line| *line > 0) }
}

/// `%20` and the like, as bytes; what doesn't decode stays as written.
fn percent_decode(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [first, tail @ ..] = rest {
        let hex = tail.get(..2).and_then(|pair| std::str::from_utf8(pair).ok()).and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match (first, hex) {
            (b'%', Some(byte)) => {
                bytes.push(byte);
                rest = &tail[2..];
            }
            _ => {
                bytes.push(*first);
                rest = tail;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The file's text, or why it can't be shown.
pub fn read(path: &Path) -> FileBody {
    let unreadable = |err: std::io::Error| match err.kind() {
        std::io::ErrorKind::NotFound => FileBody::Missing,
        _ => FileBody::Unreadable { message: err.to_string() },
    };
    let about = match std::fs::metadata(path) {
        Ok(about) => about,
        Err(err) => return unreadable(err),
    };
    if about.is_dir() {
        return FileBody::Unreadable { message: "It is a folder.".into() };
    }
    // A pipe would never finish and a device might never end: only what is
    // a file is read.
    if !about.is_file() {
        return FileBody::Unreadable { message: "It isn't a regular file.".into() };
    }
    if about.len() > MAX_FILE_BYTES {
        return FileBody::TooLarge { bytes: about.len() };
    }
    // No more than the limit, whatever the file has grown to since it was asked.
    let mut bytes = Vec::new();
    let read = std::fs::File::open(path).and_then(|file| file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes));
    match read {
        Err(err) => unreadable(err),
        Ok(_) if bytes.len() as u64 > MAX_FILE_BYTES => FileBody::TooLarge { bytes: bytes.len() as u64 },
        Ok(_) if bytes.contains(&0) => FileBody::NotText,
        Ok(_) => String::from_utf8(bytes).map_or(FileBody::NotText, |text| FileBody::Text { text }),
    }
}

/// The path as it is shown and quoted: within the project where it is in it.
pub fn display_path(project: &Path, path: &Path) -> String {
    path.strip_prefix(project).unwrap_or(path).display().to_string()
}

pub fn is_markdown(path: &Path) -> bool {
    path.extension().and_then(|extension| extension.to_str()).is_some_and(|extension| {
        let extension = extension.to_ascii_lowercase();
        extension == "md" || extension == "markdown"
    })
}

/// A passage of a file as a Markdown quote for a message, headed by where
/// it is from. Ends with an empty line, for what the user has to say.
pub fn mention(display: &str, first_line: u32, last_line: u32, selected: &str) -> String {
    let lines = if first_line == last_line { format!("line {first_line}") } else { format!("lines {first_line}–{last_line}") };
    let mut quote = format!("> {display}, {lines}\n");
    // Qt hands a selection's line ends over as paragraph separators.
    let selected = selected.replace("\r\n", "\n").replace('\u{2029}', "\n");
    let mut passage: Vec<&str> = selected.split('\n').map(str::trim_end).collect();
    while passage.last().is_some_and(|line| line.is_empty()) {
        passage.pop();
    }
    for line in passage {
        quote.push_str(if line.is_empty() { ">" } else { "> " });
        quote.push_str(line);
        quote.push('\n');
    }
    quote.push('\n');
    quote
}

/// `.` and `..` taken out without asking the filesystem.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_resolve() {
        let (p, h) = (Path::new("/w/proj"), Path::new("/home/u"));
        assert_eq!(resolve_target(p, h, "src/ui.rs:42"), Target { path: "/w/proj/src/ui.rs".into(), line: Some(42) });
        assert_eq!(resolve_target(p, h, "src/ui.rs:42:7"), Target { path: "/w/proj/src/ui.rs".into(), line: Some(42) });
        assert_eq!(resolve_target(p, h, "/abs/a.md"), Target { path: "/abs/a.md".into(), line: None });
        assert_eq!(resolve_target(p, h, "file:///abs/a%20b.md#L12"), Target { path: "/abs/a b.md".into(), line: Some(12) });
        assert_eq!(resolve_target(p, h, "~/notes.md").path, Path::new("/home/u/notes.md"));
        assert_eq!(resolve_target(p, h, "./a/../b.rs").path, Path::new("/w/proj/b.rs"));
        assert_eq!(resolve_target(p, h, "a.rs:0"), Target { path: "/w/proj/a.rs".into(), line: None });
        // A colon that isn't a line number is part of the name.
        assert_eq!(resolve_target(p, h, "notes:draft.md"), Target { path: "/w/proj/notes:draft.md".into(), line: None });
        assert_eq!(resolve_target(p, h, "docs/a.md#L3").line, Some(3));
        assert_eq!(resolve_target(p, h, "docs/a.md#intro"), Target { path: "/w/proj/docs/a.md".into(), line: None });
        assert_eq!(resolve_target(p, h, "/abs/%C3%A9.md").path, Path::new("/abs/%C3%A9.md"));
    }

    #[test]
    fn reading() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        assert_eq!(read(&file("a.txt", b"hi\n")), FileBody::Text { text: "hi\n".into() });
        assert_eq!(read(&file("empty", b"")), FileBody::Text { text: String::new() });
        assert_eq!(read(&file("nul", &[0x66, 0x00])), FileBody::NotText);
        assert_eq!(read(&file("bad", &[0xff, 0xfe])), FileBody::NotText);
        let big = vec![b'a'; MAX_FILE_BYTES as usize + 1];
        assert_eq!(read(&file("big", &big)), FileBody::TooLarge { bytes: MAX_FILE_BYTES + 1 });
        assert!(matches!(read(&file("fits", &big[1..])), FileBody::Text { text } if text.len() as u64 == MAX_FILE_BYTES));
        assert_eq!(read(&dir.path().join("nope")), FileBody::Missing);
        assert!(matches!(read(dir.path()), FileBody::Unreadable { message } if !message.is_empty()));
    }

    #[test]
    fn what_is_not_a_plain_file_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let pipe = dir.path().join("pipe");
        let name = std::ffi::CString::new(pipe.to_str().unwrap()).unwrap();
        // SAFETY: a path of our own, as a C string.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        // Reading a pipe nobody writes to would never return; an endless device would never end.
        let (done, waiting) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = done.send((read(&pipe), read(Path::new("/dev/zero"))));
        });
        let (pipe, zero) = waiting.recv_timeout(std::time::Duration::from_secs(5)).expect("reading must not hang");
        assert!(matches!(pipe, FileBody::Unreadable { .. }), "{pipe:?}");
        assert!(matches!(zero, FileBody::Unreadable { .. }), "{zero:?}");
    }

    #[test]
    fn mentions() {
        assert_eq!(mention("docs/plan.md", 41, 44, "a\n\nb  \n\n"), "> docs/plan.md, lines 41–44\n> a\n>\n> b\n\n");
        assert_eq!(mention("src/ui.rs", 7, 7, "let x = 1;"), "> src/ui.rs, line 7\n> let x = 1;\n\n");
        // Qt hands a selection's line ends over as paragraph separators.
        assert_eq!(mention("a.rs", 1, 2, "x\u{2029}y"), "> a.rs, lines 1–2\n> x\n> y\n\n");
        assert_eq!(mention("a.rs", 3, 3, ""), "> a.rs, line 3\n\n");
    }

    #[test]
    fn display_paths() {
        assert_eq!(display_path(Path::new("/w/proj"), Path::new("/w/proj/docs/a.md")), "docs/a.md");
        assert_eq!(display_path(Path::new("/w/proj"), Path::new("/tmp/a.md")), "/tmp/a.md");
        assert_eq!(display_path(Path::new("/w/proj"), Path::new("/w/project2/a.md")), "/w/project2/a.md");
    }

    #[test]
    fn markdown_files() {
        assert!(is_markdown(Path::new("A.MD")) && is_markdown(Path::new("x.markdown")));
        assert!(!is_markdown(Path::new("x.rs")) && !is_markdown(Path::new("md")));
    }

    #[test]
    fn paths_are_tidied_without_the_filesystem() {
        assert_eq!(normalize(Path::new("/a/./b/../c")), Path::new("/a/c"));
        assert_eq!(normalize(Path::new("/../a")), Path::new("/a"));
    }
}
