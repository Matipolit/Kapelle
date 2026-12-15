//! What the laptop asks of a project on the PC: its instructions (the `CLAUDE.md` files Claude Code
//! would read there), the folders the user picks it from, and the files the reader shows. Plain
//! functions over the file system: the service runs them off its task.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::machine::wire::{FileKind, InstructionFile};

/// The most characters of one instructions file that are sent.
const MAX_CHARS: usize = 40_000;

/// The project's instructions, as Claude Code reads a project's memory: at each level from `/` down
/// to `dir` (outermost first), `CLAUDE.md` then `.claude/CLAUDE.md`; then `CLAUDE.local.md` in
/// `dir`. `~/.claude/CLAUDE.md` is left out, also when the home folder is one of the levels: the
/// laptop's own applies. Each is cut to `MAX_CHARS` characters; a file that can't be read, or isn't
/// a regular file, is skipped.
pub fn instructions(dir: &Path) -> Vec<InstructionFile> {
    instructions_with_home(dir, dirs::home_dir().as_deref())
}

fn instructions_with_home(dir: &Path, home: Option<&Path>) -> Vec<InstructionFile> {
    if !dir.is_dir() {
        return Vec::new();
    }
    // The user's file by its path and by its real one, so a symlink on the way doesn't let it in.
    let users: Vec<PathBuf> = home.map(|home| home.join(".claude/CLAUDE.md")).into_iter().flat_map(|path| [fs::canonicalize(&path).ok(), Some(path)]).flatten().collect();
    let theirs = |path: &PathBuf| users.contains(path) || fs::canonicalize(path).is_ok_and(|real| users.contains(&real));
    let levels: Vec<&Path> = dir.ancestors().collect();
    let mut paths: Vec<PathBuf> = levels.iter().rev().flat_map(|at| [at.join("CLAUDE.md"), at.join(".claude/CLAUDE.md")]).filter(|path| !theirs(path)).collect();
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

/// The folders in `path` (`""` or `~` is the home folder `home`, this process's if `None`; `~/…`
/// in it, a relative path from it): the folder's canonical path and its subfolders' names
/// (symlinks to folders among them), sorted regardless of case, hidden ones last. A path that isn't
/// a folder is the error to show.
pub fn list_dir(path: &str, home: Option<&Path>) -> Result<(String, Vec<String>), String> {
    let home = home.map(Path::to_path_buf).or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from("/"));
    let not_a_folder = || format!("{path} isn't a folder on {}.", hostname());
    let given = if path.is_empty() { home.clone() } else { super::resolve_with_home(&home, path, Some(&home)) };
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

/// A file for the reader: `path` absolute, or `~/…` in the home folder `home` (this process's if
/// `None`); a relative one is refused. Its resolved path, what it is, its size, and its bytes if it is a file of at most `max`
/// (none, else). A pipe or a device isn't read, as it might never end; what can't be read is the
/// error to show.
pub fn read_file(path: &str, max: u64, home: Option<&Path>) -> Result<(String, FileKind, u64, Vec<u8>), String> {
    // A relative path would be read from wherever this service happens to run.
    if !(path.starts_with('/') || path == "~" || path.starts_with("~/")) {
        return Err(format!("Couldn't read {path} on {}: the path must start with / or ~/.", hostname()));
    }
    let home = home.map(Path::to_path_buf).or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from("/"));
    let resolved = super::resolve_with_home(&home, path, Some(&home));
    let name = resolved.to_string_lossy().into_owned();
    let unreadable = |err: io::Error| format!("Couldn't read {name} on {}: {err}", hostname());
    let about = match fs::metadata(&resolved) {
        Ok(about) => about,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok((name, FileKind::Missing, 0, Vec::new())),
        Err(err) => return Err(unreadable(err)),
    };
    if about.is_dir() {
        return Ok((name, FileKind::Folder, 0, Vec::new()));
    }
    if !about.is_file() {
        return Ok((name, FileKind::Other, 0, Vec::new()));
    }
    if about.len() > max {
        return Ok((name, FileKind::File, about.len(), Vec::new()));
    }
    // No more than `max`, whatever the file has grown to since.
    let mut bytes = Vec::new();
    fs::File::open(&resolved).and_then(|file| file.take(max.saturating_add(1)).read_to_end(&mut bytes)).map_err(unreadable)?;
    let size = bytes.len() as u64;
    if size > max {
        bytes.clear();
    }
    Ok((name, FileKind::File, size, bytes))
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
    fn the_users_own_file_is_left_out_when_home_is_a_level() {
        let tmp = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(tmp.path()).unwrap();
        let dir = home.join("project");
        fs::create_dir_all(dir.join(".claude")).unwrap();
        fs::create_dir_all(home.join(".claude")).unwrap();
        fs::write(home.join("CLAUDE.md"), "home\n").unwrap();
        fs::write(home.join(".claude/CLAUDE.md"), "the user's\n").unwrap();
        fs::write(dir.join("CLAUDE.md"), "project\n").unwrap();
        fs::write(dir.join(".claude/CLAUDE.md"), "project memory\n").unwrap();
        let ours: Vec<String> = instructions_with_home(&dir, Some(&home)).into_iter().filter(|file| file.path.starts_with(home.to_str().unwrap())).map(|file| file.text).collect();
        assert_eq!(ours, ["home\n", "project\n", "project memory\n"]);
    }

    #[test]
    fn only_paths_from_the_root_or_home_are_read() {
        let tmp = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(tmp.path()).unwrap();
        fs::write(home.join("x"), "x").unwrap();
        // A relative path would be read from wherever the service runs.
        let refused = format!("Couldn't read x on {}: the path must start with / or ~/.", hostname());
        assert_eq!(read_file("x", 10, Some(&home)), Err(refused));
        assert_eq!(read_file("~/x", 10, Some(&home)).map(|read| read.1), Ok(FileKind::File));
        assert_eq!(read_file(home.join("x").to_str().unwrap(), 10, Some(&home)).map(|read| read.1), Ok(FileKind::File));
        assert_eq!(read_file("~", 10, Some(&home)).map(|read| read.1), Ok(FileKind::Folder));
    }

    #[test]
    fn long_files_are_cut_by_characters() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("CLAUDE.md");
        fs::write(&path, "ż".repeat(MAX_CHARS + 10)).unwrap();
        assert_eq!(read_cut(&path).unwrap().chars().count(), MAX_CHARS);
        assert_eq!(read_cut(tmp.path()), None);
    }
}
