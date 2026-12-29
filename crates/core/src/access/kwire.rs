//! kwire: what a remote client and its host say after the welcome, as small as it can be made.
//!
//! The messages are the same JSON values as before; what goes over the wire is smaller in three
//! steps, each undone on the other side (`docs/kwire.md` is the format, byte by byte):
//!
//! 1. A message that is a new version of one the other side has (the sidebar, an item, an open
//!    thread) goes as a patch against it: what changed, a string's added end, a list's elements
//!    by id. The sidebar sent after each step of a turn is a few bytes, not a hundred kilobytes.
//! 2. The value is binary: keys, short strings and ids are numbered the first time they go and
//!    named by their number after, numbers are varints, times the change since the last time.
//! 3. The frames are one deflate stream for the connection, flushed after each message.
//!
//! Both sides keep the same state, changed the same way by each message, so a frame can only be
//! read in order, after every frame before it: one that can't be read ends the connection.
//!
//! kwire2 adds two frames, for streamed text and for a list of items, and puts several messages in
//! one batch; `access::steady` carries its batches from one connection to the next.

use std::collections::{HashMap, VecDeque};

use serde_json::{Map, Number, Value};

use super::deflate::{Deflater, Inflater};

/// The codec's name, in the hello's `codecs` and the welcome's `codec`.
pub const NAME: &str = "kwire1";
/// The second one's.
pub const NAME2: &str = "kwire2";

/// A string of at most this many bytes of UTF-8 is numbered when it first goes.
const INTERN_BYTES: usize = 40;
/// How many keys, strings or ids each side numbers at most; then they go whole.
const TABLE_MAX: usize = 1 << 16;
/// How many values each side keeps to patch against; the oldest kept goes first.
const STATES_MAX: usize = 4096;
/// An open thread with more items than this is kept neither whole nor item by item.
const KEPT_ITEMS_MAX: usize = 2000;
/// Integers in this range are times in milliseconds, and go as the change since the last one.
const TIMES: std::ops::Range<u64> = 1_000_000_000_000..100_000_000_000_000;

// What comes first in a frame.
const WHOLE: u8 = 0;
const PATCHED: u8 = 1;
/// kwire2: text added to a kept item's end.
const TEXT: u8 = 2;
/// kwire2: an event that lists items, each against the version kept of it.
const ITEMS: u8 = 3;

// Values.
const NULL: u8 = 0;
const FALSE: u8 = 1;
const TRUE: u8 = 2;
const INT: u8 = 3;
const NEG: u8 = 4;
const FLOAT: u8 = 5;
const STR: u8 = 6;
const STR_REF: u8 = 7;
const UUID_NEW: u8 = 8;
const UUID_REF: u8 = 9;
const ARR: u8 = 10;
const OBJ: u8 = 11;
const TIME: u8 = 12;

// Patches.
const SAME: u8 = 13;
const SET: u8 = 14;
const FIELDS: u8 = 15;
const APPEND: u8 = 16;
const BY_ID: u8 = 17;
const AT: u8 = 18;

/// A frame that can't be read: the connection can't go on.
#[derive(Debug, PartialEq)]
pub struct Broken(pub String);

impl std::fmt::Display for Broken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "a kwire frame that can't be read: {}", self.0)
    }
}

fn broken(what: impl Into<String>) -> Broken {
    Broken(what.into())
}

/// Sends the messages of one direction of a connection.
pub struct Encoder {
    writer: Writer,
    states: States,
    deflate: Deflater,
    second: bool,
}

/// Reads the messages of one direction of a connection.
pub struct Decoder {
    reader: Reader,
    states: States,
    inflate: Inflater,
}

impl Default for Encoder {
    fn default() -> Self {
        Encoder { writer: Writer::default(), states: States::default(), deflate: Deflater::new(6), second: false }
    }
}

impl Default for Decoder {
    fn default() -> Self {
        Decoder { reader: Reader::default(), states: States::default(), inflate: Inflater::default() }
    }
}

impl Encoder {
    /// kwire2's.
    pub fn second() -> Encoder {
        Encoder { second: true, states: States { second: true, ..States::default() }, ..Encoder::default() }
    }

    /// `message` as the next frame on the wire.
    pub fn encode(&mut self, message: &Value) -> Vec<u8> {
        let frame = self.frame(message);
        self.deflate.deflate(&frame)
    }

    /// kwire2: `messages` as the next batch on the wire, their frames back to back.
    pub fn batch(&mut self, messages: &[Value]) -> Vec<u8> {
        let frames: Vec<u8> = messages.iter().flat_map(|message| self.frame(message)).collect();
        self.deflate.deflate(&frames)
    }

    /// `message` as a frame only kwire2 has, if it is for one.
    fn second_frame(&mut self, message: &Value) -> Option<Vec<u8>> {
        let event = message.get("event").filter(|_| self.second)?.as_object()?;
        let text = |key: &str| event.get(key).and_then(Value::as_str);
        if text("type") == Some("textAppended") {
            let (item, delta) = (text("item")?, text("delta")?);
            // What it leaves out must be what the other side puts back.
            if event.len() != 4 || text("thread")? != self.states.text_of(item)? {
                return None;
            }
            let mut out = vec![TEXT];
            self.writer.string(item, &mut out);
            varint(delta.len() as u64, &mut out);
            out.extend_from_slice(delta.as_bytes());
            return Some(out);
        }
        let items = listed(event)?;
        let ids = ids(items)?;
        let mut out = vec![ITEMS];
        let head: Map<String, Value> = event.iter().filter(|(key, _)| *key != "items").map(|(key, value)| (key.clone(), value.clone())).collect();
        self.writer.value(&Value::Object(head), &mut out);
        varint(items.len() as u64, &mut out);
        for (id, item) in ids.into_iter().zip(items) {
            self.writer.string(id, &mut out);
            match self.states.item(id) {
                Some(was) => self.writer.patch(was, item, &mut out),
                None => {
                    out.push(SET);
                    self.writer.value(item, &mut out);
                }
            }
        }
        Some(out)
    }

