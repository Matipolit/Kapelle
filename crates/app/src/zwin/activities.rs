//! Plasma's current activity, for profiles that follow it, without Qt: asked once with `gdbus
//! call`, then followed with `gdbus monitor` on the activity manager, a thread reading its lines.
//! Without an activity manager (another desktop, no session bus) nothing is heard, and profiles
//! stay as picked.

use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

use zax::Cx;

use super::state::Shared;

const DEST: &str = "org.kde.ActivityManager";
const PATH: &str = "/ActivityManager/Activities";

/// From here on, `win` hears of the current activity and each change to another.
pub fn follow(cx: &mut Cx, win: &Shared) {
    let hearer = win.clone();
    let sender = cx.channel(move |activity: String| hearer.activity_changed(activity));
    let spawned = std::thread::Builder::new().name("kapelle-activities".into()).spawn(move || {
        let current = Command::new("gdbus").args(["call", "--session", "--dest", DEST, "--object-path", PATH, "--method", "org.kde.ActivityManager.Activities.CurrentActivity"]).stderr(Stdio::null()).output();
        if let Some(activity) = current.ok().filter(|out| out.status.success()).and_then(|out| quoted(&String::from_utf8_lossy(&out.stdout))) {
            sender.send(activity);
        }
        let mut monitor = Command::new("gdbus");
        monitor.args(["monitor", "--session", "--dest", DEST, "--object-path", PATH]).stdout(Stdio::piped()).stderr(Stdio::null());
        // It ends with Kapelle.
        // SAFETY: prctl only sets a flag of the child about to exec.
        unsafe {
            monitor.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
        let Ok(mut child) = monitor.spawn() else { return };
        let Some(out) = child.stdout.take() else { return };
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if line.contains("CurrentActivityChanged")
                && let Some(activity) = quoted(&line)
                && !sender.send(activity)
            {
                break;
            }
        }
        let _ = child.kill();
        let _ = child.wait();
    });
    if let Err(err) = spawned {
        log::warn!("couldn't follow Plasma's activities: {err}");
    }
}

/// The first single-quoted string in a gdbus line: `('id',)` → `id`.
fn quoted(line: &str) -> Option<String> {
    let start = line.find('\'')? + 1;
    let end = start + line[start..].find('\'')?;
    Some(line[start..end].to_string()).filter(|id| !id.is_empty())
}

#[cfg(test)]
mod tests {
    use super::quoted;

    #[test]
    fn activities_are_read_from_gdbus_lines() {
        assert_eq!(quoted("('32f76e9b-7bbf',)\n").as_deref(), Some("32f76e9b-7bbf"));
        assert_eq!(quoted("/ActivityManager/Activities: org.kde.ActivityManager.Activities.CurrentActivityChanged ('abc',)").as_deref(), Some("abc"));
        assert_eq!(quoted("()"), None);
    }
}
