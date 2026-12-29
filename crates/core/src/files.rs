//! Files an agent points at, for the reader: finding the file a link
//! means, reading it (as text, or as an image), and quoting a passage of
//! it back into a message. Nothing here writes.

use std::io::Read;
use std::path::{Component, Path, PathBuf};

use crate::protocol::{FileBody, ImageBody};

/// A larger file isn't shown.
pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// A larger image isn't shown.
pub const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;

/// What the reader says of a folder, and of a pipe, a device or the like.
pub const IS_A_FOLDER: &str = "It is a folder.";
pub const NOT_A_FILE: &str = "It isn't a regular file.";
/// What is said of a file where a folder was asked for.
pub const NOT_A_FOLDER: &str = "It isn't a folder.";

/// Whether `path` is in `folder`, `..` and `.` taken as they go. `on_disk`: both are on this
/// computer, and where links lead counts (a link in the folder to a file elsewhere is
/// elsewhere); a path that isn't there yet is taken by its name.
pub fn is_within(folder: &Path, path: &Path, on_disk: bool) -> bool {
    let tidy = |path: &Path| {
        let mut tidy = PathBuf::new();
        for component in path.components() {
            match component {
                Component::ParentDir => {
                    tidy.pop();
                }
                Component::CurDir => {}
                other => tidy.push(other),
            }
        }
        tidy
    };
    let (mut folder, mut path) = (tidy(folder), tidy(path));
    if on_disk {
        folder = std::fs::canonicalize(&folder).unwrap_or(folder);
        path = std::fs::canonicalize(&path).unwrap_or(path);
    }
    path.starts_with(&folder)
}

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

/// The file a Markdown image's address means: a path, absolute, from the
/// home folder (`~/`), relative to `project`, or a `file://` URL.
pub fn resolve_image(project: &Path, home: &Path, target: &str) -> PathBuf {
    let text = target.trim();
    let name = match text.strip_prefix("file://") {
        Some(rest) => percent_decode(rest),
        None => text.to_string(),
    };
    let path = match name.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => project.join(name),
    };
    normalize(&path)
}

/// An image file as a `data:` URL the window can show, or why it can't be.
pub fn read_image(path: &Path) -> ImageBody {
    let unreadable = |err: std::io::Error| match err.kind() {
        std::io::ErrorKind::NotFound => ImageBody::Missing,
        _ => ImageBody::Unreadable { message: err.to_string() },
    };
    let about = match std::fs::metadata(path) {
        Ok(about) => about,
        Err(err) => return unreadable(err),
    };
    if !about.is_file() {
        return ImageBody::NotImage;
    }
    if about.len() > MAX_IMAGE_BYTES {
        return image_body(path, &[], about.len());
    }
    let mut bytes = Vec::new();
    match std::fs::File::open(path).and_then(|file| file.take(MAX_IMAGE_BYTES + 1).read_to_end(&mut bytes)) {
        Err(err) => unreadable(err),
        Ok(_) => image_body(path, &bytes, bytes.len() as u64),
    }
}

/// The image's media type, from what its bytes begin with (SVG, which is
/// text, from its name).
fn image_type(path: &Path, bytes: &[u8]) -> Option<&'static str> {
    const MAGIC: &[(&[u8], &str)] = &[
        (b"\x89PNG\r\n\x1a\n", "image/png"),
        (b"\xff\xd8\xff", "image/jpeg"),
        (b"GIF87a", "image/gif"),
        (b"GIF89a", "image/gif"),
        (b"BM", "image/bmp"),
    ];
    if let Some((_, kind)) = MAGIC.iter().find(|(magic, _)| bytes.starts_with(magic)) {
        return Some(kind);
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    let svg = path.extension().and_then(|extension| extension.to_str()).is_some_and(|extension| extension.eq_ignore_ascii_case("svg"));
    (svg && std::str::from_utf8(bytes).is_ok_and(|text| text.contains("<svg"))).then_some("image/svg+xml")
}

/// An image's bytes, read here or on another machine, as `read_image` shows them; `size` is the
/// file's size.
pub fn image_body(path: &Path, bytes: &[u8], size: u64) -> ImageBody {
    let size = size.max(bytes.len() as u64);
    if size > MAX_IMAGE_BYTES {
        return ImageBody::TooLarge { bytes: size };
    }
    match image_type(path, bytes) {
        Some(kind) => ImageBody::Image { url: data_url(kind, bytes) },
        None => ImageBody::NotImage,
    }
}

fn data_url(kind: &str, bytes: &[u8]) -> String {
    format!("data:{kind};base64,{}", base64(bytes))
}

/// The names the reader reads as images, whatever they hold.
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg"];

