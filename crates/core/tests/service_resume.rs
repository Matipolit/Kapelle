//! Remote access over a connection that breaks: a client goes on where it was, against a real
//! service, through a proxy that swallows and cuts.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use kapelle_core::access::kwire::Said;
use kapelle_core::access::steady::{More, Speaker, Steady, talk};
use kapelle_core::access::{Hello, Identity, Incoming, Key, Message, Resume, Welcome, noise};
use kapelle_core::model::{Id, ItemBody, PermissionMode, ThreadState};
use kapelle_core::protocol::{Command, Event};
use serde_json::{Value, json};

use crate::common::*;
use crate::service_access::{Client, free_port, host, host_in, host_key, host_of, replied, view};

/// Between a client and its host: what goes through it can be swallowed, each way, and every
/// connection cut at once.
struct Proxy {
    port: u16,
    /// Bytes to the host, and to the client, are read and dropped.
    swallow: [Arc<AtomicBool>; 2],
    /// Takes nobody.
    down: Arc<AtomicBool>,
    to_client: Arc<AtomicUsize>,
    open: Arc<Mutex<Vec<TcpStream>>>,
}

impl Proxy {
    fn to(host: u16) -> Proxy {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy = Proxy { port: listener.local_addr().unwrap().port(), swallow: Default::default(), down: Default::default(), to_client: Default::default(), open: Default::default() };
        let (swallow, down, count, open) = (proxy.swallow.clone(), proxy.down.clone(), proxy.to_client.clone(), proxy.open.clone());
        std::thread::spawn(move || {
            for client in listener.incoming() {
                let Ok(client) = client else { return };
                if down.load(Ordering::SeqCst) {
                    continue;
                }
                let Ok(there) = TcpStream::connect(("127.0.0.1", host)) else { continue };
                open.lock().unwrap().extend([client.try_clone().unwrap(), there.try_clone().unwrap()]);
                pump(client.try_clone().unwrap(), there.try_clone().unwrap(), swallow[0].clone(), Default::default());
                pump(there, client, swallow[1].clone(), count.clone());
            }
        });
        proxy
    }

    /// Breaks every connection; what was swallowed is lost with them.
    fn cut(&self) {
        for stream in self.open.lock().unwrap().drain(..) {
            let _ = stream.shutdown(Shutdown::Both);
        }
        self.swallow.iter().for_each(|swallow| swallow.store(false, Ordering::SeqCst));
    }

    fn sent(&self) -> usize {
        self.to_client.load(Ordering::SeqCst)
    }
}

fn pump(mut from: TcpStream, mut to: TcpStream, swallow: Arc<AtomicBool>, count: Arc<AtomicUsize>) {
    std::thread::spawn(move || {
        let mut buffer = [0u8; 16 * 1024];
        while let Ok(n @ 1..) = from.read(&mut buffer) {
            if swallow.load(Ordering::SeqCst) {
                continue;
            }
            count.fetch_add(n, Ordering::SeqCst);
            if to.write_all(&buffer[..n]).is_err() {
                break;
            }
        }
        let _ = to.shutdown(Shutdown::Both);
    });
}

/// A host, and a client of it through a proxy with the thread `t` open and one message in it.
fn talking() -> (Harness, Proxy, Client, Id, Key) {
    let me = Identity::generate();
    let (key, port) = (me.key(), free_port());
    let h = host(port, &[&me]);
    let proxy = Proxy::to(port);
    let mut c = Client::connect(host_of(host_key(&h), proxy.port), me);
    c.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.iter().any(|p| p.id == h.project())));
    let t = Id::new();
    c.send(Command::OpenThread { thread: t });
    c.wait(|e| matches!(e, Event::ThreadOpened { thread, .. } if *thread == t));
    c.send(send(t, h.project(), "from afar"));
    c.wait(|e| replied(e, "one"));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    (h, proxy, c, t, key)
}

