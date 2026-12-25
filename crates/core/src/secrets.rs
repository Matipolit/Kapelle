//! Secrets the user gives an agent: a password or a token the agent asked for with the `kapelle`
//! server's `request_secret`. The value goes from the window to the service in a command and from
//! there into a file only the user can read, in the runtime folder (memory, not disk); the agent is
//! told the file's path, never the value. Nothing else keeps it: not the database, not a log, not
//! an event, and no `Debug` shows it.
//!
//! Each thread's files are in a folder named by its id (`thread_dir`), with a mark when its secrets
//! are on another machine, and a note of what each was given as and where it is (`Given`), so that a
//! Kapelle starting again knows whose each is (`found`).

use std::fmt;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::{Paths, ensure_private_dir};
use crate::model::Id;

/// A secret's value. Its `Debug` says only that it is one.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(pub String);

impl Secret {
    /// The value itself, for writing it where it goes.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// Where the instance whose places are `paths` writes given secrets: `secrets` in its own runtime
/// folder, `$XDG_RUNTIME_DIR/kapelle/<name>/secrets`. `None` without `XDG_RUNTIME_DIR`: the
/// runtime folder is on disk then, and a secret is never written to disk.
pub fn dir_for(paths: &Paths) -> Option<PathBuf> {
    dir_in(paths, dirs::runtime_dir().as_deref())
}

/// Like `dir_for`, with the runtime folder in memory given: `None` if there is none, or if the
/// instance's runtime folder isn't in it.
fn dir_in(paths: &Paths, runtime_base: Option<&Path>) -> Option<PathBuf> {
    runtime_base.filter(|base| paths.runtime_dir.starts_with(base)).map(|_| paths.runtime_dir.join("secrets"))
}

/// Writes `value` to a new file in `dir`, which is made the user's alone (0700) if it isn't: the
/// file is the user's alone too (0600), and named at random, never after what it holds. Its path.
pub fn write(dir: &Path, value: &Secret) -> io::Result<PathBuf> {
    use std::os::unix::fs::OpenOptionsExt;
    ensure_private_dir(dir)?;
    let path = dir.join(uuid::Uuid::new_v4().simple().to_string());
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
    if let Err(err) = file.write_all(value.expose().as_bytes()) {
        drop(file);
        remove(std::slice::from_ref(&path));
        return Err(err);
    }
    Ok(path)
}

/// Deletes the files at `paths`; one already gone is no matter.
pub fn remove(paths: &[PathBuf]) {
    for path in paths {
        if let Err(err) = std::fs::remove_file(path)
            && err.kind() != io::ErrorKind::NotFound
        {
            log::warn!("couldn't delete the secret's file {}: {err}", path.display());
        }
    }
}

/// Where in `dir` the secrets given to `thread` go: a folder each, so that a Kapelle starting
/// again knows whose each file is (`found`).
pub fn thread_dir(dir: &Path, thread: Id) -> PathBuf {
    dir.join(thread.to_string())
}

/// What a mark in a thread's folder is named before the machine's id: the thread's secrets are on
/// that machine. It holds nothing.
const ON_MACHINE: &str = "on-";

/// Marks in `dir` that `thread`'s secrets are on the machine with the id `machine`, for a Kapelle
/// starting again to have it told when they go.
pub fn mark_machine(dir: &Path, thread: Id, machine: Id) -> io::Result<()> {
    let folder = thread_dir(dir, thread);
    ensure_private_dir(&folder)?;
    std::fs::write(folder.join(format!("{ON_MACHINE}{machine}")), "")
}

/// What Kapelle keeps of a secret given to a thread, besides its file: never its value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Given {
    /// What the agent asked for: "sudo password for alice".
    pub label: String,
    /// Its file, here or on `machine`.
    pub path: PathBuf,
    #[serde(default)]
    pub machine: Option<Id>,
}

/// The note in a thread's folder of the secrets it was given.
const NOTE: &str = "given.json";

/// Notes in `dir` all the secrets `thread` was `given`.
pub fn note(dir: &Path, thread: Id, given: &[Given]) -> io::Result<()> {
    let folder = thread_dir(dir, thread);
    ensure_private_dir(&folder)?;
    std::fs::write(folder.join(NOTE), serde_json::to_vec(given)?)
}

/// Deletes `thread`'s folder in `dir`, with whatever is in it.
pub fn remove_thread(dir: &Path, thread: Id) {
    remove_all(&thread_dir(dir, thread));
}

/// Deletes `path`, a folder with what is in it or a file; one already gone is no matter.
pub fn remove_all(path: &Path) {
    let removed = if path.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
    if let Err(err) = removed
        && err.kind() != io::ErrorKind::NotFound
    {
        log::warn!("couldn't delete {}: {err}", path.display());
    }
}

/// A thread's folder, as a Kapelle starting finds it.
#[derive(Debug, PartialEq)]
pub struct Found {
    pub thread: Id,
    /// The files of the secrets given to it here.
    pub files: Vec<PathBuf>,
    /// The machine its secrets are on, if it was given some there.
    pub machine: Option<Id>,
    /// What it was given, as far as it was noted.
    pub given: Vec<Given>,
}

