//! Glob and Grep as they run on the PC, on the crates ripgrep is made of. Claude Code 2.1.332 has no
//! tools of these names; the formats are those of the earlier versions' Glob and Grep. Like `rg`,
//! both skip hidden files and what `.gitignore` names (read even outside a git repository), and
//! Grep skips binary files (a NUL byte ends a file's search).

use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use globset::{Glob as GlobPattern, GlobMatcher};
use grep_regex::RegexMatcherBuilder;
use grep_searcher::{BinaryDetection, Searcher, SearcherBuilder, Sink, SinkContext, SinkFinish, SinkMatch};
use ignore::WalkBuilder;
use ignore::types::{Types, TypesBuilder};
use serde_json::Value;

use super::{Args, ToolContext, resolve};
use crate::remote::wire::ToolOutput;

const GLOB_CAP: usize = 100;
const TRUNCATED: &str = "(Results are truncated. Consider using a more specific path or pattern.)";

/// A glob as `rg --glob` takes it: without a `/` it matches a file's name at any depth, with one
/// it is matched against the path from the searched folder.
fn compile_glob(pattern: &str) -> Result<GlobMatcher, ToolOutput> {
    let anchored = pattern.strip_prefix('/');
    let pattern = match anchored {
        Some(rest) => rest.to_owned(),
        None if pattern.contains('/') => pattern.trim_start_matches("./").to_owned(),
        None => format!("**/{pattern}"),
    };
    GlobPattern::new(&pattern)
        .map(|g| g.compile_matcher())
        .map_err(|e| ToolOutput::error(format!("Invalid glob pattern: {e}")))
}

/// The folder (or the one file) a search starts in.
fn search_root(args: &Args, ctx: &ToolContext) -> Result<PathBuf, ToolOutput> {
    let root = match args.get("path") {
        None => ctx.dir.to_owned(),
        Some(Value::String(s)) if s.is_empty() => ctx.dir.to_owned(),
        Some(Value::String(s)) => resolve(ctx.dir, s),
        Some(other) => return Err(args.wrong_type("path", "string", other)),
    };
    if !root.exists() {
        return Err(ToolOutput::error(format!("Path does not exist: {}", root.display())));
    }
    Ok(root)
}

struct Found {
    path: PathBuf,
    mtime: SystemTime,
}

/// The files under `root` (just `root` if it is a file), in path order, that `keep` accepts, given
/// the path from `root`. Hidden and ignored files are left out.
fn walk(root: &Path, keep: &mut dyn FnMut(&Path) -> bool) -> impl Iterator<Item = Found> {
    let mut builder = WalkBuilder::new(root);
    builder.hidden(true).require_git(false).sort_by_file_path(|a, b| a.cmp(b));
    let single = root.is_file();
    builder.build().filter_map(|e| e.ok()).filter_map(move |entry| {
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            return None;
        }
        let rel = entry.path().strip_prefix(root).unwrap_or(entry.path());
        if !single && !keep(rel) {
            return None;
        }
        let mtime = entry.metadata().ok()?.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        Some(Found { path: entry.into_path(), mtime })
    })
}

pub(super) fn glob(input: &Value, ctx: &ToolContext) -> Result<ToolOutput, ToolOutput> {
    let args = Args::new("Glob", input, &["pattern", "path"])?;
    let matcher = compile_glob(args.string("pattern")?)?;
    let root = search_root(&args, ctx)?;
    if !root.is_dir() {
        return Err(ToolOutput::error(format!("Path is not a directory: {}", root.display())));
    }
    // Newest first needs every match before the first can be named, so the walk can't stop at the
    // cap; only the list is cut.
    let mut files: Vec<Found> = walk(&root, &mut |rel| matcher.is_match(rel)).collect();
    if files.is_empty() {
        return Ok(ToolOutput::text("No files found"));
    }
    newest_first(&mut files);
    let truncated = files.len() > GLOB_CAP;
    files.truncate(GLOB_CAP);
    let mut text = lines_of(&files);
    if truncated {
        text.push('\n');
        text.push_str(TRUNCATED);
    }
    Ok(ToolOutput::text(text))
}

fn newest_first(files: &mut [Found]) {
    // Stable: files of one time stay in path order.
    files.sort_by(|a, b| b.mtime.cmp(&a.mtime));
}

