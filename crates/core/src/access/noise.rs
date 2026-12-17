//! The encrypted connection: a Noise XX handshake over any byte stream, then a stream of messages,
//! each a 4-byte big-endian length and that many bytes, carried in Noise transport messages that
//! are each a 2-byte big-endian length and that many bytes.

use std::io;
use std::sync::Arc;

use snow::StatelessTransportState;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use super::{Identity, Incoming, Key, Message};

pub const PATTERN: &str = "Noise_XX_25519_ChaChaPoly_SHA256";
pub const PROLOGUE: &[u8] = b"kapelle-remote-1";
/// The most a Noise message may be.
const MAX_NOISE: usize = 65535;
/// What ChaChaPoly adds to each.
const TAG: usize = 16;
/// The most plaintext one transport message carries.
pub const MAX_PLAIN: usize = MAX_NOISE - TAG;
/// The most one message may be.
pub const MAX_MESSAGE: usize = 64 << 20;

pub(crate) fn params() -> snow::params::NoiseParams {
    PATTERN.parse().expect("the pattern is one snow knows")
}

fn broken(err: snow::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("the encryption failed: {err}"))
}

async fn write_noise<W: AsyncWrite + Unpin>(w: &mut W, bytes: &[u8]) -> io::Result<()> {
    let mut out = Vec::with_capacity(2 + bytes.len());
    out.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
    out.extend_from_slice(bytes);
    w.write_all(&out).await?;
    w.flush().await
}

/// The next Noise message, or `None` when the stream ends cleanly before one.
async fn read_noise<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<Option<Vec<u8>>> {
    let mut header = [0u8; 2];
    match r.read(&mut header[..1]).await? {
        0 => return Ok(None),
        _ => r.read_exact(&mut header[1..]).await?,
    };
    let mut body = vec![0u8; u16::from_be_bytes(header) as usize];
    r.read_exact(&mut body).await?;
    Ok(Some(body))
}

/// Runs the handshake on `stream`, as the initiator (the side that connected) or not. Gives the
/// other side's key and the encryption for what follows.
pub async fn handshake<S: AsyncRead + AsyncWrite + Unpin>(stream: &mut S, me: &Identity, initiator: bool) -> io::Result<(Key, Arc<StatelessTransportState>)> {
    handshake_hashed(stream, me, initiator).await.map(|(key, transport, _)| (key, transport))
}

/// As `handshake`, with the handshake's hash: the same on both ends of this connection and on no
/// other, so what is said of it can't be said again elsewhere.
pub async fn handshake_hashed<S: AsyncRead + AsyncWrite + Unpin>(stream: &mut S, me: &Identity, initiator: bool) -> io::Result<(Key, Arc<StatelessTransportState>, Vec<u8>)> {
    let builder = snow::Builder::new(params()).local_private_key(me.private()).map_err(broken)?.prologue(PROLOGUE).map_err(broken)?;
    let mut state = if initiator { builder.build_initiator() } else { builder.build_responder() }.map_err(broken)?;
    let mut buffer = vec![0u8; MAX_NOISE];
    while !state.is_handshake_finished() {
        if state.is_my_turn() {
            let len = state.write_message(&[], &mut buffer).map_err(broken)?;
            write_noise(stream, &buffer[..len]).await?;
        } else {
            let message = read_noise(stream).await?.ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "the other side left during the handshake"))?;
            state.read_message(&message, &mut buffer).map_err(broken)?;
        }
    }
    let peer = state.get_remote_static().filter(|key| key.len() == 32).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "the other side sent no key"))?;
    let mut key = [0; 32];
    key.copy_from_slice(peer);
    let hash = state.get_handshake_hash().to_vec();
    Ok((Key(key), Arc::new(state.into_stateless_transport_mode().map_err(broken)?), hash))
}

/// The sending half of an encrypted connection.
pub struct Sender<W> {
    state: Arc<StatelessTransportState>,
    nonce: u64,
    w: W,
    /// After the welcome, when both speak it.
    codec: Option<super::kwire::Encoder>,
    /// Bytes of messages sent, and what they would have been as JSON.
    pub sent: u64,
    pub sent_as_json: u64,
}

/// The receiving half.
pub struct Receiver<R> {
    state: Arc<StatelessTransportState>,
    nonce: u64,
    r: R,
    /// Bytes read that don't make a whole Noise message yet. Kept here, not in a read's own
    /// variables, so that a `recv_bytes` given up halfway (another branch of a `select!` won)
    /// loses nothing.
    raw: Vec<u8>,
    /// Plaintext received and not yet handed out.
    buffer: Vec<u8>,
    /// After the welcome, when both speak it.
    codec: Option<super::kwire::Decoder>,
}

/// The two halves of the connection made by `handshake`.
pub fn split<R, W>(state: Arc<StatelessTransportState>, r: R, w: W) -> (Receiver<R>, Sender<W>) {
    (Receiver { state: state.clone(), nonce: 0, r, raw: Vec::new(), buffer: Vec::new(), codec: None }, Sender { state, nonce: 0, w, codec: None, sent: 0, sent_as_json: 0 })
}

