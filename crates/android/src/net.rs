//! The app's connections to its hosts: the desktop's own way there and its sealed stream, driven
//! by one thread for all of them. A connection is a number in a table, so that a call for one
//! that is gone finds nothing. What Kotlin calls here blocks, from threads of its own.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::Duration;

use kapelle_wire::client::{Keepalive, Refusal, dial, greet};
use kapelle_wire::kwire::Said;
use kapelle_wire::noise::{Receiver, Sender};
use kapelle_wire::{Identity, Key, PROTOCOL, kwire};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::runtime::Runtime;
use tokio::sync::{Notify, mpsc, oneshot};

use crate::talk;

/// How long an address has to take the connection.
const CONNECT_WAIT: Duration = Duration::from_secs(5);

pub static RUNTIME: LazyLock<Runtime> =
    LazyLock::new(|| tokio::runtime::Builder::new_multi_thread().worker_threads(1).thread_name("kapelle-wire").enable_all().build().expect("a runtime"));

static OPEN: LazyLock<Mutex<HashMap<i32, Arc<Connection>>>> = LazyLock::new(Default::default);

/// Why there is no connection, or no more: by its first word Kotlin tells what to do about it.
#[derive(Clone, Debug, PartialEq)]
pub enum Why {
    /// The host said no.
    Refused(String),
    /// Who answered isn't the host paired with.
    Key(String),
    /// It couldn't be reached, or broke off.
    Failed(String),
    /// Its conversation can't go on over another connection: the host ended it, or the two are out
    /// of step.
    Over(String),
}

impl Why {
    pub fn said(&self) -> String {
        let (kind, words) = match self {
            Why::Refused(words) => ("refused", words),
            Why::Key(words) => ("key", words),
            Why::Failed(words) => ("failed", words),
            Why::Over(words) => ("over", words),
        };
        format!("{kind}\n{words}")
    }
}

/// What came and Kotlin hasn't taken: a connection's, or a conversation's, whose next connection
/// brings what the last one left.
#[derive(Default)]
pub struct Come {
    events: Mutex<VecDeque<Vec<u8>>>,
    more: Condvar,
}

impl Come {
    pub fn put(&self, event: Vec<u8>) {
        self.events.lock().unwrap().push_back(event);
        self.more.notify_all();
    }

    /// Whoever waits looks again whether there is still something to wait for.
    fn wake(&self) {
        let _events = self.events.lock().unwrap();
        self.more.notify_all();
    }
}

struct Connection {
    /// To be sent, and who waits to know whether it was.
    out: mpsc::UnboundedSender<(Value, Option<oneshot::Sender<bool>>)>,
    come: Arc<Come>,
    ended: Mutex<Option<Why>>,
    /// Closed here: what came goes to nobody, or to the conversation's next connection.
    gone: AtomicBool,
    closed: Notify,
}

fn get(id: i32) -> Option<Arc<Connection>> {
    OPEN.lock().unwrap().get(&id).cloned()
}

/// What is to be sent, in order.
pub type Orders = mpsc::UnboundedReceiver<(Value, Option<oneshot::Sender<bool>>)>;

/// Puts a connection in the table, carried by what `carry` makes of its orders until that ends or
/// it is closed: its number. What comes goes to `come`.
pub fn keep<F: Future<Output = Why> + Send + 'static>(come: Arc<Come>, carry: impl FnOnce(mpsc::UnboundedSender<(Value, Option<oneshot::Sender<bool>>)>, Orders) -> F) -> i32 {
    static NEXT: AtomicI32 = AtomicI32::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let (out, orders) = mpsc::unbounded_channel();
    let connection = Arc::new(Connection { out: out.clone(), come, ended: Mutex::new(None), gone: AtomicBool::new(false), closed: Notify::new() });
    OPEN.lock().unwrap().insert(id, connection.clone());
    let carried = carry(out, orders);
    RUNTIME.spawn(async move {
        let mut carried = Box::pin(carried);
        // Closed, it is let go wherever it is: a big message half sent to nobody would keep it.
        let why = tokio::select! {
            why = &mut carried => why,
            _ = connection.closed.notified() => Why::Failed("it was closed here".into()),
        };
        // A conversation it held is free once `next` finds the end.
        drop(carried);
        *connection.ended.lock().unwrap() = Some(why);
        connection.come.wake();
    });
    id
}