/// The connection is seen to break, and is there again; what came from the break on.
fn back(c: &mut Client) {
    c.forget();
    c.wait(|e| matches!(e, Event::RemoteHost { connected: false, .. }));
    c.wait(|e| matches!(e, Event::RemoteHost { connected: true, .. }));
}

fn said(event: &Event, words: &str) -> bool {
    matches!(event, Event::ItemAdded { item } if matches!(&item.body, ItemBody::UserMessage { text } if text == words))
}

/// How many times the thread has `words` from the user.
fn times(c: &mut Client, t: Id, words: &str) -> usize {
    c.send(Command::ReadItems { thread: t, before: None, rows: 100 });
    let Event::ItemsRead { items, .. } = c.wait(|e| matches!(e, Event::ItemsRead { .. })) else { unreachable!() };
    items.iter().filter(|item| matches!(&item.body, ItemBody::UserMessage { text } if text == words)).count()
}

#[test]
fn a_connection_that_broke_goes_on_where_it_was() {
    let (h, proxy, mut c, t, _) = talking();
    let before = proxy.sent();
    proxy.down.store(true, Ordering::SeqCst);
    proxy.cut();
    // While it is away it isn't counted as connected, and what happens is kept for it.
    view(&h, |view| view.paired.iter().all(|p| p.connected == 0));
    h.send(Command::RenameProject { project: h.project(), title: "between".into() });
    h.send(Command::RenameProject { project: h.project(), title: "renamed".into() });
    h.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.iter().any(|p| p.title == "renamed")));
    proxy.down.store(false, Ordering::SeqCst);
    back(&mut c);
    c.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.iter().any(|p| p.title == "renamed")));
    view(&h, |view| view.paired.iter().any(|p| p.connected == 1));
    // Its thread is still open there.
    c.send(send(t, h.project(), "again"));
    c.wait(|e| said(e, "again"));
    c.wait(|e| replied(e, "one"));
    // Nothing started over, and the sidebar came once for the two changes.
    assert!(!c.seen().iter().any(|e| matches!(e, Event::ThreadOpened { .. } | Event::Providers { .. } | Event::Settings { .. })), "{:#?}", c.seen());
    assert!(!c.seen().iter().any(|e| matches!(e, Event::Sidebar { projects, .. } if projects.iter().any(|p| p.title == "between"))));
    let cost = proxy.sent() - before;
    assert!(cost < 3_000, "coming back and a turn took {cost} bytes");
}

#[test]
fn a_message_sent_as_the_connection_breaks_is_said_once() {
    let (h, proxy, mut c, t, _) = talking();
    // It never got there.
    proxy.swallow[0].store(true, Ordering::SeqCst);
    c.send(send(t, h.project(), "swallowed"));
    std::thread::sleep(Duration::from_millis(300));
    proxy.cut();
    back(&mut c);
    c.wait(|e| said(e, "swallowed"));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    // It got there, and the word of that didn't come back.
    proxy.swallow[1].store(true, Ordering::SeqCst);
    c.send(send(t, h.project(), "unconfirmed"));
    h.wait_thread(t, |v| v.state == ThreadState::Working);
    std::thread::sleep(Duration::from_millis(300));
    proxy.cut();
    back(&mut c);
    c.wait(|e| said(e, "unconfirmed"));
    assert_eq!([times(&mut c, t, "swallowed"), times(&mut c, t, "unconfirmed")], [1, 1]);
}

