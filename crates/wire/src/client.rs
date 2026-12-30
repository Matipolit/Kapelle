//! A client's way to a host: directly or through its relay, the first that answers with the host's
//! key; then its hello, and the host's answer.

use std::io;
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::time::timeout;

use crate::noise::{self, Receiver, Sender};
use crate::{Identity, Key};

/// How long the handshake and the host's answer may take.
const ANSWER_WAIT: Duration = Duration::from_secs(20);
/// The longest first line of a relay's connection.
const MAX_LINE: usize = 200;
/// How long the relay has to answer: it waits 10 s for the host itself.
const LINE_WAIT: Duration = Duration::from_secs(15);
/// With nothing received for this long a side pings, and again after each `PING_AGAIN`; for
/// `GIVE_UP`, it leaves.
pub const PING_AFTER: Duration = Duration::from_secs(30);
const PING_AGAIN: Duration = Duration::from_secs(15);
pub const GIVE_UP: Duration = Duration::from_secs(75);

/// When a side pings a quiet peer, and when it gives the peer up (`PING_AFTER`, `GIVE_UP`).
pub struct Keepalive {
    last: tokio::time::Instant,
    /// The same by the clock that goes on while the computer or the phone sleeps: a peer isn't
    /// taken for there because nobody was awake to miss it.
    last_awake: Duration,
    pinged: u64,
}

impl Keepalive {
    pub fn new() -> Keepalive {
        Keepalive { last: tokio::time::Instant::now(), last_awake: since_boot(), pinged: 0 }
    }

    /// How long nothing has come.
    fn quiet(&self) -> Duration {
        self.last.elapsed().max(since_boot().saturating_sub(self.last_awake))
    }

    /// How long to wait for the peer before a ping may be due; `None` once it has been quiet too
    /// long.
    pub fn wait(&self) -> Option<Duration> {
        let quiet = self.quiet();
        if quiet >= GIVE_UP {
            return None;
        }
        // The wait itself stands still while the phone sleeps: not long, so that a peer lost
        // meanwhile is soon found out.
        Some(if quiet >= PING_AFTER { (GIVE_UP - quiet).min(PING_AGAIN) } else { PING_AFTER - quiet })
    }

    /// Counts what `receiver` got of a message still arriving, and what `sender` got through of one
    /// still going, as word of the peer.
    pub fn note<R: AsyncRead + Unpin, W>(&mut self, receiver: &Receiver<R>, sender: &Sender<W>) {
        self.came(receiver.heard_at().max(sender.moved_at().unwrap_or(self.last)));
    }

    /// There was word of the peer at `last`.
    pub fn came(&mut self, last: tokio::time::Instant) {
        if last > self.last {
            self.last_awake = since_boot().saturating_sub(last.elapsed()).max(self.last_awake);
            self.last = last;
        }
    }

    /// Something came from the peer.
    pub fn heard(&mut self) {
        self.last = tokio::time::Instant::now();
        self.last_awake = since_boot();
    }

    /// The number of the ping to send now, if the peer has been quiet long enough.
    pub fn ping(&mut self) -> Option<u64> {
        (self.quiet() >= PING_AFTER).then(|| {
            self.pinged += 1;
            self.pinged
        })
    }
}

/// How long the machine has been up, its sleep counted.
pub(crate) fn since_boot() -> Duration {
    let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: it writes the time into the struct it is given.
    unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut now) };
    let now = Duration::new(now.tv_sec as u64, now.tv_nsec as u32);
    #[cfg(test)]
    let now = now + SLEPT.get();
    now
}

#[cfg(test)]
thread_local! {
    /// How long the machine is to have slept, for a test.
    pub(crate) static SLEPT: std::cell::Cell<Duration> = const { std::cell::Cell::new(Duration::ZERO) };
}

pub type Connection = (Receiver<OwnedReadHalf>, Sender<OwnedWriteHalf>);

/// No address and no relay led to the host.
#[derive(Clone, Debug, PartialEq)]
pub struct NotReached {
    /// What came of each, in words for the user.
    pub said: String,
    /// Kapelles answered at every one of them, and none was the host: trying again won't help.
    pub another_key: bool,
}

impl std::fmt::Display for NotReached {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.said)
    }
}

/// Who answered isn't the host.
#[derive(Debug)]
struct AnotherKey {
    answered: Key,
    wanted: Key,
}

impl std::error::Error for AnotherKey {}

impl std::fmt::Display for AnotherKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "another computer answered there (key {} where {} was expected)", self.answered.short(), self.wanted.short())
    }
}

/// How long the direct addresses have before the relay is tried beside them.
const RELAY_HEAD_START: Duration = Duration::from_millis(500);