fn lines_of(files: &[Found]) -> String {
    files.iter().map(|f| f.path.display().to_string()).collect::<Vec<_>>().join("\n")
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Content,
    Files,
    Count,
}

pub(super) fn grep(input: &Value, ctx: &ToolContext) -> Result<ToolOutput, ToolOutput> {
    let args = Args::new(
        "Grep",
        input,
        &["pattern", "path", "glob", "output_mode", "-B", "-A", "-C", "-n", "-i", "type", "head_limit", "offset", "multiline"],
    )?;
    let pattern = args.string("pattern")?;
    let mode = match args.get("output_mode") {
        None => Mode::Files,
        Some(Value::String(s)) => match s.as_str() {
            "content" => Mode::Content,
            "files_with_matches" => Mode::Files,
            "count" => Mode::Count,
            other => {
                return Err(args.invalid(format!(
                    "The parameter `output_mode` must be one of \"content\", \"files_with_matches\", \"count\", not \"{other}\""
                )));
            }
        },
        Some(other) => return Err(args.wrong_type("output_mode", "string", other)),
    };
    let multiline = args.opt_bool("multiline")?.unwrap_or(false);
    let numbers = args.opt_bool("-n")?.unwrap_or(true);
    let (before, after) = match args.opt_int("-C", 0)? {
        Some(c) => (c, c),
        None => (0, 0),
    };
    let before = args.opt_int("-B", 0)?.unwrap_or(before) as usize;
    let after = args.opt_int("-A", 0)?.unwrap_or(after) as usize;
    let (before, after) = if mode == Mode::Content { (before, after) } else { (0, 0) };
    let limit = args.opt_int("head_limit", 0)?.unwrap_or(0) as usize;
    let offset = args.opt_int("offset", 0)?.unwrap_or(0) as usize;
    let glob = match args.get("glob") {
        None => None,
        Some(Value::String(s)) => Some(compile_glob(s)?),
        Some(other) => return Err(args.wrong_type("glob", "string", other)),
    };
    let types = match args.get("type") {
        None => None,
        Some(Value::String(name)) => Some(file_type(name)?),
        Some(other) => return Err(args.wrong_type("type", "string", other)),
    };
    let root = search_root(&args, ctx)?;

    let matcher = RegexMatcherBuilder::new()
        .case_insensitive(args.opt_bool("-i")?.unwrap_or(false))
        .multi_line(multiline)
        .dot_matches_new_line(multiline)
        .build(pattern)
        .map_err(|e| ToolOutput::error(format!("Invalid regex pattern: {e}")))?;
    let mut searcher = SearcherBuilder::new()
        .binary_detection(BinaryDetection::quit(0))
        .line_number(true)
        .multi_line(multiline)
        .before_context(before)
        .after_context(after)
        .build();

    let mut keep = |rel: &Path| {
        glob.as_ref().is_none_or(|g| g.is_match(rel)) && types.as_ref().is_none_or(|t| !t.matched(rel, false).is_ignore())
    };
    // Where the results can stop: in path order (content and count) once offset + head_limit
    // entries are in hand; for files, newest first needs every match, so they all are searched.
    let want = if limit == 0 { usize::MAX } else { offset.saturating_add(limit) };

    match mode {
        Mode::Files => {
            let mut hits = Vec::new();
            for f in walk(&root, &mut keep) {
                let mut sink = Collect { mode, ..Collect::new(&f.path, numbers, before > 0 || after > 0, usize::MAX) };
                let _ = searcher.search_path(&matcher, &f.path, &mut sink);
                if sink.matches > 0 {
                    hits.push(f);
                }
            }
            newest_first(&mut hits);
            let shown: Vec<Found> = hits.into_iter().skip(offset).take(if limit == 0 { usize::MAX } else { limit }).collect();
            if shown.is_empty() {
                return Ok(ToolOutput::text("No files found"));
            }
            Ok(ToolOutput::text(format!("Found {} files\n{}", shown.len(), lines_of(&shown))))
        }
        Mode::Count => {
            let mut entries: Vec<(PathBuf, u64)> = Vec::new();
            for f in walk(&root, &mut keep) {
                let mut sink = Collect { mode, ..Collect::new(&f.path, numbers, false, usize::MAX) };
                let _ = searcher.search_path(&matcher, &f.path, &mut sink);
                if sink.matches > 0 {
                    entries.push((f.path, sink.matches));
                    if entries.len() >= want {
                        break;
                    }
                }
            }
            let shown: Vec<_> = entries.into_iter().skip(offset).collect();
            if shown.is_empty() {
                return Ok(ToolOutput::text("No matches found"));
            }
            let total: u64 = shown.iter().map(|(_, n)| n).sum();
            let rows: Vec<String> = shown.iter().map(|(p, n)| format!("{}:{n}", p.display())).collect();
            Ok(ToolOutput::text(format!("{}\n\nFound {total} total occurrences across {} files.", rows.join("\n"), shown.len())))
        }
        Mode::Content => {
            let mut out: Vec<String> = Vec::new();
            let context = before > 0 || after > 0;
            for f in walk(&root, &mut keep) {
                let mut sink = Collect { out: std::mem::take(&mut out), ..Collect::new(&f.path, numbers, context, want) };
                let _ = searcher.search_path(&matcher, &f.path, &mut sink);
                out = sink.out;
                if out.len() >= want {
                    break;
                }
            }
            let shown: Vec<String> = out.into_iter().skip(offset).take(if limit == 0 { usize::MAX } else { limit }).collect();
            if shown.is_empty() {
                return Ok(ToolOutput::text("No matches found"));
            }
            Ok(ToolOutput::text(shown.join("\n")))
        }
    }
}

