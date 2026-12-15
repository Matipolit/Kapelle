//! The laptop's link to the PC's service: calls that wait across lost connections, output that
//! resumes where it was, reconnects that back off, and PCs it refuses.

use crate::machine_common;

use std::future::Future;
use std::io;
use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use kapelle_core::model::Id;
use kapelle_core::machine::{MAX_FRAME, PROTOCOL_VERSION};
use kapelle_core::machine::wire::describe::decode_stream;
use kapelle_core::machine::link::{Dial, LinkConfig, LinkEvent, SshDial, Streams, spawn_link};
use kapelle_core::machine::server::store::JobStore;
use kapelle_core::machine::wire::{Decoded, Hello, Outcome, Reply, Request, ToLaptop, ToPc, decode};
use kapelle_core::machine::job::{JobInfo, JobStatus};
use kapelle_core::secrets::Secret;
use machine_common::*;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::UnixStream;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::LocalSet;
use tokio::time::{Instant, sleep, timeout, timeout_at};

async fn local<F: Future>(body: F) -> F::Output {
    LocalSet::new().run_until(body).await
}

fn run_job(dir: &Path, command: &str, foreground: bool) -> Request {
    Request::RunJob { dir: dir.to_str().unwrap().to_owned(), command: command.to_owned(), label: "test".into(), thread: None, foreground }
}

/// The next event within 5 s.
async fn event(events: &mut UnboundedReceiver<LinkEvent>) -> LinkEvent {
    timeout(Duration::from_secs(5), events.recv()).await.expect("an event in time").expect("the link is running")
}

/// Events until one `want` accepts, which is returned.
async fn event_where(events: &mut UnboundedReceiver<LinkEvent>, want: impl Fn(&LinkEvent) -> bool) -> LinkEvent {
    loop {
        let event = event(events).await;
        if want(&event) {
            return event;
        }
    }
}

fn connected(event: &LinkEvent) -> bool {
    matches!(event, LinkEvent::Connected { .. })
}

fn disconnected(event: &LinkEvent) -> bool {
    matches!(event, LinkEvent::Disconnected { .. })
}

/// A PC played by the test: each dial hands the test the PC's end of a new connection, after the
/// first `failing` dials fail. It notes when it was dialed.
struct FakePc {
    ends: UnboundedSender<UnixStream>,
    failing: AtomicUsize,
    dials: Mutex<Vec<Instant>>,
}

impl FakePc {
    fn new() -> (Arc<FakePc>, UnboundedReceiver<UnixStream>) {
        FakePc::failing(0)
    }

    fn failing(dials: usize) -> (Arc<FakePc>, UnboundedReceiver<UnixStream>) {
        let (ends, receiver) = unbounded_channel();
        (Arc::new(FakePc { ends, failing: AtomicUsize::new(dials), dials: Mutex::default() }), receiver)
    }

    /// When it was dialed, in seconds since `start`.
    fn dialed(&self, start: Instant) -> Vec<u64> {
        self.dials.lock().unwrap().iter().map(|at| (*at - start).as_secs()).collect()
    }
}

impl Dial for FakePc {
    fn dial(&self) -> Pin<Box<dyn Future<Output = io::Result<Streams>> + Send>> {
        self.dials.lock().unwrap().push(Instant::now());
        let fail = self.failing.try_update(Ordering::SeqCst, Ordering::SeqCst, |left| left.checked_sub(1)).is_ok();
        let ends = self.ends.clone();
        Box::pin(async move {
            if fail {
                return Err(io::Error::other("ssh: connect to host rtx port 22: Connection refused"));
            }
            let (laptop, pc) = UnixStream::pair()?;
            let _ = ends.send(pc);
            let (read, write) = laptop.into_split();
            Ok((Box::new(read) as Box<dyn AsyncRead + Unpin + Send>, Box::new(write) as Box<dyn AsyncWrite + Unpin + Send>))
        })
    }
}

/// The PC's end of the link's next connection, once the link's hello is read and `ours` is answered.
async fn answer(ends: &mut UnboundedReceiver<UnixStream>, ours: Hello) -> (FramedRead, FramedWrite) {
    let end = timeout(Duration::from_secs(5), ends.recv()).await.expect("a dial in time").expect("the link dials");
    let (mut r, mut w) = framed(end);
    let theirs = r.recv_hello().await;
    assert_eq!(theirs.protocol, PROTOCOL_VERSION);
    w.send_hello(&ours).await;
    (r, w)
}

fn pc_hello() -> Hello {
    Hello { machine: MACHINE, kapelle: "0.1.0".into(), protocol: PROTOCOL_VERSION }
}

