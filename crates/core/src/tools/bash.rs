//! Bash and the job tools as the PC runs them. A Bash call is a job of the service (`bash -lc`, in a
//! process group of its own, its output in the job's log); this module makes its script and turns
//! its log into the text Claude Code 2.1.332's Bash gives (`tests/corpus/claude-2.1.332/bash.json`),
//! with the texts plan 2's rulings adapt: the job's id and the job tools stand where Claude Code
//! names its own output file and TaskStop.

use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::time::Duration;

use serde_json::Value;

use super::read::file_size;
use super::Args;
use crate::model::Ts;
use crate::remote::wire::{JobId, JobInfo, JobStatus, ToolOutput};

/// Output longer than this many characters is cut to a preview.
const MAX_INLINE: usize = 30_000;
/// The preview of a cut output, in characters.
const PREVIEW: usize = 2_000;
/// How much of a log's start is read to answer a call: more than `MAX_INLINE` characters can take.
const HEAD: usize = 128 * 1024;
const DEFAULT_TIMEOUT_MS: u64 = 120_000;
const MAX_TIMEOUT_MS: u64 = 600_000;
/// The most characters one JobOutput answer holds.
const JOB_OUTPUT_CHARS: usize = 30_000;
const DEFAULT_WAIT_MS: u64 = 30_000;
const MAX_WAIT_MS: u64 = 600_000;
/// The most jobs the Jobs tool lists.
pub const JOBS_LISTED: usize = 50;
/// A label made of the command is cut to this many characters.
const LABEL_CHARS: usize = 40;
/// What the cwd file's second line says when the command left the project's folder.
const RESET_MARK: &str = "reset";

/// A Bash call's input.
#[derive(Debug, Clone, PartialEq)]
pub struct BashCall {
    pub command: String,
    pub timeout: Duration,
    pub background: bool,
    /// The job's label: the call's description, or the command's first line.
    pub label: String,
}

pub fn parse(input: &Value) -> Result<BashCall, ToolOutput> {
    let args = Args::new("Bash", input, &["command", "timeout", "description", "run_in_background"])?;
    let command = args.string("command")?.to_owned();
    let timeout = timeout_ms(args.opt_number("timeout")?);
    let background = args.opt_bool("run_in_background")?.unwrap_or(false);
    let label = match args.opt_string("description")?.map(str::trim).filter(|d| !d.is_empty()) {
        Some(description) => description.to_owned(),
        None => command.lines().next().unwrap_or("").chars().take(LABEL_CHARS).collect(),
    };
    Ok(BashCall { command, timeout: Duration::from_millis(timeout), background, label })
}

/// A Bash call's timeout in ms. Over the maximum, Claude Code ran the command anyway
/// (`bash-timeout-too-large`): it is capped. None or 0 is the default.
fn timeout_ms(given: Option<f64>) -> u64 {
    match given {
        Some(ms) if ms >= 1.0 => (ms as u64).min(MAX_TIMEOUT_MS),
        _ => DEFAULT_TIMEOUT_MS,
    }
}

/// The timeout of a Bash call given as JSON, for one sent again after the service restarted.
pub fn timeout_of(input: &str) -> Duration {
    let given = serde_json::from_str::<Value>(input).ok().and_then(|input| input.get("timeout")?.as_f64());
    Duration::from_millis(timeout_ms(given))
}

/// A job tool's call.
#[derive(Debug, Clone, PartialEq)]
pub enum JobCall {
    /// `wait`: how long to wait for the job's end first, if at all.
    Output { job: Result<JobId, String>, wait: Option<Duration> },
    Stop { job: Result<JobId, String> },
    List,
}

/// The call of `JobOutput`, `JobStop` or `Jobs`; `None` if `name` isn't one of them.
pub fn job_call(name: &str, input: &Value) -> Option<Result<JobCall, ToolOutput>> {
    let job = |args: &Args| args.string("job_id").map(|given| given.trim().parse::<JobId>().map_err(|_| given.to_owned()));
    let call = match name {
        "JobOutput" => (|| {
            let args = Args::new("JobOutput", input, &["job_id", "block", "timeout_ms"])?;
            let job = job(&args)?;
            let block = args.opt_bool("block")?.unwrap_or(false);
            let wait = args.opt_number("timeout_ms")?.map_or(DEFAULT_WAIT_MS, |ms| (ms.max(0.0) as u64).min(MAX_WAIT_MS));
            Ok(JobCall::Output { job, wait: block.then(|| Duration::from_millis(wait)) })
        })(),
        "JobStop" => (|| {
            let args = Args::new("JobStop", input, &["job_id"])?;
            Ok(JobCall::Stop { job: job(&args)? })
        })(),
        "Jobs" => Args::new("Jobs", input, &[]).map(|_| JobCall::List),
        _ => return None,
    };
    Some(call)
}

