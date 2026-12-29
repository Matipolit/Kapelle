//! The client's side: connects to a host, directly or through its relay, and hands back what
//! `service::spawn` hands the window, a `Handle` to send commands with and events in a sink, so
//! a window can show another Kapelle's threads as it shows its own.

use std::io;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::{Instant, timeout};

use super::noise::{self, Receiver, Sender};
use super::pairing::PairingLink;
use super::relay::{self, Keepalive};
use super::{Hello, Identity, Incoming, Key, Message, PROTOCOL, Purpose, Reach, Welcome};
use crate::config::RemoteHost;
use crate::protocol::{Command, Event};
use crate::service::{EventSink, Handle};

/// How long the handshake and the host's answer may take.
const ANSWER_WAIT: Duration = Duration::from_secs(20);

type Connection = (Receiver<OwnedReadHalf>, Sender<OwnedWriteHalf>);

/// How long the direct addresses have before the relay is tried beside them.
const RELAY_HEAD_START: Duration = Duration::from_millis(500);

/// Connects to the host with `key`: at every one of `direct` at once, and through `relay` after a
/// head start; the first to answer is kept. The connection is the host's only if its key is
/// `key`. (One by one, a host's LAN addresses seen from another network kept the relay waiting
/// for each to time out.)
pub async fn dial(key: Key, direct: &[String], relay: Option<&str>, me: &Identity) -> Result<Connection, String> {
    let mut attempts = tokio::task::JoinSet::new();
    for address in direct {
        let (address, me) = (address.clone(), me.clone());
        attempts.spawn(async move {
            let made = async { secure(relay::connect(&address).await?, key, &me).await }.await;
            (address, made)
        });
    }
    if let Some(relay) = relay {
        let (relay, me, wait) = (relay.to_string(), me.clone(), !direct.is_empty());
        attempts.spawn(async move {
            if wait {
                tokio::time::sleep(RELAY_HEAD_START).await;
            }
            let made = async { secure(relay::join(&relay, key).await?, key, &me).await }.await;
            (format!("through {relay}"), made)
        });
    }
    if attempts.is_empty() {
        return Err("there is no address and no relay to reach it by".into());
    }
    let mut failed = Vec::new();
    while let Some(done) = attempts.join_next().await {
        match done {
            // The others are let go with the set.
            Ok((_, Ok(connection))) => return Ok(connection),
            Ok((label, Err(err))) => failed.push(format!("{label}: {err}")),
            Err(err) => failed.push(err.to_string()),
        }
    }
    Err(failed.join("; "))
}

async fn secure(mut stream: tokio::net::TcpStream, key: Key, me: &Identity) -> io::Result<Connection> {
    let (peer, transport) = timeout(ANSWER_WAIT, noise::handshake(&mut stream, me, true)).await.map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "the handshake took too long"))??;
    if peer != key {
        return Err(io::Error::other(format!("another computer answered there (key {} where {} was expected)", peer.short(), key.short())));
    }
    let (r, w) = stream.into_split();
    Ok(noise::split(transport, r, w))
}

/// Says hello and waits for the answer.
pub(super) async fn greet<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(receiver: &mut Receiver<R>, sender: &mut Sender<W>, hello: Hello) -> Result<Welcome, Refusal> {
    sender.send(&Message::Hello(hello)).await.map_err(|err| Refusal::Failed(err.to_string()))?;
    loop {
        match timeout(ANSWER_WAIT, receiver.recv()).await {
            Err(_) => return Err(Refusal::Failed("it didn't answer".into())),
            Ok(Err(err)) => return Err(Refusal::Failed(err.to_string())),
            Ok(Ok(None)) => return Err(Refusal::Failed("it closed the connection".into())),
            Ok(Ok(Some(Incoming::Message(Message::Welcome(welcome))))) => {
                // What comes after the welcome comes in the codec it names, and goes in it.
                if welcome.codec.as_deref() == Some(super::kwire::NAME) {
                    receiver.speak_kwire();
                    sender.speak_kwire();
                }
                return Ok(welcome);
            }
            Ok(Ok(Some(Incoming::Message(Message::Refused { reason })))) => return Err(Refusal::Refused(reason)),
            Ok(Ok(Some(_))) => {}
        }
    }
}

