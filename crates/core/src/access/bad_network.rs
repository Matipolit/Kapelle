//! A bad mobile network, simulated: a pipe with a bandwidth, a delay and cuts, for tests under
//! tokio's paused time, where minutes of waiting take no time at all.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, ReadHalf, WriteHalf, duplex};
use tokio::sync::mpsc::unbounded_channel;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep_until};

use super::Identity;
use super::noise::{self, Receiver, Sender};

/// What a packet carries at most, and what TCP and IP add to each (with timestamps).
const PACKET: usize = 1348;
pub const PACKET_COST: u64 = 52;

#[derive(Clone, Copy)]
pub struct Network {
    /// Bytes a second, each way.
    pub speed: u64,
    /// One way.
    pub delay: Duration,
}

/// EDGE at the edge of its cell.
pub const POOR: Network = Network { speed: 6_000, delay: Duration::from_millis(400) };

/// What went over it, headers included.
#[derive(Clone, Default)]
pub struct Meter {
    pub down: Arc<AtomicU64>,
    pub up: Arc<AtomicU64>,
}

impl Meter {
    pub fn down(&self) -> u64 {
        self.down.load(Ordering::Relaxed)
    }
    pub fn up(&self) -> u64 {
        self.up.load(Ordering::Relaxed)
    }
}

/// A connection over the network: dropping `cut` breaks it off, for both sides at once.
pub struct Cut(Vec<JoinHandle<()>>);

impl Drop for Cut {
    fn drop(&mut self) {
        self.0.iter().for_each(JoinHandle::abort);
    }
}

fn carry(mut from: ReadHalf<DuplexStream>, mut to: WriteHalf<DuplexStream>, network: Network, meter: Arc<AtomicU64>) -> Vec<JoinHandle<()>> {
    let (packets, mut arriving) = unbounded_channel::<(Instant, Vec<u8>)>();
    let sending = crate::task::spawn(async move {
        let mut buffer = [0u8; PACKET];
        let mut free = Instant::now();
        while let Ok(n @ 1..) = from.read(&mut buffer).await {
            let cost = n as u64 + PACKET_COST;
            meter.fetch_add(cost, Ordering::Relaxed);
            free = free.max(Instant::now()) + Duration::from_micros(cost * 1_000_000 / network.speed);
            sleep_until(free).await;
            if packets.send((free + network.delay, buffer[..n].to_vec())).is_err() {
                return;
            }
        }
    });
    let receiving = crate::task::spawn(async move {
        while let Some((at, bytes)) = arriving.recv().await {
            sleep_until(at).await;
            if to.write_all(&bytes).await.is_err() {
                return;
            }
        }
        let _ = to.shutdown().await;
    });
    vec![sending, receiving]
}

/// The two ends of a connection over `network`: the client's, then the host's.
pub fn connection(network: Network, meter: &Meter) -> (DuplexStream, DuplexStream, Cut) {
    // As much as a kernel holds for a connection this slow.
    let (client, near) = duplex(32 * 1024);
    let (host, far) = duplex(32 * 1024);
    let ((near_r, near_w), (far_r, far_w)) = (tokio::io::split(near), tokio::io::split(far));
    let mut tasks = carry(near_r, far_w, network, meter.up.clone());
    tasks.extend(carry(far_r, near_w, network, meter.down.clone()));
    (client, host, Cut(tasks))
}

pub type End = (Receiver<ReadHalf<DuplexStream>>, Sender<WriteHalf<DuplexStream>>);

/// As `connection`, after the handshake.
pub async fn secured(network: Network, meter: &Meter) -> (End, End, Cut) {
    let (mut client, mut host, cut) = connection(network, meter);
    let (me, them) = (Identity::generate(), Identity::generate());
    let (c, h) = tokio::join!(noise::handshake(&mut client, &me, true), noise::handshake(&mut host, &them, false));
    let ((client_r, client_w), (host_r, host_w)) = (tokio::io::split(client), tokio::io::split(host));
    (noise::split(c.unwrap().1, client_r, client_w), noise::split(h.unwrap().1, host_r, host_w), cut)
}

/// Text that doesn't compress to nothing.
fn noise_text(bytes: usize) -> String {
    let mut n = 7u64;
    std::iter::repeat_with(|| {
        n = n.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        char::from(b'!' + (n >> 33) as u8 % 90)
    })
    .take(bytes)
    .collect()
}

