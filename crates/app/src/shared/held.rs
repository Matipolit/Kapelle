//! What the composer holds for a message besides its text: images and files.

use std::path::{Path, PathBuf};

use kapelle_core::attachments::attached;
use kapelle_core::files;
use kapelle_core::model::{AttachedFile, PastedImage};
use kapelle_core::protocol::ImageBody;
use serde_json::{Value, json};

/// The images the composer holds, as it hands them over; what isn't one
/// is passed over.
pub(crate) fn pasted_images(held: Value) -> Vec<PastedImage> {
    let Value::Array(held) = held else { return Vec::new() };
    held.into_iter().filter_map(|image| serde_json::from_value(image).ok()).collect()
}

/// An image as the composer holds it: what is sent, and a `data:` URL to
/// show it with.
pub(crate) fn held_image(media_type: &str, data: &str) -> Value {
    json!({"url": format!("data:{media_type};base64,{data}"), "mediaType": media_type, "data": data})
}

/// The files the composer holds, as it hands them over; what isn't one is
/// passed over.
pub(crate) fn attached_files(held: Value) -> Vec<AttachedFile> {
    let Value::Array(held) = held else { return Vec::new() };
    held.into_iter().filter_map(|file| serde_json::from_value(file).ok()).collect()
}

/// A file as the composer holds it: what is sent, and its size to show.
pub(crate) fn held_file(name: &str, size: u64, data: String) -> Value {
    json!({"name": name, "size": attached::size_text(size), "data": data})
}

/// Files picked or dropped for a message, as the composer holds them:
/// `{images, files, problem}`. Those `image` encodes are images, as if
/// pasted; any other file is read whole, unless it is a folder, too large
/// or can't be read, which `problem` says, a line each.
pub(crate) fn attach_paths(paths: impl IntoIterator<Item = PathBuf>, image: impl Fn(&Path) -> Option<crate::images::Encoded>) -> Value {
    let (mut images, mut files, mut problems) = (Vec::new(), Vec::new(), Vec::new());
    for path in paths {
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
        // Nothing but a file is read: a pipe or a device could never end.
        match std::fs::metadata(&path) {
            Ok(metadata) if metadata.is_dir() => problems.push(format!("{name} is a folder; attach the files in it instead.")),
            Ok(metadata) if !metadata.is_file() => problems.push(format!("{name} isn't a file Kapelle can attach.")),
            Ok(_) if let Some(encoded) = image(&path) => images.push(pasted_image(encoded)),
            Ok(metadata) if metadata.len() > attached::MAX_BYTES as u64 => problems.push(format!(
                "{name} is too large to attach ({}; {} at most).",
                attached::size_text(metadata.len()),
                attached::size_text(attached::MAX_BYTES as u64)
            )),
            Err(err) => problems.push(format!("Kapelle couldn't read {name}: {err}")),
            Ok(_) => match std::fs::read(&path) {
                Ok(bytes) => files.push(held_file(&name, bytes.len() as u64, files::base64(&bytes))),
                Err(err) => problems.push(format!("Kapelle couldn't read {name}: {err}")),
            },
        }
    }
    json!({"images": images, "files": files, "problem": problems.join("\n")})
}

/// An image off the clipboard, as the composer holds it.
pub(crate) fn pasted_image(encoded: crate::images::Encoded) -> Value {
    held_image(&encoded.media_type, &files::base64(&encoded.bytes))
}

/// What an image that can't be shown says instead.
pub(crate) fn image_problem(body: &ImageBody) -> String {
    match body {
        ImageBody::Image { .. } => String::new(),
        ImageBody::NotImage => "isn't an image Kapelle can show".into(),
        ImageBody::TooLarge { bytes } => format!("is too large to show ({} MB)", bytes / 1_000_000),
        ImageBody::Missing => "isn't there".into(),
        ImageBody::Unreadable { message } => format!("can't be read: {message}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasted_images_come_from_the_composer_as_it_holds_them() {
        let held = json!([{"mediaType": "image/png", "data": "AAAA", "url": "data:image/png;base64,AAAA"}]);
        assert_eq!(pasted_images(held), [PastedImage { media_type: "image/png".into(), data: "AAAA".into() }]);
        assert!(pasted_images(Value::Null).is_empty());
        assert!(pasted_images(json!([{"nothing": 1}])).is_empty());
    }

    #[test]
    fn picked_files_are_images_or_files_or_a_problem() {
        let dir = tempfile::tempdir().unwrap();
        let (shot, notes, big, folder) = (dir.path().join("shot.png"), dir.path().join("notes.txt"), dir.path().join("big.bin"), dir.path().join("logs"));
        std::fs::write(&shot, b"png").unwrap();
        std::fs::write(&notes, b"foo").unwrap();
        std::fs::File::create(&big).unwrap().set_len(attached::MAX_BYTES as u64 + 1).unwrap();
        std::fs::create_dir(&folder).unwrap();
        let image = |path: &Path| (path.extension()? == "png").then(|| crate::images::Encoded { media_type: "image/png".into(), bytes: b"foo".to_vec() });
        let held = attach_paths([shot, notes, big, folder, dir.path().join("gone.txt"), PathBuf::from("/dev/null")], image);
        assert_eq!(held["images"], json!([{"mediaType": "image/png", "data": "Zm9v", "url": "data:image/png;base64,Zm9v"}]));
        assert_eq!(held["files"], json!([{"name": "notes.txt", "size": "3 B", "data": "Zm9v"}]));
        let problems: Vec<&str> = held["problem"].as_str().unwrap().lines().collect();
        assert_eq!(problems[..2], ["big.bin is too large to attach (10.5 MB; 10.5 MB at most).", "logs is a folder; attach the files in it instead."]);
        assert!(problems[2].starts_with("Kapelle couldn't read gone.txt: "), "{problems:?}");
        assert_eq!(problems[3], "null isn't a file Kapelle can attach.");
        assert_eq!(attach_paths([], image), json!({"images": [], "files": [], "problem": ""}));
    }
}
