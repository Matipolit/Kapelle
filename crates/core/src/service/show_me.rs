//! "Show me" on a job's row: the job's command started again on its machine, its window on this
//! computer. A paired computer is asked for it over a `stream` connection (`access::stream`), any
//! other machine through waypipe's own ssh (`machine::show_me`); a job here just runs again, on
//! this computer's desktop. Those run here go in a process group of their own, their output in
//! `<runtime>/show-me/<job>-<n>.log`. It ends with its connection, and Kapelle quitting stops it.
//! One that fails at once says why, with the last it printed.
//!
//! The window of another computer asks for a job of a thread here itself, over a `stream`
//! connection of its own: `place_to_show` says what that runs.

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use tokio::time::Instant;

use super::{Internal, Service};
use crate::access::Show;
use crate::access::pairing::host_name;
use crate::access::stream::{self, ShowPlace};
use crate::config::{RemoteHost, ensure_private_dir};
use crate::model::Id;
use crate::protocol::Event;
use crate::machine::job::{JobId, JobInfo};
use crate::machine::{OWN_MACHINE, show_me};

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

/// One Show me, stopped when it is dropped (Kapelle quitting).
struct Running {
    way: Way,
    label: String,
    started: Instant,
}

enum Way {
    /// A process group here, and its output.
    Process { group: i32, log: PathBuf },
    /// A connection to a paired computer; and the ssh way to it, for one that can't show that way
    /// (an older Kapelle): the ssh destination, and the job.
    Stream { task: tokio::task::AbortHandle, over_ssh: Option<(String, JobInfo)> },
}

impl Drop for Running {
    fn drop(&mut self) {
        match &self.way {
            // Never 0 or 1: those reach far more than its group.
            Way::Process { group, .. } if *group > 1 => {
                // SAFETY: a signal to the process group this Show me was started in.
                unsafe {
                    libc::kill(-group, libc::SIGTERM);
                }
            }
            Way::Process { .. } => {}
            Way::Stream { task, .. } => task.abort(),
        }
    }
}

/// The folder a job runs in.
fn place(info: &JobInfo) -> String {
    info.cwd.clone().unwrap_or_else(|| info.dir.clone())
}

impl Service {
    /// Starts `thread`'s job `job` again on its machine with its window here.
    pub(super) fn show_job(&mut self, thread: Id, job: JobId) {
        let Some((machine, info)) = self.running_job_info(thread, job) else {
            log::info!("job {job} isn't running for thread {thread}, so it isn't shown");
            return;
        };
        if machine == OWN_MACHINE {
            // Its window opens on this computer as any program's: no waypipe between.
            let script = show_me::script(&place(&info), &info.command);
            return self.show_process(&machine, &info, "sh".into(), vec!["-c".into(), script]);
        }
        let missing = self.show_me_missing(&machine, self.waypipe_here());
        if !missing.is_empty() {
            return self.emit(Event::Problem { message: format!("Show me can't start `{}`: {missing}.", info.label) });
        }
        let Some(known) = self.config.machines.iter().find(|known| known.name == machine).cloned() else { return };
        let host = known.paired.and_then(|key| self.config.remote_hosts.iter().find(|host| host.key == key).cloned());
        match host {
            Some(host) => self.show_over_stream(host, info, Some(known.ssh).filter(|ssh| !ssh.trim().is_empty())),
            None => self.show_over_ssh(&machine, &known.ssh, &info),
        }
    }

    fn show_over_ssh(&mut self, machine: &str, destination: &str, info: &JobInfo) {
        match show_me::command(&self.waypipe, &self.config.ssh_command, destination, &place(info), &info.command) {
            Ok((program, args)) => self.show_process(machine, info, program, args),
            Err(message) => self.emit(Event::Problem { message }),
        }
    }

    /// Asks the paired computer `host` for it, over a connection of its own.
    fn show_over_stream(&mut self, host: RemoteHost, info: JobInfo, ssh: Option<String>) {
        let me = match self.paired_identity() {
            Ok(me) => me,
            Err(message) => return self.emit(Event::Problem { message }),
        };
        let key = self.shown.next;
        self.shown.next += 1;
        log::info!("show me: `{}` on {}, over a connection to it", info.label, host.name);
        let what = Show::Command { cwd: place(&info), command: info.command.clone() };
        let (waypipe, dir, internal) = (PathBuf::from(&self.waypipe), self.paths.runtime_dir.join("show-me"), self.internal.clone());
        let task = crate::task::spawn(async move {
            let (refused, said) = match stream::show(host, me, host_name(), what, waypipe, &dir).await {
                Ok(mut shown) => (false, shown.ended().await.err()),
                Err(why) => (true, Some(why)),
            };
            let _ = internal.send(Internal::ShowMeStreamed { key, refused, said });
        })
        .abort_handle();
        self.shown.running.insert(key, Running { label: info.label.clone(), started: Instant::now(), way: Way::Stream { task, over_ssh: ssh.map(|ssh| (ssh, info)) } });
    }