#[test]
fn ssh_args_are_exactly_these() {
    let dial = SshDial::new("ssh", "rtx", "default").unwrap();
    let want = ["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=15", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=2", "rtx", "kapelle", "--serve", "--profile", "default"];
    assert_eq!(dial.args(), want);
}

#[test]
fn nothing_the_pcs_shell_would_read_as_more_than_a_word_reaches_ssh() {
    // ssh joins what the PC runs into one line for the PC's shell, so the profile must be one plain word.
    for profile in ["work; rm -rf ~", "a b", "$(id)", "x`id`", "it's", "", "é", "a/b"] {
        let err = SshDial::new("ssh", "rtx", profile).err().unwrap_or_else(|| panic!("{profile:?} was let through"));
        assert!(err.contains("profile"), "{err}");
    }
    // A destination starting with `-` would be one of ssh's options.
    for destination in ["-oProxyCommand=touch /tmp/x", "-v", ""] {
        let err = SshDial::new("ssh", destination, "work").err().unwrap_or_else(|| panic!("{destination:?} was let through"));
        assert!(err.contains("destination"), "{err}");
    }
    for profile in ["default", "work-2", "A_b"] {
        assert!(SshDial::new("ssh", "me@rtx.local", profile).is_ok(), "{profile}");
    }
}

#[tokio::test]
async fn ssh_says_why_it_could_not_connect() {
    let (sender, mut events) = unbounded_channel();
    let missing = SshDial::new("kapelle-test-no-such-ssh", "rtx", "default").unwrap();
    let _link = spawn_link(LinkConfig::new("PC", Id::new(), None), Arc::new(missing), sender);
    assert_eq!(event(&mut events).await, LinkEvent::Disconnected { reason: "Kapelle looked for `kapelle-test-no-such-ssh` on PATH and didn't find it.".into() });
    // `sh` takes ssh's arguments for its own and says on stderr that `-T` isn't one.
    let (sender, mut events) = unbounded_channel();
    let wrong = SshDial::new("sh", "rtx", "default").unwrap();
    let _link = spawn_link(LinkConfig::new("PC", Id::new(), None), Arc::new(wrong), sender);
    match event(&mut events).await {
        LinkEvent::Disconnected { reason } => assert!(reason.contains("-T") && !reason.contains('\n'), "{reason}"),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_call_gets_its_result() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let (sender, mut events) = unbounded_channel();
        let link = spawn_link(LinkConfig::new("PC", Id::new(), None), Cut::new(&paths), sender);
        let (_, result) = link.call(Request::Ping);
        assert_eq!(event(&mut events).await, LinkEvent::Connected { machine: MACHINE, kapelle: env!("CARGO_PKG_VERSION").into() });
        let outcome = timeout(Duration::from_secs(5), result).await.expect("a result in time").expect("an outcome");
        assert_eq!(outcome, Outcome::Done(Reply::Pong));
    })
    .await;
}

#[tokio::test]
async fn a_call_waits_across_a_cut() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let cut = Cut::new(&paths);
        let (sender, mut events) = unbounded_channel();
        let link = spawn_link(LinkConfig::new("PC", Id::new(), None), cut.clone(), sender);
        event_where(&mut events, connected).await;
        let count = dir.path().join("count");
        let started = Instant::now();
        let (_, result) = link.call(run_job(dir.path(), &format!("echo x >> {}; sleep 1; echo ok", count.display()), true));
        sleep(Duration::from_millis(100)).await;
        cut.cut();
        event_where(&mut events, disconnected).await;
        let outcome = timeout_at(started + Duration::from_secs(3), result).await.expect("a result within 3 s").expect("an outcome");
        match outcome {
            Outcome::Done(Reply::JobFinished { job, tail }) => {
                assert!(matches!(job.status, JobStatus::Exited { code: 0, .. }), "{job:?}");
                assert_eq!(tail.as_slice(), b"ok\n");
            }
            other => panic!("{other:?}"),
        }
        event_where(&mut events, connected).await;
        assert_eq!(cut.dials(), 2);
        assert_eq!(std::fs::read_to_string(&count).unwrap(), "x\n", "the job ran once");
    })
    .await;
}

#[tokio::test]
async fn a_call_cut_off_as_it_is_sent_runs_once() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let cut = Cut::new(&paths);
        let (sender, mut events) = unbounded_channel();
        let link = spawn_link(LinkConfig::new("PC", Id::new(), None), cut.clone(), sender);
        event_where(&mut events, connected).await;
        let count = dir.path().join("count");
        // The cut comes before the link has written the call; whether the call reaches the PC on that
        // connection is up to which of the pump's branches runs first.
        let (_, result) = link.call(run_job(dir.path(), &format!("echo x >> {}; echo ok", count.display()), true));
        cut.cut();
        event_where(&mut events, disconnected).await;
        link.reconnect_now();
        match timeout(Duration::from_secs(3), result).await.expect("a result in time").expect("an outcome") {
            Outcome::Done(Reply::JobFinished { tail, .. }) => assert_eq!(tail.as_slice(), b"ok\n"),
            other => panic!("{other:?}"),
        }
        assert_eq!(std::fs::read_to_string(&count).unwrap(), "x\n", "the job ran once");
    })
    .await;
}

#[tokio::test]
async fn a_call_made_while_disconnected_is_sent_on_reconnect() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let cut = Cut::new(&paths);
        let (sender, mut events) = unbounded_channel();
        let link = spawn_link(LinkConfig::new("PC", Id::new(), None), cut.clone(), sender);
        event_where(&mut events, connected).await;
        cut.cut();
        event_where(&mut events, disconnected).await;
        let (_, result) = link.call(Request::Ping);
        link.reconnect_now();
        // Sooner than the first wait before a reconnect, a second.
        let outcome = timeout(Duration::from_millis(900), result).await.expect("a result before the backoff would have redialed").expect("an outcome");
        assert_eq!(outcome, Outcome::Done(Reply::Pong));
        assert_eq!(cut.dials(), 2);
    })
    .await;
}

