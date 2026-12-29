//! The client's side: connects to a host, directly or through its relay, and hands back what
//! `service::spawn` hands the window, a `Handle` to send commands with and events in a sink, so
//! a window can show another Kapelle's threads as it shows its own.

use std::io;
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::{Instant, timeout};

use super::kwire;
use super::noise::{self, Receiver, Sender};
use super::pairing::PairingLink;
use super::relay::{self, Keepalive};
use super::steady::{self, KEPT_FOR, More, Speaker, Steady, talk};
use super::{Hello, Identity, Incoming, Key, Message, PROTOCOL, Purpose, Reach, Resume, Welcome};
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

/// A hello that offers no codec: what follows its welcome, if anything, is JSON.
pub(super) fn hello(name: &str,pair: Option<String>, reach: Option<Reach>) -> Hello {
    Hello { protocol: PROTOCOL, name: name.to_string(), client: format!("kapelle {}", env!("CARGO_PKG_VERSION")), pair, codecs: Vec::new(), reach,asking: false, purpose: Purpose::Steer, show: None, id: None, lean: false, resume: None }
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
    /// The kwire2 conversation its connection broke, if the host may still have it.
    going: Option<Going>,
}

impl Kept {
    #[cfg(test)]
    pub(super) fn opened(by: Command) -> Kept {
        Kept { open: Some(by), going: None }
    }

    fn follow(&mut self, command: &Command) {
        command.follow_open(&mut self.open);
    }

    fn resume(&self) -> Option<Resume> {
        self.going.as_ref().map(|going| Resume { session: going.token.clone(), have: going.steady.have() })
    }

    /// Says `command` in the conversation whose connection just broke: it goes with the next one,
    /// or is told as not known to have arrived. Back, if there is none, or the break is a long one.
    fn say_later(&mut self, command: Command) -> Option<Command> {
        match &mut self.going {
            Some(going) if going.broke.elapsed() < SHORT_BREAK => {
                going.steady.put(vec![as_message(command)]);
                going.open = self.open.clone();
                None
            }
            _ => Some(command),
        }
    }

    /// Lets go of the conversation that was, if the host can't have it any more: what isn't known
    /// to have arrived is told.
    fn give_up(&mut self, host: &str, sink: &EventSink) {
        let Some(going) = self.going.take() else { return };
        let mut others = false;
        for message in going.steady.unconfirmed() {
            match Message::from_value(message) {
                Ok(Incoming::Message(Message::Command(command))) => match *command {
                    Command::Send { thread, text, images, files, .. } => {
                        let message = format!("The connection to {host} broke, and this may not have arrived: look in the thread before you send it again.");
                        sink(Event::SendFailed { thread, text, message, images, files });
                    }
                    command => others |= !only_looks(&command),
                },
                _ => {}
            }
        }
        if others {
            sink(Event::Problem { message: format!("The connection to {host} broke, and the last thing you did there may not have arrived.") });
        }
    }
}

/// How long after a connection broke what is done meanwhile is kept for the next one: done much
/// later, it might not be what is wanted any more.
const SHORT_BREAK: Duration = Duration::from_secs(60);

fn as_message(command: Command) -> Value {
    serde_json::to_value(Message::Command(Box::new(command))).expect("messages are always JSON")
}

/// Whether `command` only asks to be shown something.
fn only_looks(command: &Command) -> bool {
    matches!(
        command,
        Command::OpenThread { .. }
            | Command::OpenThreadEnd { .. }
            | Command::CloseThread
            | Command::ReadItems { .. }
            | Command::ReadItem { .. }
            | Command::ReadFile { .. }
            | Command::ReadImage { .. }
            | Command::ReadProposal { .. }
            | Command::ListFiles { .. }
            | Command::ListFolders { .. }
            | Command::ListCommands { .. }
            | Command::SearchMessages { .. }
            | Command::WatchJob { .. }
    )
}

/// A conversation with the host.
struct Going {
    token: String,
    steady: Steady,
    /// What was last said there of the thread that is open.
    open: Option<Command>,
    /// Since when it has had no connection.
    broke: Instant,
}

/// The window's side of it, over one connection.
struct Window<'a> {
    commands: &'a mut UnboundedReceiver<Command>,
    kept: &'a mut Kept,
    /// The version of the host's Kapelle.
    kapelle: &'a str,
    sink: &'a EventSink,
    waiting: Vec<Command>,
}

