//! The jobs a machine runs: what is known of one, here and there. The service on the machine keeps
//! each as a row of its database and sends it in its messages, so they are written as the
//! messages are (`wire`): numbered fields, never reused.

use minicbor::{Decode, Encode};

use crate::machine::wire::{id_cbor, id_opt};
use crate::model::{Id, Ts};

pub type JobId = Id;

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
    /// The computer whose agent started it, by its machine id; `None`: a PC older than this, which
    /// doesn't say.
    #[n(10)]
    #[cbor(with = "id_opt")]
    pub by: Option<Id>,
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