    /// `message` as the next frame, before compression.
    pub fn frame(&mut self, message: &Value) -> Vec<u8> {
        if let Some(out) = self.second_frame(message) {
            self.states.after(&message["event"]);
            return out;
        }
        let mut out = Vec::new();
        let event = message.get("event");
        let kept = event.and_then(|event| key_of(event).map(|key| (event, key))).and_then(|(event, key)| self.states.get(&key.name()).map(|old| (event, key, old)));
        match kept {
            Some((event, key, old)) => {
                out.push(PATCHED);
                self.writer.string(key.kind, &mut out);
                match &key.subject {
                    Some(subject) => self.writer.string(subject, &mut out),
                    None => out.push(NULL),
                }
                self.writer.patch(old, event, &mut out);
            }
            None => {
                out.push(WHOLE);
                self.writer.value(message, &mut out);
            }
        }
        if let Some(event) = event {
            self.states.after(event);
        }
        out
    }
}

impl Decoder {
    /// kwire2's.
    pub fn second() -> Decoder {
        Decoder { states: States { second: true, ..States::default() }, ..Decoder::default() }
    }

    /// kwire2: the next batch off the wire, as the messages in it.
    pub fn read_batch(&mut self, bytes: &[u8]) -> Result<Vec<Value>, Broken> {
        let frames = self.inflate.inflate(bytes).map_err(Broken)?;
        let mut at = Cursor { bytes: &frames, at: 0 };
        let mut messages = Vec::new();
        while at.at < frames.len() {
            messages.push(self.next_frame(&mut at)?);
        }
        Ok(messages)
    }

    /// The next frame off the wire, as the message it is.
    pub fn decode(&mut self, bytes: &[u8]) -> Result<Value, Broken> {
        let frame = self.inflate.inflate(bytes).map_err(Broken)?;
        self.read_frame(&frame)
    }

    /// The next frame, before compression, as the message it is.
    pub fn read_frame(&mut self, frame: &[u8]) -> Result<Value, Broken> {
        let mut at = Cursor { bytes: frame, at: 0 };
        let message = self.next_frame(&mut at)?;
        if at.at != frame.len() {
            return Err(broken("bytes after the message"));
        }
        Ok(message)
    }

    fn next_frame(&mut self, at: &mut Cursor) -> Result<Value, Broken> {
        let event_of = |event: Value| Value::Object(Map::from_iter([("event".to_string(), event)]));
        let message = match at.byte()? {
            WHOLE => self.reader.value(at)?,
            TEXT if self.states.second => {
                let item = self.reader.string(at)?;
                let thread = self.states.text_of(&item).ok_or_else(|| broken(format!("text for {item}, which isn't kept")))?.to_string();
                let delta = at.text()?;
                let of = |key: &str, value: String| (key.to_string(), Value::String(value));
                event_of(Value::Object(Map::from_iter([of("type", "textAppended".into()), of("thread", thread), of("item", item), of("delta", delta)])))
            }
            ITEMS if self.states.second => {
                let Value::Object(mut event) = self.reader.value(at)? else { return Err(broken("a list of items that isn't an event")) };
                let count = at.count()?;
                let mut items = Vec::with_capacity(count);
                for _ in 0..count {
                    let id = self.reader.string(at)?;
                    items.push(self.reader.patch(self.states.item(&id), at)?);
                }
                event.insert("items".to_string(), Value::Array(items));
                event_of(Value::Object(event))
            }
            PATCHED => {
                let kind = self.reader.string(at)?;
                let key = match self.reader.value(at)? {
                    Value::Null => kind,
                    Value::String(subject) => format!("{kind}:{subject}"),
                    _ => return Err(broken("a key's subject that isn't a string")),
                };
                let old = self.states.get(&key).ok_or_else(|| broken(format!("nothing kept as {key}")))?;
                event_of(self.reader.patch(Some(old), at)?)
            }
            other => return Err(broken(format!("a frame of kind {other}"))),
        };
        if let Some(event) = message.get("event") {
            self.states.after(event);
        }
        Ok(message)
    }
}

/// What an event is kept under: a kind, and for some kinds what of it (an item's or a thread's id).
struct Key {
    kind: &'static str,
    subject: Option<String>,
}

impl Key {
    /// The key as the states are looked up by: `kind`, or `kind:subject`.
    fn name(&self) -> String {
        match &self.subject {
            Some(subject) => format!("{}:{subject}", self.kind),
            None => self.kind.to_string(),
        }
    }
}

/// What a message's event is a new version of, if anything.
fn key_of(event: &Value) -> Option<Key> {
    let of = |kind: &'static str, subject: Option<&Value>| Some(Key { kind, subject: Some(subject?.as_str()?.to_string()) });
    match event.get("type")?.as_str()? {
        "itemAdded" | "itemChanged" => of("item", event.get("item")?.get("id")),
        "threadOpened" => of("opened", event.get("thread")),
        "itemsRead" => of("read", event.get("thread")),
        "sidebar" => Some(Key { kind: "sidebar", subject: None }),
        "settings" => Some(Key { kind: "settings", subject: None }),
        "providers" => Some(Key { kind: "providers", subject: None }),
        "machines" => Some(Key { kind: "machines", subject: None }),
        "usage" => Some(Key { kind: "usage", subject: None }),
        _ => None,
    }
}

/// The values one side keeps to patch against, the same on both sides.
#[derive(Default)]
struct States {
    kept: HashMap<String, Value>,
    /// The keys, oldest first.
    order: VecDeque<String>,
    /// kwire2's: a list of items is kept as its items alone.
    second: bool,
}

