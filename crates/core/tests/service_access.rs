//! Remote access: clients beside the window, pairing, and the relay, against a real service on the
//! fake `claude`, over real TCP on this computer.

use crate::common;

use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use common::*;
use kapelle_core::access::pairing::PairingLink;
use kapelle_core::access::{Identity, client, relay};
use kapelle_core::config::{Allows, Config, RemoteHost};
use kapelle_core::model::{Id, ItemBody, ThreadState};
use kapelle_core::protocol::{Command, Event, RemoteAccessView};
use kapelle_core::service::{self, Handle};
use serde_json::json;

const WAIT: Duration = Duration::from_secs(20);

/// A free port on this computer's loopback.
pub(crate) fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// A window of another Kapelle on this one: its handle and what it was sent.
pub(crate) struct Client {
    handle: Handle,
    events: Receiver<Event>,
    seen: Vec<Event>,
}

impl Client {
    /// What it was sent, since `forget`.
    pub(crate) fn seen(&self) -> &[Event] {
        &self.seen
    }

    pub(crate) fn forget(&mut self) {
        self.seen.clear();
    }

    pub(crate) fn connect(host: RemoteHost, me: Identity) -> Client {
        Client::connect_in(&client::Place::default(), host, me)
    }

    /// One that goes on for the client before it in `place`.
    pub(crate) fn connect_in(place: &client::Place, host: RemoteHost, me: Identity) -> Client {
        let (tx, events) = channel();
        let sink: service::EventSink = Arc::new(move |event| {
            let _ = tx.send(event);
        });
        Client { handle: client::spawn_in(place, host, me, "test client".into(), sink).unwrap(), events, seen: Vec::new() }
    }

    pub(crate) fn wait(&mut self, wanted: impl Fn(&Event) -> bool) -> Event {
        let until = Instant::now() + WAIT;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let event = self.events.recv_timeout(left).unwrap_or_else(|_| panic!("the client wasn't sent what it waited for; it got {:#?}", self.seen));
            self.seen.push(event.clone());
            if wanted(&event) {
                return event;
            }
        }
    }

    pub(crate) fn send(&self, command: Command) {
        self.handle.send(command);
    }
}

/// Whether `event` brings a reply `text`, whole: as a change of an item, or as an item that was
/// done before it went.
pub(crate) fn replied(event: &Event, text: &str) -> bool {
    matches!(event, Event::ItemAdded { item } | Event::ItemChanged { item } if matches!(&item.body, ItemBody::AssistantMessage { text: said, streaming: false } if said == text))
}

pub(crate) fn host_of(key: kapelle_core::access::Key, port: u16) -> RemoteHost {
    RemoteHost { name: "host".into(), key, direct: vec![format!("127.0.0.1:{port}")], relay: None, id: None, allows: None }
}

/// A host taking clients on `port`, with `devices` paired.
pub(crate) fn host(port: u16, devices: &[&Identity]) -> Harness {
    host_in("turn", port, devices)
}

/// One whose fake `claude` follows `scenario`.
pub(crate) fn host_in(scenario: &str, port: u16, devices: &[&Identity]) -> Harness {
    let devices: Vec<_> = devices.iter().map(|me| json!({ "name": "phone", "key": me.key().to_string(), "paired": 0 })).collect();
    let config = json!({ "remoteAccess": { "enabled": true, "listen": format!("127.0.0.1:{port}"), "devices": devices } });
    Harness::with_config(scenario, config, service::ssh_dialer())
}

pub(crate) fn view(h: &Harness, wanted: impl Fn(&RemoteAccessView) -> bool) -> RemoteAccessView {
    match h.seen_or_wait(|event| matches!(event, Event::RemoteAccess { view } if wanted(view))) {
        Event::RemoteAccess { view } => view,
        _ => unreachable!(),
    }
}

pub(crate) fn host_key(h: &Harness) -> kapelle_core::access::Key {
    view(h, |view| view.key.is_some()).key.unwrap().parse().unwrap()
}

#[test]
fn a_paired_client_drives_the_host_and_gets_only_its_threads_items() {
    let me = Identity::generate();
    let port = free_port();
    let h = host(port, &[&me]);
    let mut c = Client::connect(host_of(host_key(&h), port), me);
    c.wait(|e| matches!(e, Event::RemoteHost { connected: true, .. }));
    // What the window gets at the start.
    c.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.iter().any(|p| p.id == h.project())));

    let t = Id::new();
    c.send(Command::OpenThread { thread: t });
    c.wait(|e| matches!(e, Event::ThreadOpened { thread, .. } if *thread == t));
    c.send(send(t, h.project(), "from afar"));
    c.wait(|e| matches!(e, Event::ItemAdded { item } if matches!(&item.body, ItemBody::UserMessage { text } if text == "from afar")));
    c.wait(|e| replied(e, "one"));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    // The window has no thread open: none of that thread's items reached it.
    assert!(!h.history().iter().any(|e| matches!(e, Event::ItemAdded { item } | Event::ItemChanged { item } if item.thread == t)));
    assert!(!h.history().iter().any(|e| matches!(e, Event::ThreadOpened { .. })));

    // The window opening it too gets it whole, and both get the next turn.
    h.send(Command::OpenThread { thread: t });
    h.wait(|e| matches!(e, Event::ThreadOpened { thread, items, .. } if *thread == t && !items.is_empty()));
    c.send(send(t, h.project(), "again"));
    h.wait(|e| matches!(e, Event::ItemAdded { item } if matches!(&item.body, ItemBody::UserMessage { text } if text == "again")));
    c.wait(|e| matches!(e, Event::ItemAdded { item } if matches!(&item.body, ItemBody::UserMessage { text } if text == "again")));
    // The host lists the device as connected.
    view(&h, |view| view.paired.iter().any(|d| d.connected == 1));
}

#[test]
fn a_client_gets_a_thread_a_part_at_a_time() {
    let me = Identity::generate();
    let port = free_port();
    let h = host(port, &[&me]);
    let mut c = Client::connect(host_of(host_key(&h), port), me);
    c.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.iter().any(|p| p.id == h.project())));
    let t = Id::new();
    c.send(Command::OpenThread { thread: t });
    c.wait(|e| matches!(e, Event::ThreadOpened { thread, .. } if *thread == t));
    c.send(send(t, h.project(), "from afar"));
    c.wait(|e| replied(e, "one"));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    let ids = |items: &[kapelle_core::model::Item]| items.iter().map(|item| item.id).collect::<Vec<_>>();
    c.send(Command::OpenThread { thread: t });
    let Event::ThreadOpened { items: all, earlier: false, .. } = c.wait(|e| matches!(e, Event::ThreadOpened { .. })) else { panic!("all of it, with nothing earlier") };
    assert!(all.len() >= 2 && all.iter().all(|item| item.parent.is_none()), "{all:#?}");

    // Its last row, then the ones before it.
    c.send(Command::OpenThreadEnd { thread: t, rows: 1 });
    let Event::ThreadOpened { items: end, earlier: true, .. } = c.wait(|e| matches!(e, Event::ThreadOpened { .. })) else { panic!("the end, with earlier rows") };
    assert_eq!(ids(&end), ids(&all[all.len() - 1..]));
    c.send(Command::ReadItems { thread: t, before: Some(end[0].id), rows: 100 });
    let Event::ItemsRead { items: before, earlier: false, .. } = c.wait(|e| matches!(e, Event::ItemsRead { .. })) else { panic!("the rest") };
    assert_eq!(ids(&before), ids(&all[..all.len() - 1]));

    // A thread it hasn't open is read as well, and its open thread stays open.
    c.send(Command::CloseThread);
    c.send(Command::ReadItems { thread: t, before: None, rows: 100 });
    let Event::ItemsRead { thread, items, .. } = c.wait(|e| matches!(e, Event::ItemsRead { .. })) else { unreachable!() };
    assert_eq!((thread, ids(&items)), (t, ids(&all)));
}

