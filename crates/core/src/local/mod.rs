//! The window socket: windows on this computer onto a Kapelle service that runs without one
//! (`--headless`, or its user unit). The steer protocol with no Noise and no switches: a window
//! at the computer itself may do everything, settings included.
//!
//! Each message is a 4-byte big-endian length, then that many bytes of JSON. A window says hello
//! first; the service answers with its welcome, then events, while the window sends commands.
//! A window of another version gets the welcome and nothing more, and may only stop the service.


pub mod client;

use std::io;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::protocol::{Command, Event};

/// The largest message either side takes.
pub const MAX_MESSAGE: usize = 64 << 20;

/// What a window says first.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Hello {
    /// The window's Kapelle version: it opens onto a service of the same one only.
    pub kapelle: String,
    /// Its session's variables, for what the service starts from now on (`handed_over`).
    #[serde(default)]
    pub env: Vec<(String, String)>,
    /// Set by a start of Kapelle that only wants a window: if one is open, it is raised instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raise: Option<Raise>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Raise {
    /// On Wayland, what lets the window take the focus.
    pub activation_token: Option<String>,
}

/// What the service answers.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Welcome {
    /// The service's Kapelle version.
    pub kapelle: String,
    /// How many windows it has open, besides this one.
    pub windows: u32,
    /// How many threads are working: what restarting it would stop.
    pub working: u32,
    /// A window that was open was raised in this one's place: this connection ends.
    pub raised: bool,
}

/// One message: a JSON object with one key, as between two Kapelles (`access::Message`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Message {
    Hello(Hello),
    Welcome(Welcome),
    Command(Box<Command>),
    Event(Box<Event>),
    /// Stop the service: at once, or once no thread works; `restart`: and start it again, as the
    /// program now on disk. Taken from a window of any version.
    Stop { restart: bool, when_idle: bool },
}

/// Whether a window may hand over the variable `name`: what its session's programs with a window,
/// and ssh, need.
pub fn handed_over(name: &str) -> bool {
    matches!(name, "WAYLAND_DISPLAY" | "DISPLAY" | "DBUS_SESSION_BUS_ADDRESS" | "SSH_AUTH_SOCK") || name.starts_with("XDG_")
}

/// Of `vars`, those a window hands over.
pub fn handed_over_from(vars: impl IntoIterator<Item = (String, String)>) -> Vec<(String, String)> {
    vars.into_iter().filter(|(name, _)| handed_over(name)).collect()
}

pub async fn write<W: AsyncWrite + Unpin>(w: &mut W, message: &Message) -> io::Result<()> {
    let json = serde_json::to_vec(message).map_err(io::Error::other)?;
    if json.len() > MAX_MESSAGE {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("a message of {} bytes is over the limit of {MAX_MESSAGE}", json.len())));
    }
    let mut out = Vec::with_capacity(4 + json.len());
    out.extend_from_slice(&(json.len() as u32).to_be_bytes());
    out.extend_from_slice(&json);
    w.write_all(&out).await?;
    w.flush().await
}

/// The next message, or `None` when the other side ended between messages. Not cancel-safe: a
/// read given up halfway leaves the stream out of step, so it is never raced in a `select!`.
pub async fn read<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<Option<Message>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len).await {
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(err) => return Err(err),
    }
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_MESSAGE {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("a message of {len} bytes is over the limit of {MAX_MESSAGE}")));
    }
    let mut json = vec![0u8; len];
    r.read_exact(&mut json).await?;
    serde_json::from_slice(&json).map(Some).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}

/// Reads messages from `r` into a channel, on a task of its own: what reads in a `select!`.
/// The channel ends after the last message, or with the error that ended reading.
pub fn reader<R: AsyncRead + Unpin + Send + 'static>(mut r: R) -> tokio::sync::mpsc::UnboundedReceiver<io::Result<Message>> {
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            match read(&mut r).await {
                Ok(Some(message)) => {
                    if sender.send(Ok(message)).is_err() {
                        return;
                    }
                }
                Ok(None) => return,
                Err(err) => {
                    let _ = sender.send(Err(err));
                    return;
                }
            }
        }
    });
    receiver
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_session_is_handed_over() {
        for name in ["WAYLAND_DISPLAY", "DISPLAY", "XDG_RUNTIME_DIR", "XDG_CURRENT_DESKTOP", "DBUS_SESSION_BUS_ADDRESS", "SSH_AUTH_SOCK"] {
            assert!(handed_over(name), "{name}");
        }
        for name in ["PATH", "LD_PRELOAD", "HOME", "SHELL", "XDG", "xdg_runtime_dir", "MY_DISPLAY"] {
            assert!(!handed_over(name), "{name}");
        }
    }

    #[tokio::test]
    async fn messages_go_whole_and_one_at_a_time() {
        let (mut a, mut b) = tokio::io::duplex(1 << 16);
        let hello = Message::Hello(Hello { kapelle: "1.2.3".into(), env: vec![("DISPLAY".into(), ":0".into())], raise: Some(Raise { activation_token: None }) });
        let stop = Message::Stop { restart: true, when_idle: false };
        write(&mut a, &hello).await.unwrap();
        write(&mut a, &stop).await.unwrap();
        drop(a);
        assert_eq!(read(&mut b).await.unwrap(), Some(hello));
        assert_eq!(read(&mut b).await.unwrap(), Some(stop));
        assert_eq!(read(&mut b).await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_length_over_the_limit_is_refused() {
        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_all(&((MAX_MESSAGE as u32) + 1).to_be_bytes()).await.unwrap();
        assert_eq!(read(&mut b).await.unwrap_err().kind(), io::ErrorKind::InvalidData);
    }
}