impl Speaker for Window<'_> {
    async fn more(&mut self) -> More {
        match self.commands.recv().await {
            None | Some(Command::Shutdown) => More::Done,
            Some(command) => {
                match not_known_there(&command, self.kapelle) {
                    Some(answer) => (self.sink)(answer),
                    None => {
                        self.kept.follow(&command);
                        self.waiting.push(command);
                    }
                }
                More::Yes
            }
        }
    }

    fn waiting(&self) -> bool {
        !self.waiting.is_empty()
    }

    fn urgent(&self) -> bool {
        true
    }

    fn take(&mut self) -> Vec<Value> {
        self.waiting.drain(..).map(as_message).collect()
    }

    fn heard(&mut self, message: Value) {
        match Message::from_value(message) {
            Ok(Incoming::Message(Message::Event(event))) => (self.sink)(*event),
            Ok(_) => {}
            Err(err) => log::warn!("the host said something that can't be read: {err}"),
        }
    }
}

/// Talks kwire2 with the host that said `welcome`, going on with the conversation that was if it
/// has it.
async fn converse(connection: &mut Connection, welcome: &Welcome, commands: &mut UnboundedReceiver<Command>, kept: &mut Kept, host: &str, sink: &EventSink) -> Ended {
    let mut going = match (welcome.resumed, kept.going.take()) {
        (Some(theirs), Some(mut going)) => match going.steady.resume(theirs) {
            Ok(()) => going,
            Err(err) => {
                kept.going = Some(going);
                kept.give_up(host, sink);
                return Ended::Lost(err.to_string());
            }
        },
        (_, before) => {
            kept.going = before;
            kept.give_up(host, sink);
            Going { token: welcome.session.clone().unwrap_or_default(), steady: Steady::new(true), open: None, broke: Instant::now() }
        }
    };
    let mut waiting = Vec::new();
    // Another thread may have been opened while there was no connection.
    if going.open != kept.open {
        waiting.push(kept.open.clone().unwrap_or(Command::CloseThread));
    }
    let (receiver, sender) = connection;
    let mut window = Window { commands, kept, kapelle: &welcome.kapelle, sink, waiting };
    let ended = talk(&mut going.steady, receiver, sender, &mut window).await;
    // What was typed and hadn't gone goes with the rest once there is a connection.
    if window.waiting() {
        let left = window.take();
        going.steady.put(left);
    }
    going.open = kept.open.clone();
    going.broke = Instant::now();
    kept.going = Some(going);
    match ended {
        steady::Ended::Done => Ended::Quit,
        steady::Ended::Over | steady::Ended::Broken(_) => {
            kept.give_up(host, sink);
            Ended::Lost(if let steady::Ended::Broken(why) = ended { why } else { "the host closed the connection".into() })
        }
        steady::Ended::Lost(why) => Ended::Lost(why),
        steady::Ended::Elsewhere => Ended::Lost("it went elsewhere".into()),
    }
}

async fn stay_connected(host: RemoteHost, me: Identity, name: String, sink: EventSink, mut commands: UnboundedReceiver<Command>) {
    let mut kept = Kept::default();
    let mut backoff = Duration::from_secs(1);
    let say = |connected: bool, reason: Option<String>| sink(Event::RemoteHost { name: host.name.clone(), connected, reason });
    loop {
        if kept.going.as_ref().is_some_and(|going| going.broke.elapsed() > KEPT_FOR) {
            kept.give_up(&host.name, &sink);
        }
        let reason = match dial(host.key, &host.direct, host.relay.as_deref(), &me).await {
            Ok((mut receiver, mut sender)) => match greet(&mut receiver, &mut sender, Hello { codecs: vec![kwire::NAME2.into(), kwire::NAME.into()], resume: kept.resume(), ..hello(&name, None, None) }).await {
                Ok(welcome) => {
                    say(true, None);
                    let since = Instant::now();
                    let ended = if welcome.codec.as_deref() == Some(kwire::NAME2) {
                        let mut connection = (receiver, sender);
                        let ended = converse(&mut connection, &welcome, &mut commands, &mut kept, &host.name, &sink).await;
                        (receiver, sender) = connection;
                        ended
                    } else {
                        kept.give_up(&host.name, &sink);
                        connected(&mut receiver, &mut sender, &mut commands, &mut kept, &welcome.kapelle, &sink).await
                    };
                    drop(receiver);
                    // A network that comes and goes is tried again at once each time it is back.
                    if since.elapsed() >= Duration::from_secs(5) {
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
                        if let Some(command) = kept.say_later(command) {
                            offline(&command, &host.name, &sink);
                        }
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
