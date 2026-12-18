//! The relay ssh starts: it reaches the PC's service, starting it if it isn't running, and passes
//! bytes through until either side ends.

use crate::machine_common::{self, local};

use std::time::Duration;

use kapelle_core::model::Id;
use kapelle_core::machine::PROTOCOL_VERSION;
use kapelle_core::machine::frame::{read_frame, write_frame};
use kapelle_core::machine::serve::{DirectStarter, Starter, SystemdStarter, connect_to, relay};
use kapelle_core::machine::server::serve;
use kapelle_core::machine::wire::{CallId, Decoded, Hello, Outcome, Reply, Request, ToLaptop, ToPc, decode, encode};
use machine_common::*;
use tokio::io::{DuplexStream, split};
use tokio::time::{Instant, timeout};

/// Says hello through the relay's far end and pings; returns once the pong is back.
async fn hello_and_ping(far: DuplexStream) -> DuplexStream {
    let (mut r, mut w) = split(far);
    let hello = Hello { machine: Id::new(), kapelle: "0.1.0".into(), protocol: PROTOCOL_VERSION };
    write_frame(&mut w, &encode(&hello)).await.unwrap();
    let theirs = timeout(Duration::from_secs(10), read_frame(&mut r)).await.expect("a hello in time").unwrap().expect("a hello");
    match decode::<Hello>(&theirs).unwrap() {
        Decoded::Message(h) => assert_eq!(h.protocol, PROTOCOL_VERSION),
        Decoded::Skipped => panic!("a hello this build doesn't know"),
    }
    let call: CallId = Id::new();
    write_frame(&mut w, &encode(&ToPc::Call { call, request: Request::Ping })).await.unwrap();
    loop {
        let body = timeout(Duration::from_secs(10), read_frame(&mut r)).await.expect("a message in time").unwrap().expect("a message");
        if let Decoded::Message(ToLaptop::Result { call: c, outcome }) = decode::<ToLaptop>(&body).unwrap() {
            assert_eq!(c, call);
            assert!(matches!(outcome, Outcome::Done(Reply::Pong)), "{outcome:?}");
            return r.unsplit(w);
        }
    }
}

struct NeverStarts;

