//! The host's side: it takes clients' connections, directly on a port and through the relay, and
//! runs a task for each that hands its commands to the service and its events to it.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::{Instant, timeout};

use super::conversation::{Resumed, Shared};
use super::noise::{self, Receiver, Sender};
use super::relay::{self, Control, Keepalive};
use super::{Hello, Identity, Incoming, Key, Message, PROTOCOL, Welcome};
use crate::protocol::{Command, Event};

/// Which client: the window is 0, others are numbered from 1.
pub type ClientId = u64;
/// The window's own number.
pub const WINDOW: ClientId = 0;

/// How long a client has for the handshake and its hello.
const HELLO_WAIT: Duration = Duration::from_secs(15);

/// What the host's tasks tell the service.
pub enum ToService {
    /// A client with `key` said `hello`: is it let in?
    Hello { key: Key, hello: Hello, reply: oneshot::Sender<Result<Admitted, String>> },
    Command { client: ClientId, command: Command },
    /// The client's connection ended, and with it the client.
    Gone { client: ClientId },
    /// The client's connection broke; its place is kept, and what is for it.
    Away { client: ClientId },
    /// The client that was away, or changes its connection, has another: its welcome as of now;
    /// none: it was let go meanwhile.
    Back { client: ClientId, reply: oneshot::Sender<Option<Welcome>> },
    /// The registration at the relay is up, or isn't, and why.
    Relay { up: bool, reason: Option<String> },
    /// The port to listen on stayed taken.
    Listen { problem: String },
}

/// A client let in: its number, where its events come from, and what it is told.
pub struct Admitted {
    pub client: ClientId,
    /// The service's events for it; closed when the service lets it go.
    pub events: mpsc::UnboundedReceiver<Event>,
    pub welcome: Welcome,
    /// For a `work` connection: where its bytes go.
    pub work: Option<WorkPlace>,
    /// For a `stream` connection: what it shows.
    pub show: Option<super::stream::ShowPlace>,
}

/// The machine service a `work` connection is piped to: `kapelle --serve` without ssh.
#[derive(Clone)]
pub struct WorkPlace {
    pub socket: std::path::PathBuf,
    /// Starts the service when it isn't running; none: it must be.
    pub starter: Option<Arc<dyn crate::machine::serve::Starter>>,
}

pub type Tell = Arc<dyn Fn(ToService) + Send + Sync>;

/// Where a host takes clients.
#[derive(Clone, Debug, PartialEq)]
pub struct Places {
    /// `host:port` to listen on.
    pub listen: Option<String>,
    /// `host:port` of a relay to register at.
    pub relay: Option<String>,
    /// The relay's password, if it wants one.
    pub relay_password: Option<String>,
}

/// The host's tasks; dropping it stops taking clients (those connected stay until the service
/// lets them go). Its two parts, the listener and the registration at the relay, change apart:
/// a part whose address stays as it was goes on untouched.
pub struct Host {
    me: Arc<Identity>,
    tell: Tell,
    listen: Option<(String, JoinHandle<()>)>,
    /// The relay registered at, with the password shown it.
    relay: Option<((String, Option<String>), JoinHandle<()>)>,
    conversations: Shared,
}

impl Drop for Host {
    fn drop(&mut self) {
        for task in self.listen.iter().map(|(_, task)| task).chain(self.relay.iter().map(|(_, task)| task)) {
            task.abort();
        }
    }
}

/// How long a port taken by a listener just let go is tried again: an aborted task lets its
/// socket go only when the runtime next comes to it.
const REBIND_FOR: Duration = Duration::from_secs(3);
const REBIND_EVERY: Duration = Duration::from_millis(50);

fn bind(listen: &str) -> std::io::Result<TcpListener> {
    let listener = std::net::TcpListener::bind(listen)?;
    listener.set_nonblocking(true)?;
    TcpListener::from_std(listener)
}

impl Host {
    /// Takes no clients until `update` says where. Called inside a Tokio runtime.
    pub fn new(me: Identity, tell: Tell) -> Host {
        Host { me: Arc::new(me), tell, listen: None, relay: None, conversations: Shared::default() }
    }

    fn door(&self) -> Door {
        Door { me: self.me.clone(), tell: self.tell.clone(), conversations: self.conversations.clone() }
    }

    /// The relay it registers at.
    pub fn relay_address(&self) -> Option<&str> {
        self.relay.as_ref().map(|((address, _), _)| address.as_str())
    }

