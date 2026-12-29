//! The relay: a server both a host and its clients can reach, which joins a client's connection
//! to its host's and copies bytes between them, unread: what travels is sealed end to end.
//!
//! Every connection starts with one line: `HOST <key>` (a host making itself reachable; then a
//! Noise handshake proves it holds the key, and the relay tells it of clients over that channel),
//! `JOIN <key>` (a client), or `ACCEPT <token>` (the host's connection for one client).

use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;

use super::noise::{self, Receiver, Sender};
use super::{Identity, Key, hex, random_bytes};

/// The longest first line.
const MAX_LINE: usize = 200;
/// How long a connection has to send its first line, and a host to take a client.
const LINE_WAIT: Duration = Duration::from_secs(10);
/// How long a host waits for the relay to say it is registered.
const CONFIRM_WAIT: Duration = Duration::from_secs(3);
const MAX_WAITING_PER_HOST: usize = 16;
const MAX_HOSTS: usize = 256;
const MAX_PAIRS: usize = 1024;
/// With nothing received for this long a side pings; for `GIVE_UP`, it leaves.
pub const PING_AFTER: Duration = Duration::from_secs(30);
pub const GIVE_UP: Duration = Duration::from_secs(75);

/// When a side pings a quiet peer, and when it gives the peer up (`PING_AFTER`, `GIVE_UP`).
pub(crate) struct Keepalive {
    last: tokio::time::Instant,
    pinged: u64,
}

impl Keepalive {
    pub(crate) fn new() -> Keepalive {
        Keepalive { last: tokio::time::Instant::now(), pinged: 0 }
    }

    /// How long to wait for the peer before a ping may be due; `None` once it has been quiet too
    /// long.
    pub(crate) fn wait(&self) -> Option<Duration> {
        let quiet = self.last.elapsed();
        if quiet >= GIVE_UP {
            return None;
        }
        Some(if quiet >= PING_AFTER { GIVE_UP - quiet } else { PING_AFTER - quiet })
    }

    /// Something came from the peer.
    pub(crate) fn heard(&mut self) {
        self.last = tokio::time::Instant::now();
    }

    /// Counts what `receiver` got of a message still arriving, and what `sender` got through of one
    /// still going, as word of the peer.
    pub(crate) fn note<R: AsyncRead + Unpin, W>(&mut self, receiver: &Receiver<R>, sender: &Sender<W>) {
        self.last = self.last.max(receiver.heard_at()).max(sender.moved_at().unwrap_or(self.last));
    }

    /// The number of the ping to send now, if the peer has been quiet long enough.
    pub(crate) fn ping(&mut self) -> Option<u64> {
        (self.last.elapsed() >= PING_AFTER).then(|| {
            self.pinged += 1;
            self.pinged
        })
    }
}

/// What the relay and a registered host say to each other.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Control {
    /// A client wants in: the host is to connect with `ACCEPT <token>`.
    Incoming(String),
    Ping(u64),
    Pong(u64),
    /// From a host, first: that it knows the relay's password (`proof`), in hex; empty from a
    /// host that was given none.
    Proof(String),
    /// From the relay: the host is registered.
    Registered,
    /// From the relay, before it hangs up: why the host isn't registered, for its user.
    Refused(String),
}

/// What a host says to show it knows `password`, on the connection whose handshake hashed to
/// `handshake`: a keyed hash of that hash, so the password itself never travels, and what was
/// said on one connection (to someone posing as the relay, say) is no use on another.
pub fn proof(password: &str, handshake: &[u8]) -> Vec<u8> {
    use hmac::{KeyInit, Mac};
    let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(password.as_bytes()).expect("any length is a key");
    mac.update(b"kapelle-relay-password-1");
    mac.update(handshake);
    mac.finalize().into_bytes().to_vec()
}

