//! Glob and Grep as they run on the PC, on the crates ripgrep is made of. Claude Code 2.1.332 has no
//! tools of these names; the formats are those of the earlier versions' Glob and Grep. Like `rg`,
//! both skip hidden files and what `.gitignore` names (read even outside a git repository), and
//! Grep skips binary files (a NUL byte ends a file's search).

use std::cell::Cell;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use globset::{GlobBuilder, GlobMatcher};
use grep_matcher::Matcher as _;
use grep_regex::{RegexMatcher, RegexMatcherBuilder};
use grep_searcher::{BinaryDetection, Searcher, SearcherBuilder, Sink, SinkContext, SinkFinish, SinkMatch};
use ignore::WalkBuilder;
use ignore::types::{Types, TypesBuilder};
use serde_json::Value;

use super::{Args, ToolContext, resolve};
use crate::machine::output::ToolOutput;

const GLOB_CAP: usize = 100;
/// Claude Code's Grep ran `rg --max-columns 500`: a longer line is replaced by a note.
const MAX_COLUMNS: usize = 500;
/// The most a content-mode result holds, in bytes.
const MAX_OUTPUT: usize = 100_000;
const GREP_TRUNCATED: &str = "(Results are truncated. Use head_limit or a narrower pattern.)";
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
    // `*` stays inside one folder; only `**` crosses `/`.
    GlobBuilder::new(&pattern)
        .literal_separator(true)
        .build()
        .map(|g| g.compile_matcher())
        .map_err(|e| ToolOutput::error(format!("Invalid glob pattern: {e}")))
}

/// Grep's `glob`: patterns split on whitespace and on commas outside braces; `!pattern` excludes.
/// A file passes if it matches some positive pattern (or there are none) and no negated one.
struct GlobFilter {
    include: Vec<GlobMatcher>,
    exclude: Vec<GlobMatcher>,
}

impl GlobFilter {
    fn parse(spec: &str) -> Result<GlobFilter, ToolOutput> {
        let mut f = GlobFilter { include: Vec::new(), exclude: Vec::new() };
        for word in spec.split_whitespace() {
            let mut depth = 0i32;
            let mut start = 0;
            let mut parts = Vec::new();
            for (i, c) in word.char_indices() {
                match c {
                    '{' => depth += 1,
                    '}' => depth -= 1,
                    ',' if depth <= 0 => {
                        parts.push(&word[start..i]);
                        start = i + 1;
                    }
                    _ => {}
                }
            }
            parts.push(&word[start..]);
            for part in parts.into_iter().filter(|p| !p.is_empty()) {
                match part.strip_prefix('!') {
                    Some(neg) => f.exclude.push(compile_glob(neg)?),
                    None => f.include.push(compile_glob(part)?),
                }
            }
        }
        Ok(f)
    }

    fn is_match(&self, rel: &Path) -> bool {
        (self.include.is_empty() || self.include.iter().any(|g| g.is_match(rel))) && !self.exclude.iter().any(|g| g.is_match(rel))
    }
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

/// The files under `root` (just `root` if it is a file), in path order, that `keep` accepts, given
/// the path from `root`. Hidden and ignored files are left out.
/// Entries that can't be read are logged and counted in `unreadable`.
fn walk<'a>(root: &'a Path, keep: &'a mut dyn FnMut(&Path) -> bool, unreadable: &'a Cell<usize>) -> impl Iterator<Item = PathBuf> + 'a {
    let mut builder = WalkBuilder::new(root);
    builder.hidden(true).require_git(false).sort_by_file_path(|a, b| a.cmp(b));
    let single = root.is_file();
    let bad = move |what: &dyn std::fmt::Display| {
        log::debug!("search: {what}");
        unreadable.set(unreadable.get() + 1);
    };
    let entries = builder.build().filter_map(move |e| match e {
        Ok(e) => Some(e),
        Err(err) => {
            bad(&err);
            None
        }
    });
    entries.filter_map(move |entry| {
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            return None;
        }
        let rel = entry.path().strip_prefix(root).unwrap_or(entry.path());
        if !single && !keep(rel) {
            return None;
        }
        Some(entry.into_path())
    })
}

/// A result with the note on files that couldn't be read, if any.
fn finish(mut text: String, unreadable: &Cell<usize>) -> ToolOutput {
    let n = unreadable.get();
    if n > 0 {
        text.push_str(&format!("\n({n} {} couldn't be read.)", plural(n as u64, "file", "files")));
    }
    ToolOutput::text(text)
}

fn plural(n: u64, one: &'static str, many: &'static str) -> &'static str {
    if n == 1 { one } else { many }
}