/// Whether `path` is named as an image is.
pub fn is_image_name(path: &Path) -> bool {
    path.extension().and_then(|extension| extension.to_str()).is_some_and(|extension| IMAGE_EXTENSIONS.iter().any(|known| extension.eq_ignore_ascii_case(known)))
}

/// The most of `path` the reader reads: an image's limit for an image's name, else the text's.
pub fn read_limit(path: &Path) -> u64 {
    if is_image_name(path) { MAX_IMAGE_BYTES } else { MAX_FILE_BYTES }
}

/// Standard base64, padded.
pub fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8) | u32::from(*chunk.get(2).unwrap_or(&0));
        for (at, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            out.push(if at <= chunk.len() { ALPHABET[(n >> shift) as usize & 63] as char } else { '=' });
        }
    }
    out
}

/// Standard base64 back to its bytes; `None` if it isn't that. Padding
/// is required, line breaks are not taken.
pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let value = |byte: u8| match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let bytes = text.as_bytes();
    if bytes.len() % 4 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    let quads = bytes.len() / 4;
    for (at, quad) in bytes.chunks(4).enumerate() {
        // `=` only at the end of the last group, at most two.
        let padding = quad.iter().rev().take_while(|byte| **byte == b'=').count();
        if padding > 2 || (padding > 0 && at + 1 != quads) {
            return None;
        }
        let mut n = 0u32;
        for byte in &quad[..4 - padding] {
            n = (n << 6) | u32::from(value(*byte)?);
        }
        n <<= 6 * padding as u32;
        out.extend_from_slice(&n.to_be_bytes()[1..4 - padding]);
    }
    Some(out)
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

/// The file as the reader shows it: its text or image, or why it can't be shown.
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
        return FileBody::Unreadable { message: IS_A_FOLDER.into() };
    }
    // A pipe would never finish and a device might never end: only what is
    // a file is read.
    if !about.is_file() {
        return FileBody::Unreadable { message: NOT_A_FILE.into() };
    }
    let limit = read_limit(path);
    if about.len() > limit {
        return file_body(path, Vec::new(), about.len());
    }
    // No more than the limit, whatever the file has grown to since it was asked.
    let mut bytes = Vec::new();
    let read = std::fs::File::open(path).and_then(|file| file.take(limit + 1).read_to_end(&mut bytes));
    match read {
        Err(err) => unreadable(err),
        Ok(_) => {
            let size = bytes.len() as u64;
            file_body(path, bytes, size)
        }
    }
}