/// `'text'` for the shell.
fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// The script a foreground call's job runs: start in the session's folder (kept in `cwd_file`; the
/// project's folder `dir` if there is none or it has gone), run `command`, and if it succeeded,
/// record the folder it ended in into the job's own `job_cwd_file`, the way Claude Code chains its
/// `pwd -P` with `&&`. The job exits with the command's status. A folder outside `dir` isn't kept:
/// `dir` is, with a second line saying so. [`finished`] carries the job's file over to the
/// session's when the call ends within its timeout; a job moved to the background never moves the
/// session's folder.
pub fn wrap(command: &str, cwd_file: &Path, job_cwd_file: &Path, dir: &str) -> String {
    let file = quote(&job_cwd_file.to_string_lossy());
    format!(
        "{}__kapelle_cwd() {{ local d; d=$(pwd -P); case \"$d/\" in \"${{__kapelle_dir%/}}\"/*) printf '%s\\n' \"$d\" ;; *) printf '%s\\n{RESET_MARK}\\n' \"$__kapelle_dir\" ;; esac > {file} 2>/dev/null; return 0; }}\neval {} && __kapelle_cwd\n",
        prelude(cwd_file, dir),
        quote(command)
    )
}

/// The script a background call's job runs: it starts in the session's folder, and moves it for
/// no one (Claude Code's background commands don't either).
pub fn wrap_background(command: &str, cwd_file: &Path, dir: &str) -> String {
    format!("{}eval {}\n", prelude(cwd_file, dir), quote(command))
}

fn prelude(cwd_file: &Path, dir: &str) -> String {
    let (file, dir) = (quote(&cwd_file.to_string_lossy()), quote(dir));
    // `cd ""` would succeed and stay put, so a missing file falls back to `dir` by itself.
    format!("__kapelle_dir=$(cd -- {dir} && pwd -P)\n{{ IFS= read -r __kapelle_start < {file}; }} 2>/dev/null\ncd -- \"${{__kapelle_start:-$__kapelle_dir}}\" 2>/dev/null || cd -- {dir}\n")
}

/// The answer to a call that started a background job. Claude Code's names its output file and
/// says to Read it; here the job and JobOutput stand for them.
pub fn background_started(info: &JobInfo) -> ToolOutput {
    let job = info.id;
    with_info(ToolOutput::text(format!("Command running in background with ID: {job}. You will be notified when it completes. To check interim output, use JobOutput with that ID.")), info)
}

/// The answer to a foreground call whose job ended within its timeout: its output, as Claude Code
/// gives it. The folder the job recorded in `job_cwd_file` becomes the session's (`cwd_file`), and
/// the job's file goes. Reads and writes files, so it runs off the service's task.
pub fn finished(info: &JobInfo, log: &Path, cwd_file: &Path, job_cwd_file: &Path) -> ToolOutput {
    let output = match read_head(log) {
        Ok((head, len)) => output_text(&head, len, info.id),
        Err(err) => return with_info(ToolOutput::error(format!("Couldn't read the command's output on the PC: {err}")), info),
    };
    let (exit, is_error) = match info.status {
        JobStatus::Exited { code: 0, .. } | JobStatus::Running => (None, false),
        JobStatus::Exited { code, .. } => (Some(format!("Exit code {code}")), true),
        // As a shell reports it, and Claude Code with it (`Exit code 143` for SIGTERM).
        JobStatus::Killed { signal, .. } => (Some(format!("Exit code {}", 128 + signal)), true),
        JobStatus::EndedUnknown { .. } => (Some("Exit code unknown: Kapelle on the PC restarted while the command ran".to_owned()), false),
        JobStatus::Lost { .. } => (Some("The command was lost: Kapelle on the PC restarted and it was gone".to_owned()), true),
    };
    let reset = carry_cwd(job_cwd_file, cwd_file).map(|dir| format!("Shell cwd was reset to {dir}"));
    let parts: Vec<String> = exit.into_iter().chain((!output.is_empty()).then_some(output)).chain(reset).collect();
    let text = if parts.is_empty() { "(Bash completed with no output)".to_owned() } else { parts.join("\n") };
    with_info(ToolOutput { is_error, ..ToolOutput::text(text) }, info)
}