/// Sends what is ordered, until that fails.
async fn write<W: AsyncWrite + Unpin>(mut sender: Sender<W>, mut orders: Orders) -> Why {
    while let Some((message, sent)) = orders.recv().await {
        let result = sender.send(&message).await;
        if let Some(sent) = sent {
            let _ = sent.send(result.is_ok());
        }
        if let Err(err) = result {
            return Why::Failed(err.to_string());
        }
    }
    Why::Failed("it was closed here".into())
}

/// Hands on the events that come; answers pings and sends them, and gives up a host that is quiet
/// too long, whatever is being sent meanwhile.
async fn read<R: AsyncRead + Unpin>(mut receiver: Receiver<R>, out: mpsc::UnboundedSender<(Value, Option<oneshot::Sender<bool>>)>, come: Arc<Come>) -> Why {
    let mut keepalive = Keepalive::new();
    let mut handing = Handing::default();
    loop {
        keepalive.came(receiver.heard_at());
        let Some(wait) = keepalive.wait() else { return Why::Failed("nothing came from it any more".into()) };
        tokio::select! {
            read = receiver.recv_said() => {
                let said = match read {
                    Ok(Some(said)) => said,
                    Ok(None) => return Why::Failed("the host closed the connection".into()),
                    Err(err) => return Why::Failed(err.to_string()),
                };
                keepalive.heard();
                let message = match said {
                    Said::Event(event) => {
                        come.put(handing.on(event));
                        continue;
                    }
                    Said::Message(message) => message,
                };
                if let Some(event) = message.get("event") {
                    come.put(handing.on(event));
                } else if let Some(n) = message.get("ping") {
                    let _ = out.send((json!({ "pong": n }), None));
                } else if let Some(reason) = message.pointer("/refused/reason").and_then(Value::as_str) {
                    return Why::Refused(reason.to_string());
                }
            }
            _ = tokio::time::sleep(wait) => if let Some(n) = keepalive.ping() {
                let _ = out.send((json!({ "ping": n }), None));
            }
        }
    }
}

/// Hands a connection's events on to Kotlin.
#[derive(Default)]
pub struct Handing {
    /// The projects and the threads as they were handed on last, by id.
    known: [HashMap<String, Value>; 2],
}

/// What is handed on of the list of projects and threads: an element's id alone when Kotlin has
/// it as it is.
#[derive(Serialize)]
#[serde(untagged)]
enum Brief<'a> {
    Known(&'a str),
    New(&'a Value),
    List(Vec<Brief<'a>>),
}

impl Handing {
    /// `event`, its type first, so that it is read straight into its class. Of the list of
    /// projects and threads, which comes whole after every step of any turn, a thread or project
    /// that is as it was goes as its id: Kotlin has it, and keeps the very same.
    pub fn on(&mut self, event: &Value) -> Vec<u8> {
        let kind = event["type"].as_str().unwrap_or_default();
        let mut said = kind.as_bytes().to_vec();
        said.push(b'\n');
        if kind != "sidebar" {
            serde_json::to_writer(&mut said, event).expect("events are always JSON");
            return said;
        }
        let [projects, threads] = &mut self.known;
        let fields = event.as_object().into_iter().flatten();
        let brief: BTreeMap<&str, Brief> = fields
            .map(|(key, value)| match key.as_str() {
                "projects" => ("projects", only_new(value, projects)),
                "threads" => ("threads", only_new(value, threads)),
                key => (key, Brief::New(value)),
            })
            .collect();
        serde_json::to_writer(&mut said, &brief).expect("events are always JSON");
        said
    }
}

/// `list` with each element that is `known` as it is as its id; `known` is then what `list` has.
fn only_new<'a>(list: &'a Value, known: &mut HashMap<String, Value>) -> Brief<'a> {
    let list = list.as_array().map(Vec::as_slice).unwrap_or_default();
    let brief = list
        .iter()
        .map(|one| match one["id"].as_str() {
            Some(id) if known.get(id) == Some(one) => Brief::Known(id),
            id => {
                known.extend(id.map(|id| (id.to_string(), one.clone())));
                Brief::New(one)
            }
        })
        .collect();
    if known.len() > list.len() {
        let there: HashSet<&str> = list.iter().filter_map(|one| one["id"].as_str()).collect();
        known.retain(|id, _| there.contains(id.as_str()));
    }
    Brief::List(brief)
}

