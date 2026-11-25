//! The PC side's service, spoken to frame by frame over its socket.

mod remote_common;

use std::future::Future;
use std::path::Path;
use std::time::Duration;

use kapelle_core::model::Id;
use kapelle_core::remote::wire::{Hello, JobStatus, Outcome, Reply, Request, ToLaptop, ToPc};
use kapelle_core::remote::server::{ServeError, serve};
use remote_common::*;
use tokio::task::LocalSet;
use tokio::time::{sleep, timeout};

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
        let dir = tempfile::tempdir().unwrap();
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
async fn another_protocol_is_answered_then_closed() {
    local(async {
        let dir = tempfile::tempdir().unwrap();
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
        let dir = tempfile::tempdir().unwrap();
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
        let dir = tempfile::tempdir().unwrap();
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
        let dir = tempfile::tempdir().unwrap();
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
        let dir = tempfile::tempdir().unwrap();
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
        let dir = tempfile::tempdir().unwrap();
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
        let dir = tempfile::tempdir().unwrap();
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
        let dir = tempfile::tempdir().unwrap();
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
        let dir = tempfile::tempdir().unwrap();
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
        let dir = tempfile::tempdir().unwrap();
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
async fn watching_from_an_offset() {
    local(async {
        let dir = tempfile::tempdir().unwrap();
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
        let dir = tempfile::tempdir().unwrap();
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
        let dir = tempfile::tempdir().unwrap();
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
        let dir = tempfile::tempdir().unwrap();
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
        let dir = tempfile::tempdir().unwrap();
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

#[tokio::test]
async fn status_describes_the_machine() {
    local(async {
        let dir = tempfile::tempdir().unwrap();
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
async fn only_one_service_per_profile() {
    local(async {
        let dir = tempfile::tempdir().unwrap();
        let (paths, _service) = start_service(dir.path());
        let _client = raw_client(&paths, Id::new()).await;
        assert!(matches!(serve(config_in(dir.path())).await, Err(ServeError::AlreadyRunning)));
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn idles_out_after_thirty_minutes() {
    local(async {
        let dir = tempfile::tempdir().unwrap();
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
        let dir = tempfile::tempdir().unwrap();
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
