//! The encrypted connection: a Noise XX handshake over any byte stream, then a stream of messages,
//! each a 4-byte big-endian length and that many bytes, carried in Noise transport messages that
//! are each a 2-byte big-endian length and that many bytes.

use std::io;
use std::sync::Arc;

use snow::StatelessTransportState;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::Instant;

use serde::Serialize;

use super::kwire::Said;
use super::{FromMessage, Identity, Key};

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
/// How long what is enqueued has to be written when a side ends the connection.
const LAST_WORDS: std::time::Duration = std::time::Duration::from_secs(5);

pub fn params() -> snow::params::NoiseParams {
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

/// Seals `piece` into `out` as a transport message with its 2-byte length; how long that is.
fn seal(state: &StatelessTransportState, nonce: &mut u64, piece: &[u8], out: &mut [u8]) -> io::Result<usize> {
    let len = state.write_message(*nonce, piece, &mut out[2..]).map_err(broken)?;
    *nonce += 1;
    out[..2].copy_from_slice(&(len as u16).to_be_bytes());
    Ok(2 + len)
}

/// The sending half of an encrypted connection.
pub struct Sender<W> {
    state: Arc<StatelessTransportState>,
    nonce: u64,
    w: W,
    /// After the welcome, when both speak it.
    codec: Option<super::kwire::Encoder>,
    /// Bytes of messages sent.
    pub sent: u64,
    /// The first piece of a message (its length, then its start), and a sealed piece with its
    /// length: kept from message to message, so sending allocates nothing.
    first: Vec<u8>,
    sealed: Vec<u8>,
    /// Sealed and not yet written, from `written` on (`enqueue`).
    waiting: Vec<u8>,
    written: usize,
    /// When the connection last took more of what it had no room for before.
    moved: Option<Instant>,
}

/// The receiving half.
pub struct Receiver<R> {
    state: Arc<StatelessTransportState>,
    nonce: u64,
    r: R,
    /// Bytes read that don't make a whole Noise message yet. Kept here, not in a read's own
    /// variables, so that a `recv_bytes` given up halfway (another branch of a `select!` won)
    /// loses nothing. Reads go straight into it, and messages are opened straight into `buffer`.
    raw: Vec<u8>,
    /// Plaintext received and not yet handed out.
    buffer: Vec<u8>,
    /// After the welcome, when both speak it.
    codec: Option<super::kwire::Decoder>,
    /// When bytes last came, whole message or not.
    heard: Instant,
}

/// The two halves of the connection made by `handshake`.
pub fn split<R, W>(state: Arc<StatelessTransportState>, r: R, w: W) -> (Receiver<R>, Sender<W>) {
    (Receiver { state: state.clone(), nonce: 0, r, raw: Vec::new(), buffer: Vec::new(), codec: None, heard: Instant::now() }, Sender::new(state, w))
}

impl<W> Sender<W> {
    fn new(state: Arc<StatelessTransportState>, w: W) -> Sender<W> {
        Sender { state, nonce: 0, w, codec: None, sent: 0, first: Vec::new(), sealed: Vec::new(), waiting: Vec::new(), written: 0, moved: None }
    }

    /// What it writes to.
    pub fn writer(&mut self) -> &mut W {
        &mut self.w
    }

    /// From the next message on, messages go as kwire frames.
    pub fn speak_kwire(&mut self) {
        self.codec = Some(super::kwire::Encoder::default());
    }

    /// Whether something enqueued is still to be written.
    pub fn pending(&self) -> bool {
        self.written < self.waiting.len()
    }

    /// When the connection last took more of something it hadn't had room for: the other side, or
    /// what is on the way to it, takes what it is sent. (That it takes the first bytes says
    /// nothing: there is room for some on a dead connection too.)
    pub fn moved_at(&self) -> Option<Instant> {
        self.moved
    }

    /// Seals `bytes` as one message for `write_some` to write.
    pub fn enqueue_bytes(&mut self, bytes: &[u8]) -> io::Result<()> {
        if bytes.len() > MAX_MESSAGE {
            return Err(too_long(bytes.len()));
        }
        let start = bytes.len().min(MAX_PLAIN - 4);
        let mut first = std::mem::take(&mut self.first);
        first.clear();
        first.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
        first.extend_from_slice(&bytes[..start]);
        let sealed = self.enqueue_piece(&first).and_then(|()| bytes[start..].chunks(MAX_PLAIN).try_for_each(|piece| self.enqueue_piece(piece)));
        self.first = first;
        sealed
    }

    /// Seals `piece`, at most `MAX_PLAIN` bytes, as one Noise message with no length of its own.
    pub fn enqueue_piece(&mut self, piece: &[u8]) -> io::Result<()> {
        let at = self.waiting.len();
        self.waiting.resize(at + 2 + piece.len() + TAG, 0);
        seal(&self.state, &mut self.nonce, piece, &mut self.waiting[at..]).inspect_err(|_| self.waiting.truncate(at)).map(|_| ())
    }

    /// Encodes and seals `message` for `write_some` to write.
    pub fn enqueue(&mut self, message: &impl Serialize) -> io::Result<()> {
        let bytes = self.encoded(message);
        self.enqueue_bytes(&bytes)
    }

    fn encoded(&mut self, message: &impl Serialize) -> Vec<u8> {
        let bytes = match &mut self.codec {
            Some(codec) => codec.encode(&serde_json::to_value(message).expect("messages are always JSON")),
            None => serde_json::to_vec(message).expect("messages are always JSON"),
        };
        self.sent += bytes.len() as u64;
        bytes
    }
}

fn too_long(len: usize) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, format!("a message of {len} bytes is over the limit of {MAX_MESSAGE}"))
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
            return Err(too_long(bytes.len()));
        }
        while self.pending() {
            self.write_some().await?;
        }
        // The pieces are those of the length and the message together, cut every MAX_PLAIN bytes:
        // only the first, which holds the length, is copied; each is written as it is sealed.
        let start = bytes.len().min(MAX_PLAIN - 4);
        self.first.clear();
        self.first.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
        self.first.extend_from_slice(&bytes[..start]);
        self.sealed.resize(2 + MAX_NOISE, 0);
        let n = seal(&self.state, &mut self.nonce, &self.first, &mut self.sealed)?;
        self.w.write_all(&self.sealed[..n]).await?;
        for piece in bytes[start..].chunks(MAX_PLAIN) {
            let n = seal(&self.state, &mut self.nonce, piece, &mut self.sealed)?;
            self.w.write_all(&self.sealed[..n]).await?;
        }
        self.w.flush().await
    }

    pub async fn send(&mut self, message: &impl Serialize) -> io::Result<()> {
        let bytes = self.encoded(message);
        self.send_bytes(&bytes).await
    }

    /// Writes some of what is enqueued. Cancel-safe: given up, it wrote nothing.
    pub async fn write_some(&mut self) -> io::Result<()> {
        let n = self.w.write(&self.waiting[self.written..]).await?;
        if n == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        if self.written > 0 {
            self.moved = Some(Instant::now());
        }
        self.written += n;
        if !self.pending() {
            self.written = 0;
            self.waiting.clear();
            // Room for what is usual stays; what one long message took goes.
            self.waiting.shrink_to(2 * MAX_NOISE);
            self.w.flush().await?;
        }
        Ok(())
    }

    /// Ends the connection, once what is enqueued is written, or a moment later.
    pub async fn shutdown(&mut self) {
        let _ = tokio::time::timeout(LAST_WORDS, async {
            while self.pending() && self.write_some().await.is_ok() {}
        })
        .await;
        let _ = self.w.shutdown().await;
    }
}