#[test]
fn a_message_the_host_may_not_have_is_handed_back_when_it_starts_anew() {
    let (h, proxy, mut c, t, _) = talking();
    proxy.swallow[0].store(true, Ordering::SeqCst);
    c.send(send(t, h.project(), "lost?"));
    std::thread::sleep(Duration::from_millis(300));
    // The host lets everyone go, and with them their places.
    let mut access = view(&h, |view| view.enabled);
    h.send(Command::SetRemoteAccess { enabled: false, listen: access.listen.clone(), relay: None });
    access = view(&h, |view| !view.enabled);
    proxy.cut();
    h.send(Command::SetRemoteAccess { enabled: true, listen: access.listen, relay: None });
    let failed = c.wait(|e| matches!(e, Event::SendFailed { .. }));
    assert!(matches!(&failed, Event::SendFailed { thread, text, message, .. } if *thread == t && text == "lost?" && message.contains("may not have arrived")), "{failed:?}");
    // It started anew: the thread is opened again, and the message isn't in it.
    c.wait(|e| matches!(e, Event::ThreadOpened { thread, .. } if *thread == t));
    assert_eq!(times(&mut c, t, "lost?"), 0);
}

#[test]
fn a_thread_opened_while_there_was_no_connection_is_the_one_open_after() {
    let (h, proxy, mut c, _, _) = talking();
    proxy.down.store(true, Ordering::SeqCst);
    c.forget();
    proxy.cut();
    c.wait(|e| matches!(e, Event::RemoteHost { connected: false, .. }));
    // And what is said meanwhile is said once there is a connection.
    let other = Id::new();
    c.send(Command::OpenThread { thread: other });
    c.send(send(other, h.project(), "in the tunnel"));
    std::thread::sleep(Duration::from_millis(100));
    proxy.down.store(false, Ordering::SeqCst);
    c.wait(|e| matches!(e, Event::ThreadOpened { thread, .. } if *thread == other));
    c.wait(|e| said(e, "in the tunnel"));
    assert_eq!(times(&mut c, other, "in the tunnel"), 1);
    assert!(!c.seen().iter().any(|e| matches!(e, Event::SendFailed { .. })));
}

/// Retry, in a window: another client takes the place of the one that waits for its next try.
#[test]
fn a_message_outlives_the_client_it_was_given_to() {
    let me = Identity::generate();
    let port = free_port();
    let h = host(port, &[&me]);
    let (proxy, place) = (Proxy::to(port), Default::default());
    let there = host_of(host_key(&h), proxy.port);
    let mut c = Client::connect_in(&place, there.clone(), me.clone());
    let t = Id::new();
    c.send(Command::OpenThread { thread: t });
    c.wait(|e| matches!(e, Event::ThreadOpened { .. }));
    proxy.down.store(true, Ordering::SeqCst);
    proxy.cut();
    c.wait(|e| matches!(e, Event::RemoteHost { connected: false, .. }));
    c.send(send(t, h.project(), "before Retry"));
    std::thread::sleep(Duration::from_millis(100));
    let mut next = Client::connect_in(&place, there, me);
    next.send(Command::OpenThread { thread: t });
    proxy.down.store(false, Ordering::SeqCst);
    drop(c);
    next.wait(|e| said(e, "before Retry") || matches!(e, Event::ThreadOpened { items, .. } if !items.is_empty()));
    h.wait_thread(t, |v| v.state == ThreadState::Active);
    assert_eq!(times(&mut next, t, "before Retry"), 1);
}

#[test]
fn a_device_removed_while_away_cant_come_back() {
    let (h, proxy, mut c, _, key) = talking();
    proxy.down.store(true, Ordering::SeqCst);
    proxy.cut();
    view(&h, |view| view.paired.iter().all(|p| p.connected == 0));
    h.send(Command::RemoveDevice { key: key.to_string() });
    view(&h, |view| view.paired.is_empty());
    proxy.down.store(false, Ordering::SeqCst);
    c.wait(|e| matches!(e, Event::RemoteHost { connected: false, reason: Some(reason), .. } if reason.contains("isn't paired")));
}

