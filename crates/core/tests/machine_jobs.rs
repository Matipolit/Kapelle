//! Jobs on the PC: commands whose output goes to disk and which outlive whoever started them.

use crate::machine_common;

use std::future::{Future, poll_fn};
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use futures_core::Stream;
use kapelle_core::model::Id;
use kapelle_core::machine::server::jobs::Jobs;
use kapelle_core::machine::server::store::{JobStore, Process};
use kapelle_core::machine::wire::{JobInfo, JobStatus};
use kapelle_core::machine::{MAX_READ, OUTPUT_PIECE};
use kapelle_core::clock::SystemClock;
use machine_common::{PcDir, pc_dir};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::task::LocalSet;
use tokio::time::{Instant, sleep, timeout};

struct Setup {
    dir: PcDir,
    store: Rc<JobStore>,
    jobs: Jobs,
    ended: UnboundedReceiver<JobInfo>,
}

impl Setup {
    fn new() -> Setup {
        let dir = pc_dir();
        std::fs::create_dir(dir.path().join("work")).unwrap();
        let store = Rc::new(JobStore::open(&dir.path().join("remote.sqlite")).unwrap());
        let (sender, ended) = unbounded_channel();
        let jobs = Jobs::new(store.clone(), dir.path().join("jobs"), Arc::new(SystemClock), sender);
        Setup { dir, store, jobs, ended }
    }

    /// The folder jobs run in, as `pwd` prints it.
    fn work(&self) -> String {
        self.dir.path().join("work").canonicalize().unwrap().to_str().unwrap().to_owned()
    }

    fn start(&mut self, command: &str) -> JobInfo {
        let work = self.work();
        self.jobs.start(&work, command, "test", None, false, None).unwrap()
    }

    fn log_path(&self, job: Id) -> PathBuf {
        self.dir.path().join("jobs").join(format!("{job}.log"))
    }

    fn log(&self, job: Id) -> Vec<u8> {
        std::fs::read(self.log_path(job)).unwrap()
    }

    /// The next job to end.
    async fn ended(&mut self) -> JobInfo {
        timeout(Duration::from_secs(10), self.ended.recv()).await.expect("a job ended in time").expect("the sender is there")
    }

    /// The process the store has for a running job.
    fn pid(&self, job: Id) -> i32 {
        self.store.running().into_iter().find(|(info, _)| info.id == job).and_then(|(_, process)| process).expect("a running job with a process").pid
    }

    /// Waits until the job's output holds `needle`.
    async fn wait_for(&self, job: Id, needle: &[u8]) {
        let started = Instant::now();
        loop {
            let (bytes, ..) = self.jobs.read(job, 0, u32::MAX).unwrap();
            if bytes.windows(needle.len()).any(|w| w == needle) {
                return;
            }
            assert!(started.elapsed() < Duration::from_secs(5), "the output never held {:?}", String::from_utf8_lossy(needle));
            sleep(Duration::from_millis(10)).await;
        }
    }
}

async fn local<F: Future>(body: F) -> F::Output {
    LocalSet::new().run_until(body).await
}

async fn next<S: Stream + Unpin>(stream: &mut S) -> Option<S::Item> {
    poll_fn(|cx| Pin::new(&mut *stream).poll_next(cx)).await
}

/// Field 22 of `/proc/<pid>/stat`.
fn start_time(pid: i32) -> u64 {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    stat.rsplit_once(')').unwrap().1.split_whitespace().nth(19).unwrap().parse().unwrap()
}

fn group_exists(pgid: i32) -> bool {
    // SAFETY: signal 0 only asks whether the group exists.
    unsafe { libc::kill(-pgid, 0) == 0 }
}

