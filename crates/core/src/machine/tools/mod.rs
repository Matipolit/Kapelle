//! The tools as they run on the PC: Read, Edit, Write, Glob and Grep, and Bash with the job tools,
//! copying Claude Code 2.1.332's own (`tests/corpus/claude-2.1.332/` is the authority; NOTES.md,
//! "Claude Code's file and shell tools (2.1.332)", says what it shows); and what the laptop asks of
//! a project (`context`). Plain functions over the file system: the service runs them off its task.

pub mod bash;
pub mod context;
mod edit;
mod read;
pub mod screen_input;
pub mod screenshot;
mod search;

use std::collections::HashMap;
use std::fs::{self, Metadata};
use std::hash::Hasher;
use std::io::{self, Read as _, Write as _};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

use serde_json::{Map, Value};

use crate::model::Id;
use crate::machine::output::ToolOutput;

/// Where and for whom a tool call runs.
pub struct ToolContext<'a> {
    pub session: Id,
    /// The project's folder: relative paths start here.
    pub dir: &'a Path,
    pub records: &'a ReadRecords,
}

/// Claude Code's words for a tool it doesn't have: how a machine answers one newer than itself.
pub fn no_such_tool(name: &str) -> String {
    format!("<tool_use_error>Error: No such tool available: {name}</tool_use_error>")
}

/// Runs a file tool; `None` if `name` isn't one.
pub fn run_file_tool(name: &str, input: &Value, ctx: &ToolContext) -> Option<ToolOutput> {
    let run: fn(&Value, &ToolContext) -> Result<ToolOutput, ToolOutput> = match name {
        "Read" => read::read,
        "Edit" => edit::edit,
        "Write" => edit::write,
        "Glob" => search::glob,
        "Grep" => search::grep,
        _ => return None,
    };
    Some(run(input, ctx).unwrap_or_else(|out| out))
}

/// `given` as a path on this machine: `~` and `~/…` in the home folder, a relative path in `dir`,
/// `.` and `..` folded without looking at the disk (symlinks are left alone).
pub fn resolve(dir: &Path, given: &str) -> PathBuf {
    resolve_with_home(dir, given, None)
}

/// As `resolve`, with `home` as the home folder; `None`: this process's.
pub fn resolve_with_home(dir: &Path, given: &str, home: Option<&Path>) -> PathBuf {
    let home = || home.map(Path::to_path_buf).or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from("/"));
    let joined = if given == "~" {
        home()
    } else if let Some(rest) = given.strip_prefix("~/") {
        home().join(rest)
    } else {
        dir.join(given)
    };
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if out.parent().is_some() {
                    out.pop();
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// A file as a session last saw it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStamp {
    mtime_ns: i128,
    len: u64,
    hash: u64,
}

impl FileStamp {
    /// `bytes` is the file's whole content, `meta` its metadata when they were read.
    pub fn new(meta: &Metadata, bytes: &[u8]) -> FileStamp {
        let mut h = ContentHash::default();
        h.write(bytes);
        FileStamp::from_parts(meta, h)
    }

    fn from_parts(meta: &Metadata, hash: ContentHash) -> FileStamp {
        FileStamp { mtime_ns: meta.mtime() as i128 * 1_000_000_000 + meta.mtime_nsec() as i128, len: meta.len(), hash: hash.0.finish() }
    }

    /// A new time or length alone isn't a change: Claude Code compares the content then (a file
    /// only touched counts as unchanged).
    fn changed_since(&self, then: &FileStamp) -> bool {
        (self.mtime_ns != then.mtime_ns || self.len != then.len) && self.hash != then.hash
    }
}

/// The hash of a file's content, fed in pieces.
#[derive(Default)]
struct ContentHash(std::hash::DefaultHasher);

impl ContentHash {
    fn write(&mut self, bytes: &[u8]) {
        self.0.write(bytes);
    }
}

/// What a session knows of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Freshness {
    /// The session hasn't read or written it.
    NotRead,
    /// As the session last read or wrote it.
    Current,
    /// Changed on disk since.
    Changed,
}

/// The files each session has read or written, as they were then. Claude Code 2.1.332 doesn't
/// require a read before Edit or Write; the records decide what the corpus shows they decide: a
/// Write over a file changed since the session saw it is refused, and Edit says whether the file is
/// current in the session's context.
#[derive(Default)]
pub struct ReadRecords {
    seen: Mutex<HashMap<(Id, PathBuf), FileStamp>>,
}

impl ReadRecords {
    pub fn seen(&self, session: Id, path: &Path, stamp: FileStamp) {
        self.lock().insert((session, key(path)), stamp);
    }

    /// `now` is the file as it is on disk.
    pub fn check(&self, session: Id, path: &Path, now: &FileStamp) -> Freshness {
        match self.lock().get(&(session, key(path))) {
            None => Freshness::NotRead,
            Some(then) if now.changed_since(then) => Freshness::Changed,
            Some(_) => Freshness::Current,
        }
    }

