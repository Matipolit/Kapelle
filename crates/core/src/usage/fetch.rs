//! Fetching the reading: Claude Code's token, read from its credentials file and never written, and
//! `curl`, given the token on stdin so it is on no command line. A token about to expire, or one
//! the endpoint turns down, is refreshed by Claude Code itself (`claude auth status`), which saves
//! it with its own locking.

use std::fs::File;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::Value;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

#[cfg(test)]
use super::INTERVAL;
use super::{SharedPaths, UsageFile, due};
use crate::config::ensure_private_dir;

const URL: &str = "https://api.anthropic.com/api/oauth/usage";
const BETA: &str = "oauth-2025-04-20";
/// A token with less than this left, in seconds, is refreshed before it is used.
const REFRESH_MARGIN: i64 = 180;
/// How long `curl` may take, in seconds; it is given this, and is given up a little later.
const CURL_TIME: u64 = 15;
/// How long `claude auth status` may take.
const CLAUDE_TIME: Duration = Duration::from_secs(60);
/// How long nothing is fetched after a 429, and after any other failure, in seconds.
const RATE_LIMITED_PAUSE: i64 = 600;
const FAILED_PAUSE: i64 = 60;

/// What fetching takes.
#[derive(Clone, Debug)]
pub struct Fetcher {
    pub shared: SharedPaths,
    /// Claude Code's: `~/.claude/.credentials.json`. Only ever read.
    pub credentials: PathBuf,
    pub curl: PathBuf,
    /// The Claude Code that refreshes its token.
    pub claude: PathBuf,
}

/// The shared reading, fetched first if it is due (`interval` seconds old, and not backing off):
/// under the lock, and only if the other program didn't fetch it while this one waited for the
/// lock. `None` when Claude Code isn't signed in here (no credentials file).
pub async fn refresh_shared(fetcher: &Fetcher, now: impl Fn() -> i64, interval: i64) -> Option<UsageFile> {
    if !fetcher.credentials.exists() {
        return None;
    }
    let file = fetcher.shared.file();
    let before = UsageFile::read(&file);
    if !due(before.as_ref(), now(), interval) {
        return before;
    }
    let lock = match take_lock(fetcher.shared.lock()).await {
        Ok(lock) => lock,
        Err(err) => {
            log::warn!("usage: couldn't lock {}: {err}", fetcher.shared.lock().display());
            return before;
        }
    };
    let current = UsageFile::read(&file);
    if !due(current.as_ref(), now(), interval) {
        return current;
    }
    let fetched = fetch(fetcher, &now).await;
    let now = now();
    let mut next = current.unwrap_or_default();
    next.version = 1;
    match fetched {
        Ok(response) => {
            next = UsageFile { version: 1, fetched_at: Some(now), response: Some(response), error: None, retry_after: None };
        }
        Err(error) => {
            next.retry_after = Some(now + if error == "rate_limited" { RATE_LIMITED_PAUSE } else { FAILED_PAUSE });
            next.error = Some(error);
        }
    }
    if let Err(err) = next.write(&file) {
        log::warn!("usage: couldn't write {}: {err}", file.display());
    }
    drop(lock);
    Some(next)
}

/// The lock, taken on a thread of its own since `flock` waits; it is let go when the file closes.
async fn take_lock(path: PathBuf) -> std::io::Result<File> {
    if let Some(folder) = path.parent() {
        ensure_private_dir(folder)?;
    }
    crate::task::spawn_blocking(move || {
        use std::os::unix::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(&path)?;
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(file)
    })
    .await
    .map_err(std::io::Error::other)?
}

/// The endpoint's answer, or what went wrong as `UsageFile::error` says it.
async fn fetch(fetcher: &Fetcher, now: &impl Fn() -> i64) -> Result<Value, String> {
    let (mut token, expires) = read_token(&fetcher.credentials).ok_or("bad_credentials")?;
    if expires.is_some_and(|expires| expires - now() < REFRESH_MARGIN) {
        refresh_token(&fetcher.claude).await;
        (token, _) = read_token(&fetcher.credentials).ok_or("bad_credentials")?;
    }
    match ask(&fetcher.curl, &token).await? {
        Answer::Rejected => {
            refresh_token(&fetcher.claude).await;
            (token, _) = read_token(&fetcher.credentials).ok_or("bad_credentials")?;
            match ask(&fetcher.curl, &token).await? {
                Answer::Body(body) => Ok(body),
                Answer::Rejected => Err("unauthorized".into()),
            }
        }
        Answer::Body(body) => Ok(body),
    }
}