#[tokio::test]
async fn output_resumes_from_where_it_was() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let cut = Cut::new(&paths);
        let (sender, mut events) = unbounded_channel();
        let link = spawn_link(LinkConfig::new("PC", Id::new(), None), cut.clone(), sender);
        let (_, result) = link.call(run_job(dir.path(), "for i in $(seq 1 200); do echo $i; sleep 0.005; done", false));
        let job = match timeout(Duration::from_secs(5), result).await.expect("a result in time").expect("an outcome") {
            Outcome::Done(Reply::JobStarted { job }) => job,
            other => panic!("{other:?}"),
        };
        link.watch(job, 0);
        let mut got = Vec::new();
        let mut was_cut = false;
        loop {
            match event(&mut events).await {
                LinkEvent::Output { job: of, from, bytes } => {
                    assert_eq!(of, job);
                    assert_eq!(from, got.len() as u64, "each byte once, in order");
                    got.extend(bytes);
                    if !was_cut && got.len() >= 100 {
                        was_cut = true;
                        cut.cut();
                    }
                }
                LinkEvent::Disconnected { .. } => link.reconnect_now(),
                LinkEvent::JobEnded { job: info } if info.id == job => break,
                _ => {}
            }
        }
        let want: String = (1..=200).map(|i| format!("{i}\n")).collect();
        assert!(was_cut, "the job ended before the cut");
        assert_eq!(String::from_utf8(got).unwrap(), want);
        assert_eq!(cut.dials(), 2);
    })
    .await;
}

/// A PC that can't be reached; it notes when it was tried.
#[derive(Default)]
struct Unreachable {
    dials: Mutex<Vec<Instant>>,
}

impl Dial for Unreachable {
    fn dial(&self) -> Pin<Box<dyn Future<Output = io::Result<Streams>> + Send>> {
        self.dials.lock().unwrap().push(Instant::now());
        Box::pin(async { Err(io::Error::other("ssh: connect to host rtx port 22: No route to host")) })
    }
}

#[tokio::test(start_paused = true)]
async fn backoff_is_capped_at_a_minute() {
    let unreachable = Arc::new(Unreachable::default());
    let (sender, mut events) = unbounded_channel();
    let start = Instant::now();
    let _link = spawn_link(LinkConfig::new("PC", Id::new(), None), unreachable.clone(), sender);
    sleep(Duration::from_secs(184)).await;
    let dials: Vec<u64> = unreachable.dials.lock().unwrap().iter().map(|at| (*at - start).as_secs()).collect();
    assert_eq!(dials, [0, 1, 3, 7, 15, 31, 63, 123, 183]);
    assert_eq!(events.recv().await, Some(LinkEvent::Disconnected { reason: "ssh: connect to host rtx port 22: No route to host".into() }));
}

#[tokio::test(start_paused = true)]
async fn backoff_starts_over_after_a_healthy_minute() {
    let (pc, mut ends) = FakePc::new();
    let (sender, mut events) = unbounded_channel();
    let start = Instant::now();
    let _link = spawn_link(LinkConfig::new("PC", Id::new(), None), pc.clone(), sender);
    // A hello alone isn't enough: connections that break at once still back off.
    for _ in 0..3 {
        let (r, w) = answer(&mut ends, pc_hello()).await;
        event_where(&mut events, connected).await;
        drop((r, w));
        event_where(&mut events, disconnected).await;
    }
    let (r, w) = answer(&mut ends, pc_hello()).await;
    event_where(&mut events, connected).await;
    sleep(Duration::from_secs(60)).await;
    drop((r, w));
    event_where(&mut events, disconnected).await;
    let _pc_end = answer(&mut ends, pc_hello()).await;
    assert_eq!(pc.dialed(start), [0, 1, 3, 7, 68]);
}

#[tokio::test(start_paused = true)]
async fn a_dial_that_never_says_hello_is_given_up() {
    let (pc, mut ends) = FakePc::new();
    let (sender, mut events) = unbounded_channel();
    let mut config = LinkConfig::new("PC", Id::new(), None);
    config.hello_wait = Duration::from_millis(200);
    let _link = spawn_link(config, pc.clone(), sender);
    // The PC takes the connection and says nothing.
    let _silent = timeout(Duration::from_secs(5), ends.recv()).await.expect("a dial in time").expect("the link dials");
    assert_eq!(event(&mut events).await, LinkEvent::Disconnected { reason: "PC didn't say hello in time.".into() });
    let _pc_end = answer(&mut ends, pc_hello()).await;
    event_where(&mut events, connected).await;
    let start = pc.dials.lock().unwrap()[0];
    assert_eq!(pc.dials.lock().unwrap().iter().map(|at| (*at - start).as_millis()).collect::<Vec<_>>(), [0, 1200]);
}

#[tokio::test(start_paused = true)]
async fn another_protocol_is_refused_with_the_copy() {
    let (pc, mut ends) = FakePc::new();
    let (sender, mut events) = unbounded_channel();
    let mut config = LinkConfig::new("PC", Id::new(), None);
    config.kapelle = "0.1.0".into();
    let link = spawn_link(config, pc, sender);
    let newer = Hello { machine: MACHINE, kapelle: "9.9.9".into(), protocol: 2 };
    let (_r, _w) = answer(&mut ends, newer.clone()).await;
    let refused = LinkEvent::Refused { message: "The Kapelle on PC is 9.9.9, this one is 0.1.0; update the older one.".into(), answered: None };
    assert_eq!(event(&mut events).await, refused);
    sleep(Duration::from_secs(600)).await;
    assert!(ends.try_recv().is_err(), "no retry by itself");
    link.reconnect_now();
    let (_r, _w) = answer(&mut ends, newer).await;
    assert_eq!(event(&mut events).await, refused);
}

