//! What was typed and attached for each thread and not sent, kept on the disk so that it outlasts
//! the window: in a folder beside `ui.json`, `<thread>.json` with the text, and
//! `<thread>.held.json` with the images and files, written only when those change, as they may be
//! 14 MB. Two windows may share the folder: each writes only the drafts changed in it.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use kapelle_core::config::ensure_private_dir;
use kapelle_core::model::{AttachedFile, Id, PastedImage};
use serde_json::{Value, json};

use super::held::{attached_files, pasted_images};

const TEXT: &str = ".json";
const HELD: &str = ".held.json";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub text: String,
    pub images: Vec<PastedImage>,
    pub files: Vec<AttachedFile>,
}

/// What is known of a thread's draft.
#[derive(Default)]
struct Entry {
    text: String,
    /// For a thread not sent to yet, what `NewThreads` keeps it under.
    new_in: Option<Id>,
    /// The images and files; `None`: on the disk, not read yet.
    held: Option<(Vec<PastedImage>, Vec<AttachedFile>)>,
    text_changed: bool,
    held_changed: bool,
}

impl Entry {
    fn holds_nothing(&self) -> bool {
        self.held.as_ref().is_some_and(|(images, files)| images.is_empty() && files.is_empty())
    }
}

pub struct Drafts {
    folder: PathBuf,
    entries: HashMap<Id, Entry>,
}

impl Drafts {
    /// The drafts kept in `folder`: their texts are read, what is attached once it is asked for.
    pub fn open(folder: PathBuf) -> Drafts {
        let mut entries = HashMap::new();
        for file in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let name = file.file_name();
            let Some(thread) = name.to_str().and_then(|name| name.strip_suffix(TEXT)).and_then(|id| id.parse::<Id>().ok()) else { continue };
            let Some(kept) = read(&file.path()) else { continue };
            let held = if folder.join(format!("{thread}{HELD}")).exists() { None } else { Some(Default::default()) };
            let new_in = kept["newIn"].as_str().and_then(|id| id.parse().ok());
            entries.insert(thread, Entry { text: kept["text"].as_str().unwrap_or_default().into(), new_in, held, ..Entry::default() });
        }
        Drafts { folder, entries }
    }

    /// What was typed and attached for `thread` and not sent.
    pub fn get(&mut self, thread: Id) -> Draft {
        let held = self.path(thread, HELD);
        let Some(entry) = self.entries.get_mut(&thread) else { return Draft::default() };
        let (images, files) = entry.held.get_or_insert_with(|| {
            let mut kept = read(&held).unwrap_or_default();
            (pasted_images(kept["images"].take()), attached_files(kept["files"].take()))
        });
        Draft { text: entry.text.clone(), images: images.clone(), files: files.clone() }
    }

    /// `thread`'s text is `text` now: on the disk with the next `save`. `new_in`: what
    /// `NewThreads` keeps the thread under, while it is new.
    pub fn keep_text(&mut self, thread: Id, new_in: Option<Id>, text: &str) {
        let Some(entry) = self.entry(thread, text.is_empty()) else { return };
        if entry.text != text || entry.new_in != new_in {
            (entry.text, entry.new_in, entry.text_changed) = (text.into(), new_in, true);
        }
    }

    /// What is attached for `thread`, as `keep_text`.
    pub fn keep_held(&mut self, thread: Id, new_in: Option<Id>, images: Vec<PastedImage>, files: Vec<AttachedFile>) {
        let Some(entry) = self.entry(thread, images.is_empty() && files.is_empty()) else { return };
        let held = Some((images, files));
        if entry.held != held {
            // The text's file says that there is a draft, and whose, even when it has no text.
            (entry.held, entry.new_in, entry.held_changed, entry.text_changed) = (held, new_in, true, true);
        }
    }

    /// The thread's entry, made unless there is nothing to keep in it.
    fn entry(&mut self, thread: Id, nothing: bool) -> Option<&mut Entry> {
        if nothing {
            return self.entries.get_mut(&thread);
        }
        Some(self.entries.entry(thread).or_insert_with(|| Entry { held: Some(Default::default()), ..Entry::default() }))
    }

    /// Writes what changed since the last time.
    pub fn save(&mut self) {
        let changed: Vec<Id> = self.entries.iter().filter(|(_, entry)| entry.text_changed || entry.held_changed).map(|(thread, _)| *thread).collect();
        if changed.is_empty() {
            return;
        }
        if let Err(err) = ensure_private_dir(&self.folder) {
            return log::warn!("couldn't make {}: {err}", self.folder.display());
        }
        for thread in changed {
            let (text, held) = (self.path(thread, TEXT), self.path(thread, HELD));
            let Some(entry) = self.entries.get_mut(&thread) else { continue };
            if entry.text.is_empty() && entry.holds_nothing() {
                self.forget(thread);
                continue;
            }
            let mut written = Ok(());
            if entry.held_changed {
                written = match &entry.held {
                    Some((images, files)) if !entry.holds_nothing() => write(&held, &json!({"images": images, "files": files})),
                    _ => remove(&held),
                };
            }
            if written.is_ok() && entry.text_changed {
                written = write(&text, &json!({"text": entry.text, "newIn": entry.new_in}));
            }
            match written {
                Ok(()) => (entry.text_changed, entry.held_changed) = (false, false),
                // Tried again with the next change.
                Err(err) => log::warn!("couldn't keep the draft of {thread}: {err}"),
            }
        }
    }

    /// `thread` has no draft any more: it was sent, or the thread is gone.
    pub fn forget(&mut self, thread: Id) {
        self.entries.remove(&thread);
        for path in [self.path(thread, HELD), self.path(thread, TEXT)] {
            if let Err(err) = remove(&path) {
                log::warn!("couldn't remove {}: {err}", path.display());
            }
        }
    }

    /// The threads that weren't sent to yet, by what `NewThreads` keeps them under.
    pub fn begun(&self) -> HashMap<Id, Id> {
        self.entries.iter().filter_map(|(thread, entry)| Some((entry.new_in?, *thread))).collect()
    }

    fn path(&self, thread: Id, end: &str) -> PathBuf {
        self.folder.join(format!("{thread}{end}"))
    }
}