    /// Takes clients at `places` from now on. `Err`: the port can't be listened on; the relay is
    /// registered at all the same. A port still held by a listener just let go is tried again
    /// for a moment, and if it stays taken, `ToService::Listen` says so.
    pub fn update(&mut self, places: &Places) -> Result<(), String> {
        let wanted = places.relay.clone().map(|relay| (relay, places.relay_password.clone().filter(|password| !password.is_empty())));
        if self.relay.as_ref().map(|(known, _)| known) != wanted.as_ref() {
            if let Some((_, task)) = self.relay.take() {
                task.abort();
            }
            if let Some((relay, password)) = wanted {
                let task = crate::task::spawn(stay_registered(relay.clone(), password.clone(), self.door()));
                self.relay = Some(((relay, password), task));
            }
        }
        if self.listen.as_ref().map(|(address, _)| address) == places.listen.as_ref() {
            return Ok(());
        }
        if let Some((_, task)) = self.listen.take() {
            task.abort();
        }
        let Some(listen) = places.listen.clone() else { return Ok(()) };
        let door = self.door();
        let task = match bind(&listen) {
            Ok(listener) => {
                log::info!("remote access: listening on {listen}");
                crate::task::spawn(take_clients(listener, door))
            }
            Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => crate::task::spawn(async move {
                let until = Instant::now() + REBIND_FOR;
                loop {
                    tokio::time::sleep(REBIND_EVERY).await;
                    match bind(&listen) {
                        Ok(listener) => {
                            log::info!("remote access: listening on {listen}");
                            return take_clients(listener, door).await;
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::AddrInUse && Instant::now() < until => {}
                        Err(err) => return (door.tell)(ToService::Listen {problem: format!("couldn't listen on {listen}: {err}") }),
                    }
                }
            }),
            Err(err) => return Err(format!("couldn't listen on {listen}: {err}")),
        };
        self.listen = Some((places.listen.clone().unwrap_or_default(), task));
        Ok(())
    }
}

/// What each client's task needs of the host.
#[derive(Clone)]
struct Door {
    me: Arc<Identity>,
    tell: Tell,
    conversations: Shared,
}

async fn take_clients(listener: TcpListener, door: Door) {
    loop {
        match listener.accept().await {
            Ok((stream, from)) => {
                let _ = stream.set_nodelay(true);
                log::debug!("remote access: a connection from {from}");
                crate::task::spawn(session(stream, door.clone()));
            }
            Err(err) => {
                log::warn!("remote access: couldn't take a connection: {err}");
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    }
}

async fn stay_registered(relay: String, password: Option<String>, door: Door) {
    let tell = door.tell.clone();
    let mut backoff = Duration::from_secs(1);
    loop {
        let reason = match relay::register(&relay, &door.me, password.as_deref()).await {
            Ok((mut receiver, mut sender)) => {
                log::info!("remote access: reachable through the relay at {relay}");
                tell(ToService::Relay { up: true, reason: None });
                let since = Instant::now();
                let ended = registered(&relay, &mut receiver, &mut sender, &door).await;
                if since.elapsed() >= Duration::from_secs(60) {
                    backoff = Duration::from_secs(1);
                }
                match ended {
                    Ok(()) => "the relay closed the connection".to_string(),
                    Err(err) => err.to_string(),
                }
            }
            Err(err) => err.to_string(),
        };
        log::info!("remote access: not reachable through {relay}: {}; trying again in {} s", reason.trim_end_matches('.'), backoff.as_secs());
        tell(ToService::Relay { up: false, reason: Some(reason) });
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(60));
    }
}

async fn registered<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(relay: &str, receiver: &mut Receiver<R>, sender: &mut Sender<W>, door: &Door) -> io::Result<()> {
    let mut keepalive = Keepalive::new();
    loop {
        let Some(wait) = keepalive.wait() else {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "the relay went quiet"));
        };
        tokio::select! {
            read = receiver.recv_bytes() => {
                let Some(bytes) = read? else { return Ok(()) };
                keepalive.heard();
                match serde_json::from_slice(&bytes) {
                    Ok(Control::Incoming(token)) => {
                        let (relay, door) = (relay.to_string(), door.clone());
                        crate::task::spawn(async move {
                            match relay::accept(&relay, &token).await {
                                Ok(stream) => session(stream, door).await,
                                Err(err) => log::info!("remote access: couldn't take a client through the relay: {err}"),
                            }
                        });
                    }
                    Ok(Control::Ping(n)) => relay::send_control(sender, &Control::Pong(n)).await?,
                    // Said before it hangs up: why this host isn't registered.
                    Ok(Control::Refused(reason)) => return Err(io::Error::other(reason)),
                    _ => {}
                }
            }
            _ = tokio::time::sleep(wait) => {
                if let Some(n) = keepalive.ping() {
                    relay::send_control(sender, &Control::Ping(n)).await?;
                }
            }
        }
    }
}