/// The items of an event that lists some, as kwire2 sends it item by item.
fn listed(event: &Map<String, Value>) -> Option<&Vec<Value>> {
    let kind = event.get("type")?.as_str()?;
    matches!(kind, "threadOpened" | "itemsRead" | "itemRead").then(|| event.get("items")?.as_array())?
}

impl States {
    fn get(&self, key: &str) -> Option<&Value> {
        self.kept.get(key)
    }

    /// The item `id` as last kept.
    fn item(&self, id: &str) -> Option<&Value> {
        self.get(&format!("item:{id}"))?.get("item")
    }

    /// The thread of the kept item `id`, if it is one with text.
    fn text_of(&self, id: &str) -> Option<&str> {
        let item = self.item(id)?;
        item.pointer("/body/text")?.as_str()?;
        item.get("thread")?.as_str()
    }

    fn put(&mut self, key: String, value: Value) {
        if let Some(kept) = self.kept.get_mut(&key) {
            *kept = value;
            return;
        }
        if self.order.len() == STATES_MAX
            && let Some(oldest) = self.order.pop_front()
        {
            self.kept.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.kept.insert(key, value);
    }

    /// What `event` changes in what is kept.
    fn after(&mut self, event: &Value) {
        let kind = event.get("type").and_then(Value::as_str);
        if kind == Some("textAppended")
            && let (Some(item), Some(delta)) = (event.get("item").and_then(Value::as_str), event.get("delta").and_then(Value::as_str))
            && let Some(Value::String(text)) = self.kept.get_mut(&format!("item:{item}")).and_then(|kept| kept.pointer_mut("/item/body/text"))
        {
            text.push_str(delta);
        }
        let items = match kind {
            _ if self.second => event.as_object().and_then(listed),
            Some("threadOpened" | "itemsRead") => event.get("items").and_then(Value::as_array),
            _ => None,
        };
        if items.is_some_and(|items| items.len() > KEPT_ITEMS_MAX) {
            return;
        }
        if let Some(key) = key_of(event)
            && !(self.second && items.is_some())
        {
            self.put(key.name(), event.clone());
        }
        for item in items.into_iter().flatten() {
            if let Some(id) = item.get("id").and_then(Value::as_str) {
                let added = Value::Object(Map::from_iter([("type".to_string(), Value::from("itemAdded")), ("item".to_string(), item.clone())]));
                self.put(format!("item:{id}"), added);
            }
        }
    }
}

/// An id as Kapelle writes them: 36 characters, lowercase hex and four dashes.
fn uuid_bytes(text: &str) -> Option<[u8; 16]> {
    let bytes = text.as_bytes();
    if bytes.len() != 36 {
        return None;
    }
    let mut out = [0u8; 16];
    let mut nibble = 0;
    for (at, &c) in bytes.iter().enumerate() {
        if matches!(at, 8 | 13 | 18 | 23) {
            if c != b'-' {
                return None;
            }
            continue;
        }
        let value = match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            _ => return None,
        };
        out[nibble / 2] |= if nibble % 2 == 0 { value << 4 } else { value };
        nibble += 1;
    }
    Some(out)
}

fn uuid_text(bytes: &[u8]) -> String {
    let hex = super::hex(bytes);
    format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
}