/// Says hello to the host on `port` as `me`, asking for `codecs`: the welcome, and the first
/// message after it, read in the codec the welcome names.
fn hello_with(port: u16, me: &Identity, codecs: Vec<String>) -> (kapelle_core::access::Welcome, kapelle_core::access::Message) {
    use kapelle_core::access::{Hello, Incoming, Message, noise};
    runtime().block_on(async {
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let (_, transport) = noise::handshake(&mut stream, me, true).await.unwrap();
        let (r, w) = tokio::io::split(stream);
        let (mut receiver, mut sender) = noise::split(transport, r, w);
        sender.send(&Message::Hello(Hello { protocol: 1, name: "raw".into(), client: "test".into(), pair: None, codecs, reach: None, asking: false, purpose: Default::default(), show: None, id: None, lean: false, resume: None })).await.unwrap();
        let Some(Incoming::Message(Message::Welcome(welcome))) = receiver.recv().await.unwrap() else { panic!("no welcome") };
        if welcome.codec.as_deref() == Some(kapelle_core::access::kwire::NAME) {
            receiver.speak_kwire();
        }
        let Some(Incoming::Message(next)) = receiver.recv().await.unwrap() else { panic!("nothing after the welcome") };
        (welcome, next)
    })
}

#[test]
fn a_client_that_asks_for_kwire_gets_it_and_others_json() {
    let me = Identity::generate();
    let port = free_port();
    let h = host(port, &[&me]);
    host_key(&h);
    let (welcome, next) = hello_with(port, &me, vec!["later9".into(), "kwire1".into()]);
    assert_eq!(welcome.codec.as_deref(), Some("kwire1"));
    assert!(matches!(next, kapelle_core::access::Message::Event(_)), "{next:?}");
    let (welcome, next) = hello_with(port, &me, Vec::new());
    assert_eq!(welcome.codec, None);
    assert!(matches!(next, kapelle_core::access::Message::Event(_)), "{next:?}");
}

#[test]
fn a_client_cant_quit_the_host() {
    let me = Identity::generate();
    let port = free_port();
    let h = host(port, &[&me]);
    let mut c = Client::connect(host_of(host_key(&h), port), me);
    c.wait(|e| matches!(e, Event::Sidebar { .. }));
    // Its own Shutdown ends only its connection; a command after it doesn't reach the host.
    drop(c);
    h.send(Command::RenameProject { project: h.project(), title: "still here".into() });
    h.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects[0].title == "still here"));
    view(&h, |view| view.paired.iter().all(|d| d.connected == 0));
}

#[test]
fn an_unpaired_device_is_refused() {
    let port = free_port();
    let h = host(port, &[]);
    let mut c = Client::connect(host_of(host_key(&h), port), Identity::generate());
    let refused = c.wait(|e| matches!(e, Event::RemoteHost { connected: false, .. }));
    assert!(matches!(&refused, Event::RemoteHost { reason: Some(reason), .. } if reason.contains("isn't paired")), "{refused:?}");
}

#[test]
fn a_client_checks_the_hosts_key() {
    let me = Identity::generate();
    let port = free_port();
    let _h = host(port, &[&me]);
    let mut c = Client::connect(host_of(Identity::generate().key(), port), me);
    let refused = c.wait(|e| matches!(e, Event::RemoteHost { connected: false, .. }));
    assert!(matches!(&refused, Event::RemoteHost { reason: Some(reason), .. } if reason.contains("another computer")), "{refused:?}");
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
}

#[test]
fn a_pairing_link_pairs_one_device_once() {
    let port = free_port();
    let h = host(port, &[]);
    h.send(Command::PairDevice { may: None });
    let shown = view(&h, |view| view.pairing.is_some()).pairing.unwrap();
    assert!(shown.qr.starts_with("data:image/png;base64,"));
    let mut link = PairingLink::parse(&shown.link).unwrap();
    // The link names this computer's addresses; the test reaches it on loopback.
    link.direct = vec![format!("127.0.0.1:{port}")];

    let phone = Identity::generate();
    let paired = runtime().block_on(client::pair(&link, &phone, "Pixel", None)).unwrap();
    assert_eq!(paired.key, host_key(&h));
    let after = view(&h, |view| !view.paired.is_empty());
    assert_eq!(after.paired[0].name, "Pixel");
    assert_eq!(after.paired[0].key, phone.key().to_string());
    assert!(after.pairing.is_none());
    assert_eq!(Config::load(&h.config_file()).remote_access.devices[0].key, phone.key());

    // The same link again, from another device: used.
    let again = runtime().block_on(client::pair(&link, &Identity::generate(), "thief", None));
    assert!(matches!(again, Err(client::Refusal::Refused(ref reason)) if reason.contains("pairing link")), "{again:?}");

    // The paired one connects without a secret now.
    let mut c = Client::connect(host_of(paired.key, port), phone);
    c.wait(|e| matches!(e, Event::RemoteHost { connected: true, .. }));
}

#[test]
fn removing_a_device_cuts_it_off() {
    let me = Identity::generate();
    let port = free_port();
    let h = host(port, &[&me]);
    let key = me.key().to_string();
    let mut c = Client::connect(host_of(host_key(&h), port), me);
    c.wait(|e| matches!(e, Event::RemoteHost { connected: true, .. }));
    h.send(Command::RemoveDevice { key });
    c.wait(|e| matches!(e, Event::RemoteHost { connected: false, .. }));
    // And it isn't let back in.
    let refused = c.wait(|e| matches!(e, Event::RemoteHost { connected: false, reason: Some(_), .. } ));
    let _ = refused;
    view(&h, |view| view.paired.is_empty());
}

#[test]
fn turning_remote_access_off_cuts_clients_off() {
    let me = Identity::generate();
    let port = free_port();
    let h = host(port, &[&me]);
    let mut c = Client::connect(host_of(host_key(&h), port), me);
    c.wait(|e| matches!(e, Event::RemoteHost { connected: true, .. }));
    h.send(Command::SetRemoteAccess { enabled: false, listen: Some(format!("127.0.0.1:{port}")), relay: None });
    c.wait(|e| matches!(e, Event::RemoteHost { connected: false, .. }));
    assert!(!Config::load(&h.config_file()).remote_access.enabled);
}

#[test]
fn a_message_sent_while_away_is_handed_back() {
    let me = Identity::generate();
    let port = free_port();
    // Nothing listens there.
    let mut c = Client::connect(host_of(Identity::generate().key(), port), me);
    c.wait(|e| matches!(e, Event::RemoteHost { connected: false, .. }));
    let t = Id::new();
    c.send(send(t, Id::new(), "lost?"));
    let back = c.wait(|e| matches!(e, Event::SendFailed { .. }));
    assert!(matches!(back, Event::SendFailed { thread, text, .. } if thread == t && text == "lost?"));
}

