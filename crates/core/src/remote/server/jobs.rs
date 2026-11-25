//! The commands the service runs for the laptop. Each runs as `bash -lc <command>` in a process
//! group of its own, writing straight into its log file, so its output never passes through the
//! service and nothing is lost when the laptop goes away. A job ends by itself or when it is
//! stopped, never because a connection dropped.
//!
//! These live on the service's single-threaded runtime: `start` and `adopt_on_start` must be called
//! inside a `LocalSet`.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::future::{Future, poll_fn};
use std::io;
use std::os::fd::{FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::{ExitStatus, Stdio};
use std::rc::Rc;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use futures_core::Stream;
use inotify::{EventStream, Inotify, WatchMask};
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;
use tokio::process::Command;
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, sleep_until};

use crate::config::ensure_private_dir;
use crate::model::Id;
use crate::remote::server::store::JobStore;
use crate::remote::wire::{JobId, JobInfo, JobStatus};
use crate::remote::{MAX_READ, OUTPUT_PIECE};
use crate::service::Clock;

/// From SIGTERM to SIGKILL when a job is stopped.
const KILL_GRACE: Duration = Duration::from_secs(5);

/// What the service holds of a job whose process it watches.
struct Live {
    stop: mpsc::UnboundedSender<()>,
    /// True once the job has ended and the store says so.
    done: watch::Receiver<bool>,
}

pub struct Jobs {
    store: Rc<JobStore>,
    logs: PathBuf,
    clock: Arc<dyn Clock>,
    ended: mpsc::UnboundedSender<JobInfo>,
    live: HashMap<JobId, Live>,
}

impl Jobs {
    /// Jobs keep their output in `logs`; every job's end is sent on `ended`.
    pub fn new(store: Rc<JobStore>, logs: PathBuf, clock: Arc<dyn Clock>, ended: mpsc::UnboundedSender<JobInfo>) -> Jobs {
        Jobs { store, logs, clock, ended, live: HashMap::new() }
    }

    /// Starts `command` in `dir`. Foreground and background jobs run alike; only the caller waits
    /// differently.
    pub fn start(&mut self, dir: &str, command: &str, label: &str, thread: Option<Id>, _foreground: bool) -> Result<JobInfo, String> {
        if !Path::new(dir).is_dir() {
            return Err(format!("No folder {dir} on this machine."));
        }
        self.live.retain(|_, live| !*live.done.borrow());
        let keep_error = |err: io::Error| format!("Couldn't keep the output of a job in {}: {err}", self.logs.display());
        ensure_private_dir(&self.logs).map_err(keep_error)?;
        let id = Id::new();
        let path = log_path(&self.logs, id);
        let log = OpenOptions::new().append(true).create(true).mode(0o600).open(&path).map_err(keep_error)?;
        let log_too = log.try_clone().map_err(keep_error)?;
        let mut child = Command::new("bash")
            .arg("-lc")
            .arg(command)
            .current_dir(dir)
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(log)
            .stderr(log_too)
            .spawn()
            .map_err(|err| {
                let _ = std::fs::remove_file(&path);
                format!("Couldn't start bash: {err}")
            })?;
        let info = JobInfo {
            id,
            dir: dir.to_owned(),
            command: command.to_owned(),
            label: label.to_owned(),
            thread,
            started_at: self.clock.now(),
            status: JobStatus::Running,
            output_bytes: 0,
        };
        let pid = child.id().and_then(|pid| i32::try_from(pid).ok());
        let process = pid.and_then(|pid| Some((pid, start_time(pid)?)));
        if let Err(err) = self.store.put_job(&info, process) {
            log::error!("remote: couldn't note that job {id} started: {err}");
        }
        let exit = async move { child.wait().await.ok() };
        self.keep(info.clone(), pid.unwrap_or(0), exit);
        Ok(info)
    }

    /// SIGTERM to the job's whole group, SIGKILL 5 s later to what is left of it. A job that has
    /// ended, or that this service doesn't know, is left alone.
    pub fn stop(&mut self, job: JobId) {
        if let Some(live) = self.live.get(&job) {
            let _ = live.stop.send(());
        }
    }

    /// Takes over the jobs an earlier run of the service left running. A job whose process is still
    /// there (the same process, by its start time) is watched until it ends; how it ended is unknown
    /// then. The others are lost.
    pub fn adopt_on_start(&mut self) {
        for (info, process) in self.store.running() {
            match process.and_then(|(pid, start)| Some((pid, watch_process(pid, start)?))) {
                Some((pid, process)) => {
                    let exit = async move {
                        let _ = process.readable().await;
                        None
                    };
                    self.keep(info, pid, exit);
                }
                None => {
                    let status = JobStatus::Lost { noticed_at: self.clock.now() };
                    finish(&self.store, &self.logs, &self.ended, info, status);
                }
            }
        }
    }

