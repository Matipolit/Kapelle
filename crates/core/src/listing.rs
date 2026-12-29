//! The files and folders of a project, by their paths from its folder, to name one in a message
//! (`window::mention`). Like `rg`, it skips hidden files and what `.gitignore` names, read even
//! outside a git repository.

use std::collections::HashMap;
use std::io;
use std::path::Path;

use ignore::WalkBuilder;

/// The most paths listed, and the most of them in one folder, so that one full of data doesn't
/// leave out the rest.
const MOST: usize = 50_000;
const MOST_IN_A_FOLDER: usize = 2_000;
/// The most bytes the paths have together: they go in one message.
const MOST_BYTES: usize = 4 << 20;

/// Paths from the folder listed, in order; a folder's ends in `/`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listing {
    pub paths: Vec<String>,
    /// There are more than were listed.
    pub more: bool,
}

/// A walk of `root` as Kapelle's searches take it: in path order, without what is hidden or ignored.
pub(crate) fn walker(root: &Path) -> WalkBuilder {
    let mut builder = WalkBuilder::new(root);
    builder.hidden(true).require_git(false).sort_by_file_path(|a, b| a.cmp(b));
    builder
}

/// What `folder` holds, at any depth. It may take a while: not for the service's own thread.
pub fn list(folder: &Path) -> io::Result<Listing> {
    if !std::fs::metadata(folder)?.is_dir() {
        return Err(io::Error::other(crate::files::NOT_A_FOLDER));
    }
    let entries = walker(folder).build().flatten().filter(|entry| entry.depth() > 0);
    Ok(cut(entries.filter_map(|entry| {
        let path = entry.path().strip_prefix(folder).ok()?.to_str()?;
        let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent).to_owned();
        let end = if entry.file_type().is_some_and(|kind| kind.is_dir()) { "/" } else { "" };
        Some((parent, format!("{path}{end}")))
    })))
}

/// As many of `paths` (each after the folder it is in) as a listing holds.
fn cut(paths: impl Iterator<Item = (String, String)>) -> Listing {
    let mut listing = Listing::default();
    let (mut bytes, mut in_folder) = (0, HashMap::<String, usize>::new());
    for (parent, path) in paths {
        if listing.paths.len() == MOST || bytes + path.len() > MOST_BYTES {
            listing.more = true;
            break;
        }
        let beside = in_folder.entry(parent).or_default();
        if *beside == MOST_IN_A_FOLDER {
            listing.more = true;
            continue;
        }
        *beside += 1;
        bytes += path.len();
        listing.paths.push(path);
    }
    listing
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(files: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for file in files {
            let path = dir.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        dir
    }

    #[test]
    fn what_a_project_holds_is_listed_from_its_folder() {
        let dir = folder(&["Cargo.toml", "src/main.rs", "src/ui/chat.rs", ".env", ".git/config", "target/debug/app", "my notes.md"]);
        std::fs::write(dir.path().join(".gitignore"), "target/\n").unwrap();
        let listed = list(dir.path()).unwrap();
        assert_eq!(listed.paths, ["Cargo.toml", "my notes.md", "src/", "src/main.rs", "src/ui/", "src/ui/chat.rs"]);
        assert!(!listed.more);
        assert_eq!(list(tempfile::tempdir().unwrap().path()).unwrap(), Listing::default());
    }

    #[test]
    fn a_link_isnt_followed_and_a_name_that_isnt_text_is_passed_over() {
        use std::os::unix::ffi::OsStrExt;
        let dir = folder(&["a/b.txt"]);
        std::os::unix::fs::symlink(dir.path(), dir.path().join("a/round")).unwrap();
        std::fs::write(dir.path().join(std::ffi::OsStr::from_bytes(b"\xff.txt")), "").unwrap();
        assert_eq!(list(dir.path()).unwrap().paths, ["a/", "a/b.txt", "a/round"]);
    }

    #[test]
    fn a_folder_that_isnt_there_is_said() {
        assert!(list(Path::new("/nonexistent/kapelle")).is_err());
        let dir = folder(&["file"]);
        assert!(list(&dir.path().join("file")).is_err());
    }

    #[test]
    fn a_huge_folder_doesnt_push_the_others_out() {
        let dir = folder(&["src/main.rs"]);
        let data = dir.path().join("data");
        std::fs::create_dir(&data).unwrap();
        for n in 0..MOST_IN_A_FOLDER + 5 {
            std::fs::write(data.join(format!("{n:05}")), "").unwrap();
        }
        let listed = list(dir.path()).unwrap();
        assert!(listed.more);
        assert_eq!(listed.paths.iter().filter(|path| path.starts_with("data/0")).count(), MOST_IN_A_FOLDER);
        assert!(listed.paths.contains(&"src/main.rs".to_string()));
    }

    #[test]
    fn the_list_ends_somewhere() {
        let paths = |n: usize| (0..n).map(|n| (format!("d{}", n / 100), format!("d{}/{n}", n / 100)));
        let (short, long) = (cut(paths(MOST)), cut(paths(MOST + 1)));
        assert_eq!((short.paths.len(), short.more), (MOST, false));
        assert_eq!((long.paths.len(), long.more), (MOST, true));
        let wide = "x".repeat(MOST_BYTES / 10);
        let heavy = cut((0..20).map(|n| (n.to_string(), format!("{n}/{wide}"))));
        assert!(heavy.more && heavy.paths.iter().map(String::len).sum::<usize>() <= MOST_BYTES);
    }
}