/// A relay on this computer, on its own thread.
/// A host that runs Kapelle `kapelle`, as far as a client sees: the commands it gets are handed on.
fn host_of_version(kapelle: &str) -> (RemoteHost, Receiver<Command>) {
    use kapelle_core::access::{Incoming, Message, Welcome, noise};
    // Bound once and kept: a port looked for and let go may be another test's by the time it is used.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let (me, port) = (Identity::generate(), listener.local_addr().unwrap().port());
    let (key, kapelle) = (me.key(), kapelle.to_string());
    let (tx, commands) = channel();
    std::thread::spawn(move || {
        runtime().block_on(async {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            let (mut stream, _) = listener.accept().await.unwrap();
            let (_, transport) = noise::handshake(&mut stream, &me, false).await.unwrap();
            let (r, w) = tokio::io::split(stream);
            let (mut receiver, mut sender) = noise::split(transport, r, w);
            let Some(Incoming::Message(Message::Hello(_))) = receiver.recv().await.unwrap() else { panic!("no hello") };
            sender.send(&Message::Welcome(Welcome { protocol: 1, name: "old".into(), kapelle, key, codec: None, id: None, allows: None, session: None, resumed: None })).await.unwrap();
            while let Ok(Some(read)) = receiver.recv().await {
                if let Incoming::Message(Message::Command(command)) = read
                    && tx.send(*command).is_err()
                {
                    return;
                }
            }
        });
    });
    (host_of(key, port), commands)
}

#[test]
fn an_older_host_isnt_asked_what_it_doesnt_know() {
    // It would say that it can't, with the names of all it can, each time one types.
    for (kapelle, asked) in [("0.11.1", false), ("0.11.2+20261229.gabc", false), ("0.11.3", true), ("0.12.0", true)] {
        let (host, commands) = host_of_version(kapelle);
        let mut c = Client::connect(host, Identity::generate());
        c.wait(|e| matches!(e, Event::RemoteHost { connected: true, .. }));
        let (search, files, thread) = (Id::new(), Id::new(), Id::new());
        c.send(Command::SearchMessages { request: search, text: "plum".into() });
        c.send(Command::ListFiles { request: files, project: Id::new(), thread: None });
        c.send(Command::Stop { thread });
        let got = |n: usize| (0..n).map(|_| commands.recv_timeout(WAIT).unwrap()).collect::<Vec<_>>();
        if asked {
            assert!(matches!(got(3)[..], [Command::SearchMessages { .. }, Command::ListFiles { .. }, Command::Stop { .. }]), "{kapelle}");
            continue;
        }
        assert_eq!(got(1), [Command::Stop { thread }], "{kapelle}");
        // The window is answered at once: nothing found, and no files.
        c.wait(|e| matches!(e, Event::MessagesFound { request, found } if *request == search && found.is_empty()));
        c.wait(|e| matches!(e, Event::FilesListed { request, paths, problem: Some(_), .. } if *request == files && paths.is_empty()));
    }
}

fn start_relay() -> u16 {
    start_relay_with(None)
}

/// One that registers only hosts that know `password`.
fn start_relay_with(password: Option<String>) -> u16 {
    // Bound here, so no other test is handed the port meanwhile.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        runtime().block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            relay::serve(listener, Identity::generate(), password).await.unwrap();
        })
    });
    port
}

#[test]
fn a_client_reaches_its_host_through_the_relay() {
    let relay_port = start_relay();
    let me = Identity::generate();
    let devices = vec![json!({ "name": "phone", "key": me.key().to_string(), "paired": 0 })];
    let config = json!({ "remoteAccess": { "enabled": true, "listen": null, "relay": format!("127.0.0.1:{relay_port}"), "devices": devices } });
    let h = Harness::with_config("turn", config, service::ssh_dialer());
    view(&h, |view| view.relay_up == Some(true));
    let host = RemoteHost { name: "host".into(), key: host_key(&h), direct: Vec::new(), relay: Some(format!("127.0.0.1:{relay_port}")), id: None, allows: None };
    let mut c = Client::connect(host, me);
    c.wait(|e| matches!(e, Event::RemoteHost { connected: true, .. }));
    c.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.iter().any(|p| p.id == h.project())));
}

#[test]
fn the_relay_registers_a_key_only_for_its_holder() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let relay_port = start_relay();
    let owner = Identity::generate();
    runtime().block_on(async {
        // Someone else claiming the owner's key: the handshake shows another key, and the relay hangs up.
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", relay_port)).await.unwrap();
        stream.write_all(format!("HOST {}\n", owner.key()).as_bytes()).await.unwrap();
        let thief = Identity::generate();
        let _ = kapelle_core::access::noise::handshake(&mut stream, &thief, true).await;
        let mut rest = Vec::new();
        let _ = tokio::time::timeout(WAIT, stream.read_to_end(&mut rest)).await.expect("the relay hangs up");
        // So a client asking for that key finds no host.
        let joined = relay::join(&format!("127.0.0.1:{relay_port}"), owner.key(), relay::CONNECT_WAIT).await;
        assert!(joined.is_err_and(|err| err.to_string().contains("isn't reachable")));
    });
}

#[test]
fn editing_the_relay_leaves_the_listener_as_it_was() {
    // Seen in the window: each edit started the listener again on the port its last one still
    // held, "Address already in use", and the relay was then never tried.
    let me = Identity::generate();
    let port = free_port();
    let h = host(port, &[&me]);
    let key = host_key(&h);
    let relay_port = start_relay();
    h.send(Command::SetRemoteAccess { enabled: true, listen: Some(format!("127.0.0.1:{port}")), relay: Some(format!("127.0.0.1:{relay_port}")) });
    let shown = view(&h, |view| view.relay_up == Some(true));
    assert_eq!(shown.problem, None);
    let mut c = Client::connect(host_of(key, port), me);
    c.wait(|e| matches!(e, Event::RemoteHost { connected: true, .. }));
}

#[test]
fn a_new_listen_address_on_the_same_port_takes_it_over() {
    let me = Identity::generate();
    let port = free_port();
    let h = host(port, &[&me]);
    let key = host_key(&h);
    h.send(Command::SetRemoteAccess { enabled: true, listen: Some(format!("0.0.0.0:{port}")), relay: None });
    let mut c = Client::connect(host_of(key, port), me);
    c.wait(|e| matches!(e, Event::RemoteHost { connected: true, .. }));
    assert!(!h.history().iter().any(|e| matches!(e, Event::RemoteAccess { view } if view.problem.is_some())), "{:?}", h.history());
}

#[test]
fn an_address_that_never_answers_doesnt_keep_the_relay_waiting() {
    // Seen from another network, a host's LAN addresses only time out.
    let relay_port = start_relay();
    let me = Identity::generate();
    let devices = vec![json!({ "name": "phone", "key": me.key().to_string(), "paired": 0 })];
    let config = json!({ "remoteAccess": { "enabled": true, "listen": null, "relay": format!("127.0.0.1:{relay_port}"), "devices": devices } });
    let h = Harness::with_config("turn", config, service::ssh_dialer());
    view(&h, |view| view.relay_up == Some(true));
    // A listener that never takes a connection, its backlog filled: a connect to it hangs.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = silent.local_addr().unwrap().port();
    let _filler: Vec<_> = (0..64).filter_map(|_| std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(50)).ok()).collect();
    let host = RemoteHost { name: "host".into(), key: host_key(&h), direct: vec![format!("127.0.0.1:{port}"), "10.255.255.1:47100".into()], relay: Some(format!("127.0.0.1:{relay_port}")), id: None, allows: None };
    let started = Instant::now();
    let mut c = Client::connect(host, me);
    c.wait(|e| matches!(e, Event::RemoteHost { connected: true, .. }));
    assert!(started.elapsed() < Duration::from_secs(5), "took {:?}", started.elapsed());
}