/// kwire1 beside kwire2 over such networks, on a corpus of `tools/kwire-corpus.py`:
///
///     KWIRE_CORPUS=<file> cargo test -p kapelle-core --lib over_bad_networks -- --ignored --nocapture
mod measured {
    use super::*;
    use std::sync::Mutex;

    use serde_json::Value;
    use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
    use tokio::time::sleep;

    use crate::access::conversation::{Conversations, Resumed};
    use crate::access::kwire::Said;
    use crate::access::steady::{self, More, Speaker, Steady, talk};
    use crate::access::{Hello, Incoming, Key, Message, Resume, Welcome, client, host, kwire};
    use crate::model::{Id, Item};
    use crate::protocol::{Command, Event};

    /// What the service does with a corpus: greets a client, opens the thread, and tells of a turn
    /// in it, an event each 50 ms, as streamed text goes.
    struct Service {
        greeting: Vec<Event>,
        turn: Vec<Event>,
        /// The thread as it is now.
        thread: Mutex<(Id, Vec<Item>)>,
        latest_sidebar: Mutex<Option<Event>>,
        to_client: Mutex<Option<UnboundedSender<Event>>>,
    }

    const END: &str = "the end";

    impl Service {
        fn of(corpus: &str) -> Service {
            let events: Vec<Event> = corpus.lines().map(|line| serde_json::from_value(serde_json::from_str::<Value>(line).unwrap()["event"].clone()).unwrap()).collect();
            let at = events.iter().position(|event| matches!(event, Event::ThreadOpened { .. })).unwrap();
            let Event::ThreadOpened { items, .. } = events[at].clone() else { unreachable!() };
            let turn = events[at + 1..].to_vec();
            let thread = turn.iter().find_map(|event| if let Event::ItemAdded { item } = event { Some(item.thread) } else { None }).unwrap();
            // The turn goes on in the thread that was opened.
            let items = items.into_iter().map(|item| Item { thread, ..item }).collect();
            Service { greeting: events[..at].to_vec(), turn, thread: Mutex::new((thread, items)), latest_sidebar: Mutex::default(), to_client: Mutex::default() }
        }

        /// A client let in anew: what it is told first.
        fn admit(&self) -> UnboundedReceiver<Event> {
            let (sender, receiver) = unbounded_channel();
            for event in &self.greeting {
                let event = self.latest_sidebar.lock().unwrap().clone().filter(|_| matches!(event, Event::Sidebar { .. })).unwrap_or_else(|| event.clone());
                sender.send(event).unwrap();
            }
            *self.to_client.lock().unwrap() = Some(sender);
            receiver
        }

        fn opened(&self) {
            let (thread, items) = self.thread.lock().unwrap().clone();
            let last = items[items.len().saturating_sub(150)..].to_vec();
            self.tell(Event::ThreadOpened { thread, items: last, queue: Vec::new(), earlier: true });
        }

        fn tell(&self, event: Event) {
            if let Some(client) = &*self.to_client.lock().unwrap() {
                let _ = client.send(event);
            }
        }

        /// The turn, from the moment the client has the thread.
        async fn work(&self) {
            for event in &self.turn {
                {
                    let items = &mut self.thread.lock().unwrap().1;
                    match event {
                        Event::ItemAdded { item } => items.push(item.clone()),
                        Event::ItemChanged { item } => {
                            if let Some(known) = items.iter_mut().rev().find(|known| known.id == item.id) {
                                *known = item.clone();
                            }
                        }
                        Event::TextAppended { item, delta, .. } => {
                            use crate::model::ItemBody::{AssistantMessage, Reasoning};
                            if let Some(AssistantMessage { text, .. } | Reasoning { text, .. }) = items.iter_mut().rev().find(|known| known.id == *item).map(|known| &mut known.body) {
                                text.push_str(delta);
                            }
                        }
                        Event::Sidebar { .. } => *self.latest_sidebar.lock().unwrap() = Some(event.clone()),
                        _ => {}
                    }
                }
                self.tell(event.clone());
                sleep(Duration::from_millis(50)).await;
            }
        }
    }

