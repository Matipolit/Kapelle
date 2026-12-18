//! `kapelle --usage-hook`: what Claude Code runs after each tool call and when a prompt is sent.
//! It reads only the shared reading, never the network, and says something once per limit per
//! window: when the 5-hour or the weekly limit passes `FIRST`, and again at `SECOND`. Otherwise,
//! and on anything wrong, it says nothing: a hook must never get in the way of a tool call.

use std::path::Path;

use serde_json::{Value, json};

use super::{FIRST, Limit, SECOND, UsageFile, limits_from_response};
use crate::config::ensure_private_dir;

/// A reading older than this, in seconds, says nothing: no one is keeping it fresh. It outlasts
/// a 429's ten-minute pause between two fetches.
const TOO_OLD: i64 = 1200;
/// Two reset times closer than this, in seconds, are the same window: the endpoint's move with
/// the moment it was asked.
const SAME_WINDOW: i64 = 3600;

/// The most of the hook's input read: a tool's whole output comes with it, and the input must be
/// whole to be read at all.
const MAX_INPUT: u64 = 16 * 1024 * 1024;

/// The hook's input, from `from` (stdin): all of it, up to `MAX_INPUT`.
pub fn read_input(from: impl std::io::Read) -> String {
    use std::io::Read;
    let mut input = String::new();
    let _ = from.take(MAX_INPUT).read_to_string(&mut input);
    input
}

/// The hook's shell command: `program --usage-hook`, the program's path quoted for the shell.
pub fn command(program: &Path) -> String {
    format!("{} --usage-hook", crate::shell::quoted(&program.to_string_lossy()))
}

