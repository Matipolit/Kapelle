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

use super::noise::{self, Receiver, Sender};
use super::relay::{self, Control, GIVE_UP, PING_AFTER};
use super::{Hello, Identity, Key, Message, PROTOCOL, Read, Welcome};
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
    /// The client's connection ended.
    Gone { client: ClientId },
    /// The registration at the relay is up, or isn't, and why.
    Relay { up: bool, reason: Option<String> },
}

/// A client let in: its number, where its events come from, and what it is told.
pub struct Admitted {
    pub client: ClientId,
    pub events: mpsc::UnboundedReceiver<Event>,
    pub welcome: Welcome,
}

pub type Tell = Arc<dyn Fn(ToService) + Send + Sync>;

/// Where a host takes clients.
#[derive(Clone, Debug, PartialEq)]
pub struct Places {
    /// `host:port` to listen on.
    pub listen: Option<String>,
    /// `host:port` of a relay to register at.
    pub relay: Option<String>,
}

/// The host's tasks; dropping it stops taking clients (those connected stay until the service
/// lets them go).
pub struct Host {
    tasks: Vec<JoinHandle<()>>,
}

impl Drop for Host {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

impl Host {
    /// Starts taking clients at `places`. Called inside a Tokio runtime. `Err`: the port can't be
    /// listened on.
    pub fn start(me: Identity, places: &Places, tell: Tell) -> Result<Host, String> {
        let me = Arc::new(me);
        let mut tasks = Vec::new();
        if let Some(listen) = &places.listen {
            let listener = std::net::TcpListener::bind(listen.as_str()).map_err(|err| format!("couldn't listen on {listen}: {err}"))?;
            listener.set_nonblocking(true).map_err(|err| err.to_string())?;
            let listener = TcpListener::from_std(listener).map_err(|err| err.to_string())?;
            log::info!("remote access: listening on {}", listener.local_addr().map_or_else(|_| listen.clone(), |a| a.to_string()));
            tasks.push(tokio::spawn(take_clients(listener, me.clone(), tell.clone())));
        }
        if let Some(relay) = &places.relay {
            tasks.push(tokio::spawn(stay_registered(relay.clone(), me, tell)));
        }
        Ok(Host { tasks })
    }
}

async fn take_clients(listener: TcpListener, me: Arc<Identity>, tell: Tell) {
    loop {
        match listener.accept().await {
            Ok((stream, from)) => {
                let _ = stream.set_nodelay(true);
                log::debug!("remote access: a connection from {from}");
                tokio::spawn(session(stream, me.clone(), tell.clone()));
            }
            Err(err) => {
                log::warn!("remote access: couldn't take a connection: {err}");
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    }
}

async fn stay_registered(relay: String, me: Arc<Identity>, tell: Tell) {
    let mut backoff = Duration::from_secs(1);
    loop {
        let reason = match relay::register(&relay, &me).await {
            Ok((mut receiver, mut sender)) => {
                log::info!("remote access: reachable through the relay at {relay}");
                tell(ToService::Relay { up: true, reason: None });
                let since = Instant::now();
                let ended = registered(&relay, &mut receiver, &mut sender, &me, &tell).await;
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
        log::info!("remote access: not reachable through {relay}: {reason}; trying again in {} s", backoff.as_secs());
        tell(ToService::Relay { up: false, reason: Some(reason) });
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(60));
    }
}

async fn registered<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(relay: &str, receiver: &mut Receiver<R>, sender: &mut Sender<W>, me: &Arc<Identity>, tell: &Tell) -> io::Result<()> {
    let mut last = Instant::now();
    let mut pinged = 0;
    loop {
        let quiet = last.elapsed();
        if quiet >= GIVE_UP {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "the relay went quiet"));
        }
        let wait = if quiet >= PING_AFTER { GIVE_UP - quiet } else { PING_AFTER - quiet };
        tokio::select! {
            read = receiver.recv_bytes() => {
                let Some(bytes) = read? else { return Ok(()) };
                last = Instant::now();
                match serde_json::from_slice(&bytes) {
                    Ok(Control::Incoming(token)) => {
                        let (relay, me, tell) = (relay.to_string(), me.clone(), tell.clone());
                        tokio::spawn(async move {
                            match relay::accept(&relay, &token).await {
                                Ok(stream) => session(stream, me, tell).await,
                                Err(err) => log::info!("remote access: couldn't take a client through the relay: {err}"),
                            }
                        });
                    }
                    Ok(Control::Ping(n)) => relay::send_control(sender, &Control::Pong(n)).await?,
                    _ => {}
                }
            }
            _ = tokio::time::sleep(wait) => {
                if last.elapsed() >= PING_AFTER {
                    pinged += 1;
                    relay::send_control(sender, &Control::Ping(pinged)).await?;
                }
            }
        }
    }
}

/// One client's connection, from the handshake to its end.
pub async fn session<S: AsyncRead + AsyncWrite + Unpin + Send>(mut stream: S, me: Arc<Identity>, tell: Tell) {
    let (peer, transport) = match timeout(HELLO_WAIT, noise::handshake(&mut stream, &me, false)).await {
        Ok(Ok(done)) => done,
        Ok(Err(err)) => return log::info!("remote access: a handshake failed: {err}"),
        Err(_) => return log::info!("remote access: a handshake took too long"),
    };
    let (r, w) = tokio::io::split(stream);
    let (mut receiver, mut sender) = noise::split(transport, r, w);
    let hello = match timeout(HELLO_WAIT, receiver.recv()).await {
        Ok(Ok(Some(Read::Message(Message::Hello(hello))))) => hello,
        _ => return log::info!("remote access: {} said no hello", peer.short()),
    };
    if hello.protocol != PROTOCOL {
        let reason = if hello.protocol > PROTOCOL { "This Kapelle is older than the app asking; update it." } else { "The app asking is older than this Kapelle; update it." };
        let _ = sender.send(&Message::Refused { reason: reason.into() }).await;
        return;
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
    if sender.send(&Message::Welcome(admitted.welcome.clone())).await.is_ok() {
        let ended = serve(&mut receiver, &mut sender, &mut admitted.events, client, &tell).await;
        log::info!("remote access: client {client} ({}) left: {}", peer.short(), ended.err().map_or_else(|| "it closed".to_string(), |err| err.to_string()));
    }
    sender.shutdown().await;
    tell(ToService::Gone { client });
}

async fn serve<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    receiver: &mut Receiver<R>,
    sender: &mut Sender<W>,
    events: &mut mpsc::UnboundedReceiver<Event>,
    client: ClientId,
    tell: &Tell,
) -> io::Result<()> {
    let mut last = Instant::now();
    let mut pinged = 0;
    loop {
        let quiet = last.elapsed();
        if quiet >= GIVE_UP {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "it went quiet"));
        }
        let wait = if quiet >= PING_AFTER { GIVE_UP - quiet } else { PING_AFTER - quiet };
        tokio::select! {
            event = events.recv() => match event {
                Some(event) => sender.send(&Message::Event(Box::new(event))).await?,
                // The service let it go: shut out, or quitting.
                None => return Ok(()),
            },
            read = receiver.recv() => {
                let Some(read) = read? else { return Ok(()) };
                last = Instant::now();
                match read {
                    Read::Message(Message::Command(command)) => tell(ToService::Command { client, command: *command }),
                    Read::Message(Message::Ping(n)) => sender.send(&Message::Pong(n)).await?,
                    Read::BadCommand(err) => {
                        let message = format!("This Kapelle can't do what was asked; update it. ({err})");
                        sender.send(&Message::Event(Box::new(Event::Problem { message }))).await?;
                    }
                    _ => {}
                }
            }
            _ = tokio::time::sleep(wait) => {
                if last.elapsed() >= PING_AFTER {
                    pinged += 1;
                    sender.send(&Message::Ping(pinged)).await?;
                }
            }
        }
    }
}
