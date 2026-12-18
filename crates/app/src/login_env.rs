//! What the service started by its user unit takes from the user's login shell: the unit starts
//! with the session, or at boot where lingering is on, with systemd's few variables. Taking the
//! login shell's `PATH` and the rest finds `claude`, `codex` and `agy` as a terminal does.

use std::time::{Duration, Instant};

/// Variables of the shell's own process, not of the user's environment.
const OWN: &[&str] = &["PWD", "OLDPWD", "SHLVL", "_", "INVOCATION_ID", "JOURNAL_STREAM", "NOTIFY_SOCKET", "MANAGERPID", "SYSTEMD_EXEC_PID"];

/// How long the login shell has to say its environment.
const SHELL_WAIT: Duration = Duration::from_secs(10);

/// The variables in `env -0`'s output, but the shell's own.
pub fn parse(bytes: &[u8]) -> Vec<(String, String)> {
    bytes
        .split(|b| *b == 0)
        .filter_map(|entry| {
            let entry = std::str::from_utf8(entry).ok()?;
            let (name, value) = entry.split_once('=')?;
            (!name.is_empty() && !OWN.contains(&name)).then(|| (name.to_string(), value.to_string()))
        })
        .collect()
}

/// The user's login shell: `SHELL`, or the one the user database names.
fn shell() -> Option<String> {
    if let Ok(shell) = std::env::var("SHELL")
        && !shell.is_empty()
    {
        return Some(shell);
    }
    // SAFETY: getpwuid's result is read at once, on the only thread there is yet.
    unsafe {
        let entry = libc::getpwuid(libc::getuid());
        if entry.is_null() || (*entry).pw_shell.is_null() {
            return None;
        }
        Some(std::ffi::CStr::from_ptr((*entry).pw_shell).to_string_lossy().into_owned())
    }
}

/// What `command` writes to its output, once it has ended; `None` when that takes longer than
/// `wait`, and it is killed. The output is read as it comes: a login shell's environment can be
/// more than a pipe holds, and the shell would wait for room to write the rest.
fn output_within(command: &mut std::process::Command, wait: Duration) -> std::io::Result<Option<Vec<u8>>> {
    let mut child = command.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn()?;
    let until = Instant::now() + wait;
    if let Some(out) = child.stdout.take().and_then(|stdout| read_until(stdout, until)) {
        loop {
            match child.try_wait()? {
                Some(_) => return Ok(Some(out)),
                None if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
                None => break,
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    Ok(None)
}

/// All of `stdout`, up to where it is closed; `None` when that isn't before `until`, or it can't
/// be read.
fn read_until(mut stdout: std::process::ChildStdout, until: Instant) -> Option<Vec<u8>> {
    use std::io::{ErrorKind, Read};
    use std::os::fd::AsRawFd;
    let (mut out, mut chunk) = (Vec::new(), vec![0; 64 * 1024]);
    loop {
        let left = until.checked_duration_since(Instant::now()).filter(|left| !left.is_zero())?;
        let mut ready = libc::pollfd { fd: stdout.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: one pollfd, for a descriptor `stdout` holds open.
        let polled = unsafe { libc::poll(&mut ready, 1, left.as_millis().saturating_add(1).min(i32::MAX as u128) as i32) };
        if polled < 0 && std::io::Error::last_os_error().kind() != ErrorKind::Interrupted {
            return None;
        }
        if polled <= 0 {
            continue;
        }
        // Readable, or closed: this doesn't wait.
        match stdout.read(&mut chunk) {
            Ok(0) => return Some(out),
            Ok(n) => out.extend_from_slice(&chunk[..n]),
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
}

/// Takes the login shell's environment into this process's. Called first thing, while there is
/// only one thread.
pub fn take() {
    let Some(shell) = shell() else { return log::warn!("no login shell to take the environment from") };
    let out = match output_within(std::process::Command::new(&shell).args(["-l", "-c", "env -0"]), SHELL_WAIT) {
        Ok(Some(out)) => out,
        Ok(None) => return log::warn!("{shell} -l didn't say its environment in time; going on with systemd's"),
        Err(err) => return log::warn!("couldn't run {shell} for its environment: {err}"),
    };
    let vars = parse(&out);
    log::info!("took {} variables from {shell} -l", vars.len());
    for (name, value) in vars {
        // SAFETY: no other thread runs yet.
        unsafe { std::env::set_var(name, value) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn more_than_a_pipe_holds_is_read_whole() {
        // 64 KiB fills a pipe: the shell would wait for it to be read.
        let script = "head -c 1000000 /dev/zero | tr '\\0' x; printf 'LAST=1\\0'";
        let out = output_within(std::process::Command::new("sh").args(["-c", script]), Duration::from_secs(10)).unwrap().unwrap();
        assert_eq!(out.len(), 1_000_000 + "LAST=1\0".len());
        assert!(out.ends_with(b"xLAST=1\0"));
    }

    #[test]
    fn a_shell_that_doesnt_end_is_given_up_on() {
        let started = Instant::now();
        let out = output_within(std::process::Command::new("sh").args(["-c", "printf 'A=1\\0'; exec sleep 30"]), Duration::from_millis(200)).unwrap();
        assert_eq!(out, None);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn the_login_shell_says_the_environment() {
        let out = b"PATH=/home/me/.local/bin:/usr/bin\0PWD=/home/me\0SHLVL=2\0EQ=a=b=c\0MULTI=one\ntwo\0=nameless\0NOEQUALS\0_=/usr/bin/env\0";
        assert_eq!(
            parse(out),
            vec![
                ("PATH".to_string(), "/home/me/.local/bin:/usr/bin".to_string()),
                ("EQ".to_string(), "a=b=c".to_string()),
                ("MULTI".to_string(), "one\ntwo".to_string()),
            ]
        );
    }
}
