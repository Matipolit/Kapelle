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
/// How long the PC's service remembers a call it has seen, so one sent again isn't run again: from
/// its result, or from its arrival if it has none. Longer than results are kept.
pub const CALL_ID_DAYS: u32 = 30;

/// Whether `program` is an executable file in one of `PATH`'s folders.
pub fn on_path(program: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let Some(path) = std::env::var_os("PATH") else { return false };
    std::env::split_paths(&path).filter(|dir| !dir.as_os_str().is_empty()).any(|dir| {
        std::fs::metadata(dir.join(program)).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    })
}