/// Whether `given` (hex) is `proof(password, handshake)`, compared in constant time.
fn proved(password: &str, handshake: &[u8], given: &str) -> bool {
    let Some(given) = super::unhex(given) else { return false };
    let wanted = proof(password, handshake);
    given.len() == wanted.len() && given.iter().zip(&wanted).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

#[derive(Default)]
struct State {
    /// Each registered host's channel, with the registration's number.
    hosts: HashMap<Key, (u64, mpsc::UnboundedSender<String>)>,
    /// Clients waiting for their host, by token.
    waiting: HashMap<String, (Key, oneshot::Sender<TcpStream>)>,
    pairs: usize,
    registrations: u64,
}

/// Serves relay connections on `listener` until it fails. With a `password`, only hosts that show
/// they know it are registered, so only they, and the clients that ask for them, use the relay.
pub async fn serve(listener: TcpListener, me: Identity, password: Option<String>) -> io::Result<()> {
    let state = Arc::new(Mutex::new(State::default()));
    let password = Arc::new(password.filter(|password| !password.is_empty()));
    let me = Arc::new(me);
    loop {
        let (stream, from) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(err) => {
                log::warn!("relay: couldn't take a connection: {err}");
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
        };
        let _ = stream.set_nodelay(true);
        let (state, me, password) = (state.clone(), me.clone(), password.clone());
        crate::task::spawn(async move {
            if let Err(err) = connection(stream, state, me, password.as_deref()).await {
                log::debug!("relay: {from}: {err}");
            }
        });
    }
}

async fn connection(mut stream: TcpStream, state: Arc<Mutex<State>>, me: Arc<Identity>, password: Option<&str>) -> io::Result<()> {
    let line = timeout(LINE_WAIT, read_line(&mut stream)).await.map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "no first line"))??;
    let (verb, arg) = line.split_once(' ').unwrap_or((&line, ""));
    match verb {
        "HOST" => {
            let key: Key = arg.parse().map_err(io::Error::other)?;
            host(stream, key, state, &me, password).await
        }
        "JOIN" => {
            let key: Key = arg.parse().map_err(io::Error::other)?;
            join_host(stream, key, state).await
        }
        "ACCEPT" => {
            let waiting = state.lock().unwrap().waiting.remove(arg);
            match waiting {
                Some((_, give)) => {
                    let _ = give.send(stream);
                    Ok(())
                }
                None => stream.write_all(b"NO that client is gone\n").await,
            }
        }
        _ => stream.write_all(b"NO say HOST, JOIN or ACCEPT\n").await,
    }
}

async fn host(mut stream: TcpStream, key: Key, state: Arc<Mutex<State>>, me: &Identity, password: Option<&str>) -> io::Result<()> {
    let (holder, transport, handshake) = noise::handshake_hashed(&mut stream, me, false).await?;
    if holder != key {
        return Err(io::Error::other("a host registered a key it doesn't hold"));
    }
    let (r, w) = stream.into_split();
    let (mut receiver, mut sender) = noise::split(transport, r, w);
    if let Some(password) = password {
        // The first thing it says, or it isn't registered.
        let first = timeout(LINE_WAIT, receiver.recv_bytes()).await.ok().and_then(|read| read.ok().flatten());
        let refusal = match first.as_deref().map(serde_json::from_slice::<Control>) {
            Some(Ok(Control::Proof(given))) if proved(password, &handshake, &given) => None,
            Some(Ok(Control::Proof(given))) if !given.is_empty() => Some("The relay's password is wrong."),
            _ => Some("This relay wants a password: give it in Settings → Computers."),
        };
        if let Some(reason) = refusal {
            log::info!("relay: host {} refused: {reason}", key.short());
            let _ = send_control(&mut sender, &Control::Refused(reason.into())).await;
            sender.shutdown().await;
            return Ok(());
        }
    }
    let (tokens, mut incoming) = mpsc::unbounded_channel();
    let number = {
        let mut state = state.lock().unwrap();
        if state.hosts.len() >= MAX_HOSTS && !state.hosts.contains_key(&key) {
            return Err(io::Error::other("too many hosts"));
        }
        state.registrations += 1;
        let number = state.registrations;
        // A host registering again replaces its old registration, which then ends.
        state.hosts.insert(key, (number, tokens));
        number
    };
    log::info!("relay: host {} registered", key.short());
    let ended = match send_control(&mut sender, &Control::Registered).await {
        Ok(()) => control(&mut receiver, &mut sender, &mut incoming).await,
        Err(err) => Err(err),
    };
    let mut state = state.lock().unwrap();
    if state.hosts.get(&key).is_some_and(|(n, _)| *n == number) {
        state.hosts.remove(&key);
        state.waiting.retain(|_, (host, _)| *host != key);
    }
    log::info!("relay: host {} left", key.short());
    ended
}

async fn control<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(receiver: &mut Receiver<R>, sender: &mut Sender<W>, incoming: &mut mpsc::UnboundedReceiver<String>) -> io::Result<()> {
    let mut keepalive = Keepalive::new();
    loop {
        let Some(wait) = keepalive.wait() else {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "the host went quiet"));
        };
        tokio::select! {
            token = incoming.recv() => match token {
                Some(token) => send_control(sender, &Control::Incoming(token)).await?,
                // Replaced by a newer registration.
                None => return Ok(()),
            },
            read = receiver.recv_bytes() => {
                let Some(bytes) = read? else { return Ok(()) };
                keepalive.heard();
                if let Ok(Control::Ping(n)) = serde_json::from_slice(&bytes) {
                    send_control(sender, &Control::Pong(n)).await?;
                }
            }
            _ = tokio::time::sleep(wait) => {
                if let Some(n) = keepalive.ping() {
                    send_control(sender, &Control::Ping(n)).await?;
                }
            }
        }
    }
}

pub(crate) async fn send_control<W: AsyncWrite + Unpin>(sender: &mut Sender<W>, message: &Control) -> io::Result<()> {
    sender.send_bytes(&serde_json::to_vec(message).expect("JSON")).await
}

