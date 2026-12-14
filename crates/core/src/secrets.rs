//! Secrets the user gives an agent: a password or a token the agent asked for with the `kapelle`
//! server's `request_secret`. The value goes from the window to the service in a command and from
//! there into a file only the user can read, in the runtime folder (memory, not disk); the agent is
//! told the file's path, never the value. Nothing else keeps it: not the database, not a log, not
//! an event, and no `Debug` shows it.

use std::fmt;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::{Paths, ensure_private_dir};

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
    fn remove_takes_the_files_away() {
        let root = tempfile::tempdir().unwrap();
        let (one, two) = (write(root.path(), &Secret("a".into())).unwrap(), write(root.path(), &Secret("b".into())).unwrap());
        let gone = root.path().join("gone");
        remove(&[one.clone(), gone, two.clone()]);
        assert!(!one.exists() && !two.exists());
        assert!(root.path().exists());
    }
}
