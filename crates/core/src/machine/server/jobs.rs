//! The commands the service runs for the laptop. Each runs as `bash -lc <command>` in a process
//! group of its own, writing straight into its log file, so its output never passes through the
//! service and nothing is lost when the laptop goes away. A job ends by itself or when it is
//! stopped, never because a connection dropped.
//!
//! These live on the service's single-threaded runtime: `start` and `adopt_on_start` must be called
//! inside a `LocalSet`.

use std::collections::HashMap;
use std::ffi::c_int;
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
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll};
use std::time::Duration;

use futures_core::Stream;
use inotify::{EventMask, Inotify, WatchDescriptor, WatchMask, Watches};
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;
use tokio::process::Command;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep_until};

use crate::config::ensure_private_dir;
use crate::model::Id;
use crate::machine::server::store::{JobStore, Process};
use crate::machine::wire::CallId;
use crate::machine::job::{JobId, JobInfo, JobStatus};
use crate::machine::{MAX_READ, OUTPUT_PIECE};
use crate::clock::Clock;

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
    /// This boot's id, if the system says.
    boot: Option<String>,
    /// What tells watchers that a log grew, made when first needed.
    notifier: Option<Notifier>,
}

impl Jobs {
    /// Jobs keep their output in `logs`; every job's end is sent on `ended`.
    pub fn new(store: Rc<JobStore>, logs: PathBuf, clock: Arc<dyn Clock>, ended: mpsc::UnboundedSender<JobInfo>) -> Jobs {
        Jobs { store, logs, clock, ended, live: HashMap::new(), boot: boot_id(), notifier: None }
    }

    /// Starts `command` in `dir` for `call`. Foreground and background jobs run alike; only the
    /// caller waits differently.
    pub fn start(&mut self, dir: &str, command: &str, label: &str, thread: Option<Id>, foreground: bool, call: Option<CallId>, by: Option<Id>) -> Result<JobInfo, String> {
        self.start_script(dir, Script { id: Id::new(), command, runs: command, cwd: None, env: &[], unset: &[], by }, label, thread, foreground, call)
    }

    /// Starts the job `script.id`, which runs `script.runs` and is known as `script.command`.
    pub fn start_script(&mut self, dir: &str, script: Script, label: &str, thread: Option<Id>, foreground: bool, call: Option<CallId>) -> Result<JobInfo, String> {
        let Script { id, command, runs, cwd, env, unset, by } = script;
        if !Path::new(dir).is_dir() {
            return Err(format!("No folder {dir} on this machine."));
        }
        self.live.retain(|_, live| !*live.done.borrow());
        let keep_error = |err: io::Error| format!("Couldn't keep the output of a job in {}: {err}", self.logs.display());
        ensure_private_dir(&self.logs).map_err(keep_error)?;
        let path = log_path(&self.logs, id);
        let log = OpenOptions::new().append(true).create(true).mode(0o600).open(&path).map_err(keep_error)?;
        let log_too = log.try_clone().map_err(keep_error)?;
        let info = JobInfo {
            id,
            dir: dir.to_owned(),
            command: command.to_owned(),
            label: label.to_owned(),
            thread,
            started_at: self.clock.now(),
            status: JobStatus::Running,
            output_bytes: 0,
            foreground,
            cwd: cwd.map(str::to_owned),
            by,
        };
        // Before the job starts: a service that dies right after starting it still knows the call
        // ran, and what it started.
        if let Err(err) = self.store.start_job(&info, call) {
            let _ = std::fs::remove_file(&path);
            return Err(format!("Couldn't note the job on this machine, so it wasn't started: {err}"));
        }
        let mut bash = Command::new("bash");
        for var in unset {
            bash.env_remove(var);
        }
        let spawned = bash
            .envs(env.iter().map(|(name, value)| (name, value)))
            .arg("-lc")
            .arg(runs)
            .current_dir(dir)
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(log)
            .stderr(log_too)
            .spawn();
        let mut child = match spawned {
            Ok(child) => child,
            Err(err) => {
                let _ = std::fs::remove_file(&path);
                if let Err(err) = self.store.forget_job(id) {
                    log::error!("remote: couldn't forget job {id}, which didn't start: {err}");
                }
                return Err(format!("Couldn't start bash: {err}"));
            }
        };
        let pid = child.id().and_then(|pid| i32::try_from(pid).ok());
        let process = pid.and_then(|pid| Some(Process { pid, start: start_time(pid)?, boot: self.boot.clone() }));
        if let Err(err) = self.store.put_job(&info, process.as_ref()) {
            log::error!("remote: couldn't note job {id}'s process: {err}");
        }
        // For the app on this computer, which may be showing whose jobs run here.
        let started = self.logs.with_file_name(STARTED_FILE);
        if let Err(err) = std::fs::write(&started, "") {
            log::warn!("remote: couldn't write {}: {err}", started.display());
        }
        let exit = async move { child.wait().await.ok() };
        self.keep(info.clone(), pid.unwrap_or(0), exit);
        Ok(info)
    }

