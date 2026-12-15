//! The PC side's service, spoken to frame by frame over its socket.

use crate::machine_common;

use std::collections::HashSet;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use kapelle_core::config::Paths;
use kapelle_core::model::{Id, Ts};
use kapelle_core::machine::server::store::JobStore;
use kapelle_core::machine::server::{ServeError, ServerConfig, serve};
use kapelle_core::machine::wire::{FileKind, Hello, Outcome, Reply, Request, ToLaptop, ToPc};
use kapelle_core::machine::job::{JobInfo, JobStatus};
use kapelle_core::secrets::Secret;
use minicbor::bytes::ByteVec;
use kapelle_core::clock::{Clock, SystemClock};
use machine_common::*;
use tokio::task::{JoinHandle, LocalSet};
use tokio::time::{Instant, sleep, timeout};

const HOUR_MS: Ts = 3_600_000;
const DAY_MS: Ts = 24 * HOUR_MS;

async fn local<F: Future>(body: F) -> F::Output {
    LocalSet::new().run_until(body).await
}

fn run_job(dir: &Path, command: &str, foreground: bool) -> Request {
    Request::RunJob { dir: dir.to_str().unwrap().to_owned(), command: command.to_owned(), label: "test".into(), thread: None, foreground }
}

/// The job a `JobStarted` names.
fn started(outcome: Outcome) -> Id {
    match outcome {
        Outcome::Done(Reply::JobStarted { job }) => job,
        other => panic!("not a started job: {other:?}"),
    }
}

/// Whether the process is gone, not even waiting to be reaped.
fn reaped(pid: i32) -> bool {
    !Path::new(&format!("/proc/{pid}")).exists()
}

#[tokio::test]
async fn hello_and_ping() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let (theirs, mut r, mut w) = hello(&paths, Id::new()).await;
        assert_eq!(theirs.machine, MACHINE);
        assert_eq!(theirs.kapelle, env!("CARGO_PKG_VERSION"));
        let call = call_id();
        w.send(&ToPc::Call { call, request: Request::Ping }).await;
        assert_eq!(r.result().await, (call, Outcome::Done(Reply::Pong)));
    })
    .await;
}

#[tokio::test]
async fn the_status_is_answered() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let (_, mut r, mut w) = hello(&paths, Id::new()).await;
        let call = call_id();
        w.send(&ToPc::Call { call, request: Request::Status }).await;
        let (_, outcome) = r.result().await;
        // The GPU names depend on the machine (and may not be found yet); the status is answered regardless.
        assert!(matches!(outcome, Outcome::Done(Reply::Status(_))), "{outcome:?}");
        // The tools' requests are tested in `machine_tools`.
    })
    .await;
}

#[tokio::test]
async fn another_protocol_is_answered_then_closed() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let (mut r, mut w) = connect(&paths).await;
        w.send_hello(&Hello { machine: Id::new(), kapelle: "9.9.9".into(), protocol: 2 }).await;
        let theirs = r.recv_hello().await;
        assert_eq!((theirs.machine, theirs.protocol), (MACHINE, 1));
        assert!(r.ends_within(Duration::from_secs(2)).await, "the connection is closed");
    })
    .await;
}

#[tokio::test]
async fn a_foreground_job_survives_its_connection() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let laptop = Id::new();
        let call = call_id();
        let (r, mut w) = raw_client(&paths, laptop).await;
        w.send(&ToPc::Call { call, request: run_job(dir.path(), "sleep 1; echo done", true) }).await;
        drop((r, w));
        sleep(Duration::from_secs(2)).await;
        let (mut r, _w) = raw_client(&paths, laptop).await;
        let (got, outcome) = r.result().await;
        assert_eq!(got, call);
        match outcome {
            Outcome::Done(Reply::JobFinished { job, tail }) => {
                assert!(matches!(job.status, JobStatus::Exited { code: 0, .. }), "{job:?}");
                assert_eq!(tail.as_slice(), b"done\n");
            }
            other => panic!("{other:?}"),
        }
    })
    .await;
}

#[tokio::test]
async fn a_call_sent_twice_runs_once() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let count = dir.path().join("count");
        let laptop = Id::new();
        let call = ToPc::Call { call: call_id(), request: run_job(dir.path(), &format!("echo x >> {}", count.display()), true) };
        let (mut r, mut w) = raw_client(&paths, laptop).await;
        w.send(&call).await;
        let first = r.result().await;
        drop((r, w));
        let (mut r, mut w) = raw_client(&paths, laptop).await;
        w.send(&call).await;
        let second = r.result().await;
        assert_eq!(first, second);
        assert!(matches!(first.1, Outcome::Done(Reply::JobFinished { .. })), "{first:?}");
        assert_eq!(std::fs::read_to_string(&count).unwrap(), "x\n");
        assert!(timeout(Duration::from_millis(200), r.recv()).await.is_err(), "the result came once on this connection");
    })
    .await;
}