#[tokio::test]
async fn another_machine_is_refused_and_told_nothing() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let cut = Cut::new(&paths);
        let (sender, mut events) = unbounded_channel();
        let link = spawn_link(LinkConfig::new("PC", Id::new(), Some(Id::new())), cut.clone(), sender);
        let (call, _result) = link.call(Request::Ping);
        let message = "PC answered as a different computer than before, so Kapelle won't send it anything. If it is the same PC with its Kapelle set up again, choose Use this computer for it in Settings → Machines.";
        // With the id of the computer that answered.
        assert_eq!(event(&mut events).await, LinkEvent::Refused { message: message.into(), answered: Some(MACHINE) });
        sleep(Duration::from_millis(200)).await;
        let store = JobStore::open(&paths.remote_database()).unwrap();
        assert!(store.call(call).is_none(), "the call never reached the PC");
        assert!(store.unacked_results().is_empty());
        assert_eq!(cut.dials(), 1);
        assert!(events.try_recv().is_err(), "{:?}", events.try_recv());
    })
    .await;
}

#[tokio::test]
async fn a_link_refuses_another_computer_than_the_one_it_first_reached() {
    let (pc, mut ends) = FakePc::new();
    let (sender, mut events) = unbounded_channel();
    let link = spawn_link(LinkConfig::new("PC", Id::new(), None), pc, sender);
    let (r, w) = answer(&mut ends, pc_hello()).await;
    assert_eq!(event(&mut events).await, LinkEvent::Connected { machine: MACHINE, kapelle: "0.1.0".into() });
    drop((r, w));
    event_where(&mut events, disconnected).await;
    let (_call, _result) = link.call(Request::Ping);
    link.reconnect_now();
    let other = Hello { machine: Id::new(), ..pc_hello() };
    let (mut r, _w) = answer(&mut ends, other.clone()).await;
    let message = "PC answered as a different computer than before, so Kapelle won't send it anything. If it is the same PC with its Kapelle set up again, choose Use this computer for it in Settings → Machines.";
    assert_eq!(event(&mut events).await, LinkEvent::Refused { message: message.into(), answered: Some(other.machine) });
    assert_eq!(r.laptop_says().await, None, "nothing sent; the connection is closed");
}

#[tokio::test]
async fn a_failed_call_is_answered_at_once_and_never_sent_again() {
    let (pc, mut ends) = FakePc::new();
    let (sender, mut events) = unbounded_channel();
    let link = spawn_link(LinkConfig::new("PC", Id::new(), None), pc, sender);
    let (mut r, w) = answer(&mut ends, pc_hello()).await;
    let (sent, sent_result) = link.call(Request::Ping);
    assert_eq!(r.laptop_says().await, Some(ToPc::Call { call: sent, request: Request::Ping }));
    drop((r, w));
    event_where(&mut events, disconnected).await;
    let (unsent, unsent_result) = link.call(Request::Ping);
    let failed = Outcome::Failed { message: "Refused.".into() };
    link.fail(sent, "Refused.".into());
    link.fail(unsent, "Refused.".into());
    assert_eq!(sent_result.await.unwrap(), failed);
    assert_eq!(unsent_result.await.unwrap(), failed);
    // Neither is sent after the next hello; the result of the one the PC had is taken and acked.
    link.reconnect_now();
    let (mut r, mut w) = answer(&mut ends, pc_hello()).await;
    w.reply(&ToLaptop::Result { call: sent, outcome: Outcome::Done(Reply::Pong) }).await;
    assert_eq!(r.laptop_says().await, Some(ToPc::Ack { calls: vec![sent] }));
}

#[tokio::test]
async fn results_are_taken_once_and_only_ours_are_acked() {
    let (pc, mut ends) = FakePc::new();
    let (sender, mut events) = unbounded_channel();
    let link = spawn_link(LinkConfig::new("PC", Id::new(), None), pc, sender);
    let (mut r, mut w) = answer(&mut ends, pc_hello()).await;
    let (call, result) = link.call(Request::Ping);
    assert_eq!(r.laptop_says().await, Some(ToPc::Call { call, request: Request::Ping }));
    w.reply(&ToLaptop::Result { call, outcome: Outcome::Done(Reply::Pong) }).await;
    assert_eq!(result.await.unwrap(), Outcome::Done(Reply::Pong));
    assert_eq!(r.laptop_says().await, Some(ToPc::Ack { calls: vec![call] }));
    // The connection drops; the PC didn't get the Ack, so it sends the result again after hello.
    drop((r, w));
    event_where(&mut events, disconnected).await;
    link.reconnect_now();
    let (mut r, mut w) = answer(&mut ends, pc_hello()).await;
    w.reply(&ToLaptop::Result { call, outcome: Outcome::Done(Reply::Pong) }).await;
    assert_eq!(r.laptop_says().await, Some(ToPc::Ack { calls: vec![call] }), "acked again, and the call wasn't sent again");
    // Another laptop's result, held since before the PC's service restarted, is left for it.
    let theirs = Id::new();
    w.reply(&ToLaptop::Result { call: theirs, outcome: Outcome::Done(Reply::Pong) }).await;
    assert!(timeout(Duration::from_millis(200), r.laptop_says()).await.is_err(), "not acked");
}