/// Why a connection didn't come about.
#[derive(Debug, Clone, PartialEq)]
pub enum Refusal {
    /// The host said no, with words for the user.
    Refused(String),
    /// It couldn't be reached or broke off.
    Failed(String),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Refused(reason) => write!(f, "it refused: {reason}"),
            Refusal::Failed(reason) => f.write_str(reason),
        }
    }
}

pub(super) fn hello(name: &str, pair: Option<String>, reach: Option<Reach>) -> Hello {
    Hello { protocol: PROTOCOL, name: name.to_string(), client: format!("kapelle {}", env!("CARGO_PKG_VERSION")), pair, codecs: vec![super::kwire::NAME.into()], reach, asking: false, purpose: Purpose::Steer, show: None, id: None }
}

/// Pairs with the host of `link`, as `name`: the host to keep among `remoteHosts`. `reach`: how
/// the host can reach this Kapelle back, if it takes clients.
pub async fn pair(link: &PairingLink, me: &Identity, name: &str, reach: Option<Reach>) -> Result<RemoteHost, Refusal> {
    let (mut receiver, mut sender) = dial(link.host, &link.direct, link.relay.as_deref(), me).await.map_err(Refusal::Failed)?;
    let welcome = greet(&mut receiver, &mut sender, hello(name, Some(link.secret.clone()), reach)).await?;
    sender.shutdown().await;
    Ok(RemoteHost {
        name: if welcome.name.is_empty() { link.name.clone() } else { welcome.name },
        key: link.host,
        direct: link.direct.clone(),
        relay: link.relay.clone(),
        id: welcome.id,
        allows: welcome.allows,
    })
}

/// Asks `host` who it is and what this Kapelle may do there: its welcome; then hangs up.
/// `reach`: how the host can reach this Kapelle back, if it takes clients.
pub async fn check(host: &RemoteHost, me: &Identity, name: &str, reach: Option<Reach>) -> Result<Welcome, Refusal> {
    let (mut receiver, mut sender) = dial(host.key, &host.direct, host.relay.as_deref(), me).await.map_err(Refusal::Failed)?;
    let welcome = greet(&mut receiver, &mut sender, Hello { asking: true, ..hello(name, None, reach) }).await;
    sender.shutdown().await;
    welcome
}

/// Reaches a computer's machine service over the paired connection: a `work` connection, its
/// bytes bridged to a pipe the machine link reads and writes. When it can't be had (not
/// reachable, or refused), `ssh` is tried, if the computer has a destination.
pub struct PairedDial {
    pub host: RemoteHost,
    pub me: Identity,
    /// What this Kapelle calls itself.
    pub name: String,
    pub reach: Option<Reach>,
    pub ssh: Option<std::sync::Arc<dyn crate::machine::link::Dial>>,
    /// This Kapelle's service id.
    pub id: crate::model::Id,
}

