//! The Claude plan's usage, as Anthropic's usage endpoint answers it: the same one Claude Code's
//! `/usage` asks. One reading is shared, in `$XDG_RUNTIME_DIR/claude-usage/usage.json`, by Kapelle
//! and the Claude Usage Plasma widget: whichever finds it due fetches it, under a lock, so the two
//! make one program's worth of requests.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::ensure_private_dir;
use crate::t3::time::parse_time;

mod fetch;
pub mod hook;

pub use fetch::{Fetcher, refresh_shared};

/// How often Kapelle wants a new reading, in seconds; also near a limit: the endpoint answers a
/// reading a minute a 429 within minutes, and then nothing for ten.
pub const INTERVAL: i64 = 180;
/// The percent at which an agent is first told, and the meter turns amber.
pub const FIRST: f64 = 90.0;
/// The percent at which an agent is told to stop starting new work, and the meter turns red.
pub const SECOND: f64 = 97.0;

/// The folder the reading is shared in.
#[derive(Clone, Debug, PartialEq)]
pub struct SharedPaths {
    pub dir: PathBuf,
}

impl SharedPaths {
    /// `$XDG_RUNTIME_DIR/claude-usage`; `None` without a runtime folder, and then there is no
    /// usage at all.
    pub fn default_place() -> Option<SharedPaths> {
        dirs::runtime_dir().map(|dir| SharedPaths { dir: dir.join("claude-usage") })
    }

    pub fn file(&self) -> PathBuf {
        self.dir.join("usage.json")
    }

    pub fn lock(&self) -> PathBuf {
        self.dir.join("usage.lock")
    }
}

/// `usage.json`, as both programs write it. After a failed fetch the last good `response` and its
/// `fetched_at` stay; `error` says what failed and `retry_after` when the next try may be.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct UsageFile {
    pub version: u32,
    /// Unix seconds.
    pub fetched_at: Option<i64>,
    /// The endpoint's body, untouched.
    pub response: Option<Value>,
    /// `rate_limited`, `unauthorized`, `offline`, `http_<n>`, `bad_credentials` or `parse`.
    pub error: Option<String>,
    /// Unix seconds.
    pub retry_after: Option<i64>,
}

impl UsageFile {
    /// `None` when there is none, or it isn't one.
    pub fn read(path: &Path) -> Option<UsageFile> {
        serde_json::from_slice(&std::fs::read(path).ok()?).ok()
    }

    /// Whole or not at all: a temporary file in the same folder, renamed over it.
    pub fn write(&self, path: &Path) -> io::Result<()> {
        let folder = path.parent().ok_or_else(|| io::Error::other("the usage file has no folder"))?;
        ensure_private_dir(folder)?;
        let temporary = folder.join(format!(".usage.json.{}", std::process::id()));
        let written = (|| {
            let mut file = std::fs::File::create(&temporary)?;
            file.write_all(&serde_json::to_vec(self).map_err(io::Error::other)?)?;
            file.sync_all()?;
            std::fs::rename(&temporary, path)
        })();
        if written.is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
        written
    }
}

/// Whether a new reading should be fetched: not while backing off; otherwise when there is none
/// or it is `interval` seconds old.
pub fn due(file: Option<&UsageFile>, now: i64, interval: i64) -> bool {
    let Some(file) = file else { return true };
    if file.retry_after.is_some_and(|after| after > now) {
        return false;
    }
    file.fetched_at.is_none_or(|fetched| now - fetched >= interval)
}

/// One of the plan's limits.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Limit {
    /// The endpoint's: `session`, `weekly_all`, `weekly_scoped`…; `codex` for Codex's.
    pub kind: String,
    /// `Session`, `Weekly`, `Weekly · Fable`.
    pub label: String,
    pub percent: f64,
    /// Unix seconds.
    pub resets_at: Option<i64>,
}