    /// The app, as far as this goes: opens the thread, and notes when things came.
    #[derive(Default)]
    struct App {
        open: Vec<Value>,
        opened: Option<Instant>,
        ended: Option<Instant>,
        /// The steps of the turn it was shown, by when.
        steps: Vec<Instant>,
    }

    impl App {
        /// By its JSON, as the app reads it: a lean one isn't all that an `Event` is.
        fn event(&mut self, event: &Value) {
            let now = Instant::now();
            match event["type"].as_str() {
                Some("threadOpened") => _ = self.opened.get_or_insert(now),
                Some("problem") if event["message"] == END => self.ended = Some(now),
                Some("itemAdded" | "textAppended" | "itemChanged") => self.steps.push(now),
                _ => {}
            }
        }
    }

    impl Speaker for App {
        async fn more(&mut self) -> More {
            std::future::pending().await
        }
        fn waiting(&self) -> bool {
            !self.open.is_empty()
        }
        fn urgent(&self) -> bool {
            true
        }
        fn take(&mut self) -> Vec<Value> {
            std::mem::take(&mut self.open)
        }
        fn heard(&mut self, said: Said) {
            match said {
                Said::Event(event) => self.event(event),
                Said::Message(message) => self.event(&message["event"]),
            }
        }
    }

    fn hello(resume: Option<Resume>) -> Hello {
        Hello { protocol: 1, name: "phone".into(), client: "test".into(), pair: None, codecs: vec![kwire::NAME2.into()], reach: None, asking: false, purpose: Default::default(), show: None, id: None, lean: true, resume }
    }

    fn welcome(session: Option<String>, resumed: Option<u64>) -> Message {
        Message::Welcome(Welcome { protocol: 1, name: "PC".into(), kapelle: "0.11.3".into(), key: Key([7; 32]), codec: Some(kwire::NAME2.into()), id: None, allows: None, session, resumed })
    }

    struct Run {
        opened: Duration,
        /// From the turn's end there to its end on the phone.
        behind: Duration,
        /// The longest the phone showed nothing new while the turn went on.
        still: Duration,
        connections: u32,
        down: u64,
        up: u64,
    }

