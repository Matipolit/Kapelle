//! One raw deflate stream (RFC 1951) for each direction of a connection, flushed after each
//! message, so that a message is small for all that came before it: kwire's frames go through one,
//! and so do the bytes of a `work` connection when both sides speak `deflate`.

use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};

/// The codec of a `work` connection, as its hello and its welcome name it: each message's bytes
/// through one deflate stream for the direction. `docs/kwire.md` says why it isn't kwire.
pub const NAME: &str = "deflate";

/// The end of a sync flush, always the same: left off, and put back before inflating.
const FLUSH_END: [u8; 4] = [0, 0, 0xFF, 0xFF];

pub struct Deflater(Compress);

pub struct Inflater(Decompress);

impl Deflater {
    /// `level`: from 1, the fastest, to 9.
    pub fn new(level: u32) -> Deflater {
        Deflater(Compress::new(Compression::new(level), false))
    }

    /// For a `work` connection: about 100 MB/s, as fast as a gigabit network takes them, and
    /// nearly as small as the levels that halve that (`PERF_LEDGER.md`, "The work connection").
    pub fn for_work() -> Deflater {
        Deflater::new(2)
    }

    /// The next message's bytes, as they go.
    pub fn deflate(&mut self, bytes: &[u8]) -> Vec<u8> {
        // Room for what doesn't compress at all: all goes in one call, and an empty block that a
        // second flush would add isn't sent.
        let mut out = Vec::with_capacity(bytes.len() + bytes.len() / 256 + 128);
        let mut taken = 0;
        // The last call filled the room there was: some of what it made may still wait inside.
        let mut waiting = false;
        loop {
            if out.capacity() - out.len() < 64 {
                out.reserve(out.capacity().max(64));
            }
            let before = self.0.total_in();
            self.0.compress_vec(&bytes[taken..], &mut out, FlushCompress::Sync).expect("deflate takes any bytes");
            taken += (self.0.total_in() - before) as usize;
            let filled = out.len() == out.capacity();
            // Done once all is in and the flush had room to end. A call that finds something
            // waiting hands over that alone: the message's last bytes, and the flush, take one more.
            if taken == bytes.len() && !filled && !waiting {
                break;
            }
            waiting = filled;
        }
        if out.ends_with(&FLUSH_END) {
            out.truncate(out.len() - FLUSH_END.len());
        }
        out
    }
}

impl Default for Inflater {
    fn default() -> Inflater {
        Inflater(Decompress::new(false))
    }
}

impl Inflater {
    /// The next message's bytes, from what came. `Err`: the stream can't be read, and what comes
    /// after it can't either; or the message is over what one may be.
    pub fn inflate(&mut self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        let mut input = Vec::with_capacity(bytes.len() + FLUSH_END.len());
        input.extend_from_slice(bytes);
        input.extend_from_slice(&FLUSH_END);
        let mut out = Vec::with_capacity(bytes.len() * 4 + 64);
        let mut taken = 0;
        loop {
            if out.capacity() - out.len() < 64 {
                if out.len() >= super::noise::MAX_MESSAGE {
                    return Err("a message over the limit".into());
                }
                out.reserve(out.capacity().max(64));
            }
            let before = self.0.total_in();
            let status = self.0.decompress_vec(&input[taken..], &mut out, FlushDecompress::Sync).map_err(|err| format!("deflate: {err}"))?;
            taken += (self.0.total_in() - before) as usize;
            if status == Status::StreamEnd {
                return Err("the stream ended".into());
            }
            if taken == input.len() && out.len() < out.capacity() {
                return Ok(out);
            }
        }
    }
}

/// What a `work` connection's bytes go through on their way out and in: a stream each way if its
/// two sides agreed on it, else nothing.
#[derive(Default)]
pub struct Work {
    streams: Option<(Deflater, Inflater)>,
}

impl Work {
    /// `codec`: what the welcome named.
    pub fn new(codec: Option<&str>) -> Work {
        Work { streams: (codec == Some(NAME)).then(|| (Deflater::for_work(), Inflater::default())) }
    }

    pub fn out(&mut self, bytes: &[u8]) -> Vec<u8> {
        match &mut self.streams {
            Some((deflater, _)) => deflater.deflate(bytes),
            None => bytes.to_vec(),
        }
    }

    pub fn take(&mut self, bytes: Vec<u8>) -> std::io::Result<Vec<u8>> {
        match &mut self.streams {
            Some((_, inflater)) => inflater.inflate(&bytes).map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err)),
            None => Ok(bytes),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_streams_messages_come_back_and_get_smaller() {
        for level in [1, 2, 6, 9] {
            let (mut deflater, mut inflater) = (Deflater::new(level), Inflater::default());
            let text = "a tool's answer, much like the one before it\n".repeat(40);
            let noise: Vec<u8> = (0..200_000u32).map(|n| (n.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
            let messages = [text.as_bytes(), b"", b"x", &noise, text.as_bytes()];
            let sent: Vec<Vec<u8>> = messages.iter().map(|message| deflater.deflate(message)).collect();
            for (message, sent) in messages.iter().zip(&sent) {
                assert!(inflater.inflate(sent).unwrap() == *message, "level {level}");
            }
            assert!(sent[0].len() < text.len() / 10);
        }
    }

    /// A message that fills the room it is given has its end left inside the compressor, whose
    /// next call only hands over what didn't fit.
    #[test]
    fn a_message_goes_to_its_last_byte() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut noise = |len: usize| -> Vec<u8> {
            let mut next = || {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed >> 24) as u8
            };
            (0..len).map(|_| next()).collect()
        };
        for level in [2, 6] {
            // A block of the compressor's is 31 KiB of what doesn't compress: around its ends.
            for len in (31_700..32_100).step_by(7).chain((63_450..63_800).step_by(7)) {
                let (mut deflater, mut inflater) = (Deflater::new(level), Inflater::default());
                for message in [noise(len), b"and what comes after it".to_vec()] {
                    assert!(inflater.inflate(&deflater.deflate(&message)).as_ref() == Ok(&message), "level {level}, {len} bytes");
                }
            }
            // And what gets hundreds of times larger as it is read.
            for len in [40_000, 65_536, 1_000_000] {
                let (mut deflater, mut inflater) = (Deflater::new(level), Inflater::default());
                for message in [vec![0u8; len], noise(300), vec![b'a'; len]] {
                    assert!(inflater.inflate(&deflater.deflate(&message)).as_ref() == Ok(&message), "level {level}, {len} bytes");
                }
            }
        }
    }

    #[test]
    fn what_isnt_deflate_is_refused() {
        assert!(Inflater::default().inflate(&[0xFF; 40]).is_err());
    }

    #[test]
    fn a_connection_agrees_on_it_or_sends_the_bytes_as_they_are() {
        let bytes = b"the same bytes ".repeat(20);
        let mut plain = Work::new(None);
        assert_eq!(plain.out(&bytes), bytes);
        assert_eq!(plain.take(bytes.clone()).unwrap(), bytes);
        let (mut here, mut there) = (Work::new(Some(NAME)), Work::new(Some(NAME)));
        let sent = here.out(&bytes);
        assert!(sent.len() < bytes.len() / 3);
        assert_eq!(there.take(sent).unwrap(), bytes);
    }
}