impl Starter for NeverStarts {
    fn start(&self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn relays_to_a_running_service() {
    local(async {
        let dir = pc_dir();
        let (paths, service) = start_service(dir.path());
        connect(&paths).await;
        let (near, far) = tokio::io::duplex(64 * 1024);
        let (input, output) = split(near);
        let relaying = tokio::task::spawn_local({
            let paths = paths.clone();
            async move { relay(&paths, &NeverStarts, input, output).await }
        });
        let far = hello_and_ping(far).await;
        drop(far);
        timeout(Duration::from_secs(5), relaying).await.expect("the relay ends").unwrap().unwrap();
        service.abort();
    })
    .await;
}

#[tokio::test]
async fn starts_the_service_when_absent() {
    local(async {
        let dir = pc_dir();
        let config = config_in(dir.path());
        let paths = config.paths.clone();
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let config = std::sync::Mutex::new(Some(config));
        let starter = DirectStarter(Box::new({
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let config = config.lock().unwrap().take().expect("started once");
                tokio::task::spawn_local(async move {
                    let _ = serve(config).await;
                });
                Ok(())
            }
        }));
        let (near, far) = tokio::io::duplex(64 * 1024);
        let (input, output) = split(near);
        let relaying = tokio::task::spawn_local({
            let paths = paths.clone();
            async move { relay(&paths, &starter, input, output).await }
        });
        let far = hello_and_ping(far).await;
        drop(far);
        timeout(Duration::from_secs(5), relaying).await.expect("the relay ends").unwrap().unwrap();
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn gives_up_after_five_seconds() {
    let dir = pc_dir();
    let paths = paths_in(dir.path());
    let (near, _far) = tokio::io::duplex(1024);
    let (input, output) = split(near);
    let started = Instant::now();
    let err = relay(&paths, &NeverStarts, input, output).await.expect_err("no service ever listens");
    assert!(started.elapsed() <= Duration::from_millis(5500), "{:?}", started.elapsed());
    assert!(started.elapsed() >= Duration::from_secs(5), "{:?}", started.elapsed());
    assert!(!err.to_string().is_empty());
}

#[tokio::test]
async fn ends_with_its_connection() {
    local(async {
        let dir = pc_dir();
        let (paths, service) = start_service(dir.path());
        connect(&paths).await;
        let (near, far) = tokio::io::duplex(64 * 1024);
        let (input, output) = split(near);
        let relaying = tokio::task::spawn_local({
            let paths = paths.clone();
            async move { relay(&paths, &NeverStarts, input, output).await }
        });
        drop(far);
        timeout(Duration::from_secs(5), relaying).await.expect("the relay ends").unwrap().unwrap();
        assert!(!service.is_finished(), "the service keeps running");
        let (_, mut r, mut w) = hello(&paths, Id::new()).await;
        w.send(&ToPc::Call { call: call_id(), request: Request::Ping }).await;
        assert!(matches!(r.result().await.1, Outcome::Done(Reply::Pong)));
        service.abort();
    })
    .await;
}

/// A host's work connection starts the service while its runtime serves other connections.
#[tokio::test]
async fn a_start_for_a_work_connection_waits_off_the_runtime() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("service.sock");
    let listening = Arc::new(Mutex::new(None));
    let starter: Arc<dyn Starter> = Arc::new(DirectStarter(Box::new({
        let (socket, listening) = (socket.clone(), listening.clone());
        move || {
            // As systemd-run waits for its unit.
            std::thread::sleep(Duration::from_millis(300));
            *listening.lock().unwrap() = Some(std::os::unix::net::UnixListener::bind(&socket)?);
            Ok(())
        }
    })));
    let ticks = Arc::new(AtomicUsize::new(0));
    let ticker = tokio::spawn({
        let ticks = ticks.clone();
        async move {
            loop {
                tokio::time::sleep(Duration::from_millis(10)).await;
                ticks.fetch_add(1, Ordering::SeqCst);
            }
        }
    });
    connect_to(&socket, Some(starter)).await.expect("connected once it started");
    ticker.abort();
    let ticks = ticks.load(Ordering::SeqCst);
    assert!(ticks >= 10, "the runtime was held while the service started: {ticks} ticks");
}

#[test]
fn the_systemd_starter_runs_what_the_spike_recorded() {
    let starter = SystemdStarter { exe: "/opt/kapelle".into(), profile: "work".into() };
    let attempts = starter.commands();
    let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0].0, "systemd-run");
    // A unit per start, and only the service's own process stopped with it, so its jobs outlive it.
    let unit = attempts[0].1[1].clone();
    assert!(unit.starts_with("--unit=kapelle-remote-work-"), "{unit}");
    assert_eq!(attempts[0].1, args(&["--user", &unit, "-p", "KillMode=process", "--collect", "--quiet", "/opt/kapelle", "--remote-service", "--profile", "work"]));
    assert_eq!(attempts[1].0, "setsid");
    assert_eq!(attempts[1].1, args(&["-f", "/opt/kapelle", "--remote-service", "--profile", "work"]));
}

#[test]
fn each_start_of_the_service_has_a_unit_name_of_its_own() {
    // A leftover job keeps its unit loaded after the relay that named it is gone, and a later relay
    // can have the same pid: the name mustn't come from the pid alone.
    let starter = SystemdStarter { exe: "/opt/kapelle".into(), profile: "work".into() };
    let unit = |attempts: Vec<(String, Vec<String>)>| attempts[0].1[1].clone();
    let first = unit(starter.commands());
    let second = unit(starter.commands());
    assert!(second.starts_with("--unit=kapelle-remote-work-"), "{second}");
    assert_ne!(first, second);
}