#[tokio::test]
async fn a_result_this_build_cannot_read_fails_its_call_and_is_acked() {
    let (pc, mut ends) = FakePc::new();
    let (sender, _events) = unbounded_channel();
    let link = spawn_link(LinkConfig::new("PC", Id::new(), None), pc, sender);
    let (mut r, mut w) = answer(&mut ends, pc_hello()).await;
    let (call, result) = link.call(Request::Ping);
    assert_eq!(r.laptop_says().await, Some(ToPc::Call { call, request: Request::Ping }));
    // ToLaptop::Result { call, outcome: Outcome::Done(<a reply numbered 99>) }, from a newer PC.
    let mut body = vec![0x82, 0x00, 0x82, 0x50];
    body.extend_from_slice(call.0.as_bytes());
    body.extend_from_slice(&[0x82, 0x00, 0x81, 0x82, 0x18, 99, 0x80]);
    assert_eq!(decode::<ToLaptop>(&body).unwrap(), Decoded::Skipped, "the frame is one this build skips");
    w.send_frame(&body).await;
    match timeout(Duration::from_secs(5), result).await.expect("an outcome in time").expect("an outcome") {
        Outcome::Failed { message } => assert!(message.contains("newer") && message.contains("update"), "{message}"),
        other => panic!("not a failure: {other:?}"),
    }
    assert_eq!(r.laptop_says().await, Some(ToPc::Ack { calls: vec![call] }));
    // A skipped frame that isn't a result changes nothing.
    w.send_frame(&[0x82, 0x18, 99, 0x80]).await;
    let (ping, pong) = link.call(Request::Ping);
    assert_eq!(r.laptop_says().await, Some(ToPc::Call { call: ping, request: Request::Ping }));
    w.reply(&ToLaptop::Result { call: ping, outcome: Outcome::Done(Reply::Pong) }).await;
    assert_eq!(timeout(Duration::from_secs(5), pong).await.unwrap().unwrap(), Outcome::Done(Reply::Pong));
}

#[tokio::test]
async fn output_is_passed_on_once_and_watched_again_from_where_it_was() {
    let (pc, mut ends) = FakePc::new();
    let (sender, mut events) = unbounded_channel();
    let link = spawn_link(LinkConfig::new("PC", Id::new(), None), pc, sender);
    let (mut r, mut w) = answer(&mut ends, pc_hello()).await;
    event_where(&mut events, connected).await;
    let job = Id::new();
    link.watch(job, 0);
    assert_eq!(r.laptop_says().await, Some(ToPc::Watch { job, from: 0 }));
    // Pieces that overlap what came before, as after a reconnect the PC hadn't noticed.
    for (from, bytes) in [(0, "hello"), (3, "lo wo"), (0, "he"), (8, "rld")] {
        w.reply(&ToLaptop::Output { job, from, bytes: bytes.as_bytes().to_vec().into() }).await;
    }
    let mut pieces = Vec::new();
    while pieces.len() < 3 {
        if let LinkEvent::Output { job: of, from, bytes } = event(&mut events).await {
            assert_eq!(of, job);
            pieces.push((from, String::from_utf8(bytes).unwrap()));
        }
    }
    assert_eq!(pieces, [(0, "hello".to_owned()), (5, " wo".to_owned()), (8, "rld".to_owned())]);
    drop((r, w));
    event_where(&mut events, disconnected).await;
    link.reconnect_now();
    let (mut r, mut w) = answer(&mut ends, pc_hello()).await;
    assert_eq!(r.laptop_says().await, Some(ToPc::Watch { job, from: 11 }));
    let info = JobInfo { id: job, dir: "/work".into(), command: "make".into(), label: "build".into(), thread: None, started_at: 1, status: JobStatus::Exited { code: 0, ended_at: 2 }, output_bytes: 11, foreground: false, cwd: None };
    w.reply(&ToLaptop::JobEnded { job: info.clone() }).await;
    assert_eq!(event_where(&mut events, |e| matches!(e, LinkEvent::JobEnded { .. })).await, LinkEvent::JobEnded { job: info });
    // All of its output came, so it isn't watched again.
    drop((r, w));
    event_where(&mut events, disconnected).await;
    link.reconnect_now();
    let (mut r, _w) = answer(&mut ends, pc_hello()).await;
    assert!(timeout(Duration::from_millis(200), r.laptop_says()).await.is_err(), "no watch sent");
}

const DAY_MS: i64 = 86_400_000;

/// A link with a clock the test moves, keeping results for one day, and the PC's first connection.
async fn link_with_clock() -> (kapelle_core::machine::link::LinkHandle, Arc<TestClock>, UnboundedReceiver<UnixStream>, UnboundedReceiver<LinkEvent>, (FramedRead, FramedWrite)) {
    let (pc, mut ends) = FakePc::new();
    let (sender, events) = unbounded_channel();
    let clock = TestClock::at(1_000_000);
    let mut config = LinkConfig::new("PC", Id::new(), None);
    config.clock = clock.clone();
    config.keep_days = 1;
    let link = spawn_link(config, pc, sender);
    let first = answer(&mut ends, pc_hello()).await;
    (link, clock, ends, events, first)
}

