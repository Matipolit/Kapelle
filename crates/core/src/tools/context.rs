//! What the laptop asks of a project on the PC: its instructions (the `CLAUDE.md` files Claude Code
//! would read there) and the folders the user picks it from. Plain functions over the file system:
//! the service runs them off its task.

use std::fs;
use std::path::{Path, PathBuf};

use crate::remote::wire::InstructionFile;

/// The most characters of one instructions file that are sent.
const MAX_CHARS: usize = 40_000;

/// The project's instructions: each `CLAUDE.md` from `/` down to `dir` (outermost first), then
/// `CLAUDE.local.md` in `dir`. `~/.claude/CLAUDE.md` is left out: the laptop's own applies. Each
/// is cut to `MAX_CHARS` characters; a file that can't be read, or isn't a regular file, is skipped.
pub fn instructions(dir: &Path) -> Vec<InstructionFile> {
    if !dir.is_dir() {
        return Vec::new();
    }
    let users = dirs::home_dir().map(|home| home.join(".claude/CLAUDE.md"));
    let mut paths: Vec<PathBuf> = dir.ancestors().map(|at| at.join("CLAUDE.md")).filter(|path| Some(path) != users.as_ref()).collect();
    paths.reverse();
    paths.push(dir.join("CLAUDE.local.md"));
    paths.into_iter().filter_map(|path| Some(InstructionFile { text: read_cut(&path)?, path: path.to_string_lossy().into_owned() })).collect()
}

/// The file's text, at most `MAX_CHARS` characters; `None` unless it is a regular file that reads.
fn read_cut(path: &Path) -> Option<String> {
    // A pipe would block the read for good.
    if !fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    Some(match text.char_indices().nth(MAX_CHARS) {
        Some((at, _)) => text[..at].to_owned(),
        None => text.into_owned(),
    })
}

/// The folders in `path` (`""` or `~` is the home folder, `~/…` in it, a relative path from it):
/// the folder's canonical path and its subfolders' names (symlinks to folders among them), sorted
/// regardless of case, hidden ones last. A path that isn't a folder is the error to show.
pub fn list_dir(path: &str) -> Result<(String, Vec<String>), String> {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    let not_a_folder = || format!("{path} isn't a folder on {}.", hostname());
    let given = if path.is_empty() { home.clone() } else { super::resolve(&home, path) };
    let folder = fs::canonicalize(&given).ok().filter(|folder| folder.is_dir()).ok_or_else(not_a_folder)?;
    let entries = fs::read_dir(&folder).map_err(|err| format!("Couldn't list {} on {}: {err}", folder.display(), hostname()))?;
    let mut folders: Vec<String> = entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            // Through a symlink: a link to a folder is one to open.
            fs::metadata(entry.path()).ok()?.is_dir().then(|| entry.file_name().to_string_lossy().into_owned())
        })
        .collect();
    folders.sort_by(|a, b| (a.starts_with('.'), a.to_lowercase(), a).cmp(&(b.starts_with('.'), b.to_lowercase(), b)));
    Ok((folder.to_string_lossy().into_owned(), folders))
}

/// This machine's name.
pub fn hostname() -> String {
    let mut name = [0u8; 256];
    // SAFETY: the buffer is as long as the length given; gethostname writes a name into it.
    let ok = unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len()) } == 0;
    let end = name.iter().position(|b| *b == 0).unwrap_or(name.len());
    match String::from_utf8_lossy(&name[..end]) {
        found if ok && !found.is_empty() => found.into_owned(),
        _ => "this machine".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_files_are_cut_by_characters() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("CLAUDE.md");
        fs::write(&path, "ż".repeat(MAX_CHARS + 10)).unwrap();
        assert_eq!(read_cut(&path).unwrap().chars().count(), MAX_CHARS);
        assert_eq!(read_cut(tmp.path()), None);
    }
}