/// The limits in the endpoint's answer: its `limits`, or the older `five_hour` and `seven_day`
/// blocks when there are none. A limit without a percent is left out.
pub fn limits_from_response(response: &Value) -> Vec<Limit> {
    let resets = |value: &Value| value.as_str().and_then(parse_time).map(|ms| ms.div_euclid(1000));
    let mut limits: Vec<Limit> = response["limits"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            Some(Limit {
                kind: entry["kind"].as_str().unwrap_or_default().to_owned(),
                label: label(entry),
                percent: entry["percent"].as_f64()?,
                resets_at: resets(&entry["resets_at"]),
            })
        })
        .collect();
    for (block, kind, label) in [("five_hour", "session", "Session"), ("seven_day", "weekly_all", "Weekly")] {
        if !limits.iter().any(|limit| limit.kind == kind)
            && let Some(percent) = response[block]["utilization"].as_f64()
        {
            limits.push(Limit { kind: kind.into(), label: label.into(), percent, resets_at: resets(&response[block]["resets_at"]) });
        }
    }
    limits
}

/// What the widget calls a limit: its kind, with the model or surface it is for.
fn label(entry: &Value) -> String {
    let kind = entry["kind"].as_str().unwrap_or_default();
    let base = match kind {
        "session" => "Session".to_owned(),
        "weekly_all" | "weekly_scoped" => "Weekly".to_owned(),
        "monthly_all" => "Monthly".to_owned(),
        "" => "Limit".to_owned(),
        other => {
            let spaced = other.replace('_', " ");
            let mut chars = spaced.chars();
            chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
        }
    };
    let scope = &entry["scope"];
    let parts: Vec<&str> = [&scope["model"]["display_name"], &scope["surface"]["display_name"]].into_iter().filter_map(Value::as_str).collect();
    if parts.is_empty() { base } else { format!("{base} · {}", parts.join(" / ")) }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use serde_json::json;

    use super::*;

    #[test]
    fn limits_read_from_the_endpoint() {
        let response = json!({"limits": [
            {"kind": "session", "percent": 31.0, "resets_at": "2026-12-02T12:09:00+00:00"},
            {"kind": "weekly_all", "percent": 91, "resets_at": "2026-12-03T05:59:00+00:00"},
            {"kind": "weekly_scoped", "percent": 22, "scope": {"model": {"display_name": "Fable"}}, "resets_at": "2026-12-03T05:59:00+00:00"},
            {"kind": "monthly_all"}]});
        let limits = limits_from_response(&response);
        assert_eq!(
            limits.iter().map(|limit| (limit.kind.as_str(), limit.label.as_str(), limit.percent)).collect::<Vec<_>>(),
            [("session", "Session", 31.0), ("weekly_all", "Weekly", 91.0), ("weekly_scoped", "Weekly · Fable", 22.0)]
        );
        assert_eq!(limits[1].resets_at, Some(1_796_277_540));
    }

    #[test]
    fn the_legacy_blocks_are_read_without_limits() {
        let limits = limits_from_response(&json!({"five_hour": {"utilization": 12.5, "resets_at": null}, "seven_day": {"utilization": 40}}));
        assert_eq!(limits.iter().map(|limit| (limit.kind.as_str(), limit.percent)).collect::<Vec<_>>(), [("session", 12.5), ("weekly_all", 40.0)]);
    }

    #[test]
    fn due_follows_the_interval_and_the_backoff() {
        let fresh = UsageFile { version: 1, fetched_at: Some(1000), ..Default::default() };
        assert!(due(None, 1000, 180));
        assert!(!due(Some(&fresh), 1179, 180));
        assert!(due(Some(&fresh), 1180, 180));
        let backing_off = UsageFile { retry_after: Some(2000), ..fresh.clone() };
        assert!(!due(Some(&backing_off), 1999, 180));
        assert!(due(Some(&backing_off), 2000, 180));
    }

    #[test]
    fn the_file_is_written_whole_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let shared = SharedPaths { dir: dir.path().join("claude-usage") };
        let file = UsageFile { version: 1, fetched_at: Some(5), response: Some(json!({"limits": []})), error: None, retry_after: None };
        file.write(&shared.file()).unwrap();
        assert_eq!(UsageFile::read(&shared.file()), Some(file));
        assert_eq!(std::fs::metadata(&shared.dir).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(std::fs::read_dir(&shared.dir).unwrap().count(), 1, "no temporary file left");
        std::fs::write(shared.file(), "not json").unwrap();
        assert_eq!(UsageFile::read(&shared.file()), None);
    }
}