/// A host reachable only through the relay at `relay_port`, showing it `password`.
fn host_behind(relay_port: u16, password: Option<&str>, me: &Identity) -> Harness {
    let devices = vec![json!({ "name": "phone", "key": me.key().to_string(), "paired": 0 })];
    let config = json!({ "remoteAccess": { "enabled": true, "listen": null, "relay": format!("127.0.0.1:{relay_port}"), "relayPassword": password, "devices": devices } });
    Harness::with_config("turn", config, service::ssh_dialer())
}

#[test]
fn a_relay_with_a_password_registers_only_hosts_that_know_it() {
    let relay_port = start_relay_with(Some("open sesame".into()));
    let me = Identity::generate();

    // Without one, and with a wrong one: told why, and never said to be reachable.
    let none = host_behind(relay_port, None, &me);
    let refused = view(&none, |view| view.relay_up == Some(false));
    assert!(refused.relay_reason.as_deref().is_some_and(|reason| reason.contains("wants a password")), "{refused:?}");
    assert!(!refused.relay_password_set);
    let wrong = host_behind(relay_port, Some("open barley"), &me);
    let refused = view(&wrong, |view| view.relay_up == Some(false));
    assert!(refused.relay_reason.as_deref().is_some_and(|reason| reason.contains("password is wrong")), "{refused:?}");
    assert!(!wrong.history().iter().any(|e| matches!(e, Event::RemoteAccess { view } if view.relay_up == Some(true))));
    // So a client asking for it finds no host there.
    let joined = runtime().block_on(relay::join(&format!("127.0.0.1:{relay_port}"), host_key(&wrong), relay::CONNECT_WAIT));
    assert!(joined.is_err_and(|err| err.to_string().contains("isn't reachable")));

    // Given the password in the settings, it registers, and a client reaches it: the client
    // needs no password.
    wrong.send(Command::SetRelayPassword { password: Some(kapelle_core::secrets::Secret("open sesame".into())) });
    let up = view(&wrong, |view| view.relay_up == Some(true));
    assert!(up.relay_password_set);
    assert_eq!(Config::load(&wrong.config_file()).remote_access.relay_password.as_deref(), Some("open sesame"));
    let host = RemoteHost { name: "host".into(), key: host_key(&wrong), direct: Vec::new(), relay: Some(format!("127.0.0.1:{relay_port}")), id: None, allows: None };
    let mut c = Client::connect(host, me);
    c.wait(|e| matches!(e, Event::RemoteHost { connected: true, .. }));
}

#[test]
fn a_host_with_a_password_registers_at_a_relay_that_wants_none() {
    let relay_port = start_relay();
    let h = host_behind(relay_port, Some("not needed"), &Identity::generate());
    view(&h, |view| view.relay_up == Some(true));
}

#[test]
fn a_proof_is_good_for_one_connection_only() {
    // What a host says to someone posing as the relay is no use at the relay: it is of that
    // connection's handshake, and says nothing of the password.
    let first = relay::proof("open sesame", b"one handshake's hash");
    assert_ne!(first, relay::proof("open sesame", b"another handshake's hash"));
    assert_ne!(first, relay::proof("open barley", b"one handshake's hash"));
    assert_eq!(first, relay::proof("open sesame", b"one handshake's hash"));
    assert!(!first.windows(4).any(|w| w == b"open"));
}

/// A host taking clients on `port`, with `me` paired and let do `may`.
fn host_allowing(port: u16, me: &Identity, may: Allows) -> Harness {
    let device = json!({ "name": "phone", "key": me.key().to_string(), "paired": 0, "may": may });
    let config = json!({ "remoteAccess": { "enabled": true, "listen": format!("127.0.0.1:{port}"), "devices": [device] } });
    Harness::with_config("turn", config, service::ssh_dialer())
}

/// A client of `h` that has been told the sidebar.
pub(crate) fn connected(h: &Harness, port: u16, me: Identity) -> Client {
    let mut c = Client::connect(host_of(host_key(h), port), me);
    c.wait(|e| matches!(e, Event::Sidebar { .. }));
    c
}

pub(crate) fn refused(c: &mut Client) -> String {
    match c.wait(|e| matches!(e, Event::Problem { message } if message.contains("doesn't let this"))) {
        Event::Problem { message } => message,
        _ => unreachable!(),
    }
}

#[test]
fn a_paired_key_may_only_what_it_is_allowed() {
    let folder = tempfile::tempdir().unwrap();
    let me = Identity::generate();
    let port = free_port();
    let h = host_allowing(port, &me, Allows { steer: true, files: false, projects: false });
    let mut c = connected(&h, port, me);
    // Adding a project needs its switch; settings and pairing are never a paired key's.
    c.send(Command::AddProject { path: folder.path().into(), profile: None, machine: None, screen: false });
    assert!(refused(&mut c).contains("add projects"));
    c.send(Command::SetTextSize { size: Some(23) });
    refused(&mut c);
    c.send(Command::PairDevice { may: None });
    refused(&mut c);
    c.send(Command::RenameProject { project: h.project(), title: "renamed".into() });
    refused(&mut c);
    // Steering is let through.
    let t = Id::new();
    c.send(Command::OpenThread { thread: t });
    c.wait(|e| matches!(e, Event::ThreadOpened { thread, .. } if *thread == t));
    assert!(!h.history().iter().any(|e| matches!(e, Event::Settings { settings } if settings.text_size == Some(23))));
    assert!(!h.history().iter().any(|e| matches!(e, Event::Sidebar { projects, .. } if projects.iter().any(|p| p.path == folder.path() || p.title == "renamed"))));
    assert!(!h.history().iter().any(|e| matches!(e, Event::RemoteAccess { view } if view.pairing.is_some())));

    // With every switch on, projects come in; settings still don't.
    let me = Identity::generate();
    let port = free_port();
    let h = host_allowing(port, &me, Allows { steer: true, files: true, projects: true });
    let mut c = connected(&h, port, me);
    c.send(Command::AddProject { path: folder.path().into(), profile: None, machine: None, screen: false });
    h.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.iter().any(|p| p.path == folder.path())));
    c.send(Command::SetAllows { key: Identity::generate().key().to_string(), may: Allows::PHONE });
    refused(&mut c);
}

#[test]
fn a_key_that_may_not_steer_is_not_let_in() {
    let me = Identity::generate();
    let port = free_port();
    let h = host_allowing(port, &me, Allows { steer: false, files: true, projects: true });
    let mut c = Client::connect(host_of(host_key(&h), port), me);
    let refused = c.wait(|e| matches!(e, Event::RemoteHost { connected: false, reason: Some(_), .. }));
    assert!(matches!(&refused, Event::RemoteHost { reason: Some(reason), .. } if reason.contains("doesn't let this computer see its threads")), "{refused:?}");
}

