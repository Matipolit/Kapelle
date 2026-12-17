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

/// Takes the login shell's environment into this process's. Called first thing, while there is
/// only one thread.
pub fn take() {
    let Some(shell) = shell() else { return log::warn!("no login shell to take the environment from") };
    let child = std::process::Command::new(&shell)
        .args(["-l", "-c", "env -0"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(err) => return log::warn!("couldn't run {shell} for its environment: {err}"),
    };
    let until = Instant::now() + SHELL_WAIT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return log::warn!("{shell} -l didn't say its environment in time; going on with systemd's");
            }
        }
    }
    let mut out = Vec::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = std::io::Read::read_to_end(&mut stdout, &mut out);
    }
    let vars = parse(&out);
    log::info!("took {} variables from {shell} -l", vars.len());
    for (name, value) in vars {
        if name.contains('\0') || value.contains('\0') {
            continue;
        }
        // SAFETY: no other thread runs yet.
        unsafe { std::env::set_var(name, value) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