/// An absolute pattern becomes one relative to the folder searched: under `root` it is `root`'s;
/// otherwise its own leading folder without wildcards becomes the root.
fn absolute_pattern(pattern: &str, root: PathBuf) -> (String, PathBuf) {
    if !pattern.starts_with('/') {
        return (pattern.to_owned(), root);
    }
    if let Ok(rel) = Path::new(pattern).strip_prefix(&root) {
        return (anchored(&rel.to_string_lossy()), root);
    }
    let mut dir = PathBuf::from("/");
    let mut rest: Vec<String> = Vec::new();
    for part in pattern.split('/').filter(|p| !p.is_empty()) {
        if !rest.is_empty() || part.contains(['*', '?', '[', '{']) {
            rest.push(part.to_owned());
        } else {
            dir.push(part);
        }
    }
    if rest.is_empty() {
        // No wildcard at all: the file itself, in its folder.
        if let Some(name) = dir.file_name().map(|n| n.to_string_lossy().into_owned()) {
            dir.pop();
            rest.push(name);
        }
    }
    (anchored(&rest.join("/")), dir)
}

/// `compile_glob` matches a pattern without a `/` at any depth; a leading `./` pins it to the root.
fn anchored(rel: &str) -> String {
    if rel.contains('/') { rel.to_owned() } else { format!("./{rel}") }
}

pub(super) fn glob(input: &Value, ctx: &ToolContext) -> Result<ToolOutput, ToolOutput> {
    let args = Args::new("Glob", input, &["pattern", "path"])?;
    let (pattern, root) = absolute_pattern(args.string("pattern")?, search_root(&args, ctx)?);
    let matcher = compile_glob(&pattern)?;
    if !root.exists() {
        return Err(ToolOutput::error(format!("Path does not exist: {}", root.display())));
    }
    if !root.is_dir() {
        return Err(ToolOutput::error(format!("Path is not a directory: {}", root.display())));
    }
    let unreadable = Cell::new(0);
    // Newest first needs every match before the first can be named, so the walk can't stop at the
    // cap; only the list is cut.
    let mut files = newest_first(walk(&root, &mut |rel| matcher.is_match(rel), &unreadable).collect(), &unreadable);
    if files.is_empty() {
        return Ok(finish("No files found".into(), &unreadable));
    }
    let truncated = files.len() > GLOB_CAP;
    files.truncate(GLOB_CAP);
    let mut text = lines_of(&files);
    if truncated {
        text.push('\n');
        text.push_str(TRUNCATED);
    }
    Ok(finish(text, &unreadable))
}

/// `files` newest first, each looked at once for its time; one that can't be is counted in
/// `unreadable` and left out. Only the lists sorted so (Glob's, Grep's files) need the times.
fn newest_first(files: Vec<PathBuf>, unreadable: &Cell<usize>) -> Vec<PathBuf> {
    let mut dated: Vec<(SystemTime, PathBuf)> = files
        .into_iter()
        .filter_map(|path| match std::fs::symlink_metadata(&path) {
            Ok(meta) => Some((meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), path)),
            Err(err) => {
                log::debug!("search: {}: {err}", path.display());
                unreadable.set(unreadable.get() + 1);
                None
            }
        })
        .collect();
    // Stable: files of one time stay in path order.
    dated.sort_by(|a, b| b.0.cmp(&a.0));
    dated.into_iter().map(|(_, path)| path).collect()
}