impl<W> Sender<W> {
    /// From the next message on, messages go as kwire frames.
    pub fn speak_kwire(&mut self) {
        self.codec = Some(super::kwire::Encoder::default());
    }
}

impl<R> Receiver<R> {
    /// From the next message on, messages come as kwire frames.
    pub fn speak_kwire(&mut self) {
        self.codec = Some(super::kwire::Decoder::default());
    }
}

impl<W: AsyncWrite + Unpin> Sender<W> {
    /// Sends `bytes` as one message.
    pub async fn send_bytes(&mut self, bytes: &[u8]) -> io::Result<()> {
        if bytes.len() > MAX_MESSAGE {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("a message of {} bytes is over the limit of {MAX_MESSAGE}", bytes.len())));
        }
        let mut plain = Vec::with_capacity(4 + bytes.len());
        plain.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
        plain.extend_from_slice(bytes);
        let mut out = Vec::with_capacity(plain.len() + plain.len().div_ceil(MAX_PLAIN) * (2 + TAG));
        let mut sealed = vec![0u8; MAX_NOISE];
        for piece in plain.chunks(MAX_PLAIN) {
            let len = self.state.write_message(self.nonce, piece, &mut sealed).map_err(broken)?;
            self.nonce += 1;
            out.extend_from_slice(&(len as u16).to_be_bytes());
            out.extend_from_slice(&sealed[..len]);
        }
        self.w.write_all(&out).await?;
        self.w.flush().await
    }

    pub async fn send(&mut self, message: &Message) -> io::Result<()> {
        let (bytes, as_json) = match &mut self.codec {
            Some(codec) => {
                let value = serde_json::to_value(message).expect("messages are always JSON");
                let as_json = serde_json::to_vec(&value).map_or(0, |json| json.len());
                (codec.encode(&value), as_json)
            }
            None => {
                let json = message.to_json();
                let len = json.len();
                (json, len)
            }
        };
        self.sent += bytes.len() as u64;
        self.sent_as_json += as_json as u64;
        self.send_bytes(&bytes).await
    }

    pub async fn shutdown(&mut self) {
        let _ = self.w.shutdown().await;
    }
}

