//! A host for the app's tests and measurements, made of the same Rust as a real one's connection:
//! only with the feature `testing`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use kapelle_wire::client::read_line;
use kapelle_wire::kwire::Said;
use kapelle_wire::noise::{self, Receiver, Sender};
use kapelle_wire::steady::{Ended, More, Speaker, Steady, talk};
use kapelle_wire::{Identity, Key, kwire};
use serde_json::Value;
use tokio::io::{AsyncWriteExt, DuplexStream, ReadHalf, WriteHalf};
use tokio::net::TcpListener;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};

use crate::net::{Come, Handing, Orders, RUNTIME, Why, keep};

type Host = Arc<(TcpListener, Identity)>;

static HOSTS: LazyLock<Mutex<HashMap<i32, Host>>> = LazyLock::new(Default::default);
static NEXT: AtomicI32 = AtomicI32::new(1);

/// Listens on `port` of this computer (0: a free one) as `me`: the listener's number, and the port.
pub fn listen(me: Identity, port: u16) -> (i32, u16) {
    let listener = RUNTIME.block_on(TcpListener::bind(("0.0.0.0", port))).expect("a free port");
    let port = listener.local_addr().expect("it has one").port();
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    HOSTS.lock().unwrap().insert(id, Arc::new((listener, me)));
    (id, port)
}