#[tokio::test]
async fn a_job_runs_in_its_folder_and_ends_with_its_code() {
    local(async {
        let mut s = Setup::new();
        let job = s.start("pwd; exit 3");
        assert_eq!(job.status, JobStatus::Running);
        assert_eq!((job.dir.as_str(), job.command.as_str(), job.label.as_str()), (s.work().as_str(), "pwd; exit 3", "test"));
        let ended = s.ended().await;
        assert_eq!(ended.id, job.id);
        assert!(matches!(ended.status, JobStatus::Exited { code: 3, .. }), "{ended:?}");
        let expected = format!("{}\n", s.work());
        assert_eq!(s.log(job.id), expected.as_bytes());
        assert_eq!(ended.output_bytes, expected.len() as u64);
        assert_eq!(s.store.job(job.id), Some(ended));
    })
    .await;
}

#[tokio::test]
async fn output_is_kept_byte_for_byte() {
    local(async {
        let mut s = Setup::new();
        let job = s.start(r"printf '\377\000x'");
        s.ended().await;
        assert_eq!(s.log(job.id), [0xff, 0, b'x']);
        assert_eq!(s.jobs.read(job.id, 0, 100).unwrap(), (vec![0xff, 0, b'x'], true, 3));
    })
    .await;
}

#[tokio::test]
async fn commands_run_exactly_as_written() {
    local(async {
        let mut s = Setup::new();
        let job = s.start("printf '%s|' \"it's\" \"$HOME\" 'a\"b' 'zażółć' 'one\ntwo'");
        s.ended().await;
        let home = std::env::var("HOME").unwrap();
        assert_eq!(String::from_utf8(s.log(job.id)).unwrap(), format!("it's|{home}|a\"b|zażółć|one\ntwo|"));
    })
    .await;
}

#[tokio::test]
async fn a_lot_of_output_reaches_a_watcher_in_order() {
    local(async {
        const SIZE: u64 = 50_000_000;
        let mut s = Setup::new();
        let job = s.start(&format!("head -c {SIZE} /dev/urandom | tee"));
        let mut output = s.jobs.watch(job.id, 0);
        let log = std::fs::File::open(s.log_path(job.id)).unwrap();
        let mut expected = vec![0; OUTPUT_PIECE];
        let mut offset = 0;
        while let Some((from, piece)) = timeout(Duration::from_secs(20), next(&mut output)).await.expect("the watcher keeps up") {
            assert_eq!(from, offset, "pieces follow each other");
            assert!(!piece.is_empty() && piece.len() <= OUTPUT_PIECE, "a piece of {} bytes", piece.len());
            log.read_exact_at(&mut expected[..piece.len()], from).unwrap();
            assert!(expected[..piece.len()] == piece[..], "the piece at {from} is what the log holds there");
            offset += piece.len() as u64;
        }
        assert_eq!(offset, SIZE);
        let ended = s.ended().await;
        assert!(matches!(ended.status, JobStatus::Exited { code: 0, .. }), "{ended:?}");
        assert_eq!(ended.output_bytes, SIZE);
    })
    .await;
}

#[tokio::test]
async fn a_watcher_from_an_offset_gets_the_rest() {
    local(async {
        let mut s = Setup::new();
        let job = s.start("printf abc; sleep 0.2; printf def");
        let mut output = s.jobs.watch(job.id, 2);
        let mut got = Vec::new();
        while let Some((from, piece)) = timeout(Duration::from_secs(5), next(&mut output)).await.expect("the watcher ends") {
            assert_eq!(from, 2 + got.len() as u64);
            got.extend(piece);
        }
        assert_eq!(got, b"cdef");
        s.ended().await;
    })
    .await;
}