#[tokio::test]
async fn a_call_sent_again_while_it_runs_runs_once() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let count = dir.path().join("count");
        let laptop = Id::new();
        let call = ToPc::Call { call: call_id(), request: run_job(dir.path(), &format!("echo x >> {}; sleep 0.5", count.display()), true) };
        let (r, mut w) = raw_client(&paths, laptop).await;
        w.send(&call).await;
        drop((r, w));
        let (mut r, mut w) = raw_client(&paths, laptop).await;
        w.send(&call).await;
        let (_, outcome) = r.result().await;
        assert!(matches!(outcome, Outcome::Done(Reply::JobFinished { .. })), "{outcome:?}");
        assert_eq!(std::fs::read_to_string(&count).unwrap(), "x\n");
        assert!(timeout(Duration::from_millis(200), r.recv()).await.is_err(), "the result came once");
    })
    .await;
}

#[tokio::test]
async fn acked_results_are_not_sent_again() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let laptop = Id::new();
        let (mut r, mut w) = raw_client(&paths, laptop).await;
        let call = call_id();
        w.send(&ToPc::Call { call, request: Request::Ping }).await;
        assert_eq!(r.result().await.0, call);
        w.send(&ToPc::Ack { calls: vec![call] }).await;
        // The Ack is read before the next connection's hello.
        sleep(Duration::from_millis(100)).await;
        drop((r, w));
        let (mut r, _w) = raw_client(&paths, laptop).await;
        assert!(timeout(Duration::from_millis(200), r.recv()).await.is_err(), "nothing arrived");
    })
    .await;
}

#[tokio::test]
async fn unacked_results_are_sent_after_hello() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let laptop = Id::new();
        let (mut r, mut w) = raw_client(&paths, laptop).await;
        let call = call_id();
        w.send(&ToPc::Call { call, request: Request::Ping }).await;
        assert_eq!(r.result().await.0, call);
        drop((r, w));
        let (mut r, _w) = raw_client(&paths, laptop).await;
        assert_eq!(r.result().await, (call, Outcome::Done(Reply::Pong)));
    })
    .await;
}

#[tokio::test]
async fn the_same_laptop_replaces_its_old_connection() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let laptop = Id::new();
        let (mut a, mut a_w) = raw_client(&paths, laptop).await;
        let call = call_id();
        a_w.send(&ToPc::Call { call, request: run_job(dir.path(), "sleep 0.3; echo hi", true) }).await;
        let (mut b, mut b_w) = raw_client(&paths, laptop).await;
        assert!(a.ends_within(Duration::from_secs(2)).await, "the old connection is closed");
        let (got, outcome) = b.result().await;
        assert_eq!(got, call);
        assert!(matches!(outcome, Outcome::Done(Reply::JobFinished { .. })), "{outcome:?}");
        let ping = call_id();
        b_w.send(&ToPc::Call { call: ping, request: Request::Ping }).await;
        assert_eq!(b.result().await, (ping, Outcome::Done(Reply::Pong)));
    })
    .await;
}

#[tokio::test]
async fn another_laptop_keeps_its_connection() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let (mut a, mut a_w) = raw_client(&paths, Id::new()).await;
        let (_b, _b_w) = raw_client(&paths, Id::new()).await;
        let call = call_id();
        a_w.send(&ToPc::Call { call, request: Request::Ping }).await;
        assert_eq!(a.result().await, (call, Outcome::Done(Reply::Pong)));
    })
    .await;
}

#[tokio::test]
async fn a_reboot_loses_running_jobs_and_says_so() {
    local(async {
        let dir = pc_dir();
        let (paths, service) = start_service(dir.path());
        let laptop = Id::new();
        let call = ToPc::Call { call: call_id(), request: run_job(dir.path(), "sleep 100", true) };
        let (r, mut w) = raw_client(&paths, laptop).await;
        w.send(&call).await;
        let pid = running_pid(&paths).await;
        // The service and its job die together, as in a reboot.
        service.abort();
        let _ = service.await;
        kill_group(pid);
        drop((r, w));
        let started = tokio::time::Instant::now();
        while !reaped(pid) {
            assert!(started.elapsed() < Duration::from_secs(5), "the job's process was never reaped");
            sleep(Duration::from_millis(10)).await;
        }

        let (paths, _service) = start_service(dir.path());
        let (mut r, mut w) = raw_client(&paths, laptop).await;
        w.send(&call).await;
        let (_, outcome) = r.result().await;
        assert_eq!(outcome, Outcome::Failed { message: "The PC's Kapelle stopped while this ran; what happened to it is unknown.".into() });
    })
    .await;
}

#[tokio::test]
async fn cancel_stops_a_foreground_job() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let call = call_id();
        w.send(&ToPc::Call { call, request: run_job(dir.path(), "sleep 100", true) }).await;
        running_pid(&paths).await;
        w.send(&ToPc::Cancel { call }).await;
        let (got, outcome) = r.result().await;
        assert_eq!(got, call);
        match outcome {
            Outcome::Done(Reply::JobFinished { job, .. }) => assert!(matches!(job.status, JobStatus::Killed { signal: 15, .. }), "{job:?}"),
            other => panic!("{other:?}"),
        }
    })
    .await;
}