/// A host for the app's `LiveHostTest`, with the fake `claude`, whose connections are all cut every
/// `PHONE_CUT_MS` (2000): `PHONE_LINK=<file> cargo test … a_host_for_a_phone -- --ignored` writes
/// the pairing link there and serves until the file is deleted, three minutes at most. The titles
/// that test gives its thread, "step 1" and on, must have come once each and in order.
#[test]
#[ignore = "PHONE_LINK=<file>"]
fn a_host_for_a_phone() {
    let file = std::path::PathBuf::from(std::env::var("PHONE_LINK").expect("PHONE_LINK"));
    let port = free_port();
    // `PHONE_SCENARIO=lean PHONE_ADDRESS=10.0.2.2` to look at rows on an emulator.
    let given = |name: &str, or: &str| std::env::var(name).unwrap_or_else(|_| or.into());
    let h = host_in(&given("PHONE_SCENARIO", "turn"), port, &[]);
    let proxy = Proxy::to(port);
    h.send(Command::PairDevice { may: None });
    let mut link = kapelle_core::access::pairing::PairingLink::parse(&view(&h, |view| view.pairing.is_some()).pairing.unwrap().link).unwrap();
    link.direct = vec![format!("{}:{}", given("PHONE_ADDRESS", "127.0.0.1"), proxy.port)];
    std::fs::write(&file, link.to_url()).unwrap();
    let every = Duration::from_millis(given("PHONE_CUT_MS", "2000").parse().unwrap());
    let (mut cuts, started) = (0, std::time::Instant::now());
    while file.exists() && started.elapsed() < Duration::from_secs(180) {
        std::thread::sleep(every);
        proxy.cut();
        cuts += 1;
    }
    h.send(Command::RenameProject { project: h.project(), title: "the end".into() });
    h.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.iter().any(|p| p.title == "the end")));
    let mut titles: Vec<String> = Vec::new();
    for event in h.history() {
        let Event::Sidebar { threads, .. } = event else { continue };
        for title in threads.into_iter().map(|view| view.thread.title).filter(|title| title.starts_with("step ")) {
            if titles.last() != Some(&title) {
                titles.push(title);
            }
        }
    }
    println!("cut {cuts} times; {} bytes to the phone; {} steps", proxy.sent(), titles.len());
    assert_eq!(titles, (1..=titles.len()).map(|n| format!("step {n}")).collect::<Vec<_>>());
}

#[test]
fn an_item_is_read_by_itself() {
    let (_h, _proxy, mut c, t, _) = talking();
    c.send(Command::ReadItems { thread: t, before: None, rows: 1 });
    let Event::ItemsRead { items: last, .. } = c.wait(|e| matches!(e, Event::ItemsRead { .. })) else { unreachable!() };
    c.send(Command::ReadItem { thread: t, item: last[0].id });
    assert_eq!(c.wait(|e| matches!(e, Event::ItemRead { .. })), Event::ItemRead { thread: t, items: last });
    c.send(Command::ReadItem { thread: t, item: Id::new() });
    assert_eq!(c.wait(|e| matches!(e, Event::ItemRead { .. })), Event::ItemRead { thread: t, items: Vec::new() });
}

/// The app, as far as a host sees: a lean client, what it says and what it was sent, as JSON.
struct Phone {
    say: tokio::sync::mpsc::UnboundedSender<Command>,
    got: std::sync::mpsc::Receiver<Value>,
}

struct Speaking {
    say: tokio::sync::mpsc::UnboundedReceiver<Command>,
    waiting: Vec<Command>,
    got: std::sync::mpsc::Sender<Value>,
}

impl Speaker for Speaking {
    async fn more(&mut self) -> More {
        match self.say.recv().await {
            Some(command) => {
                self.waiting.push(command);
                More::Yes
            }
            None => More::Done,
        }
    }
    fn waiting(&self) -> bool {
        !self.waiting.is_empty()
    }
    fn urgent(&self) -> bool {
        true
    }
    fn take(&mut self) -> Vec<Value> {
        self.waiting.drain(..).map(|command| json!({ "command": command })).collect()
    }
    fn heard(&mut self, said: Said) {
        let _ = self.got.send(said.into_message()["event"].take());
    }
}

