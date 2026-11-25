//! Reading captured traffic as text, for `kapelle --decode` and debug logs.

use std::fmt::Debug;

use super::wire::{Decoded, Hello, ToLaptop, ToPc, decode, encode};

/// Byte strings longer than this are shown by their length.
const SHOWN_BYTES: usize = 200;

/// A message on one line, with long byte strings shortened to `<N bytes>`.
pub fn describe<T: Debug>(msg: &T) -> String {
    shorten(&format!("{msg:?}"))
}

fn shorten(line: &str) -> String {
    // ByteVec's Debug is a list of numbers: `ByteVec([1, 2, 3])`.
    const OPEN: &str = "ByteVec([";
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find(OPEN) {
        out.push_str(&rest[..at]);
        let after = &rest[at + OPEN.len()..];
        let Some(end) = after.find("])") else {
            out.push_str(&rest[at..]);
            return out;
        };
        let list = &after[..end];
        let count = if list.trim().is_empty() { 0 } else { list.split(',').count() };
        if count > SHOWN_BYTES {
            out.push_str(&format!("<{count} bytes>"));
        } else {
            out.push_str(&rest[at..at + OPEN.len() + end + 2]);
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    out
}

/// A captured stream of frames (each a 4-byte length and a body), one line per message: the first as `Hello`, the rest as `ToPc` or `ToLaptop`, whichever decodes, or `?`.
pub fn decode_stream(bytes: &[u8]) -> Vec<String> {
    let mut lines = Vec::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        let Some((header, tail)) = rest.split_first_chunk::<4>() else {
            lines.push("? (a cut header)".to_string());
            break;
        };
        let len = u32::from_be_bytes(*header) as usize;
        if len > tail.len() {
            lines.push(format!("? (a frame cut short: {} of {len} bytes)", tail.len()));
            break;
        }
        let (body, tail) = tail.split_at(len);
        rest = tail;
        lines.push(if lines.is_empty() { line_of::<Hello>(body) } else { either(body) });
    }
    lines
}

fn line_of<T: for<'a> minicbor::Decode<'a, ()> + Debug>(body: &[u8]) -> String {
    match decode::<T>(body) {
        Ok(Decoded::Message(m)) => describe(&m),
        Ok(Decoded::Skipped) => "? (a message this build doesn't know)".to_string(),
        Err(_) => "?".to_string(),
    }
}

/// The message numbers of the two directions overlap, so a body counts as one only if it encodes back to the same bytes.
fn either(body: &[u8]) -> String {
    if let Ok(Decoded::Message(m)) = decode::<ToPc>(body)
        && encode(&m) == body
    {
        return format!("to pc: {}", describe(&m));
    }
    if let Ok(Decoded::Message(m)) = decode::<ToLaptop>(body)
        && encode(&m) == body
    {
        return format!("to laptop: {}", describe(&m));
    }
    "?".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use minicbor::bytes::ByteVec;
    use crate::model::Id;
    use crate::remote::PROTOCOL_VERSION;
    use crate::remote::wire::{Outcome, Reply, Request, encode};

    fn framed(body: Vec<u8>) -> Vec<u8> {
        let mut out = (body.len() as u32).to_be_bytes().to_vec();
        out.extend(body);
        out
    }

    #[test]
    fn a_captured_stream_reads_as_text() {
        let call = Id::new();
        let mut stream = framed(encode(&Hello { machine: Id::new(), kapelle: "0.1.0".into(), protocol: PROTOCOL_VERSION }));
        stream.extend(framed(encode(&ToPc::Call { call, request: Request::Ping })));
        stream.extend(framed(encode(&ToLaptop::Result { call, outcome: Outcome::Done(Reply::Pong) })));
        let lines = decode_stream(&stream);
        assert_eq!(lines.len(), 3);
        assert!(lines[0].contains("Hello"));
        assert!(lines[1].contains("Ping"));
        assert!(lines[2].contains("Pong"));
    }

    #[test]
    fn long_bytes_are_shortened() {
        let msg = Reply::Output { from: 0, bytes: ByteVec::from(vec![9u8; 5000]), ended: false };
        let line = describe(&msg);
        assert!(line.contains("<5000 bytes>"), "{line}");
        assert!(!line.contains('\n'));
        let short = describe(&Reply::Output { from: 0, bytes: ByteVec::from(vec![1u8, 2]), ended: false });
        assert!(short.contains("[1, 2]"), "{short}");
    }
}