impl crate::machine::link::Dial for PairedDial {
    fn dial(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = io::Result<crate::machine::link::Streams>> + Send>> {
        let (host, me, name, reach, ssh, id) = (self.host.clone(), self.me.clone(), self.name.clone(), self.reach.clone(), self.ssh.clone(), self.id);
        Box::pin(async move {
            let refusal = match work(&host, &me, &name, reach, id).await {
                Ok(streams) => return Ok(streams),
                Err(refusal) => refusal,
            };
            if let Some(ssh) = ssh {
                log::info!("{}: the paired way didn't work ({refusal}); trying ssh", host.name);
                return ssh.dial().await;
            }
            Err(match refusal {
                Refusal::Refused(reason) => io::Error::new(io::ErrorKind::PermissionDenied, reason),
                Refusal::Failed(reason) => io::Error::new(io::ErrorKind::NotConnected, reason),
            })
        })
    }
}

/// A `work` connection to `host`, as a pipe each way.
async fn work(host: &RemoteHost, me: &Identity, name: &str, reach: Option<Reach>, id: crate::model::Id) -> Result<crate::machine::link::Streams, Refusal> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (mut receiver, mut sender) = dial(host.key, &host.direct, host.relay.as_deref(), me).await.map_err(Refusal::Failed)?;
    let hello = Hello { purpose: Purpose::Work, id: Some(id), codecs: vec![super::deflate::NAME.into()], ..hello(name, None, reach) };
    let welcome = greet(&mut receiver, &mut sender, hello).await?;
    let mut codec = super::deflate::Work::new(welcome.codec.as_deref());
    let (near, mut far) = tokio::io::duplex(256 * 1024);
    crate::task::spawn(async move {
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            tokio::select! {
                read = receiver.recv_bytes() => match read {
                    Ok(Some(bytes)) => match codec.take(bytes) {
                        Ok(bytes) => if far.write_all(&bytes).await.is_err() { break },
                        Err(err) => {
                            log::warn!("remote access: a work connection can't be read: {err}");
                            break;
                        }
                    },
                    _ => break,
                },
                read = far.read(&mut buffer) => match read {
                    Ok(0) | Err(_) => break,
                    Ok(n) => if sender.send_bytes(&codec.out(&buffer[..n])).await.is_err() { break },
                },
            }
        }
        sender.shutdown().await;
    });
    let (r, w) = tokio::io::split(near);
    Ok((Box::new(r), Box::new(w)))
}

/// Connects to `host` as `name` and keeps connected until the handle is dropped, as a service
/// would run: the window's commands go to the host, the host's events to `sink`. Whether it is
/// connected comes in `Event::RemoteHost`.
pub fn spawn(host: RemoteHost, me: Identity, name: String, sink: EventSink) -> Result<Handle, String> {
    let (commands, receiver) = unbounded_channel();
    let thread = std::thread::Builder::new()
        .name("kapelle-remote".into())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
            runtime.block_on(stay_connected(host, me, name, sink, receiver));
        })
        .map_err(|err| format!("couldn't start the connection's thread: {err}"))?;
    Ok(Handle::detached(commands, thread))
}

/// What the client keeps across connections.
#[derive(Default)]
pub(super) struct Kept {
    /// What opened the thread the window has open, sent again on a new connection.
    open: Option<Command>,
}

impl Kept {
    fn follow(&mut self, command: &Command) {
        command.follow_open(&mut self.open);
    }
}

async fn stay_connected(host: RemoteHost, me: Identity, name: String, sink: EventSink, mut commands: UnboundedReceiver<Command>) {
    let mut kept = Kept { open: None };
    let mut backoff = Duration::from_secs(1);
    let say = |connected: bool, reason: Option<String>| sink(Event::RemoteHost { name: host.name.clone(), connected, reason });
    loop {
        let reason = match dial(host.key, &host.direct, host.relay.as_deref(), &me).await {
            Ok((mut receiver, mut sender)) => match greet(&mut receiver, &mut sender, hello(&name, None, None)).await {
                Ok(welcome) => {
                    say(true, None);
                    let since = Instant::now();
                    let ended = connected(&mut receiver, &mut sender, &mut commands, &mut kept, &welcome.kapelle, &sink).await;
                    if since.elapsed() >= Duration::from_secs(60) {
                        backoff = Duration::from_secs(1);
                    }
                    match ended {
                        Ended::Quit => return sender.shutdown().await,
                        Ended::Lost(reason) => reason,
                    }
                }
                Err(refusal) => refusal.to_string(),
            },
            Err(reason) => reason,
        };
        say(false, Some(reason));
        // Offline until the next try: what can't wait is answered here.
        let retry = Instant::now() + backoff;
        backoff = (backoff * 2).min(Duration::from_secs(60));
        loop {
            tokio::select! {
                command = commands.recv() => match command {
                    None | Some(Command::Shutdown) => return,
                    Some(command) => {
                        kept.follow(&command);
                        offline(&command, &host.name, &sink);
                    }
                },
                _ = tokio::time::sleep_until(retry) => break,
            }
        }
    }
}

