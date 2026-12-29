//! The host's side of a kwire2 conversation (`access::steady`): what the service has for a client
//! and what the client asks of it, kept while its connection is broken, until a new one of the
//! same key asks for it by its token.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Map, Value};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, sleep_until, timeout};

use super::host::{ClientId, Tell, ToService, cant};
use super::lean::Lean;
use super::noise::{Receiver, Sender};
use super::outbox::Outbox;
use super::steady::{Ended, KEPT_FOR, More, Speaker, Steady, talk};
use super::{Incoming, Key, Message, Resume, hex, random_bytes};
use crate::protocol::Event;

/// With more than this waiting for a client that is away, starting anew costs less.
const WAITING_MOST: usize = 8 << 20;
/// How many places are kept for one key: an app started again leaves the one before behind.
const PLACES_A_KEY: usize = 4;
/// How long a task has to hand a conversation over.
const HAND_OVER: Duration = Duration::from_secs(5);

type Ask = oneshot::Sender<Conversation>;

struct Entry {
    key: Key,
    asks: mpsc::UnboundedSender<Ask>,
    /// Since when it has had no connection.
    away: Option<Instant>,
}

/// The conversations there are, by token, each held by the task of its connection or, while it
/// has none, by the task of its last.
#[derive(Default)]
pub struct Conversations(Mutex<HashMap<String, Entry>>);

impl Conversations {
    /// The conversation `resume` names, of the client with `key`, going on from where it says.
    pub async fn resume(&self, resume: &Resume, key: Key, tell: &Tell) -> Option<Conversation> {
        let asks = self.0.lock().unwrap().get(&resume.session).filter(|entry| entry.key == key)?.asks.clone();
        let (ask, answer) = oneshot::channel();
        asks.send(ask).ok()?;
        let mut conversation = timeout(HAND_OVER, answer).await.ok()?.ok()?;
        if let Err(err) = conversation.steady.resume(resume.have) {
            log::warn!("remote access: client {} can't go on: {err}", conversation.client);
            self.over(&conversation, tell);
            return None;
        }
        if let Some(entry) = self.0.lock().unwrap().get_mut(&resume.session) {
            entry.away = None;
        }
        Some(conversation)
    }

    /// A new one, with `client`, whose events come from `events`.
    pub fn begin(&self, client: ClientId, key: Key, lean: bool, events: mpsc::UnboundedReceiver<Event>, tell: Tell) -> Conversation {
        let (asks, asked) = mpsc::unbounded_channel();
        let token = hex(&random_bytes(16));
        self.0.lock().unwrap().insert(token.clone(), Entry { key, asks, away: None });
        Conversation { token, client, steady: Steady::new(false), events, outbox: Outbox::new(lean), lean: lean.then(Lean::default), asked, asker: None, tell }
    }

    /// Notes that `token` has no connection now, and lets go of the oldest such of its key's when
    /// there are too many.
    fn away(&self, token: &str) {
        let mut entries = self.0.lock().unwrap();
        let Some(entry) = entries.get_mut(token) else { return };
        entry.away = Some(Instant::now());
        let key = entry.key;
        let mut kept: Vec<(Instant, String)> = entries.iter().filter(|(_, entry)| entry.key == key).filter_map(|(token, entry)| Some((entry.away?, token.clone()))).collect();
        kept.sort();
        let extra = kept.len().saturating_sub(PLACES_A_KEY);
        // The task that holds it sees nobody can ask for it any more.
        kept.into_iter().take(extra).for_each(|(_, token)| {
            entries.remove(&token);
        });
    }

    /// `conversation` is over: nobody can come back for it, and the service lets its client go.
    pub fn over(&self, conversation: &Conversation, tell: &Tell) {
        self.0.lock().unwrap().remove(&conversation.token);
        tell(ToService::Gone { client: conversation.client });
    }

