//! What a tool call on a machine gives back: the tools return it, the service there keeps it with
//! the call's result, and it travels in `Reply::Tool`, so it is written as the messages are
//! (`wire`): numbered fields, never reused.

use minicbor::bytes::ByteVec;
use minicbor::{Decode, Encode};

use crate::machine::job::{JobId, JobInfo};
use crate::machine::wire::id_opt;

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