fn varint(mut n: u64, out: &mut Vec<u8>) {
    while n >= 0x80 {
        out.push((n as u8 & 0x7f) | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

/// The ids of a list whose elements are all objects with a string `id`.
fn ids(list: &[Value]) -> Option<Vec<&str>> {
    list.iter().map(|element| element.get("id").and_then(Value::as_str)).collect()
}

#[derive(Default)]
struct Writer {
    keys: HashMap<String, u64>,
    strings: HashMap<String, u64>,
    uuids: HashMap<[u8; 16], u64>,
    last_time: i64,
}

impl Writer {
    fn value(&mut self, value: &Value, out: &mut Vec<u8>) {
        match value {
            Value::Null => out.push(NULL),
            Value::Bool(false) => out.push(FALSE),
            Value::Bool(true) => out.push(TRUE),
            Value::Number(number) => self.number(number, out),
            Value::String(text) => self.string(text, out),
            Value::Array(list) => {
                out.push(ARR);
                varint(list.len() as u64, out);
                for element in list {
                    self.value(element, out);
                }
            }
            Value::Object(object) => {
                out.push(OBJ);
                varint(object.len() as u64, out);
                for (key, element) in object {
                    self.key(key, out);
                    self.value(element, out);
                }
            }
        }
    }

    fn number(&mut self, number: &Number, out: &mut Vec<u8>) {
        if let Some(n) = number.as_u64() {
            if TIMES.contains(&n) {
                out.push(TIME);
                let delta = (n as i64).wrapping_sub(self.last_time);
                varint(((delta << 1) ^ (delta >> 63)) as u64, out);
                self.last_time = n as i64;
            } else {
                out.push(INT);
                varint(n, out);
            }
        } else if let Some(n) = number.as_i64() {
            out.push(NEG);
            varint(n.unsigned_abs(), out);
        } else {
            out.push(FLOAT);
            out.extend_from_slice(&number.as_f64().unwrap_or(0.0).to_le_bytes());
        }
    }

    fn key(&mut self, key: &str, out: &mut Vec<u8>) {
        if let Some(&at) = self.keys.get(key) {
            varint(at + 1, out);
            return;
        }
        out.push(0);
        varint(key.len() as u64, out);
        out.extend_from_slice(key.as_bytes());
        if self.keys.len() < TABLE_MAX {
            self.keys.insert(key.to_string(), self.keys.len() as u64);
        }
    }

    fn string(&mut self, text: &str, out: &mut Vec<u8>) {
        if let Some(uuid) = uuid_bytes(text) {
            if let Some(&at) = self.uuids.get(&uuid) {
                out.push(UUID_REF);
                varint(at, out);
                return;
            }
            out.push(UUID_NEW);
            out.extend_from_slice(&uuid);
            if self.uuids.len() < TABLE_MAX {
                self.uuids.insert(uuid, self.uuids.len() as u64);
            }
            return;
        }
        if text.len() <= INTERN_BYTES {
            if let Some(&at) = self.strings.get(text) {
                out.push(STR_REF);
                varint(at, out);
                return;
            }
            if self.strings.len() < TABLE_MAX {
                self.strings.insert(text.to_string(), self.strings.len() as u64);
            }
        }
        out.push(STR);
        varint(text.len() as u64, out);
        out.extend_from_slice(text.as_bytes());
    }

    /// What turns `old` into `new`.
    fn patch(&mut self, old: &Value, new: &Value, out: &mut Vec<u8>) {
        if old == new {
            return out.push(SAME);
        }
        match (old, new) {
            (Value::Object(old), Value::Object(new)) => {
                out.push(FIELDS);
                let changed: Vec<_> = new.iter().filter(|(key, value)| old.get(*key) != Some(*value)).collect();
                varint(changed.len() as u64, out);
                for (key, value) in changed {
                    self.key(key, out);
                    match old.get(key) {
                        Some(before) => self.patch(before, value, out),
                        None => {
                            out.push(SET);
                            self.value(value, out);
                        }
                    }
                }
                let gone: Vec<_> = old.keys().filter(|key| !new.contains_key(*key)).collect();
                varint(gone.len() as u64, out);
                for key in gone {
                    self.key(key, out);
                }
            }
            (Value::String(old), Value::String(new)) if !old.is_empty() && new.starts_with(old.as_str()) => {
                out.push(APPEND);
                self.string(&new[old.len()..], out);
            }
            (Value::Array(old), Value::Array(new)) => match (ids(old), ids(new)) {
                // The same elements in the same order: those that changed, by where they are.
                (Some(before), Some(after)) if before == after => {
                    out.push(AT);
                    let changed: Vec<_> = old.iter().zip(new).enumerate().filter(|(_, (was, is))| was != is).collect();
                    varint(changed.len() as u64, out);
                    for (at, (was, is)) in changed {
                        varint(at as u64, out);
                        self.patch(was, is, out);
                    }
                }
                // Elements by id: the new order, each the same, patched, or new.
                (Some(_), Some(after)) => {
                    out.push(BY_ID);
                    let before: HashMap<&str, &Value> = old.iter().map(|element| (element["id"].as_str().unwrap_or(""), element)).collect();
                    varint(new.len() as u64, out);
                    for (id, element) in after.into_iter().zip(new) {
                        self.string(id, out);
                        match before.get(id) {
                            Some(was) => self.patch(was, element, out),
                            None => {
                                out.push(SET);
                                self.value(element, out);
                            }
                        }
                    }
                }
                _ => {
                    out.push(SET);
                    self.value(&Value::Array(new.clone()), out);
                }
            },
            _ => {
                out.push(SET);
                self.value(new, out);
            }
        }
    }
}

struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Cursor<'_> {
    fn byte(&mut self) -> Result<u8, Broken> {
        let byte = *self.bytes.get(self.at).ok_or_else(|| broken("it ends early"))?;
        self.at += 1;
        Ok(byte)
    }

    fn take(&mut self, n: usize) -> Result<&[u8], Broken> {
        let end = self.at.checked_add(n).filter(|end| *end <= self.bytes.len()).ok_or_else(|| broken("it ends early"))?;
        let taken = &self.bytes[self.at..end];
        self.at = end;
        Ok(taken)
    }

    fn varint(&mut self) -> Result<u64, Broken> {
        let mut n = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = self.byte()?;
            n |= u64::from(byte & 0x7f) << shift;
            if byte < 0x80 {
                return Ok(n);
            }
        }
        Err(broken("a varint too long"))
    }

    fn count(&mut self) -> Result<usize, Broken> {
        let n = self.varint()? as usize;
        // Every element takes a byte at least: a count past the end is a lie.
        if n > self.bytes.len() - self.at {
            return Err(broken("a count past the end"));
        }
        Ok(n)
    }

    fn text(&mut self) -> Result<String, Broken> {
        let n = self.count()?;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| broken("a string that isn't UTF-8"))
    }
}

#[derive(Default)]
struct Reader {
    keys: Vec<String>,
    strings: Vec<String>,
    uuids: Vec<String>,
    last_time: i64,
}

impl Reader {
    fn value(&mut self, at: &mut Cursor) -> Result<Value, Broken> {
        let tag = at.byte()?;
        self.tagged(tag, at)
    }

    fn tagged(&mut self, tag: u8, at: &mut Cursor) -> Result<Value, Broken> {
        Ok(match tag {
            NULL => Value::Null,
            FALSE => Value::Bool(false),
            TRUE => Value::Bool(true),
            INT => Value::from(at.varint()?),
            NEG => Value::from((at.varint()? as i64).wrapping_neg()),
            TIME => {
                let zigzag = at.varint()?;
                let delta = ((zigzag >> 1) as i64) ^ -((zigzag & 1) as i64);
                self.last_time = self.last_time.wrapping_add(delta);
                if self.last_time >= 0 { Value::from(self.last_time as u64) } else { Value::from(self.last_time) }
            }
            FLOAT => {
                let bytes: [u8; 8] = at.take(8)?.try_into().expect("eight bytes");
                Number::from_f64(f64::from_le_bytes(bytes)).map(Value::Number).ok_or_else(|| broken("a number that isn't one"))?
            }
            STR | STR_REF | UUID_NEW | UUID_REF => Value::String(self.string_tagged(tag, at)?),
            ARR => {
                let n = at.count()?;
                let mut list = Vec::with_capacity(n);
                for _ in 0..n {
                    list.push(self.value(at)?);
                }
                Value::Array(list)
            }
            OBJ => {
                let n = at.count()?;
                let mut object = Map::new();
                for _ in 0..n {
                    let key = self.key(at)?;
                    let element = self.value(at)?;
                    object.insert(key, element);
                }
                Value::Object(object)
            }
            other => return Err(broken(format!("a value of tag {other}"))),
        })
    }