#[tokio::test]
async fn stopping_kills_the_whole_group() {
    local(async {
        let mut s = Setup::new();
        let job = s.start("sleep 1000 & echo ready; sleep 1000; wait");
        s.wait_for(job.id, b"ready").await;
        let pgid = s.pid(job.id);
        assert!(group_exists(pgid));
        let stopped = Instant::now();
        s.jobs.stop(job.id);
        let ended = s.ended().await;
        assert!(matches!(ended.status, JobStatus::Killed { signal: 15, .. }), "{ended:?}");
        while group_exists(pgid) {
            assert!(stopped.elapsed() < Duration::from_secs(2), "the group is still there");
            sleep(Duration::from_millis(10)).await;
        }
        assert!(stopped.elapsed() < Duration::from_secs(2));
        assert!(s.store.running().is_empty());
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn stop_escalates_to_sigkill() {
    local(async {
        let mut s = Setup::new();
        let job = s.start("trap '' TERM; echo ready; sleep 1000");
        // Waits through the watcher: no timer may run while time is paused.
        let mut output = s.jobs.watch(job.id, 0);
        let mut seen = Vec::new();
        while !seen.windows(5).any(|w| w == b"ready") {
            seen.extend(next(&mut output).await.expect("output before the end").1);
        }
        drop(output);
        let stopped = Instant::now();
        s.jobs.stop(job.id);
        let ended = s.ended.recv().await.expect("the job ends");
        assert!(matches!(ended.status, JobStatus::Killed { signal: 9, .. }), "{ended:?}");
        assert!(stopped.elapsed() >= Duration::from_secs(5), "SIGKILL waits 5 s");
    })
    .await;
}

#[tokio::test]
async fn a_missing_folder_is_refused() {
    local(async {
        let mut s = Setup::new();
        assert_eq!(s.jobs.start("/nonexistent", "true", "test", None, false, None), Err("No folder /nonexistent on this machine.".to_owned()));
        assert!(s.store.jobs(None).is_empty());
    })
    .await;
}

#[tokio::test]
async fn jobs_of_a_service_that_died_are_lost_or_adopted() {
    local(async {
        let mut s = Setup::new();
        let row = |command: &str| JobInfo {
            id: Id::new(),
            dir: "/".into(),
            command: command.into(),
            label: "old".into(),
            thread: None,
            started_at: 1,
            status: JobStatus::Running,
            output_bytes: 0,
            foreground: false,
            cwd: None,
        };
        let mut sleeper = std::process::Command::new("sleep").arg("1000").spawn().unwrap();
        let pid = sleeper.id() as i32;
        let alive = row("sleep 1000");
        let gone = row("make");
        s.store.put_job(&alive, Some(&Process { pid, start: start_time(pid), boot: None })).unwrap();
        s.store.put_job(&gone, Some(&Process { pid: 999_999, start: 1, boot: None })).unwrap();

        s.jobs.adopt_on_start();
        let lost = s.ended().await;
        assert_eq!(lost.id, gone.id);
        assert!(matches!(lost.status, JobStatus::Lost { .. }), "{lost:?}");
        assert_eq!(s.store.job(gone.id), Some(lost));
        assert_eq!(s.store.job(alive.id).unwrap().status, JobStatus::Running);
        assert!(s.ended.try_recv().is_err(), "the live one hasn't ended");

        sleeper.kill().unwrap();
        sleeper.wait().unwrap();
        let ended = s.ended().await;
        assert_eq!(ended.id, alive.id);
        assert!(matches!(ended.status, JobStatus::EndedUnknown { .. }), "{ended:?}");
        assert_eq!(s.store.job(alive.id), Some(ended));
        assert!(s.store.running().is_empty());
    })
    .await;
}

#[tokio::test]
async fn reading_stops_at_the_limit() {
    local(async {
        const SIZE: u64 = 3 * 1024 * 1024;
        let mut s = Setup::new();
        let job = s.start(&format!("head -c {SIZE} /dev/zero"));
        s.ended().await;
        let (bytes, ended, size) = s.jobs.read(job.id, 0, u32::MAX).unwrap();
        assert_eq!((bytes.len(), ended, size), (MAX_READ, false, SIZE));
        let (bytes, ended, size) = s.jobs.read(job.id, SIZE - 10, u32::MAX).unwrap();
        assert_eq!((bytes.len(), ended, size), (10, true, SIZE));
    })
    .await;
}

/// A job row as an earlier run of the service left it, running.
fn running_row(command: &str) -> JobInfo {
    JobInfo { id: Id::new(), dir: "/".into(), command: command.into(), label: "old".into(), thread: None, started_at: 1, status: JobStatus::Running, output_bytes: 0, foreground: false, cwd: None }
}

#[tokio::test]
async fn reboot_marks_lost_by_boot_id() {
    local(async {
        let mut s = Setup::new();
        let mut sleeper = std::process::Command::new("sleep").arg("1000").spawn().unwrap();
        let pid = sleeper.id() as i32;
        let this_boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap().trim().to_owned();
        // The same pid and start time, once noted in this boot and once in another.
        let here = running_row("sleep 1000");
        let other_boot = running_row("sleep 1000");
        s.store.put_job(&here, Some(&Process { pid, start: start_time(pid), boot: Some(this_boot) })).unwrap();
        s.store.put_job(&other_boot, Some(&Process { pid, start: start_time(pid), boot: Some("00000000-0000-0000-0000-000000000000".into()) })).unwrap();

        s.jobs.adopt_on_start();
        let lost = timeout(Duration::from_secs(2), s.ended.recv()).await.ok().flatten();
        sleeper.kill().unwrap();
        sleeper.wait().unwrap();
        let lost = lost.expect("the job from another boot is lost at once");
        assert_eq!(lost.id, other_boot.id);
        assert!(matches!(lost.status, JobStatus::Lost { .. }), "{lost:?}");
        let ended = s.ended().await;
        assert_eq!(ended.id, here.id, "the one from this boot was taken over");
        assert!(matches!(ended.status, JobStatus::EndedUnknown { .. }), "{ended:?}");
    })
    .await;
}

#[tokio::test]
async fn kill_deadline_cancelled_when_group_gone() {
    local(async {
        let mut s = Setup::new();
        // A group of one process: once it has ended, nothing is left for a SIGKILL.
        let job = s.start("echo ready; exec sleep 1000");
        s.wait_for(job.id, b"ready").await;
        s.jobs.stop(job.id);
        let ended = s.ended().await;
        assert!(matches!(ended.status, JobStatus::Killed { signal: 15, .. }), "{ended:?}");
        let at = Instant::now();
        while s.jobs.guards() > 0 {
            assert!(at.elapsed() < Duration::from_secs(2), "the SIGKILL is still due to a group that has gone");
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
}

/// How many inotify instances this process has open.
fn inotify_instances() -> usize {
    std::fs::read_dir("/proc/self/fd")
        .unwrap()
        .filter_map(|entry| std::fs::read_link(entry.ok()?.path()).ok())
        .filter(|target| target.to_str() == Some("anon_inode:inotify"))
        .count()
}

#[tokio::test]
async fn one_inotify_instance() {
    local(async {
        // More than the per-user limit of inotify instances, 128 by default.
        const JOBS: usize = 130;
        let mut s = Setup::new();
        let gate = s.dir.path().join("gate");
        let held = std::fs::File::create(&gate).unwrap();
        // SAFETY: a lock on a file this test owns; the jobs wait for it.
        assert_eq!(unsafe { libc::flock(held.as_raw_fd(), libc::LOCK_EX) }, 0);
        let command = format!("echo ready; flock -s {} true; echo out; exec sleep 60", gate.display());
        let jobs: Vec<JobInfo> = (0..JOBS).map(|_| s.start(&command)).collect();
        for job in &jobs {
            s.wait_for(job.id, b"ready\n").await;
        }
        let mut outputs: Vec<_> = jobs.iter().map(|job| s.jobs.watch(job.id, 0)).collect();
        for output in &mut outputs {
            let piece = timeout(Duration::from_secs(5), next(output)).await.expect("the output so far").expect("a piece");
            assert_eq!(piece, (0, b"ready\n".to_vec()));
        }
        let instances = inotify_instances();
        // Each job now writes while it runs, and its watcher hears of it.
        drop(held);
        let mut heard = 0;
        for output in &mut outputs {
            if let Ok(Some(piece)) = timeout(Duration::from_secs(10), next(output)).await {
                assert_eq!(piece, (6, b"out\n".to_vec()));
                heard += 1;
            }
        }
        for job in &jobs {
            s.jobs.stop(job.id);
        }
        for _ in 0..JOBS {
            s.ended().await;
        }
        assert_eq!(heard, JOBS, "every watcher heard of its job's output while it ran");
        assert!(instances < 20, "{instances} inotify instances for {JOBS} watched jobs");
    })
    .await;
}