/// A file's bytes, read here or on another machine, as `read` shows them; `size` is the file's
/// size. A file named as an image is one, or isn't shown; any other is text, or else an image if
/// its bytes begin as one does (text may begin so too: `BMI,age`).
pub fn file_body(path: &Path, bytes: Vec<u8>, size: u64) -> FileBody {
    let size = size.max(bytes.len() as u64);
    if size > read_limit(path) {
        return FileBody::TooLarge { bytes: size };
    }
    let image = |bytes: &[u8]| image_type(path, bytes).map(|kind| FileBody::Image { url: data_url(kind, bytes) });
    if is_image_name(path) {
        return image(&bytes).unwrap_or(FileBody::NotImage);
    }
    if !bytes.contains(&0) && std::str::from_utf8(&bytes).is_ok() {
        return String::from_utf8(bytes).map_or(FileBody::NotText, |text| FileBody::Text { text });
    }
    image(&bytes).unwrap_or(FileBody::NotText)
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
    // Some toolkits hand a selection's line ends over as paragraph separators.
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

/// `.` and `..` taken out without asking the filesystem. A leading `~`,
/// a home left for another machine to find, is as far up as `..` goes.
pub(crate) fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if out.as_os_str() != "~" {
                    out.pop();
                }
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
    fn within_a_folder_is_by_its_path_and_where_its_links_go() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("p");
        std::fs::create_dir_all(project.join("src")).unwrap();
        std::fs::write(project.join("src/a.rs"), "").unwrap();
        std::fs::write(dir.path().join("out.txt"), "").unwrap();
        std::os::unix::fs::symlink(dir.path().join("out.txt"), project.join("link")).unwrap();
        assert!(is_within(&project, &project.join("src/a.rs"), true));
        assert!(is_within(&project, &project.join("src/../src/a.rs"), true));
        // Not there yet: by its path alone.
        assert!(is_within(&project, &project.join("new.rs"), true));
        assert!(!is_within(&project, &project.join("../out.txt"), true));
        assert!(!is_within(&project, &dir.path().join("out.txt"), true));
        assert!(!is_within(&project, &project.join("link"), true));
        assert!(!is_within(&project, Path::new("/etc/hostname"), true));
        // On another computer, the path alone.
        assert!(is_within(Path::new("/home/u/p"), Path::new("/home/u/p/./a/../b"), false));
        assert!(!is_within(Path::new("/home/u/p"), Path::new("/home/u/p/../q"), false));
        assert!(!is_within(Path::new("/home/u/p"), Path::new("/home/u/pq"), false));
    }

    #[test]
    fn base64_is_standard() {
        // RFC 4648, section 10, and the two letters past `z` and `9`.
        let vectors: [(&[u8], &str); 10] = [
            (b"", ""),
            (b"f", "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (b"foob", "Zm9vYg=="),
            (b"fooba", "Zm9vYmE="),
            (b"foobar", "Zm9vYmFy"),
            (&[0xfb, 0xff], "+/8="),
            (&[0xff, 0xfe, 0x00], "//4A"),
            (&[0x00, 0x10, 0x83, 0x10, 0x51, 0x87, 0x20, 0x92, 0x8b, 0x30, 0xd3, 0x8f, 0x41, 0x14, 0x93, 0x51, 0x55, 0x97, 0x61, 0x96, 0x9b, 0x71, 0xd7, 0x9f, 0x82, 0x18, 0xa3, 0x92, 0x59, 0xa7, 0xa2, 0x9a, 0xab, 0xb2, 0xdb, 0xaf, 0xc3, 0x1c, 0xb3, 0xd3, 0x5d, 0xb7, 0xe3, 0x9e, 0xbb, 0xf3, 0xdf, 0xbf], "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"),
        ];
        for (bytes, text) in vectors {
            assert_eq!(base64(bytes), text, "{bytes:?}");
        }
    }

    #[test]
    fn base64_decodes() {
        for bytes in [&b""[..], b"f", b"fo", b"foo", b"foobar", &[0xff, 0xfe, 0x00]] {
            assert_eq!(base64_decode(&base64(bytes)).as_deref(), Some(bytes));
        }
        assert_eq!(base64_decode("not base64!"), None);
        assert_eq!(base64_decode("Zg="), None);
    }

    #[test]
    fn images_resolve_and_read() {
        let (p, h) = (Path::new("/w/proj"), Path::new("/home/u"));
        assert_eq!(resolve_image(p, h, "shots/a.png"), PathBuf::from("/w/proj/shots/a.png"));
        assert_eq!(resolve_image(p, h, "/tmp/a.png"), PathBuf::from("/tmp/a.png"));
        assert_eq!(resolve_image(p, h, "~/a.png"), PathBuf::from("/home/u/a.png"));
        assert_eq!(resolve_image(p, h, "file:///tmp/my%20shot.png"), PathBuf::from("/tmp/my shot.png"));
        // A colon is part of a name here, not a line.
        assert_eq!(resolve_image(p, h, "/tmp/at 12:30.png"), PathBuf::from("/tmp/at 12:30.png"));

        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("a.png");
        std::fs::write(&png, b"\x89PNG\r\n\x1a\nrest").unwrap();
        assert_eq!(read_image(&png), ImageBody::Image { url: "data:image/png;base64,iVBORw0KGgpyZXN0".into() });
        let svg = dir.path().join("b.svg");
        std::fs::write(&svg, "<svg xmlns='http://www.w3.org/2000/svg'/>").unwrap();
        assert!(matches!(read_image(&svg), ImageBody::Image { url } if url.starts_with("data:image/svg+xml;base64,")));
        let text = dir.path().join("c.png");
        std::fs::write(&text, "not a picture").unwrap();
        assert_eq!(read_image(&text), ImageBody::NotImage);
        assert_eq!(read_image(&dir.path().join("gone.png")), ImageBody::Missing);
        assert_eq!(read_image(dir.path()), ImageBody::NotImage);
    }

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
        // A home left for another machine, `~`, is as far up as `..` goes, as `/` is.
        let away = Path::new("~");
        assert_eq!(resolve_target(p, away, "~/../x.md").path, Path::new("~/x.md"));
        assert_eq!(resolve_target(p, away, "~/a/../notes.md:3"), Target { path: "~/notes.md".into(), line: Some(3) });
        assert_eq!(resolve_image(p, away, "~/a/../../b.png"), PathBuf::from("~/b.png"));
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
    fn bodies_from_bytes_read_elsewhere() {
        assert_eq!(file_body(Path::new("a"), b"hi\n".to_vec(), 3), FileBody::Text { text: "hi\n".into() });
        assert_eq!(file_body(Path::new("a"), Vec::new(), 0), FileBody::Text { text: String::new() });
        assert_eq!(file_body(Path::new("a"), vec![0x66, 0x00], 2), FileBody::NotText);
        assert_eq!(file_body(Path::new("a"), vec![0xff, 0xfe], 2), FileBody::NotText);
        // Its size says it is too large, whatever bytes came.
        assert_eq!(file_body(Path::new("a"), Vec::new(), MAX_FILE_BYTES + 1), FileBody::TooLarge { bytes: MAX_FILE_BYTES + 1 });
        assert_eq!(file_body(Path::new("a"), vec![b'a'; MAX_FILE_BYTES as usize + 1], 5), FileBody::TooLarge { bytes: MAX_FILE_BYTES + 1 });
        let png = b"\x89PNG\r\n\x1a\nrest";
        assert_eq!(image_body(Path::new("a.png"), png, png.len() as u64), ImageBody::Image { url: "data:image/png;base64,iVBORw0KGgpyZXN0".into() });
        assert_eq!(image_body(Path::new("a.png"), b"not a picture", 13), ImageBody::NotImage);
        assert_eq!(image_body(Path::new("b.svg"), b"<svg/>", 6), ImageBody::Image { url: "data:image/svg+xml;base64,PHN2Zy8+".into() });
        assert_eq!(image_body(Path::new("a.png"), b"", MAX_IMAGE_BYTES + 1), ImageBody::TooLarge { bytes: MAX_IMAGE_BYTES + 1 });
    }

    #[test]
    fn image_names() {
        assert!(is_image_name(Path::new("render/a.PNG")) && is_image_name(Path::new("b.jpeg")) && is_image_name(Path::new("c.svg")));
        assert!(!is_image_name(Path::new("a.rs")) && !is_image_name(Path::new("png")) && !is_image_name(Path::new("a.png.txt")));
        assert_eq!(read_limit(Path::new("a.webp")), MAX_IMAGE_BYTES);
        assert_eq!(read_limit(Path::new("a.md")), MAX_FILE_BYTES);
    }

    #[test]
    fn file_body_by_name() {
        let png = b"\x89PNG\r\n\x1a\nrest".to_vec();
        let url = "data:image/png;base64,iVBORw0KGgpyZXN0".to_owned();
        assert_eq!(file_body(Path::new("a.png"), png.clone(), 12), FileBody::Image { url: url.clone() });
        // Not named as one, but its bytes are an image's.
        assert_eq!(file_body(Path::new("render"), png.clone(), 12), FileBody::Image { url });
        assert_eq!(file_body(Path::new("a.png"), b"hello".to_vec(), 5), FileBody::NotImage);
        // An image's name takes the image's limit, anything else the text's.
        assert_eq!(file_body(Path::new("a.png"), Vec::new(), MAX_IMAGE_BYTES + 1), FileBody::TooLarge { bytes: MAX_IMAGE_BYTES + 1 });
        let big = [png.clone(), vec![0; MAX_FILE_BYTES as usize]].concat();
        let size = big.len() as u64;
        assert!(matches!(file_body(Path::new("a.png"), big, size), FileBody::Image { .. }));
        assert_eq!(file_body(Path::new("render"), Vec::new(), MAX_FILE_BYTES + 1), FileBody::TooLarge { bytes: MAX_FILE_BYTES + 1 });
        assert_eq!(file_body(Path::new("a.txt"), b"hi\n".to_vec(), 3), FileBody::Text { text: "hi\n".into() });
        assert_eq!(file_body(Path::new("a.bin"), vec![0x66, 0x00], 2), FileBody::NotText);
        let svg = b"<svg xmlns='http://www.w3.org/2000/svg'/>".to_vec();
        assert!(matches!(file_body(Path::new("a.svg"), svg.clone(), 41), FileBody::Image { url } if url.starts_with("data:image/svg+xml;base64,")));
        // Without its name an SVG is text.
        assert!(matches!(file_body(Path::new("a.xml"), svg, 41), FileBody::Text { .. }));
    }

    #[test]
    fn text_that_begins_as_an_image_does_is_text() {
        // `BM` begins a bitmap, and many a line.
        assert_eq!(file_body(Path::new("notes.txt"), b"BMW\n".to_vec(), 4), FileBody::Text { text: "BMW\n".into() });
        assert_eq!(file_body(Path::new("bmi.csv"), b"BMI,age\n".to_vec(), 8), FileBody::Text { text: "BMI,age\n".into() });
    }

    #[test]
    fn read_for_the_reader() {
        let dir = tempfile::tempdir().unwrap();
        let big = [b"\x89PNG\r\n\x1a\n".as_slice(), &vec![0; MAX_FILE_BYTES as usize]].concat();
        std::fs::write(dir.path().join("big.png"), &big).unwrap();
        assert!(matches!(read(&dir.path().join("big.png")), FileBody::Image { .. }));
        std::fs::create_dir(dir.path().join("shots.png")).unwrap();
        assert_eq!(read(&dir.path().join("shots.png")), FileBody::Unreadable { message: IS_A_FOLDER.into() });
        assert_eq!(read(&dir.path().join("gone.png")), FileBody::Missing);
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
        // Some toolkits hand a selection's line ends over as paragraph separators.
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