#[test]
fn turning_steer_off_cuts_the_key_at_once() {
    let me = Identity::generate();
    let key = me.key();
    let port = free_port();
    let h = host_allowing(port, &me, Allows::PHONE);
    let mut c = connected(&h, port, me);
    h.send(Command::SetAllows { key: key.to_string(), may: Allows { steer: false, files: false, projects: true } });
    c.wait(|e| matches!(e, Event::RemoteHost { connected: false, .. }));
    let refused = c.wait(|e| matches!(e, Event::RemoteHost { connected: false, reason: Some(reason), .. } if reason.contains("see its threads")));
    let _ = refused;
    let kept = Config::load(&h.config_file()).remote_access.devices[0].may;
    assert_eq!(kept, Allows { steer: false, files: false, projects: true });
    view(&h, |view| view.paired.iter().any(|p| p.key == key.to_string() && !p.may.steer && p.connected == 0));
}

#[test]
fn a_steer_only_key_reads_only_inside_its_projects() {
    use kapelle_core::protocol::{FileBody, ImageBody};
    let me = Identity::generate();
    let port = free_port();
    let h = host_allowing(port, &me, Allows::PHONE);
    let inside = h.project_dir();
    std::fs::write(inside.join("notes.txt"), "inside").unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.txt"), "outside").unwrap();
    std::os::unix::fs::symlink(outside.path().join("secret.txt"), inside.join("link.txt")).unwrap();
    let mut c = connected(&h, port, me);
    let read = |c: &mut Client, target: &str| {
        let request = Id::new();
        c.send(Command::ReadFile { request, project: h.project(), thread: None, target: target.into() });
        match c.wait(|e| matches!(e, Event::FileOpened { request: r, .. } if *r == request)) {
            Event::FileOpened { body, .. } => body,
            _ => unreachable!(),
        }
    };
    assert_eq!(read(&mut c, "notes.txt"), FileBody::Text { text: "inside".into() });
    let far = outside.path().join("secret.txt").display().to_string();
    for target in [far.as_str(), "link.txt", "../../../../../../etc/hostname", "~/.bashrc"] {
        let body = read(&mut c, target);
        assert!(matches!(&body, FileBody::Unreadable { message } if message.contains("Use files and run commands")), "{target}: {body:?}");
    }
    // What was sent with the threads' messages is theirs, wherever Kapelle keeps it; a link out
    // of there isn't.
    let attached = h.paths().attached_dir().join(Id::new().to_string());
    std::fs::create_dir_all(&attached).unwrap();
    std::fs::write(attached.join("report.txt"), "sent").unwrap();
    std::os::unix::fs::symlink(outside.path().join("secret.txt"), attached.join("link.txt")).unwrap();
    assert_eq!(read(&mut c, &attached.join("report.txt").display().to_string()), FileBody::Text { text: "sent".into() });
    assert!(matches!(read(&mut c, &attached.join("link.txt").display().to_string()), FileBody::Unreadable { .. }));
    std::fs::create_dir_all(h.pasted_dir()).unwrap();
    std::fs::write(h.pasted_dir().join("a.png"), b"\x89PNG\r\n\x1a\nrest").unwrap();
    let pasted = h.pasted_dir().join("a.png").display().to_string();
    c.send(Command::ReadImage { project: h.project(), thread: None, target: pasted.clone() });
    let shown = c.wait(|e| matches!(e, Event::ImageRead { target, .. } if *target == pasted));
    assert!(matches!(&shown, Event::ImageRead { body: ImageBody::Image { .. }, .. }), "{shown:?}");

    // With files and commands on, anywhere.
    let me = Identity::generate();
    let port = free_port();
    let h2 = host_allowing(port, &me, Allows { steer: true, files: true, projects: false });
    let mut c = connected(&h2, port, me);
    let request = Id::new();
    c.send(Command::ReadFile { request, project: h2.project(), thread: None, target: far.clone() });
    let opened = c.wait(|e| matches!(e, Event::FileOpened { request: r, .. } if *r == request));
    assert!(matches!(opened, Event::FileOpened { body: FileBody::Text { ref text }, .. } if text == "outside"), "{opened:?}");
}

#[test]
fn pairing_is_told_to_the_window_alone() {
    let me = Identity::generate();
    let port = free_port();
    let h = host_allowing(port, &me, Allows::PHONE);
    let mut c = connected(&h, port, me);
    h.send(Command::PairDevice { may: None });
    view(&h, |view| view.pairing.is_some());
    let t = Id::new();
    c.send(Command::OpenThread { thread: t });
    c.wait(|e| matches!(e, Event::ThreadOpened { thread, .. } if *thread == t));
    assert!(!c.seen.iter().any(|e| matches!(e, Event::RemoteAccess { .. })), "{:#?}", c.seen);
}

#[test]
fn a_computer_that_pairs_is_known_both_ways() {
    use kapelle_core::access::Reach;
    let port = free_port();
    let h = host(port, &[]);
    h.send(Command::PairDevice { may: Some(Allows { steer: true, files: true, projects: false }) });
    let shown = view(&h, |view| view.pairing.is_some()).pairing.unwrap();
    let mut link = PairingLink::parse(&shown.link).unwrap();
    link.direct = vec![format!("127.0.0.1:{port}")];
    let laptop = Identity::generate();
    let reach = Reach { direct: vec!["192.168.1.20:47100".into()], relay: Some("relay.example.org:47101".into()) };
    let paired = runtime().block_on(client::pair(&link, &laptop, "laptop", Some(reach.clone()))).unwrap();
    // The welcome said who the host is and what the laptop may do there.
    assert!(paired.id.is_some());
    assert_eq!(paired.allows, Some(Allows { steer: true, files: true, projects: false }));
    // The host keeps it as a computer it may open too, with the switches the link was made with.
    let config = Config::load(&h.config_file());
    let device = &config.remote_access.devices[0];
    assert_eq!((device.computer, device.may), (true, Allows { steer: true, files: true, projects: false }));
    let back = config.remote_hosts.iter().find(|host| host.key == laptop.key()).expect("the laptop as a host");
    assert_eq!((&back.name[..], &back.direct, &back.relay), ("laptop", &reach.direct, &reach.relay));
    let row = view(&h, |view| !view.paired.is_empty()).paired;
    assert_eq!(row.len(), 1, "one row for the laptop: {row:#?}");
    assert!(row[0].host && row[0].computer);
}

#[test]
fn taking_a_link_lets_the_other_do_nothing_yet() {
    let port = free_port();
    let pc = host(port, &[]);
    pc.send(Command::PairDevice { may: None });
    let shown = view(&pc, |view| view.pairing.is_some()).pairing.unwrap();
    let mut link = PairingLink::parse(&shown.link).unwrap();
    link.direct = vec![format!("127.0.0.1:{port}")];
    let laptop = host(free_port(), &[]);
    laptop.send(Command::PairWithHost { link: link.to_url() });
    let pc_key = host_key(&pc);
    let row = view(&laptop, |view| view.paired.iter().any(|p| p.key == pc_key.to_string())).paired;
    let row = row.iter().find(|p| p.key == pc_key.to_string()).unwrap();
    assert_eq!(row.may, Allows::default());
    assert_eq!(row.allows, Some(Allows::PHONE));
    assert!(row.host && row.computer);
    let config = Config::load(&laptop.config_file());
    assert!(config.remote_access.devices.iter().any(|device| device.key == pc_key && !device.may.any() && device.computer));
}