    pub fn forget_session(&self, session: Id) {
        self.lock().retain(|(s, _), _| *s != session);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<(Id, PathBuf), FileStamp>> {
        self.seen.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A file's metadata (taken first) and content, from one open.
fn read_whole(path: &Path) -> io::Result<(Metadata, Vec<u8>)> {
    let mut file = fs::File::open(path)?;
    let meta = file.metadata()?;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.read_to_end(&mut bytes)?;
    Ok((meta, bytes))
}

/// Records are kept by the file's real path, so a relative path, an absolute one and a symlink are
/// one file.
fn key(path: &Path) -> PathBuf {
    fs::canonicalize(path).or_else(|_| link_target(path)).unwrap_or_else(|_| path.to_owned())
}

/// The file a write to `path` lands in: `path` itself, or the end of its chain of symlinks, which
/// may not exist yet (a link to a file still to be made stays a link).
fn link_target(path: &Path) -> io::Result<PathBuf> {
    let mut at = path.to_owned();
    for _ in 0..40 {
        match fs::symlink_metadata(&at) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let to = fs::read_link(&at)?;
                at = at.parent().unwrap_or(Path::new("/")).join(to);
            }
            Ok(_) => return Ok(at),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(at),
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::from_raw_os_error(libc::ELOOP))
}

/// Replaces the file at `path` (through symlinks) with `bytes` by a rename, so a reader sees the
/// old file or the new one, never half; the file keeps its mode, owner and group. Missing parent
/// folders are made. A file this user may not write is refused (a rename needs only the folder's
/// permission). Where the new file can't be made beside it or given the old one's owner, it is
/// written in place.
pub(crate) fn write_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let target = link_target(path)?;
    let parent = target.parent().unwrap_or(Path::new("/"));
    fs::create_dir_all(parent)?;
    let old = fs::metadata(&target).ok();
    if old.is_some() && !writable(&target) {
        return Err(io::Error::from_raw_os_error(libc::EACCES));
    }
    let mode = old.as_ref().map(|m| m.permissions().mode() & 0o7777);
    let name = target.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
    let tmp = parent.join(format!(".{name}.{}.kapelle", &Id::new().0.simple().to_string()[..8]));
    let file = fs::File::options().write(true).create_new(true).mode(mode.unwrap_or(0o666)).open(&tmp);
    let mut file = match file {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(libc::ENAMETOOLONG) => {
            return write_in_place(&target, bytes);
        }
        Err(e) => return Err(e),
    };
    // Ok(false): the new file can't have the old one's owner.
    let renamed = (|| {
        if let Some(old) = &old
            && std::os::unix::fs::fchown(&file, Some(old.uid()), Some(old.gid())).is_err()
        {
            return Ok(false);
        }
        file.write_all(bytes)?;
        if let Some(mode) = mode {
            // After the chown, which may clear set-id bits.
            file.set_permissions(fs::Permissions::from_mode(mode))?;
        }
        file.sync_all()?;
        fs::rename(&tmp, &target).map(|()| true)
    })();
    match renamed {
        Ok(true) => Ok(()),
        Ok(false) => {
            let _ = fs::remove_file(&tmp);
            write_in_place(&target, bytes)
        }
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

fn writable(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return false };
    // SAFETY: `c` is a NUL-terminated path that lives through the call.
    unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
}

/// Writes over the file without replacing it: the new content first, then the length cut to it, so
/// a failure part way (a full disk) leaves the new text over the old, never the old text cut short.
fn write_in_place(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = fs::File::options().write(true).create(true).truncate(false).mode(0o666).open(path)?;
    file.write_all(bytes)?;
    file.set_len(bytes.len() as u64)?;
    file.sync_all()
}

/// A pipe or a device would block the tool for good; only regular files (and missing ones) pass.
fn irregular(path: &Path, verb: &str) -> Result<(), ToolOutput> {
    match fs::metadata(path) {
        Ok(meta) if !meta.is_file() && !meta.is_dir() => {
            Err(ToolOutput::error(format!("This tool can only {verb} regular files; '{}' is not one.", path.display())))
        }
        _ => Ok(()),
    }
}

/// An I/O error as Claude Code (Node) words it: `EACCES: permission denied, open '/x'`.
fn fs_error(e: &io::Error, syscall: &str, path: &Path) -> String {
    let what = match e.raw_os_error() {
        Some(libc::ENOENT) => "ENOENT: no such file or directory",
        Some(libc::EACCES) => "EACCES: permission denied",
        Some(libc::EPERM) => "EPERM: operation not permitted",
        Some(libc::EISDIR) => "EISDIR: illegal operation on a directory",
        Some(libc::ENOTDIR) => "ENOTDIR: not a directory",
        Some(libc::EROFS) => "EROFS: read-only file system",
        Some(libc::ENOSPC) => "ENOSPC: no space left on device",
        Some(libc::ENAMETOOLONG) => "ENAMETOOLONG: name too long",
        Some(libc::ELOOP) => "ELOOP: too many symbolic links encountered",
        _ => return format!("{e}, {syscall} '{}'", path.display()),
    };
    format!("{what}, {syscall} '{}'", path.display())
}

fn tool_use_error(text: &str) -> ToolOutput {
    ToolOutput::error(format!("<tool_use_error>{text}</tool_use_error>"))
}

fn missing_file(ctx: &ToolContext) -> String {
    format!("File does not exist. Note: your current working directory is {}.", ctx.dir.display())
}

/// A call's input, checked against the tool's schema as Claude Code words its complaints.
struct Args<'a> {
    tool: &'static str,
    map: Option<&'a Map<String, Value>>,
}

impl<'a> Args<'a> {
    fn new(tool: &'static str, input: &'a Value, known: &[&str]) -> Result<Args<'a>, ToolOutput> {
        let args = Args { tool, map: input.as_object() };
        if let Some(extra) = args.map.into_iter().flat_map(|m| m.keys()).find(|k| !known.contains(&k.as_str())) {
            return Err(args.invalid(format!("An unexpected parameter `{extra}` was provided")));
        }
        Ok(args)
    }