    fn key(&mut self, at: &mut Cursor) -> Result<String, Broken> {
        match at.varint()? {
            0 => {
                let key = at.text()?;
                if self.keys.len() < TABLE_MAX {
                    self.keys.push(key.clone());
                }
                Ok(key)
            }
            n => self.keys.get(n as usize - 1).cloned().ok_or_else(|| broken(format!("no key {n}"))),
        }
    }

    fn string(&mut self, at: &mut Cursor) -> Result<String, Broken> {
        let tag = at.byte()?;
        self.string_tagged(tag, at)
    }

    fn string_tagged(&mut self, tag: u8, at: &mut Cursor) -> Result<String, Broken> {
        match tag {
            STR => {
                let text = at.text()?;
                if text.len() <= INTERN_BYTES && self.strings.len() < TABLE_MAX {
                    self.strings.push(text.clone());
                }
                Ok(text)
            }
            STR_REF => {
                let n = at.varint()?;
                self.strings.get(n as usize).cloned().ok_or_else(|| broken(format!("no string {n}")))
            }
            UUID_NEW => {
                let text = uuid_text(at.take(16)?);
                if self.uuids.len() < TABLE_MAX {
                    self.uuids.push(text.clone());
                }
                Ok(text)
            }
            UUID_REF => {
                let n = at.varint()?;
                self.uuids.get(n as usize).cloned().ok_or_else(|| broken(format!("no id {n}")))
            }
            other => Err(broken(format!("a string of tag {other}"))),
        }
    }