fn file_type(name: &str) -> Result<Types, ToolOutput> {
    let mut b = TypesBuilder::new();
    b.add_defaults();
    // `select` only checks the name when the set is built.
    b.select(name);
    b.build().map_err(|_| ToolOutput::error(format!("Unknown file type: {name}")))
}

/// What a search of one file collects: the output lines (content mode) and how many lines matched.
struct Collect {
    mode: Mode,
    path: String,
    numbers: bool,
    context: bool,
    /// Stop once `out` holds this many lines.
    need: usize,
    out: Vec<String>,
    matches: u64,
    started: bool,
}

impl Collect {
    fn new(path: &Path, numbers: bool, context: bool, need: usize) -> Collect {
        Collect { mode: Mode::Content, path: path.display().to_string(), numbers, context, need, out: Vec::new(), matches: 0, started: false }
    }

    fn rows(&mut self, bytes: &[u8], first_line: Option<u64>, sep: char) {
        if !self.started {
            self.started = true;
            // Groups of context are told apart by `--`, between files too.
            if self.context && !self.out.is_empty() && self.out.last().is_some_and(|l| l != "--") {
                self.out.push("--".into());
            }
        }
        let bytes = bytes.strip_suffix(b"\n").unwrap_or(bytes);
        for (i, line) in bytes.split(|b| *b == b'\n').enumerate() {
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            let text = String::from_utf8_lossy(line);
            match (self.numbers, first_line) {
                (true, Some(n)) => self.out.push(format!("{}{sep}{}{sep}{text}", self.path, n + i as u64)),
                _ => self.out.push(format!("{}{sep}{text}", self.path)),
            }
        }
    }
}

impl Sink for Collect {
    type Error = io::Error;

    fn matched(&mut self, _: &Searcher, m: &SinkMatch<'_>) -> Result<bool, io::Error> {
        match self.mode {
            Mode::Files => {
                self.matches += 1;
                Ok(false)
            }
            Mode::Count => {
                self.matches += m.bytes().split(|b| *b == b'\n').filter(|l| !l.is_empty()).count().max(1) as u64;
                Ok(true)
            }
            Mode::Content => {
                self.matches += 1;
                self.rows(m.bytes(), m.line_number(), ':');
                Ok(self.out.len() < self.need)
            }
        }
    }

    fn context(&mut self, _: &Searcher, c: &SinkContext<'_>) -> Result<bool, io::Error> {
        self.rows(c.bytes(), c.line_number(), '-');
        Ok(self.out.len() < self.need)
    }

    fn context_break(&mut self, _: &Searcher) -> Result<bool, io::Error> {
        self.out.push("--".into());
        Ok(self.out.len() < self.need)
    }

    fn finish(&mut self, _: &Searcher, _: &SinkFinish) -> Result<(), io::Error> {
        Ok(())
    }
}