#[test]
fn a_link_that_lets_nothing_be_seen_pairs_but_shows_nothing() {
    use kapelle_core::access::{Hello, Incoming, Message, noise};
    let port = free_port();
    let h = host(port, &[]);
    h.send(Command::PairDevice { may: Some(Allows { steer: false, files: true, projects: false }) });
    let shown = view(&h, |view| view.pairing.is_some()).pairing.unwrap();
    let secret = PairingLink::parse(&shown.link).unwrap().secret;
    let me = Identity::generate();
    // Welcomed, with what it may do, and then the connection ends: no sidebar, no settings.
    let (welcome, after) = runtime().block_on(async {
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let (_, transport) = noise::handshake(&mut stream, &me, true).await.unwrap();
        let (r, w) = tokio::io::split(stream);
        let (mut receiver, mut sender) = noise::split(transport, r, w);
        let hello = Hello { protocol: 1, name: "phone".into(), client: "test".into(), pair: Some(secret), codecs: Vec::new(), reach: None, asking: false, purpose: Default::default(), show: None, id: None, lean: false, resume: None };
        sender.send(&Message::Hello(hello)).await.unwrap();
        let Some(Incoming::Message(Message::Welcome(welcome))) = receiver.recv().await.unwrap() else { panic!("no welcome") };
        (welcome, receiver.recv::<Incoming>().await)
    });
    assert_eq!(welcome.allows, Some(Allows { steer: false, files: true, projects: false }));
    assert!(matches!(after, Ok(None) | Err(_)), "{after:?}");
    assert_eq!(Config::load(&h.config_file()).remote_access.devices[0].key, me.key());
}

#[test]
fn a_computer_pairing_in_under_a_known_name_drops_no_other() {
    use kapelle_core::access::Reach;
    let port = free_port();
    let other = Identity::generate().key();
    let config = json!({
        "remoteAccess": { "enabled": true, "listen": format!("127.0.0.1:{port}") },
        "remoteHosts": [{ "name": "laptop", "key": other.to_string(), "direct": ["10.0.0.9:47100"] }],
    });
    let h = Harness::with_config("turn", config, service::ssh_dialer());
    h.send(Command::PairDevice { may: None });
    let shown = view(&h, |view| view.pairing.is_some()).pairing.unwrap();
    let mut link = PairingLink::parse(&shown.link).unwrap();
    link.direct = vec![format!("127.0.0.1:{port}")];
    let laptop = Identity::generate();
    let reach = Reach { direct: vec!["192.168.1.20:47100".into()], relay: None };
    runtime().block_on(client::pair(&link, &laptop, "laptop", Some(reach))).unwrap();
    let hosts = Config::load(&h.config_file()).remote_hosts;
    let names: Vec<(&str, kapelle_core::access::Key)> = hosts.iter().map(|host| (host.name.as_str(), host.key)).collect();
    assert_eq!(names, [("laptop", other), ("laptop (2)", laptop.key())]);
    // The device and its host are one row, under one name.
    let devices = Config::load(&h.config_file()).remote_access.devices;
    assert_eq!(devices[0].name, "laptop (2)");
}

#[test]
fn folders_listed_go_to_whoever_asked() {
    let me = Identity::generate();
    let port = free_port();
    let h = host_allowing(port, &me, Allows { steer: true, files: false, projects: true });
    let mut c = connected(&h, port, me);
    let (window, phone) = (Id::new(), Id::new());
    let path = h.project_dir().display().to_string();
    h.send(Command::ListFolders { request: window, machine: String::new(), path: path.clone() });
    h.wait(|e| matches!(e, Event::Folders { request, .. } if *request == window));
    c.send(Command::ListFolders { request: phone, machine: String::new(), path });
    c.wait(|e| matches!(e, Event::Folders { request, .. } if *request == phone));
    assert!(!c.seen.iter().any(|e| matches!(e, Event::Folders { request, .. } if *request == window)), "{:#?}", c.seen);
    assert!(!h.history().iter().any(|e| matches!(e, Event::Folders { request, .. } if *request == phone)));
}

#[test]
fn what_a_computer_lets_this_one_do_is_asked_again() {
    let port = free_port();
    let pc = host(port, &[]);
    pc.send(Command::PairDevice { may: None });
    let shown = view(&pc, |view| view.pairing.is_some()).pairing.unwrap();
    let mut link = PairingLink::parse(&shown.link).unwrap();
    link.direct = vec![format!("127.0.0.1:{port}")];
    let laptop = host(free_port(), &[]);
    laptop.send(Command::PairWithHost { link: link.to_url() });
    let pc_key = host_key(&pc).to_string();
    view(&laptop, |view| view.paired.iter().any(|p| p.key == pc_key && p.allows == Some(Allows::PHONE)));
    let laptop_key = view(&pc, |view| !view.paired.is_empty()).paired[0].key.clone();

    // The PC lets the laptop use its files as well: asked again, the laptop knows.
    pc.send(Command::SetAllows { key: laptop_key.clone(), may: Allows { steer: true, files: true, projects: true } });
    laptop.send(Command::CheckComputers);
    view(&laptop, |view| view.paired.iter().any(|p| p.key == pc_key && p.allows == Some(Allows { steer: true, files: true, projects: true }) && p.said.is_none()));
    let kept = Config::load(&laptop.config_file()).remote_hosts.into_iter().find(|host| host.key.to_string() == pc_key).unwrap();
    assert_eq!(kept.allows, Some(Allows { steer: true, files: true, projects: true }));
    assert!(kept.id.is_some());

    // And when it lets it do nothing, that is known too.
    pc.send(Command::SetAllows { key: laptop_key, may: Allows::default() });
    laptop.send(Command::CheckComputers);
    view(&laptop, |view| view.paired.iter().any(|p| p.key == pc_key && p.allows == Some(Allows::default()) && p.said.is_none()));
}

/// Something that answers every byte with itself at `socket`, in place of the machine service.
fn echo_at(socket: &std::path::Path) {
    use std::io::{Read, Write};
    std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
    let listener = std::os::unix::net::UnixListener::bind(socket).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            std::thread::spawn(move || {
                let mut buffer = [0u8; 4096];
                while let Ok(n) = stream.read(&mut buffer) {
                    if n == 0 || stream.write_all(&buffer[..n]).is_err() {
                        return;
                    }
                }
            });
        }
    });
}

type Raw = (kapelle_core::access::noise::Receiver<tokio::io::ReadHalf<tokio::net::TcpStream>>, kapelle_core::access::noise::Sender<tokio::io::WriteHalf<tokio::net::TcpStream>>);

/// A connection for `purpose` as `me` to the host on `port`: welcomed, or refused with why.
async fn raw_hello(port: u16, me: &Identity, purpose: kapelle_core::access::Purpose) -> Result<Raw, String> {
    raw_hello_offering(port, me, purpose, &[]).await.map(|(raw, _)| raw)
}

/// As `raw_hello`, offering `codecs`: the connection, and the one the welcome picked.
async fn raw_hello_offering(port: u16, me: &Identity, purpose: kapelle_core::access::Purpose, codecs: &[&str]) -> Result<(Raw, Option<String>), String> {
    use kapelle_core::access::{Hello, Incoming, Message, noise};
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let (_, transport) = noise::handshake(&mut stream, me, true).await.unwrap();
    let (r, w) = tokio::io::split(stream);
    let (mut receiver, mut sender) = noise::split(transport, r, w);
    let hello = Hello { protocol: 1, name: "laptop".into(), client: "test".into(), pair: None, codecs: codecs.iter().map(|codec| codec.to_string()).collect(), reach: None, asking: false, purpose, show: None, id: None, lean: false, resume: None };
    sender.send(&Message::Hello(hello)).await.unwrap();
    match receiver.recv().await.unwrap() {
        Some(Incoming::Message(Message::Welcome(welcome))) => Ok(((receiver, sender), welcome.codec)),
        Some(Incoming::Message(Message::Refused { reason })) => Err(reason),
        other => panic!("neither a welcome nor a refusal: {other:?}"),
    }
}