/// The answer to a foreground call still running at its timeout: what it wrote so far, then
/// Claude Code's text for a command moved to the background, adapted: the job's id and the job
/// tools instead of an output file and TaskStop. Like Claude Code's, the job is stopped once it has
/// run `limit` (30 minutes) in the background. `info`: the job as it is now, if known.
pub fn moved_to_background(log: &Path, timeout: Duration, limit: Duration, job: JobId, info: Option<&JobInfo>) -> ToolOutput {
    let output = read_head(log).map(|(head, len)| output_text(&head, len, job)).unwrap_or_default();
    let moved = format!(
        "Command did not complete within its {} timeout and was moved to the background (ID: {job}). You will be notified when it completes. If it is still running after {} in the background, it will be stopped and you will be notified. It is running now: do not start a second copy while it runs. If it is no longer needed, stop it with JobStop. To check interim output, use JobOutput with that ID.",
        duration(timeout),
        duration(limit)
    );
    let text = if output.is_empty() { moved } else { format!("{output}\n{moved}") };
    ToolOutput { job_info: info.cloned().map(Box::new), ..with_job(ToolOutput::text(text), job) }
}

fn with_job(out: ToolOutput, job: JobId) -> ToolOutput {
    ToolOutput { job: Some(job), ..out }
}

/// A Bash call's answer: it names its job, and says how the job stands.
fn with_info(out: ToolOutput, info: &JobInfo) -> ToolOutput {
    ToolOutput { job: Some(info.id), job_info: Some(Box::new(info.clone())), ..out }
}

/// A timeout as Claude Code words it: `1s`, `2m`, `2m 30s`.
fn duration(d: Duration) -> String {
    let ms = d.as_millis();
    let (m, s) = (ms / 60_000, ms % 60_000 / 1000);
    match (m, s, ms % 1000) {
        (0, s, 0) => format!("{s}s"),
        (0, s, rest) => format!("{s}.{}s", rest / 100),
        (m, 0, _) => format!("{m}m"),
        (m, s, _) => format!("{m}m {s}s"),
    }
}

/// The start of a log, `HEAD` bytes at most, and the log's whole length.
fn read_head(log: &Path) -> io::Result<(Vec<u8>, u64)> {
    let file = File::open(log)?;
    let len = file.metadata()?.len();
    let mut head = vec![0; HEAD.min(usize::try_from(len).unwrap_or(usize::MAX))];
    let n = read_at(&file, &mut head, 0)?;
    head.truncate(n);
    Ok((head, len))
}

fn read_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match file.read_at(&mut buffer[filled..], offset + filled as u64) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    Ok(filled)
}

/// A command's output as Claude Code shows it: blank lines at the start and end left out; over
/// `MAX_INLINE` characters, its `<persisted-output>` with a preview. `head` is the log's start, `len`
/// its whole length. Claude Code gives the size in characters; past what is read, the log's bytes
/// stand for them.
fn output_text(head: &[u8], len: u64, job: JobId) -> String {
    let whole = len <= head.len() as u64;
    let text = String::from_utf8_lossy(head);
    let text = strip_blank_lines(&text);
    let chars = text.chars().count();
    if whole && chars <= MAX_INLINE {
        return text.to_owned();
    }
    let size = if whole { chars as u64 } else { len };
    // Adapted: Claude Code saves the output to a file on the laptop and names it; here it stays in
    // the job's log on the PC.
    format!(
        "<persisted-output>\nOutput too large ({}). Full output kept in job {job}: read it with JobOutput.\n\nPreview (first {}):\n{}\n...\n</persisted-output>",
        file_size(size),
        file_size(PREVIEW as u64),
        preview(text)
    )
}

/// The first `PREVIEW` characters, cut back to the last newline if that keeps more than half.
fn preview(text: &str) -> &str {
    let end = text.char_indices().nth(PREVIEW).map_or(text.len(), |(at, _)| at);
    let first = &text[..end];
    match first.rfind('\n') {
        Some(at) if first[..at].chars().count() > PREVIEW / 2 => &first[..at],
        _ => first,
    }
}