fn lines_of(files: &[PathBuf]) -> String {
    files.iter().map(|path| path.display().to_string()).collect::<Vec<_>>().join("\n")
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
        Some(Value::String(s)) => Some(GlobFilter::parse(s)?),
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
    let take = if limit == 0 { usize::MAX } else { limit };
    let unreadable = Cell::new(0);
    let new_sink = |path: &Path, context: bool, need: usize| Collect {
        mode,
        matcher: &matcher,
        path: path.display().to_string(),
        numbers,
        context,
        need,
        skip: offset,
        out: Vec::new(),
        bytes: 0,
        matches: 0,
        started: false,
    };

    match mode {
        Mode::Files => {
            let mut hits = Vec::new();
            for path in walk(&root, &mut keep, &unreadable) {
                let mut sink = new_sink(&path, false, usize::MAX);
                if let Err(e) = searcher.search_path(&matcher, &path, &mut sink) {
                    log::debug!("search: {}: {e}", path.display());
                    unreadable.set(unreadable.get() + 1);
                }
                if sink.matches > 0 {
                    hits.push(path);
                }
            }
            let shown: Vec<PathBuf> = newest_first(hits, &unreadable).into_iter().skip(offset).take(take).collect();
            if shown.is_empty() {
                return Ok(finish("No files found".into(), &unreadable));
            }
            let n = shown.len() as u64;
            Ok(finish(format!("Found {n} {}\n{}", plural(n, "file", "files"), lines_of(&shown)), &unreadable))
        }
        Mode::Count => {
            let mut entries: Vec<(PathBuf, u64)> = Vec::new();
            for path in walk(&root, &mut keep, &unreadable) {
                let mut sink = new_sink(&path, false, usize::MAX);
                if let Err(e) = searcher.search_path(&matcher, &path, &mut sink) {
                    log::debug!("search: {}: {e}", path.display());
                    unreadable.set(unreadable.get() + 1);
                }
                if sink.matches > 0 {
                    entries.push((path, sink.matches));
                    if entries.len() >= want {
                        break;
                    }
                }
            }
            let shown: Vec<_> = entries.into_iter().skip(offset).collect();
            if shown.is_empty() {
                return Ok(finish("No matches found".into(), &unreadable));
            }
            let total: u64 = shown.iter().map(|(_, n)| n).sum();
            let files = shown.len() as u64;
            let rows: Vec<String> = shown.iter().map(|(p, n)| format!("{}:{n}", p.display())).collect();
            Ok(finish(
                format!(
                    "{}\n\nFound {total} total {} across {files} {}.",
                    rows.join("\n"),
                    plural(total, "occurrence", "occurrences"),
                    plural(files, "file", "files")
                ),
                &unreadable,
            ))
        }
        Mode::Content => {
            let mut out: Vec<String> = Vec::new();
            let mut bytes = 0;
            let context = before > 0 || after > 0;
            for path in walk(&root, &mut keep, &unreadable) {
                let mut sink = Collect { out: std::mem::take(&mut out), bytes, ..new_sink(&path, context, want) };
                if let Err(e) = searcher.search_path(&matcher, &path, &mut sink) {
                    log::debug!("search: {}: {e}", path.display());
                    unreadable.set(unreadable.get() + 1);
                }
                let done = sink.done();
                out = sink.out;
                bytes = sink.bytes;
                if done {
                    break;
                }
            }
            let mut text = String::new();
            let mut truncated = false;
            for line in out.iter().skip(offset).take(take) {
                if text.len() + line.len() + 1 > MAX_OUTPUT {
                    truncated = true;
                    break;
                }
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(line);
            }
            if text.is_empty() && !truncated {
                return Ok(finish("No matches found".into(), &unreadable));
            }
            if truncated || bytes > MAX_OUTPUT {
                text.push('\n');
                text.push_str(GREP_TRUNCATED);
            }
            Ok(finish(text, &unreadable))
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
struct Collect<'a> {
    mode: Mode,
    matcher: &'a RegexMatcher,
    path: String,
    numbers: bool,
    context: bool,
    /// Stop once `out` holds this many lines.
    need: usize,
    /// The lines before this many (the offset) don't count toward `bytes`.
    skip: usize,
    out: Vec<String>,
    /// The size of the lines kept that will be shown, capped at `MAX_OUTPUT`.
    bytes: usize,
    matches: u64,
    started: bool,
}

impl Collect<'_> {
    fn done(&self) -> bool {
        self.out.len() >= self.need || self.bytes > MAX_OUTPUT
    }

    fn push(&mut self, row: String) {
        if self.out.len() >= self.skip {
            self.bytes += row.len() + 1;
        }
        self.out.push(row);
    }

    fn rows(&mut self, bytes: &[u8], first_line: Option<u64>, sep: char, is_match: bool) {
        if !self.started {
            self.started = true;
            // Groups of context are told apart by `--`, between files too.
            if self.context && self.out.last().is_some_and(|l| l != "--") {
                self.push("--".into());
            }
        }
        let bytes = bytes.strip_suffix(b"\n").unwrap_or(bytes);
        for (i, line) in bytes.split(|b| *b == b'\n').enumerate() {
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            // A long line is never turned into text: only its note is.
            let text = if line.len() > MAX_COLUMNS {
                if is_match {
                    let mut n = 0;
                    let _ = self.matcher.find_iter(line, |_| {
                        n += 1;
                        true
                    });
                    let n = n.max(1);
                    format!("[Omitted long line with {n} {}]", plural(n, "match", "matches"))
                } else {
                    "[Omitted long context line]".to_owned()
                }
            } else {
                String::from_utf8_lossy(line).into_owned()
            };
            let row = match (self.numbers, first_line) {
                (true, Some(n)) => format!("{}{sep}{}{sep}{text}", self.path, n + i as u64),
                _ => format!("{}{sep}{text}", self.path),
            };
            self.push(row);
        }
    }
}

impl Sink for Collect<'_> {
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
                self.rows(m.bytes(), m.line_number(), ':', true);
                Ok(!self.done())
            }
        }
    }

    fn context(&mut self, _: &Searcher, c: &SinkContext<'_>) -> Result<bool, io::Error> {
        self.rows(c.bytes(), c.line_number(), '-', false);
        Ok(!self.done())
    }

    fn context_break(&mut self, _: &Searcher) -> Result<bool, io::Error> {
        self.push("--".into());
        Ok(!self.done())
    }

    fn finish(&mut self, _: &Searcher, _: &SinkFinish) -> Result<(), io::Error> {
        Ok(())
    }
}
