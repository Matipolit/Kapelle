//! "Show me" over a paired connection: a command run on the other computer with its window on this
//! one, through waypipe. Each side runs waypipe on a socket of its own, and a `stream` connection
//! carries what goes between the two: the host's `waypipe server` starts the command, the
//! client's `waypipe client` shows its windows.
//!
//! waypipe opens a connection for each one the program makes to its display, and a program may
//! make several (a browser's processes, a toolkit's clipboard). So each message begins with the
//! number of the connection it belongs to; an empty one ends that direction of it. Two numbers are
//! no connection's: `ENDED` says how the command ended, and `STILL_HERE` that the other side is.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::{Instant, sleep, timeout};

use super::noise::{Receiver, Sender};
use super::{Hello, Identity, Purpose, Show, client};
use crate::config::{RemoteHost, ensure_private_dir};
use crate::machine::program_there;
use crate::model::Id;
use crate::protocol::Event;

const ENDED: u32 = u32::MAX;
const STILL_HERE: u32 = u32::MAX - 1;
/// Something is sent at least this often, so that each side knows the other is there.
const SAY_EVERY: Duration = Duration::from_secs(15);
/// A side not heard from for this long is gone, and with it the program.
const QUIET: Duration = Duration::from_secs(50);
/// How long waypipe here gets to listen.
const LISTEN_WAIT: Duration = Duration::from_secs(5);
/// How long what the command still had to say is waited for once it ended.
const LAST_WORDS: Duration = Duration::from_secs(2);
/// How many of the last lines it printed say why it failed.
const LINES: usize = 4;
/// The most of one connection's bytes that go in a message.
const PIECE: usize = 64 * 1024;

/// How the command ended there.
#[derive(Serialize, Deserialize, Debug)]
struct End {
    ok: bool,
    /// The last it printed.
    #[serde(default)]
    said: String,
}

// ---- What both sides do

/// A file removed, and a process group stopped, when it is dropped.
struct Held {
    socket: PathBuf,
    group: Option<i32>,
}

impl Drop for Held {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket);
        // Never 0 or 1: those reach far more than its group.
        if let Some(group) = self.group.filter(|group| *group > 1) {
            // SAFETY: a signal to the process group this waypipe was started in.
            unsafe {
                libc::kill(-group, libc::SIGTERM);
            }
        }
    }
}

/// A path for a socket of waypipe's in `dir`, made private to the user.
fn socket_in(dir: &Path) -> io::Result<PathBuf> {
    ensure_private_dir(dir)?;
    // Short: a socket's path has room for little over 100 bytes.
    Ok(dir.join(format!("{}.sock", &Id::new().to_string()[..13])))
}

/// `program` with `args` and without the variables `without`, in a process group of its own, its
/// output's last lines kept.
fn spawn(program: &Path, args: &[&std::ffi::OsStr], socket: PathBuf, without: &[&str]) -> io::Result<(Child, Held, Printed)> {
    let mut command = Command::new(program);
    without.iter().for_each(|name| {
        command.env_remove(name);
    });
    command.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0).kill_on_drop(true);
    let mut child = command.spawn()?;
    let held = Held { socket, group: child.id().and_then(|pid| i32::try_from(pid).ok()) };
    let printed = Printed::default();
    if let Some(out) = child.stdout.take() {
        printed.keep(out);
    }
    if let Some(err) = child.stderr.take() {
        printed.keep(err);
    }
    Ok((child, held, printed))
}

/// The last lines a program printed.
#[derive(Clone, Default)]
struct Printed(Arc<Mutex<VecDeque<String>>>);

impl Printed {
    fn keep(&self, from: impl AsyncRead + Unpin + Send + 'static) {
        let lines = self.0.clone();
        crate::task::spawn(async move {
            let mut from = BufReader::new(from);
            let mut line = Vec::new();
            // Bounded: a program that prints without a line's end isn't kept whole.
            while (&mut from).take(4096).read_until(b'\n', &mut line).await.is_ok_and(|read| read > 0) {
                let text = String::from_utf8_lossy(&line).trim().to_owned();
                line.clear();
                if text.is_empty() {
                    continue;
                }
                let mut lines = lines.lock().unwrap();
                if lines.len() == LINES {
                    lines.pop_front();
                }
                lines.push_back(text);
            }
        });
    }

    fn text(&self) -> String {
        self.0.lock().unwrap().iter().cloned().collect::<Vec<_>>().join("\n")
    }
}

/// The connections carried: where each one's bytes from the other side are written.
type Writers = Arc<tokio::sync::Mutex<HashMap<u32, OwnedWriteHalf>>>;
type Outgoing = mpsc::Sender<(u32, Vec<u8>)>;