/// `text` without its leading and trailing lines that hold only white space.
fn strip_blank_lines(text: &str) -> &str {
    let (mut start, mut end, mut at) = (None, 0, 0);
    for line in text.split_inclusive('\n') {
        let body = line.strip_suffix('\n').unwrap_or(line);
        if !body.trim().is_empty() {
            start.get_or_insert(at);
            end = at + body.len();
        }
        at += line.len();
    }
    start.map_or("", |start| &text[start..end])
}

/// Makes the folder a job recorded (in `job_cwd_file`, written only if its command succeeded) the
/// session's, in `cwd_file`, and removes the job's file. The project's folder, if the job's shell
/// was moved back to it from outside.
fn carry_cwd(job_cwd_file: &Path, cwd_file: &Path) -> Option<String> {
    let text = std::fs::read_to_string(job_cwd_file).ok()?;
    if let Err(err) = std::fs::remove_file(job_cwd_file) {
        log::warn!("remote: couldn't remove {}: {err}", job_cwd_file.display());
    }
    let mut lines = text.lines();
    let dir = lines.next().filter(|dir| !dir.is_empty())?;
    if let Err(err) = std::fs::write(cwd_file, format!("{dir}\n")) {
        log::warn!("remote: couldn't keep the shell's folder in {}: {err}", cwd_file.display());
    }
    (lines.next() == Some(RESET_MARK)).then(|| dir.to_owned())
}

/// A job's status as the job tools give it.
pub fn status_text(status: &JobStatus) -> String {
    match status {
        JobStatus::Running => "running".into(),
        JobStatus::Exited { code, .. } => format!("exit {code}"),
        JobStatus::Killed { .. } => "killed".into(),
        JobStatus::Lost { .. } => "lost".into(),
        JobStatus::EndedUnknown { .. } => "ended".into(),
    }
}

/// JobOutput's answer: the job's status, then its output from `from` on, `JOB_OUTPUT_CHARS`
/// characters at most, with a note of what is left. Also how far it read. Reads the log, so it runs
/// off the service's task.
pub fn job_output(log: &Path, from: u64, status: &JobStatus, job: JobId) -> (ToolOutput, u64) {
    let read = || -> io::Result<(String, u64, u64)> {
        let file = File::open(log)?;
        let len = file.metadata()?.len();
        let from = from.min(len);
        let mut bytes = vec![0; (JOB_OUTPUT_CHARS * 4).min(usize::try_from(len - from).unwrap_or(usize::MAX))];
        let n = read_at(&file, &mut bytes, from)?;
        bytes.truncate(n);
        let (text, used) = take_chars(&bytes, JOB_OUTPUT_CHARS, from + n as u64 >= len);
        Ok((text, from + used as u64, len))
    };
    match read() {
        Ok((text, to, len)) => {
            let mut answer = format!("status: {}\n", status_text(status));
            if to < len {
                answer.push_str(&format!("({} more bytes of output: call JobOutput again to read them.)\n", len - to));
            }
            answer.push('\n');
            answer.push_str(if text.is_empty() { "(no new output)" } else { &text });
            (with_job(ToolOutput::text(answer), job), to)
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => (
            with_job(ToolOutput::error(format!("status: {}\n\nThe PC no longer has this job's output (finished jobs' output is kept 7 days, and 1 GB of it at most).", status_text(status))), job),
            from,
        ),
        Err(err) => (with_job(ToolOutput::error(format!("Couldn't read the job's output on the PC: {err}")), job), from),
    }
}

/// At most `max` characters of `bytes` as text, and how many bytes they took. A byte that isn't
/// UTF-8 is one U+FFFD; a character cut at the end is left for the next read unless `at_end`.
fn take_chars(bytes: &[u8], max: usize, at_end: bool) -> (String, usize) {
    let mut text = String::new();
    let (mut count, mut used) = (0, 0);
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            if count == max {
                return (text, used);
            }
            text.push(c);
            count += 1;
            used += c.len_utf8();
        }
        let invalid = chunk.invalid();
        if invalid.is_empty() {
            continue;
        }
        let cut_at_end = used + invalid.len() == bytes.len() && !at_end && invalid.len() < 4;
        if count == max || cut_at_end {
            return (text, used);
        }
        text.push(char::REPLACEMENT_CHARACTER);
        count += 1;
        used += invalid.len();
    }
    (text, used)
}