async fn join_host(mut client: TcpStream, key: Key, state: Arc<Mutex<State>>) -> io::Result<()> {
    let token = hex(&random_bytes(16));
    let (give, take) = oneshot::channel();
    let refused = {
        let mut state = state.lock().unwrap();
        let waiting = state.waiting.values().filter(|(host, _)| *host == key).count();
        match state.hosts.get(&key) {
            None => Some("the host isn't reachable through this relay now"),
            Some(_) if waiting >= MAX_WAITING_PER_HOST => Some("too many clients wait for that host"),
            Some(_) if state.pairs >= MAX_PAIRS => Some("the relay is full"),
            Some((_, tokens)) => {
                let _ = tokens.send(token.clone());
                state.waiting.insert(token.clone(), (key, give));
                None
            }
        }
    };
    if let Some(reason) = refused {
        return client.write_all(format!("NO {reason}\n").as_bytes()).await;
    }
    let mut host = match timeout(LINE_WAIT, take).await {
        Ok(Ok(host)) => host,
        _ => {
            state.lock().unwrap().waiting.remove(&token);
            return client.write_all(b"NO the host didn't answer\n").await;
        }
    };
    host.write_all(b"OK\n").await?;
    client.write_all(b"OK\n").await?;
    state.lock().unwrap().pairs += 1;
    let copied = tokio::io::copy_bidirectional(&mut client, &mut host).await;
    state.lock().unwrap().pairs -= 1;
    copied.map(|_| ())
}

/// Reads one line, without its `\n`, of at most `MAX_LINE` bytes, byte by byte so nothing past it
/// is taken from the stream.
pub(crate) async fn read_line<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<String> {
    let mut line = Vec::new();
    loop {
        let byte = r.read_u8().await?;
        if byte == b'\n' {
            break;
        }
        if line.len() >= MAX_LINE {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "the line is too long"));
        }
        line.push(byte);
    }
    String::from_utf8(line).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "the line isn't text"))
}

/// Writes `line` and waits for the relay's `OK`, which leaves the stream to the two ends.
async fn ask(mut stream: TcpStream, line: String) -> io::Result<TcpStream> {
    stream.write_all(line.as_bytes()).await?;
    let answer = timeout(LINE_WAIT + Duration::from_secs(5), read_line(&mut stream)).await.map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "the relay didn't answer"))??;
    match answer.as_str() {
        "OK" => Ok(stream),
        _ => Err(io::Error::other(format!("the relay said: {}", answer.strip_prefix("NO ").unwrap_or(&answer)))),
    }
}

/// A client's connection to `host` through the relay at `relay`, ready for the handshake.
pub async fn join(relay: &str, host: Key) -> io::Result<TcpStream> {
    let stream = connect(relay).await?;
    ask(stream, format!("JOIN {host}\n")).await
}

/// The host's connection for the client the relay gave `token` for.
pub async fn accept(relay: &str, token: &str) -> io::Result<TcpStream> {
    let stream = connect(relay).await?;
    ask(stream, format!("ACCEPT {token}\n")).await
}

/// A host's registration at the relay: the channel the relay tells it of clients on. With the
/// relay's `password`, the host first shows it knows it.
pub async fn register(relay: &str, me: &Identity, password: Option<&str>) -> io::Result<(Receiver<tokio::net::tcp::OwnedReadHalf>, Sender<tokio::net::tcp::OwnedWriteHalf>)> {
    let mut stream = connect(relay).await?;
    stream.write_all(format!("HOST {}\n", me.key()).as_bytes()).await?;
    let (_, transport, handshake) = noise::handshake_hashed(&mut stream, me, true).await?;
    let (r, w) = stream.into_split();
    let (mut receiver, mut sender) = noise::split(transport, r, w);
    let shown = password.filter(|password| !password.is_empty()).map(|password| hex(&proof(password, &handshake))).unwrap_or_default();
    send_control(&mut sender, &Control::Proof(shown)).await?;
    // The relay says at once whether the host is registered; one from before it said so says
    // nothing, and is taken at its word after a moment.
    match timeout(CONFIRM_WAIT, receiver.recv_bytes()).await {
        Err(_) => {}
        Ok(read) => {
            let bytes = read?.ok_or_else(|| io::Error::other("the relay closed the connection"))?;
            if let Ok(Control::Refused(reason)) = serde_json::from_slice(&bytes) {
                return Err(io::Error::other(reason));
            }
        }
    }
    Ok((receiver, sender))
}

/// A TCP connection to `address` (`host:port`), given up after 15 s.
pub(crate) async fn connect(address: &str) -> io::Result<TcpStream> {
    let stream = timeout(Duration::from_secs(15), TcpStream::connect(address)).await.map_err(|_| io::Error::new(io::ErrorKind::TimedOut, format!("{address} didn't answer")))??;
    let _ = stream.set_nodelay(true);
    Ok(stream)
}