/// Reads the connection `id` into `out` until it ends, which is said too.
async fn read_all(id: u32, mut from: OwnedReadHalf, out: Outgoing) {
    let mut buffer = vec![0u8; PIECE];
    loop {
        match from.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if out.send((id, buffer[..n].to_vec())).await.is_err() {
                    return;
                }
            }
        }
    }
    let _ = out.send((id, Vec::new())).await;
}

/// Sends what the connections say, each message with its number, until they are all let go of.
/// Apart from what comes in, so that two sides both sending never wait for each other.
async fn send_all<W: AsyncWrite + Unpin>(sender: &mut Sender<W>, mut out: mpsc::Receiver<(u32, Vec<u8>)>) -> io::Result<()> {
    loop {
        let (id, bytes) = match timeout(SAY_EVERY, out.recv()).await {
            Ok(Some(message)) => message,
            Ok(None) => return Ok(()),
            Err(_) => (STILL_HERE, Vec::new()),
        };
        let mut message = id.to_be_bytes().to_vec();
        message.extend_from_slice(&bytes);
        sender.send_bytes(&message).await?;
        if id == ENDED {
            return Ok(());
        }
    }
}

/// The next message: whose it is, and what it says; `None`: the other side ended.
async fn next<R: AsyncRead + Unpin>(receiver: &mut Receiver<R>) -> io::Result<Option<(u32, Vec<u8>)>> {
    let read = timeout(QUIET, receiver.recv_bytes()).await.map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "the other computer went quiet"))?;
    let Some(mut bytes) = read? else { return Ok(None) };
    if bytes.len() < 4 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "a message with no connection's number"));
    }
    let rest = bytes.split_off(4);
    Ok(Some((u32::from_be_bytes(bytes.try_into().expect("four bytes")), rest)))
}

/// Hands `bytes` to the connection `id`; none ends it. One that is gone takes nothing.
async fn write_to(writers: &Writers, id: u32, bytes: &[u8]) {
    let mut writers = writers.lock().await;
    let written = match writers.get_mut(&id) {
        Some(writer) if !bytes.is_empty() => writer.write_all(bytes).await.is_ok(),
        Some(writer) => {
            let _ = writer.shutdown().await;
            false
        }
        None => return,
    };
    if !written {
        writers.remove(&id);
    }
}

// ---- The host's side

/// What a `stream` connection runs here, once its key was found to be allowed it.
#[derive(Clone, Debug)]
pub struct ShowPlace {
    pub waypipe: String,
    /// Where waypipe's sockets go: the service's runtime folder.
    pub dir: PathBuf,
    pub cwd: String,
    pub command: String,
}

/// The command started, its windows waiting for the client to show them.
pub struct Started {
    child: Child,
    listener: UnixListener,
    printed: Printed,
    _held: Held,
}

/// Starts the command of `place` in waypipe.
pub fn start(place: &ShowPlace) -> io::Result<Started> {
    let socket = socket_in(&place.dir)?;
    let listener = UnixListener::bind(&socket)?;
    let script = crate::machine::show_me::script(&place.cwd, &place.command);
    let args = ["--socket".as_ref(), socket.as_os_str(), "server".as_ref(), "--".as_ref(), "sh".as_ref(), "-c".as_ref(), script.as_ref()];
    // Not the desktop here, if there is one: an X11 program would open its window on it.
    match spawn(Path::new(&place.waypipe), &args, socket.clone(), &["DISPLAY", "XAUTHORITY"]) {
        Ok((child, held, printed)) => Ok(Started { child, listener, printed, _held: held }),
        Err(err) => {
            let _ = std::fs::remove_file(&socket);
            Err(err)
        }
    }
}

/// Carries the command's windows to the client until the command ends, the client leaves, or the
/// service lets it go (`events` closes); then the command is stopped, if it still runs.
pub(super) async fn serve<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(receiver: &mut Receiver<R>, sender: &mut Sender<W>, events: &mut mpsc::UnboundedReceiver<Event>, started: Started) -> io::Result<()> {
    let Started { mut child, listener, printed, _held } = started;
    let (out, outgoing) = mpsc::channel(16);
    let writers = Writers::default();
    let running = async {
        let mut readers = JoinSet::new();
        let mut last: u32 = 0;
        let status = loop {
            tokio::select! {
                taken = listener.accept() => {
                    let Ok((stream, _)) = taken else { continue };
                    let (r, w) = stream.into_split();
                    last += 1;
                    writers.lock().await.insert(last, w);
                    readers.spawn(read_all(last, r, out.clone()));
                }
                status = child.wait() => break status,
            }
        };
        // What it had said when it ended is on its way still.
        let _ = timeout(LAST_WORDS, async { while readers.join_next().await.is_some() {} }).await;
        readers.abort_all();
        let ok = status.is_ok_and(|status| status.success());
        let end = End { ok, said: if ok { String::new() } else { printed.text() } };
        let _ = out.send((ENDED, serde_json::to_vec(&end).expect("always JSON"))).await;
        std::future::pending::<()>().await
    };
    let incoming = async {
        while let Some((id, bytes)) = next(receiver).await? {
            write_to(&writers, id, &bytes).await;
        }
        Ok(())
    };
    tokio::select! {
        sent = send_all(sender, outgoing) => sent,
        ended = incoming => ended,
        // Nothing is sent on it but its end.
        _ = async { while events.recv().await.is_some() {} } => Ok(()),
        _ = running => Ok(()),
    }
}