#[tokio::test]
async fn link_always_resends() {
    let (link, clock, mut ends, mut events, (mut r, w)) = link_with_clock().await;
    let request = run_job(Path::new("/work"), "make", true);
    let (call, result) = link.call(request.clone());
    assert_eq!(r.laptop_says().await, Some(ToPc::Call { call, request: request.clone() }));
    drop((r, w));
    event_where(&mut events, disconnected).await;
    // Away far longer than the PC keeps results: the PC still knows the call, so it is sent again.
    clock.advance(2 * DAY_MS);
    link.reconnect_now();
    let (mut r, mut w) = answer(&mut ends, pc_hello()).await;
    assert_eq!(r.laptop_says().await, Some(ToPc::Call { call, request }));
    w.reply(&ToLaptop::Result { call, outcome: Outcome::Expired }).await;
    let outcome = timeout(Duration::from_secs(5), result).await.expect("a result in time").expect("an outcome");
    assert_eq!(outcome, Outcome::Failed { message: "The PC no longer has this result (kept 7 days).".into() });
    assert_eq!(r.laptop_says().await, Some(ToPc::Ack { calls: vec![call] }));
}

#[tokio::test]
async fn a_call_waiting_while_the_link_was_away_longer_than_the_pc_remembers_calls_is_given_up() {
    let (link, clock, mut ends, mut events, (mut r, w)) = link_with_clock().await;
    let request = run_job(Path::new("/work"), "make", true);
    let (call, result) = link.call(request.clone());
    assert_eq!(r.laptop_says().await, Some(ToPc::Call { call, request }));
    drop((r, w));
    event_where(&mut events, disconnected).await;
    // Longer than the PC remembers a call: sent again, it could run again.
    clock.advance(31 * DAY_MS);
    // The PC never saw this one, so sending it is safe.
    let (later, _later_result) = link.call(Request::Ping);
    link.reconnect_now();
    let (mut r, _w) = answer(&mut ends, pc_hello()).await;
    let outcome = timeout(Duration::from_secs(5), result).await.expect("a result in time").expect("an outcome");
    assert_eq!(outcome, Outcome::Failed { message: "The PC no longer has this result (kept 7 days).".into() });
    assert_eq!(r.laptop_says().await, Some(ToPc::Call { call: later, request: Request::Ping }));
    assert!(timeout(Duration::from_millis(200), r.laptop_says()).await.is_err(), "the given-up call isn't sent again");
}

#[tokio::test]
async fn a_request_too_large_to_send_fails_its_call() {
    let (pc, mut ends) = FakePc::new();
    let (sender, _events) = unbounded_channel();
    let link = spawn_link(LinkConfig::new("PC", Id::new(), None), pc, sender);
    let (mut r, mut w) = answer(&mut ends, pc_hello()).await;
    let (_, result) = link.call(run_job(Path::new("/work"), &"x".repeat(MAX_FRAME), true));
    let outcome = timeout(Duration::from_secs(5), result).await.expect("a result in time").expect("an outcome");
    assert_eq!(outcome, Outcome::Failed { message: "The request was too large to send.".into() });
    // The link still works, and the large call was never sent.
    let (ping, pong) = link.call(Request::Ping);
    assert_eq!(r.laptop_says().await, Some(ToPc::Call { call: ping, request: Request::Ping }));
    w.reply(&ToLaptop::Result { call: ping, outcome: Outcome::Done(Reply::Pong) }).await;
    assert_eq!(timeout(Duration::from_secs(5), pong).await.unwrap().unwrap(), Outcome::Done(Reply::Pong));
}

#[tokio::test]
async fn a_call_waiting_long_while_connected_is_sent_again_after_a_short_drop() {
    let (link, clock, mut ends, mut events, (mut r, w)) = link_with_clock().await;
    let request = run_job(Path::new("/work"), "make", true);
    let (call, mut result) = link.call(request.clone());
    assert_eq!(r.laptop_says().await, Some(ToPc::Call { call, request: request.clone() }));
    // A long job: its result doesn't exist yet, so the PC can't have forgotten it.
    clock.advance(2 * DAY_MS);
    drop((r, w));
    event_where(&mut events, disconnected).await;
    clock.advance(60_000);
    link.reconnect_now();
    let (mut r, _w) = answer(&mut ends, pc_hello()).await;
    assert_eq!(r.laptop_says().await, Some(ToPc::Call { call, request }));
    assert!(result.try_recv().is_err(), "still waiting");
}

#[tokio::test]
async fn cancel_stops_a_foreground_call() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let (sender, mut events) = unbounded_channel();
        let link = spawn_link(LinkConfig::new("PC", Id::new(), None), Cut::new(&paths), sender);
        event_where(&mut events, connected).await;
        let (call, result) = link.call(run_job(dir.path(), "sleep 100", true));
        running_pid(&paths).await;
        link.cancel(call);
        match timeout(Duration::from_secs(5), result).await.expect("a result in time").expect("an outcome") {
            Outcome::Done(Reply::JobFinished { job, .. }) => assert!(matches!(job.status, JobStatus::Killed { signal: 15, .. }), "{job:?}"),
            other => panic!("{other:?}"),
        }
    })
    .await;
}