impl Phone {
    fn connect(port: u16, me: Identity) -> Phone {
        let ((say, said), (got, gets)) = (tokio::sync::mpsc::unbounded_channel(), std::sync::mpsc::channel());
        std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
                let ((mut receiver, mut sender), _) = hello_as(port, &me, None, true).await;
                talk(&mut Steady::new(true), &mut receiver, &mut sender, &mut Speaking { say: said, waiting: Vec::new(), got }).await
            })
        });
        Phone { say, got: gets }
    }

    /// The events up to the first that is `wanted`, which is the last of them.
    fn until(&self, wanted: impl Fn(&Value) -> bool) -> Vec<Value> {
        let mut seen = Vec::new();
        loop {
            seen.push(self.got.recv_timeout(Duration::from_secs(20)).unwrap_or_else(|_| panic!("the phone wasn't sent what it waited for; it got {seen:#?}")));
            if wanted(seen.last().unwrap()) {
                return seen;
            }
        }
    }
}

#[test]
fn a_phone_is_sent_what_it_shows_and_the_rest_when_it_asks() {
    let (me, port) = (Identity::generate(), free_port());
    let h = host_in("lean", port, &[&me]);
    host_key(&h);
    let phone = Phone::connect(port, me);
    phone.until(|e| e["type"] == "sidebar");
    let t = Id::new();
    phone.say.send(Command::OpenThreadEnd { thread: t, rows: 150 }).unwrap();
    let mut hi = send(t, h.project(), "tidy up");
    let Command::Send { permission_mode, .. } = &mut hi else { unreachable!() };
    *permission_mode = PermissionMode::Ask;
    phone.say.send(hi).unwrap();

    // Up to what the subagent asks: neither what the command printed nor what the subagent did.
    let is_ask = |e: &Value| e["item"]["body"]["kind"] == "approval";
    let seen = phone.until(is_ask);
    let items: Vec<&Value> = seen.iter().filter_map(|e| e.get("item").filter(|item| item.is_object())).collect();
    let tool = |title: &str| items.iter().rev().find(|item| item["body"]["title"].as_str().is_some_and(|known| known.contains(title))).unwrap_or_else(|| panic!("no {title}: {items:#?}"));
    let (tests, agent) = (tool("cargo test"), tool("Tidy the notes"));
    assert!(tests["body"].get("output").is_none() && tests["body"]["more"] == true, "{tests}");
    assert!(!seen.iter().any(|e| e.to_string().contains("41 passed") || e.to_string().contains("ls notes") || e.to_string().contains("Two notes")));
    // The approval is under the row there is to show it under.
    let ask = items.last().unwrap();
    assert_eq!(ask["parent"], agent["id"]);

    // Unfolded, they come.
    let id = |item: &Value| item["id"].as_str().unwrap().parse::<Id>().unwrap();
    let read = |item: &Value| {
        phone.say.send(Command::ReadItem { thread: t, item: id(item) }).unwrap();
        phone.until(|e| e["type"] == "itemRead").pop().unwrap()["items"].as_array().unwrap().clone()
    };
    assert!(read(tests)[0]["body"]["output"].as_str().unwrap().contains("41 passed"));
    let steps = read(agent);
    assert_eq!(steps[0]["id"], agent["id"]);
    assert!(steps.iter().any(|item| item["body"]["text"] == "Two notes, one of them empty."), "{steps:#?}");
    let ls = steps.iter().find(|item| item["body"]["title"].as_str().is_some_and(|title| title.contains("ls notes"))).unwrap();
    assert!(ls["body"].get("output").is_none());
    assert!(read(ls)[0]["body"]["output"].as_str().unwrap().contains("a.txt"));

    // Answered, it is told so, and what the unfolded subagent does next comes.
    phone.say.send(Command::AnswerApproval { thread: t, item: id(ask), allow: true }).unwrap();
    let after = phone.until(|e| e["item"]["body"]["text"] == "Tidied: one empty note is gone.");
    assert!(after.iter().any(|e| is_ask(e) && e["item"]["body"]["state"] == "allowed"), "{after:#?}");
    assert!(after.iter().any(|e| e["item"]["body"]["title"].as_str().is_some_and(|title| title.contains("rm notes")) && e["item"]["body"]["status"] == "done"), "{after:#?}");
}