/// The Jobs tool's answer: `jobs` (newest first) as `{id}  {status}  {started}  {label}: {command}`.
pub fn jobs_list(dir: &str, jobs: &[JobInfo]) -> ToolOutput {
    if jobs.is_empty() {
        return ToolOutput::text(format!("No jobs in {dir}."));
    }
    let lines: Vec<String> = jobs
        .iter()
        .map(|job| format!("{}  {}  {}  {}: {}", job.id, status_text(&job.status), local_time(job.started_at), job.label, job.command.lines().next().unwrap_or("")))
        .collect();
    ToolOutput::text(lines.join("\n"))
}

/// `YYYY-MM-DD HH:MM:SS` of `at` in the local time zone.
fn local_time(at: Ts) -> String {
    let seconds = at.div_euclid(1000) as libc::time_t;
    // SAFETY: `tm` is plain data, filled in by `localtime_r`.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&seconds, &mut tm) }.is_null() {
        return "0000-00-00 00:00:00".into();
    }
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
}

/// JobStop's answer for a job it stopped.
pub fn stopped(job: JobId) -> ToolOutput {
    ToolOutput::text(format!("Stopped job {job}."))
}

/// JobStop's answer for a job that had ended.
pub fn already_ended(job: JobId, status: &JobStatus) -> ToolOutput {
    ToolOutput::text(format!("Job {job} had already ended: {}.", status_text(status)))
}

/// The error for a job id that names no job here.
pub fn no_job(given: &str) -> ToolOutput {
    ToolOutput::error(format!("No job {given} on this machine."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_lines_at_either_end_go() {
        assert_eq!(strip_blank_lines("\n\nb\n\n\n"), "b");
        assert_eq!(strip_blank_lines("  \n a\n\nb \n \n"), " a\n\nb ");
        assert_eq!(strip_blank_lines("\n \n"), "");
        assert_eq!(strip_blank_lines("x"), "x");
    }

    #[test]
    fn preview_cuts_at_a_newline_past_half() {
        let rows: String = (0..100).map(|n| format!("row {n:05} abcdefghijklmnopqrstu\n")).collect();
        assert_eq!(preview(&rows).len(), 62 * 32 - 1);
        let line = "x".repeat(5000);
        assert_eq!(preview(&line).len(), 2000);
        let early = format!("a\n{}", "y".repeat(5000));
        assert_eq!(preview(&early).len(), 2000);
    }

    #[test]
    fn chars_are_taken_whole() {
        assert_eq!(take_chars("aé".as_bytes(), 5, true), ("aé".into(), 3));
        assert_eq!(take_chars("aé".as_bytes(), 1, true), ("a".into(), 1));
        // A character cut by the read waits for the next.
        assert_eq!(take_chars(&"aé".as_bytes()[..2], 5, false), ("a".into(), 1));
        assert_eq!(take_chars(&"aé".as_bytes()[..2], 5, true), ("a\u{fffd}".into(), 2));
        assert_eq!(take_chars(b"a\xffb", 5, false), ("a\u{fffd}b".into(), 3));
    }

    #[test]
    fn timeouts_read_as_claude_code_writes_them() {
        assert_eq!(duration(Duration::from_secs(30 * 60)), "30m");
        assert_eq!(duration(Duration::from_millis(1000)), "1s");
        assert_eq!(duration(Duration::from_millis(1500)), "1.5s");
        assert_eq!(duration(Duration::from_millis(120_000)), "2m");
        assert_eq!(duration(Duration::from_millis(150_000)), "2m 30s");
    }

    #[test]
    fn labels_and_limits() {
        let call = parse(&serde_json::json!({"command": "echo 1234567890123456789012345678901234567890xyz\nmore", "timeout": 700000})).unwrap();
        assert_eq!(call.label, "echo 12345678901234567890123456789012345");
        assert_eq!(call.label.chars().count(), LABEL_CHARS);
        assert_eq!(call.timeout, Duration::from_millis(600_000));
        assert_eq!(parse(&serde_json::json!({"command": "ls", "timeout": 0})).unwrap().timeout, Duration::from_millis(120_000));
        assert_eq!(timeout_of(r#"{"command": "ls", "timeout": 1500}"#), Duration::from_millis(1500));
        let call = parse(&serde_json::json!({"command": "ls", "description": "List files"})).unwrap();
        assert_eq!((call.label.as_str(), call.timeout, call.background), ("List files", Duration::from_millis(120_000), false));
    }
}