/// Connects to the host with `key`: at every one of `direct` at once, and through `relay` after a
/// head start; the first to answer is kept. The connection is the host's only if its key is
/// `key`. (One by one, a host's LAN addresses seen from another network kept the relay waiting
/// for each to time out.) `wait`: how long an address has to take the connection.
pub async fn dial(key: Key, direct: &[String], relay: Option<&str>, me: &Identity, wait: Duration) -> Result<Connection, NotReached> {
    let mut attempts = tokio::task::JoinSet::new();
    for address in direct {
        let (address, me) = (address.clone(), me.clone());
        attempts.spawn(async move {
            let made = async { secure(connect(&address, wait).await?, key, &me).await }.await;
            (address, made)
        });
    }
    if let Some(relay) = relay {
        let (relay, me, beside) = (relay.to_string(), me.clone(), !direct.is_empty());
        attempts.spawn(async move {
            if beside {
                tokio::time::sleep(RELAY_HEAD_START).await;
            }
            let made = async { secure(join(&relay, key, wait).await?, key, &me).await }.await;
            (format!("through {relay}"), made)
        });
    }
    if attempts.is_empty() {
        return Err(NotReached { said: "there is no address and no relay to reach it by".into(), another_key: false });
    }
    let (mut failed, mut others) = (Vec::new(), 0);
    while let Some(done) = attempts.join_next().await {
        match done {
            // The others are let go with the set.
            Ok((_, Ok(connection))) => return Ok(connection),
            Ok((label, Err(err))) => {
                others += usize::from(err.get_ref().is_some_and(|err| err.is::<AnotherKey>()));
                failed.push(format!("{label}: {err}"));
            }
            Err(err) => failed.push(err.to_string()),
        }
    }
    Err(NotReached { another_key: others == failed.len(), said: failed.join("; ") })
}

async fn secure(mut stream: tokio::net::TcpStream, key: Key, me: &Identity) -> io::Result<Connection> {
    let (peer, transport) = timeout(ANSWER_WAIT, noise::handshake(&mut stream, me, true)).await.map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "the handshake took too long"))??;
    if peer != key {
        return Err(io::Error::other(AnotherKey { answered: peer, wanted: key }));
    }
    let (r, w) = stream.into_split();
    Ok(noise::split(transport, r, w))
}

/// Says `hello` and waits for the host's welcome, which it gives; what comes after it comes in the
/// codec it names, and goes in it.
pub async fn greet<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(receiver: &mut Receiver<R>, sender: &mut Sender<W>, hello: &impl Serialize) -> Result<Value, Refusal> {
    let failed = |err: io::Error| Refusal::Failed(err.to_string());
    sender.send(&json!({ "hello": hello })).await.map_err(failed)?;
    loop {
        let mut answer = match timeout(ANSWER_WAIT, receiver.recv::<Value>()).await {
            Err(_) => return Err(Refusal::Failed("it didn't answer".into())),
            Ok(read) => read.map_err(failed)?.ok_or_else(|| Refusal::Failed("it closed the connection".into()))?,
        };
        if let Some(reason) = answer.pointer("/refused/reason").and_then(Value::as_str) {
            return Err(Refusal::Refused(reason.to_string()));
        }
        if let Some(welcome) = answer.get_mut("welcome").map(Value::take) {
            if welcome["codec"] == crate::kwire::NAME {
                receiver.speak_kwire();
                sender.speak_kwire();
            }
            return Ok(welcome);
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

/// Reads one line, without its `\n`, of at most `MAX_LINE` bytes, byte by byte so nothing past it
/// is taken from the stream.
pub async fn read_line<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<String> {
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
pub async fn ask(mut stream: TcpStream, line: String) -> io::Result<TcpStream> {
    stream.write_all(line.as_bytes()).await?;
    let answer = timeout(LINE_WAIT, read_line(&mut stream)).await.map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "the relay didn't answer"))??;
    match answer.as_str() {
        "OK" => Ok(stream),
        _ => Err(io::Error::other(format!("the relay said: {}", answer.strip_prefix("NO ").unwrap_or(&answer)))),
    }
}

/// A client's connection to `host` through the relay at `relay`, ready for the handshake.
pub async fn join(relay: &str, host: Key, wait: Duration) -> io::Result<TcpStream> {
    let stream = connect(relay, wait).await?;
    ask(stream, format!("JOIN {host}\n")).await
}

/// A TCP connection to `address` (`host:port`), given up after `wait`. Why there is none is said
/// without the address, which who shows it says.
pub async fn connect(address: &str, wait: Duration) -> io::Result<TcpStream> {
    let made = timeout(wait, TcpStream::connect(address)).await.map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "no answer"))?;
    let stream = made.map_err(|err| match err.kind() {
        kind @ io::ErrorKind::ConnectionRefused => io::Error::new(kind, "nothing listens there"),
        _ => err,
    })?;
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_quiet_peer_is_pinged_then_given_up() {
        let mut keepalive = Keepalive::new();
        assert!(keepalive.ping().is_none());
        assert!(keepalive.wait().unwrap() <= PING_AFTER);
        tokio::time::advance(PING_AFTER).await;
        assert_eq!(keepalive.ping(), Some(1));
        // However long is left: the wait stands still while a phone sleeps.
        assert_eq!(keepalive.wait(), Some(PING_AGAIN));
        tokio::time::advance(Duration::from_secs(40)).await;
        assert!(keepalive.wait().unwrap() <= Duration::from_secs(5));
        tokio::time::advance(Duration::from_secs(5)).await;
        assert_eq!(keepalive.wait(), None);
        keepalive.heard();
        assert!(keepalive.ping().is_none() && keepalive.wait().is_some());
    }

    #[tokio::test]
    async fn why_an_address_didnt_work_is_said_in_words() {
        let key = Identity::generate().key();
        let failed = dial(key, &["127.0.0.1:1".into()], None, &Identity::generate(), Duration::from_secs(5)).await.err().unwrap();
        assert_eq!(failed, NotReached { said: "127.0.0.1:1: nothing listens there".into(), another_key: false });
    }
}
