//! The files attached to T3's messages, copied (never moved) to where
//! Kapelle keeps them.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::model::Id;
use crate::attachments::pasted::{self, MAX_BYTES};

/// Where an attachment went.
#[derive(Clone, Debug, PartialEq)]
pub enum Attached {
    /// Copied into the pasted folder, to show as a pasted image.
    Image(PathBuf),
    /// Copied to a folder of its own, under its name.
    File { name: String, path: PathBuf },
    /// Gone from T3, or not copied.
    Missing { name: String },
}

/// Copies `attachment`, one of a T3 message's `attachments`, from T3's
/// attachments folder `source_dir`: an image Kapelle takes as a pasted one
/// into `pasted_dir` under a new name, any other file to
/// `imported_dir/<new id>/<its name>`.
pub fn copy_attachment(source_dir: &Path, pasted_dir: &Path, imported_dir: &Path, attachment: &Value) -> Attached {
    let id = attachment["id"].as_str().unwrap_or("");
    let name = match attachment["name"].as_str() {
        Some(name) if !name.trim().is_empty() => name.to_string(),
        _ => id.to_string(),
    };
    let Some(source) = find(source_dir, id) else { return Attached::Missing { name } };
    let size = std::fs::metadata(&source).map(|metadata| metadata.len()).unwrap_or(u64::MAX);
    let image = attachment["mimeType"].as_str().and_then(pasted::extension).filter(|_| size <= MAX_BYTES as u64);
    if let Some(extension) = image {
        let path = pasted_dir.join(format!("{}.{extension}", Id::new()));
        return match std::fs::create_dir_all(pasted_dir).and_then(|()| std::fs::copy(&source, &path)) {
            Ok(_) => Attached::Image(path),
            Err(_) => Attached::Missing { name },
        };
    }
    // Only the name's last part, so a name can't lead out of its folder.
    let file_name = Path::new(&name).file_name().map(PathBuf::from).or_else(|| source.file_name().map(PathBuf::from)).unwrap_or_default();
    let dir = imported_dir.join(Id::new().to_string());
    let path = dir.join(file_name);
    match std::fs::create_dir_all(&dir).and_then(|()| std::fs::copy(&source, &path)) {
        Ok(_) => Attached::File { name, path },
        Err(_) => {
            let _ = std::fs::remove_dir_all(&dir);
            Attached::Missing { name }
        }
    }
}

/// The file in `dir` named `id` and an extension: whose name before its
/// last dot is `id`.
fn find(dir: &Path, id: &str) -> Option<PathBuf> {
    if id.is_empty() {
        return None;
    }
    std::fs::read_dir(dir).ok()?.filter_map(Result::ok).map(|entry| entry.path()).find(|path| {
        let name = path.file_name().and_then(|name| name.to_str()).unwrap_or("");
        name.rsplit_once('.').map_or(name, |(stem, _)| stem) == id && path.is_file()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n0123456789";

    fn entries(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir).map(|names| names.map(|entry| entry.unwrap().path()).collect()).unwrap_or_default()
    }

    #[test]
    fn attachments_are_copied_or_named() {
        let dir = tempfile::tempdir().unwrap();
        let (source, pasted, imported) = (dir.path().join("attachments"), dir.path().join("pasted"), dir.path().join("imported"));
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("a1.png"), PNG).unwrap();
        std::fs::write(source.join("a2-py.py"), "print(1)\n").unwrap();
        std::fs::write(source.join("a3.png"), vec![0; MAX_BYTES + 1]).unwrap();

        let image = json!({ "type": "image", "id": "a1", "name": "screen.png", "mimeType": "image/png", "sizeBytes": PNG.len() });
        let Attached::Image(path) = copy_attachment(&source, &pasted, &imported, &image) else { panic!("not an image") };
        assert_eq!(path.parent(), Some(pasted.as_path()));
        assert_eq!(path.extension().and_then(|e| e.to_str()), Some("png"));
        assert_ne!(path.file_stem().and_then(|s| s.to_str()), Some("a1"));
        assert_eq!(std::fs::read(&path).unwrap(), PNG);

        let script = json!({ "type": "file", "id": "a2-py", "name": "sim.py", "mimeType": "text/x-python", "sizeBytes": 9 });
        let Attached::File { name, path } = copy_attachment(&source, &pasted, &imported, &script) else { panic!("not a file") };
        assert_eq!(name, "sim.py");
        assert_eq!(path.file_name().and_then(|n| n.to_str()), Some("sim.py"));
        assert_eq!(path.parent().and_then(Path::parent), Some(imported.as_path()));
        assert_eq!(std::fs::read(&path).unwrap(), b"print(1)\n");

        let large = json!({ "type": "image", "id": "a3", "name": "big.png", "mimeType": "image/png", "sizeBytes": MAX_BYTES + 1 });
        let Attached::File { name, path } = copy_attachment(&source, &pasted, &imported, &large) else { panic!("not a file") };
        assert_eq!(name, "big.png");
        assert_eq!(std::fs::metadata(&path).unwrap().len(), MAX_BYTES as u64 + 1);

        let gone = json!({ "type": "file", "id": "a4", "name": "a.pdf", "mimeType": "application/pdf", "sizeBytes": 10 });
        assert_eq!(copy_attachment(&source, &pasted, &imported, &gone), Attached::Missing { name: "a.pdf".into() });

        assert_eq!(entries(&pasted).len(), 1);
        assert_eq!(entries(&imported).len(), 2);
        for name in ["a1.png", "a2-py.py", "a3.png"] {
            assert!(source.join(name).is_file(), "{name} is gone");
        }
    }
}
