//! The protocol's messages. Every field and variant is numbered and a number is never reused; what
//! is added after version 1 is an `Option` or has a default, and a variant this build doesn't know
//! is skipped, not an error.
//!
//! A secret the user gives travels in `Request::PutSecret` as text, and in nothing else. Its
//! `Debug` is `Secret(..)`, so no message holding it shows it, nor does `decode::describe`; a
//! capture keeps the call without it (`ToPc::without_secret`).

use std::fmt::Debug;

use minicbor::bytes::ByteVec;
use minicbor::{Decode, Decoder, Encode, Encoder};

use crate::model::{Id, Ts};
use crate::secrets::Secret;

/// The first frame each side sends. Its fields are fixed forever.
#[derive(Encode, Decode, Clone, Debug, PartialEq)]
pub struct Hello {
    /// The machine the sender runs on.
    #[n(0)]
    #[cbor(with = "id_cbor")]
    pub machine: Id,
    #[n(1)]
    pub kapelle: String,
    #[n(2)]
    pub protocol: u32,
}

pub type CallId = Id;
pub type JobId = Id;

/// From the laptop to the service.
#[derive(Encode, Decode, Clone, Debug, PartialEq)]
pub enum ToPc {
    #[n(0)]
    Call {
        #[n(0)]
        #[cbor(with = "id_cbor")]
        call: CallId,
        #[n(1)]
        request: Request,
    },
    /// The laptop has the results of these calls and the service may forget them.
    #[n(1)]
    Ack {
        #[n(0)]
        #[cbor(with = "id_vec")]
        calls: Vec<CallId>,
    },
    #[n(2)]
    Cancel {
        #[n(0)]
        #[cbor(with = "id_cbor")]
        call: CallId,
    },
    /// Stream a job's output from this offset on.
    #[n(3)]
    Watch {
        #[n(0)]
        #[cbor(with = "id_cbor")]
        job: JobId,
        #[n(1)]
        from: u64,
    },
    #[n(4)]
    Unwatch {
        #[n(0)]
        #[cbor(with = "id_cbor")]
        job: JobId,
    },
}

#[derive(Encode, Decode, Clone, Debug, PartialEq)]
pub enum Request {
    #[n(0)]
    Ping,
    #[n(1)]
    Status,
    #[n(2)]
    RunJob {
        #[n(0)]
        dir: String,
        #[n(1)]
        command: String,
        #[n(2)]
        label: String,
        #[n(3)]
        #[cbor(with = "id_opt")]
        thread: Option<Id>,
        #[n(4)]
        foreground: bool,
    },
    #[n(3)]
    StopJob {
        #[n(0)]
        #[cbor(with = "id_cbor")]
        job: JobId,
    },
    /// The jobs, newest first, `JOBS_PER_PAGE` at a time; `page` counts from 0 (`None` is 0).
    #[n(4)]
    ListJobs {
        #[n(0)]
        ended_since: Option<Ts>,
        #[n(1)]
        page: Option<u32>,
    },
    #[n(5)]
    ReadOutput {
        #[n(0)]
        #[cbor(with = "id_cbor")]
        job: JobId,
        #[n(1)]
        from: u64,
        #[n(2)]
        max: u32,
    },
    /// A tool call of the session `session`, run in the project's folder `dir`; `input` is the call's JSON.
    #[n(6)]
    Tool {
        #[n(0)]
        #[cbor(with = "id_cbor")]
        session: Id,
        #[n(1)]
        dir: String,
        #[n(2)]
        name: String,
        #[n(3)]
        input: String,
    },
    /// The project's instructions (its CLAUDE.md files) and the machine's status.
    #[n(7)]
    ProjectContext {
        #[n(0)]
        dir: String,
    },
    /// The folders in `path`; "" or "~" is the home folder.
    #[n(8)]
    ListDir {
        #[n(0)]
        path: String,
    },
    /// A file for the reader: `path` is absolute or `~/…`; its bytes come if it has at most `max`.
    #[n(9)]
    ReadFile {
        #[n(0)]
        path: String,
        #[n(1)]
        max: u64,
    },
    /// A secret the user gave `thread`'s agent, to write to a private file in the PC's runtime
    /// folder; answered with its path. Sent once, on the connection there is: never again.
    #[n(10)]
    PutSecret {
        #[n(0)]
        #[cbor(with = "id_cbor")]
        thread: Id,
        #[n(1)]
        value: Secret,
    },
    /// The files of the secrets `thread` was given are deleted: it settled or is gone.
    #[n(11)]
    DropSecrets {
        #[n(0)]
        #[cbor(with = "id_cbor")]
        thread: Id,
    },
    /// A file attached to a message of `thread`, for its agent to read there: written to the
    /// PC's `attached/<thread>/<name>` (replacing one so named, so sending it again does no harm);
    /// answered with its path. At most `attached::MAX_BYTES` of `data`.
    #[n(12)]
    PutFile {
        #[n(0)]
        #[cbor(with = "id_cbor")]
        thread: Id,
        #[n(1)]
        name: String,
        #[n(2)]
        data: ByteVec,
    },
}