#[tokio::test]
async fn a_pc_stops_its_jobs_when_it_goes() {
    let pc = Pc::start(MACHINE);
    let folder = pc.folder("work");
    let (mut r, mut w) = raw_client(&pc.paths, Id::new()).await;
    // One that ignores SIGTERM and never ends, and what one that ended left running in its folder.
    w.send(&ToPc::Call { call: call_id(), request: run_job(&folder, "trap '' TERM; while :; do sleep 0.02; done", false) }).await;
    started(r.result().await.1);
    let looping = running_pid(&pc.paths).await;
    w.send(&ToPc::Call { call: call_id(), request: run_job(&folder, "sleep 1000 & echo $! > left", false) }).await;
    started(r.result().await.1);
    let deadline = Instant::now() + Duration::from_secs(5);
    let left = loop {
        if let Some(pid) = std::fs::read_to_string(folder.join("left")).ok().and_then(|pid| pid.trim().parse::<i32>().ok()) {
            break pid;
        }
        assert!(Instant::now() < deadline, "the job never said what it left");
        sleep(Duration::from_millis(10)).await;
    };
    assert!(alive(looping) && alive(left));
    drop((r, w));
    drop(pc);
    assert!(!alive(looping), "the job is still running");
    assert!(!alive(left), "what a job left is still running");
}

#[tokio::test]
async fn read_output_past_the_end_gives_the_size() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        w.send(&ToPc::Call { call: call_id(), request: run_job(dir.path(), "printf abcdef", false) }).await;
        let job = started(r.result().await.1);
        let mut read = async |from: u64, max: u32| {
            let call = call_id();
            w.send(&ToPc::Call { call, request: Request::ReadOutput { job, from, max } }).await;
            loop {
                match r.next().await.expect("a message before the end") {
                    ToLaptop::Result { call: of, outcome } if of == call => break outcome,
                    _ => {}
                }
            }
        };
        let output = |from: u64, bytes: &[u8], size: u64| Outcome::Done(Reply::Output { from, bytes: bytes.to_vec().into(), ended: true, size: Some(size) });
        // Once the job has ended.
        let deadline = Instant::now() + Duration::from_secs(5);
        while read(0, 100).await != output(0, b"abcdef", 6) {
            assert!(Instant::now() < deadline, "the job never ended");
            sleep(Duration::from_millis(10)).await;
        }
        // The size alone, and from past the end, nothing but the size.
        assert_eq!(read(u64::MAX, 0).await, output(u64::MAX, b"", 6));
        assert_eq!(read(u64::MAX, 100).await, output(u64::MAX, b"", 6));
        assert_eq!(read(100, 10).await, output(100, b"", 6));
        assert_eq!(read(4, 10).await, output(4, b"ef", 6));
    })
    .await;
}

#[tokio::test]
async fn watching_from_an_offset() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        w.send(&ToPc::Call { call: call_id(), request: run_job(dir.path(), "printf abcdef", false) }).await;
        let job = started(r.result().await.1);
        w.send(&ToPc::Watch { job, from: 2 }).await;
        let mut seen = Vec::new();
        loop {
            match r.next().await.expect("a message before the end") {
                ToLaptop::Output { job: of, from, bytes } => {
                    assert_eq!(of, job);
                    assert_eq!(from, 2 + seen.len() as u64, "pieces in order, none missing");
                    seen.extend_from_slice(&bytes);
                }
                ToLaptop::JobEnded { job: info } if info.id == job && seen.len() == 4 => break,
                _ => {}
            }
        }
        assert_eq!(seen, b"cdef");
    })
    .await;
}

#[tokio::test]
async fn a_watcher_gets_every_byte_before_the_end() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        w.send(&ToPc::Call { call: call_id(), request: run_job(dir.path(), "sleep 0.2; head -c 300000 /dev/zero; printf end", false) }).await;
        let job = started(r.result().await.1);
        w.send(&ToPc::Watch { job, from: 0 }).await;
        let mut seen = 0u64;
        loop {
            match r.next().await.expect("a message before the end") {
                ToLaptop::Output { from, bytes, .. } => {
                    assert_eq!(from, seen);
                    seen += bytes.len() as u64;
                }
                ToLaptop::JobEnded { job: info } => {
                    assert_eq!(seen, info.output_bytes, "the end comes after the last piece");
                    assert_eq!(seen, 300_003);
                    break;
                }
                ToLaptop::Result { .. } => {}
            }
        }
    })
    .await;
}