/// The access token and when it expires (unix seconds), from Claude Code's credentials.
fn read_token(path: &Path) -> Option<(String, Option<i64>)> {
    let credentials: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let oauth = &credentials["claudeAiOauth"];
    let token = oauth["accessToken"].as_str().filter(|token| !token.is_empty())?.to_owned();
    Some((token, oauth["expiresAt"].as_f64().map(|ms| (ms / 1000.0) as i64)))
}

/// Has Claude Code check its sign-in, which refreshes and saves the token. Best effort.
async fn refresh_token(claude: &Path) {
    let run = Command::new(claude).args(["auth", "status", "--json"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true).status();
    match tokio::time::timeout(CLAUDE_TIME, run).await {
        Ok(Ok(_)) => {}
        Ok(Err(err)) => log::warn!("usage: couldn't run {} to refresh the sign-in: {err}", claude.display()),
        Err(_) => log::warn!("usage: {} took too long to refresh the sign-in", claude.display()),
    }
}

enum Answer {
    Body(Value),
    /// 401 or 403: the token was turned down.
    Rejected,
}

/// One request, by `curl`: the headers on its stdin, the status after the body. `-q` first: the
/// user's `.curlrc` isn't read, so nothing there can make curl print the headers.
async fn ask(curl: &Path, token: &str) -> Result<Answer, String> {
    let mut child = Command::new(curl)
        .args(["-q", "--silent", "--show-error", "--max-time", &CURL_TIME.to_string(), "-H", "@-", "-w", "\n%{http_code}", URL])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|err| {
            log::warn!("usage: couldn't run {}: {err}", curl.display());
            "offline".to_owned()
        })?;
    let headers = format!(
        "Authorization: Bearer {token}\nanthropic-beta: {BETA}\nAccept: application/json\nUser-Agent: kapelle/{}\n",
        env!("CARGO_PKG_VERSION")
    );
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(headers.as_bytes()).await;
    }
    let output = match tokio::time::timeout(Duration::from_secs(CURL_TIME + 5), child.wait_with_output()).await {
        Ok(Ok(output)) => output,
        _ => return Err("offline".into()),
    };
    if !output.status.success() {
        log::info!("usage: curl failed: {}", String::from_utf8_lossy(&output.stderr).trim());
        return Err("offline".into());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let (body, status) = text.rsplit_once('\n').ok_or("parse")?;
    match status.trim().parse::<u16>().map_err(|_| "parse")? {
        200 => serde_json::from_str(body).map(Answer::Body).map_err(|_| "parse".into()),
        401 | 403 => Ok(Answer::Rejected),
        429 => Err("rate_limited".into()),
        status => Err(format!("http_{status}")),
    }
}

