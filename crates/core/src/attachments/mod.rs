//! What a message brings with it besides its words: images pasted into it (`pasted`) and files
//! attached to it (`attached`). Both are saved as files under Kapelle's data folder and linked from
//! the message's Markdown, so that wherever the text goes they go with it.

use std::path::{Path, PathBuf};

use crate::model::{AttachedFile, PastedImage};

pub mod attached;
pub mod moved;
pub mod pasted;

/// `text` with the Markdown of `files` (as `markdown` writes it, a line each) after it, a blank
/// line between; before it instead if, after, the text's Markdown would take the lines in (a code
/// block left open): `shows` says whether a text shows them all.
fn attach<T>(text: &str, files: &[T], markdown: impl Fn(&[T]) -> String, shows: impl Fn(&str) -> bool) -> String {
    if files.is_empty() {
        return text.to_string();
    }
    let lines = markdown(files);
    if text.trim().is_empty() {
        return lines;
    }
    let after = format!("{}\n\n{lines}", text.trim_end());
    if shows(&after) {
        return after;
    }
    format!("{lines}\n\n{text}")
}

/// The images and files of a message, saved. A message that isn't taken leaves nothing: dropped,
/// they are deleted again, unless they were kept.
pub struct Staged {
    pasted: Vec<PathBuf>,
    attached: Vec<attached::Saved>,
    /// The thread's folder of attached files.
    folder: PathBuf,
    kept: bool,
}

impl Staged {
    /// Saves `images` in `pasted_dir` and `files` in `folder`, a thread's folder of attached
    /// files; if one can't be, none is kept, and why is said in words for the user.
    pub fn save(pasted_dir: &Path, folder: &Path, images: &[PastedImage], files: &[AttachedFile]) -> Result<Staged, String> {
        let mut staged = Staged { pasted: Vec::new(), attached: Vec::new(), folder: PathBuf::new(), kept: false };
        for image in images {
            staged.pasted.push(pasted::save(pasted_dir, image)?);
        }
        staged.folder = folder.to_path_buf();
        for file in files {
            staged.attached.push(attached::save(folder, file)?);
        }
        Ok(staged)
    }

    /// `text` with the images and files linked from it: from here on its text carries them.
    /// `attached_root`: the folder the threads' folders of attached files are in.
    pub fn attach(&self, text: &str, pasted_dir: &Path, attached_root: &Path) -> String {
        attached::attach(&pasted::attach(text, &self.pasted, pasted_dir), &self.attached, attached_root)
    }

    pub fn has_images(&self) -> bool {
        !self.pasted.is_empty()
    }

    /// The name of the first attached file.
    pub fn first_file(&self) -> Option<String> {
        self.attached.first().and_then(|file| file.path.file_name()).map(|name| name.to_string_lossy().into_owned())
    }

    /// The message was taken: its images and files stay.
    pub fn keep(mut self) {
        self.kept = true;
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if self.kept {
            return;
        }
        for path in self.pasted.iter().chain(self.attached.iter().map(|file| &file.path)) {
            let _ = std::fs::remove_file(path);
        }
        // Only if empty: the thread's earlier files stay. Not before a file was to go into it.
        if !self.folder.as_os_str().is_empty() {
            let _ = std::fs::remove_dir(&self.folder);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::base64;

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir).map(|entries| entries.map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
        names.sort();
        names
    }

    #[test]
    fn what_a_message_brought_goes_unless_kept() {
        let dir = tempfile::tempdir().unwrap();
        let (pasted_dir, root) = (dir.path().join("pasted"), dir.path().join("attached"));
        let folder = root.join("t");
        let image = PastedImage { media_type: "image/png".into(), data: base64(b"\x89PNG\r\n\x1a\n0123456789") };
        let file = |name: &str| AttachedFile { name: name.into(), data: base64(b"hello") };
        // An earlier message's file stays, and with it the folder.
        Staged::save(&pasted_dir, &folder, &[], &[file("old.txt")]).unwrap().keep();
        let staged = Staged::save(&pasted_dir, &folder, &[image.clone()], &[file("a.txt")]).unwrap();
        assert!(staged.has_images());
        assert_eq!(staged.first_file().as_deref(), Some("a.txt"));
        let text = staged.attach("look", &pasted_dir, &root);
        assert_eq!(pasted::found_in(&text, &pasted_dir).len(), 1, "{text}");
        assert_eq!(attached::found_in(&text, &root).len(), 1, "{text}");
        assert_eq!((names(&pasted_dir).len(), names(&folder)), (1, vec!["a.txt".to_string(), "old.txt".to_string()]));
        drop(staged);
        assert_eq!((names(&pasted_dir).len(), names(&folder)), (0, vec!["old.txt".to_string()]));
        // One that can't be saved takes those before it with it, and an empty folder.
        let other = root.join("u");
        let broken = AttachedFile { name: "b.bin".into(), data: "%%%".into() };
        assert!(Staged::save(&pasted_dir, &other, &[image], &[file("a.txt"), broken]).is_err());
        assert!(names(&pasted_dir).is_empty() && !other.exists());
    }
}