type Raw = (noise::Receiver<tokio::io::ReadHalf<tokio::net::TcpStream>>, noise::Sender<tokio::io::WriteHalf<tokio::net::TcpStream>>);

async fn hello(port: u16, me: &Identity, resume: Option<Resume>) -> (Raw, Welcome) {
    hello_as(port, me, resume, false).await
}

/// Whether the host hangs up on that hello without an answer.
async fn hello_refused(port: u16, me: &Identity, resume: Option<Resume>) -> bool {
    matches!(said_hello(port, me, resume, false).await.0.recv_bytes().await, Ok(None) | Err(_))
}

async fn hello_as(port: u16, me: &Identity, resume: Option<Resume>, lean: bool) -> (Raw, Welcome) {
    let mut raw = said_hello(port, me, resume, lean).await;
    let Some(Incoming::Message(Message::Welcome(welcome))) = raw.0.recv().await.unwrap() else { panic!("no welcome") };
    (raw, welcome)
}

async fn said_hello(port: u16, me: &Identity, resume: Option<Resume>, lean: bool) -> Raw {
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let (_, transport) = noise::handshake(&mut stream, me, true).await.unwrap();
    let (r, w) = tokio::io::split(stream);
    let (receiver, mut sender) = noise::split(transport, r, w);
    let hello = Hello { protocol: 1, name: "raw".into(), client: "test".into(), pair: None, codecs: vec!["kwire2".into(), "kwire1".into()], reach: None, asking: false, purpose: Default::default(), show: None, id: None, lean, resume };
    sender.send(&Message::Hello(hello)).await.unwrap();
    (receiver, sender)
}

/// A phone that changed networks is back before its host knows that its old connection is dead.
#[test]
fn a_new_connection_takes_over_from_one_still_there() {
    let (me, other) = (Identity::generate(), Identity::generate());
    let port = free_port();
    let h = host(port, &[&me, &other]);
    host_key(&h);
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
        let (mut first, welcome) = hello(port, &me, None).await;
        assert_eq!((welcome.codec.as_deref(), welcome.resumed), (Some("kwire2"), None));
        let session = welcome.session.expect("a token");
        // Another key has no use for it, nor has a place that never was.
        let resume = |turn: u64, have: u64| Some(Resume { session: session.clone(), have, turn });
        let (_, theirs) = hello(port, &other, resume(1, 0)).await;
        assert!(theirs.resumed.is_none() && theirs.session.is_some_and(|theirs| theirs != session));
        let (mut second, again) = hello(port, &me, resume(2, 0)).await;
        assert_eq!((again.resumed, again.session.as_ref(), again.allows), (Some(0), Some(&session), welcome.allows));
        // The first is let go.
        let ended = tokio::time::timeout(Duration::from_secs(5), async { while let Ok(Some(_)) = first.0.recv_piece().await {} }).await;
        assert!(ended.is_ok());
        // A hello said before, and held up on its way, takes nothing from the one there is.
        assert!(tokio::time::timeout(Duration::from_secs(5), hello_refused(port, &me, resume(1, 0))).await.unwrap(), "it is let go with no word");
        let still = tokio::time::timeout(Duration::from_millis(300), async { while let Ok(Some(_)) = second.0.recv_piece().await {} }).await;
        assert!(still.is_err(), "the later one goes on");
        // More had than was ever said: a new one, and that one is gone.
        let (_, anew) = hello(port, &me, resume(3, 1 << 40)).await;
        assert!(anew.resumed.is_none() && anew.session.as_ref() != Some(&session));
        let (_, gone) = hello(port, &me, resume(4, 0)).await;
        assert_eq!(gone.resumed, None);
    });
}