/// Runs `agy usage --json` and parses the quota buckets into `Limit`s.
pub async fn fetch_antigravity_limits(program: &Path) -> Result<Vec<super::Limit>, String> {
    let run = Command::new(program)
        .args(["usage", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(Duration::from_secs(30), run)
        .await
        .map_err(|_| "timeout".to_string())?
        .map_err(|err| err.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    let body: Value = serde_json::from_slice(&output.stdout).map_err(|err| err.to_string())?;
    Ok(super::antigravity_limits_from_response(&body))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::time::Duration;

    use serde_json::json;

    use super::*;

    const NOW: i64 = 1_796_000_000;

    /// A folder with stand-ins for `curl` and `claude`. `curl` answers `reply.<n>` on its `n`th run
    /// (the body, a line break, the status) and logs its arguments and stdin; `claude` logs its run
    /// and puts `new-credentials` in place when there is one.
    struct Stage {
        dir: tempfile::TempDir,
        fetcher: Fetcher,
    }

    impl Stage {
        fn new() -> Stage {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let script = |name: &str, body: String| {
                let path = root.join(name);
                std::fs::write(&path, format!("#!/bin/sh\n[ -n \"$STAGE_PROBE\" ] && exit 0\n{body}")).unwrap();
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
                runnable(&path);
                path
            };
            let d = root.display();
            let curl = script(
                "curl",
                format!(
                    "n=$(( $(cat {d}/curl.count 2>/dev/null || echo 0) + 1 ))\necho $n > {d}/curl.count\n\
                     echo \"$@\" >> {d}/curl.argv\ncat >> {d}/curl.stdin\nprintf '%s' \"$(cat {d}/reply.$n)\"\n"
                ),
            );
            let claude = script("claude", format!("echo \"$@\" >> {d}/claude.log\n[ -f {d}/new-credentials ] && cp {d}/new-credentials {d}/credentials.json\nexit 0\n"));
            let fetcher = Fetcher { shared: SharedPaths { dir: root.join("shared") }, credentials: root.join("credentials.json"), curl, claude };
            let stage = Stage { dir, fetcher };
            stage.credentials("tok", NOW + 3600);
            stage
        }

        fn path(&self, name: &str) -> std::path::PathBuf {
            self.dir.path().join(name)
        }

        fn credentials(&self, token: &str, expires: i64) {
            let body = json!({"claudeAiOauth": {"accessToken": token, "expiresAt": expires * 1000, "refreshToken": "keep"}});
            std::fs::write(&self.fetcher.credentials, body.to_string()).unwrap();
        }

        fn reply(&self, n: u32, body: &str, status: u16) {
            std::fs::write(self.path(&format!("reply.{n}")), format!("{body}\n{status}")).unwrap();
        }

        fn read(&self, name: &str) -> String {
            std::fs::read_to_string(self.path(name)).unwrap_or_default()
        }

        fn curl_runs(&self) -> usize {
            self.read("curl.count").trim().parse().unwrap_or(0)
        }

        fn shared(&self) -> Option<UsageFile> {
            UsageFile::read(&self.fetcher.shared.file())
        }

        async fn refresh(&self) -> Option<UsageFile> {
            refresh_shared(&self.fetcher, || NOW, INTERVAL).await
        }
    }

    const BODY: &str = r#"{"limits":[{"kind":"session","percent":31}]}"#;

    #[tokio::test]
    async fn a_fresh_file_is_used_without_fetching() {
        let stage = Stage::new();
        let fresh = UsageFile { version: 1, fetched_at: Some(NOW - 10), response: Some(json!({"limits": []})), error: None, retry_after: None };
        fresh.write(&stage.fetcher.shared.file()).unwrap();
        assert_eq!(stage.refresh().await, Some(fresh));
        assert_eq!(stage.curl_runs(), 0);
    }

    #[tokio::test]
    async fn a_due_file_is_fetched_and_written() {
        let stage = Stage::new();
        stage.reply(1, BODY, 200);
        let got = stage.refresh().await.unwrap();
        assert_eq!(got.response, Some(serde_json::from_str::<Value>(BODY).unwrap()));
        assert_eq!((got.version, got.fetched_at, got.error, got.retry_after), (1, Some(NOW), None, None));
        assert_eq!(stage.shared(), Some(UsageFile { version: 1, fetched_at: Some(NOW), response: got.response, error: None, retry_after: None }));
        assert_eq!(stage.read("claude.log"), "", "a good token isn't refreshed");
    }

    #[tokio::test]
    async fn the_token_goes_on_stdin_not_the_command_line() {
        let stage = Stage::new();
        stage.reply(1, BODY, 200);
        stage.refresh().await.unwrap();
        let argv = stage.read("curl.argv");
        assert!(!argv.contains("tok"), "{argv}");
        assert!(argv.starts_with("-q "), "the user's .curlrc is not read, so it can't make curl print the headers: {argv}");
        assert!(argv.contains("https://api.anthropic.com/api/oauth/usage"), "{argv}");
        let stdin = stage.read("curl.stdin");
        assert!(stdin.contains("Authorization: Bearer tok\n"), "{stdin}");
        assert!(stdin.contains("anthropic-beta: oauth-2025-04-20\n"), "{stdin}");
    }

    #[tokio::test]
    async fn a_token_near_expiry_is_refreshed_by_claude() {
        let stage = Stage::new();
        stage.credentials("old", NOW + 60);
        std::fs::write(stage.path("new-credentials"), json!({"claudeAiOauth": {"accessToken": "new", "expiresAt": (NOW + 28_800) * 1000}}).to_string()).unwrap();
        stage.reply(1, BODY, 200);
        assert!(stage.refresh().await.unwrap().error.is_none());
        assert_eq!(stage.read("claude.log"), "auth status --json\n");
        assert!(stage.read("curl.stdin").contains("Bearer new\n"));
    }

    #[tokio::test]
    async fn a_rejected_token_is_refreshed_once() {
        let stage = Stage::new();
        std::fs::write(stage.path("new-credentials"), json!({"claudeAiOauth": {"accessToken": "new", "expiresAt": (NOW + 28_800) * 1000}}).to_string()).unwrap();
        stage.reply(1, "{}", 401);
        stage.reply(2, BODY, 200);
        let got = stage.refresh().await.unwrap();
        assert_eq!(got.error, None);
        assert_eq!(stage.curl_runs(), 2);
        assert_eq!(stage.read("claude.log").lines().count(), 1);
    }

    #[tokio::test]
    async fn a_token_rejected_twice_is_unauthorized() {
        let stage = Stage::new();
        stage.reply(1, "{}", 401);
        stage.reply(2, "{}", 401);
        let got = stage.refresh().await.unwrap();
        assert_eq!((got.error.as_deref(), got.retry_after), (Some("unauthorized"), Some(NOW + 60)));
        assert_eq!(stage.curl_runs(), 2);
    }

    #[tokio::test]
    async fn a_failure_keeps_the_last_response() {
        let stage = Stage::new();
        let old = UsageFile { version: 1, fetched_at: Some(NOW - 500), response: Some(json!({"limits": [{"kind": "session", "percent": 5}]})), error: None, retry_after: None };
        old.write(&stage.fetcher.shared.file()).unwrap();
        stage.reply(1, "{}", 429);
        let got = stage.refresh().await.unwrap();
        assert_eq!(got, UsageFile { error: Some("rate_limited".into()), retry_after: Some(NOW + 600), ..old });
        assert_eq!(stage.shared(), Some(got));
    }

    #[tokio::test]
    async fn other_failures_back_off_a_minute() {
        let stage = Stage::new();
        stage.reply(1, "{}", 500);
        let got = stage.refresh().await.unwrap();
        assert_eq!((got.error.as_deref(), got.retry_after, got.response), (Some("http_500"), Some(NOW + 60), None));
        let stage = Stage::new();
        stage.reply(1, "not json", 200);
        assert_eq!(stage.refresh().await.unwrap().error.as_deref(), Some("parse"));
        let stage = Stage::new();
        // No reply: the stand-in prints nothing, as curl does when it can't connect.
        std::fs::write(&stage.fetcher.curl, "#!/bin/sh\ncat > /dev/null\nexit 7\n").unwrap();
        runnable(&stage.fetcher.curl);
        assert_eq!(stage.refresh().await.unwrap().error.as_deref(), Some("offline"));
    }

    #[tokio::test]
    async fn unreadable_credentials_are_bad_credentials() {
        let stage = Stage::new();
        std::fs::write(&stage.fetcher.credentials, "{").unwrap();
        let got = stage.refresh().await.unwrap();
        assert_eq!(got.error.as_deref(), Some("bad_credentials"));
        assert_eq!(stage.curl_runs(), 0);
    }

    #[tokio::test]
    async fn the_credentials_are_never_written() {
        let stage = Stage::new();
        stage.credentials("old", NOW + 60);
        let before = std::fs::read(&stage.fetcher.credentials).unwrap();
        stage.reply(1, BODY, 200);
        stage.refresh().await.unwrap();
        assert_eq!(std::fs::read(&stage.fetcher.credentials).unwrap(), before, "claude had nothing new to put there");
    }

    #[tokio::test]
    async fn a_fetch_done_while_waiting_for_the_lock_is_used() {
        let stage = Stage::new();
        stage.reply(1, BODY, 200);
        crate::config::ensure_private_dir(&stage.fetcher.shared.dir).unwrap();
        let held = lock_file(&stage.fetcher.shared.lock());
        let fetcher = stage.fetcher.clone();
        let waiting = crate::task::spawn(async move { refresh_shared(&fetcher, || NOW, INTERVAL).await });
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!waiting.is_finished(), "it waits for the lock");
        let theirs = UsageFile { version: 1, fetched_at: Some(NOW - 1), response: Some(json!({"limits": []})), error: None, retry_after: None };
        theirs.write(&stage.fetcher.shared.file()).unwrap();
        drop(held);
        assert_eq!(waiting.await.unwrap(), Some(theirs));
        assert_eq!(stage.curl_runs(), 0);
    }

    #[tokio::test]
    async fn no_credentials_is_none() {
        let stage = Stage::new();
        std::fs::remove_file(&stage.fetcher.credentials).unwrap();
        assert_eq!(stage.refresh().await, None);
        assert!(!Path::new(&stage.fetcher.shared.file()).exists());
    }

    /// Waits until a script just written can be run: while another test's thread forks, its child
    /// holds the script open for writing until it execs, and running it fails as busy.
    fn runnable(path: &Path) {
        for _ in 0..200 {
            match std::process::Command::new(path).env("STAGE_PROBE", "1").stdin(std::process::Stdio::null()).status() {
                Err(err) if err.raw_os_error() == Some(libc::ETXTBSY) => std::thread::sleep(Duration::from_millis(5)),
                done => {
                    done.unwrap();
                    return;
                }
            }
        }
        panic!("{} stayed busy", path.display());
    }

    /// The lock, held by the test as another program would hold it.
    fn lock_file(path: &Path) -> std::fs::File {
        use std::os::fd::AsRawFd;
        let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(path).unwrap();
        assert_eq!(unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) }, 0);
        file
    }
}