/// One client's connection, from the handshake to its end.
async fn session<S: AsyncRead + AsyncWrite + Unpin + Send>(mut stream: S, door: Door) {
    let Door { me, tell, conversations } = door;
    let (peer, transport) = match timeout(HELLO_WAIT, noise::handshake(&mut stream, &me, false)).await {
        Ok(Ok(done)) => done,
        Ok(Err(err)) => return log::info!("remote access: a handshake failed: {err}"),
        Err(_) => return log::info!("remote access: a handshake took too long"),
    };
    let (r, w) = tokio::io::split(stream);
    let (mut receiver, mut sender) = noise::split(transport, r, w);
    let hello = match timeout(HELLO_WAIT, receiver.recv()).await {
        Ok(Ok(Some(Incoming::Message(Message::Hello(hello))))) => hello,
        _ => return log::info!("remote access: {} said no hello", peer.short()),
    };
    if hello.protocol != PROTOCOL {
        let reason = if hello.protocol > PROTOCOL { "This Kapelle is older than the app asking; update it." } else { "The app asking is older than this Kapelle; update it." };
        let _ = sender.send(&Message::Refused { reason: reason.into() }).await;
        return;
    }
    let codec = hello.codec();
    let lean = hello.lean;
    let mut kept = None;
    if codec == Some(super::kwire::NAME2)
        && let Some(resume) = &hello.resume
    {
        let conversation = match conversations.resume(resume, peer, &tell).await {
            Resumed::Here(conversation) => Some(*conversation),
            Resumed::Gone => None,
            Resumed::Stale => return log::info!("remote access: {} has another connection since", peer.short()),
        };
        kept = conversation;
    }
    if let Some(conversation) = kept {
        let (reply, answer) = oneshot::channel();
        tell(ToService::Back { client: conversation.client, reply });
        // Let go of meanwhile, it is asked anew whether it is let in, as any client is.
        if let Ok(Some(welcome)) = answer.await {
            log::info!("remote access: client {} ({}) is back", conversation.client, peer.short());
            let welcome = Welcome { codec: codec.map(String::from), session: Some(conversation.token.clone()), resumed: Some(conversation.steady.have()), ..welcome };
            let welcomed = sender.send(&Message::Welcome(welcome)).await.is_ok();
            return conversations.hold(conversation, welcomed.then_some((receiver, sender)), &peer.short()).await;
        }
        conversations.over(&conversation, &tell);
    }
    let (reply, answer) = oneshot::channel();
    tell(ToService::Hello { key: peer, hello, reply });
    let mut admitted = match answer.await {
        Ok(Ok(admitted)) => admitted,
        Ok(Err(reason)) => {
            log::info!("remote access: refused {}: {reason}", peer.short());
            let _ = sender.send(&Message::Refused { reason }).await;
            sender.shutdown().await;
            return;
        }
        Err(_) => return,
    };
    let client = admitted.client;
    // A work connection reaches the machine service before it is welcomed: if it can't, the
    // client is told why, not just let go.
    let service = match &admitted.work {
        Some(place) => match crate::machine::serve::connect_to(&place.socket, place.starter.clone()).await {
            Ok(stream) => Some(stream),
            Err(err) => {
                log::info!("remote access: work connection {client} ({}) refused: {err}", peer.short());
                let _ = sender.send(&Message::Refused { reason: err.to_string() }).await;
                sender.shutdown().await;
                return tell(ToService::Gone { client });
            }
        },
        None => None,
    };
    // As is the program a stream connection shows.
    let shown = match admitted.show.as_ref().map(super::stream::start) {
        Some(Ok(started)) => Some(started),
        Some(Err(err)) => {
            log::info!("remote access: stream connection {client} ({}) refused: {err}", peer.short());
            let _ = sender.send(&Message::Refused { reason: format!("waypipe couldn't be started there: {err}") }).await;
            sender.shutdown().await;
            return tell(ToService::Gone { client });
        }
        None => None,
    };
    if codec == Some(super::kwire::NAME2) {
        let conversation = conversations.begin(client, peer, lean, admitted.events, tell);
        let welcome = Welcome { codec: codec.map(String::from), session: Some(conversation.token.clone()), ..admitted.welcome };
        // One that didn't hear its token can't come back for it: its place goes when the time is up.
        let welcomed = sender.send(&Message::Welcome(welcome)).await.is_ok();
        return conversations.hold(conversation, welcomed.then_some((receiver, sender)), &peer.short()).await;
    }
    // The client speaks kwire: the welcome says so, in JSON, and all after it is kwire.
    let welcome = Welcome { codec: codec.map(String::from), ..admitted.welcome.clone() };
    let welcomed = sender.send(&Message::Welcome(welcome)).await.is_ok();
    if codec == Some(super::kwire::NAME) {
        sender.speak_kwire();
        receiver.speak_kwire();
    }
    if welcomed && let Some(service) = service {
        let ended = pipe(&mut receiver, &mut sender, &mut admitted.events, service, super::deflate::Work::new(codec)).await;
        let why = ended.err().map_or_else(|| "it closed".to_string(), |err| err.to_string());
        log::info!("remote access: work connection {client} ({}) left: {why}", peer.short());
    } else if welcomed && let Some(shown) = shown {
        let ended = super::stream::serve(&mut receiver, &mut sender, &mut admitted.events, shown).await;
        let why = ended.err().map_or_else(|| "it ended".to_string(), |err| err.to_string());
        log::info!("remote access: stream connection {client} ({}) left: {why}", peer.short());
    } else if welcomed {
        let ended = serve(&mut receiver, &mut sender, &mut admitted.events, client, &tell).await;
        let why = ended.err().map_or_else(|| "it closed".to_string(), |err| err.to_string());
        log::info!("remote access: client {client} ({}) left: {why}; sent {} KiB", peer.short(), sender.sent / 1024);
    }
    sender.shutdown().await;
    tell(ToService::Gone { client });
}