    /// Holds `conversation` over a connection until it ends, and then its place until another
    /// connection takes it or it is given up.
    pub async fn hold<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(&self, mut conversation: Conversation, connection: Option<(Receiver<R>, Sender<W>)>, who: &str) {
        let client = conversation.client;
        let tell = conversation.tell.clone();
        if let Some((mut receiver, mut sender)) = connection {
            let mut steady = std::mem::replace(&mut conversation.steady, Steady::new(false));
            let ended = talk(&mut steady, &mut receiver, &mut sender, &mut conversation).await;
            conversation.steady = steady;
            let sent = conversation.steady.said() / 1024;
            match ended {
                Ended::Done | Ended::Over | Ended::Broken(_) => {
                    log::info!("remote access: client {client} ({who}) left: {ended:?}; sent {sent} KiB");
                    sender.shutdown().await;
                    return self.over(&conversation, &tell);
                }
                Ended::Elsewhere => {
                    log::info!("remote access: client {client} ({who}) goes on over another connection; sent {sent} KiB so far");
                    match conversation.hand_over() {
                        None => return,
                        Some(kept) => conversation = kept,
                    }
                }
                Ended::Lost(why) => log::info!("remote access: client {client} ({who}) lost its connection: {why}; sent {sent} KiB so far, its place is kept"),
            }
        }
        tell(ToService::Away { client });
        self.away(&conversation.token);
        let until = Instant::now() + KEPT_FOR;
        while conversation.outbox.weight() <= WAITING_MOST {
            tokio::select! {
                more = conversation.more() => match more {
                    More::Yes => {}
                    More::Done => break,
                    More::Elsewhere => match conversation.hand_over() {
                        None => return,
                        Some(kept) => conversation = kept,
                    },
                },
                _ = sleep_until(until) => break,
            }
        }
        log::info!("remote access: the place of client {client} ({who}) is given up");
        self.over(&conversation, &tell);
    }
}

/// One client's, as the task that has it holds it.
pub struct Conversation {
    pub token: String,
    pub client: ClientId,
    pub steady: Steady,
    events: mpsc::UnboundedReceiver<Event>,
    outbox: Outbox,
    lean: Option<Lean>,
    /// Who wants it for another connection.
    asked: mpsc::UnboundedReceiver<Ask>,
    asker: Option<Ask>,
    tell: Tell,
}

impl Conversation {
    /// Gives it to who asked for it; back, if they are gone.
    fn hand_over(mut self) -> Option<Conversation> {
        match self.asker.take() {
            Some(asker) => asker.send(self).err(),
            None => Some(self),
        }
    }
}

impl Speaker for Conversation {
    async fn more(&mut self) -> More {
        tokio::select! {
            biased;
            asker = self.asked.recv() => match asker {
                Some(asker) => {
                    self.asker = Some(asker);
                    More::Elsewhere
                }
                None => More::Done,
            },
            event = self.events.recv() => match event {
                Some(event) => {
                    self.outbox.push(event);
                    while let Ok(event) = self.events.try_recv() {
                        self.outbox.push(event);
                    }
                    More::Yes
                }
                // The service let it go: shut out, or quitting.
                None => More::Done,
            },
        }
    }

    fn waiting(&self) -> bool {
        !self.outbox.is_empty()
    }

    fn urgent(&self) -> bool {
        self.outbox.urgent()
    }

    fn take(&mut self) -> Vec<Value> {
        let events = self.outbox.take().into_iter().filter_map(|event| {
            let mut event = serde_json::to_value(event).expect("events are always JSON");
            let kept = self.lean.as_mut().is_none_or(|lean| lean.trim(&mut event));
            kept.then(|| Value::Object(Map::from_iter([("event".to_string(), event)])))
        });
        events.collect()
    }

    fn heard(&mut self, message: Value) {
        match Message::from_value(message) {
            Ok(Incoming::Message(Message::Command(command))) => (self.tell)(ToService::Command { client: self.client, command: *command }),
            Ok(Incoming::BadCommand(err)) => self.outbox.push(cant(&err)),
            Ok(_) => {}
            Err(err) => log::warn!("remote access: client {} said something that can't be read: {err}", self.client),
        }
    }
}

/// Shared by a host's tasks.
pub type Shared = Arc<Conversations>;