    /// The phone connects, opens the thread and watches the turn, its connection cut every `cut`.
    async fn run(corpus: &str, network: Network, cut: Option<Duration>, second: bool) -> Run {
        let service = Arc::new(Service::of(corpus));
        let (meter, started) = (Meter::default(), Instant::now());
        let app = Arc::new(Mutex::new(App::default()));
        let tell: host::Tell = {
            let service = service.clone();
            Arc::new(move |said| {
                if matches!(said, host::ToService::Command { .. }) {
                    service.opened();
                }
            })
        };
        let done = Arc::new(Mutex::new(None::<Instant>));
        let working = {
            let (service, app, done) = (service.clone(), app.clone(), done.clone());
            crate::task::spawn(async move {
                while app.lock().unwrap().opened.is_none() {
                    sleep(Duration::from_millis(20)).await;
                }
                service.work().await;
                *done.lock().unwrap() = Some(Instant::now());
                // Said until it is heard: with kwire1, one said into a break is lost.
                while app.lock().unwrap().ended.is_none() {
                    service.tell(Event::Problem { message: END.into() });
                    sleep(Duration::from_secs(1)).await;
                }
            })
        };
        let open = Command::OpenThreadEnd { thread: service.thread.lock().unwrap().0, rows: 150 };
        let conversations = Arc::new(Conversations::default());
        let mut going: Option<(String, Steady)> = None;
        let mut connections = 0;
        while !working.is_finished() {
            connections += 1;
            assert!(connections < 2_000, "it never ends");
            let ((mut c_recv, mut c_send), (mut h_recv, mut h_send), line) = secured(network, &meter).await;
            let resume = going.as_mut().map(|(token, steady)| steady.ask(token));
            let host = {
                let (service, tell, conversations) = (service.clone(), tell.clone(), conversations.clone());
                crate::task::spawn(async move {
                    let Ok(Some(Incoming::Message(Message::Hello(hello)))) = h_recv.recv().await else { return };
                    if !second {
                        let _ = h_send.send(&welcome(None, None)).await;
                        h_send.speak_kwire();
                        h_recv.speak_kwire();
                        let mut events = service.admit();
                        let _ = host::serve(&mut h_recv, &mut h_send, &mut events, 1, &tell).await;
                        return;
                    }
                    let kept = match &hello.resume {
                        Some(resume) => match conversations.resume(resume, Key([1; 32]), &tell).await {
                            Resumed::Here(kept) => Some(*kept),
                            _ => None,
                        },
                        None => None,
                    };
                    let resumed = kept.as_ref().map(|kept| kept.steady.have());
                    let conversation = kept.unwrap_or_else(|| conversations.begin(1, Key([1; 32]), true, service.admit(), tell));
                    let welcomed = h_send.send(&welcome(Some(conversation.token.clone()), resumed)).await.is_ok();
                    conversations.hold(conversation, welcomed.then_some((h_recv, h_send)), "phone").await;
                })
            };
            let talking = async {
                let Ok(welcome) = client::greet(&mut c_recv, &mut c_send, hello(resume)).await else { return };
                if second {
                    let (token, mut steady) = match (going.take(), welcome.resumed) {
                        (Some((token, mut steady)), Some(theirs)) => {
                            steady.resume(theirs).unwrap();
                            (token, steady)
                        }
                        _ => {
                            app.lock().unwrap().open = vec![serde_json::to_value(Message::Command(Box::new(open.clone()))).unwrap()];
                            (welcome.session.unwrap(), Steady::new(true))
                        }
                    };
                    let mut says = App { open: std::mem::take(&mut app.lock().unwrap().open), ..App::default() };
                    let mut watched = Shown { app: &app, own: &mut says };
                    let cut = sleep(cut.unwrap_or(Duration::from_secs(1 << 20)));
                    let ended = tokio::select! {
                        ended = talk(&mut steady, &mut c_recv, &mut c_send, &mut watched) => Some(ended),
                        _ = cut => None,
                        _ = async { while !working.is_finished() { sleep(Duration::from_millis(100)).await } } => None,
                    };
                    assert!(!matches!(ended, Some(steady::Ended::Broken(_))), "{ended:?}");
                    going = Some((token, steady));
                } else {
                    c_send.speak_kwire();
                    c_recv.speak_kwire();
                    let (_commands, mut commands) = unbounded_channel();
                    let sink: crate::service::EventSink = {
                        let app = app.clone();
                        Arc::new(move |event| app.lock().unwrap().event(&serde_json::to_value(event).unwrap()))
                    };
                    let mut kept = client::Kept::opened(open.clone());
                    tokio::select! {
                        _ = client::connected(&mut c_recv, &mut c_send, &mut commands, &mut kept, "0.11.3", &sink) => {}
                        _ = sleep(cut.unwrap_or(Duration::from_secs(1 << 20))) => {}
                        _ = async { while !working.is_finished() { sleep(Duration::from_millis(100)).await } } => {}
                    }
                }
            };
            talking.await;
            drop(line);
            drop((c_recv, c_send));
            if !second {
                host.abort();
            }
            sleep(Duration::from_secs(1)).await;
        }
        let app = app.lock().unwrap();
        let (opened, done) = (app.opened.unwrap(), done.lock().unwrap().unwrap());
        let still = app.steps.windows(2).map(|pair| pair[1] - pair[0]).max().unwrap_or_default();
        Run { opened: opened - started, behind: app.ended.unwrap().saturating_duration_since(done), still, connections, down: meter.down(), up: meter.up() }
    }