/// What the hook prints for the hook's JSON `input`: Claude Code's hook output with the notes
/// for the limits newly past a threshold in this session, or `None` when there is nothing new to
/// say. What each session was told is kept in `said_dir/<session_id>`; what can't be kept there
/// isn't said, or it would be said on every call.
pub fn respond(input: &str, file: Option<&UsageFile>, said_dir: &Path, now: i64) -> Option<String> {
    let file = file?;
    if now - file.fetched_at? > TOO_OLD {
        return None;
    }
    // The limits past a threshold, before the input is read: mostly there are none, and the input
    // carries the tool's whole output.
    let past: Vec<(Limit, f64)> = limits_from_response(file.response.as_ref()?)
        .into_iter()
        .filter_map(|limit| {
            // A window already reset is a new one, which the next reading tells of.
            if (limit.kind != "session" && limit.kind != "weekly_all") || limit.resets_at.is_some_and(|at| at <= now) {
                return None;
            }
            let threshold = if limit.percent >= SECOND {
                SECOND
            } else if limit.percent >= FIRST {
                FIRST
            } else {
                return None;
            };
            Some((limit, threshold))
        })
        .collect();
    if past.is_empty() {
        return None;
    }
    let input: Value = serde_json::from_str(input).ok()?;
    let session = input["session_id"].as_str().filter(|id| !id.is_empty() && id.len() <= 64 && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'))?;
    let event = input["hook_event_name"].as_str()?;
    let record = said_dir.join(session);
    let mut said = Said::parse(&std::fs::read_to_string(&record).unwrap_or_default());
    let mut notes = Vec::new();
    for (limit, threshold) in past {
        if said.told(&limit.kind, limit.resets_at, threshold) {
            continue;
        }
        said.tell(&limit.kind, limit.resets_at, threshold);
        notes.push(note(&limit, threshold, now));
    }
    if notes.is_empty() {
        return None;
    }
    ensure_private_dir(said_dir).ok()?;
    std::fs::write(&record, said.to_text()).ok()?;
    Some(json!({"hookSpecificOutput": {"hookEventName": event, "additionalContext": notes.join("\n\n")}}).to_string())
}

/// What a session was told: per limit, the window (its reset time) and the highest threshold.
struct Said(Vec<(String, Option<i64>, f64)>);

impl Said {
    /// Lines of `<kind> <resets_at or -> <threshold>`; a line that isn't one is dropped.
    fn parse(text: &str) -> Said {
        Said(
            text.lines()
                .filter_map(|line| {
                    let mut parts = line.split(' ');
                    let kind = parts.next()?.to_owned();
                    let resets = match parts.next()? {
                        "-" => None,
                        at => Some(at.parse().ok()?),
                    };
                    Some((kind, resets, parts.next()?.parse().ok()?))
                })
                .collect(),
        )
    }

    fn to_text(&self) -> String {
        self.0.iter().map(|(kind, resets, threshold)| format!("{kind} {} {threshold}\n", resets.map_or("-".to_owned(), |at| at.to_string()))).collect()
    }

    fn told(&self, kind: &str, resets: Option<i64>, threshold: f64) -> bool {
        self.0.iter().any(|(told_kind, told_resets, told)| told_kind == kind && same_window(*told_resets, resets) && *told >= threshold)
    }

    fn tell(&mut self, kind: &str, resets: Option<i64>, threshold: f64) {
        self.0.retain(|(told_kind, _, _)| told_kind != kind);
        self.0.push((kind.to_owned(), resets, threshold));
    }
}

fn same_window(one: Option<i64>, other: Option<i64>) -> bool {
    match (one, other) {
        (Some(one), Some(other)) => (one - other).abs() < SAME_WINDOW,
        (None, None) => true,
        _ => false,
    }
}

/// What the agent is told of `limit` past `threshold`.
pub fn note(limit: &Limit, threshold: f64, now: i64) -> String {
    let name = if limit.kind == "session" { "5-hour" } else { "weekly" };
    let percent = limit.percent.floor() as i64;
    let when = match limit.resets_at {
        Some(at) => format!("and resets {}", when(at, now)),
        None => "and has no reset time given".to_owned(),
    };
    let what = if threshold >= SECOND {
        "Stop starting new work. Bring what you're doing to a state that builds and works, commit it, and write down where you got to and what's next."
    } else {
        "Plan to reach a clean, working state soon: finish or set aside what you're in the middle of, and don't start anything large."
    };
    format!("Kapelle: your {name} Claude limit is at {percent}% {when}. {what}")
}

/// `at 02:00 (in 40 min)` within a day, `Thu 06:59 (in 55 h)` after, in local time.
fn when(at: i64, now: i64) -> String {
    let left = (at - now).max(0);
    let how_long = if left < 3600 { format!("{} min", (left / 60).max(1)) } else { format!("{} h", left / 3600) };
    if left < 86_400 { format!("at {} (in {how_long})", local(at, "%H:%M")) } else { format!("{} (in {how_long})", local(at, "%a %H:%M")) }
}

/// `at` in local time, as `strftime` writes `format`.
fn local(at: i64, format: &str) -> String {
    let format = std::ffi::CString::new(format).unwrap_or_default();
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let time = at as libc::time_t;
    let mut buffer = [0u8; 64];
    let written = unsafe {
        if libc::localtime_r(&time, &mut tm).is_null() {
            return String::new();
        }
        libc::strftime(buffer.as_mut_ptr().cast(), buffer.len(), format.as_ptr(), &tm)
    };
    String::from_utf8_lossy(&buffer[..written]).into_owned()
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    const NOW: i64 = 1_796_000_000;

    fn reading(limits: Value) -> UsageFile {
        UsageFile { version: 1, fetched_at: Some(NOW - 60), response: Some(json!({ "limits": limits })), error: None, retry_after: None }
    }

    fn session(percent: f64, resets: i64) -> Value {
        json!({"kind": "session", "percent": percent, "resets_at": iso(resets)})
    }

    fn weekly(percent: f64, resets: i64) -> Value {
        json!({"kind": "weekly_all", "percent": percent, "resets_at": iso(resets)})
    }

    fn iso(at: i64) -> String {
        // Days and seconds of the day, written as the endpoint writes them (always UTC).
        let (days, seconds) = (at.div_euclid(86_400), at.rem_euclid(86_400));
        let (year, month, day) = civil_from_days(days);
        format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.484710+00:00", seconds / 3600, seconds / 60 % 60, seconds % 60)
    }

    fn civil_from_days(days: i64) -> (i64, i64, i64) {
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        (yoe + era * 400 + i64::from(month <= 2), month, day)
    }

    fn input(session: &str) -> String {
        json!({"session_id": session, "hook_event_name": "PostToolUse", "tool_name": "Bash"}).to_string()
    }

    fn context(said: Option<String>) -> Option<String> {
        let said: Value = serde_json::from_str(&said?).unwrap();
        Some(said["hookSpecificOutput"]["additionalContext"].as_str().unwrap().to_owned())
    }

    #[test]
    fn nothing_below_ninety() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(respond(&input("a"), Some(&reading(json!([session(89.0, NOW + 3600), weekly(50.0, NOW + 86_400)]))), dir.path(), NOW), None);
    }

    #[test]
    fn ninety_is_told_once() {
        let dir = tempfile::tempdir().unwrap();
        let file = reading(json!([weekly(91.0, NOW + 50_400)]));
        let said = context(respond(&input("a"), Some(&file), dir.path(), NOW)).unwrap();
        assert!(said.starts_with("Kapelle: your weekly Claude limit is at 91% and resets "), "{said}");
        assert!(said.contains("(in 14 h)"), "{said}");
        assert!(said.ends_with("Plan to reach a clean, working state soon: finish or set aside what you're in the middle of, and don't start anything large."), "{said}");
        assert_eq!(respond(&input("a"), Some(&file), dir.path(), NOW + 30), None);
    }

    #[test]
    fn ninety_seven_after_ninety_is_told() {
        let dir = tempfile::tempdir().unwrap();
        respond(&input("a"), Some(&reading(json!([session(91.0, NOW + 2400)]))), dir.path(), NOW).unwrap();
        let file = reading(json!([session(97.5, NOW + 2400)]));
        let said = context(respond(&input("a"), Some(&file), dir.path(), NOW)).unwrap();
        assert!(said.starts_with("Kapelle: your 5-hour Claude limit is at 97% and resets at "), "{said}");
        assert!(said.ends_with("(in 40 min). Stop starting new work. Bring what you're doing to a state that builds and works, commit it, and write down where you got to and what's next."), "{said}");
        assert_eq!(respond(&input("a"), Some(&file), dir.path(), NOW), None);
    }

    #[test]
    fn ninety_seven_counts_as_ninety() {
        let dir = tempfile::tempdir().unwrap();
        let said = context(respond(&input("a"), Some(&reading(json!([session(98.0, NOW + 2400)]))), dir.path(), NOW)).unwrap();
        assert!(said.contains("Stop starting new work"), "{said}");
        assert_eq!(respond(&input("a"), Some(&reading(json!([session(92.0, NOW + 2400)]))), dir.path(), NOW), None);
    }

    #[test]
    fn a_new_window_is_told_again() {
        let dir = tempfile::tempdir().unwrap();
        respond(&input("a"), Some(&reading(json!([session(97.0, NOW + 600)]))), dir.path(), NOW).unwrap();
        let next = UsageFile { fetched_at: Some(NOW + 1100), ..reading(json!([session(92.0, NOW + 18_600)])) };
        let said = context(respond(&input("a"), Some(&next), dir.path(), NOW + 1200)).unwrap();
        assert!(said.contains("is at 92%") && said.contains("Plan to reach"), "{said}");
    }

    #[test]
    fn the_same_window_read_again_is_not_new() {
        let dir = tempfile::tempdir().unwrap();
        respond(&input("a"), Some(&reading(json!([session(91.0, NOW + 3600)]))), dir.path(), NOW).unwrap();
        assert_eq!(respond(&input("a"), Some(&reading(json!([session(91.0, NOW + 3601)]))), dir.path(), NOW), None);
    }

    #[test]
    fn each_session_is_told_for_itself() {
        let dir = tempfile::tempdir().unwrap();
        let file = reading(json!([session(93.0, NOW + 3600)]));
        assert!(respond(&input("a"), Some(&file), dir.path(), NOW).is_some());
        assert!(respond(&input("b"), Some(&file), dir.path(), NOW).is_some());
    }

    #[test]
    fn both_limits_are_told_together() {
        let dir = tempfile::tempdir().unwrap();
        let said = context(respond(&input("a"), Some(&reading(json!([session(93.0, NOW + 3600), weekly(98.0, NOW + 200_000)]))), dir.path(), NOW)).unwrap();
        let (first, second) = said.split_once("\n\n").unwrap();
        assert!(first.contains("5-hour") && second.contains("weekly"), "{said}");
    }

    #[test]
    fn an_old_reading_says_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let file = UsageFile { fetched_at: Some(NOW - 1201), ..reading(json!([session(99.0, NOW + 3600)])) };
        assert_eq!(respond(&input("a"), Some(&file), dir.path(), NOW), None);
    }

    #[test]
    fn per_model_limits_are_not_watched() {
        let dir = tempfile::tempdir().unwrap();
        let fable = json!({"kind": "weekly_scoped", "percent": 99, "scope": {"model": {"display_name": "Fable"}}});
        assert_eq!(respond(&input("a"), Some(&reading(json!([fable]))), dir.path(), NOW), None);
    }

    #[test]
    fn the_hook_says_nothing_on_bad_input() {
        let dir = tempfile::tempdir().unwrap();
        let file = reading(json!([session(99.0, NOW + 3600)]));
        assert_eq!(respond("garbage", Some(&file), dir.path(), NOW), None);
        assert_eq!(respond(&input("a"), None, dir.path(), NOW), None);
        assert_eq!(respond(&input("../x"), Some(&file), dir.path(), NOW), None);
        assert_eq!(respond(&json!({"hook_event_name": "PostToolUse"}).to_string(), Some(&file), dir.path(), NOW), None);
        let not_a_folder = dir.path().join("plain");
        std::fs::write(&not_a_folder, "").unwrap();
        assert_eq!(respond(&input("a"), Some(&file), &not_a_folder, NOW), None, "what can't be kept isn't said, or it would be said on every call");
    }

    #[test]
    fn the_output_names_the_event() {
        let dir = tempfile::tempdir().unwrap();
        let prompt = json!({"session_id": "a", "hook_event_name": "UserPromptSubmit", "prompt": "go on"}).to_string();
        let said: Value = serde_json::from_str(&respond(&prompt, Some(&reading(json!([session(95.0, NOW + 3600)]))), dir.path(), NOW).unwrap()).unwrap();
        assert_eq!(said["hookSpecificOutput"]["hookEventName"], "UserPromptSubmit");
    }

    #[test]
    fn a_window_already_reset_says_nothing() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(respond(&input("a"), Some(&reading(json!([session(98.0, NOW - 30)]))), dir.path(), NOW), None);
    }

    #[test]
    fn a_long_tool_output_is_read_whole() {
        let long = json!({"session_id": "a", "hook_event_name": "PostToolUse", "tool_response": "x".repeat(300_000)}).to_string();
        let read = read_input(long.as_bytes());
        assert_eq!(read.len(), long.len());
        let dir = tempfile::tempdir().unwrap();
        assert!(respond(&read, Some(&reading(json!([session(95.0, NOW + 3600)]))), dir.path(), NOW).is_some());
    }

    #[test]
    fn the_hook_command_is_quoted() {
        assert_eq!(command(Path::new("/opt/it's/kapelle")), "'/opt/it'\\''s/kapelle' --usage-hook");
    }

    #[test]
    fn the_note_says_when() {
        let limit = |kind: &str, resets_at| Limit { kind: kind.into(), label: String::new(), percent: 97.9, resets_at };
        let soon = note(&limit("session", Some(NOW + 2400)), SECOND, NOW);
        assert!(soon.contains("is at 97% and resets at ") && soon.contains("(in 40 min)."), "{soon}");
        let later = note(&limit("weekly_all", Some(NOW + 50_400)), FIRST, NOW);
        assert!(later.contains("(in 14 h)."), "{later}");
        let days = note(&limit("weekly_all", Some(NOW + 200_000)), FIRST, NOW);
        assert!(!days.contains("resets at ") && days.contains("(in 55 h)."), "{days}");
        let never = note(&limit("session", None), FIRST, NOW);
        assert!(never.starts_with("Kapelle: your 5-hour Claude limit is at 97% and has no reset time given. Plan"), "{never}");
    }
}