    /// Makes a foreground job a background one: its end is then a background job's.
    pub fn to_background(&self, job: JobId) {
        if let Err(err) = self.store.set_background(job) {
            log::error!("remote: couldn't note that job {job} runs in the background: {err}");
        }
    }

    /// SIGTERM to the job's whole group, SIGKILL 5 s later to what is left of it. A job that has
    /// ended, or that this service doesn't know, is left alone.
    pub fn stop(&mut self, job: JobId) {
        if let Some(live) = self.live.get(&job) {
            let _ = live.stop.send(());
        }
    }

    /// Takes over the jobs an earlier run of the service left running. A job whose process is still
    /// there (the same process, by its boot and start time) is watched until it ends; how it ended is
    /// unknown then. The others are lost.
    pub fn adopt_on_start(&mut self) {
        for (info, process) in self.store.running() {
            // A process from another boot is gone, whatever has its pid now.
            let this_boot = |process: &Process| match (&process.boot, &self.boot) {
                (Some(then), Some(now)) => then == now,
                _ => true,
            };
            let process = process.filter(this_boot);
            match process.and_then(|Process { pid, start, .. }| Some((pid, watch_process(pid, start)?))) {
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
        // Only a running job's log grows.
        let notifier = done.as_ref().and_then(|_| self.notifier());
        crate::task::spawn(follow(log_path(&self.logs, job), from, done, notifier, sender));
        JobOutput { pieces }
    }

    /// The notifier, made if there is none or the one there stopped working.
    fn notifier(&mut self) -> Option<Notifier> {
        if self.notifier.as_ref().is_none_or(|notifier| !notifier.works()) {
            self.notifier = Notifier::new().inspect_err(|err| log::warn!("remote: output of jobs shows up only when they end: {err}")).ok();
        }
        self.notifier.clone()
    }

    /// At most `min(max, MAX_READ)` bytes of the job's output from `from`, whether the job has
    /// ended and this reaches the end of its output, and how long the output is. From past the
    /// end (`u64::MAX` asks for the size alone), no bytes.
    pub fn read(&self, job: JobId, from: u64, max: u32) -> io::Result<(Vec<u8>, bool, u64)> {
        let ended = !self.live.get(&job).is_some_and(|live| !*live.done.borrow());
        let (bytes, size) = read_log(&log_path(&self.logs, job), from, max)?;
        let at_end = ended && from.saturating_add(bytes.len() as u64) >= size;
        Ok((bytes, at_end, size))
    }

    /// How many jobs' processes are still guarded: a guard outlives its job while a stop's SIGKILL is
    /// due to what is left of the job's group.
    #[cfg(test)]
    fn guards(&self) -> usize {
        self.live.values().filter(|live| !live.stop.is_closed()).count()
    }

    /// Watches a job's process until `exit` says it is gone, carrying out stops on the way.
    fn keep(&mut self, info: JobInfo, pgid: i32, exit: impl Future<Output = Option<ExitStatus>> + 'static) {
        let (stop, stops) = mpsc::unbounded_channel();
        let (done_sender, done) = watch::channel(false);
        self.live.insert(info.id, Live { stop, done });
        let end = End { store: self.store.clone(), logs: self.logs.clone(), clock: self.clock.clone(), ended: self.ended.clone(), done: done_sender, info };
        crate::task::spawn_local(guard(exit, pgid, stops, end));
    }
}

/// What a job runs: `runs`, the script given to bash, for `command`, what the job is listed as. The
/// caller picks the job's id (new), so the script can name files after it. Its environment is the
/// service's with `env` set and `unset` removed (the project's invisible screen). `cwd` is where the
/// script starts its command, when not `dir`.
pub struct Script<'a> {
    pub id: JobId,
    pub command: &'a str,
    pub runs: &'a str,
    pub cwd: Option<&'a str>,
    pub env: &'a [(String, String)],
    pub unset: &'a [&'static str],
    /// The computer whose agent starts it.
    pub by: Option<Id>,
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
    // A stop reaches what is left of the group after its leader has gone; with nothing left, the
    // SIGKILL is called off, so it can't reach a group that took the id since.
    if let Some(kill_at) = kill_at
        && group_exists(pgid)
    {
        sleep_until(kill_at).await;
        signal_group(pgid, libc::SIGKILL);
    }
}

