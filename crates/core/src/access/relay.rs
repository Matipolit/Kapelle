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
const MAX_WAITING_PER_HOST: usize = 16;
const MAX_HOSTS: usize = 256;
const MAX_PAIRS: usize = 1024;
/// With nothing received for this long a side pings; for `GIVE_UP`, it leaves.
pub const PING_AFTER: Duration = Duration::from_secs(30);
pub const GIVE_UP: Duration = Duration::from_secs(75);

/// What the relay and a registered host say to each other.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Control {
    /// A client wants in: the host is to connect with `ACCEPT <token>`.
    Incoming(String),
    Ping(u64),
    Pong(u64),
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

/// Serves relay connections on `listener` until it fails.
pub async fn serve(listener: TcpListener, me: Identity) -> io::Result<()> {
    let state = Arc::new(Mutex::new(State::default()));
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
        let (state, me) = (state.clone(), me.clone());
        tokio::spawn(async move {
            if let Err(err) = connection(stream, state, me).await {
                log::debug!("relay: {from}: {err}");
            }
        });
    }
}

async fn connection(mut stream: TcpStream, state: Arc<Mutex<State>>, me: Arc<Identity>) -> io::Result<()> {
    let line = timeout(LINE_WAIT, read_line(&mut stream)).await.map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "no first line"))??;
    let (verb, arg) = line.split_once(' ').unwrap_or((&line, ""));
    match verb {
        "HOST" => {
            let key: Key = arg.parse().map_err(io::Error::other)?;
            host(stream, key, state, &me).await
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

async fn host(mut stream: TcpStream, key: Key, state: Arc<Mutex<State>>, me: &Identity) -> io::Result<()> {
    let (proved, transport) = noise::handshake(&mut stream, me, false).await?;
    if proved != key {
        return Err(io::Error::other("a host registered a key it doesn't hold"));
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
    let (r, w) = stream.into_split();
    let (mut receiver, mut sender) = noise::split(transport, r, w);
    let ended = control(&mut receiver, &mut sender, &mut incoming).await;
    let mut state = state.lock().unwrap();
    if state.hosts.get(&key).is_some_and(|(n, _)| *n == number) {
        state.hosts.remove(&key);
        state.waiting.retain(|_, (host, _)| *host != key);
    }
    log::info!("relay: host {} left", key.short());
    ended
}

async fn control<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(receiver: &mut Receiver<R>, sender: &mut Sender<W>, incoming: &mut mpsc::UnboundedReceiver<String>) -> io::Result<()> {
    let mut pinged = 0;
    let mut last = tokio::time::Instant::now();
    loop {
        let quiet = last.elapsed();
        if quiet >= GIVE_UP {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "the host went quiet"));
        }
        let wait = if quiet >= PING_AFTER { GIVE_UP - quiet } else { PING_AFTER - quiet };
        tokio::select! {
            token = incoming.recv() => match token {
                Some(token) => send_control(sender, &Control::Incoming(token)).await?,
                // Replaced by a newer registration.
                None => return Ok(()),
            },
            read = receiver.recv_bytes() => {
                let Some(bytes) = read? else { return Ok(()) };
                last = tokio::time::Instant::now();
                if let Ok(Control::Ping(n)) = serde_json::from_slice(&bytes) {
                    send_control(sender, &Control::Pong(n)).await?;
                }
            }
            _ = tokio::time::sleep(wait) => {
                if last.elapsed() >= PING_AFTER {
                    pinged += 1;
                    send_control(sender, &Control::Ping(pinged)).await?;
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

/// A host's registration at the relay: the channel the relay tells it of clients on.
pub async fn register(relay: &str, me: &Identity) -> io::Result<(Receiver<tokio::net::tcp::OwnedReadHalf>, Sender<tokio::net::tcp::OwnedWriteHalf>)> {
    let mut stream = connect(relay).await?;
    stream.write_all(format!("HOST {}\n", me.key()).as_bytes()).await?;
    let (_, transport) = noise::handshake(&mut stream, me, true).await?;
    let (r, w) = stream.into_split();
    Ok(noise::split(transport, r, w))
}

/// A TCP connection to `address` (`host:port`), given up after 15 s.
pub(crate) async fn connect(address: &str) -> io::Result<TcpStream> {
    let stream = timeout(Duration::from_secs(15), TcpStream::connect(address)).await.map_err(|_| io::Error::new(io::ErrorKind::TimedOut, format!("{address} didn't answer")))??;
    let _ = stream.set_nodelay(true);
    Ok(stream)
}