    /// `App`, looked at while it talks.
    struct Shown<'a> {
        app: &'a Mutex<App>,
        own: &'a mut App,
    }

    impl Speaker for Shown<'_> {
        async fn more(&mut self) -> More {
            self.own.more().await
        }
        fn waiting(&self) -> bool {
            self.own.waiting()
        }
        fn urgent(&self) -> bool {
            true
        }
        fn take(&mut self) -> Vec<Value> {
            self.own.take()
        }
        fn heard(&mut self, said: Said) {
            self.app.lock().unwrap().heard(said);
        }
    }

    #[test]
    #[ignore = "KWIRE_CORPUS=<a file from tools/kwire-corpus.py>"]
    fn over_bad_networks() {
        let corpus = Arc::new(std::fs::read_to_string(std::env::var("KWIRE_CORPUS").expect("KWIRE_CORPUS")).unwrap());
        let network = |speed, delay| Network { speed, delay: Duration::from_millis(delay) };
        let networks = [("EDGE, poor", POOR), ("3G", network(60_000, 150)), ("LTE", network(1_000_000, 40))];
        println!("{:<12} {:<10} {:<7} {:>9} {:>9} {:>9} {:>6} {:>10} {:>9}", "network", "cut every", "codec", "opened", "behind", "still", "conns", "down", "up");
        // Each on a thread and a clock of its own, as many at once as there are cores to spare.
        let at_once = std::thread::available_parallelism().map_or(2, |cores| cores.get() / 2).max(1);
        let mut runs: Vec<std::thread::JoinHandle<String>> = Vec::new();
        for (name, network) in networks {
            for cut in [None, Some(60), Some(20)] {
                for second in [false, true] {
                    let corpus = corpus.clone();
                    while runs.iter().filter(|run| !run.is_finished()).count() >= at_once {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    runs.push(std::thread::spawn(move || {
                        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().start_paused(true).build().unwrap();
                        let limit = Duration::from_secs(1800);
                        let ran = runtime.block_on(async { tokio::time::timeout(limit, run(&corpus, network, cut.map(Duration::from_secs), second)).await });
                        let head = format!("{name:<12} {:<10} {:<7}", cut.map_or("never".into(), |cut| format!("{cut} s")), if second { "kwire2" } else { "kwire1" });
                        match ran {
                            Ok(run) => format!("{head} {:>7.1} s {:>7.1} s {:>7.1} s {:>6} {:>7.0} kB {:>6.0} kB", run.opened.as_secs_f64(), run.behind.as_secs_f64(), run.still.as_secs_f64(), run.connections, run.down as f64 / 1e3, run.up as f64 / 1e3),
                            Err(_) => format!("{head} not in half an hour"),
                        }
                    }));
                }
            }
        }
        for run in runs {
            println!("{}", run.join().unwrap());
        }
    }
}

mod tests {
    use super::*;
    use crate::access::{client, host};
    use crate::model::{Id, Item, ItemBody};
    use crate::protocol::{Command, Event};
    use std::sync::Mutex;
    use tokio::sync::mpsc;

    /// Seen on a phone's connection: an opening that takes over a minute was cut off by the side
    /// that waited for it, and asked for again, for ever.
    #[tokio::test(start_paused = true)]
    async fn a_message_slower_than_the_patience_arrives() {
        let ((mut c_recv, mut c_send), (mut h_recv, mut h_send), _cut) = secured(POOR, &Meter::default()).await;
        let (events, mut from_service) = mpsc::unbounded_channel();
        let thread = Id::new();
        let item = Item { id: Id::new(), thread, parent: None, created_at: 0, updated_at: 0, body: ItemBody::notice(noise_text(1_200_000)) };
        events.send(Event::ItemAdded { item: item.clone() }).unwrap();
        let started = Instant::now();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let host = {
            let asked = asked.clone();
            crate::task::spawn(async move {
                let tell: host::Tell = Arc::new(move |said| {
                    if let host::ToService::Command { command, .. } = said {
                        asked.lock().unwrap().push((command, started.elapsed()));
                    }
                });
                host::serve(&mut h_recv, &mut h_send, &mut from_service, 1, &tell).await
            })
        };
        let mut kept = client::Kept::default();
        let (commands, mut to_send) = mpsc::unbounded_channel();
        commands.send(Command::Stop { thread }).unwrap();
        let got = Arc::new(Mutex::new(Vec::new()));
        let sink: crate::service::EventSink = {
            let got = got.clone();
            Arc::new(move |event| got.lock().unwrap().push(event))
        };
        let talk = client::connected(&mut c_recv, &mut c_send, &mut to_send, &mut kept, env!("CARGO_PKG_VERSION"), &sink);
        let ended = tokio::time::timeout(Duration::from_secs(400), talk).await;
        assert!(ended.is_err(), "the client gave it up: {ended:?}");
        assert!(!host.is_finished(), "the host gave it up");
        assert_eq!(got.lock().unwrap()[..], [Event::ItemAdded { item }]);
        // And the host heard what was asked meanwhile, not once it was done sending.
        assert!(matches!(asked.lock().unwrap()[..], [(Command::Stop { .. }, after)] if after < Duration::from_secs(5)), "{:?}", asked.lock().unwrap());
        drop(events);
    }
}
