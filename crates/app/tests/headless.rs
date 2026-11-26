//! `kapelle --headless`: the service without the window, for a machine
//! with no screen. It does nothing yet but start and stop cleanly; this
//! keeps the service free of anything that needs a display.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn headless_starts_and_stops_without_a_display() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_kapelle"))
        .args(["--headless", "--data", "t"])
        .env("XDG_DATA_HOME", dir.path().join("data"))
        .env("XDG_CONFIG_HOME", dir.path().join("config"))
        .env("XDG_RUNTIME_DIR", dir.path())
        // No `claude` here: asking for its models fails at once.
        .env("PATH", "/usr/bin:/bin")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DISPLAY")
        .env_remove("QT_QPA_PLATFORM")
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let database = dir.path().join("data/kapelle/profiles/t/kapelle.sqlite");
    let started = Instant::now();
    while !database.exists() {
        assert!(started.elapsed() < Duration::from_secs(5), "no database after 5 s");
        assert!(child.try_wait().unwrap().is_none(), "it ended by itself");
        std::thread::sleep(Duration::from_millis(20));
    }
    // A second one on the same data leaves it to the first, named the old way
    // (`--profile`, as an older Kapelle passes it).
    let second = Command::new(env!("CARGO_BIN_EXE_kapelle"))
        .args(["--headless", "--profile", "t"])
        .env("XDG_DATA_HOME", dir.path().join("data"))
        .env("XDG_CONFIG_HOME", dir.path().join("config"))
        .env("XDG_RUNTIME_DIR", dir.path())
        .env("PATH", "/usr/bin:/bin")
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(second.success());
    assert!(child.try_wait().unwrap().is_none());

    // SAFETY: a signal to a process we started and haven't waited for.
    unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
    let asked = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(asked.elapsed() < Duration::from_secs(5), "still running 5 s after SIGTERM");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(status.code(), Some(0));
}