/// Records how a job ended and says so.
fn finish(store: &JobStore, logs: &Path, ended: &mpsc::UnboundedSender<JobInfo>, mut info: JobInfo, status: JobStatus) {
    info.status = status;
    // It may have been moved to the background since it started.
    if let Some(stored) = store.job(info.id) {
        info.foreground = stored.foreground;
    }
    info.output_bytes = std::fs::metadata(log_path(logs, info.id)).map_or(0, |meta| meta.len());
    // The process is gone, so the row no longer names it.
    if let Err(err) = store.put_job(&info, None) {
        log::error!("remote: couldn't note that job {} ended: {err}", info.id);
    }
    let _ = ended.send(info);
}

/// Sends the log from `offset` on to `pieces`, one piece at a time, waking when inotify says the file
/// changed or when the job ends. `done` is `None` for a job not running here.
async fn follow(path: PathBuf, mut offset: u64, mut done: Option<watch::Receiver<bool>>, notifier: Option<Notifier>, pieces: mpsc::Sender<(u64, Vec<u8>)>) {
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(err) => {
            log::debug!("remote: no output to watch in {}: {err}", path.display());
            return;
        }
    };
    // Before the first read, so no change after it is missed.
    let mut changes = notifier.and_then(|notifier| {
        notifier.follow(&path).inspect_err(|err| log::warn!("remote: output of {} shows up only when the job ends: {err}", path.display())).ok()
    });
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

/// The file's next change; never, without inotify.
async fn changed(changes: &mut Option<Following>) {
    let Some(following) = changes else { return std::future::pending().await };
    if following.changes.changed().await.is_err() {
        log::warn!("remote: stopped noticing a job's output as it grows");
        *changes = None;
    }
}

/// One inotify instance for every log followed: one each would run into the per-user limit on
/// instances (128 by default) with that many jobs watched. A task reads its events and tells each
/// file's followers.
#[derive(Clone)]
struct Notifier {
    shared: Arc<Shared>,
}

struct Shared {
    watches: Mutex<Watches>,
    /// The files followed, by watch; `None` once the instance stopped working.
    files: Arc<Mutex<Option<HashMap<c_int, Followed>>>>,
    _reading: AbortOnDrop,
}

struct Followed {
    followers: usize,
    /// Marked changed at each of the file's changes.
    changes: watch::Sender<()>,
}