impl Request {
    /// Whether it holds a secret's value: such a call is never sent twice.
    pub fn holds_secret(&self) -> bool {
        matches!(self, Request::PutSecret { .. })
    }
}

impl ToPc {
    /// The message as a capture keeps it, if it holds a secret's value: without the value.
    pub fn without_secret(&self) -> Option<ToPc> {
        match self {
            ToPc::Call { call, request: Request::PutSecret { thread, .. } } => {
                Some(ToPc::Call { call: *call, request: Request::PutSecret { thread: *thread, value: Secret(String::new()) } })
            }
            _ => None,
        }
    }
}

/// A secret travels as text.
impl<C> Encode<C> for Secret {
    fn encode<W: minicbor::encode::Write>(&self, e: &mut Encoder<W>, _: &mut C) -> Result<(), minicbor::encode::Error<W::Error>> {
        e.str(self.expose())?;
        Ok(())
    }
}

impl<'b, C> Decode<'b, C> for Secret {
    fn decode(d: &mut Decoder<'b>, _: &mut C) -> Result<Secret, minicbor::decode::Error> {
        Ok(Secret(d.str()?.to_owned()))
    }
}

#[derive(Encode, Decode, Clone, Debug, PartialEq)]
pub enum Reply {
    #[n(0)]
    Pong,
    #[n(1)]
    Status(#[n(0)] MachineStatus),
    #[n(2)]
    JobStarted {
        #[n(0)]
        #[cbor(with = "id_cbor")]
        job: JobId,
    },
    /// A foreground job ended: how, and the end of its output.
    #[n(3)]
    JobFinished {
        #[n(0)]
        job: JobInfo,
        #[n(1)]
        tail: ByteVec,
    },
    #[n(4)]
    Jobs {
        #[n(0)]
        jobs: Vec<JobInfo>,
        /// Whether a later page has more.
        #[n(1)]
        #[cbor(default)]
        more: bool,
    },
    /// A read from past the output's end has no bytes.
    #[n(5)]
    Output {
        #[n(0)]
        from: u64,
        #[n(1)]
        bytes: ByteVec,
        #[n(2)]
        ended: bool,
        /// How long the output is now; `None` from a PC older than this, which says nothing of it.
        #[n(3)]
        size: Option<u64>,
    },
    #[n(6)]
    Stopped,
    #[n(7)]
    Tool(#[n(0)] ToolOutput),
    #[n(8)]
    ProjectContext {
        #[n(0)]
        files: Vec<InstructionFile>,
        #[n(1)]
        status: MachineStatus,
    },
    #[n(9)]
    Dir {
        /// Absolute and canonical.
        #[n(0)]
        path: String,
        /// Names, sorted, hidden ones last.
        #[n(1)]
        folders: Vec<String>,
    },
    #[n(10)]
    File {
        /// Absolute, `~` resolved.
        #[n(0)]
        path: String,
        #[n(1)]
        kind: FileKind,
        /// Its size, if it is a file.
        #[n(2)]
        size: u64,
        /// Empty unless it is a file of at most the `max` asked for.
        #[n(3)]
        bytes: ByteVec,
    },
    /// Where a secret was written: an absolute path on the PC.
    #[n(11)]
    SecretPath(#[n(0)] String),
    /// Done, with nothing to say.
    #[n(12)]
    Done,
    /// Where an attached file was written: an absolute path on the PC.
    #[n(13)]
    FilePath(#[n(0)] String),
}

/// What a path read for the reader is.
#[derive(Encode, Decode, Clone, Copy, Debug, PartialEq)]
pub enum FileKind {
    #[n(0)]
    File,
    #[n(1)]
    Missing,
    #[n(2)]
    Folder,
    /// A pipe, a device or the like: not read, as it might never end.
    #[n(3)]
    Other,
}

/// What a tool call gave back.
#[derive(Encode, Decode, Clone, Debug, PartialEq)]
pub struct ToolOutput {
    #[n(0)]
    pub blocks: Vec<Block>,
    #[n(1)]
    pub is_error: bool,
    /// The job a Bash call ran as: started in the background, ended in the foreground, or moved to
    /// the background at its timeout (then still running). A job tool's call names its job here too.
    #[n(2)]
    #[cbor(with = "id_opt")]
    pub job: Option<JobId>,
    /// A Bash call's job as it was when the call was answered: running (started in the
    /// background, or moved there at its timeout), or ended. A JobOutput or JobStop call's job
    /// too, as it stood: the laptop learns from it that the agent knows the job ended.
    #[n(3)]
    pub job_info: Option<Box<JobInfo>>,
}

impl ToolOutput {
    pub fn text(text: impl Into<String>) -> ToolOutput {
        ToolOutput { blocks: vec![Block::Text(text.into())], is_error: false, job: None, job_info: None }
    }

    pub fn error(text: impl Into<String>) -> ToolOutput {
        ToolOutput { blocks: vec![Block::Text(text.into())], is_error: true, job: None, job_info: None }
    }
}

#[derive(Encode, Decode, Clone, Debug, PartialEq)]
pub enum Block {
    #[n(0)]
    Text(#[n(0)] String),
    #[n(1)]
    Image {
        #[n(0)]
        mime: String,
        #[n(1)]
        data: ByteVec,
    },
}

#[derive(Encode, Decode, Clone, Debug, PartialEq)]
pub struct InstructionFile {
    #[n(0)]
    pub path: String,
    #[n(1)]
    pub text: String,
}

#[derive(Encode, Decode, Clone, Debug, PartialEq)]
pub enum Outcome {
    #[n(0)]
    Done(#[n(0)] Reply),
    #[n(1)]
    Failed {
        #[n(0)]
        message: String,
    },
    /// The service no longer has the call's result.
    #[n(2)]
    Expired,
}

/// From the service to the laptop.
#[derive(Encode, Decode, Clone, Debug, PartialEq)]
pub enum ToLaptop {
    #[n(0)]
    Result {
        #[n(0)]
        #[cbor(with = "id_cbor")]
        call: CallId,
        #[n(1)]
        outcome: Outcome,
    },
    #[n(1)]
    Output {
        #[n(0)]
        #[cbor(with = "id_cbor")]
        job: JobId,
        #[n(1)]
        from: u64,
        #[n(2)]
        bytes: ByteVec,
    },
    #[n(2)]
    JobEnded {
        #[n(0)]
        job: JobInfo,
    },
}

#[derive(Encode, Decode, Clone, Debug, PartialEq)]
pub struct MachineStatus {
    #[n(0)]
    pub kapelle: String,
    #[n(1)]
    pub os: String,
    #[n(2)]
    pub cpus: u32,
    /// Whether the service keeps running after its ssh session ends.
    #[n(3)]
    pub lingering: bool,
    /// The GPUs' names; empty if none was found.
    #[n(4)]
    #[cbor(default)]
    pub gpus: Vec<String>,
    /// Whether waypipe is installed there; `None` from a Kapelle that doesn't say.
    #[n(5)]
    pub waypipe: Option<bool>,
    /// Whether an invisible screen can be had there (`kwin_wayland` and `dbus-run-session`
    /// installed); `None` from a Kapelle that doesn't say.
    #[n(6)]
    pub screen: Option<bool>,
    /// What is missing there for the invisible screen and its screenshots: `kwin_wayland`,
    /// `dbus-run-session`, `XDG_RUNTIME_DIR`, `Xwayland` (X11 apps), `spectacle` (screenshots).
    #[n(7)]
    #[cbor(default)]
    pub screen_missing: Vec<String>,
}

#[derive(Encode, Decode, Clone, Debug, PartialEq)]
pub struct JobInfo {
    #[n(0)]
    #[cbor(with = "id_cbor")]
    pub id: JobId,
    #[n(1)]
    pub dir: String,
    #[n(2)]
    pub command: String,
    #[n(3)]
    pub label: String,
    #[n(4)]
    #[cbor(with = "id_opt")]
    pub thread: Option<Id>,
    #[n(5)]
    pub started_at: Ts,
    #[n(6)]
    pub status: JobStatus,
    #[n(7)]
    pub output_bytes: u64,
    /// Whether the call that started it waits for its end.
    #[n(8)]
    #[cbor(default)]
    pub foreground: bool,
    /// The folder its command started in, when not `dir` (a Bash session that had moved on);
    /// `None`: `dir`, or a PC older than this, which doesn't say.
    #[n(9)]
    pub cwd: Option<String>,
}

#[derive(Encode, Decode, Clone, Debug, PartialEq)]
pub enum JobStatus {
    #[n(0)]
    Running,
    #[n(1)]
    Exited {
        #[n(0)]
        code: i32,
        #[n(1)]
        ended_at: Ts,
    },
    #[n(2)]
    Killed {
        #[n(0)]
        signal: i32,
        #[n(1)]
        ended_at: Ts,
    },
    /// The service restarted and the job's process is gone.
    #[n(3)]
    Lost {
        #[n(0)]
        noticed_at: Ts,
    },
    #[n(4)]
    EndedUnknown {
        #[n(0)]
        ended_at: Ts,
    },
}

/// A decoded frame: the message, or a variant this build doesn't know.
#[derive(Debug, PartialEq)]
pub enum Decoded<T> {
    Message(T),
    Skipped,
}

/// Decodes a message. A variant this build doesn't know gives `Skipped`.
pub fn decode<T: for<'a> Decode<'a, ()>>(bytes: &[u8]) -> Result<Decoded<T>, minicbor::decode::Error> {
    match minicbor::decode::<T>(bytes) {
        Ok(m) => Ok(Decoded::Message(m)),
        Err(e) if e.is_unknown_variant() => {
            log::debug!("remote: skipped a message of an unknown kind: {e}");
            Ok(Decoded::Skipped)
        }
        Err(e) => Err(e),
    }
}

/// The call id of a skipped frame that is a call (`ToPc::Call`) or a result (`ToLaptop::Result`)
/// holding something this build doesn't know, so the call can still be answered.
pub fn skipped_call(body: &[u8]) -> Option<CallId> {
    // A variant is `[index, [fields...]]`; both are variant 0, and their first field is the call's id.
    let mut decoder = minicbor::Decoder::new(body);
    decoder.array().ok()?;
    if decoder.u32().ok()? != 0 {
        return None;
    }
    decoder.array().ok()?;
    id_cbor::decode(&mut decoder, &mut ()).ok()
}

pub fn encode<T: Encode<()>>(msg: &T) -> Vec<u8> {
    // Writing to a Vec cannot fail.
    minicbor::to_vec(msg).unwrap_or_default()
}

/// The `#[cbor(with = "id_cbor")]` codec: an id is a 16-byte string.
pub mod id_cbor {
    use minicbor::decode::{Decoder, Error};
    use minicbor::encode::{Encoder, Write};
    use uuid::Uuid;

    use crate::model::Id;

    pub fn encode<C, W: Write>(id: &Id, e: &mut Encoder<W>, _: &mut C) -> Result<(), minicbor::encode::Error<W::Error>> {
        e.bytes(id.0.as_bytes())?;
        Ok(())
    }

    pub fn decode<C>(d: &mut Decoder<'_>, _: &mut C) -> Result<Id, Error> {
        let bytes = d.bytes()?;
        let arr: [u8; 16] = bytes.try_into().map_err(|_| Error::message("an id is 16 bytes"))?;
        Ok(Id(Uuid::from_bytes(arr)))
    }
}

/// The same for an optional id.
pub mod id_opt {
    use minicbor::decode::{Decoder, Error};
    use minicbor::encode::{Encoder, Write};

    use crate::model::Id;

    pub fn encode<C, W: Write>(id: &Option<Id>, e: &mut Encoder<W>, ctx: &mut C) -> Result<(), minicbor::encode::Error<W::Error>> {
        match id {
            Some(id) => super::id_cbor::encode(id, e, ctx),
            None => {
                e.null()?;
                Ok(())
            }
        }
    }

    pub fn decode<C>(d: &mut Decoder<'_>, ctx: &mut C) -> Result<Option<Id>, Error> {
        if d.datatype()? == minicbor::data::Type::Null {
            d.null()?;
            return Ok(None);
        }
        super::id_cbor::decode(d, ctx).map(Some)
    }

    pub fn is_nil(id: &Option<Id>) -> bool {
        id.is_none()
    }
}

/// The same for a list of ids.
pub mod id_vec {
    use minicbor::decode::{Decoder, Error};
    use minicbor::encode::{Encoder, Write};

    use crate::model::Id;

    pub fn encode<C, W: Write>(ids: &Vec<Id>, e: &mut Encoder<W>, ctx: &mut C) -> Result<(), minicbor::encode::Error<W::Error>> {
        e.array(ids.len() as u64)?;
        for id in ids {
            super::id_cbor::encode(id, e, ctx)?;
        }
        Ok(())
    }

    pub fn decode<C>(d: &mut Decoder<'_>, ctx: &mut C) -> Result<Vec<Id>, Error> {
        let Some(n) = d.array()? else { return Err(Error::message("an id list has a length")) };
        (0..n).map(|_| super::id_cbor::decode(d, ctx)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::Secret;

    fn id(n: u8) -> Id {
        Id(uuid::Uuid::from_bytes([n; 16]))
    }

    fn info(n: u8, status: JobStatus) -> JobInfo {
        JobInfo { id: id(n), dir: "/work".into(), command: "make".into(), label: "build".into(), thread: Some(id(9)), started_at: 1000, status, output_bytes: 42, foreground: false, cwd: None }
    }

    fn round<T: Encode<()> + for<'a> Decode<'a, ()> + Debug + PartialEq>(v: T) {
        let bytes = encode(&v);
        assert_eq!(decode::<T>(&bytes).unwrap(), Decoded::Message(v));
    }

    #[test]
    fn every_message_round_trips() {
        round(Hello { machine: id(1), kapelle: "0.1.0".into(), protocol: 1 });
        let requests = vec![
            Request::Ping,
            Request::Status,
            Request::RunJob { dir: "/w".into(), command: "ls".into(), label: "l".into(), thread: Some(id(2)), foreground: true },
            Request::RunJob { dir: "/w".into(), command: "ls".into(), label: "l".into(), thread: None, foreground: false },
            Request::StopJob { job: id(3) },
            Request::ListJobs { ended_since: Some(5), page: Some(2) },
            Request::ListJobs { ended_since: None, page: None },
            Request::ReadOutput { job: id(3), from: 7, max: 100 },
            Request::Tool { session: id(2), dir: "/w".into(), name: "Read".into(), input: "{\"file_path\":\"/w/a\"}".into() },
            Request::ProjectContext { dir: "/w".into() },
            Request::ListDir { path: "~".into() },
            Request::ReadFile { path: "~/notes.md".into(), max: 2 << 20 },
            Request::PutSecret { thread: id(2), value: Secret("hunter2".into()) },
            Request::DropSecrets { thread: id(2) },
            Request::PutFile { thread: id(2), name: "notes.txt".into(), data: ByteVec::from(b"hi".to_vec()) },
        ];
        for r in &requests {
            round(r.clone());
            round(ToPc::Call { call: id(4), request: r.clone() });
        }
        round(ToPc::Ack { calls: vec![id(1), id(2)] });
        round(ToPc::Ack { calls: vec![] });
        round(ToPc::Cancel { call: id(5) });
        round(ToPc::Watch { job: id(6), from: 99 });
        round(ToPc::Unwatch { job: id(6) });

        let statuses = vec![
            JobStatus::Running,
            JobStatus::Exited { code: -1, ended_at: 10 },
            JobStatus::Killed { signal: 9, ended_at: 11 },
            JobStatus::Lost { noticed_at: 12 },
            JobStatus::EndedUnknown { ended_at: 13 },
        ];
        for s in &statuses {
            round(s.clone());
        }
        let replies = vec![
            Reply::Pong,
            Reply::Status(MachineStatus { kapelle: "0.1.0".into(), os: "linux".into(), cpus: 8, lingering: true, gpus: vec!["RTX 4090".into()], waypipe: Some(true), screen: Some(true), screen_missing: vec!["spectacle".into()] }),
            Reply::JobStarted { job: id(7) },
            Reply::JobFinished { job: info(7, JobStatus::Exited { code: 0, ended_at: 20 }), tail: ByteVec::from(b"done\n".to_vec()) },
            Reply::Jobs { jobs: statuses.iter().map(|s| info(8, s.clone())).collect(), more: true },
            Reply::Jobs { jobs: vec![JobInfo { foreground: true, ..info(8, JobStatus::Running) }], more: false },
            Reply::Jobs { jobs: vec![JobInfo { cwd: Some("/work/sub".into()), ..info(8, JobStatus::Running) }], more: false },
            Reply::Output { from: 3, bytes: ByteVec::from(vec![1, 2, 3]), ended: true, size: Some(6) },
            Reply::Stopped,
            Reply::Tool(ToolOutput::text("hi")),
            Reply::Tool(ToolOutput { blocks: vec![Block::Text("a".into()), Block::Image { mime: "image/png".into(), data: ByteVec::from(vec![1, 2]) }], is_error: true, job: Some(id(5)), job_info: None }),
            Reply::Tool(ToolOutput { job: Some(id(7)), job_info: Some(Box::new(info(7, JobStatus::Running))), ..ToolOutput::text("started") }),
            Reply::ProjectContext { files: vec![InstructionFile { path: "/w/CLAUDE.md".into(), text: "be kind".into() }], status: MachineStatus { kapelle: "0.1.0".into(), os: "linux".into(), cpus: 2, lingering: false, gpus: vec![], waypipe: None, screen: None, screen_missing: vec![] } },
            Reply::Dir { path: "/home/u".into(), folders: vec!["a".into(), ".b".into()] },
            Reply::File { path: "/home/u/notes.md".into(), kind: FileKind::File, size: 3, bytes: ByteVec::from(b"hi\n".to_vec()) },
            Reply::File { path: "/w/gone".into(), kind: FileKind::Missing, size: 0, bytes: ByteVec::from(Vec::new()) },
            Reply::File { path: "/w".into(), kind: FileKind::Folder, size: 0, bytes: ByteVec::from(Vec::new()) },
            Reply::File { path: "/dev/zero".into(), kind: FileKind::Other, size: 0, bytes: ByteVec::from(Vec::new()) },
            Reply::SecretPath("/run/user/1000/kapelle/secrets/0190".into()),
            Reply::Done,
            Reply::FilePath("/home/u/.local/share/kapelle/attached/0190/notes.txt".into()),
        ];
        for r in &replies {
            round(r.clone());
            round(Outcome::Done(r.clone()));
        }
        round(Outcome::Failed { message: "no such folder".into() });
        round(Outcome::Expired);
        for o in [Outcome::Expired, Outcome::Done(Reply::Pong), Outcome::Failed { message: "x".into() }] {
            round(ToLaptop::Result { call: id(1), outcome: o });
        }
        round(ToLaptop::Output { job: id(2), from: 0, bytes: ByteVec::from(vec![0, 255]) });
        round(ToLaptop::JobEnded { job: info(3, JobStatus::Running) });
    }

    #[test]
    fn a_secret_travels_but_never_shows() {
        let call = ToPc::Call { call: id(4), request: Request::PutSecret { thread: id(2), value: Secret("hunter2".into()) } };
        let holds = |msg: &ToPc| encode(msg).windows(7).any(|w| w == b"hunter2");
        assert!(holds(&call));
        for shown in [format!("{call:?}"), format!("{call:#?}"), crate::machine::decode::describe(&call)] {
            assert!(!shown.contains("hunter2") && shown.contains("Secret(..)"), "{shown}");
        }
        // What a capture keeps of it: the call, without the value.
        let kept = call.without_secret().expect("a call with a secret has one to leave out");
        assert!(!holds(&kept));
        assert!(matches!(&kept, ToPc::Call { call, request: Request::PutSecret { thread, .. } } if *call == id(4) && *thread == id(2)), "{kept:?}");
        assert_eq!(ToPc::Call { call: id(4), request: Request::DropSecrets { thread: id(2) } }.without_secret(), None);
        assert_eq!(ToPc::Ack { calls: vec![id(4)] }.without_secret(), None);
        assert!(call_holds_secret(&call) && !call_holds_secret(&ToPc::Call { call: id(4), request: Request::Ping }));
    }

    fn call_holds_secret(msg: &ToPc) -> bool {
        matches!(msg, ToPc::Call { request, .. } if request.holds_secret())
    }

    #[test]
    fn ids_are_sixteen_bytes() {
        let machine = Id(uuid::Uuid::from_bytes([0xab; 16]));
        let bytes = encode(&Hello { machine, kapelle: "0.1.0".into(), protocol: 1 });
        let mut want = vec![0x50];
        want.extend([0xab; 16]);
        assert!(bytes.windows(want.len()).any(|w| w == want.as_slice()), "{bytes:02x?}");
    }

    #[test]
    fn output_is_bytes_not_text() {
        let msg = Reply::Output { from: 0, bytes: ByteVec::from(vec![0xff, 0x00, 0xfe]), ended: false, size: Some(3) };
        let bytes = encode(&msg);
        assert!(bytes.windows(4).any(|w| w == [0x43, 0xff, 0x00, 0xfe]), "{bytes:02x?}");
        round(msg);
    }

    #[derive(Encode, Decode, Debug)]
    struct JobInfoV2 {
        #[n(0)]
        #[cbor(with = "id_cbor")]
        id: JobId,
        #[n(1)]
        dir: String,
        #[n(2)]
        command: String,
        #[n(3)]
        label: String,
        #[n(4)]
        #[cbor(with = "id_opt")]
        thread: Option<Id>,
        #[n(5)]
        started_at: Ts,
        #[n(6)]
        status: JobStatus,
        #[n(7)]
        output_bytes: u64,
        #[n(8)]
        foreground: bool,
        #[n(10)]
        gpu: String,
    }

    #[test]
    fn newer_fields_are_skipped() {
        let v1 = info(1, JobStatus::Exited { code: 2, ended_at: 3 });
        let v2 = JobInfoV2 { id: v1.id, dir: v1.dir.clone(), command: v1.command.clone(), label: v1.label.clone(), thread: v1.thread, started_at: v1.started_at, status: v1.status.clone(), output_bytes: v1.output_bytes, foreground: false, gpu: "rtx".into() };
        let bytes = minicbor::to_vec(&v2).unwrap();
        assert_eq!(decode::<JobInfo>(&bytes).unwrap(), Decoded::Message(v1));
    }

    /// `JobInfo` and `Reply::Jobs` as plan 1's build sent them.
    #[derive(Encode, Decode, Debug)]
    struct JobInfoV1 {
        #[n(0)]
        #[cbor(with = "id_cbor")]
        id: JobId,
        #[n(1)]
        dir: String,
        #[n(2)]
        command: String,
        #[n(3)]
        label: String,
        #[n(4)]
        #[cbor(with = "id_opt")]
        thread: Option<Id>,
        #[n(5)]
        started_at: Ts,
        #[n(6)]
        status: JobStatus,
        #[n(7)]
        output_bytes: u64,
    }

    #[derive(Encode, Decode, Debug)]
    enum ReplyV1 {
        #[n(4)]
        Jobs {
            #[n(0)]
            jobs: Vec<JobInfoV1>,
        },
        #[n(5)]
        Output {
            #[n(0)]
            from: u64,
            #[n(1)]
            bytes: ByteVec,
            #[n(2)]
            ended: bool,
        },
    }

    #[test]
    fn fields_added_later_default_from_an_older_peer() {
        let v1 = JobInfoV1 { id: id(1), dir: "/w".into(), command: "make".into(), label: "build".into(), thread: None, started_at: 5, status: JobStatus::Running, output_bytes: 0 };
        let bytes = minicbor::to_vec(ReplyV1::Jobs { jobs: vec![v1] }).unwrap();
        let want = JobInfo { id: id(1), dir: "/w".into(), command: "make".into(), label: "build".into(), thread: None, started_at: 5, status: JobStatus::Running, output_bytes: 0, foreground: false, cwd: None };
        assert_eq!(decode::<Reply>(&bytes).unwrap(), Decoded::Message(Reply::Jobs { jobs: vec![want], more: false }));
        let bytes = minicbor::to_vec(ReplyV1::Output { from: 2, bytes: ByteVec::from(b"ab".to_vec()), ended: false }).unwrap();
        let sizeless = Reply::Output { from: 2, bytes: ByteVec::from(b"ab".to_vec()), ended: false, size: None };
        assert_eq!(decode::<Reply>(&bytes).unwrap(), Decoded::Message(sizeless.clone()));
        // And one with no size is written as an older peer writes it.
        assert_eq!(encode(&sizeless), bytes);
    }

    /// `JobInfo` as an older peer would send it, before an optional id at a later number existed.
    #[derive(Encode, Decode, Debug)]
    struct Before {
        #[n(0)]
        #[cbor(with = "id_cbor")]
        id: JobId,
        #[n(1)]
        label: String,
    }

    #[derive(Encode, Decode, Debug, PartialEq)]
    struct After {
        #[n(0)]
        #[cbor(with = "id_cbor")]
        id: JobId,
        #[n(1)]
        label: String,
        #[n(2)]
        #[cbor(with = "id_opt")]
        parent: Option<Id>,
    }

    #[test]
    fn an_optional_id_added_later_is_none_from_an_older_peer() {
        let bytes = minicbor::to_vec(Before { id: id(1), label: "build".into() }).unwrap();
        assert_eq!(decode::<After>(&bytes).unwrap(), Decoded::Message(After { id: id(1), label: "build".into(), parent: None }));
        // And a newer peer leaves it out when it has none, as an older one would.
        assert_eq!(encode(&After { id: id(1), label: "build".into(), parent: None }), bytes);
        round(After { id: id(1), label: "build".into(), parent: Some(id(2)) });
    }

    #[derive(Encode, Decode, Debug)]
    enum ToLaptopV2 {
        #[n(0)]
        Result {
            #[n(0)]
            #[cbor(with = "id_cbor")]
            call: CallId,
            #[n(1)]
            outcome: Outcome,
        },
        #[n(3)]
        ScreenChanged {
            #[n(0)]
            width: u32,
        },
    }

    #[test]
    fn newer_messages_are_skipped() {
        let bytes = minicbor::to_vec(ToLaptopV2::ScreenChanged { width: 100 }).unwrap();
        assert_eq!(decode::<ToLaptop>(&bytes).unwrap(), Decoded::Skipped);
        let known = minicbor::to_vec(ToLaptopV2::Result { call: id(1), outcome: Outcome::Expired }).unwrap();
        assert_eq!(decode::<ToLaptop>(&known).unwrap(), Decoded::Message(ToLaptop::Result { call: id(1), outcome: Outcome::Expired }));
    }

    #[test]
    fn the_id_of_a_call_or_result_this_build_does_not_know_is_found() {
        let call = id(4);
        assert_eq!(skipped_call(&encode(&ToPc::Call { call, request: Request::Ping })), Some(call));
        assert_eq!(skipped_call(&encode(&ToLaptop::Result { call, outcome: Outcome::Expired })), Some(call));
        assert_eq!(skipped_call(&encode(&ToPc::Cancel { call })), None);
        assert_eq!(skipped_call(&encode(&ToLaptop::JobEnded { job: info(3, JobStatus::Running) })), None);
    }

    /// A build that doesn't know requests 6 and up: all this test needs of it is `Ping`, so it declares only that.
    #[derive(Encode, Decode, Debug, PartialEq)]
    enum RequestV1 {
        #[n(0)]
        Ping,
    }

    #[test]
    fn a_tool_call_is_skipped_by_a_build_that_does_not_know_it() {
        let bytes = encode(&Request::Tool { session: id(1), dir: "/w".into(), name: "Read".into(), input: "{}".into() });
        assert_eq!(decode::<RequestV1>(&bytes).unwrap(), Decoded::Skipped);
        // Written by hand: variant 6 holding four fields.
        let mut by_hand = vec![0x82, 0x06, 0x84, 0x50];
        by_hand.extend([1; 16]);
        by_hand.extend([0x62, b'/', b'w', 0x64, b'R', b'e', b'a', b'd', 0x62, b'{', b'}']);
        assert_eq!(decode::<RequestV1>(&by_hand).unwrap(), Decoded::Skipped);
        assert_eq!(decode::<Request>(&by_hand).unwrap(), Decoded::Message(Request::Tool { session: id(1), dir: "/w".into(), name: "Read".into(), input: "{}".into() }));
    }

    /// `ToolOutput` as the build before `job_info` sent it.
    #[derive(Encode, Decode, Debug)]
    struct ToolOutputV1 {
        #[n(0)]
        blocks: Vec<Block>,
        #[n(1)]
        is_error: bool,
        #[n(2)]
        #[cbor(with = "id_opt")]
        job: Option<JobId>,
    }

    #[test]
    fn a_tool_output_without_job_info_has_none() {
        let bytes = minicbor::to_vec(ToolOutputV1 { blocks: vec![Block::Text("done".into())], is_error: false, job: Some(id(3)) }).unwrap();
        assert_eq!(decode::<ToolOutput>(&bytes).unwrap(), Decoded::Message(ToolOutput { job: Some(id(3)), ..ToolOutput::text("done") }));
        // And one without either is written as before.
        assert_eq!(encode(&ToolOutput::text("done")), minicbor::to_vec(ToolOutputV1 { blocks: vec![Block::Text("done".into())], is_error: false, job: None }).unwrap());
    }

    #[derive(Encode, Decode, Debug)]
    struct MachineStatusV1 {
        #[n(0)]
        kapelle: String,
        #[n(1)]
        os: String,
        #[n(2)]
        cpus: u32,
        #[n(3)]
        lingering: bool,
    }

    #[test]
    fn a_status_without_gpus_has_none() {
        let bytes = minicbor::to_vec(MachineStatusV1 { kapelle: "0.1.0".into(), os: "linux".into(), cpus: 4, lingering: true }).unwrap();
        assert_eq!(decode::<MachineStatus>(&bytes).unwrap(), Decoded::Message(MachineStatus { kapelle: "0.1.0".into(), os: "linux".into(), cpus: 4, lingering: true, gpus: vec![], waypipe: None, screen: None, screen_missing: vec![] }));
    }

    #[derive(Encode, Decode, Debug)]
    struct MachineStatusV2 {
        #[n(0)]
        kapelle: String,
        #[n(1)]
        os: String,
        #[n(2)]
        cpus: u32,
        #[n(3)]
        lingering: bool,
        #[n(4)]
        gpus: Vec<String>,
    }

    #[test]
    fn machine_status_without_waypipe_reads_as_none() {
        let older = MachineStatusV2 { kapelle: "0.5.1".into(), os: "linux".into(), cpus: 4, lingering: false, gpus: vec!["RTX 4090".into()] };
        let bytes = minicbor::to_vec(&older).unwrap();
        let status = MachineStatus { kapelle: "0.5.1".into(), os: "linux".into(), cpus: 4, lingering: false, gpus: vec!["RTX 4090".into()], waypipe: None, screen: None, screen_missing: vec![] };
        assert_eq!(decode::<MachineStatus>(&bytes).unwrap(), Decoded::Message(status));
        // And an older Kapelle reads one that says, without it.
        let newer = MachineStatus { kapelle: "0.5.2".into(), os: "linux".into(), cpus: 4, lingering: true, gpus: vec![], waypipe: Some(false), screen: None, screen_missing: vec![] };
        assert!(matches!(decode::<MachineStatusV2>(&encode(&newer)).unwrap(), Decoded::Message(MachineStatusV2 { lingering: true, .. })));
    }

    #[derive(Encode, Decode, Debug)]
    struct MachineStatusV3 {
        #[n(0)]
        kapelle: String,
        #[n(1)]
        os: String,
        #[n(2)]
        cpus: u32,
        #[n(3)]
        lingering: bool,
        #[n(4)]
        gpus: Vec<String>,
        #[n(5)]
        waypipe: Option<bool>,
    }

    #[test]
    fn machine_status_without_the_screen_reads_as_unknown() {
        let older = MachineStatusV3 { kapelle: "0.7.12".into(), os: "linux".into(), cpus: 4, lingering: true, gpus: vec![], waypipe: Some(true) };
        let status = MachineStatus { kapelle: "0.7.12".into(), os: "linux".into(), cpus: 4, lingering: true, gpus: vec![], waypipe: Some(true), screen: None, screen_missing: vec![] };
        assert_eq!(decode::<MachineStatus>(&minicbor::to_vec(&older).unwrap()).unwrap(), Decoded::Message(status.clone()));
        // An older Kapelle reads one that says, without it.
        let newer = MachineStatus { screen: Some(false), screen_missing: vec!["kwin_wayland".into()], ..status };
        assert!(matches!(decode::<MachineStatusV3>(&encode(&newer)).unwrap(), Decoded::Message(MachineStatusV3 { waypipe: Some(true), .. })));
    }

    #[test]
    fn hello_never_changes() {
        let bytes = encode(&Hello { machine: id(0x11), kapelle: "0.1.0".into(), protocol: 1 });
        let mut pinned = vec![0x83, 0x50];
        pinned.extend([0x11; 16]);
        pinned.extend([0x65, 0x30, 0x2e, 0x31, 0x2e, 0x30, 0x01]);
        assert_eq!(bytes, pinned, "{bytes:02x?}");
    }
}