/// Sends `bytes` on a work connection and reads what comes back, at most a few seconds.
async fn round_trip(raw: &mut Raw, bytes: &[u8]) -> Option<Vec<u8>> {
    raw.1.send_bytes(bytes).await.ok()?;
    tokio::time::timeout(Duration::from_secs(5), raw.0.recv_bytes()).await.ok()?.ok()?
}

#[test]
fn a_work_connection_is_piped_to_the_machine_service() {
    use kapelle_core::access::Purpose;
    let me = Identity::generate();
    let port = free_port();
    let h = host_allowing(port, &me, Allows { steer: false, files: true, projects: false });
    echo_at(&h.paths().remote_socket());
    host_key(&h);
    runtime().block_on(async {
        let mut raw = raw_hello(port, &me, Purpose::Work).await.expect("welcomed for work");
        assert_eq!(round_trip(&mut raw, b"hello there").await.as_deref(), Some(&b"hello there"[..]));
        // Events of the host's aren't for it: what comes next is what it sent, nothing else.
        h.send(Command::RenameProject { project: h.project(), title: "renamed".into() });
        h.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects[0].title == "renamed"));
        assert_eq!(round_trip(&mut raw, b"x").await.as_deref(), Some(&b"x"[..]));
    });
    view(&h, |view| view.paired.iter().any(|p| p.connected == 1));
}

#[test]
fn a_work_connection_is_compressed_when_both_sides_can() {
    use kapelle_core::access::{Purpose, deflate};
    let me = Identity::generate();
    let port = free_port();
    let h = host_allowing(port, &me, Allows { steer: false, files: true, projects: false });
    echo_at(&h.paths().remote_socket());
    host_key(&h);
    runtime().block_on(async {
        // What a laptop from before it offers gets the bytes as they are (`raw_hello`).
        let (_, none) = raw_hello_offering(port, &me, Purpose::Work, &["kwire1"]).await.unwrap();
        assert_eq!(none, None);
        let (mut raw, codec) = raw_hello_offering(port, &me, Purpose::Work, &["deflate", "kwire1"]).await.unwrap();
        assert_eq!(codec.as_deref(), Some("deflate"));
        let mut streams = deflate::Work::new(codec.as_deref());
        for _ in 0..20 {
            // As much as either side sends at once.
            let bytes = b"a line of a tool's answer\n".repeat(2_400);
            let sent = streams.out(&bytes);
            assert!(sent.len() < bytes.len() / 20, "{} of {}", sent.len(), bytes.len());
            raw.1.send_bytes(&sent).await.unwrap();
            let mut back = Vec::new();
            while back.len() < bytes.len() {
                let piece = tokio::time::timeout(Duration::from_secs(5), raw.0.recv_bytes()).await.expect("in time").unwrap().expect("not ended");
                back.extend(streams.take(piece).unwrap());
            }
            assert!(back == bytes, "byte for byte");
        }
    });
}

#[test]
fn work_needs_files() {
    use kapelle_core::access::Purpose;
    let me = Identity::generate();
    let port = free_port();
    let h = host_allowing(port, &me, Allows::PHONE);
    echo_at(&h.paths().remote_socket());
    host_key(&h);
    let refused = runtime().block_on(raw_hello(port, &me, Purpose::Work)).err().expect("refused");
    assert!(refused.contains("use its files and commands"), "{refused}");
}

#[test]
fn turning_files_off_ends_work_connections() {
    use kapelle_core::access::Purpose;
    let me = Identity::generate();
    let key = me.key().to_string();
    let port = free_port();
    let h = host_allowing(port, &me, Allows { steer: true, files: true, projects: false });
    echo_at(&h.paths().remote_socket());
    host_key(&h);
    runtime().block_on(async {
        let mut work = raw_hello(port, &me, Purpose::Work).await.unwrap();
        assert!(round_trip(&mut work, b"one").await.is_some());
        h.send(Command::SetAllows { key, may: Allows { steer: true, files: false, projects: false } });
        let ended = tokio::time::timeout(Duration::from_secs(5), work.0.recv_bytes()).await.expect("it ends");
        assert!(matches!(ended, Ok(None) | Err(_)), "{ended:?}");
    });
}

#[test]
fn work_with_no_service_to_reach_is_refused_with_why() {
    use kapelle_core::access::Purpose;
    let me = Identity::generate();
    let port = free_port();
    let h = host_allowing(port, &me, Allows { steer: false, files: true, projects: false });
    host_key(&h);
    // Nothing listens where the machine service would, and nothing may start one.
    let refused = runtime().block_on(raw_hello(port, &me, Purpose::Work)).err().expect("refused");
    assert!(refused.contains("isn't running"), "{refused}");
    view(&h, |view| view.paired.iter().all(|p| p.connected == 0));
}

#[test]
fn a_stream_connection_is_refused_not_piped() {
    use kapelle_core::access::{Purpose, STREAM_REFUSED};
    let me = Identity::generate();
    let port = free_port();
    let h = host_allowing(port, &me, Allows { steer: true, files: true, projects: false });
    // A service there would echo what came: the stream's bytes aren't for it.
    echo_at(&h.paths().remote_socket());
    host_key(&h);
    let refused = runtime().block_on(raw_hello(port, &me, Purpose::Stream)).err().expect("refused");
    assert_eq!(refused, STREAM_REFUSED);
    view(&h, |view| view.paired.iter().all(|p| p.connected == 0));
}

/// This computer's machine service for `h`'s data, as `id`, on a thread of its own until the
/// sender is dropped.
pub(crate) fn machine_service_of(h: &Harness, id: Id, screens: &std::path::Path) -> tokio::sync::oneshot::Sender<()> {
    let mut config = kapelle_core::machine::server::ServerConfig::new(h.paths(), id);
    crate::machine_common::stand_in_screens(&mut config, screens);
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async move {
            let service = tokio::task::spawn_local(kapelle_core::machine::server::serve(config));
            let _ = stopped.await;
            service.abort();
        });
    });
    stop
}

#[test]
fn a_project_folder_on_a_paired_computer() {
    let port = free_port();
    let pc = host(port, &[]);
    let pc_id = kapelle_core::store::Store::open(&pc.paths().database()).unwrap().machine();
    let screens = tempfile::tempdir().unwrap();
    let _service = machine_service_of(&pc, pc_id, screens.path());
    let folder = pc.project_dir().join("sub");
    std::fs::create_dir(&folder).unwrap();
    pc.send(Command::PairDevice { may: Some(Allows { steer: true, files: true, projects: false }) });
    let shown = view(&pc, |view| view.pairing.is_some()).pairing.unwrap();
    let mut link = PairingLink::parse(&shown.link).unwrap();
    link.direct = vec![format!("127.0.0.1:{port}")];

    let laptop = host(free_port(), &[]);
    laptop.send(Command::PairWithHost { link: link.to_url() });
    // It lets this computer use its files: it is a computer that holds folders here.
    let machines = laptop.wait(|e| matches!(e, Event::Machines { machines, .. } if machines.iter().any(|m| m.id == Some(pc_id))));
    let Event::Machines { machines, .. } = machines else { unreachable!() };
    let name = machines.iter().find(|m| m.id == Some(pc_id)).unwrap().name.clone();
    let config = Config::load(&laptop.config_file());
    let machine = config.machines.iter().find(|m| m.name == name).unwrap();
    assert_eq!((machine.ssh.as_str(), machine.paired), ("", Some(host_key(&pc))));

    let request = Id::new();
    laptop.send(Command::ListFolders { request, machine: name.clone(), path: pc.project_dir().display().to_string() });
    let listed = laptop.wait(|e| matches!(e, Event::Folders { request: r, .. } if *r == request));
    assert!(matches!(&listed, Event::Folders { folders, problem: None, .. } if folders.iter().any(|f| f == "sub")), "{listed:?}");
    laptop.send(Command::AddProject { path: folder.clone(), profile: None, machine: Some(name), screen: false });
    laptop.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.iter().any(|p| p.path == folder && p.machine == pc_id)));
}

