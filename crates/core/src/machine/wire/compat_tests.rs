//! What an older or a newer Kapelle sends, written as it declares it: fields and variants added
//! since read as their defaults, and ones this build doesn't know are skipped.

use minicbor::bytes::ByteVec;
use minicbor::{Decode, Encode};

use super::tests::{id, info, round};
use super::*;
use crate::machine::job::{JobId, JobInfo, JobStatus};
use crate::machine::status::MachineStatus;
use crate::machine::output::{Block, ToolOutput};
use crate::model::{Id, Ts};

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
    #[n(11)]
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
    let want = JobInfo { id: id(1), dir: "/w".into(), command: "make".into(), label: "build".into(), thread: None, started_at: 5, status: JobStatus::Running, output_bytes: 0, foreground: false, cwd: None, by: None };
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
