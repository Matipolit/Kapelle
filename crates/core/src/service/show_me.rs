//! "Show me" on a job's row: the job's command started again on its machine through waypipe, its
//! window on this computer (`remote::show_me`). Each runs in a process group of its own, its output
//! in `<runtime>/show-me/<job>-<n>.log`; it ends with its connection, and Kapelle quitting stops it.
//! One that fails at once says why, with the end of its log.

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use tokio::time::Instant;

use super::{Internal, Service};
use crate::config::ensure_private_dir;
use crate::model::Id;
use crate::protocol::Event;
use crate::machine::show_me;
use crate::machine::job::JobId;

/// A Show me that ends sooner than this, and not well, failed to start: the user is told why.
const FAILED_START: Duration = Duration::from_secs(30);
/// How much of the end of its log the user is told.
const LOG_LINES: usize = 4;

/// The Show me processes running, by key.
#[derive(Default)]
pub(super) struct Shown {
    next: u64,
    running: HashMap<u64, Running>,
}

/// One Show me: its process group, stopped when it is dropped (Kapelle quitting).
struct Running {
    group: i32,
    label: String,
    log: PathBuf,
    started: Instant,
}

impl Drop for Running {
    fn drop(&mut self) {
        // Never 0 or 1: those reach far more than its group.
        if self.group > 1 {
            // SAFETY: a signal to the process group this Show me was started in.
            unsafe {
                libc::kill(-self.group, libc::SIGTERM);
            }
        }
    }
}

impl Service {
    /// Starts `thread`'s job `job` again on its machine with its window here.
    pub(super) fn show_job(&mut self, thread: Id, job: JobId) {
        let Some((machine, info)) = self.running_job_info(thread, job) else {
            log::info!("job {job} isn't running for thread {thread}, so it isn't shown");
            return;
        };
        let missing = self.show_me_missing(&machine, self.waypipe_here());
        if !missing.is_empty() {
            return self.emit(Event::Problem { message: format!("Show me can't start `{}`: {missing}.", info.label) });
        }
        let Some(destination) = self.config.machines.iter().find(|known| known.name == machine).map(|known| known.ssh.clone()) else { return };
        let (program, args) = match show_me::command(&self.waypipe, &self.config.ssh_command, &destination, info.cwd.as_deref().unwrap_or(&info.dir), &info.command) {
            Ok(command) => command,
            Err(message) => return self.emit(Event::Problem { message }),
        };
        let folder = self.paths.runtime_dir.join("show-me");
        let key = self.shown.next;
        // One a Show me: a second of the same job keeps the first's.
        let log = folder.join(format!("{job}-{key}.log"));
        let opened = ensure_private_dir(&folder).and_then(|()| OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&log));
        let (out, err) = match opened.and_then(|file| Ok((file.try_clone()?, file))) {
            Ok(files) => files,
            Err(err) => return self.emit(Event::Problem { message: format!("Show me couldn't keep its output in {}: {err}", log.display()) }),
        };
        let spawned = tokio::process::Command::new(&program).args(&args).stdin(Stdio::null()).stdout(out).stderr(err).process_group(0).spawn();
        let mut child = match spawned {
            Ok(child) => child,
            Err(err) => return self.emit(Event::Problem { message: format!("Show me couldn't start {program}: {err}") }),
        };
        let Some(group) = child.id().and_then(|pid| i32::try_from(pid).ok()) else { return };
        log::info!("show me: `{}` on {machine}, group {group}, output in {}", info.label, log.display());
        self.shown.next += 1;
        self.shown.running.insert(key, Running { group, label: info.label, log, started: Instant::now() });
        let internal = self.internal.clone();
        tokio::spawn(async move {
            let ok = child.wait().await.is_ok_and(|status| status.success());
            let _ = internal.send(Internal::ShowMeEnded { key, ok });
        });
    }

    /// A Show me ended. One that failed soon after it started says why.
    pub(super) fn show_me_ended(&mut self, key: u64, ok: bool) {
        let Some(mut running) = self.shown.running.remove(&key) else { return };
        // It has ended: its group gets no signal.
        running.group = 0;
        log::info!("show me: `{}` ended ({}), after {} s", running.label, if ok { "well" } else { "not well" }, running.started.elapsed().as_secs());
        if !ok && running.started.elapsed() < FAILED_START {
            let text = std::fs::read_to_string(&running.log).unwrap_or_default();
            let lines: Vec<&str> = text.lines().filter(|line| !line.trim().is_empty()).collect();
            let tail = lines[lines.len().saturating_sub(LOG_LINES)..].join("\n");
            let message = if tail.is_empty() { format!("Show me couldn't start `{}`.", running.label) } else { format!("Show me couldn't start `{}`:\n{tail}", running.label) };
            self.emit(Event::Problem { message });
        }
    }

    /// Why Show me can't start an app of the machine named `machine`, with waypipe installed here
    /// or not (`waypipe_here`); empty when it can.
    pub(super) fn show_me_missing(&self, machine: &str, here: bool) -> String {
        let there = self.machine_status(machine).and_then(|status| status.waypipe);
        show_me::missing(machine, here, there)
    }
}