/// Starts a job whose output is far more than a socket holds, watches it on `w` without reading,
/// and returns once `other`, a second laptop's connection, has heard that the job ended: by then the
/// first connection's writer has been told too, with output still unsent.
async fn watch_a_job_that_ends_unread(dir: &Path, r: &mut FramedRead, w: &mut FramedWrite, other: &mut FramedRead) -> Id {
    w.send(&ToPc::Call { call: call_id(), request: run_job(dir, "head -c 4000000 /dev/zero", false) }).await;
    let job = started(r.result().await.1);
    w.send(&ToPc::Watch { job, from: 0 }).await;
    loop {
        match other.next().await.expect("a message before the end") {
            ToLaptop::JobEnded { job: info } if info.id == job => return job,
            _ => {}
        }
    }
}

/// Reads until the result of `ping`, and says how many `JobEnded` of `job` came before it.
async fn ends_before_pong(r: &mut FramedRead, job: Id, ping: Id) -> usize {
    let mut ends = 0;
    loop {
        match r.next().await.expect("a message before the end") {
            ToLaptop::JobEnded { job: info } if info.id == job => ends += 1,
            ToLaptop::Result { call, .. } if call == ping => return ends,
            _ => {}
        }
    }
}

#[tokio::test]
async fn unwatching_a_job_whose_end_waits_behind_its_output_still_sends_the_end() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let (mut other, _other_w) = raw_client(&paths, Id::new()).await;
        let job = watch_a_job_that_ends_unread(dir.path(), &mut r, &mut w, &mut other).await;
        w.send(&ToPc::Unwatch { job }).await;
        let ping = call_id();
        w.send(&ToPc::Call { call: ping, request: Request::Ping }).await;
        assert_eq!(ends_before_pong(&mut r, job, ping).await, 1, "the job's end, once");
    })
    .await;
}

#[tokio::test]
async fn watching_again_a_job_whose_end_waits_behind_its_output_still_sends_the_end_once() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let (mut other, _other_w) = raw_client(&paths, Id::new()).await;
        let job = watch_a_job_that_ends_unread(dir.path(), &mut r, &mut w, &mut other).await;
        w.send(&ToPc::Watch { job, from: 3_999_000 }).await;
        let mut ends = 0;
        let mut last = 0;
        loop {
            match r.next().await.expect("a message before the end") {
                ToLaptop::Output { job: of, from, bytes } if of == job => last = last.max(from + bytes.len() as u64),
                ToLaptop::JobEnded { job: info } if info.id == job => {
                    ends += 1;
                    assert_eq!(last, 4_000_000, "the end comes after the last piece");
                    break;
                }
                _ => {}
            }
        }
        let ping = call_id();
        w.send(&ToPc::Call { call: ping, request: Request::Ping }).await;
        ends += ends_before_pong(&mut r, job, ping).await;
        assert_eq!(ends, 1, "the job's end, once");
    })
    .await;
}

#[tokio::test]
async fn a_request_this_pc_does_not_know_is_answered() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let call = call_id();
        // ToPc::Call { call, request: <a variant numbered 99> }.
        let mut body = vec![0x82, 0x00, 0x82, 0x50];
        body.extend_from_slice(call.0.as_bytes());
        body.extend_from_slice(&[0x82, 0x18, 99, 0x80]);
        w.send_frame(&body).await;
        let (got, outcome) = r.result().await;
        assert_eq!(got, call);
        assert!(matches!(outcome, Outcome::Failed { .. }), "{outcome:?}");
        let ping = call_id();
        w.send(&ToPc::Call { call: ping, request: Request::Ping }).await;
        assert_eq!(r.result().await, (ping, Outcome::Done(Reply::Pong)));
    })
    .await;
}

/// What the PC answers `ReadFile { path, max }` with.
async fn read_file(r: &mut FramedRead, w: &mut FramedWrite, path: &str, max: u64) -> Outcome {
    let call = call_id();
    w.send(&ToPc::Call { call, request: Request::ReadFile { path: path.into(), max } }).await;
    let (got, outcome) = r.result().await;
    assert_eq!(got, call);
    outcome
}

fn file_reply(path: &Path, kind: FileKind, size: u64, bytes: &[u8]) -> Outcome {
    Outcome::Done(Reply::File { path: path.to_str().unwrap().into(), kind, size, bytes: ByteVec::from(bytes.to_vec()) })
}

