//! How the window starts, what it opens onto, and starting Kapelle again.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use kapelle_core::config::Paths;
use kapelle_core::service::ServiceConfig;
use kapelle_core::window::UiState;

use crate::instance;

/// Set by `main` before the window opens.
pub static START: Mutex<Option<Start>> = Mutex::new(None);

/// The data this Kapelle runs on (`--data`), for the windows it opens on other Kapelles.
pub static DATA_NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// What the window shows: this computer's service, or another Kapelle's.
pub enum Backing {
    Local(ServiceConfig),
    /// Another Kapelle, reached as `name` with `identity`.
    /// What Show me shows from there goes through sockets in `dir`.
    Remote { host: kapelle_core::config::RemoteHost, identity: kapelle_core::access::Identity, name: String, dir: PathBuf },
    /// This computer's service, running without a window, at its window socket.
    Service { socket: PathBuf },
}

pub struct Start {
    pub service: Backing,
    /// Where this Kapelle keeps things, for connecting to the paired computers whose projects are
    /// shown; `None` in a window on another Kapelle.
    pub paths: Option<Paths>,
    /// Where what is folded in the sidebar is kept.
    pub ui_file: PathBuf,
    /// Hears from later Kapelles asking for the window; none for another Kapelle's.
    pub instance: Option<instance::Listener>,
    /// Open the thread last active once the threads are known (`--shot`).
    pub open_newest: bool,
    /// Then open this file in the reader (`--open-file`).
    pub open_file: Option<String>,
    /// Then send this message to it (`--send`, for measuring).
    pub send: Option<String>,
    /// Files the first composer shown holds, as if picked (`--attach`).
    pub attach: Vec<String>,
    /// What went wrong as the window started, to show at once.
    pub problem: Option<String>,
}

/// Whether this process's program was replaced on disk, by an update or a build.
pub(crate) fn exe_replaced() -> bool {
    std::fs::read_link("/proc/self/exe").is_ok_and(|exe| exe_replaced_at(&exe))
}

/// Whether `exe`, as `/proc/self/exe` links to it, is a program since replaced.
pub(crate) fn exe_replaced_at(exe: &Path) -> bool {
    exe.to_string_lossy().ends_with(" (deleted)")
}

/// What to run to start Kapelle again: as it was started (`argv0`, found on `PATH` if bare), so
/// that an update's program is the one started; else the program this process runs.
pub(crate) fn program_to_start(argv0: Option<std::ffi::OsString>, exe: PathBuf) -> PathBuf {
    match argv0 {
        Some(argv0) if !argv0.is_empty() => argv0.into(),
        _ => exe.to_string_lossy().strip_suffix(" (deleted)").map(PathBuf::from).unwrap_or(exe),
    }
}

/// Starts Kapelle again on this data once this process has ended (`--after`), with a
/// window.
pub(crate) fn start_again() {
    let program = program_to_start(std::env::args_os().next(), std::env::current_exe().unwrap_or_else(|_| "kapelle".into()));
    let data = DATA_NAME.get().cloned().unwrap_or_else(|| "default".into());
    if let Err(err) = std::process::Command::new(&program).args(["--data", &data, "--after", &std::process::id().to_string()]).spawn() {
        log::error!("couldn't start Kapelle again as {}: {err}", program.display());
    }
}

pub(crate) fn load_state(path: &Path) -> UiState {
    std::fs::read(path).ok().and_then(|data| serde_json::from_slice(&data).ok()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_replaced_program_is_known_by_its_link() {
        assert!(exe_replaced_at(Path::new("/usr/bin/kapelle (deleted)")));
        assert!(!exe_replaced_at(Path::new("/usr/bin/kapelle")));
    }

    #[test]
    fn kapelle_starts_again_as_it_was_started() {
        assert_eq!(program_to_start(Some("kapelle".into()), PathBuf::from("/usr/bin/kapelle (deleted)")), PathBuf::from("kapelle"));
        assert_eq!(program_to_start(Some("/opt/k/kapelle".into()), PathBuf::from("/x")), PathBuf::from("/opt/k/kapelle"));
        assert_eq!(program_to_start(None, PathBuf::from("/usr/bin/kapelle (deleted)")), PathBuf::from("/usr/bin/kapelle"));
    }
}
