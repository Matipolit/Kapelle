//! kwire2's conversation, which outlives its connection.
//!
//! What each side says is one stream of bytes: batches of messages, each a varint length and that
//! many bytes. A connection carries it in records, one to a Noise message: a byte of marks, how
//! much more of the other's stream has come, and the next piece of this one's. A side keeps what
//! it sent until the other has it, so that after a break each says how much it has, and both go on
//! from there: nothing is lost, said twice, or sent again but what was on its way.
//!
//! `Steady` is that, with no connection of its own; `talk` holds the conversation over one.
//! `docs/kwire.md` is the format.

use std::collections::VecDeque;
use std::future::Future;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::time::{Instant, sleep_until, timeout};

use super::client::since_boot;
use super::kwire::{Broken, Decoder, Encoder, Said};
use super::noise::{MAX_MESSAGE, Receiver, Sender};

/// The marks of a record: a varint follows, of how many more bytes of the other's stream are had.
const HAVE: u8 = 1;
/// The other side is to answer with `PONG`.
const PING: u8 = 2;
const PONG: u8 = 4;
/// The conversation is over: its place needn't be kept.
const OVER: u8 = 8;

/// How long the host keeps a client's place in it with no connection.
pub const KEPT_FOR: Duration = Duration::from_secs(10 * 60);
/// The most of the stream in one record: what a break loses of what had arrived.
const RECORD: usize = 8 * 1024;
/// With this much not confirmed, what more there is to say waits, and merges meanwhile.
const BATCH_WINDOW: usize = 32 * 1024;
/// The most that is on its way at once.
const SEND_WINDOW: usize = 256 * 1024;
/// What came is confirmed with whatever goes, or once there is this much of it, or after this long.
const CONFIRM_BYTES: u64 = 16 * 1024;
const CONFIRM_AFTER: Duration = Duration::from_secs(1);
/// A side that waits for an answer and hears nothing for this long takes the connection for dead:
/// another costs little, and a connection stuck for a while goes on being stuck long after the
/// network is back.
const PATIENCE: Duration = Duration::from_secs(25);
/// With nothing heard for this long, and nothing to say, a side pings.
const IDLE: Duration = Duration::from_secs(30);
/// While there is something to send, the round trip is measured this often.
const MEASURE_EVERY: Duration = Duration::from_secs(15);
/// What can wait a moment (streamed text) is gathered for half a round trip, at most this long,
/// and not at all on a quick link.
const GATHER_MOST: Duration = Duration::from_millis(250);
const QUICK: Duration = Duration::from_millis(80);
/// A sleep longer than this may have cost the connection.
const A_NAP: Duration = Duration::from_secs(5);
/// How often a side looks whether it slept: while it waits for an answer, and else.
const LOOK_WAITING: Duration = Duration::from_secs(3);
const LOOK_IDLE: Duration = Duration::from_secs(15);
/// How long what is left to say has to go once a side is done.
const LAST_WORDS: Duration = Duration::from_secs(5);

fn broken(what: &str) -> Broken {
    Broken(what.into())
}

/// A conversation to go on with over a new connection, as the client's hello has it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Resume {
    /// Its token, as the welcome that began it gave it.
    pub session: String,
    /// How many bytes of what the host said the client has.
    pub have: u64,
    /// Which try at going on with it this is, from 1: a hello held up on its way isn't taken once
    /// a later one was.
    pub turn: u64,
}

/// One side of a conversation: what it says and what it hears, over however many connections.
pub struct Steady {
    encoder: Encoder,
    decoder: Decoder,
    /// Said and not known to have arrived: from `had` on in the stream.
    kept: VecDeque<u8>,
    /// How much of what it says the other has.
    had: u64,
    /// How much of it went on this connection, or on one before that got it there.
    sent: u64,
    /// What came of a batch not whole yet.
    partial: Vec<u8>,
    /// How much of the other's stream came.
    have: u64,
    /// How much of that the other was told.
    told: u64,
    /// For a side that must know what may not have arrived: each message, by where it ends.
    remember: Option<VecDeque<(u64, Value)>>,
    /// The round trip, as last measured.
    trip: Duration,
    /// How many times a connection was asked to go on with it.
    turns: u64,
    /// What came couldn't be read: it can't go on, over whichever connection.
    out_of_step: bool,
}

/// What a record said beside its messages.
#[derive(Debug, Default, PartialEq)]
pub struct Taken {
    pub ping: bool,
    pub pong: bool,
    pub over: bool,
}