    /// The job's output from `from` on in pieces of at most `OUTPUT_PIECE`, then as it is written,
    /// ending once the job has ended and all of it was read. Dropping the stream stops watching.
    pub fn watch(&mut self, job: JobId, from: u64) -> JobOutput {
        let (sender, pieces) = mpsc::channel(1);
        let done = self.live.get(&job).map(|live| live.done.clone());
        tokio::spawn(follow(log_path(&self.logs, job), from, done, sender));
        JobOutput { pieces }
    }

    /// At most `min(max, MAX_READ)` bytes of the job's output from `from`, and whether the job has
    /// ended and this reaches the end of its output.
    pub fn read(&self, job: JobId, from: u64, max: u32) -> io::Result<(Vec<u8>, bool)> {
        let ended = !self.live.get(&job).is_some_and(|live| !*live.done.borrow());
        let file = File::open(log_path(&self.logs, job))?;
        let left = file.metadata()?.len().saturating_sub(from);
        let mut bytes = vec![0; (max as usize).min(MAX_READ).min(usize::try_from(left).unwrap_or(usize::MAX))];
        let n = read_at(&file, &mut bytes, from)?;
        bytes.truncate(n);
        let at_end = ended && from + n as u64 >= file.metadata()?.len();
        Ok((bytes, at_end))
    }

    /// Watches a job's process until `exit` says it is gone, carrying out stops on the way.
    fn keep(&mut self, info: JobInfo, pgid: i32, exit: impl Future<Output = Option<ExitStatus>> + 'static) {
        let (stop, stops) = mpsc::unbounded_channel();
        let (done_sender, done) = watch::channel(false);
        self.live.insert(info.id, Live { stop, done });
        let end = End { store: self.store.clone(), logs: self.logs.clone(), clock: self.clock.clone(), ended: self.ended.clone(), done: done_sender, info };
        tokio::task::spawn_local(guard(exit, pgid, stops, end));
    }
}

/// A job's output as it is written; see [`Jobs::watch`].
pub struct JobOutput {
    pieces: mpsc::Receiver<(u64, Vec<u8>)>,
}

impl Stream for JobOutput {
    type Item = (u64, Vec<u8>);

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<(u64, Vec<u8>)>> {
        self.get_mut().pieces.poll_recv(cx)
    }
}

/// What is needed to record a job's end.
struct End {
    store: Rc<JobStore>,
    logs: PathBuf,
    clock: Arc<dyn Clock>,
    ended: mpsc::UnboundedSender<JobInfo>,
    done: watch::Sender<bool>,
    info: JobInfo,
}

/// A job's life from the service's side: it ends when `exit` does; a stop sends SIGTERM to the
/// group and arms the SIGKILL, the one deadline here.
async fn guard(exit: impl Future<Output = Option<ExitStatus>>, pgid: i32, mut stops: mpsc::UnboundedReceiver<()>, end: End) {
    tokio::pin!(exit);
    let mut kill_at: Option<Instant> = None;
    let status = loop {
        tokio::select! {
            status = &mut exit => break status,
            Some(()) = stops.recv() => {
                signal_group(pgid, libc::SIGTERM);
                kill_at.get_or_insert(Instant::now() + KILL_GRACE);
            }
            () = sleep_until(kill_at.unwrap_or_else(Instant::now)), if kill_at.is_some() => {
                signal_group(pgid, libc::SIGKILL);
                kill_at = None;
            }
        }
    };
    let now = end.clock.now();
    let status = match status {
        Some(status) => match (status.code(), status.signal()) {
            (Some(code), _) => JobStatus::Exited { code, ended_at: now },
            (None, Some(signal)) => JobStatus::Killed { signal, ended_at: now },
            (None, None) => JobStatus::EndedUnknown { ended_at: now },
        },
        None => JobStatus::EndedUnknown { ended_at: now },
    };
    finish(&end.store, &end.logs, &end.ended, end.info, status);
    end.done.send_replace(true);
    // A stop reaches what is left of the group after its leader has gone.
    if let Some(kill_at) = kill_at {
        sleep_until(kill_at).await;
        signal_group(pgid, libc::SIGKILL);
    }
}