/// A command sent while the host can't be reached: a message is handed back, as a send that failed.
fn offline(command: &Command, host: &str, sink: &EventSink) {
    if let Command::Send { thread, text, images, files, .. } = command {
        sink(Event::SendFailed { thread: *thread, text: text.clone(), message: format!("Not connected to {host}; try again once it is."), images: images.clone(), files: files.clone() });
    }
}

/// The first Kapelle that lists a project's files and searches its messages.
const ASKED_SINCE: (u32, u32, u32) = (0, 11, 3);

/// What the window asks for by itself, as one types, of a host whose Kapelle `kapelle` doesn't know
/// it: answered here, as if there were nothing. Asked, the host would say each time that it can't.
fn not_known_there(command: &Command, kapelle: &str) -> Option<Event> {
    let answer = match command {
        Command::SearchMessages { request, .. } => Event::MessagesFound { request: *request, found: Vec::new() },
        Command::ListFiles { request, .. } => Event::FilesListed { request: *request, paths: Vec::new(), more: false, problem: Some(format!("it runs Kapelle {kapelle}, which can't list them")) },
        _ => return None,
    };
    (!super::is_since(kapelle, ASKED_SINCE)).then_some(answer)
}

#[derive(Debug)]
pub(super) enum Ended {
    /// The window is closing.
    Quit,
    /// The connection broke, and why.
    Lost(String),
}

/// `kapelle`: the version of the host's.
pub(super) async fn connected<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    receiver: &mut Receiver<R>,
    sender: &mut Sender<W>,
    commands: &mut UnboundedReceiver<Command>,
    kept: &mut Kept,
    kapelle: &str,
    sink: &EventSink,
) -> Ended {
    if let Some(opened) = kept.open.clone()
        && let Err(err) = sender.enqueue(&Message::Command(Box::new(opened)))
    {
        return Ended::Lost(err.to_string());
    }
    let mut keepalive = Keepalive::new();
    loop {
        keepalive.note(receiver, sender);
        let Some(wait) = keepalive.wait() else {
            return Ended::Lost("the host went quiet".into());
        };
        // Written while it reads, as the host does.
        let sent = tokio::select! {
            wrote = sender.write_some(), if sender.pending() => wrote,
            command = commands.recv() => match command {
                None | Some(Command::Shutdown) => return Ended::Quit,
                Some(command) => match not_known_there(&command, kapelle) {
                    Some(answer) => {
                        sink(answer);
                        Ok(())
                    }
                    None => {
                        kept.follow(&command);
                        sender.enqueue(&Message::Command(Box::new(command)))
                    }
                },
            },
            read = receiver.recv() => match read {
                Ok(None) => return Ended::Lost("the host closed the connection".into()),
                Err(err) => return Ended::Lost(err.to_string()),
                Ok(Some(Incoming::Message(Message::Event(event)))) => {
                    sink(*event);
                    Ok(())
                }
                Ok(Some(Incoming::Message(Message::Ping(n)))) => sender.enqueue(&Message::Pong(n)),
                Ok(Some(_)) => Ok(()),
            },
            _ = tokio::time::sleep(wait) => {
                match keepalive.ping() {
                    Some(n) => sender.enqueue(&Message::Ping(n)),
                    None => Ok(()),
                }
            }
        };
        if let Err(err) = sent {
            return Ended::Lost(err.to_string());
        }
    }
}