    /// `old` (`None`: there was none) as the patch at `at` changes it.
    fn patch(&mut self, old: Option<&Value>, at: &mut Cursor) -> Result<Value, Broken> {
        let tag = at.byte()?;
        let missing = || broken("a patch of nothing");
        match tag {
            SAME => old.cloned().ok_or_else(missing),
            SET => self.value(at),
            APPEND => {
                let Some(Value::String(old)) = old else { return Err(broken("an end added to what isn't a string")) };
                Ok(Value::String(format!("{old}{}", self.string(at)?)))
            }
            FIELDS => {
                let Some(Value::Object(old)) = old else { return Err(broken("fields of what isn't an object")) };
                let mut object = old.clone();
                for _ in 0..at.count()? {
                    let key = self.key(at)?;
                    let value = self.patch(old.get(&key), at)?;
                    object.insert(key, value);
                }
                for _ in 0..at.count()? {
                    let key = self.key(at)?;
                    object.remove(&key);
                }
                Ok(Value::Object(object))
            }
            AT => {
                let Some(Value::Array(old)) = old else { return Err(broken("elements of what isn't a list")) };
                let mut list = old.clone();
                for _ in 0..at.count()? {
                    let n = at.varint()? as usize;
                    let was = old.get(n).ok_or_else(|| broken(format!("no element {n}")))?;
                    list[n] = self.patch(Some(was), at)?;
                }
                Ok(Value::Array(list))
            }
            BY_ID => {
                let Some(Value::Array(old)) = old else { return Err(broken("elements of what isn't a list")) };
                let before: HashMap<&str, &Value> = old.iter().filter_map(|element| Some((element.get("id")?.as_str()?, element))).collect();
                let n = at.count()?;
                let mut list = Vec::with_capacity(n);
                for _ in 0..n {
                    let id = self.string(at)?;
                    list.push(self.patch(before.get(id.as_str()).copied(), at)?);
                }
                Ok(Value::Array(list))
            }
            other => Err(broken(format!("a patch of tag {other}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Each message through an encoder and a decoder, as the wire has them.
    fn through(messages: &[Value]) -> usize {
        let (mut encoder, mut decoder) = (Encoder::default(), Decoder::default());
        let mut sent = 0;
        for message in messages {
            let bytes = encoder.encode(message);
            sent += bytes.len();
            assert_eq!(&decoder.decode(&bytes).unwrap(), message);
        }
        sent
    }

    const T: &str = "6f1c0f3e-0000-4000-8000-000000000001";
    const I: &str = "6f1c0f3e-0000-4000-8000-0000000000a1";

    fn sidebar(threads: usize, at: u64) -> Value {
        let threads: Vec<Value> = (0..threads)
            .map(|n| json!({"id": format!("6f1c0f3e-0000-4000-8000-{n:012x}"), "title": format!("Thread {n}"), "lastActivityAt": at + n as u64, "state": "active", "needsUser": false}))
            .collect();
        json!({"event": {"type": "sidebar", "projects": [], "threads": threads, "scratch": null}})
    }

    #[test]
    fn every_kind_of_value_comes_back() {
        through(&[
            json!({"event": {"type": "problem", "message": "żółć 🐢", "n": [0, 1, 127, 128, 300, u64::MAX, -1, -300, i64::MIN, 0.5, -2.25, 1e300]}}),
            json!({"command": {"type": "send", "text": "x".repeat(41), "short": "x".repeat(40), "id": T, "upper": T.to_uppercase(), "at": 1_797_286_183_057u64, "later": 1_797_286_183_000u64, "t": true, "f": false, "none": null, "empty": {}, "list": []}}),
            json!({"ping": 3}),
            json!({"pong": 3}),
            json!({"command": {"type": "send", "text": "x".repeat(40), "id": T, "at": 1_797_286_184_000u64}}),
        ]);
    }

    #[test]
    fn a_new_sidebar_goes_as_what_changed() {
        let first = sidebar(150, 1_797_000_000_000);
        let mut second = first.clone();
        second["event"]["threads"][7]["lastActivityAt"] = json!(1_797_000_099_000u64);
        second["event"]["threads"][7]["state"] = json!("working");
        let mut third = second.clone();
        third["event"]["threads"].as_array_mut().unwrap().remove(3);
        third["event"]["threads"][0]["title"] = json!("Renamed");
        through(&[first.clone(), second.clone(), third.clone()]);
        let mut encoder = Encoder::default();
        let whole = encoder.frame(&first).len();
        let changed = encoder.frame(&second).len();
        let removed = encoder.frame(&third).len();
        assert!(whole > 1000, "{whole}");
        // The thread's place, its two fields, and their values.
        assert!(changed < 40, "{changed}");
        // Its elements by id once one is gone, the same but for the first.
        assert!(removed < 600, "{removed}");
    }

    #[test]
    fn an_item_streamed_then_finished_is_small() {
        let text = "Here is a reply of a fair length, said in pieces. ".repeat(20);
        let mut messages = vec![json!({"event": {"type": "itemAdded", "item": {"id": I, "thread": T, "body": {"kind": "assistantMessage", "text": "", "streaming": true}}}})];
        for piece in text.as_bytes().chunks(40) {
            messages.push(json!({"event": {"type": "textAppended", "thread": T, "item": I, "delta": std::str::from_utf8(piece).unwrap()}}));
        }
        let finished = json!({"event": {"type": "itemChanged", "item": {"id": I, "thread": T, "body": {"kind": "assistantMessage", "text": text, "streaming": false}}}});
        messages.push(finished.clone());
        through(&messages);
        // The finished item is its new type and `streaming`, not its thousand bytes of text again.
        let mut encoder = Encoder::default();
        for message in &messages[..messages.len() - 1] {
            encoder.frame(message);
        }
        let size = encoder.frame(&finished).len();
        assert!(size < 40, "{size}");
    }

    #[test]
    fn an_open_thread_again_is_its_ids() {
        let items: Vec<Value> = (0..100).map(|n| json!({"id": format!("6f1c0f3e-0000-4000-8000-{n:012x}"), "thread": T, "body": {"kind": "notice", "text": format!("Notice {n} with some words")}})).collect();
        let opened = json!({"event": {"type": "threadOpened", "thread": T, "items": items, "queue": [], "earlier": true}});
        let mut more = items.clone();
        more.push(json!({"id": I, "thread": T, "body": {"kind": "notice", "text": "new"}}));
        more.remove(0);
        let read = json!({"event": {"type": "itemsRead", "thread": T, "items": more, "earlier": false}});
        through(&[opened.clone(), read.clone(), opened.clone(), read.clone()]);
        let mut encoder = Encoder::default();
        let first = encoder.frame(&opened).len();
        encoder.frame(&read);
        let again = encoder.frame(&opened).len();
        assert!(again < first / 20, "{again} of {first}");
    }

    #[test]
    fn frames_out_of_step_or_broken_are_refused() {
        let mut decoder = Decoder::default();
        assert!(decoder.read_frame(&[PATCHED, STR, 7, b's', b'i', b'd', b'e', b'b', b'a', b'r', SAME]).is_err());
        let mut decoder = Decoder::default();
        assert!(decoder.read_frame(&[WHOLE, ARR, 200]).is_err());
        let mut decoder = Decoder::default();
        assert!(decoder.read_frame(&[WHOLE, STR_REF, 0]).is_err());
        let mut decoder = Decoder::default();
        assert!(decoder.read_frame(&[WHOLE, NULL, NULL]).is_err());
        let mut decoder = Decoder::default();
        assert!(decoder.decode(&[0xff, 0xff, 0xff]).is_err());
    }

    #[test]
    fn what_is_kept_is_bounded() {
        let mut states = States::default();
        for n in 0..STATES_MAX + 10 {
            states.put(format!("k{n}"), json!(n));
        }
        assert_eq!(states.kept.len(), STATES_MAX);
        assert!(states.get("k0").is_none());
        assert_eq!(states.get(&format!("k{}", STATES_MAX + 9)), Some(&json!(STATES_MAX + 9)));
        // A thread too long to keep isn't kept, nor its items.
        let items: Vec<Value> = (0..KEPT_ITEMS_MAX + 1).map(|n| json!({"id": format!("i{n}")})).collect();
        let mut states = States::default();
        states.after(&json!({"type": "threadOpened", "thread": T, "items": items}));
        assert!(states.kept.is_empty());
    }

    /// Messages that take every path of the format, for the fixture the Android app's codec is
    /// held to.
    fn fixture_messages() -> Vec<Value> {
        let thread = |n: u64, title: &str, at: u64| json!({"id": format!("6f1c0f3e-0000-4000-8000-{n:012x}"), "title": title, "lastActivityAt": at, "state": "active", "needsUser": false, "context": {"used": 1200, "window": 1000000}});
        let bar = |threads: Vec<Value>| json!({"event": {"type": "sidebar", "projects": [{"id": "6f1c0f3e-0000-4000-8000-0000000000f1", "title": "kapelle", "scratch": false}], "threads": threads, "scratch": null}});
        let item = |id: &str, body: Value| json!({"id": id, "thread": T, "parent": null, "createdAt": 1_797_286_183_057u64, "updatedAt": 1_797_286_183_058u64, "body": body});
        let i2 = "6f1c0f3e-0000-4000-8000-0000000000a2";
        let i3 = "6f1c0f3e-0000-4000-8000-0000000000a3";
        let threads = vec![thread(1, "Implement GTA 6 in Vulkan", 1_797_286_183_057), thread(2, "Żółć 🐢 and friends", 1_797_286_100_000), thread(3, "Chat", 1_797_000_000_000)];
        let mut moved = threads.clone();
        moved[1]["lastActivityAt"] = json!(1_797_286_190_000u64);
        moved[1]["state"] = json!("working");
        moved[1]["context"]["used"] = json!(1900);
        let mut fewer = moved.clone();
        fewer.remove(0);
        fewer.push(thread(4, "New one", 1_797_286_200_000));
        let items = vec![
            item(I, json!({"kind": "userMessage", "text": "Do it"})),
            item(i2, json!({"kind": "toolCall", "tool": "command", "title": "cargo test", "input": "cargo test -p kapelle-core", "output": "test result: ok. 41 passed", "status": "done", "added": null, "removed": null})),
        ];
        let mut items_again = items.clone();
        items_again.push(item(i3, json!({"kind": "notice", "text": "x".repeat(41)})));
        vec![
            json!({"event": {"type": "providers", "providers": [{"id": "claude", "name": "Claude", "available": true, "models": [{"id": "opus", "options": []}]}]}}),
            json!({"event": {"type": "usage", "usage": {"limits": [{"kind": "session", "percent": 42.5, "resetsAt": 1_797_290_000u64}], "fetchedAt": 1_797_286_000u64, "error": null}}}),
            bar(threads.clone()),
            bar(moved.clone()),
            bar(fewer),
            json!({"event": {"type": "threadOpened", "thread": T, "items": items, "queue": [], "earlier": true}}),
            json!({"event": {"type": "itemAdded", "item": item(i3, json!({"kind": "assistantMessage", "text": "", "streaming": true}))}}),
            json!({"event": {"type": "textAppended", "thread": T, "item": i3, "delta": "Hello, "}}),
            json!({"event": {"type": "textAppended", "thread": T, "item": i3, "delta": "świat 🐢"}}),
            json!({"event": {"type": "itemChanged", "item": item(i3, json!({"kind": "assistantMessage", "text": "Hello, świat 🐢 and the rest.", "streaming": false}))}}),
            json!({"event": {"type": "itemChanged", "item": item(i2, json!({"kind": "toolCall", "tool": "command", "title": "cargo test", "input": "cargo test -p kapelle-core", "output": "test result: ok. 41 passed", "status": "failed", "removed": 3}))}}),
            json!({"event": {"type": "itemsRead", "thread": T, "items": items_again.clone(), "earlier": false}}),
            json!({"event": {"type": "itemsRead", "thread": T, "items": items_again[1..].to_vec(), "earlier": false}}),
            json!({"event": {"type": "usage", "usage": {"limits": [{"kind": "session", "percent": 43.0, "resetsAt": 1_797_290_000u64}], "fetchedAt": 1_797_286_060u64, "error": null}}}),
            json!({"event": {"type": "problem", "message": "żółć", "numbers": [0, 127, 128, 16384, u64::MAX, -1, -300, i64::MIN, 0.5, -2.25, 1e300], "flags": [true, false, null], "upper": T.to_uppercase(), "edge": "e".repeat(40), "over": "e".repeat(41)}}),
            json!({"command": {"type": "openThreadEnd", "thread": T, "rows": 150}}),
            json!({"ping": 7}),
            json!({"pong": 7}),
            json!({"event": {"type": "later", "anything": {"nested": [{"id": "a", "v": 1}, {"id": "b", "v": 2}]}}}),
        ]
    }

    /// As those, and what only kwire2 sends otherwise: a thread opened again after more was said in
    /// it, an item read whole, text for an item that isn't kept.
    fn second_messages() -> Vec<Value> {
        let mut messages = fixture_messages();
        let i3 = "6f1c0f3e-0000-4000-8000-0000000000a3";
        let read = messages.iter().find(|message| message["event"]["type"] == "itemsRead").unwrap().clone();
        let mut opened = messages.iter().find(|message| message["event"]["type"] == "threadOpened").unwrap().clone();
        opened["event"]["items"] = read["event"]["items"].clone();
        opened["event"]["items"][1]["body"]["output"] = json!("test result: ok. 41 passed; finished");
        messages.push(json!({"event": {"type": "textAppended", "thread": T, "item": i3, "delta": "short"}}));
        messages.push(json!({"event": {"type": "textAppended", "thread": T, "item": i3, "delta": "short"}}));
        messages.push(opened);
        messages.push(json!({"event": {"type": "itemRead", "thread": T, "items": [read["event"]["items"][1].clone()]}}));
        messages.push(json!({"event": {"type": "textAppended", "thread": T, "item": "6f1c0f3e-0000-4000-8000-0000000000ff", "delta": "of what isn't kept"}}));
        messages.push(json!({"event": {"type": "itemsRead", "thread": T, "items": [], "earlier": false}}));
        messages
    }

    /// The fixture's files: the messages, then each one's frame before and after compression; and
    /// kwire2's, compressed three messages to a batch.
    fn fixture() -> [String; 6] {
        let hex = |bytes: &[u8]| super::super::hex(bytes) + "\n";
        let lines = |messages: &[Value], each: &mut dyn FnMut(&Value) -> String| messages.iter().map(each).collect::<String>();
        let (messages, second) = (fixture_messages(), second_messages());
        let (mut frames, mut stream, mut frames2, mut stream2) = (Encoder::default(), Encoder::default(), Encoder::second(), Encoder::second());
        [
            lines(&messages, &mut |message| message.to_string() + "\n"),
            lines(&messages, &mut |message| hex(&frames.frame(message))),
            lines(&messages, &mut |message| hex(&stream.encode(message))),
            lines(&second, &mut |message| message.to_string() + "\n"),
            lines(&second, &mut |message| hex(&frames2.frame(message))),
            second.chunks(3).map(|batch| hex(&stream2.batch(batch))).collect(),
        ]
    }

    #[test]
    fn kwire2_reads_back_what_it_sends() {
        let (mut encoder, mut decoder) = (Encoder::second(), Decoder::second());
        for batch in second_messages().chunks(4) {
            assert_eq!(decoder.read_batch(&encoder.batch(batch)).unwrap(), batch);
        }
        assert_eq!(decoder.read_batch(&encoder.batch(&[])).unwrap(), Vec::<Value>::new());
    }

    #[test]
    fn text_goes_as_its_own_frame_and_isnt_numbered() {
        let mut encoder = Encoder::second();
        encoder.frame(&json!({"event": {"type": "itemAdded", "item": {"id": I, "thread": T, "body": {"kind": "assistantMessage", "text": "", "streaming": true}}}}));
        let known = encoder.writer.strings.len();
        let text = |thread: &str| json!({"event": {"type": "textAppended", "thread": thread, "item": I, "delta": "a few words"}});
        // Its kind, the item's number, a length and the text.
        assert_eq!(encoder.frame(&text(T)).len(), 1 + 2 + 1 + 11);
        assert_eq!(encoder.writer.strings.len(), known);
        // Text said to be of another thread than its item isn't cut down to what would be read back as this one's.
        assert_eq!(encoder.frame(&text("elsewhere"))[0], WHOLE);
    }

    #[test]
    fn a_thread_opened_again_is_small_whatever_was_said_in_it_since() {
        let item = |n: usize, text: &str| json!({"id": format!("6f1c0f3e-0000-4000-8000-{n:012x}"), "thread": T, "body": {"kind": "assistantMessage", "text": text, "streaming": false}});
        let mut items: Vec<Value> = (0..50).map(|n| item(n, "words that were there")).collect();
        let opened = |items: &[Value]| json!({"event": {"type": "threadOpened", "thread": T, "items": items, "queue": [], "earlier": true}});
        let mut encoder = Encoder::second();
        encoder.frame(&opened(&items));
        for n in 50..100 {
            items.push(item(n, &"a reply that came while it was open ".repeat(20)));
            encoder.frame(&json!({"event": {"type": "itemAdded", "item": items[n]}}));
        }
        let again = encoder.frame(&opened(&items)).len();
        // An id's number and "the same" for each.
        assert!(again < 100 * 5 + 40, "{again}");
    }

    /// The fixture the Android app's codec is held to: its own frames must be these, byte for
    /// byte, and it must read these. `KWIRE_BLESS=1` writes it anew after a change of format.
    #[test]
    fn the_fixture_is_what_this_codec_makes() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/kwire");
        let made = fixture();
        let names = ["messages.jsonl", "frames.hex", "stream.hex", "messages2.jsonl", "frames2.hex", "batches2.hex"];
        if std::env::var_os("KWIRE_BLESS").is_some() {
            std::fs::create_dir_all(&dir).unwrap();
            for (name, text) in names.iter().zip(&made) {
                std::fs::write(dir.join(name), text).unwrap();
            }
        }
        for (name, text) in names.iter().zip(&made) {
            let kept = std::fs::read_to_string(dir.join(name)).unwrap_or_else(|_| panic!("no {name}: run with KWIRE_BLESS=1"));
            assert_eq!(&kept, text, "{name} isn't what the codec makes: a change of format? Then KWIRE_BLESS=1, and the Android codec too");
        }
        // And it reads them back.
        let mut decoder = Decoder::default();
        for (message, frame) in fixture_messages().iter().zip(made[2].lines()) {
            assert_eq!(&decoder.decode(&super::super::unhex(frame).unwrap()).unwrap(), message);
        }
    }

    /// What the codec makes of a corpus from `tools/kwire-corpus.py`, by kind of message:
    /// `KWIRE_CORPUS=<file> cargo test -p kapelle-core --lib kwire_measures -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn kwire_measures_a_corpus() {
        let path = std::env::var("KWIRE_CORPUS").expect("KWIRE_CORPUS=<a file from tools/kwire-corpus.py>");
        let text = std::fs::read_to_string(path).unwrap();
        let (mut encoder, mut decoder) = (Encoder::default(), Decoder::default());
        let mut by_kind: std::collections::BTreeMap<String, [usize; 3]> = Default::default();
        let started = std::time::Instant::now();
        for line in text.lines() {
            let message: Value = serde_json::from_str(line).unwrap();
            let kind = message.pointer("/event/type").and_then(Value::as_str).unwrap_or("other").to_string();
            let bytes = encoder.encode(&message);
            assert_eq!(decoder.decode(&bytes).unwrap(), message);
            let row = by_kind.entry(kind).or_default();
            row[0] += 1;
            row[1] += line.len();
            row[2] += bytes.len();
        }
        let elapsed = started.elapsed();
        let (json, sent) = by_kind.values().fold((0, 0), |(json, sent), row| (json + row[1], sent + row[2]));
        println!("{:>14} {:>6} {:>12} {:>10}", "kind", "count", "JSON", "kwire");
        for (kind, [count, json, sent]) in &by_kind {
            println!("{kind:>14} {count:>6} {json:>12} {sent:>10}");
        }
        println!("{:>14} {:>6} {json:>12} {sent:>10}  ({:.2}% of the JSON, encoded and decoded in {elapsed:?})", "all", "", sent as f64 * 100.0 / json as f64);
    }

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

    #[test]
    fn many_messages_cost_little() {
        let mut messages = Vec::new();
        for step in 0..50u64 {
            let mut bar = sidebar(170, 1_797_000_000_000);
            bar["event"]["threads"][5]["lastActivityAt"] = json!(1_797_000_000_000u64 + step * 1500);
            messages.push(bar);
        }
        let json: usize = messages.iter().map(|message| serde_json::to_vec(message).unwrap().len()).sum();
        let sent = through(&messages);
        assert!(sent * 100 < json, "{sent} of {json}");
    }
}