#[tokio::test]
async fn traffic_is_captured_for_decode() {
    local(async {
        let dir = pc_dir();
        let captures = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let mut config = LinkConfig::new("PC", Id::new(), None);
        config.capture = Some(captures.path().to_owned());
        let (sender, _events) = unbounded_channel();
        let link = spawn_link(config, Cut::new(&paths), sender);
        let (_, result) = link.call(Request::Ping);
        timeout(Duration::from_secs(5), result).await.expect("a result in time").expect("an outcome");
        let mut names: Vec<String> = std::fs::read_dir(captures.path()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names[0].starts_with("PC-") && names[0].ends_with(".in") && names[1].ends_with(".out"), "{names:?}");
        for name in &names {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(captures.path().join(name)).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "{name} holds what went over the link, for its owner alone");
        }
        let lines = |name: &str| decode_stream(&std::fs::read(captures.path().join(name)).unwrap());
        let incoming = lines(&names[0]);
        assert!(incoming[0].starts_with("Hello"), "{incoming:?}");
        assert!(incoming[1].contains("Pong"), "{incoming:?}");
        let out = lines(&names[1]);
        assert!(out[0].starts_with("Hello"), "{out:?}");
        assert!(out[1].contains("Ping"), "{out:?}");
    })
    .await;
}

#[tokio::test]
async fn reconfigure_redials_and_keeps_calls() {
    local(async {
        let dir = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let (old, new) = (Cut::new(&paths), Cut::new(&paths));
        let (sender, mut events) = unbounded_channel();
        let link = spawn_link(LinkConfig::new("PC", Id::new(), None), old.clone(), sender);
        event_where(&mut events, connected).await;
        let count = dir.path().join("count");
        let (_, result) = link.call(run_job(dir.path(), &format!("echo x >> {}; sleep 1; echo ok", count.display()), true));
        sleep(Duration::from_millis(100)).await;
        // Renamed alone: the connection stays.
        link.reconfigure("Box".into(), None, false);
        link.call(Request::Ping);
        // Reached another way: dialed at once, and the call goes on there.
        link.reconfigure("Box".into(), Some(new.clone()), false);
        event_where(&mut events, connected).await;
        match timeout(Duration::from_secs(3), result).await.expect("a result in time").expect("an outcome") {
            Outcome::Done(Reply::JobFinished { tail, .. }) => assert_eq!(tail.as_slice(), b"ok\n"),
            other => panic!("{other:?}"),
        }
        assert_eq!((old.dials(), new.dials()), (1, 1));
        assert_eq!(std::fs::read_to_string(&count).unwrap(), "x\n", "the job ran once");
        // By its new name.
        new.cut();
        assert_eq!(event_where(&mut events, disconnected).await, LinkEvent::Disconnected { reason: "The connection to Box ended.".into() });
    })
    .await;
}

#[tokio::test]
async fn reconfigure_dials_a_refused_link_at_once() {
    local(async {
        let (one, two) = (pc_dir(), pc_dir());
        let (paths, _service) = start_service(one.path());
        let mut other = config_in(two.path());
        other.machine = Id::new();
        let other_paths = other.paths.clone();
        let _other = spawn_service(other);
        let (sender, mut events) = unbounded_channel();
        let link = spawn_link(LinkConfig::new("PC", Id::new(), Some(MACHINE)), Cut::new(&other_paths), sender);
        assert!(matches!(event(&mut events).await, LinkEvent::Refused { .. }));
        let (_, result) = link.call(Request::Ping);
        link.reconfigure("PC".into(), Some(Cut::new(&paths)), false);
        assert_eq!(event(&mut events).await, LinkEvent::Connected { machine: MACHINE, kapelle: env!("CARGO_PKG_VERSION").into() });
        assert_eq!(timeout(Duration::from_secs(3), result).await.expect("a result in time").expect("an outcome"), Outcome::Done(Reply::Pong));
    })
    .await;
}

#[tokio::test]
async fn reconfigure_forgetting_talks_to_the_computer_that_answers_next() {
    local(async {
        let (one, two) = (pc_dir(), pc_dir());
        let (paths, _service) = start_service(one.path());
        let mut other = config_in(two.path());
        other.machine = Id::new();
        let (other_id, other_paths) = (other.machine, other.paths.clone());
        let _other = spawn_service(other);
        let (sender, mut events) = unbounded_channel();
        let link = spawn_link(LinkConfig::new("PC", Id::new(), None), Cut::new(&paths), sender);
        assert!(matches!(event(&mut events).await, LinkEvent::Connected { machine: MACHINE, .. }));
        let (_, result) = link.call(Request::Ping);
        link.reconfigure("PC".into(), Some(Cut::new(&other_paths)), true);
        assert!(matches!(event_where(&mut events, |e| !matches!(e, LinkEvent::Disconnected { .. })).await, LinkEvent::Connected { machine, .. } if machine == other_id));
        assert_eq!(timeout(Duration::from_secs(3), result).await.expect("a result in time").expect("an outcome"), Outcome::Done(Reply::Pong));
    })
    .await;
}

fn put_secret(value: &str) -> Request {
    Request::PutSecret { thread: Id::new(), value: Secret(value.into()) }
}