fn cut_short() -> io::Error {
    io::Error::new(io::ErrorKind::UnexpectedEof, "the other side left inside a message")
}

impl<R: AsyncRead + Unpin> Receiver<R> {
    /// When bytes last came: a message that takes long to arrive is no silence.
    pub fn heard_at(&self) -> Instant {
        self.heard
    }

    /// The next message's bytes, or `None` when the other side ended cleanly between messages.
    /// Cancel-safe: each await is one `read`, and what it brought is kept in `self`.
    pub async fn recv_bytes(&mut self) -> io::Result<Option<Vec<u8>>> {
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
            if !self.read_piece().await? {
                return if self.buffer.is_empty() { Ok(None) } else { Err(cut_short()) };
            }
        }
    }

    /// The next Noise message's plaintext, or `None` when the other side ended cleanly before one.
    /// Cancel-safe, as `recv_bytes` is; the two aren't mixed inside a message.
    pub async fn recv_piece(&mut self) -> io::Result<Option<Vec<u8>>> {
        Ok(self.read_piece().await?.then(|| std::mem::take(&mut self.buffer)))
    }

    /// Reads one Noise message onto the end of `buffer`; false when there is none any more.
    async fn read_piece(&mut self) -> io::Result<bool> {
        loop {
            if self.raw.len() >= 2 {
                let len = u16::from_be_bytes([self.raw[0], self.raw[1]]) as usize;
                if self.raw.len() >= 2 + len {
                    let at = self.buffer.len();
                    self.buffer.resize(at + len, 0);
                    let opened = self.state.read_message(self.nonce, &self.raw[2..2 + len], &mut self.buffer[at..]);
                    let n = opened.inspect_err(|_| self.buffer.truncate(at)).map_err(broken)?;
                    self.buffer.truncate(at + n);
                    self.nonce += 1;
                    self.raw.drain(..2 + len);
                    return Ok(true);
                }
            }
            // Room for a whole Noise message: allocated once, as `raw` keeps its capacity.
            self.raw.reserve(2 + MAX_NOISE);
            // Cancel-safe: given up, it has read nothing.
            match self.r.read_buf(&mut self.raw).await? {
                0 if self.raw.is_empty() => return Ok(false),
                0 => return Err(cut_short()),
                _ => self.heard = Instant::now(),
            }
        }
    }

    /// The next message, or `None` at the end. A message that isn't one is an error.
    pub async fn recv<M: FromMessage>(&mut self) -> io::Result<Option<M>> {
        let read = match self.recv_said().await? {
            None => return Ok(None),
            Some(said) => M::from_said(said),
        };
        read.map(Some).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
    }

    /// As `recv`, the message as the codec has it.
    pub async fn recv_said(&mut self) -> io::Result<Option<Said<'_>>> {
        let Some(bytes) = self.recv_bytes().await? else { return Ok(None) };
        let read = match &mut self.codec {
            // A frame that can't be read leaves the two sides out of step: the end.
            Some(codec) => codec.decode(&bytes).map_err(|err| err.to_string()),
            None => serde_json::from_slice(&bytes).map(Said::Message).map_err(|err| format!("not JSON: {err}")),
        };
        read.map(Some).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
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
        c_send.send(&serde_json::json!({"ping": 7})).await.unwrap();
        // Bigger than one transport message.
        let big = "x".repeat(200_000);
        c_send.send_bytes(big.as_bytes()).await.unwrap();
        assert_eq!(h_recv.recv::<serde_json::Value>().await.unwrap(), Some(serde_json::json!({"ping": 7})));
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
            let mut tap = Sender::new(sender.state.clone(), &mut sealed);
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
