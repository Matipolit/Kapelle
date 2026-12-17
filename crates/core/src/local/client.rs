//! The window's side of the window socket: connects to the service on this computer, stays
//! connected across its restarts, and turns what it says into events, as `access::client` does
//! for another Kapelle's.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::net::UnixStream;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use super::{Hello, Message, Raise, Welcome, handed_over_from};
use crate::model::Id;
use crate::protocol::{Command, Event};
use crate::service::{EventSink, Handle};

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// How long the service has to answer a hello.
const WELCOME_WAIT: Duration = Duration::from_secs(10);

/// What `look` found at the window socket.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look {
    /// No service: nothing there, a socket nothing listens on (taken away), or one that doesn't
    /// answer.
    Absent,
    /// A window onto it was open, and was raised.
    Raised,
    /// A service runs, with no window of this version open: this start is to be its window.
    There,
}

/// Asks the service at `socket` whether it runs and has a window open, which it then raises
/// (with `activation_token`, on Wayland). Blocks for at most `WELCOME_WAIT`.
pub fn look(socket: &Path, activation_token: Option<String>) -> Look {
    let mut stream = match std::os::unix::net::UnixStream::connect(socket) {
        Ok(stream) => stream,
        Err(err) if err.kind() == std::io::ErrorKind::ConnectionRefused => {
            log::info!("{} was left by a Kapelle that ended; taking it away", socket.display());
            let _ = std::fs::remove_file(socket);
            return Look::Absent;
        }
        Err(err) => {
            if err.kind() != std::io::ErrorKind::NotFound {
                log::info!("no Kapelle to open a window onto at {}: {err}", socket.display());
            }
            return Look::Absent;
        }
    };
    let hello = Message::Hello(Hello { kapelle: VERSION.into(), env: Vec::new(), raise: Some(Raise { activation_token }) });
    let welcome = stream.set_read_timeout(Some(WELCOME_WAIT)).and_then(|()| write_blocking(&mut stream, &hello)).and_then(|()| read_blocking(&mut stream));
    match welcome {
        Ok(Message::Welcome(Welcome { raised: true, .. })) => Look::Raised,
        Ok(_) => Look::There,
        // Whatever holds the socket isn't a service to open onto.
        Err(err) => {
            log::warn!("nothing that answers listens at {}: {err}", socket.display());
            Look::Absent
        }
    }
}

fn write_blocking(stream: &mut std::os::unix::net::UnixStream, message: &Message) -> std::io::Result<()> {
    let json = serde_json::to_vec(message).map_err(std::io::Error::other)?;
    stream.write_all(&(json.len() as u32).to_be_bytes())?;
    stream.write_all(&json)
}

fn read_blocking(stream: &mut std::os::unix::net::UnixStream) -> std::io::Result<Message> {
    let mut len = [0u8; 4];
    stream.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    if len > super::MAX_MESSAGE {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "a message over the limit"));
    }
    let mut json = vec![0u8; len];
    stream.read_exact(&mut json)?;
    serde_json::from_slice(&json).map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))
}

/// Connects to the service at `socket` and keeps connected until the handle is dropped: the
/// window's commands go to it, its events to `sink`. Whether it is connected comes in
/// `Event::Service`; a service of another version, in `Event::ServiceOutdated`, and then nothing
/// but `Command::StopService` is sent it. Dropping the handle closes the connection only.
pub fn spawn(socket: PathBuf, sink: EventSink) -> Result<Handle, String> {
    let (commands, receiver) = unbounded_channel();
    let thread = std::thread::Builder::new()
        .name("kapelle-window".into())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
            runtime.block_on(stay_connected(socket, sink, receiver));
        })
        .map_err(|err| format!("couldn't start the connection's thread: {err}"))?;
    Ok(Handle::detached(commands, thread))
}

/// How the window stopped being connected.
enum Ended {
    /// The window is closing.
    Quit,
    Lost(String),
}