#[tokio::test]
async fn read_file_request_kinds() {
    local(async {
        let dir = pc_dir();
        let home = dir.path().join("home");
        let work = dir.path().join("work");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(work.join("src")).unwrap();
        let mut config = config_in(dir.path());
        config.home = Some(home.clone());
        let paths = config.paths.clone();
        let _service = spawn_service(config);
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let (r, w) = (&mut r, &mut w);
        let at = |name: &str| work.join(name);
        let name = |path: &Path| path.to_str().unwrap().to_owned();
        std::fs::write(at("a.txt"), "hi\n").unwrap();
        std::fs::write(at("ten"), "0123456789").unwrap();
        std::fs::write(at("eleven"), "0123456789!").unwrap();
        std::fs::write(home.join("notes.md"), "home\n").unwrap();
        assert_eq!(read_file(r, w, &name(&at("a.txt")), 10).await, file_reply(&at("a.txt"), FileKind::File, 3, b"hi\n"));
        // At most `max`: its bytes; more, its size alone.
        assert_eq!(read_file(r, w, &name(&at("ten")), 10).await, file_reply(&at("ten"), FileKind::File, 10, b"0123456789"));
        assert_eq!(read_file(r, w, &name(&at("eleven")), 10).await, file_reply(&at("eleven"), FileKind::File, 11, b""));
        assert_eq!(read_file(r, w, &name(&at("gone")), 10).await, file_reply(&at("gone"), FileKind::Missing, 0, b""));
        assert_eq!(read_file(r, w, &name(&at("src")), 10).await, file_reply(&at("src"), FileKind::Folder, 0, b""));
        // A pipe nobody writes to would never end: it isn't read.
        let pipe = at("pipe");
        let c_name = std::ffi::CString::new(name(&pipe)).unwrap();
        // SAFETY: a path of our own, as a C string.
        assert_eq!(unsafe { libc::mkfifo(c_name.as_ptr(), 0o600) }, 0);
        assert_eq!(read_file(r, w, &name(&pipe), 10).await, file_reply(&pipe, FileKind::Other, 0, b""));
        // `~` is the PC's home.
        assert_eq!(read_file(r, w, "~/notes.md", 10).await, file_reply(&home.join("notes.md"), FileKind::File, 5, b"home\n"));
        // What can't be read is the PC's message.
        // SAFETY: geteuid only reads this process's user.
        if unsafe { libc::geteuid() } != 0 {
            let locked = at("locked");
            std::fs::write(&locked, "secret").unwrap();
            std::fs::set_permissions(&locked, std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();
            match read_file(r, w, &name(&locked), 10).await {
                Outcome::Failed { message } => assert!(message.starts_with(&format!("Couldn't read {} on ", locked.display())), "{message}"),
                other => panic!("{other:?}"),
            }
        }
    })
    .await;
}

#[tokio::test]
async fn status_describes_the_machine() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        w.send(&ToPc::Call { call: call_id(), request: Request::Status }).await;
        match r.result().await.1 {
            Outcome::Done(Reply::Status(status)) => {
                assert_eq!(status.kapelle, env!("CARGO_PKG_VERSION"));
                assert!(status.cpus >= 1);
                assert!(!status.os.is_empty());
            }
            other => panic!("{other:?}"),
        }
    })
    .await;
}

#[tokio::test]
async fn a_project_context_waits_for_the_gpu_names() {
    local(async {
        let dir = pc_dir();
        let mut config = config_in(dir.path());
        // Found a second after the service starts.
        config.find_gpus = Arc::new(|| {
            std::thread::sleep(Duration::from_secs(1));
            vec!["Test GPU".to_owned()]
        });
        let paths = config.paths.clone();
        let _service = spawn_service(config);
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let (status, context) = (call_id(), call_id());
        w.send(&ToPc::Call { call: status, request: Request::Status }).await;
        w.send(&ToPc::Call { call: context, request: Request::ProjectContext { dir: dir.path().to_str().unwrap().to_owned() } }).await;
        let mut gpus = std::collections::HashMap::new();
        while gpus.len() < 2 {
            match r.result().await {
                (call, Outcome::Done(Reply::Status(found) | Reply::ProjectContext { status: found, .. })) => gpus.insert(call, found.gpus),
                other => panic!("{other:?}"),
            };
        }
        // The status is answered at once, before the names are found; a project's context waits for them.
        assert_eq!(gpus[&status], Vec::<String>::new());
        assert_eq!(gpus[&context], ["Test GPU"]);
    })
    .await;
}

#[tokio::test]
async fn only_one_service_per_profile() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let _client = raw_client(&paths, Id::new()).await;
        assert!(matches!(serve(config_in(dir.path())).await, Err(ServeError::AlreadyRunning)));
    })
    .await;
}

