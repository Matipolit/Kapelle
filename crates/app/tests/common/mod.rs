//! What the app's integration tests share: Kapelle run on throwaway data, and the live tests' way of
//! following a service.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use kapelle_core::protocol::Event;
use kapelle_core::service::Handle;

/// This build of `kapelle` on the data `t` in `dir`, with no display, its runtime folder `dir`, and
/// machines started directly (`fake_ssh.sh`).
pub fn kapelle(dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kapelle"));
    command
        .args(args)
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("XDG_RUNTIME_DIR", dir)
        .env("PATH", "/usr/bin:/bin")
        .env("KAPELLE_BIN", env!("CARGO_BIN_EXE_kapelle"))
        .env("KAPELLE_REMOTE_START", "direct")
        .env("KAPELLE_REMOTE_IDLE_SECS", "2")
        .env_remove("RUST_LOG")
        .env_remove("XDG_ACTIVATION_TOKEN")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DISPLAY")
        .env_remove("QT_QPA_PLATFORM")
        .env_remove("KAPELLE_REMOTE_CAPTURE")
        .stdin(Stdio::null());
    command
}

/// The config file of the data `t` in `dir`.
pub fn config_file(dir: &Path) -> PathBuf {
    dir.join("config/kapelle/profiles/t/config.json")
}

/// The fake ssh: this computer, as a "PC".
pub fn fake_ssh() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake_ssh.sh")
}

pub fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

pub fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// How long the real thing may take for one step.
pub const PATIENCE: Duration = Duration::from_secs(60);

/// How long the turn may take.
pub const TURN: Duration = Duration::from_secs(180);

pub struct Live {
    pub _dir: tempfile::TempDir,
    pub handle: Option<Handle>,
    pub events: Receiver<Event>,
    pub seen: RefCell<Vec<Event>>,
}

impl Live {
    pub fn send(&self, command: kapelle_core::protocol::Command) {
        self.handle.as_ref().unwrap().send(command);
    }

    /// The next event `wanted` accepts, or `None` after `time`.
    pub fn wait_for(&self, time: Duration, wanted: impl Fn(&Event) -> bool) -> Option<Event> {
        let deadline = Instant::now() + time;
        loop {
            match self.events.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(event) => {
                    self.seen.borrow_mut().push(event.clone());
                    if wanted(&event) {
                        return Some(event);
                    }
                }
                Err(RecvTimeoutError::Timeout) => return None,
                Err(RecvTimeoutError::Disconnected) => panic!("the service ended; seen: {:#?}", self.seen.borrow()),
            }
        }
    }

    pub fn wait(&self, wanted: impl Fn(&Event) -> bool) -> Event {
        self.wait_for(PATIENCE, wanted).unwrap_or_else(|| panic!("waited {PATIENCE:?} in vain; seen: {:#?}", self.seen.borrow()))
    }
}