// ---- The side the windows show on

/// A command shown here from another computer. Dropped, it is stopped there and its windows go.
pub struct ShowMe {
    carrying: JoinHandle<Result<(), String>>,
}

impl ShowMe {
    /// Waits until it ends. `Err`: not well, and what it last printed, or why the connection broke.
    pub async fn ended(&mut self) -> Result<(), String> {
        (&mut self.carrying).await.unwrap_or_else(|err| Err(err.to_string()))
    }
}

impl Drop for ShowMe {
    fn drop(&mut self) {
        self.carrying.abort();
    }
}

/// Asks `host` to run what `what` says with its windows here. `waypipe`: the program that shows
/// them; `dir`: where its socket goes. `Err`: why it couldn't be started, in words for the user.
pub async fn show(host: RemoteHost, me: Identity, name: String, what: Show, waypipe: PathBuf, dir: &Path) -> Result<ShowMe, String> {
    if !program_there(&waypipe.to_string_lossy()) {
        return Err("waypipe isn't installed on this computer".into());
    }
    let hello = Hello { purpose: Purpose::Stream, show: Some(what), ..client::hello(&name, None, None) };
    let (mut receiver, mut sender) = client::dial(host.key, &host.direct, host.relay.as_deref(), &me).await?;
    if let Err(refusal) = client::greet(&mut receiver, &mut sender, hello).await {
        return Err(match refusal {
            client::Refusal::Refused(reason) | client::Refusal::Failed(reason) => reason,
        });
    }
    let couldnt = |err: io::Error| format!("waypipe couldn't be started on this computer: {err}");
    let socket = socket_in(dir).map_err(couldnt)?;
    let args = ["--socket".as_ref(), socket.as_os_str(), "client".as_ref()];
    let (child, held, printed) = spawn(&waypipe, &args, socket.clone(), &[]).map_err(couldnt)?;
    let carrying = crate::task::spawn(async move {
        // Stopped with the task, whichever way it ends.
        let (mut child, _held) = (child, held);
        let (out, outgoing) = mpsc::channel(16);
        let writers = Writers::default();
        let incoming = async {
            loop {
                match next(&mut receiver).await {
                    Ok(Some((ENDED, end))) => {
                        let end: End = serde_json::from_slice(&end).unwrap_or(End { ok: false, said: String::new() });
                        // Its windows close with their connections, not before what they drew last.
                        for (_, mut writer) in writers.lock().await.drain() {
                            let _ = writer.shutdown().await;
                        }
                        return if end.ok { Ok(()) } else { Err(end.said) };
                    }
                    Ok(Some((STILL_HERE, _))) => {}
                    Ok(Some((id, bytes))) => {
                        if !writers.lock().await.contains_key(&id) {
                            if bytes.is_empty() {
                                continue;
                            }
                            let (r, w) = listening(&socket).await.map_err(couldnt)?.into_split();
                            writers.lock().await.insert(id, w);
                            crate::task::spawn(read_all(id, r, out.clone()));
                        }
                        write_to(&writers, id, &bytes).await;
                    }
                    Ok(None) => return Err("the connection ended".into()),
                    Err(err) => return Err(err.to_string()),
                }
            }
        };
        let ended = tokio::select! {
            ended = incoming => ended,
            sent = send_all(&mut sender, outgoing) => sent.map_err(|err| err.to_string()),
            status = child.wait() => {
                let said = printed.text();
                Err(if said.is_empty() { format!("waypipe ended on this computer ({})", status.map_or_else(|err| err.to_string(), |status| status.to_string())) } else { said })
            }
        };
        sender.shutdown().await;
        ended
    });
    Ok(ShowMe { carrying })
}

/// Connects to waypipe here, which may still be starting.
async fn listening(socket: &Path) -> io::Result<UnixStream> {
    let started = Instant::now();
    loop {
        match UnixStream::connect(socket).await {
            Ok(stream) => return Ok(stream),
            Err(err) if started.elapsed() >= LISTEN_WAIT => return Err(err),
            Err(_) => sleep(Duration::from_millis(20)).await,
        }
    }
}