impl<R: AsyncRead + Unpin> Receiver<R> {
    /// The next message's bytes, or `None` when the other side ended cleanly between messages.
    /// Cancel-safe: each await is one `read`, and what it brought is kept in `self`.
    pub async fn recv_bytes(&mut self) -> io::Result<Option<Vec<u8>>> {
        let mut plain = vec![0u8; MAX_NOISE];
        let mut read = vec![0u8; MAX_NOISE];
        loop {
            if self.buffer.len() >= 4 {
                let len = u32::from_be_bytes(self.buffer[..4].try_into().expect("four bytes")) as usize;
                if len > MAX_MESSAGE {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, format!("a message of {len} bytes is over the limit of {MAX_MESSAGE}")));
                }
                if self.buffer.len() >= 4 + len {
                    let message = self.buffer[4..4 + len].to_vec();
                    self.buffer.drain(..4 + len);
                    return Ok(Some(message));
                }
            }
            if self.raw.len() >= 2 {
                let len = u16::from_be_bytes([self.raw[0], self.raw[1]]) as usize;
                if self.raw.len() >= 2 + len {
                    let n = self.state.read_message(self.nonce, &self.raw[2..2 + len], &mut plain).map_err(broken)?;
                    self.nonce += 1;
                    self.raw.drain(..2 + len);
                    self.buffer.extend_from_slice(&plain[..n]);
                    continue;
                }
            }
            match self.r.read(&mut read).await? {
                0 if self.raw.is_empty() && self.buffer.is_empty() => return Ok(None),
                0 => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the other side left inside a message")),
                n => self.raw.extend_from_slice(&read[..n]),
            }
        }
    }

    /// The next message, or `None` at the end. A message that isn't one is an error.
    pub async fn recv(&mut self) -> io::Result<Option<Incoming>> {
        match self.recv_bytes().await? {
            None => Ok(None),
            Some(bytes) => {
                let read = match &mut self.codec {
                    // A frame that can't be read leaves the two sides out of step: the end.
                    Some(codec) => codec.decode(&bytes).map_err(|err| err.to_string()).and_then(Message::from_value),
                    None => Message::from_json(&bytes),
                };
                read.map(Some).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    use tokio::io::duplex;

    async fn pair() -> ((Key, Arc<StatelessTransportState>), (Key, Arc<StatelessTransportState>), Identity, Identity, tokio::io::DuplexStream, tokio::io::DuplexStream) {
        let (mut a, mut b) = duplex(1 << 20);
        let (client, host) = (Identity::generate(), Identity::generate());
        let (c, h) = tokio::join!(handshake(&mut a, &client, true), handshake(&mut b, &host, false));
        (c.unwrap(), h.unwrap(), client, host, a, b)
    }

    #[tokio::test]
    async fn both_sides_learn_the_others_key_and_talk() {
        let ((host_key, c_state), (client_key, h_state), client, host, a, b) = pair().await;
        assert_eq!(host_key, host.key());
        assert_eq!(client_key, client.key());
        let (ar, aw) = tokio::io::split(a);
        let (br, bw) = tokio::io::split(b);
        let (_, mut c_send) = split(c_state, ar, aw);
        let (mut h_recv, _) = split(h_state, br, bw);
        c_send.send(&Message::Ping(7)).await.unwrap();
        // Bigger than one transport message.
        let big = "x".repeat(200_000);
        c_send.send_bytes(big.as_bytes()).await.unwrap();
        assert!(matches!(h_recv.recv().await.unwrap(), Some(Incoming::Message(Message::Ping(7)))));
        assert_eq!(h_recv.recv_bytes().await.unwrap().unwrap(), big.as_bytes());
    }

    #[tokio::test]
    async fn what_travels_is_sealed() {
        let ((_, c_state), _, _, _, a, mut b) = pair().await;
        let (ar, aw) = tokio::io::split(a);
        let (_, mut c_send) = split(c_state, ar, aw);
        c_send.send_bytes(b"the secret phrase").await.unwrap();
        let mut seen = vec![0u8; 256];
        let n = b.read(&mut seen).await.unwrap();
        assert!(!seen[..n].windows(6).any(|w| w == b"secret"));
    }

    #[tokio::test]
    async fn a_message_split_anywhere_is_read_whole() {
        let ((_, c_state), (_, h_state), _, _, a, b) = pair().await;
        // Messages sealed one byte of plaintext at a time.
        let (ar, aw) = tokio::io::split(a);
        let (br, bw) = tokio::io::split(b);
        let (_, mut sender) = split(c_state, ar, aw);
        let mut plain = 5u32.to_be_bytes().to_vec();
        plain.extend_from_slice(b"hello");
        let mut sealed = vec![0u8; MAX_NOISE];
        for byte in plain {
            let len = sender.state.write_message(sender.nonce, &[byte], &mut sealed).unwrap();
            sender.nonce += 1;
            write_noise(&mut sender.w, &sealed[..len]).await.unwrap();
        }
        let (mut receiver, _) = split(h_state, br, bw);
        assert_eq!(receiver.recv_bytes().await.unwrap().unwrap(), b"hello");
    }

    #[tokio::test]
    async fn a_message_over_the_limit_is_refused() {
        let ((_, c_state), (_, h_state), _, _, a, b) = pair().await;
        let (ar, aw) = tokio::io::split(a);
        let (br, bw) = tokio::io::split(b);
        let (_, mut sender) = split(c_state, ar, aw);
        assert!(sender.send_bytes(&vec![0; MAX_MESSAGE + 1]).await.is_err());
        let plain = ((MAX_MESSAGE + 1) as u32).to_be_bytes();
        let mut sealed = vec![0u8; MAX_NOISE];
        let len = sender.state.write_message(0, &plain, &mut sealed).unwrap();
        write_noise(&mut sender.w, &sealed[..len]).await.unwrap();
        let (mut receiver, _) = split(h_state, br, bw);
        assert!(receiver.recv_bytes().await.is_err());
    }
    /// Another branch of a `select!` may win while a message is half read: what was read so far
    /// must stay for the next call, or the stream falls out of step and the connection ends.
    #[tokio::test(start_paused = true)]
    async fn a_read_given_up_halfway_loses_nothing() {
        let ((_, c_state), (_, h_state), _, _, a, b) = pair().await;
        let (ar, aw) = tokio::io::split(a);
        let (br, bw) = tokio::io::split(b);
        let (_, mut sender) = split(c_state, ar, aw);
        let big = "y".repeat(150_000);
        let mut sealed = Vec::new();
        {
            let mut tap = Sender { state: sender.state.clone(), nonce: 0, w: &mut sealed, codec: None, sent: 0, sent_as_json: 0 };
            tap.send_bytes(b"first").await.unwrap();
            tap.send_bytes(big.as_bytes()).await.unwrap();
        }
        // The bytes trickle in, a few at a time, with time passing between.
        let writer = tokio::spawn(async move {
            for piece in sealed.chunks(997) {
                sender.w.write_all(piece).await.unwrap();
                tokio::time::sleep(Duration::from_millis(3)).await;
            }
            sender
        });
        let (mut receiver, _) = split(h_state, br, bw);
        let mut got = Vec::new();
        while got.len() < 2 {
            tokio::select! {
                read = receiver.recv_bytes() => got.push(read.unwrap().unwrap()),
                _ = tokio::time::sleep(Duration::from_millis(1)) => {}
            }
        }
        assert_eq!(got[0], b"first");
        assert_eq!(got[1], big.as_bytes());
        writer.await.unwrap();
    }

}