/// A file followed; dropping it stops following.
struct Following {
    shared: Arc<Shared>,
    watch: WatchDescriptor,
    changes: watch::Receiver<()>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Notifier {
    /// Must be called on a tokio runtime, which runs the task reading its events.
    fn new() -> io::Result<Notifier> {
        let mut events = Inotify::init()?.into_event_stream([0; 4096])?;
        let watches = events.watches();
        let files = Arc::new(Mutex::new(Some(HashMap::<c_int, Followed>::new())));
        let reading = files.clone();
        let task = crate::task::spawn(async move {
            loop {
                match poll_fn(|cx| Pin::new(&mut events).poll_next(cx)).await {
                    Some(Ok(event)) => {
                        let files = locked(&reading);
                        let Some(files) = files.as_ref() else { return };
                        // Events were dropped: any file may have changed.
                        if event.mask.contains(EventMask::Q_OVERFLOW) {
                            files.values().for_each(|file| file.changes.send_replace(()));
                        } else if let Some(file) = files.get(&event.wd.get_watch_descriptor_id()) {
                            file.changes.send_replace(());
                        }
                    }
                    Some(Err(err)) => {
                        log::warn!("remote: stopped noticing jobs' output as it grows: {err}");
                        break;
                    }
                    None => break,
                }
            }
            // Its followers hear that it stopped.
            *locked(&reading) = None;
        });
        Ok(Notifier { shared: Arc::new(Shared { watches: Mutex::new(watches), files, _reading: AbortOnDrop(task) }) })
    }

    fn works(&self) -> bool {
        locked(&self.shared.files).is_some()
    }

    fn follow(&self, path: &Path) -> io::Result<Following> {
        let mut files = locked(&self.shared.files);
        let files = files.as_mut().ok_or_else(|| io::Error::other("inotify stopped working"))?;
        // A file followed twice has one watch, so the watch is counted.
        let watch = locked(&self.shared.watches).add(path, WatchMask::MODIFY | WatchMask::CLOSE_WRITE)?;
        let followed = files.entry(watch.get_watch_descriptor_id()).or_insert_with(|| Followed { followers: 0, changes: watch::channel(()).0 });
        followed.followers += 1;
        Ok(Following { shared: self.shared.clone(), watch, changes: followed.changes.subscribe() })
    }
}

impl Drop for Following {
    fn drop(&mut self) {
        let mut files = locked(&self.shared.files);
        let Some(files) = files.as_mut() else { return };
        let id = self.watch.get_watch_descriptor_id();
        let Some(followed) = files.get_mut(&id) else { return };
        followed.followers -= 1;
        if followed.followers == 0 {
            files.remove(&id);
            // Fails when the file has gone, which took its watch with it.
            let _ = locked(&self.shared.watches).remove(self.watch.clone());
        }
    }
}

/// Ends a task when dropped.
struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// At most `min(max, MAX_READ)` bytes of the log at `path` from `from`, and how long the log is.
/// Touches nothing but the file, so it can run on any thread.
pub(super) fn read_log(path: &Path, from: u64, max: u32) -> io::Result<(Vec<u8>, u64)> {
    let file = File::open(path)?;
    let left = file.metadata()?.len().saturating_sub(from);
    let mut bytes = vec![0; (max as usize).min(MAX_READ).min(usize::try_from(left).unwrap_or(usize::MAX))];
    let n = read_at(&file, &mut bytes, from)?;
    bytes.truncate(n);
    Ok((bytes, file.metadata()?.len()))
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
pub(super) fn start_time(pid: i32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name, field 2, is in parentheses and may hold anything, so fields are counted
    // from its closing one; field 3 comes first after it.
    stat.rsplit_once(')')?.1.split_whitespace().nth(19)?.parse().ok()
}

/// Whether the process has ended and only its entry is left.
fn is_zombie(pid: i32) -> bool {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    stat.rsplit_once(')').is_none_or(|(_, rest)| rest.trim_start().starts_with(['Z', 'X']))
}

/// This boot's id: a process noted in another boot is gone, whatever has its pid now.
fn boot_id() -> Option<String> {
    let id = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    let id = id.trim();
    (!id.is_empty()).then(|| id.to_owned())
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

/// A job of another process's service that runs, as its database says and its process shows.
pub struct RunningJob {
    pub id: JobId,
    pub by: Option<Id>,
    process: AsyncFd<OwnedFd>,
}

impl RunningJob {
    /// Returns once its process is gone.
    pub async fn ended(self) {
        let _ = self.process.readable().await;
    }
}

/// The file beside the logs' folder that is written each time a job has started and is known to be
/// running (`Paths::jobs_started`).
pub const STARTED_FILE: &str = "jobs-started";

/// Calls `told` each time a service that keeps `file` (`Paths::jobs_started`) has started a job,
/// until it says to stop, or the file can't be watched any more.
pub async fn each_started(file: &Path, mut told: impl FnMut() -> bool) -> io::Result<()> {
    // It is there from the first job on; one is made for the watch to hold on to until then.
    OpenOptions::new().append(true).create(true).open(file)?;
    let mut events = Inotify::init()?.into_event_stream([0; 1024])?;
    events.watches().add(file, WatchMask::CLOSE_WRITE)?;
    while let Some(event) = poll_fn(|cx| Pin::new(&mut events).poll_next(cx)).await {
        // The file, and with it the watch, has gone.
        if event?.mask.contains(EventMask::IGNORED) || !told() {
            break;
        }
    }
    Ok(())
}

/// The jobs running now that the database at `path` knows, without the service whose they are:
/// it is only read. `None`: it couldn't be, which says nothing of them. Must be called on a tokio
/// runtime.
pub fn running_jobs(path: &Path) -> Option<Vec<RunningJob>> {
    // No machine service has run here.
    if !path.exists() {
        return Some(Vec::new());
    }
    let read = JobStore::read(path).and_then(|store| store.read_running());
    let running = read.inspect_err(|err| log::warn!("remote: couldn't read the jobs in {}: {err}", path.display())).ok()?;
    let boot = boot_id();
    let running = running.into_iter().filter_map(|(info, process)| {
        let process = process.filter(|process| process.boot.is_none() || boot.is_none() || process.boot == boot)?;
        // One that ended and that nobody has waited for yet is there still, as a zombie.
        let process = watch_process(process.pid, process.start).filter(|_| !is_zombie(process.pid))?;
        Some(RunningJob { id: info.id, by: info.by, process })
    });
    Some(running.collect())
}

/// Whether any process is left in the group.
fn group_exists(pgid: i32) -> bool {
    // SAFETY: signal 0 to a job's process group only asks whether it exists.
    pgid > 1 && unsafe { libc::kill(-pgid, 0) } == 0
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::SystemClock;

    #[tokio::test]
    async fn kill_deadline_cancelled_when_group_gone() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let dir = tempfile::tempdir().unwrap();
                let store = Rc::new(JobStore::open(&dir.path().join("remote.sqlite")).unwrap());
                let (sender, mut ended) = mpsc::unbounded_channel();
                let mut jobs = Jobs::new(store, dir.path().join("jobs"), Arc::new(SystemClock), sender);
                // A group of one process: once it has ended, nothing is left for a SIGKILL.
                let job = jobs.start(dir.path().to_str().unwrap(), "echo ready; exec sleep 1000", "test", None, false, None, None).unwrap();
                let at = Instant::now();
                while !jobs.read(job.id, 0, u32::MAX).unwrap().0.starts_with(b"ready") {
                    assert!(at.elapsed() < Duration::from_secs(5), "the job never started");
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                jobs.stop(job.id);
                let info = tokio::time::timeout(Duration::from_secs(10), ended.recv()).await.unwrap().unwrap();
                assert!(matches!(info.status, JobStatus::Killed { signal: 15, .. }), "{info:?}");
                let at = Instant::now();
                while jobs.guards() > 0 {
                    assert!(at.elapsed() < Duration::from_secs(2), "the SIGKILL is still due to a group that has gone");
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await;
    }
}