impl Steady {
    /// `remember`: keep what is said until it is known to have arrived, for `unconfirmed`.
    pub fn new(remember: bool) -> Steady {
        Steady { encoder: Encoder::second(), decoder: Decoder::second(), kept: VecDeque::new(), had: 0, sent: 0, partial: Vec::new(), have: 0, told: 0, remember: remember.then(VecDeque::new), trip: Duration::ZERO, turns: 0, out_of_step: false }
    }

    fn end(&self) -> u64 {
        self.had + self.kept.len() as u64
    }

    /// Says `messages`, as one batch.
    pub fn put(&mut self, messages: Vec<Value>) {
        let batch = self.encoder.batch(&messages);
        let mut length = batch.len() as u64;
        while length >= 0x80 {
            self.kept.push_back(length as u8 | 0x80);
            length >>= 7;
        }
        self.kept.push_back(length as u8);
        self.kept.extend(batch);
        let end = self.end();
        if let Some(said) = &mut self.remember {
            said.extend(messages.into_iter().map(|message| (end, message)));
        }
    }

    /// Bytes said that didn't go on this connection yet.
    pub fn unsent(&self) -> usize {
        (self.end() - self.sent) as usize
    }

    /// Bytes that went and aren't confirmed.
    pub fn on_its_way(&self) -> usize {
        (self.sent - self.had) as usize
    }

    /// Bytes that came and weren't confirmed.
    fn untold(&self) -> u64 {
        self.have - self.told
    }

    /// How much of the other's stream came: what a new connection goes on from.
    pub fn have(&self) -> u64 {
        self.have
    }

    /// Bytes said in all.
    pub fn said(&self) -> u64 {
        self.end()
    }

    /// How many messages said aren't known to have arrived.
    pub fn unheard(&self) -> usize {
        self.remember.as_ref().map_or(0, VecDeque::len)
    }

    /// Whether it was asked to go on since the try `turn`: that one is overtaken.
    pub fn asked_since(&self, turn: u64) -> bool {
        self.turns != turn
    }

    /// The messages said that aren't known to have arrived.
    pub fn unconfirmed(self) -> Vec<Value> {
        self.remember.into_iter().flatten().map(|(_, message)| message).collect()
    }

    /// The next record, with `marks`: what there is to confirm, and the next piece of the stream.
    fn record(&mut self, marks: u8) -> Vec<u8> {
        let from = self.on_its_way();
        let piece = self.unsent().min(RECORD);
        let mut out = Vec::with_capacity(piece + 11);
        let mut untold = self.untold();
        out.push(if untold > 0 { marks | HAVE } else { marks });
        if untold > 0 {
            while untold >= 0x80 {
                out.push(untold as u8 | 0x80);
                untold >>= 7;
            }
            out.push(untold as u8);
            self.told = self.have;
        }
        out.extend(self.kept.range(from..from + piece));
        self.sent += piece as u64;
        out
    }

    /// Takes a record: `each` of the messages that are whole with it. `Err`: the two sides are out
    /// of step, and can't go on.
    pub fn take(&mut self, record: &[u8], each: impl FnMut(Said)) -> Result<Taken, Broken> {
        let taken = self.read(record, each);
        self.out_of_step |= taken.is_err();
        taken
    }

    fn read(&mut self, record: &[u8], mut each: impl FnMut(Said)) -> Result<Taken, Broken> {
        let (&marks, mut rest) = record.split_first().ok_or_else(|| broken("an empty record"))?;
        if marks & !(HAVE | PING | PONG | OVER) != 0 {
            return Err(broken("a record's mark this build doesn't know"));
        }
        if marks & HAVE != 0 {
            let (more, after) = varint(rest)?.ok_or_else(|| broken("a record that ends early"))?;
            rest = after;
            if more > self.on_its_way() as u64 {
                return Err(broken("more is had than was sent"));
            }
            self.confirmed(self.had + more);
        }
        self.have += rest.len() as u64;
        self.partial.extend_from_slice(rest);
        let mut at = 0;
        while let Some((length, after)) = varint(&self.partial[at..])? {
            if length > MAX_MESSAGE as u64 {
                return Err(broken("a batch over the limit"));
            }
            let Some(batch) = after.get(..length as usize) else { break };
            let end = self.partial.len() - after.len() + batch.len();
            self.decoder.read_batch(batch, &mut each)?;
            at = end;
        }
        self.partial.drain(..at);
        Ok(Taken { ping: marks & PING != 0, pong: marks & PONG != 0, over: marks & OVER != 0 })
    }