/// A connection made: its number, that of the conversation it holds (0: none, before kwire2),
/// whether it goes on with the one asked for, and the host's welcome.
#[derive(Debug, PartialEq)]
pub struct Opened {
    pub id: i32,
    pub talk: i32,
    pub resumed: bool,
    pub welcome: Value,
}

/// Connects to a host and says hello. `asked`: `{key, direct, relay, name, client, pair, going,
/// run, asking}`; `going`: the conversation to go on with, 0 for none; `asking`: only for the
/// welcome. Of several that would go on with one conversation, those of the latest `run` may.
pub fn open(asked: &Value, me: &Identity) -> Result<Opened, Why> {
    let text = |key: &str| asked[key].as_str().unwrap_or_default();
    let run = asked["run"].as_u64().unwrap_or_default();
    let going = asked["going"].as_i64().and_then(|id| Some((id as i32, talk::get(id as i32)?))).map(|(id, going)| (id, going.dialled(run), going));
    let key: Key = text("key").parse().map_err(Why::Failed)?;
    let direct: Vec<String> = asked["direct"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
    RUNTIME.block_on(async {
        let (mut receiver, mut sender) = dial(key, &direct, asked["relay"].as_str(), me, CONNECT_WAIT)
            .await
            .map_err(|err| if err.another_key { Why::Key(err.said) } else { Why::Failed(err.said) })?;
        let resume = match &going {
            Some((_, dial, going)) => Some(going.ask(*dial).await?),
            None => None,
        };
        let mut hello = json!({ "protocol": PROTOCOL, "name": text("name"), "client": text("client"), "pair": asked["pair"], "codecs": [kwire::NAME2, kwire::NAME], "lean": true });
        if asked["asking"] == true {
            hello["asking"] = true.into();
        }
        if let Some(resume) = &resume {
            hello["resume"] = json!(resume);
        }
        let welcome = greet(&mut receiver, &mut sender, &hello).await.map_err(|refusal| match refusal {
            Refusal::Refused(reason) => Why::Refused(reason),
            Refusal::Failed(reason) => Why::Failed(reason),
        })?;
        if welcome["codec"] == kwire::NAME2 {
            let theirs = welcome["resumed"].as_u64();
            let (talk, come, side) = match (&going, &resume, theirs) {
                (Some((id, dial, going)), Some(asked), Some(theirs)) => (*id, going.come.clone(), going.resume(*dial, asked, theirs).await?),
                (_, _, Some(_)) => return Err(Why::Over("the host goes on with what wasn't asked for".into())),
                _ => {
                    let token = welcome["session"].as_str().ok_or_else(|| Why::Failed("the host named no conversation".into()))?;
                    let (id, new) = talk::begin(token.to_string());
                    (id, new.come.clone(), new.hold().await?)
                }
            };
            let id = keep(come, |_, _| talk::converse(side, receiver, sender));
            return Ok(Opened { id, talk, resumed: theirs.is_some(), welcome });
        }
        let come = Arc::new(Come::default());
        let id = keep(come.clone(), |out, orders| async move {
            tokio::select! {
                why = read(receiver, out, come) => why,
                why = write(sender, orders) => why,
            }
        });
        Ok(Opened { id, talk: 0, resumed: false, welcome })
    })
}

/// Waits for what comes next on a connection; `None` at its end, or once it is closed here.
pub fn next(id: i32) -> Option<Vec<u8>> {
    let connection = get(id)?;
    let mut events = connection.come.events.lock().unwrap();
    loop {
        if connection.gone.load(Ordering::SeqCst) {
            return None;
        }
        if let Some(event) = events.pop_front() {
            return Some(event);
        }
        if connection.ended.lock().unwrap().is_some() {
            return None;
        }
        events = connection.come.more.wait(events).unwrap();
    }
}

/// Sends `message`, and waits until it is written; whether it was.
pub fn send(id: i32, message: Value) -> bool {
    let Some(connection) = get(id) else { return false };
    let (sent, wait) = oneshot::channel();
    connection.out.send((message, Some(sent))).is_ok() && wait.blocking_recv().unwrap_or(false)
}

/// Why a connection ended, once `next` found its end.
pub fn why(id: i32) -> Option<Why> {
    get(id)?.ended.lock().unwrap().clone()
}

/// Ends a connection and forgets it: whoever waits for it is let go.
pub fn close(id: i32) {
    if let Some(connection) = OPEN.lock().unwrap().remove(&id) {
        connection.gone.store(true, Ordering::SeqCst);
        connection.closed.notify_one();
        connection.come.wake();
    }
}

#[cfg(all(test, feature = "testing"))]
mod tests {
    use super::*;
    use crate::testing::{accept, listen};

    fn asked(host: &Identity, port: u16) -> Value {
        json!({ "key": host.key().to_string(), "direct": [format!("127.0.0.1:{port}")], "relay": null, "name": "Pixel", "client": "test 1", "pair": null })
    }

    /// The app connected to a host that speaks `codec`: their numbers.
    fn pair(codec: Option<&str>) -> (i32, i32) {
        let host = Identity::generate();
        let (listener, port) = listen(host.clone(), 0);
        let welcome = json!({ "welcome": { "protocol": 1, "name": "laptop", "kapelle": "9.9.9", "key": host.key(), "codec": codec } });
        let there = std::thread::spawn(move || {
            let there = accept(listener, None).unwrap().id;
            let hello: Value = serde_json::from_slice(&next(there).unwrap()).unwrap();
            assert_eq!(hello["hello"]["name"], "Pixel");
            assert!(send(there, welcome));
            there
        });
        let opened = open(&asked(&host, port), &Identity::generate()).unwrap();
        assert_eq!((opened.welcome["name"].as_str(), opened.talk), (Some("laptop"), 0));
        (opened.id, there.join().unwrap())
    }

    #[test]
    fn events_come_with_their_type_and_commands_go() {
        for codec in [None, Some(kwire::NAME)] {
            let (here, there) = pair(codec);
            assert!(send(there, json!({ "event": { "type": "problem", "message": "żółw 🐢" } })));
            assert!(send(there, json!({ "later": {} })));
            assert!(send(there, json!({ "event": { "type": "stopping" } })));
            assert_eq!(String::from_utf8(next(here).unwrap()).unwrap(), "problem\n{\"message\":\"żółw 🐢\",\"type\":\"problem\"}");
            assert_eq!(next(here).unwrap(), b"stopping\n{\"type\":\"stopping\"}");
            assert!(send(here, json!({ "command": { "type": "stop" } })));
            assert_eq!(next(there).unwrap(), b"{\"command\":{\"type\":\"stop\"}}");
            // A ping is answered with nothing asked of the app.
            assert!(send(there, json!({ "ping": 42 })));
            assert_eq!(next(there).unwrap(), b"{\"pong\":42}");
            close(here);
            assert_eq!(next(there), None);
        }
    }

    #[test]
    fn of_the_list_only_what_changed_is_handed_on() {
        let mut handing = Handing::default();
        let mut said = |event: Value| serde_json::from_slice::<Value>(handing.on(&event).splitn(2, |b| *b == b'\n').nth(1).unwrap()).unwrap();
        let thread = |id: &str, title: &str| json!({ "id": id, "title": title });
        let list = |threads: Vec<Value>| json!({ "type": "sidebar", "projects": [{ "id": "p", "title": "garden" }], "threads": threads, "here": "m" });
        let whole = list(vec![thread("a", "One"), thread("b", "Two")]);
        assert_eq!(said(whole.clone()), whole);
        // One renamed, one new, one gone, another order: what was there goes by its id alone.
        let next = said(list(vec![thread("c", "Three"), thread("b", "Two"), thread("a", "Won")]));
        assert_eq!(next, json!({ "type": "sidebar", "projects": ["p"], "threads": [thread("c", "Three"), "b", thread("a", "Won")], "here": "m" }));
        assert_eq!(said(list(vec![thread("a", "Won")]))["threads"], json!(["a"]));
        // It was gone meanwhile: whole again.
        assert_eq!(said(list(vec![thread("b", "Two")]))["threads"], json!([thread("b", "Two")]));
        // Any other event is as it was.
        assert_eq!(said(json!({ "type": "problem", "threads": [thread("b", "Two")] })), json!({ "type": "problem", "threads": [thread("b", "Two")] }));
    }

    #[test]
    fn whoever_waits_is_let_go_when_it_closes() {
        let (here, there) = pair(None);
        let waits = std::thread::spawn(move || next(here));
        std::thread::sleep(Duration::from_millis(100));
        close(here);
        assert_eq!(waits.join().unwrap(), None);
        // Nothing is there for a late call.
        assert_eq!((next(here), send(here, json!({})), why(here)), (None, false, None));
        close(here);
        close(there);
        // And the other way: the host goes.
        let (here, there) = pair(None);
        close(there);
        assert_eq!(next(here), None);
        assert_eq!(why(here), Some(Why::Failed("the host closed the connection".into())));
        assert!(!send(here, json!({ "command": {} })));
        close(here);
    }

    #[test]
    fn a_message_that_cant_go_keeps_nobody() {
        // The other end takes nothing: far more than the sockets hold.
        let host = Identity::generate();
        let (listener, port) = listen(host.clone(), 0);
        let there = std::thread::spawn(move || {
            let there = accept(listener, None).unwrap().id;
            next(there);
            assert!(send(there, json!({ "welcome": { "name": "laptop" } })));
            crate::testing::stall(there);
            there
        });
        let here = open(&asked(&host, port), &Identity::generate()).unwrap().id;
        let there = there.join().unwrap();
        let sends = std::thread::spawn(move || send(here, json!({ "command": { "text": "x".repeat(40_000_000) } })));
        std::thread::sleep(Duration::from_millis(300));
        assert!(!sends.is_finished());
        close(here);
        let (tell, told) = std::sync::mpsc::channel();
        std::thread::spawn(move || tell.send(sends.join().unwrap()));
        assert_eq!(told.recv_timeout(Duration::from_secs(3)), Ok(false));
        close(there);
    }

    #[test]
    fn why_it_didnt_come_about_is_told_apart() {
        let host = Identity::generate();
        // Another Kapelle where the host was.
        let (listener, port) = listen(Identity::generate(), 0);
        std::thread::spawn(move || accept(listener, None));
        assert!(matches!(open(&asked(&host, port), &Identity::generate()), Err(Why::Key(said)) if said.contains("another computer")));
        // Nothing there.
        assert_eq!(open(&asked(&host, 1), &Identity::generate()).map(|_| ()), Err(Why::Failed("127.0.0.1:1: nothing listens there".into())));
        // It says no.
        let (listener, port) = listen(host.clone(), 0);
        std::thread::spawn(move || {
            let there = accept(listener, None).unwrap().id;
            next(there);
            send(there, json!({ "refused": { "reason": "This device isn't paired." } }))
        });
        assert_eq!(open(&asked(&host, port), &Identity::generate()).map(|_| ()), Err(Why::Refused("This device isn't paired.".into())));
    }
}