/// Records how a job ended and says so.
fn finish(store: &JobStore, logs: &Path, ended: &mpsc::UnboundedSender<JobInfo>, mut info: JobInfo, status: JobStatus) {
    info.status = status;
    info.output_bytes = std::fs::metadata(log_path(logs, info.id)).map_or(0, |meta| meta.len());
    // The process is gone, so the row no longer names it.
    if let Err(err) = store.put_job(&info, None) {
        log::error!("remote: couldn't note that job {} ended: {err}", info.id);
    }
    let _ = ended.send(info);
}

/// Sends the log from `offset` on to `pieces`, one piece at a time, waking when inotify says the file
/// changed or when the job ends. `done` is `None` for a job not running here.
async fn follow(path: PathBuf, mut offset: u64, mut done: Option<watch::Receiver<bool>>, pieces: mpsc::Sender<(u64, Vec<u8>)>) {
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(err) => {
            log::debug!("remote: no output to watch in {}: {err}", path.display());
            return;
        }
    };
    let mut changes = match done {
        Some(_) => match changes_of(&path) {
            Ok(changes) => Some(changes),
            Err(err) => {
                log::warn!("remote: output of {} shows up only when the job ends: {err}", path.display());
                None
            }
        },
        None => None,
    };
    let mut buffer = vec![0; OUTPUT_PIECE];
    loop {
        // Whether the job had ended is known before the read, so a read that comes up empty after
        // the end has seen all of it.
        let ended = done.as_ref().is_none_or(|done| *done.borrow());
        let n = match read_at(&file, &mut buffer, offset) {
            Ok(n) => n,
            Err(err) => {
                log::warn!("remote: couldn't read {}: {err}", path.display());
                return;
            }
        };
        if n > 0 {
            if pieces.send((offset, buffer[..n].to_vec())).await.is_err() {
                return;
            }
            offset += n as u64;
            continue;
        }
        let Some(job) = done.as_mut() else { return };
        if ended {
            return;
        }
        tokio::select! {
            () = changed(&mut changes) => {}
            result = job.changed() => if result.is_err() {
                done = None;
            },
            () = pieces.closed() => return,
        }
    }
}

type Changes = EventStream<[u8; 1024]>;

fn changes_of(path: &Path) -> io::Result<Changes> {
    let inotify = Inotify::init()?;
    inotify.watches().add(path, WatchMask::MODIFY | WatchMask::CLOSE_WRITE)?;
    inotify.into_event_stream([0; 1024])
}

/// The file's next change; never, without inotify.
async fn changed(changes: &mut Option<Changes>) {
    let Some(stream) = changes else { return std::future::pending().await };
    match poll_fn(|cx| Pin::new(&mut *stream).poll_next(cx)).await {
        Some(Ok(_)) => {}
        Some(Err(err)) => {
            log::warn!("remote: stopped noticing a job's output as it grows: {err}");
            *changes = None;
        }
        None => *changes = None,
    }
}

/// Fills `buffer` from `offset` as far as the file goes.
fn read_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match file.read_at(&mut buffer[filled..], offset + filled as u64) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    Ok(filled)
}

fn log_path(logs: &Path, job: JobId) -> PathBuf {
    logs.join(format!("{job}.log"))
}

/// When the process started, in clock ticks since boot: field 22 of `/proc/<pid>/stat`. With the pid
/// it names one process across pid reuse.
fn start_time(pid: i32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name, field 2, is in parentheses and may hold anything, so fields are counted
    // from its closing one; field 3 comes first after it.
    stat.rsplit_once(')')?.1.split_whitespace().nth(19)?.parse().ok()
}

/// A handle that becomes readable when the process ends, if `pid` is still the process that
/// started at `start`.
fn watch_process(pid: i32, start: u64) -> Option<AsyncFd<OwnedFd>> {
    if pid <= 1 {
        return None;
    }
    // SAFETY: pidfd_open takes a pid and flags and returns a new descriptor or -1.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    if fd < 0 {
        return None;
    }
    // SAFETY: the descriptor was just opened and nothing else owns it.
    let fd = unsafe { OwnedFd::from_raw_fd(fd as RawFd) };
    // Checked after opening, so the descriptor is for the process that was checked.
    if start_time(pid) != Some(start) {
        return None;
    }
    // SAFETY: the AsyncFd owns the descriptor, which stays open and the same until it is dropped.
    unsafe { AsyncFd::register_with_interest(fd, Interest::READABLE) }.inspect_err(|err| log::warn!("remote: can't watch process {pid}: {err}")).ok()
}

fn signal_group(pgid: i32, signal: i32) {
    // Never 0 or 1: kill(0) and kill(-1) reach far more than a job; 0 is also a job without a pid.
    if pgid <= 1 {
        return;
    }
    // SAFETY: a signal to the process group the job was started in.
    unsafe {
        libc::kill(-pgid, signal);
    }
}