    fn get(&self, key: &str) -> Option<&'a Value> {
        self.map.and_then(|m| m.get(key)).filter(|v| !v.is_null())
    }

    fn string(&self, key: &str) -> Result<&'a str, ToolOutput> {
        match self.get(key) {
            None => Err(self.invalid(format!("The required parameter `{key}` is missing"))),
            Some(Value::String(s)) => Ok(s),
            Some(other) => Err(self.wrong_type(key, "string", other)),
        }
    }

    fn opt_string(&self, key: &str) -> Result<Option<&'a str>, ToolOutput> {
        match self.get(key) {
            None => Ok(None),
            Some(Value::String(s)) => Ok(Some(s)),
            Some(other) => Err(self.wrong_type(key, "string", other)),
        }
    }

    fn opt_number(&self, key: &str) -> Result<Option<f64>, ToolOutput> {
        match self.get(key) {
            None => Ok(None),
            Some(Value::Number(n)) => Ok(n.as_f64()),
            Some(other) => Err(self.wrong_type(key, "number", other)),
        }
    }

    fn opt_bool(&self, key: &str) -> Result<Option<bool>, ToolOutput> {
        match self.get(key) {
            None => Ok(None),
            Some(Value::Bool(b)) => Ok(Some(*b)),
            Some(other) => Err(self.wrong_type(key, "boolean", other)),
        }
    }

    fn opt_int(&self, key: &str, min: u64) -> Result<Option<u64>, ToolOutput> {
        let Some(v) = self.get(key) else { return Ok(None) };
        let n = v.as_u64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0 && *f >= 0.0 && *f < 9e15).map(|f| f as u64));
        match n {
            Some(n) if n >= min => Ok(Some(n)),
            Some(_) => Err(self.invalid(format!("The parameter `{key}` must be at least {min}"))),
            None if v.as_f64().is_some_and(|f| f.fract() == 0.0) => Err(self.invalid(format!("The parameter `{key}` must be at least {min}"))),
            None => Err(self.wrong_type(key, "integer", v)),
        }
    }

    fn wrong_type(&self, key: &str, want: &str, got: &Value) -> ToolOutput {
        let got = match got {
            Value::Null => "null",
            Value::Bool(_) => "boolean",
            Value::Number(_) => "number",
            Value::String(_) => "string",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
        };
        self.invalid(format!("The parameter `{key}` type is expected as `{want}` but provided as `{got}`"))
    }

    fn invalid(&self, issue: String) -> ToolOutput {
        tool_use_error(&format!("InputValidationError: {} failed due to the following issue:\n{issue}", self.tool))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_place_writes_over_the_same_file() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("f.txt");
        fs::write(&f, "a longer old text\n").unwrap();
        let inode = fs::metadata(&f).unwrap().ino();
        write_in_place(&f, b"short\n").unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "short\n");
        write_in_place(&f, b"now longer than before\n").unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "now longer than before\n");
        assert_eq!(fs::metadata(&f).unwrap().ino(), inode);
    }

    #[test]
    fn hash_is_the_same_in_pieces() {
        let mut whole = ContentHash::default();
        whole.write(b"alpha\nbeta\ngamma");
        let mut pieces = ContentHash::default();
        for p in [&b"alpha\n"[..], b"be", b"ta\n", b"", b"gamma"] {
            pieces.write(p);
        }
        assert_eq!(whole.0.finish(), pieces.0.finish());
    }
}
