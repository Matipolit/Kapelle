//! Remote access: another Kapelle's window, or the Android app, driving this Kapelle's threads.
//! `docs/superpowers/specs/2026-12-15-kapelle-remote-access-design.md` has the design.
//!
//! A client and a host talk Noise XX, end to end, directly or through a relay that only copies
//! bytes; after the handshake each side sends JSON messages (`Message`), the client `Command`s and
//! the host `Event`s, as the window and the service exchange them in one process.

#[cfg(test)]
mod bad_network;
pub mod client;
mod conversation;
pub mod host;
mod lean;
mod outbox;
pub mod pairing;
pub mod relay;
pub mod stream;
#[cfg(test)]
mod work_corpus;

pub use kapelle_wire::steady::Resume;
pub use kapelle_wire::{Identity, Key, PROTOCOL, deflate, is_since, kwire, noise, steady};
pub(crate) use kapelle_wire::{hex, random_bytes, unhex};

use serde::{Deserialize, Serialize};

use crate::protocol::{Command, Event};

/// The port a host listens on unless told otherwise.
pub const DEFAULT_PORT: u16 = 47100;
/// The port a relay listens on unless told otherwise.
pub const DEFAULT_RELAY_PORT: u16 = 47101;

/// What a client says first.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Hello {
    pub protocol: u32,
    /// What the client is called, as the host lists it once paired.
    pub name: String,
    /// The program and its version: `kapelle 0.8.0`, `android 0.1`.
    #[serde(default)]
    pub client: String,
    /// The pairing secret, in hex, when pairing.
    #[serde(default)]
    pub pair: Option<String>,
    /// The codecs it can speak after the welcome, best first (`kwire1`; for a `work` connection,
    /// `deflate`); none: JSON, or the bytes as they are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub codecs: Vec<String>,
    /// How to reach it back: a Kapelle that takes clients itself says so, and is kept as a
    /// computer, not a phone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reach: Option<Reach>,
    /// It only asks who the host is and what it may do there: the welcome, and nothing after.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asking: bool,
    /// What the connection is for; none: steering, as before there were others.
    #[serde(rename = "for", default, skip_serializing_if = "Purpose::is_steer")]
    pub purpose: Purpose,
    /// What a `stream` connection is to show.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show: Option<Show>,
    /// The client's service id, on a `work` connection: its machine link's hello gives it too, and
    /// by it the host tells whose the jobs are that it starts there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<crate::model::Id>,
    /// In kwire2, it is sent of a thread only what it shows folded, and asks for the rest
    /// (`lean`): the app.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lean: bool,
    /// The kwire2 conversation it goes on with, if the host still has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<Resume>,
}

/// What Show me runs on the host, its windows shown to the client (`stream`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Show {
    /// The command of a job running for a thread of the host's, in its folder. Needs "See and
    /// steer threads", which the job's thread is under.
    Job { thread: crate::model::Id, job: crate::model::Id },
    /// Any command, in the folder `cwd`: a job of the client's own. Needs "Use files and run
    /// commands".
    Command { cwd: String, command: String },
}

impl Hello {
    /// What the host speaks with it after the welcome: the newest kwire that a steering client
    /// offers, deflate over the bytes of a `work` connection that offers it; none: JSON, or the
    /// bytes as they are.
    pub fn codec(&self) -> Option<&'static str> {
        let codecs: &[&str] = match self.purpose {
            // Nothing is said after the welcome.
            _ if self.asking => &[],
            Purpose::Steer => &[kwire::NAME2, kwire::NAME],
            Purpose::Work => &[deflate::NAME],
            // What waypipe sends is compressed by it.
            Purpose::Stream => &[],
        };
        codecs.iter().find(|codec| self.codecs.iter().any(|offered| offered == *codec)).copied()
    }
}

/// What a connection is for, as its hello says.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Purpose {
    /// Commands and events: seeing and steering threads. Needs "See and steer threads".
    #[default]
    Steer,
    /// The machine link's bytes, to the host's machine service: its files and commands.
    /// Needs "Use files and run commands".
    Work,
    /// The windows of a program run on the host (Show me): `Hello::show` says which, and what it
    /// needs.
    Stream,
}

/// Why a host refuses a `stream` connection that doesn't say what to show.
pub const STREAM_REFUSED: &str = "The connection was for a program's window, and didn't say which program.";

impl Purpose {
    fn is_steer(&self) -> bool {
        *self == Purpose::Steer
    }
}

/// Where a Kapelle can be reached, as a pairing link says it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Reach {
    /// Addresses to connect to directly, `host:port`.
    #[serde(default)]
    pub direct: Vec<String>,
    /// Its relay, `host:port`.
    #[serde(default)]
    pub relay: Option<String>,
}

/// The host's answer to a hello it takes.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Welcome {
    pub protocol: u32,
    /// What the host calls itself.
    pub name: String,
    /// Its Kapelle's version.
    pub kapelle: String,
    pub key: Key,
    /// The codec of the hello's that both sides speak from after this message on; none: JSON.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codec: Option<String>,
    /// The host's service id (`Store::machine`): the one its ssh link's hello gives too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<crate::model::Id>,
    /// What the client's key may do there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allows: Option<crate::config::Allows>,
    /// In kwire2: the token of the conversation this begins, or goes on with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// It goes on: how many bytes of what the client said the host has. None: the host doesn't
    /// have the one the hello asked for, and this is a new one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumed: Option<u64>,
}