/// Stops listening: the port is free once this returns.
pub fn stop(id: i32) {
    let Some(host) = HOSTS.lock().unwrap().remove(&id) else { return };
    while Arc::strong_count(&host) > 1 {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// A client that came.
pub struct Accepted {
    pub id: i32,
    pub peer: Key,
    /// The line it said first, when it was taken for a relay's.
    pub line: String,
}

/// Waits for the next client and shakes hands with it. `relay`: it says a line first, as to a
/// relay, and is given this answer; it is let go unless that is `OK`. `None`: it wasn't a client,
/// or the listener was stopped.
pub fn accept(id: i32, relay: Option<&str>) -> Option<Accepted> {
    let host = HOSTS.lock().unwrap().get(&id).cloned()?;
    RUNTIME.block_on(async {
        let mut stream = loop {
            tokio::select! {
                came = host.0.accept() => break came.ok()?.0,
                // The table lets go of it: so does this.
                _ = tokio::time::sleep(std::time::Duration::from_millis(100)) => if !HOSTS.lock().unwrap().contains_key(&id) { return None },
            }
        };
        let mut line = String::new();
        if let Some(answer) = relay {
            line = read_line(&mut stream).await.ok()?;
            stream.write_all(format!("{answer}\n").as_bytes()).await.ok()?;
            if answer != "OK" {
                return Some(Accepted { id: 0, peer: Key([0; 32]), line });
            }
        }
        let (peer, state) = noise::handshake(&mut stream, &host.1, false).await.ok()?;
        let (r, w) = stream.into_split();
        let (receiver, sender) = noise::split(state, r, w);
        let come = Arc::new(Come::default());
        Some(Accepted { id: keep(come.clone(), |_, orders| host_side(receiver, sender, orders, come)), peer, line })
    })
}

/// From now on the host of connection `id` takes nothing.
#[cfg(test)]
pub fn stall(id: i32) {
    crate::net::send(id, serde_json::json!({ "stall": true }));
}

/// The kwire2 conversations of these hosts, by token.
static KEPT: LazyLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<Steady>>>>> = LazyLock::new(Default::default);

/// A host's side of one, over a connection.
struct Voice {
    orders: Orders,
    waiting: Vec<Value>,
    come: Arc<Come>,
}

impl Speaker for Voice {
    async fn more(&mut self) -> More {
        match self.orders.recv().await {
            // What comes from now on is lost.
            Some((message, sent)) if message.get("swallow").is_some() => {
                let _ = sent.map(|sent| sent.send(true));
                More::Elsewhere
            }
            Some((message, sent)) => {
                self.waiting.push(message);
                let _ = sent.map(|sent| sent.send(true));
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
        std::mem::take(&mut self.waiting)
    }
    fn heard(&mut self, said: Said) {
        self.come.put(said.into_message().to_string().into_bytes());
    }
}

/// Holds the conversation `steady` over a connection.
async fn converse(steady: &mut Steady, mut receiver: Receiver<OwnedReadHalf>, mut sender: Sender<OwnedWriteHalf>, orders: Orders, come: Arc<Come>) -> Why {
    if talk(steady, &mut receiver, &mut sender, &mut Voice { orders, waiting: Vec::new(), come }).await == Ended::Elsewhere {
        while let Ok(Some(_)) = receiver.recv_piece().await {}
    }
    Why::Failed("over".into())
}

/// Hands every message on whole and does nothing by itself; as a real host, what comes after its
/// welcome is in the codec that names. In kwire2 `session` names the conversation; `resumed` in
/// the welcome, whatever it says, goes on with the one there is of that name.
async fn host_side(mut receiver: Receiver<OwnedReadHalf>, mut sender: Sender<OwnedWriteHalf>, mut orders: Orders, come: Arc<Come>) -> Why {
    // How much the client said it has of what it was told.
    let mut theirs = 0;
    loop {
        tokio::select! {
            order = orders.recv() => {
                let Some((mut message, sent)) = order else { break };
                if message.pointer("/welcome/codec").is_some_and(|codec| codec == kwire::NAME2) {
                    let session = message["welcome"]["session"].as_str().unwrap_or_default().to_string();
                    let resumed = message["welcome"].get("resumed").is_some();
                    let kept = KEPT.lock().unwrap().get(&session).filter(|_| resumed).cloned().unwrap_or_else(|| Arc::new(tokio::sync::Mutex::new(Steady::new(false))));
                    KEPT.lock().unwrap().insert(session, kept.clone());
                    let mut steady = kept.lock().await;
                    if resumed {
                        if let Err(err) = steady.resume(theirs) { return Why::Failed(err.to_string()) }
                        message["welcome"]["resumed"] = steady.have().into();
                    }
                    let result = sender.send(&message).await;
                    if let Some(sent) = sent { let _ = sent.send(result.is_ok()); }
                    return converse(&mut steady, receiver, sender, orders, come).await;
                }
                let result = sender.send(&message).await;
                if let Some(sent) = sent { let _ = sent.send(result.is_ok()); }
                if result.is_err() { break; }
                if message.pointer("/welcome/codec").is_some_and(|codec| codec == kwire::NAME) {
                    sender.speak_kwire();
                    receiver.speak_kwire();
                }
                if message.get("stall").is_some() { std::future::pending::<()>().await }
            }
            read = receiver.recv::<Value>() => match read {
                Ok(Some(message)) => {
                    theirs = message.pointer("/hello/resume/have").and_then(Value::as_u64).unwrap_or(theirs);
                    come.put(message.to_string().into_bytes());
                }
                _ => break,
            },
        }
    }
    Why::Failed("over".into())
}

/// A host and the app in one, for measuring how the app reads what comes: sealed bytes out of
/// the one, an event out of the other.
pub struct Sealed {
    host: Sender<Vec<u8>>,
    app: Receiver<ReadHalf<DuplexStream>>,
    wire: WriteHalf<DuplexStream>,
    handing: Handing,
}

static SEALED: LazyLock<Mutex<Option<Sealed>>> = LazyLock::new(Default::default);

/// The next message of the measured host, sealed; a new host with `anew`.
pub fn seal(message: &Value, anew: bool) -> Vec<u8> {
    let mut kept = SEALED.lock().unwrap();
    if anew || kept.is_none() {
        *kept = Some(RUNTIME.block_on(async {
            let (mut a, mut b) = tokio::io::duplex(1 << 16);
            let (me, them) = (Identity::generate(), Identity::generate());
            let (app, host) = tokio::join!(noise::handshake(&mut a, &me, true), noise::handshake(&mut b, &them, false));
            let (_, mut host) = noise::split(host.unwrap().1, tokio::io::empty(), Vec::new());
            let (theirs, mine) = tokio::io::duplex(16 << 20);
            let (mut app, _) = noise::split(app.unwrap().1, tokio::io::split(theirs).0, tokio::io::sink());
            host.speak_kwire();
            app.speak_kwire();
            Sealed { host, app, wire: tokio::io::split(mine).1, handing: Handing::default() }
        }));
    }
    let sealed = kept.as_mut().unwrap();
    RUNTIME.block_on(sealed.host.send(message)).unwrap();
    std::mem::take(sealed.host.writer())
}

/// `bytes` as the app reads them.
pub fn unseal(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut kept = SEALED.lock().unwrap();
    let sealed = kept.as_mut()?;
    RUNTIME.block_on(async {
        sealed.wire.write_all(bytes).await.ok()?;
        Some(match sealed.app.recv_said().await.ok()?? {
            Said::Event(event) => sealed.handing.on(event),
            Said::Message(message) => sealed.handing.on(message.get("event")?),
        })
    })
}