#[tokio::test]
async fn a_service_that_cant_start_names_the_path() {
    local(async {
        let dir = pc_dir();
        // Its runtime folder can't be made: a file is in the way.
        let mut config = config_in(dir.path());
        let blocked = dir.path().join("file");
        std::fs::write(&blocked, "").unwrap();
        config.paths.runtime_dir = blocked.join("run");
        let err = serve(config).await.unwrap_err().to_string();
        assert!(err.contains(&blocked.join("run").display().to_string()), "{err}");
        // Its lock can't be taken: a folder is in its place.
        let config = config_in(dir.path());
        std::fs::create_dir_all(config.paths.remote_lock()).unwrap();
        let lock = config.paths.remote_lock();
        let err = serve(config).await.unwrap_err().to_string();
        assert!(err.contains(&lock.display().to_string()), "{err}");
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn idles_out_after_thirty_minutes() {
    local(async {
        let dir = pc_dir();
        let service = spawn_service(config_in(dir.path()));
        sleep(Duration::from_secs(29 * 60)).await;
        assert!(!service.is_finished(), "still running after 29 minutes");
        sleep(Duration::from_secs(2 * 60)).await;
        assert!(service.is_finished(), "gone after 31 minutes");
        assert!(service.await.unwrap().is_ok());
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn never_idles_out_with_a_job_running() {
    local(async {
        let dir = pc_dir();
        let config = config_in(dir.path());
        let paths = config.paths.clone();
        let service = spawn_service(config);
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        w.send(&ToPc::Call { call: call_id(), request: run_job(dir.path(), "sleep 1000", false) }).await;
        started(r.result().await.1);
        let pid = running_pid(&paths).await;
        drop((r, w));
        sleep(Duration::from_secs(40 * 60)).await;
        assert!(!service.is_finished(), "still running with a job running");
        kill_group(pid);
    })
    .await;
}

#[tokio::test]
async fn a_connection_without_hello_is_closed() {
    local(async {
        let dir = pc_dir();
        let mut config = config_in(dir.path());
        config.hello_wait = Duration::from_millis(200);
        config.idle_quit = Duration::from_millis(300);
        let paths = config.paths.clone();
        let service = spawn_service(config);
        // A connection that says nothing would keep the service from ever idling out.
        let (mut r, _w) = connect(&paths).await;
        let opened = Instant::now();
        assert!(r.ends_within(Duration::from_secs(2)).await, "the connection is closed");
        assert!(opened.elapsed() >= Duration::from_millis(150), "closed after {:?}, before the wait was over", opened.elapsed());
        let quit = timeout(Duration::from_secs(5), service).await.expect("the service quits for idleness");
        assert!(quit.unwrap().is_ok());
    })
    .await;
}

/// A service in `dir` on the test's clock, with `adjust` applied to its settings.
fn service_at(dir: &Path, clock: &Arc<TestClock>, adjust: impl FnOnce(&mut ServerConfig)) -> (Paths, JoinHandle<Result<(), ServeError>>) {
    let mut config = config_in(dir);
    config.clock = clock.clone();
    adjust(&mut config);
    let paths = config.paths.clone();
    (paths, spawn_service(config))
}

/// A Ping's round trip: everything sent before it has been handled. What came before its result is returned.
async fn ping(r: &mut FramedRead, w: &mut FramedWrite) -> Vec<ToLaptop> {
    let call = call_id();
    w.send(&ToPc::Call { call, request: Request::Ping }).await;
    let mut before = Vec::new();
    loop {
        match r.next().await.expect("a message before the end") {
            ToLaptop::Result { call: of, outcome } if of == call => {
                assert_eq!(outcome, Outcome::Done(Reply::Pong));
                return before;
            }
            other => before.push(other),
        }
    }
}

/// A finished job's row, as an earlier run of the service left it.
fn finished_row(n: usize, command: String, at: Ts) -> JobInfo {
    JobInfo {
        id: Id::new(),
        dir: "/".into(),
        command,
        label: format!("job {n}"),
        thread: None,
        started_at: at + n as Ts,
        status: JobStatus::Exited { code: 0, ended_at: at + n as Ts },
        output_bytes: 0,
        foreground: false,
        cwd: None,
    }
}

#[tokio::test]
async fn call_ids_outlive_results() {
    local(async {
        let dir = pc_dir();
        let clock = TestClock::at(100 * DAY_MS);
        let (paths, service) = service_at(dir.path(), &clock, |_| {});
        let count = dir.path().join("count");
        let laptop = Id::new();
        let call = call_id();
        let msg = ToPc::Call { call, request: run_job(dir.path(), &format!("echo x >> {}", count.display()), true) };
        let (mut r, mut w) = raw_client(&paths, laptop).await;
        w.send(&msg).await;
        let (_, outcome) = r.result().await;
        assert!(matches!(outcome, Outcome::Done(Reply::JobFinished { .. })), "{outcome:?}");
        drop((r, w));
        service.abort();
        let _ = service.await;

        // Eight days on, the result has gone, but not the call.
        clock.advance(8 * DAY_MS);
        lock_released(&paths).await;
        let (paths, _service) = service_at(dir.path(), &clock, |_| {});
        let (mut r, mut w) = raw_client(&paths, laptop).await;
        w.send(&msg).await;
        assert_eq!(r.result().await, (call, Outcome::Expired));
        assert_eq!(std::fs::read_to_string(&count).unwrap(), "x\n", "the command ran once");
    })
    .await;
}

#[tokio::test]
async fn sweep_runs_at_deadline_not_per_job() {
    local(async {
        const JOBS: usize = 50;
        let dir = pc_dir();
        let clock = TestClock::at(100 * HOUR_MS + 10 * 60_000);
        // Every finished job's log is over the limit, so a sweep removes them all.
        let (paths, _service) = service_at(dir.path(), &clock, |config| config.max_log_bytes = 0);
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        for _ in 0..JOBS {
            w.send(&ToPc::Call { call: call_id(), request: run_job(dir.path(), "echo x", false) }).await;
        }
        let (mut jobs, mut ended) = (HashSet::new(), HashSet::new());
        while jobs.len() < JOBS || ended.len() < JOBS {
            match r.next().await.expect("a message before the end") {
                ToLaptop::Result { outcome, .. } => jobs.insert(started(outcome)),
                ToLaptop::JobEnded { job } => ended.insert(job.id),
                ToLaptop::Output { .. } => false,
            };
        }
        let logs = || jobs.iter().filter(|job| paths.job_logs().join(format!("{job}.log")).exists()).count();
        ping(&mut r, &mut w).await;
        assert_eq!(logs(), JOBS, "nothing is swept as jobs end");

        clock.set(101 * HOUR_MS - 60_000);
        ping(&mut r, &mut w).await;
        sleep(Duration::from_millis(100)).await;
        assert_eq!(logs(), JOBS, "nor before the next whole hour");

        clock.set(101 * HOUR_MS);
        ping(&mut r, &mut w).await;
        let at = Instant::now();
        while logs() > 0 {
            assert!(at.elapsed() < Duration::from_secs(5), "{} logs left after the hour", logs());
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
}

#[tokio::test]
async fn oversize_reply_fails_the_call() {
    local(async {
        let dir = pc_dir();
        let paths = paths_in(dir.path());
        {
            // 20 MB of command lines, more than a frame holds.
            let store = JobStore::open(&paths.remote_database()).unwrap();
            let now = SystemClock.now();
            for n in 0..100 {
                store.put_job(&finished_row(n, "x".repeat(200 * 1024), now), None).unwrap();
            }
        }
        let (paths, _service) = start_service(dir.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let call = call_id();
        w.send(&ToPc::Call { call, request: Request::ListJobs { ended_since: None, page: None } }).await;
        assert_eq!(r.result().await, (call, Outcome::Failed { message: "The reply was too large to send.".into() }));
        ping(&mut r, &mut w).await;
    })
    .await;
}

#[tokio::test]
async fn list_jobs_pages() {
    local(async {
        let dir = pc_dir();
        let paths = paths_in(dir.path());
        {
            let store = JobStore::open(&paths.remote_database()).unwrap();
            let now = SystemClock.now();
            for n in 0..450 {
                store.put_job(&finished_row(n, "true".into(), now), None).unwrap();
            }
        }
        let (paths, _service) = start_service(dir.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let mut labels = Vec::new();
        for (page, want, want_more) in [(None, 200, true), (Some(1), 200, true), (Some(2), 50, false)] {
            let call = call_id();
            w.send(&ToPc::Call { call, request: Request::ListJobs { ended_since: None, page } }).await;
            match r.result().await {
                (of, Outcome::Done(Reply::Jobs { jobs, more })) if of == call => {
                    assert_eq!((jobs.len(), more), (want, want_more), "page {page:?}");
                    labels.extend(jobs.into_iter().map(|job| job.label));
                }
                other => panic!("{other:?}"),
            }
        }
        let newest_first: Vec<String> = (0..450).rev().map(|n| format!("job {n}")).collect();
        assert_eq!(labels, newest_first);
    })
    .await;
}

#[tokio::test]
async fn cancel_is_remembered() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let count = dir.path().join("count");
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let call = call_id();
        // As after a reconnect, where the Cancel can come before the call it cancels.
        w.send(&ToPc::Cancel { call }).await;
        w.send(&ToPc::Call { call, request: run_job(dir.path(), &format!("echo x >> {}", count.display()), true) }).await;
        assert_eq!(r.result().await, (call, Outcome::Failed { message: "Cancelled.".into() }));
        ping(&mut r, &mut w).await;
        assert!(!count.exists(), "the command never started");
    })
    .await;
}

#[tokio::test]
async fn call_recorded_before_job_starts() {
    local(async {
        let dir = pc_dir();
        let paths = paths_in(dir.path());
        drop(JobStore::open(&paths.remote_database()).unwrap());
        // A database that won't take the call.
        let db = rusqlite::Connection::open(paths.remote_database()).unwrap();
        db.execute_batch("CREATE TRIGGER no_calls BEFORE INSERT ON calls BEGIN SELECT RAISE(ABORT, 'the disk is full'); END;").unwrap();
        drop(db);
        let (paths, _service) = start_service(dir.path());
        let count = dir.path().join("count");
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let call = call_id();
        w.send(&ToPc::Call { call, request: run_job(dir.path(), &format!("echo x >> {}", count.display()), true) }).await;
        match r.result().await {
            (of, Outcome::Failed { message }) if of == call => assert!(message.contains("the disk is full"), "{message}"),
            other => panic!("{other:?}"),
        }
        ping(&mut r, &mut w).await;
        assert!(!count.exists(), "a job whose call couldn't be noted never starts");
    })
    .await;
}

#[tokio::test]
async fn a_service_killed_after_starting_a_job_reports_its_result() {
    local(async {
        let dir = pc_dir();
        let (paths, service) = start_service(dir.path());
        let laptop = Id::new();
        let call = call_id();
        let msg = ToPc::Call { call, request: run_job(dir.path(), "sleep 1; echo done", true) };
        let (r, mut w) = raw_client(&paths, laptop).await;
        w.send(&msg).await;
        running_pid(&paths).await;
        service.abort();
        let _ = service.await;
        drop((r, w));

        lock_released(&paths).await;
        let (paths, _service) = start_service(dir.path());
        let (mut r, mut w) = raw_client(&paths, laptop).await;
        w.send(&msg).await;
        match r.result().await {
            (of, Outcome::Done(Reply::JobFinished { job, tail })) if of == call => {
                assert!(matches!(job.status, JobStatus::EndedUnknown { .. }), "{job:?}");
                assert_eq!(tail.as_slice(), b"done\n");
            }
            other => panic!("{other:?}"),
        }
    })
    .await;
}

/// What the PC answers `thread`'s `PutSecret` of `value` with.
async fn put_secret(r: &mut FramedRead, w: &mut FramedWrite, thread: Id, value: &str) -> Outcome {
    let call = call_id();
    w.send(&ToPc::Call { call, request: Request::PutSecret { thread, value: Secret(value.into()) } }).await;
    let (got, outcome) = r.result().await;
    assert_eq!(got, call);
    outcome
}

/// The path of the file a `PutSecret` was answered with.
fn secret_path(outcome: Outcome) -> PathBuf {
    match outcome {
        Outcome::Done(Reply::SecretPath(path)) => PathBuf::from(path),
        other => panic!("not a secret's path: {other:?}"),
    }
}

fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[tokio::test]
async fn a_put_secret_is_written_in_the_pcs_runtime_dir() {
    local(async {
        let dir = pc_dir();
        let config = config_in(dir.path());
        let secrets = config.secrets.clone().expect("a test's service has a secrets folder");
        let paths = config.paths.clone();
        let _service = spawn_service(config);
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let path = secret_path(put_secret(&mut r, &mut w, Id::new(), "pa55 w0rd\n").await);
        assert_eq!(path.parent(), Some(secrets.as_path()));
        assert_eq!((mode(&secrets), mode(&path)), (0o700, 0o600));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "pa55 w0rd\n");
        // The value is in the file alone: not in the service's database, nor in what it keeps.
        drop((r, w));
        for entry in walk(dir.path()).into_iter().filter(|file| *file != path) {
            let bytes = std::fs::read(&entry).unwrap_or_default();
            assert!(!bytes.windows(9).any(|w| w == b"pa55 w0rd"), "the value is in {}", entry.display());
        }
    })
    .await;
}

/// Every file under `dir`.
fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files.extend(walk(&path));
        } else if path.is_file() {
            files.push(path);
        }
    }
    files
}

#[tokio::test]
async fn a_pc_without_a_runtime_dir_refuses_a_secret() {
    local(async {
        let dir = pc_dir();
        let mut config = config_in(dir.path());
        config.secrets = None;
        let paths = config.paths.clone();
        let _service = spawn_service(config);
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        match put_secret(&mut r, &mut w, Id::new(), "s3cret").await {
            Outcome::Failed { message } => assert!(message.contains("XDG_RUNTIME_DIR"), "{message}"),
            other => panic!("{other:?}"),
        }
    })
    .await;
}

#[tokio::test]
async fn drop_secrets_removes_a_threads_files() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let (one, two) = (Id::new(), Id::new());
        let first = secret_path(put_secret(&mut r, &mut w, one, "a").await);
        let second = secret_path(put_secret(&mut r, &mut w, one, "b").await);
        let other = secret_path(put_secret(&mut r, &mut w, two, "c").await);
        let call = call_id();
        w.send(&ToPc::Call { call, request: Request::DropSecrets { thread: one } }).await;
        assert_eq!(r.result().await, (call, Outcome::Done(Reply::Done)));
        assert!(!first.exists() && !second.exists());
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "c");
        // Again, or for a thread that has none: nothing to do.
        for thread in [one, Id::new()] {
            let call = call_id();
            w.send(&ToPc::Call { call, request: Request::DropSecrets { thread } }).await;
            assert_eq!(r.result().await, (call, Outcome::Done(Reply::Done)));
        }
        assert!(other.exists());
    })
    .await;
}

#[tokio::test]
async fn the_service_removes_its_secrets_when_it_exits() {
    local(async {
        let dir = pc_dir();
        let mut config = config_in(dir.path());
        config.idle_quit = Duration::from_millis(300);
        let paths = config.paths.clone();
        let service = spawn_service(config);
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let path = secret_path(put_secret(&mut r, &mut w, Id::new(), "s3cret").await);
        // Another's file beside it, as a Kapelle running on the PC itself would write: not this service's.
        let beside = path.with_file_name("not-the-services");
        std::fs::write(&beside, "theirs").unwrap();
        drop((r, w));
        let quit = timeout(Duration::from_secs(5), service).await.expect("the service quits for idleness");
        assert!(quit.unwrap().is_ok());
        assert!(!path.exists());
        assert!(beside.exists());
    })
    .await;
}
