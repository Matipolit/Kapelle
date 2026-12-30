//! The app's side of a kwire2 conversation with a host (`kapelle_wire::steady`), which outlives its
//! connections: what was said and isn't known to have arrived, what is said while there is no
//! connection, and what came that Kotlin hasn't taken yet. A number in a table, as a connection.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use kapelle_wire::kwire::Said;
use kapelle_wire::noise::{Receiver, Sender};
use kapelle_wire::steady::{Ended, More, Resume, Speaker, Steady, talk};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{OwnedMutexGuard, mpsc, watch};
use tokio::time::timeout;

use crate::net::{Come, Handing, RUNTIME, Why};

static TALKS: LazyLock<Mutex<HashMap<i32, Arc<Conversation>>>> = LazyLock::new(Default::default);

/// How long a connection that was closed has to let go of its conversation.
const HAND_BACK: Duration = Duration::from_secs(5);

pub struct Conversation {
    /// What names it to the host, as its first welcome said.
    token: String,
    /// The connection there is holds it, or a dial that would go on with it.
    side: Arc<tokio::sync::Mutex<Side>>,
    pub come: Arc<Come>,
    said: mpsc::UnboundedSender<Value>,
    /// How many messages were said.
    count: Mutex<u64>,
    /// How many of them the host has.
    arrived: watch::Receiver<u64>,
    /// The latest of Kotlin's runs that dialled to go on with it: only its dials may.
    run: AtomicU64,
}

/// What its connections hold, one after another.
pub struct Side {
    steady: Steady,
    voice: Voice,
}

struct Voice {
    commands: mpsc::UnboundedReceiver<Value>,
    waiting: Vec<Value>,
    /// How many messages went into the stream.
    taken: u64,
    arrived: watch::Sender<u64>,
    handing: Handing,
    come: Arc<Come>,
}