/// The JSON in the file at `path`; `None`, and said in the log, when it can't be read.
fn read(path: &Path) -> Option<Value> {
    let read = std::fs::read(path).and_then(|data| serde_json::from_slice::<Value>(&data).map_err(io::Error::from));
    read.inspect_err(|err| log::warn!("a draft can't be read, {}: {err}", path.display())).ok()
}

/// Replaces the file at `path` whole, readable by the user alone.
fn write(path: &Path, value: &Value) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let new = path.with_extension(format!("{}.new", std::process::id()));
    let mut file = std::fs::File::options().write(true).create(true).truncate(true).mode(0o600).open(&new)?;
    file.write_all(value.to_string().as_bytes())?;
    std::fs::rename(&new, path)
}

fn remove(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn image() -> PastedImage {
        PastedImage { media_type: "image/png".into(), data: "iVBO".into() }
    }

    fn file() -> AttachedFile {
        AttachedFile { name: "notes.txt".into(), data: "aGk=".into() }
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    #[test]
    fn a_draft_outlasts_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("drafts");
        let (written, attached) = (Id::new(), Id::new());
        let mut drafts = Drafts::open(folder.clone());
        drafts.keep_text(written, None, "zażółć\n**this**");
        drafts.keep_held(written, None, vec![image()], vec![file()]);
        // One with nothing but an image.
        drafts.keep_held(attached, None, vec![image()], Vec::new());
        assert!(!folder.exists(), "nothing is written while typing");
        drafts.save();
        let mut drafts = Drafts::open(folder.clone());
        assert_eq!(drafts.get(written), Draft { text: "zażółć\n**this**".into(), images: vec![image()], files: vec![file()] });
        assert_eq!(drafts.get(attached), Draft { images: vec![image()], ..Draft::default() });
        assert_eq!(drafts.get(Id::new()), Draft::default());
        // The user's alone.
        assert_eq!(std::fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o700);
        for name in names(&folder) {
            assert_eq!(std::fs::metadata(folder.join(&name)).unwrap().permissions().mode() & 0o777, 0o600, "{name}");
        }
    }

    #[test]
    fn nothing_is_left_of_a_draft_sent_or_emptied() {
        let dir = tempfile::tempdir().unwrap();
        let (sent, emptied) = (Id::new(), Id::new());
        let mut drafts = Drafts::open(dir.path().into());
        for thread in [sent, emptied] {
            drafts.keep_text(thread, None, "hi");
            drafts.keep_held(thread, None, vec![image()], Vec::new());
        }
        drafts.save();
        assert_eq!(names(dir.path()).len(), 4);
        drafts.forget(sent);
        assert_eq!(names(dir.path()).len(), 2);
        drafts.keep_held(emptied, None, Vec::new(), Vec::new());
        drafts.save();
        assert_eq!(names(dir.path()), [format!("{emptied}.json")], "its text is still there");
        drafts.keep_text(emptied, None, "");
        drafts.save();
        assert_eq!(names(dir.path()), [] as [String; 0]);
    }

    #[test]
    fn a_new_threads_draft_is_found_again_by_its_project() {
        let dir = tempfile::tempdir().unwrap();
        let (project, new, known) = (Id::new(), Id::new(), Id::new());
        let mut drafts = Drafts::open(dir.path().into());
        drafts.keep_text(new, Some(project), "an idea");
        drafts.keep_text(known, None, "more");
        drafts.save();
        assert_eq!(Drafts::open(dir.path().into()).begun(), [(project, new)].into());
    }

    #[test]
    fn a_file_cut_short_takes_no_other_draft_along() {
        let dir = tempfile::tempdir().unwrap();
        let (whole, cut) = (Id::new(), Id::new());
        let mut drafts = Drafts::open(dir.path().into());
        drafts.keep_text(whole, None, "whole");
        drafts.keep_held(whole, None, Vec::new(), vec![file()]);
        drafts.save();
        std::fs::write(dir.path().join(format!("{cut}.json")), r#"{"te"#).unwrap();
        std::fs::write(dir.path().join("notes.json"), "{}").unwrap();
        // What is attached can't be read either: the text still is.
        std::fs::write(dir.path().join(format!("{whole}.held.json")), "[").unwrap();
        let mut drafts = Drafts::open(dir.path().into());
        assert_eq!(drafts.get(whole), Draft { text: "whole".into(), ..Draft::default() });
        assert_eq!(drafts.get(cut), Draft::default());
    }

    #[test]
    fn typing_doesnt_write_what_is_attached_again() {
        let dir = tempfile::tempdir().unwrap();
        let thread = Id::new();
        let mut drafts = Drafts::open(dir.path().into());
        drafts.keep_text(thread, None, "a");
        drafts.keep_held(thread, None, vec![image()], Vec::new());
        drafts.save();
        let held = dir.path().join(format!("{thread}.held.json"));
        // Another's mark on it, gone if it were written again.
        std::fs::write(&held, std::fs::read_to_string(&held).unwrap() + "\n").unwrap();
        let mut drafts = Drafts::open(dir.path().into());
        drafts.keep_text(thread, None, "ab");
        drafts.save();
        assert!(std::fs::read_to_string(&held).unwrap().ends_with('\n'));
        assert_eq!(drafts.get(thread), Draft { text: "ab".into(), images: vec![image()], files: Vec::new() });
    }

    #[test]
    fn a_draft_changed_elsewhere_isnt_written_over() {
        let dir = tempfile::tempdir().unwrap();
        let (mine, theirs) = (Id::new(), Id::new());
        let mut here = Drafts::open(dir.path().into());
        here.keep_text(theirs, None, "old");
        here.save();
        let mut other = Drafts::open(dir.path().into());
        other.keep_text(theirs, None, "new");
        other.save();
        here.keep_text(mine, None, "mine");
        here.save();
        assert_eq!(Drafts::open(dir.path().into()).get(theirs).text, "new");
    }
}