    fn confirmed(&mut self, had: u64) {
        self.kept.drain(..(had - self.had) as usize);
        self.had = had;
        if let Some(said) = &mut self.remember {
            while said.front().is_some_and(|(end, _)| *end <= had) {
                said.pop_front();
            }
        }
    }

    /// What a new connection's hello says to go on with it, by its token `session`.
    pub fn ask(&mut self, session: &str) -> Resume {
        self.turns += 1;
        Resume { session: session.to_string(), have: self.have, turn: self.turns }
    }

    /// Goes on over a new connection with a side that has `theirs` bytes of what this one said,
    /// and was told what this one has. `Err`: it can't have.
    pub fn resume(&mut self, theirs: u64) -> Result<(), Broken> {
        if self.out_of_step {
            return Err(broken("a conversation out of step"));
        }
        if !(self.had..=self.end()).contains(&theirs) {
            return Err(broken("a place in the conversation that isn't kept"));
        }
        self.confirmed(theirs);
        self.sent = theirs;
        self.told = self.have;
        Ok(())
    }
}

/// The varint `bytes` begins with, and what follows it; `None`: more of it is to come.
fn varint(bytes: &[u8]) -> Result<Option<(u64, &[u8])>, Broken> {
    let mut n = 0u64;
    for (at, byte) in bytes.iter().enumerate().take(10) {
        n |= u64::from(byte & 0x7f) << (7 * at);
        if *byte < 0x80 {
            return Ok(Some((n, &bytes[at + 1..])));
        }
    }
    if bytes.len() < 10 { Ok(None) } else { Err(broken("a varint too long")) }
}

/// What a side has to say, and what it does with what it hears.
pub trait Speaker {
    /// Waits until there may be more to say. Cancel-safe.
    fn more(&mut self) -> impl Future<Output = More> + Send;
    /// There is something to say.
    fn waiting(&self) -> bool;
    /// Someone waits for some of it: it isn't gathered.
    fn urgent(&self) -> bool;
    /// What there is to say, which is then said.
    fn take(&mut self) -> Vec<Value>;
    fn heard(&mut self, said: Said);
    /// `unheard` of the messages said aren't known to have arrived.
    fn arrived(&mut self, _unheard: usize) {}
}

/// What `Speaker::more` waited for.
#[derive(Debug, PartialEq)]
pub enum More {
    Yes,
    /// It has nothing more to say, ever: what waits goes, and the conversation is over.
    Done,
    /// Another connection wants the conversation: this one is let go as it is.
    Elsewhere,
}

/// How a connection ended.
#[derive(Debug, PartialEq)]
pub enum Ended {
    /// This side was done, and said so.
    Done,
    /// The other side was, and said so.
    Over,
    Elsewhere,
    /// The connection broke: the conversation may go on over another.
    Lost(String),
    /// The two sides are out of step: it can't.
    Broken(String),
}

