//! The client's side: connects to a host, directly or through its relay, and hands back what
//! `service::spawn` hands the window, a `Handle` to send commands with and events in a sink, so
//! a window can show another Kapelle's threads as it shows its own.

use std::io;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::Instant;

pub use kapelle_wire::client::Refusal;
use kapelle_wire::client::{Connection, Keepalive};

use super::noise::{Receiver, Sender};
use super::pairing::PairingLink;
use super::relay;
use super::{Hello, Identity, Incoming, Key, Message, PROTOCOL, Purpose, Reach, Welcome};
use crate::config::RemoteHost;
use crate::protocol::{Command, Event};
use crate::service::{EventSink, Handle};

/// Says hello and waits for the answer.
pub(super) async fn greet<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(receiver: &mut Receiver<R>, sender: &mut Sender<W>, hello: Hello) -> Result<Welcome, Refusal> {
    let welcome = kapelle_wire::client::greet(receiver, sender, &hello).await?;
    serde_json::from_value(welcome).map_err(|err| Refusal::Failed(format!("a welcome this build can't read: {err}")))
}

/// Connects to the host with `key`, as `kapelle_wire::client::dial` does.
pub async fn dial(key: Key, direct: &[String], relay: Option<&str>, me: &Identity) -> Result<Connection, String> {
    kapelle_wire::client::dial(key, direct, relay, me, relay::CONNECT_WAIT).await.map_err(|err| err.to_string())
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
struct Kept {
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

enum Ended {
    /// The window is closing.
    Quit,
    /// The connection broke, and why.
    Lost(String),
}

/// `kapelle`: the version of the host's.
async fn connected<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    receiver: &mut Receiver<R>,
    sender: &mut Sender<W>,
    commands: &mut UnboundedReceiver<Command>,
    kept: &mut Kept,
    kapelle: &str,
    sink: &EventSink,
) -> Ended {
    if let Some(opened) = kept.open.clone()
        && let Err(err) = sender.send(&Message::Command(Box::new(opened))).await
    {
        return Ended::Lost(err.to_string());
    }
    let mut keepalive = Keepalive::new();
    loop {
        let Some(wait) = keepalive.wait() else {
            return Ended::Lost("the host went quiet".into());
        };
        let sent = tokio::select! {
            command = commands.recv() => match command {
                None | Some(Command::Shutdown) => return Ended::Quit,
                Some(command) => match not_known_there(&command, kapelle) {
                    Some(answer) => {
                        sink(answer);
                        Ok(())
                    }
                    None => {
                        kept.follow(&command);
                        sender.send(&Message::Command(Box::new(command))).await
                    }
                },
            },
            read = receiver.recv() => match read {
                Ok(None) => return Ended::Lost("the host closed the connection".into()),
                Err(err) => return Ended::Lost(err.to_string()),
                Ok(Some(read)) => {
                    keepalive.heard();
                    match read {
                        Incoming::Message(Message::Event(event)) => {
                            sink(*event);
                            Ok(())
                        }
                        Incoming::Message(Message::Ping(n)) => sender.send(&Message::Pong(n)).await,
                        _ => Ok(()),
                    }
                }
            },
            _ = tokio::time::sleep(wait) => {
                match keepalive.ping() {
                    Some(n) => sender.send(&Message::Ping(n)).await,
                    None => Ok(()),
                }
            }
        };
        if let Err(err) = sent {
            return Ended::Lost(err.to_string());
        }
    }
}
