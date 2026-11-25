//! Jobs on the PC: commands whose output goes to disk and which outlive whoever started them.

use std::future::{Future, poll_fn};
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use futures_core::Stream;
use kapelle_core::model::Id;
use kapelle_core::remote::server::jobs::Jobs;
use kapelle_core::remote::server::store::JobStore;
use kapelle_core::remote::wire::{JobInfo, JobStatus};
use kapelle_core::remote::{MAX_READ, OUTPUT_PIECE};
use kapelle_core::service::SystemClock;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::task::LocalSet;
use tokio::time::{Instant, sleep, timeout};

struct Setup {
    dir: tempfile::TempDir,
    store: Rc<JobStore>,
    jobs: Jobs,
    ended: UnboundedReceiver<JobInfo>,
}

impl Setup {
    fn new() -> Setup {
        let dir = tempfile::tempdir().unwrap();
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
        self.jobs.start(&work, command, "test", None, false).unwrap()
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
        self.store.running().into_iter().find(|(info, _)| info.id == job).and_then(|(_, process)| process).expect("a running job with a process").0
    }

    /// Waits until the job's output holds `needle`.
    async fn wait_for(&self, job: Id, needle: &[u8]) {
        let started = Instant::now();
        loop {
            let (bytes, _) = self.jobs.read(job, 0, u32::MAX).unwrap();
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
        assert_eq!(s.jobs.read(job.id, 0, 100).unwrap(), (vec![0xff, 0, b'x'], true));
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
        assert_eq!(s.jobs.start("/nonexistent", "true", "test", None, false), Err("No folder /nonexistent on this machine.".to_owned()));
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
        };
        let mut sleeper = std::process::Command::new("sleep").arg("1000").spawn().unwrap();
        let pid = sleeper.id() as i32;
        let alive = row("sleep 1000");
        let gone = row("make");
        s.store.put_job(&alive, Some((pid, start_time(pid)))).unwrap();
        s.store.put_job(&gone, Some((999_999, 1))).unwrap();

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
        let (bytes, ended) = s.jobs.read(job.id, 0, u32::MAX).unwrap();
        assert_eq!((bytes.len(), ended), (MAX_READ, false));
        let (bytes, ended) = s.jobs.read(job.id, SIZE - 10, u32::MAX).unwrap();
        assert_eq!((bytes.len(), ended), (10, true));
    })
    .await;
}