impl Speaker for Voice {
    async fn more(&mut self) -> More {
        match self.commands.recv().await {
            Some(message) => {
                self.waiting.push(message);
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
        self.taken += self.waiting.len() as u64;
        std::mem::take(&mut self.waiting)
    }

    fn heard(&mut self, said: Said) {
        match said {
            Said::Event(event) => self.come.put(self.handing.on(event)),
            Said::Message(message) => if let Some(event) = message.get("event") {
                self.come.put(self.handing.on(event));
            },
        }
    }

    fn arrived(&mut self, unheard: usize) {
        self.arrived.send_replace(self.taken - unheard as u64);
    }
}

fn overtaken() -> Why {
    Why::Failed("another connection took over".into())
}

/// A new one, which the host calls `token`: its number.
pub fn begin(token: String) -> (i32, Arc<Conversation>) {
    static NEXT: AtomicI32 = AtomicI32::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let ((said, commands), (tell, arrived)) = (mpsc::unbounded_channel(), watch::channel(0));
    let come = Arc::new(Come::default());
    let voice = Voice { commands, waiting: Vec::new(), taken: 0, arrived: tell, handing: Handing::default(), come: come.clone() };
    let side = Arc::new(tokio::sync::Mutex::new(Side { steady: Steady::new(true), voice }));
    let conversation = Arc::new(Conversation { token, side, come, said, count: Mutex::new(0), arrived, run: AtomicU64::new(0) });
    TALKS.lock().unwrap().insert(id, conversation.clone());
    (id, conversation)
}

pub fn get(id: i32) -> Option<Arc<Conversation>> {
    TALKS.lock().unwrap().get(&id).cloned()
}

impl Conversation {
    /// A dial of Kotlin's `run` begins that would go on with it: those of the runs before it may
    /// not any more, whenever they began.
    pub fn dialled(&self, run: u64) -> u64 {
        self.run.fetch_max(run, Ordering::SeqCst);
        run
    }

    pub async fn hold(&self) -> Result<OwnedMutexGuard<Side>, Why> {
        timeout(HAND_BACK, self.side.clone().lock_owned()).await.map_err(|_| overtaken())
    }

    /// What the hello of a dial of `run` says to go on with it.
    pub async fn ask(&self, run: u64) -> Result<Resume, Why> {
        let mut side = self.hold().await?;
        if self.run.load(Ordering::SeqCst) != run {
            return Err(overtaken());
        }
        Ok(side.steady.ask(&self.token))
    }

    /// Goes on with it, as `asked`, with a host that has `theirs` bytes of what was said.
    pub async fn resume(&self, run: u64, asked: &Resume, theirs: u64) -> Result<OwnedMutexGuard<Side>, Why> {
        let mut side = self.hold().await?;
        if self.run.load(Ordering::SeqCst) != run || side.steady.asked_since(asked.turn) {
            return Err(overtaken());
        }
        side.steady.resume(theirs).map_err(|err| Why::Over(err.to_string()))?;
        let unheard = side.steady.unheard();
        side.voice.arrived(unheard);
        Ok(side)
    }
}

/// Holds a conversation over a connection until that ends.
pub async fn converse<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(mut side: OwnedMutexGuard<Side>, mut receiver: Receiver<R>, mut sender: Sender<W>) -> Why {
    let Side { steady, voice } = &mut *side;
    match talk(steady, &mut receiver, &mut sender, voice).await {
        Ended::Over => Why::Over("the host closed the connection".into()),
        Ended::Broken(why) => Why::Over(why),
        Ended::Lost(why) => Why::Failed(why),
        Ended::Done | Ended::Elsewhere => Why::Failed("it was closed here".into()),
    }
}

/// Says `message`, connected or not: it arrives, or `over` gives it back. False: there is no such
/// conversation.
pub fn say(id: i32, message: Value) -> bool {
    let Some(conversation) = get(id) else { return false };
    let mut count = conversation.count.lock().unwrap();
    let said = conversation.said.send(message).is_ok();
    *count += u64::from(said);
    said
}

/// Waits, at most for `patience`, until the host has all that was said so far.
pub fn arrived(id: i32, patience: Duration) {
    let Some(conversation) = get(id) else { return };
    let until = *conversation.count.lock().unwrap();
    let mut arrived = conversation.arrived.clone();
    RUNTIME.block_on(async {
        let _ = timeout(patience, arrived.wait_for(|there| *there >= until)).await;
    });
}

/// Lets go of a conversation: what was said there and isn't known to have arrived.
pub fn over(id: i32) -> Vec<Value> {
    let Some(conversation) = TALKS.lock().unwrap().remove(&id) else { return Vec::new() };
    RUNTIME.block_on(async {
        let Ok(mut side) = conversation.hold().await else { return Vec::new() };
        let mut said = std::mem::replace(&mut side.steady, Steady::new(false)).unconfirmed();
        said.append(&mut side.voice.waiting);
        while let Ok(message) = side.voice.commands.try_recv() {
            said.push(message);
        }
        said
    })
}

#[cfg(all(test, feature = "testing"))]
mod tests {
    use kapelle_wire::{Identity, kwire};
    use serde_json::json;

    use super::*;
    use crate::net::{Opened, close, next, open, send, why};
    use crate::testing::{accept, listen};

    /// A host that speaks kwire2, and the app, which knows it.
    struct Pair {
        host: Identity,
        me: Identity,
        listener: i32,
        port: u16,
    }

    impl Pair {
        fn new() -> Pair {
            let host = Identity::generate();
            let (listener, port) = listen(host.clone(), 0);
            Pair { host, me: Identity::generate(), listener, port }
        }

        fn asked(&self, going: i32) -> Value {
            json!({ "key": self.host.key().to_string(), "direct": [format!("127.0.0.1:{}", self.port)], "relay": null, "name": "Pixel", "client": "test 1", "pair": null, "going": going })
        }

        /// The app dials, to go on with `going` if it isn't 0, and the host answers that the
        /// conversation is `session`: what the app has, the host's connection, and the hello.
        fn meet(&self, going: i32, session: &str, resumed: bool) -> (Result<Opened, Why>, i32, Value) {
            let (listener, key) = (self.listener, self.host.key());
            let mut welcome = json!({ "welcome": { "protocol": 1, "name": "laptop", "kapelle": "9.9.9", "key": key, "codec": kwire::NAME2, "session": session } });
            if resumed {
                welcome["welcome"]["resumed"] = true.into();
            }
            let there = std::thread::spawn(move || {
                let there = accept(listener, None).unwrap().id;
                let hello: Value = serde_json::from_slice(&next(there).unwrap()).unwrap();
                send(there, welcome);
                (there, hello["hello"].clone())
            });
            let here = open(&self.asked(going), &self.me);
            let (there, hello) = there.join().unwrap();
            (here, there, hello)
        }
    }

    fn event(n: u32) -> Value {
        json!({ "event": { "type": "problem", "message": format!("said {n}") } })
    }

    fn came(id: i32) -> String {
        String::from_utf8(next(id).unwrap()).unwrap()
    }

    fn command(id: i32) -> Value {
        serde_json::from_slice::<Value>(&next(id).unwrap()).unwrap()["command"]["n"].clone()
    }

    #[test]
    fn a_conversation_goes_on_over_another_connection() {
        let pair = Pair::new();
        let (here, there, hello) = pair.meet(0, "goes-on", false);
        let here = here.unwrap();
        assert_eq!((hello["lean"].clone(), hello.get("resume"), here.resumed), (json!(true), None, false));
        assert!(send(there, event(1)) && say(here.talk, json!({ "command": { "n": 1 } })));
        assert_eq!((came(here.id).as_str(), command(there)), ("problem\n{\"message\":\"said 1\",\"type\":\"problem\"}", json!(1)));
        arrived(here.talk, Duration::from_secs(5));
        // What came and wasn't read when it was closed is the next one's to read.
        assert!(send(there, event(2)));
        std::thread::sleep(Duration::from_millis(200));
        // And what is said is lost on the way.
        assert!(send(there, json!({ "swallow": true })));
        assert!(say(here.talk, json!({ "command": { "n": 2 } })));
        std::thread::sleep(Duration::from_millis(200));
        close(here.id);
        assert_eq!(next(here.id), None);
        // Said with no connection there is.
        assert!(say(here.talk, json!({ "command": { "n": 3 } })));
        let (again, there, hello) = pair.meet(here.talk, "goes-on", true);
        let again = again.unwrap();
        assert_eq!((again.talk, again.resumed, hello["resume"]["session"].as_str(), hello["resume"]["turn"].as_u64()), (here.talk, true, Some("goes-on"), Some(1)));
        assert_eq!((command(there), command(there)), (json!(2), json!(3)));
        assert!(send(there, event(3)));
        assert!(came(again.id).ends_with("\"said 2\",\"type\":\"problem\"}"));
        assert!(came(again.id).ends_with("\"said 3\",\"type\":\"problem\"}"));
        arrived(again.talk, Duration::from_secs(5));
        close(again.id);
        assert_eq!(over(again.talk), Vec::<Value>::new());
        assert!(!say(again.talk, json!({})));
    }

    #[test]
    fn what_may_not_have_arrived_is_given_back() {
        let pair = Pair::new();
        let (here, there, _) = pair.meet(0, "given-back", false);
        let here = here.unwrap();
        assert!(say(here.talk, json!({ "command": { "n": 1 } })));
        assert_eq!(command(there), json!(1));
        arrived(here.talk, Duration::from_secs(5));
        assert!(send(there, json!({ "swallow": true })));
        assert!(say(here.talk, json!({ "command": { "n": 2 } })));
        std::thread::sleep(Duration::from_millis(200));
        close(there);
        assert_eq!(next(here.id), None);
        assert!(matches!(why(here.id), Some(Why::Failed(_))));
        close(here.id);
        assert!(say(here.talk, json!({ "command": { "n": 3 } })));
        // The host knows of no conversation, and begins another.
        let (again, _, hello) = pair.meet(here.talk, "another", false);
        let again = again.unwrap();
        assert!(hello["resume"]["have"].is_u64() && !again.resumed && again.talk != here.talk);
        assert_eq!(over(here.talk), [json!({ "command": { "n": 2 } }), json!({ "command": { "n": 3 } })]);
        close(again.id);
    }

    #[test]
    fn a_dial_that_was_overtaken_leaves_the_conversation_alone() {
        let pair = Pair::new();
        let (here, _, _) = pair.meet(0, "overtaken", false);
        let here = here.unwrap();
        close(here.id);
        let conversation = get(here.talk).unwrap();
        let second = conversation.dialled(2);
        // Let go of before, it gets there later.
        let first = conversation.dialled(1);
        RUNTIME.block_on(async {
            assert_eq!(conversation.ask(first).await, Err(overtaken()));
            let asked = conversation.ask(second).await.unwrap();
            // Another began before the host answered this one.
            let third = conversation.dialled(3);
            assert!(matches!(conversation.resume(second, &asked, 0).await, Err(Why::Failed(_))));
            let asked = conversation.ask(third).await.unwrap();
            assert_eq!(asked.turn, 2);
            // More than was ever said.
            assert!(matches!(conversation.resume(third, &asked, 1 << 20).await, Err(Why::Over(_))));
            assert!(conversation.resume(third, &asked, 0).await.is_ok());
        });
        over(here.talk);
    }
}
