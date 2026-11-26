//! Images pasted into a message: saved as files under Kapelle's data
//! folder, linked from the message's Markdown, and read back when the
//! message goes to the agent.

use std::path::{Path, PathBuf};

use pulldown_cmark::{Event, Parser, Tag};

use crate::files::{self, base64_decode};
use crate::model::{Id, PastedImage};
use crate::protocol::ImageBody;

/// A larger image isn't taken: its base64 would pass the 5 MB Claude takes.
pub const MAX_BYTES: usize = 3_750_000;

/// The words a pasted image's Markdown shows for it.
const ALT: &str = "Pasted image";

/// The file name's extension for each media type taken.
pub(crate) fn extension(media_type: &str) -> Option<&'static str> {
    match media_type {
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        "image/gif" => Some("gif"),
        "image/webp" => Some("webp"),
        _ => None,
    }
}

/// Writes a pasted image into `dir` (made if missing) under a new name,
/// or says, in words for the user, why it isn't taken.
pub fn save(dir: &Path, image: &PastedImage) -> Result<PathBuf, String> {
    let Some(extension) = extension(&image.media_type) else {
        return Err(format!("Kapelle can't send an image of type {}.", image.media_type));
    };
    let Some(bytes) = base64_decode(&image.data) else { return Err("A pasted image isn't valid.".into()) };
    if bytes.len() > MAX_BYTES {
        return Err(format!("A pasted image is too large ({:.1} MB; {:.2} MB at most).", bytes.len() as f64 / 1e6, MAX_BYTES as f64 / 1e6));
    }
    let path = dir.join(format!("{}.{extension}", Id::new()));
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&path, &bytes))
        .map_err(|err| format!("Kapelle couldn't save a pasted image: {err}"))?;
    Ok(path)
}

/// The Markdown that shows pasted images: one line each.
pub fn markdown(paths: &[PathBuf]) -> String {
    paths.iter().map(|path| format!("![{ALT}](<{}>)", path.display())).collect::<Vec<_>>().join("\n")
}

/// `text` with the Markdown for pasted images after it, a blank line
/// between; before it instead if, after, the text's Markdown would take
/// them in (a code block left open).
pub fn attach(text: &str, paths: &[PathBuf], dir: &Path) -> String {
    if paths.is_empty() {
        return text.to_string();
    }
    let images = markdown(paths);
    if text.trim().is_empty() {
        return images;
    }
    let after = format!("{}\n\n{images}", text.trim_end());
    if found_in(&after, dir) == paths {
        return after;
    }
    format!("{images}\n\n{text}")
}

/// The pasted images a message shows, in order: its Markdown images whose
/// address is a file right in `dir`. Any other image is the user's own
/// writing and never goes with the message.
pub fn found_in(text: &str, dir: &Path) -> Vec<PathBuf> {
    Parser::new(text)
        .filter_map(|event| match event {
            Event::Start(Tag::Image { dest_url, .. }) => Some(files::normalize(Path::new(dest_url.as_ref()))),
            _ => None,
        })
        .filter(|path| path.is_absolute() && path.parent() == Some(dir))
        .collect()
}

/// A pasted image read back to go to the agent; `None` if it is gone or
/// isn't an image any more.
pub fn load(path: &Path) -> Option<PastedImage> {
    let ImageBody::Image { url } = files::read_image(path) else { return None };
    let (media_type, data) = url.strip_prefix("data:")?.split_once(";base64,")?;
    extension(media_type)?;
    Some(PastedImage { media_type: media_type.into(), data: data.into() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::base64;

    /// The start of a PNG and a few bytes: enough to be taken for one.
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n0123456789";

    fn png() -> PastedImage {
        PastedImage { media_type: "image/png".into(), data: base64(PNG) }
    }

    fn saved(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir).map(|names| names.map(|entry| entry.unwrap().path()).collect()).unwrap_or_default()
    }

    #[test]
    fn pasted_images_save_and_load() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().join("pasted");
        let path = save(&dir, &png()).unwrap();
        assert_eq!(path.parent(), Some(dir.as_path()));
        assert_eq!(path.extension().and_then(|e| e.to_str()), Some("png"));
        assert_eq!(std::fs::read(&path).unwrap(), PNG);
        assert_eq!(load(&path), Some(png()));
        let jpeg = PastedImage { media_type: "image/jpeg".into(), data: base64(b"\xff\xd8\xff\xe0abc") };
        assert_eq!(save(&dir, &jpeg).unwrap().extension().and_then(|e| e.to_str()), Some("jpg"));
        assert_eq!(load(&dir.join("missing.png")), None);
    }

    #[test]
    fn pasted_images_are_checked() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().join("pasted");
        let svg = PastedImage { media_type: "image/svg+xml".into(), data: base64(b"<svg/>") };
        assert!(save(&dir, &svg).unwrap_err().contains("type"), "{:?}", save(&dir, &svg));
        let big = PastedImage { media_type: "image/png".into(), data: base64(&vec![0; MAX_BYTES + 1]) };
        assert!(save(&dir, &big).unwrap_err().contains("too large"));
        let broken = PastedImage { media_type: "image/png".into(), data: "%%%".into() };
        assert!(save(&dir, &broken).unwrap_err().contains("isn't valid"));
        assert!(saved(&dir).is_empty());
    }

    #[test]
    fn images_are_attached_where_they_show() {
        let dir = Path::new("/d/pasted");
        let a = [dir.join("a.png")];
        assert_eq!(attach("look  \n", &a, dir), "look\n\n![Pasted image](</d/pasted/a.png>)");
        assert_eq!(attach(" ", &a, dir), "![Pasted image](</d/pasted/a.png>)");
        assert_eq!(attach("look", &[], dir), "look");
        let open = "this fails:\n```\nTraceback";
        assert_eq!(attach(open, &a, dir), format!("![Pasted image](</d/pasted/a.png>)\n\n{open}"));
        assert_eq!(found_in(&attach(open, &a, dir), dir), a);
    }

    #[test]
    fn pasted_found_in_text() {
        let dir = Path::new("/d/pasted");
        let (a, e) = (dir.join("a.png"), dir.join("e.jpg"));
        let text = "see\n\n![Pasted image](/d/pasted/a.png)\n![x](/tmp/b.png)\n![Pasted image](/d/pasted/../c.png)\n\
                    ![Pasted image](/d/pasted/e.jpg)\n`![Pasted image](/d/pasted/f.png)`";
        assert_eq!(found_in(text, dir), [a.clone(), e.clone()]);
        let text = format!("look\n\n{}", markdown(&[a.clone(), e.clone()]));
        assert_eq!(found_in(&text, dir), [a, e]);
        // A folder with a space in its name.
        let spaced = Path::new("/my data/pasted");
        assert_eq!(found_in(&markdown(&[spaced.join("a.png")]), spaced), [spaced.join("a.png")]);
    }
}