/// One message on a connection between a client and a host: a JSON object with one key.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Message {
    Hello(Hello),
    Welcome(Welcome),
    Refused { reason: String },
    Command(Box<Command>),
    Event(Box<Event>),
    Ping(u64),
    Pong(u64),
}

/// What a message read off a connection turned out to be.
#[derive(Debug)]
pub enum Incoming {
    Message(Message),
    /// A command this build can't read (from a newer client): what serde said.
    BadCommand(String),
    /// Something this build doesn't know, to be skipped.
    Unknown,
}

impl kapelle_wire::FromMessage for Incoming {
    fn from_message(message: serde_json::Value) -> Result<Incoming, String> {
        Message::from_value(message)
    }

    fn from_event(event: &serde_json::Value) -> Result<Incoming, String> {
        Event::deserialize(event).map(|event| Incoming::Message(Message::Event(Box::new(event)))).map_err(|err| format!("a `event` this build can't read: {err}"))
    }
}

impl Message {
    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("messages are always JSON")
    }

    /// `bytes` read as a message. `Err` when it isn't a JSON object of one key.
    pub fn from_json(bytes: &[u8]) -> Result<Incoming, String> {
        Message::from_value(serde_json::from_slice(bytes).map_err(|err| format!("not JSON: {err}"))?)
    }

    /// `value` read as a message. `Err` when it isn't an object of one key.
    pub fn from_value(value: serde_json::Value) -> Result<Incoming, String> {
        let Some((key, _)) = value.as_object().filter(|object| object.len() == 1).and_then(|object| object.iter().next()) else {
            return Err("not an object of one key".into());
        };
        let key = key.clone();
        match serde_json::from_value::<Message>(value) {
            Ok(message) => Ok(Incoming::Message(message)),
            Err(err) if key == "command" => Ok(Incoming::BadCommand(err.to_string())),
            Err(err) if matches!(key.as_str(), "hello" | "welcome" | "refused" | "event" | "ping" | "pong") => Err(format!("a `{key}` this build can't read: {err}")),
            Err(_) => Ok(Incoming::Unknown),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_objects_of_one_key() {
        let hello = Message::Hello(Hello { protocol: 1, name: "phone".into(), client: "android 0.1".into(), pair: None, codecs: Vec::new(), reach: None, asking: false, purpose: Purpose::Steer, show: None, id: None, lean: false, resume: None });
        let json = String::from_utf8(hello.to_json()).unwrap();
        assert_eq!(json, r#"{"hello":{"protocol":1,"name":"phone","client":"android 0.1","pair":null}}"#);
        assert_eq!(String::from_utf8(Message::Ping(3).to_json()).unwrap(), r#"{"ping":3}"#);
        assert!(matches!(Message::from_json(br#"{"ping":3}"#), Ok(Incoming::Message(Message::Ping(3)))));
        assert!(matches!(Message::from_json(br#"{"later":{}}"#), Ok(Incoming::Unknown)));
        assert!(matches!(Message::from_json(br#"{"command":{"type":"flyToTheMoon"}}"#), Ok(Incoming::BadCommand(_))));
        assert!(Message::from_json(br#"{"ping":1,"pong":2}"#).is_err());
        let command = Message::Command(Box::new(Command::Stop { thread: crate::model::Id::new() }));
        assert!(matches!(Message::from_json(&command.to_json()), Ok(Incoming::Message(Message::Command(_)))));
    }

    #[test]
    fn a_computer_says_how_to_reach_it_and_a_host_who_it_is() {
        // What a build before the switches says and answers still reads.
        let hello: Hello = serde_json::from_str(r#"{"protocol":1,"name":"laptop"}"#).unwrap();
        assert_eq!(hello.reach, None);
        let key = Identity::generate().key();
        let welcome: Welcome = serde_json::from_str(&format!(r#"{{"protocol":1,"name":"PC","kapelle":"0.8.14","key":"{key}"}}"#)).unwrap();
        assert_eq!((welcome.id, welcome.allows), (None, None));
        // And what this one says comes back.
        let reach = Reach { direct: vec!["192.168.1.20:47100".into()], relay: Some("relay.example.org:47101".into()) };
        let hello = Hello { reach: Some(reach.clone()), ..hello };
        assert_eq!(serde_json::from_value::<Hello>(serde_json::to_value(&hello).unwrap()).unwrap(), hello);
        let welcome = Welcome { id: Some(crate::model::Id::new()), allows: Some(crate::config::Allows::PHONE), ..welcome };
        assert_eq!(serde_json::from_value::<Welcome>(serde_json::to_value(&welcome).unwrap()).unwrap(), welcome);
    }

    #[test]
    fn a_hello_says_what_it_is_for() {
        let hello: Hello = serde_json::from_str(r#"{"protocol":1,"name":"x"}"#).unwrap();
        assert_eq!(hello.purpose, Purpose::Steer);
        let work: Hello = serde_json::from_str(r#"{"protocol":1,"name":"x","for":"work"}"#).unwrap();
        assert_eq!(work.purpose, Purpose::Work);
        assert!(!serde_json::to_string(&hello).unwrap().contains("\"for\""));
        assert!(serde_json::to_string(&work).unwrap().contains(r#""for":"work""#));
    }
}