#[tokio::test]
async fn a_secret_is_sent_once_and_never_again() {
    let (pc, mut ends) = FakePc::new();
    let (sender, mut events) = unbounded_channel();
    let link = spawn_link(LinkConfig::new("PC", Id::new(), None), pc, sender);
    let (mut r, w) = answer(&mut ends, pc_hello()).await;
    event_where(&mut events, connected).await;
    let (call, result) = link.call(put_secret("s3cret"));
    assert!(matches!(r.laptop_says().await, Some(ToPc::Call { call: sent, request: Request::PutSecret { .. } }) if sent == call));
    // The connection ends before the answer: the call fails at once, with why.
    drop((r, w));
    let outcome = timeout(Duration::from_millis(500), result).await.expect("failed at once").expect("an outcome");
    assert_eq!(outcome, Outcome::Failed { message: "The connection to PC ended.".into() });
    event_where(&mut events, disconnected).await;
    // It isn't sent after the next hello; the result the PC kept is taken, acked, and goes nowhere.
    link.reconnect_now();
    let (mut r, mut w) = answer(&mut ends, pc_hello()).await;
    let (ping, _) = link.call(Request::Ping);
    assert_eq!(r.laptop_says().await, Some(ToPc::Call { call: ping, request: Request::Ping }));
    w.reply(&ToLaptop::Result { call, outcome: Outcome::Done(Reply::SecretPath("/run/user/1000/kapelle/secrets/0190".into())) }).await;
    assert_eq!(r.laptop_says().await, Some(ToPc::Ack { calls: vec![call] }));
}

#[tokio::test]
async fn a_secret_never_waits_for_a_connection() {
    let (pc, mut ends) = FakePc::new();
    let (sender, mut events) = unbounded_channel();
    let link = spawn_link(LinkConfig::new("PC", Id::new(), None), pc, sender);
    // On its first dial, not connected yet.
    let (_, result) = link.call(put_secret("s3cret"));
    let outcome = timeout(Duration::from_millis(500), result).await.expect("failed at once").expect("an outcome");
    assert_eq!(outcome, Outcome::Failed { message: "Kapelle isn't connected to PC, so it wasn't sent.".into() });
    let (mut r, _w) = answer(&mut ends, pc_hello()).await;
    event_where(&mut events, connected).await;
    let (ping, _) = link.call(Request::Ping);
    assert_eq!(r.laptop_says().await, Some(ToPc::Call { call: ping, request: Request::Ping }));
}

#[tokio::test]
async fn a_secret_sent_before_a_new_way_is_never_sent_again() {
    let (pc, mut ends) = FakePc::new();
    let (sender, mut events) = unbounded_channel();
    let link = spawn_link(LinkConfig::new("PC", Id::new(), None), pc, sender);
    let (mut r, w) = answer(&mut ends, pc_hello()).await;
    event_where(&mut events, connected).await;
    let (_, result) = link.call(put_secret("s3cret"));
    assert!(matches!(r.laptop_says().await, Some(ToPc::Call { request: Request::PutSecret { .. }, .. })));
    // Reached another way before the answer: the call sent on the connection before fails, and
    // isn't sent on the new one.
    let (other, mut other_ends) = FakePc::new();
    link.reconfigure("PC".into(), Some(other), false);
    let outcome = timeout(Duration::from_millis(500), result).await.expect("failed at once").expect("an outcome");
    assert!(matches!(&outcome, Outcome::Failed { message } if message.contains("PC")), "{outcome:?}");
    let (mut r2, _w2) = answer(&mut other_ends, pc_hello()).await;
    event_where(&mut events, connected).await;
    let (ping, _) = link.call(Request::Ping);
    assert_eq!(r2.laptop_says().await, Some(ToPc::Call { call: ping, request: Request::Ping }));
    drop((r, w));
}

#[tokio::test]
async fn a_capture_never_holds_a_secret() {
    local(async {
        let dir = pc_dir();
        let captures = pc_dir();
        let (paths, _service) = start_service(dir.path());
        let mut config = LinkConfig::new("PC", Id::new(), None);
        config.capture = Some(captures.path().to_owned());
        let (sender, mut events) = unbounded_channel();
        let link = spawn_link(config, Cut::new(&paths), sender);
        event_where(&mut events, connected).await;
        let (_, result) = link.call(put_secret("hunter2-captured"));
        let outcome = timeout(Duration::from_secs(5), result).await.expect("a result in time").expect("an outcome");
        let Outcome::Done(Reply::SecretPath(path)) = outcome else { panic!("{outcome:?}") };
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "hunter2-captured");
        let names: Vec<_> = std::fs::read_dir(captures.path()).unwrap().map(|e| e.unwrap().path()).collect();
        assert_eq!(names.len(), 2, "{names:?}");
        for name in &names {
            let bytes = std::fs::read(name).unwrap();
            assert!(!bytes.windows(7).any(|w| w == b"hunter2"), "the value is in {}", name.display());
        }
        let out = names.iter().find(|name| name.extension().is_some_and(|ext| ext == "out")).unwrap();
        let lines = decode_stream(&std::fs::read(out).unwrap());
        assert!(lines[1].contains("PutSecret") && lines[1].contains("Secret(..)"), "{lines:?}");
    })
    .await;
}