/// Copies a `work` connection's bytes to the machine service and back, until either ends or the
/// service lets the client go.
async fn pipe<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    receiver: &mut Receiver<R>,
    sender: &mut Sender<W>,
    events: &mut mpsc::UnboundedReceiver<Event>,
    service: tokio::net::UnixStream,
    mut codec: super::deflate::Work,
) -> io::Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (mut from_service, mut to_service) = service.into_split();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        tokio::select! {
            // Nothing is sent on it but its end.
            event = events.recv() => if event.is_none() { return Ok(()) },
            read = receiver.recv_bytes() => match read? {
                Some(bytes) => to_service.write_all(&codec.take(bytes)?).await?,
                None => return Ok(()),
            },
            read = from_service.read(&mut buffer) => match read? {
                0 => return Ok(()),
                n => sender.send_bytes(&codec.out(&buffer[..n])).await?,
            },
        }
    }
}

/// The answer to a command this build can't read, for `err`.
pub(super) fn cant(err: &str) -> Event {
    Event::Problem { message: format!("This Kapelle can't do what was asked; update it. ({err})") }
}

pub(super) async fn serve<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    receiver: &mut Receiver<R>,
    sender: &mut Sender<W>,
    events: &mut mpsc::UnboundedReceiver<Event>,
    client: ClientId,
    tell: &Tell,
) -> io::Result<()> {
    let mut keepalive = Keepalive::new();
    loop {
        keepalive.note(receiver, sender);
        let Some(wait) = keepalive.wait() else {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "it went quiet"));
        };
        // Written while it reads: what is sent may take minutes, and the client speaks meanwhile.
        tokio::select! {
            event = events.recv(), if !sender.pending() => match event {
                Some(event) => sender.enqueue(&Message::Event(Box::new(event)))?,
                // The service let it go: shut out, or quitting.
                None => return Ok(()),
            },
            wrote = sender.write_some(), if sender.pending() => wrote?,
            read = receiver.recv() => {
                let Some(read) = read? else { return Ok(()) };
                match read {
                    Incoming::Message(Message::Command(command)) => tell(ToService::Command { client, command: *command }),
                    Incoming::Message(Message::Ping(n)) => sender.enqueue(&Message::Pong(n))?,
                    Incoming::BadCommand(err) => sender.enqueue(&Message::Event(Box::new(cant(&err))))?,
                    _ => {}
                }
            }
            _ = tokio::time::sleep(wait) => {
                if let Some(n) = keepalive.ping() {
                    sender.enqueue(&Message::Ping(n))?;
                }
            }
        }
    }
}
