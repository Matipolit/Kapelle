//! What a `work` connection's messages would gain from kwire over the CBOR they are: measured on a
//! corpus of `tools/work-corpus.py`, on demand.

use serde_json::{Value, json};

use super::deflate::Deflater;
use super::kwire::{ARR, NULL, Writer, varint};

/// The tag kwire2 would have for raw bytes, which JSON has none of.
const BYTES: u8 = 19;

/// The value `cbor` is at, as kwire would write it, with raw bytes: ids numbered, short strings
/// numbered, times as changes.
fn as_kwire(writer: &mut Writer, cbor: &mut minicbor::Decoder, out: &mut Vec<u8>) {
    use minicbor::data::Type;
    match cbor.datatype().unwrap() {
        Type::Null | Type::Undefined => {
            cbor.skip().unwrap();
            out.push(NULL);
        }
        Type::Bool => writer.value(&json!(cbor.bool().unwrap()), out),
        Type::Bytes => {
            let bytes = cbor.bytes().unwrap();
            match <[u8; 16]>::try_from(bytes) {
                Ok(id) => writer.string(&uuid::Uuid::from_bytes(id).to_string(), out),
                Err(_) => {
                    out.push(BYTES);
                    varint(bytes.len() as u64, out);
                    out.extend_from_slice(bytes);
                }
            }
        }
        Type::String => writer.string(cbor.str().unwrap(), out),
        Type::Array => {
            let len = cbor.array().unwrap().expect("minicbor writes how many");
            out.push(ARR);
            varint(len, out);
            (0..len).for_each(|_| as_kwire(writer, cbor, out));
        }
        _ => writer.value(&json!(cbor.i64().unwrap()), out),
    }
}

/// One direction of the connection, each way it could be written.
struct Ways {
    writer: Writer,
    /// Messages; bytes as CBOR, CBOR through one deflate stream, kwire2 without one, and through
    /// one.
    sizes: [usize; 5],
    times: [std::time::Duration; 2],
    cbor: Deflater,
    kwire: Deflater,
    /// What was sent, as CBOR.
    frames: Vec<Vec<u8>>,
}

impl Ways {
    fn new() -> Ways {
        Ways { writer: Writer::default(), sizes: [0; 5], times: Default::default(), cbor: Deflater::new(6), kwire: Deflater::new(6), frames: Vec::new() }
    }

    fn send<T: minicbor::Encode<()>>(&mut self, message: &T) {
        let cbor = crate::machine::wire::encode(message);
        let started = std::time::Instant::now();
        let deflated = self.cbor.deflate(&cbor).len();
        let between = std::time::Instant::now();
        let mut value = Vec::with_capacity(cbor.len());
        as_kwire(&mut self.writer, &mut minicbor::Decoder::new(&cbor), &mut value);
        let kwire = self.kwire.deflate(&value).len();
        self.times[0] += between - started;
        self.times[1] += between.elapsed();
        // Each goes with a length of 4 bytes.
        for (size, more) in self.sizes.iter_mut().zip([1, cbor.len() + 4, deflated + 4, value.len() + 4, kwire + 4]) {
            *size += more;
        }
        self.frames.push(cbor);
    }
}

/// `docs/kwire.md`, "The work connection": whether its messages gain from kwire over the CBOR they
/// are, on a corpus of `tools/work-corpus.py`.
#[test]
#[ignore = "WORK_CORPUS=<a file from tools/work-corpus.py>"]
fn work_measures_a_corpus() {
    use crate::machine::job::{JobInfo, JobStatus};
    use crate::machine::output::ToolOutput;
    use crate::machine::wire::{Outcome, Reply, Request, ToLaptop, ToPc};
    use crate::model::Id;
    let text = std::fs::read_to_string(std::env::var("WORK_CORPUS").expect("WORK_CORPUS")).unwrap();
    let (mut there, mut back) = (Ways::new(), Ways::new());
    let laptop = Id::new();
    for line in text.lines() {
        let said: Value = serde_json::from_str(line).unwrap();
        let word = |name: &str| said[name].as_str().unwrap().to_string();
        let (call, session, at) = (Id::new(), word("session").parse::<Id>().unwrap(), said["at"].as_i64().unwrap());
        there.send(&ToPc::Call { call, request: Request::Tool { session, dir: word("dir"), name: word("name"), input: word("input") } });
        let mut output = if said["failed"] == true { ToolOutput::error(word("output")) } else { ToolOutput::text(word("output")) };
        if said["name"] == "Bash" {
            let command = serde_json::from_str::<Value>(&word("input")).ok().and_then(|input| input["command"].as_str().map(String::from)).unwrap_or_default();
            let info = JobInfo { id: Id::new(), dir: word("dir"), command, label: word("title"), thread: Some(session), started_at: at, status: JobStatus::Exited { code: 0, ended_at: at + 900 }, output_bytes: word("output").len() as u64, foreground: true, cwd: None, by: Some(laptop) };
            (output.job, output.job_info) = (Some(info.id), Some(Box::new(info)));
        }
        back.send(&ToLaptop::Result { call, outcome: Outcome::Done(Reply::Tool(output)) });
        there.send(&ToPc::Ack { calls: vec![call] });
    }
    println!("{:>10} {:>8} {:>12} {:>12} {:>12} {:>12} {:>10} {:>10}", "", "messages", "CBOR", "CBOR+deflate", "kwire2 bare", "kwire2", "time CBOR", "time kwire2");
    for (name, ways) in [("to the PC", &there), ("back", &back)] {
        let [count, cbor, deflated, bare, kwire] = ways.sizes;
        println!("{name:>10} {count:>8} {cbor:>12} {deflated:>12} {bare:>12} {kwire:>12} {:>10.0?} {:>10.0?}", ways.times[0], ways.times[1]);
    }
    let all = |at: usize| there.sizes[at] + back.sizes[at];
    let of = |part: usize, whole: usize| part as f64 * 100.0 / whole as f64;
    // What each level costs, both ways together.
    for level in [1, 2, 3, 4, 6] {
        let started = std::time::Instant::now();
        let sent: usize = [&there, &back].iter().map(|ways| {
            let mut stream = Deflater::new(level);
            ways.frames.iter().map(|frame| stream.deflate(frame).len() + 4).sum::<usize>()
        }).sum();
        let took = started.elapsed();
        println!("deflate level {level}: {:.1}% of CBOR, {:.0} MB/s", of(sent, all(1)), all(1) as f64 / 1e6 / took.as_secs_f64());
    }
    println!("CBOR+deflate is {:.1}% of CBOR; kwire2 is {:.1}% of CBOR, {:.1}% of CBOR+deflate", of(all(2), all(1)), of(all(4), all(1)), of(all(4), all(2)));
}