#[test]
fn a_paired_computer_out_of_reach_is_reached_over_ssh() {
    let pc = crate::machine_common::Pc::start(Id::new());
    let folder = pc.folder("code");
    std::fs::create_dir(folder.join("sub")).unwrap();
    // Paired, at an address where nothing listens; reached over ssh as `pc` too.
    let key = Identity::generate().key();
    let config = json!({
        "machines": [{ "name": "PC", "ssh": "pc", "paired": key.to_string() }],
        "remoteHosts": [{ "name": "PC", "key": key.to_string(), "direct": [format!("127.0.0.1:{}", free_port())] }],
    });
    let laptop = Harness::with_config("turn", config, pc.dialer());
    let request = Id::new();
    laptop.send(Command::ListFolders { request, machine: "PC".into(), path: folder.display().to_string() });
    let listed = laptop.wait(|e| matches!(e, Event::Folders { request: r, .. } if *r == request));
    assert!(matches!(&listed, Event::Folders { folders, problem: None, .. } if folders.iter().any(|f| f == "sub")), "{listed:?}");
}

#[test]
fn a_phone_link_doesnt_open_files_to_a_work_hello() {
    use kapelle_core::access::{Hello, Incoming, Message, Purpose, noise};
    let port = free_port();
    let h = host(port, &[]);
    echo_at(&h.paths().remote_socket());
    h.send(Command::PairDevice { may: None });
    let shown = view(&h, |view| view.pairing.is_some()).pairing.unwrap();
    let secret = PairingLink::parse(&shown.link).unwrap().secret;
    let me = Identity::generate();
    let answer = runtime().block_on(async {
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let (_, transport) = noise::handshake(&mut stream, &me, true).await.unwrap();
        let (r, w) = tokio::io::split(stream);
        let (mut receiver, mut sender) = noise::split(transport, r, w);
        let hello = Hello { protocol: 1, name: "phone".into(), client: "test".into(), pair: Some(secret), codecs: Vec::new(), reach: None, asking: false, purpose: Purpose::Work, show: None, id: None, lean: false, resume: None };
        sender.send(&Message::Hello(hello)).await.unwrap();
        receiver.recv().await.unwrap()
    });
    assert!(matches!(&answer, Some(Incoming::Message(Message::Refused { reason })) if reason.contains("use its files")), "{answer:?}");
}

#[test]
fn a_computer_that_lets_only_files_is_learned_by_a_check() {
    let port = free_port();
    let pc = host(port, &[]);
    pc.send(Command::PairDevice { may: None });
    let shown = view(&pc, |view| view.pairing.is_some()).pairing.unwrap();
    let mut link = PairingLink::parse(&shown.link).unwrap();
    link.direct = vec![format!("127.0.0.1:{port}")];
    let laptop = host(free_port(), &[]);
    laptop.send(Command::PairWithHost { link: link.to_url() });
    let pc_key = host_key(&pc);
    view(&laptop, |view| view.paired.iter().any(|p| p.key == pc_key.to_string() && p.allows.is_some()));
    let laptop_key = view(&pc, |view| !view.paired.is_empty()).paired[0].key.clone();
    // Folders there, agents here: files without steering.
    pc.send(Command::SetAllows { key: laptop_key, may: Allows { steer: false, files: true, projects: false } });
    laptop.send(Command::CheckComputers);
    view(&laptop, |view| view.paired.iter().any(|p| p.key == pc_key.to_string() && p.allows == Some(Allows { steer: false, files: true, projects: false }) && p.said.is_none()));
    laptop.seen_or_wait(|e| matches!(e, Event::Machines { machines, .. } if !machines.is_empty()));
    assert!(Config::load(&laptop.config_file()).machines.iter().any(|m| m.paired == Some(pc_key)));
}

#[test]
fn editing_a_computer_keeps_its_paired_way() {
    let key = Identity::generate().key();
    let config = json!({ "machines": [{ "name": "PC", "ssh": "rtx", "paired": key.to_string() }] });
    let h = Harness::with_config("turn", config, service::ssh_dialer());
    h.send(Command::EditMachine { name: "PC".into(), new_name: "Desk".into(), ssh: "rtx".into(), data: None });
    h.wait(|e| matches!(e, Event::Machines { machines, .. } if machines.iter().any(|m| m.name == "Desk")));
    let kept = Config::load(&h.config_file()).machines;
    assert_eq!((kept[0].name.as_str(), kept[0].paired), ("Desk", Some(key)));
}

#[test]
fn a_new_pairing_reaches_a_link_already_made() {
    let port = free_port();
    let pc = host(port, &[]);
    let pc_id = kapelle_core::store::Store::open(&pc.paths().database()).unwrap().machine();
    let screens = tempfile::tempdir().unwrap();
    let _service = machine_service_of(&pc, pc_id, screens.path());
    let pc_key = host_key(&pc);
    // The laptop knows the PC at an address where it no longer is.
    let config = json!({
        "remoteAccess": { "enabled": true, "listen": format!("127.0.0.1:{}", free_port()) },
        "machines": [{ "name": "PC", "ssh": "", "paired": pc_key.to_string(), "id": pc_id }],
        "remoteHosts": [{ "name": "PC", "key": pc_key.to_string(), "direct": [format!("127.0.0.1:{}", free_port())] }],
    });
    let laptop = Harness::with_config("turn", config, service::ssh_dialer());
    let list = |laptop: &Harness| {
        let request = Id::new();
        laptop.send(Command::ListFolders { request, machine: "PC".into(), path: pc.project_dir().display().to_string() });
        laptop.wait(|e| matches!(e, Event::Folders { request: r, .. } if *r == request))
    };
    // Asked once, so that its link is made, dialing the old address.
    laptop.send(Command::ListFolders { request: Id::new(), machine: "PC".into(), path: String::new() });
    // Paired again, with where it is now: the link dials there.
    pc.send(Command::PairDevice { may: Some(Allows { steer: true, files: true, projects: false }) });
    let shown = view(&pc, |view| view.pairing.is_some()).pairing.unwrap();
    let mut link = PairingLink::parse(&shown.link).unwrap();
    link.direct = vec![format!("127.0.0.1:{port}")];
    laptop.send(Command::PairWithHost { link: link.to_url() });
    view(&laptop, |view| view.paired_with_host.as_deref().is_some_and(|said| said.starts_with("Paired")));
    laptop.send(Command::ReconnectMachine { name: "PC".into() });
    laptop.wait(|e| matches!(e, Event::Machines { machines, .. } if machines.iter().any(|m| m.name == "PC" && m.connected)));
    assert!(matches!(list(&laptop), Event::Folders { problem: None, .. }));
}