async fn stay_connected(socket: PathBuf, sink: EventSink, mut commands: UnboundedReceiver<Command>) {
    // The thread the window has open, opened again on a new connection.
    let mut open: Option<Id> = None;
    let mut backoff = Duration::from_millis(200);
    loop {
        let reason = match UnixStream::connect(&socket).await {
            Ok(stream) => match connected(stream, &sink, &mut commands, &mut open).await {
                Ended::Quit => return,
                Ended::Lost(reason) => {
                    backoff = Duration::from_millis(200);
                    reason
                }
            },
            Err(err) => err.to_string(),
        };
        sink(Event::Service { connected: false, reason: Some(reason) });
        let retry = tokio::time::Instant::now() + backoff;
        backoff = (backoff * 2).min(Duration::from_secs(5));
        loop {
            tokio::select! {
                command = commands.recv() => match command {
                    None | Some(Command::Shutdown) => return,
                    Some(command) => offline(command, &mut open, &sink),
                },
                _ = tokio::time::sleep_until(retry) => break,
            }
        }
    }
}

/// A command while the service can't be reached: a message is handed back, as a send that failed.
fn offline(command: Command, open: &mut Option<Id>, sink: &EventSink) {
    follow(&command, open);
    if let Command::Send { thread, text, images, files, .. } = command {
        sink(Event::SendFailed { thread, text, message: "Kapelle isn't running on this computer just now; try again in a moment.".into(), images, files });
    }
}

fn follow(command: &Command, open: &mut Option<Id>) {
    match command {
        Command::OpenThread { thread } | Command::OpenThreadEnd { thread, .. } => *open = Some(*thread),
        Command::CloseThread => *open = None,
        _ => {}
    }
}

async fn connected(stream: UnixStream, sink: &EventSink, commands: &mut UnboundedReceiver<Command>, open: &mut Option<Id>) -> Ended {
    let (r, mut w) = stream.into_split();
    let mut messages = super::reader(r);
    let hello = Hello { kapelle: VERSION.into(), env: handed_over_from(std::env::vars()), raise: None };
    if let Err(err) = super::write(&mut w, &Message::Hello(hello)).await {
        return Ended::Lost(err.to_string());
    }
    let welcome = match tokio::time::timeout(WELCOME_WAIT, messages.recv()).await {
        Ok(Some(Ok(Message::Welcome(welcome)))) => welcome,
        Ok(Some(Err(err))) => return Ended::Lost(err.to_string()),
        Ok(_) => return Ended::Lost("the service closed the connection".into()),
        Err(_) => return Ended::Lost("the service didn't answer".into()),
    };
    sink(Event::Service { connected: true, reason: None });
    let same = welcome.kapelle == VERSION;
    if !same {
        sink(Event::ServiceOutdated { kapelle: welcome.kapelle, working: welcome.working });
    } else if let Some(thread) = *open
        && let Err(err) = super::write(&mut w, &Message::Command(Box::new(Command::OpenThread { thread }))).await
    {
        return Ended::Lost(err.to_string());
    }
    loop {
        let sent = tokio::select! {
            command = commands.recv() => match command {
                None | Some(Command::Shutdown) => return Ended::Quit,
                Some(Command::StopService { restart, when_idle }) => super::write(&mut w, &Message::Stop { restart, when_idle }).await,
                // A service of another version may not read it right.
                Some(_) if !same => Ok(()),
                Some(command) => {
                    follow(&command, open);
                    super::write(&mut w, &Message::Command(Box::new(command))).await
                }
            },
            message = messages.recv() => match message {
                None => return Ended::Lost("the service closed the connection".into()),
                Some(Err(err)) => return Ended::Lost(err.to_string()),
                Some(Ok(Message::Event(event))) if same => {
                    sink(*event);
                    Ok(())
                }
                Some(Ok(_)) => Ok(()),
            },
        };
        if let Err(err) = sent {
            return Ended::Lost(err.to_string());
        }
    }
}