    /// One over a paired connection ended. One that couldn't be started that way is tried over ssh,
    /// where the computer can be reached so; one that failed soon after it started says why.
    pub(super) fn show_me_streamed(&mut self, key: u64, refused: bool, said: Option<String>) {
        let Some(mut running) = self.shown.running.remove(&key) else { return };
        let Some(said) = said else { return };
        if let Way::Stream { over_ssh, .. } = &mut running.way
            && refused
            && let Some((ssh, info)) = over_ssh.take()
        {
            log::info!("show me: `{}` couldn't be shown over the paired connection ({said}); trying ssh", running.label);
            return self.show_over_ssh(&ssh, &ssh, &info);
        }
        self.show_me_failed(&running.label, running.started, &said);
    }

    /// Tells the user why the Show me of `label`, started at `started`, ended, if it hardly began.
    fn show_me_failed(&self, label: &str, started: Instant, said: &str) {
        if started.elapsed() < FAILED_START {
            let message = if said.is_empty() { format!("Show me couldn't start `{label}`.") } else { format!("Show me couldn't start `{label}`:\n{said}") };
            self.emit(Event::Problem { message });
        }
    }

    /// What the window of a paired computer that asks for `what` is shown, or why it can't be. That
    /// its key may ask for it was seen to (`admit`).
    pub(super) fn place_to_show(&self, what: &Show) -> Result<ShowPlace, String> {
        let (cwd, command) = match what {
            Show::Command { cwd, command } => (cwd.clone(), command.clone()),
            Show::Job { thread, job } => {
                let (machine, info) = self.running_job_info(*thread, *job).ok_or("That job isn't running any more.")?;
                if machine != OWN_MACHINE {
                    return Err(format!("That job runs on {machine}, not on {}; only the Kapelle on {} can show it.", host_name(), host_name()));
                }
                (place(&info), info.command)
            }
        };
        if !self.waypipe_here() {
            return Err(format!("waypipe isn't installed on {}", host_name()));
        }
        Ok(ShowPlace { waypipe: self.waypipe.clone(), dir: self.paths.runtime_dir.join("show-me"), cwd, command })
    }

    /// Runs `program` for the Show me of the job `info`, its output kept.
    fn show_process(&mut self, machine: &str, info: &JobInfo, program: String, args: Vec<String>) {
        let job = info.id;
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
        self.shown.running.insert(key, Running { label: info.label.clone(), started: Instant::now(), way: Way::Process { group, log } });
        let internal = self.internal.clone();
        crate::task::spawn(async move {
            let ok = child.wait().await.is_ok_and(|status| status.success());
            let _ = internal.send(Internal::ShowMeEnded { key, ok });
        });
    }

    /// A Show me ended. One that failed soon after it started says why.
    pub(super) fn show_me_ended(&mut self, key: u64, ok: bool) {
        let Some(mut running) = self.shown.running.remove(&key) else { return };
        let Way::Process { group, log } = &mut running.way else { return };
        // It has ended: its group gets no signal.
        *group = 0;
        let log = std::mem::take(log);
        log::info!("show me: `{}` ended ({}), after {} s", running.label, if ok { "well" } else { "not well" }, running.started.elapsed().as_secs());
        if !ok {
            let text = std::fs::read_to_string(&log).unwrap_or_default();
            let lines: Vec<&str> = text.lines().filter(|line| !line.trim().is_empty()).collect();
            self.show_me_failed(&running.label, running.started, &lines[lines.len().saturating_sub(LOG_LINES)..].join("\n"));
        }
    }

    /// Why Show me can't start an app of the machine named `machine`, with waypipe installed here
    /// or not (`waypipe_here`); empty when it can.
    pub(super) fn show_me_missing(&self, machine: &str, here: bool) -> String {
        let there = self.machine_status(machine).and_then(|status| status.waypipe);
        show_me::missing(machine, here, there)
    }
}