/// The threads' folders in `dir`, as `write` and `mark_machine` leave them. Anything else there
/// (a file outside a thread's folder, a folder not named by a thread's id, a mark not named by a
/// machine's) is whose no one can tell, and is deleted.
pub fn found(dir: &Path) -> Vec<Found> {
    let mut threads = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let thread = entry.file_name().to_str().and_then(|name| name.parse::<Id>().ok());
        let Some(thread) = thread.filter(|_| path.is_dir()) else {
            remove_all(&path);
            continue;
        };
        let mut found = Found { thread, files: Vec::new(), machine: None, given: Vec::new() };
        for entry in std::fs::read_dir(&path).into_iter().flatten().flatten() {
            let inner = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == NOTE {
                found.given = std::fs::read(&inner).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
                continue;
            }
            match name.strip_prefix(ON_MACHINE).map(str::parse::<Id>) {
                Some(Ok(machine)) => found.machine = Some(machine),
                None if inner.is_file() => found.files.push(inner),
                _ => remove_all(&inner),
            }
        }
        found.files.sort();
        threads.push(found);
    }
    threads
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::model::Id;
    use crate::protocol::Command;

    #[test]
    fn a_secrets_debug_never_shows_it() {
        let secret = Secret("hunter2".into());
        assert_eq!(secret.expose(), "hunter2");
        assert!(!format!("{secret:?}").contains("hunter2"), "{secret:?}");
        let given = Command::GiveSecret { thread: Id::new(), ask: Id::new(), value: secret };
        let shown = format!("{given:?} {given:#?}");
        assert!(!shown.contains("hunter2") && shown.contains("Secret("), "{shown}");
    }

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn each_instance_has_its_own_folder_in_memory() {
        let run = PathBuf::from("/run/user/1000");
        let default = Paths::for_data_in("default", Some(run.clone()));
        assert_eq!(dir_in(&default, Some(&run)), Some(run.join("kapelle/default/secrets")));
        let work = Paths::for_data_in("work", Some(run.clone()));
        assert_eq!(dir_in(&work, Some(&run)), Some(run.join("kapelle/work/secrets")));
        // Data named `secrets` has its own, apart from every other's.
        let named = Paths::for_data_in("secrets", Some(run.clone()));
        assert_eq!(dir_in(&named, Some(&run)), Some(run.join("kapelle/secrets/secrets")));
        // Without a runtime folder the instance's is on disk, beside its data: none then.
        let on_disk = Paths::for_data_in("work", None);
        assert_eq!(dir_in(&on_disk, None), None);
        assert_eq!(dir_in(&on_disk, Some(&run)), None);
    }

    #[test]
    fn a_written_secret_is_private() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("kapelle/secrets");
        let path = write(&dir, &Secret("sudo password: s3cr3t".into())).unwrap();
        assert_eq!(path.parent(), Some(dir.as_path()));
        assert_eq!((mode(&dir), mode(&path)), (0o700, 0o600));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "sudo password: s3cr3t");
        let name = path.file_name().unwrap().to_str().unwrap();
        assert!(name.len() >= 32 && !name.contains("sudo") && !name.contains("s3cr3t"), "{name}");
        // Another, beside it, under another name; a folder that was open to others is closed.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let other = write(&dir, &Secret("token".into())).unwrap();
        assert_ne!(other, path);
        assert_eq!(mode(&dir), 0o700);
    }

    #[test]
    fn found_names_each_threads_files_and_machine_and_deletes_the_rest() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let (here, there, both, machine) = (Id::new(), Id::new(), Id::new(), Id::new());
        let mut written = vec![write(&thread_dir(dir, here), &Secret("a".into())).unwrap(), write(&thread_dir(dir, here), &Secret("b".into())).unwrap()];
        written.sort();
        mark_machine(dir, there, machine).unwrap();
        let mine = write(&thread_dir(dir, both), &Secret("c".into())).unwrap();
        mark_machine(dir, both, machine).unwrap();
        let given = vec![Given { label: "sudo".into(), path: mine.clone(), machine: None }, Given { label: "token".into(), path: "/run/x".into(), machine: Some(machine) }];
        note(dir, both, &given).unwrap();
        // Whose no one can tell.
        let loose = write(dir, &Secret("d".into())).unwrap();
        std::fs::create_dir(dir.join("not-a-thread")).unwrap();
        std::fs::write(thread_dir(dir, here).join("on-not-a-machine"), "").unwrap();
        std::fs::create_dir(thread_dir(dir, here).join("inner")).unwrap();
        let mut got = found(dir);
        got.sort_by_key(|found| found.thread.to_string());
        let mut wanted = vec![
            Found { thread: here, files: written, machine: None, given: Vec::new() },
            Found { thread: there, files: Vec::new(), machine: Some(machine), given: Vec::new() },
            Found { thread: both, files: vec![mine], machine: Some(machine), given },
        ];
        wanted.sort_by_key(|found| found.thread.to_string());
        assert_eq!(got, wanted);
        assert!(!loose.exists() && !dir.join("not-a-thread").exists());
        assert!(!thread_dir(dir, here).join("on-not-a-machine").exists() && !thread_dir(dir, here).join("inner").exists());
        // A thread's folder goes whole.
        remove_thread(dir, both);
        assert!(!thread_dir(dir, both).exists() && thread_dir(dir, here).exists());
        // Nothing there at all is no matter.
        assert_eq!(found(&dir.join("none")), Vec::new());
    }

    #[test]
    fn remove_takes_the_files_away() {
        let root = tempfile::tempdir().unwrap();
        let (one, two) = (write(root.path(), &Secret("a".into())).unwrap(), write(root.path(), &Secret("b".into())).unwrap());
        let gone = root.path().join("gone");
        remove(&[one.clone(), gone, two.clone()]);
        assert!(!one.exists() && !two.exists());
        assert!(root.path().exists());
    }
}
