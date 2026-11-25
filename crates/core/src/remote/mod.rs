//! The link between Kapelle and a Kapelle service on another machine: frames
//! on a byte stream and the messages that travel in them.

pub mod decode;
pub mod frame;
pub mod link;
pub mod relay;
pub mod server;
pub mod wire;

/// The version of the protocol this build speaks. Fields and variants are only ever added.
pub const PROTOCOL_VERSION: u32 = 1;
/// The most a frame may carry, so a broken peer can't make the other side allocate without end.
pub const MAX_FRAME: usize = 16 * 1024 * 1024;
/// The most job output that travels in one message.
pub const OUTPUT_PIECE: usize = 64 * 1024;
/// The most one read of job output returns.
pub const MAX_READ: usize = 1024 * 1024;
