//! Keep running without a window: a systemd user unit that runs `kapelle --headless` from the
//! start of the user's session (or the computer's, where lingering is on), and the switch in
//! Settings → Computers that writes and enables it.
//!
//! `systemctl` and `loginctl` run as processes of their own, never on the service's thread:
//! `loginctl enable-linger` may wait on the user's password.

use std::path::{Path, PathBuf};

use super::{Internal, Service};
use crate::protocol::KeepRunningView;

/// Where the unit goes and what manages it.
#[derive(Clone, Debug)]
pub struct Unit {
    /// The user's units: `~/.config/systemd/user`.
    pub dir: PathBuf,
    /// What the unit runs: this program.
    pub program: PathBuf,
    /// The data it runs on (`--data`).
    pub data: String,
    pub systemctl: PathBuf,
    pub loginctl: PathBuf,
    /// There when lingering is on for this user: `/var/lib/systemd/linger/<user>`.
    pub linger_file: PathBuf,
}

impl Unit {
    /// This user's, for `program` on `data`; `None` where there is no systemd to run it.
    pub fn for_user(program: PathBuf, data: &str) -> Option<Unit> {
        let found = |name: &str| ["/usr/bin", "/bin", "/usr/local/bin"].iter().map(|dir| Path::new(dir).join(name)).find(|path| path.exists());
        let (systemctl, loginctl) = (found("systemctl")?, found("loginctl")?);
        let user = std::env::var("USER").ok().filter(|user| !user.is_empty())?;
        Some(Unit {
            dir: dirs::config_dir()?.join("systemd/user"),
            program,
            data: data.into(),
            systemctl,
            loginctl,
            linger_file: Path::new("/var/lib/systemd/linger").join(user),
        })
    }

    pub fn file(&self) -> PathBuf {
        self.dir.join(name(&self.data))
    }
}

/// The unit's name for the data `data`.
pub fn name(data: &str) -> String {
    if data == "default" { "kapelle.service".into() } else { format!("kapelle-{data}.service") }
}

/// The unit's text: `program` without a window, on `data`, from the session's start.
pub fn text(program: &Path, data: &str) -> String {
    // A quoted word of systemd's: `\` and `"` escaped, `%` and `$` doubled so that nothing in
    // the path is taken for a specifier or a variable.
    let mut quoted = String::new();
    for c in program.to_string_lossy().chars() {
        match c {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            '%' => quoted.push_str("%%"),
            '$' => quoted.push_str("$$"),
            c => quoted.push(c),
        }
    }
    let of = if data == "default" { String::new() } else { format!(" (data {data})") };
    format!(
        "# Written by Kapelle (Settings → Computers → Keep running without a window).\n\
         [Unit]\nDescription=Kapelle without its window{of}\n\n\
         [Service]\nExecStart=\"{quoted}\" --headless --data {data} --from-unit\nRestart=on-failure\nRestartSec=5\n\n\
         [Install]\nWantedBy=default.target\n"
    )
}

/// What a run of the session's tools did: the switch's new state, or why it stays.
pub(crate) enum UnitDone {
    KeepRunning { on: bool, result: Result<(), String> },
    Linger { result: Result<(), String> },
}

/// Runs `program` with `args`, one after the other, until one fails: then what it said.
async fn run(steps: Vec<(PathBuf, Vec<String>)>) -> Result<(), String> {
    for (program, args) in steps {
        let output = tokio::process::Command::new(&program).args(&args).output().await.map_err(|err| format!("couldn't run {}: {err}", program.display()))?;
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr).trim().to_string();
            let name = program.file_name().map_or_else(|| program.display().to_string(), |name| name.to_string_lossy().into_owned());
            return Err(if said.is_empty() { format!("{name} {} failed ({})", args.join(" "), output.status) } else { said });
        }
    }
    Ok(())
}

impl Service {
    pub(super) fn keep_running_view(&self) -> KeepRunningView {
        KeepRunningView {
            on: self.config.keep_running,
            offered: self.unit.is_some(),
            lingering: self.unit.as_ref().is_some_and(|unit| unit.linger_file.exists()),
            problem: self.unit_problem.clone(),
            windowless: self.window_socket.is_some(),
        }
    }

    /// Turns "Keep running without a window" on or off: the unit is written and enabled, or
    /// disabled and taken away. It takes effect from the next start of Kapelle.
    pub(super) fn set_keep_running(&mut self, on: bool) {
        let Some(unit) = self.unit.clone() else {
            self.unit_problem = Some("Kapelle can't keep running without a window here: this computer has no systemd for it.".into());
            return self.emit_remote_access();
        };
        self.unit_problem = None;
        let name = name(&unit.data);
        let user = |args: &[&str]| (unit.systemctl.clone(), std::iter::once("--user").chain(args.iter().copied()).map(String::from).collect::<Vec<_>>());
        let steps = if on {
            let written = crate::config::ensure_private_dir(&unit.dir).and_then(|()| std::fs::write(unit.file(), text(&unit.program, &unit.data)));
            if let Err(err) = written {
                self.unit_problem = Some(format!("Couldn't write {}: {err}", unit.file().display()));
                return self.emit_remote_access();
            }
            vec![user(&["daemon-reload"]), user(&["enable", &name])]
        } else {
            vec![user(&["disable", &name])]
        };
        let internal = self.internal.clone();
        crate::task::spawn(async move {
            let result = run(steps).await;
            let _ = internal.send(Internal::Unit(UnitDone::KeepRunning { on, result }));
        });
    }

    /// Turns lingering on, so that the unit runs from the computer's start, not the session's.
    pub(super) fn enable_linger(&mut self) {
        let Some(unit) = self.unit.clone() else { return };
        self.unit_problem = None;
        let internal = self.internal.clone();
        crate::task::spawn(async move {
            let result = run(vec![(unit.loginctl.clone(), vec!["enable-linger".into()])]).await;
            let _ = internal.send(Internal::Unit(UnitDone::Linger { result }));
        });
    }

    pub(super) fn unit_done(&mut self, done: UnitDone) {
        match done {
            UnitDone::KeepRunning { on, result: Ok(()) } => {
                if !on && let Some(unit) = &self.unit {
                    let _ = std::fs::remove_file(unit.file());
                }
                self.config.keep_running = on;
                self.save_config();
            }
            UnitDone::KeepRunning { result: Err(err), .. } | UnitDone::Linger { result: Err(err) } => self.unit_problem = Some(err),
            UnitDone::Linger { result: Ok(()) } => {}
        }
        self.emit_remote_access();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_unit_runs_this_program_headless() {
        let text = text(Path::new("/opt/my apps/kapelle%1$x\"q\\"), "work");
        assert!(text.contains("\nExecStart=\"/opt/my apps/kapelle%%1$$x\\\"q\\\\\" --headless --data work --from-unit\n"), "{text}");
        assert!(text.contains("\nWantedBy=default.target\n"));
        assert!(text.contains("\nRestart=on-failure\n"));
        assert!(text.contains("Description=Kapelle without its window (data work)\n"));
        assert!(super::text(Path::new("/usr/bin/kapelle"), "default").contains("Description=Kapelle without its window\n"));
    }

    #[test]
    fn a_unit_is_named_after_its_data() {
        assert_eq!(name("default"), "kapelle.service");
        assert_eq!(name("work"), "kapelle-work.service");
    }
}