/// Holds the conversation over one connection, until it ends.
pub async fn talk<R: AsyncRead + Unpin, W: AsyncWrite + Unpin, S: Speaker>(steady: &mut Steady, receiver: &mut Receiver<R>, sender: &mut Sender<W>, speaker: &mut S) -> Ended {
    // Until when streamed text is gathered.
    let mut gathered = Instant::now();
    let mut confirm_by: Option<Instant> = None;
    let (mut ping_sent, mut measured): (Option<Instant>, Option<Instant>) = (None, None);
    // Since when an answer is waited for, or what was last confirmed.
    let mut waiting_since: Option<Instant> = None;
    let mut answer = false;
    let mut done_by: Option<Instant> = None;
    // The clock here stands still while the phone or the laptop sleeps: a connection may have died
    // meanwhile, and is tried.
    let (mut looked, mut slept) = ((Instant::now(), since_boot()), false);
    loop {
        let now = Instant::now();
        let boot = since_boot();
        let nap = boot.saturating_sub(looked.1).saturating_sub(now - looked.0);
        let heard = receiver.heard_at();
        // An answer that was waited for would have come, unless it did just now.
        if nap > PATIENCE && waiting_since.is_some() && heard <= looked.0 {
            return Ended::Lost("it went quiet in a sleep".into());
        }
        slept |= nap > A_NAP;
        looked = (now, boot);
        if waiting_since.is_some_and(|since| now >= since.max(heard) + PATIENCE) {
            return Ended::Lost("it went quiet".into());
        }
        if done_by.is_some_and(|by| now >= by) {
            return Ended::Done;
        }
        if !sender.pending() {
            if steady.unsent() == 0 && steady.on_its_way() < BATCH_WINDOW && speaker.waiting() && (speaker.urgent() || done_by.is_some() || now >= gathered) {
                let said = speaker.take();
                if !said.is_empty() {
                    steady.put(said);
                }
                gathered = now + if steady.trip < QUICK { Duration::ZERO } else { (steady.trip / 2).min(GATHER_MOST) };
            }
            let data = steady.unsent() > 0 && steady.on_its_way() < SEND_WINDOW;
            let over = done_by.is_some() && steady.unsent() == 0 && !speaker.waiting();
            let measure = slept || measured.is_none_or(|at| data && now >= at + MEASURE_EVERY) || now >= heard + IDLE;
            let ping = ping_sent.is_none() && measure;
            if data || over || ping || answer || confirm_by.is_some_and(|by| now >= by) || steady.untold() >= CONFIRM_BYTES {
                let marks = if ping { PING } else { 0 } | if answer { PONG } else { 0 } | if over { OVER } else { 0 };
                if ping {
                    (ping_sent, measured, slept) = (Some(now), Some(now), false);
                }
                (answer, confirm_by) = (false, None);
                let record = steady.record(marks);
                if let Err(err) = sender.enqueue_piece(&record) {
                    return Ended::Lost(err.to_string());
                }
                if waiting_since.is_none() && (steady.on_its_way() > 0 || ping_sent.is_some()) {
                    waiting_since = Some(now);
                }
                if over {
                    let _ = timeout(LAST_WORDS, async { while sender.pending() && sender.write_some().await.is_ok() {} }).await;
                    return Ended::Done;
                }
            }
        }
        // What the next look at all this waits for, if nothing comes before.
        let gather = (speaker.waiting() && now < gathered && !sender.pending()).then_some(gathered);
        let idle = ping_sent.is_none().then_some(heard + IDLE).filter(|at| *at > now);
        let patience = waiting_since.map(|since| since.max(heard) + PATIENCE);
        let confirm = confirm_by.filter(|_| !sender.pending());
        // This wait stands still in a sleep: a short one finds out soon after it.
        let awake = now + if waiting_since.is_some() { LOOK_WAITING } else { LOOK_IDLE };
        let look = [gather, idle, patience, confirm, done_by].into_iter().flatten().fold(awake, Instant::min);
        tokio::select! {
            wrote = sender.write_some(), if sender.pending() => if let Err(err) = wrote {
                return Ended::Lost(err.to_string());
            },
            more = speaker.more(), if done_by.is_none() => match more {
                More::Yes => {}
                More::Done => done_by = Some(Instant::now() + LAST_WORDS),
                More::Elsewhere => return Ended::Elsewhere,
            },
            read = receiver.recv_piece() => {
                let record = match read {
                    Ok(Some(record)) => record,
                    Ok(None) => return Ended::Lost("it closed".into()),
                    Err(err) => return Ended::Lost(err.to_string()),
                };
                let had = steady.had;
                let taken = match steady.take(&record, |said| speaker.heard(said)) {
                    Ok(taken) => taken,
                    Err(err) => return Ended::Broken(err.to_string()),
                };
                if steady.had > had {
                    speaker.arrived(steady.unheard());
                }
                if taken.over {
                    return Ended::Over;
                }
                let now = Instant::now();
                if taken.pong && let Some(at) = ping_sent.take() {
                    steady.trip = now - at;
                }
                answer |= taken.ping;
                if steady.untold() > 0 {
                    confirm_by.get_or_insert(now + CONFIRM_AFTER);
                }
                if steady.on_its_way() == 0 && ping_sent.is_none() {
                    waiting_since = None;
                } else if steady.had > had || taken.pong {
                    waiting_since = Some(now);
                }
            }
            _ = sleep_until(look) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const T: &str = "6f1c0f3e-0000-4000-8000-000000000001";
    const I: &str = "6f1c0f3e-0000-4000-8000-0000000000a1";

    fn text(n: usize) -> Value {
        json!({"event": {"type": "textAppended", "thread": T, "item": I, "delta": format!("piece {n}, ")}})
    }

    fn hosts() -> Vec<Vec<Value>> {
        let mut batches = vec![vec![json!({"event": {"type": "itemAdded", "item": {"id": I, "thread": T, "body": {"kind": "assistantMessage", "text": "", "streaming": true}}}})]];
        batches.extend((0..12).map(|n| vec![text(n), text(100 + n)]));
        // Several records long, and not made small.
        let mut n = 7u64;
        let mut letter = || {
            n = n.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            char::from(b'!' + (n >> 33) as u8 % 90)
        };
        let long: String = (0..20_000).map(|_| letter()).collect();
        batches.push(vec![json!({"event": {"type": "itemAdded", "item": {"id": "b", "thread": T, "body": {"kind": "notice", "text": long}}}})]);
        batches.push(vec![text(500)]);
        batches
    }

    fn clients() -> Vec<Vec<Value>> {
        (0..15).map(|n| vec![json!({"command": {"type": "stop", "thread": T, "n": n}})]).collect()
    }

    /// Everything both sides say, the connection cut after `cut` records (each way) again and
    /// again, a record of each on its way lost each time.
    fn with_cuts(cut: usize) {
        let (hosts, clients) = (hosts(), clients());
        let (mut host, mut client) = (Steady::new(false), Steady::new(true));
        let (mut to_client, mut to_host) = (Vec::new(), Vec::new());
        let (mut host_says, mut client_says) = (hosts.iter(), clients.iter());
        let mut connections = 0;
        loop {
            connections += 1;
            assert!(connections < 500, "it gets nowhere, cut after {cut}");
            for _ in 0..cut {
                for (steady, says) in [(&mut host, &mut host_says), (&mut client, &mut client_says)] {
                    if steady.unsent() == 0 && let Some(batch) = says.next() {
                        steady.put(batch.clone());
                    }
                }
                let (down, up) = (host.record(0), client.record(0));
                client.take(&down, |said| to_client.push(said.into_message())).unwrap();
                host.take(&up, |said| to_host.push(said.into_message())).unwrap();
            }
            if to_client.len() == hosts.concat().len() && to_host.len() == clients.len() {
                break;
            }
            let _lost = (host.record(0), client.record(PING));
            let (host_has, client_has) = (host.have(), client.have());
            host.resume(client_has).unwrap();
            client.resume(host_has).unwrap();
        }
        assert_eq!(to_client, hosts.concat(), "cut after {cut}");
        assert_eq!(to_host, clients.concat(), "cut after {cut}");
    }

    #[test]
    fn a_cut_anywhere_loses_nothing_and_says_nothing_twice() {
        (1..40).for_each(with_cuts);
    }

    #[test]
    fn what_isnt_confirmed_is_known() {
        let (mut host, mut client) = (Steady::new(false), Steady::new(true));
        let said = clients();
        client.put(said[0].clone());
        client.put(said[1].clone());
        host.take(&client.record(0), |_| {}).unwrap();
        // The host has both, and its word of it comes.
        client.take(&host.record(0), |_| {}).unwrap();
        client.put(said[2].clone());
        let _lost = client.record(0);
        client.put(said[3].clone());
        assert_eq!(client.unconfirmed(), [said[2].clone(), said[3].clone()].concat());
    }

    #[test]
    fn a_place_that_isnt_kept_is_refused() {
        let (mut host, mut client) = (Steady::new(false), Steady::new(false));
        host.put(hosts()[0].clone());
        client.take(&host.record(0), |_| {}).unwrap();
        host.take(&client.record(0), |_| {}).unwrap();
        assert!(host.resume(0).is_err(), "what was confirmed is gone");
        assert!(host.resume(client.have() + 1).is_err(), "more than was said");
        assert!(host.resume(client.have()).is_ok());
    }

    #[test]
    fn records_out_of_step_are_refused() {
        let taken = |record: &[u8]| Steady::new(false).take(record, |_| {});
        assert!(taken(&[]).is_err());
        assert!(taken(&[16]).is_err(), "a mark not known");
        assert!(taken(&[HAVE, 1]).is_err(), "had, but never sent");
        assert!(taken(&[HAVE]).is_err());
        assert!(taken(&[0, 3, 0xff, 0xff, 0xff]).is_err(), "a batch that can't be read");
        assert!(taken(&[0, 0xff, 0xff, 0xff, 0xff, 0x7f]).is_err(), "a batch over the limit");
        assert_eq!(taken(&[PING | OVER]).unwrap(), Taken { ping: true, over: true, ..Taken::default() });
        // What is out of step doesn't go on over another connection either.
        let mut steady = Steady::new(false);
        assert!(steady.resume(0).is_ok());
        assert!(steady.take(&[16], |_| {}).is_err());
        assert!(steady.resume(0).is_err());
    }

    use crate::client::SLEPT;
    use crate::{Identity, noise};
    use tokio::io::{DuplexStream, ReadHalf, WriteHalf, duplex};
    use tokio::sync::mpsc;

    /// Says what it is given, and lets what it hears go.
    struct Says(mpsc::UnboundedReceiver<Value>, Vec<Value>);

    impl Speaker for Says {
        async fn more(&mut self) -> More {
            match self.0.recv().await {
                Some(message) => {
                    self.1.push(message);
                    More::Yes
                }
                None => More::Done,
            }
        }
        fn waiting(&self) -> bool {
            !self.1.is_empty()
        }
        fn urgent(&self) -> bool {
            true
        }
        fn take(&mut self) -> Vec<Value> {
            std::mem::take(&mut self.1)
        }
        fn heard(&mut self, _: Said) {}
    }

    /// The other end of a connection a side talks over: its records, as they come.
    struct Other {
        receiver: Receiver<ReadHalf<DuplexStream>>,
        sender: Sender<WriteHalf<DuplexStream>>,
        since: Instant,
    }

    impl Other {
        /// The next record's marks, and how many seconds after the last thing done here it came.
        async fn next(&mut self) -> (u8, u64) {
            let record = self.receiver.recv_piece().await.unwrap().unwrap();
            let after = (Instant::now() - self.since).as_secs();
            self.since = Instant::now();
            (record[0], after)
        }

        async fn send(&mut self, record: &[u8]) {
            self.sender.enqueue_piece(record).unwrap();
            while self.sender.pending() {
                self.sender.write_some().await.unwrap();
            }
            self.since = Instant::now();
        }
    }

    async fn talking() -> (mpsc::UnboundedSender<Value>, Other, tokio::task::JoinHandle<Ended>) {
        let (mut a, mut b) = duplex(1 << 16);
        let (me, them) = (Identity::generate(), Identity::generate());
        let (here, there) = tokio::join!(noise::handshake(&mut a, &me, true), noise::handshake(&mut b, &them, false));
        let ((a_r, a_w), (b_r, b_w)) = (tokio::io::split(a), tokio::io::split(b));
        let (mut receiver, mut sender) = noise::split(here.unwrap().1, a_r, a_w);
        let (other_r, other_w) = noise::split(there.unwrap().1, b_r, b_w);
        let (say, said) = mpsc::unbounded_channel();
        let talk = tokio::spawn(async move { talk(&mut Steady::new(true), &mut receiver, &mut sender, &mut Says(said, Vec::new())).await });
        let mut other = Other { receiver: other_r, sender: other_w, since: Instant::now() };
        // A new connection is tried at once.
        assert_eq!(other.next().await, (PING, 0));
        other.send(&[PONG]).await;
        (say, other, talk)
    }

    #[tokio::test(start_paused = true)]
    async fn a_quiet_side_confirms_pings_and_gives_up_in_time() {
        let (_say, mut other, talk) = talking().await;
        let mut host = Steady::new(false);
        host.put(hosts()[0].clone());
        other.send(&host.record(0)).await;
        assert_eq!(other.next().await, (HAVE, CONFIRM_AFTER.as_secs()));
        // 30 s after the last it heard, a second of which went.
        assert_eq!(other.next().await, (PING, IDLE.as_secs() - 1));
        assert_eq!(talk.await.unwrap(), Ended::Lost("it went quiet".into()));
        assert_eq!((Instant::now() - other.since).as_secs(), PATIENCE.as_secs());
    }

    #[tokio::test(start_paused = true)]
    async fn a_sleep_costs_a_connection_that_waited_and_tries_one_that_didnt() {
        let (say, mut other, talk) = talking().await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        SLEPT.set(SLEPT.get() + Duration::from_secs(60));
        other.since = Instant::now();
        let (marks, after) = other.next().await;
        assert!(marks == PING && after <= LOOK_IDLE.as_secs(), "{marks} after {after} s");
        other.send(&[PONG]).await;
        say.send(json!({"command": {"type": "stop"}})).unwrap();
        assert_eq!(other.next().await, (0, 0));
        SLEPT.set(SLEPT.get() + Duration::from_secs(60));
        assert_eq!(talk.await.unwrap(), Ended::Lost("it went quiet in a sleep".into()));
        assert!((Instant::now() - other.since) <= LOOK_WAITING);
    }
}
