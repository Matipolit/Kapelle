//! "Show me": a job's command started again on its machine through waypipe, with its window on this
//! computer for the user to watch. It is not one of the agent's jobs: it runs as long as waypipe's
//! own ssh connection does (and Kapelle), in the job's project folder, with the PC user's login
//! environment.

use crate::shell::word;

/// What `sh -c` is given to run `command` in the folder `dir`, with the user's login environment.
pub fn script(dir: &str, command: &str) -> String {
    format!("cd -- {} && exec bash -lc {}", word(dir), word(command))
}

/// The program and arguments that start `command` in the folder `dir` on `destination` with its
/// window here: `waypipe --ssh-bin <ssh> ssh -o BatchMode=yes … <destination> sh -c 'cd <dir> &&
/// exec bash -lc <command>'`. ssh joins what follows the destination into one line for the PC's
/// shell, so it is one word, quoted for it.
pub fn command(waypipe: &str, ssh: &str, destination: &str, dir: &str, command: &str) -> Result<(String, Vec<String>), String> {
    if destination.is_empty() || destination.starts_with('-') {
        return Err(format!("\"{destination}\" isn't an ssh destination: it is a host name or an alias from ~/.ssh/config, and can't start with -."));
    }
    let inner = script(dir, command);
    let mut args: Vec<String> = ["--ssh-bin", ssh, "ssh", "-o", "BatchMode=yes", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=2"].iter().map(|arg| arg.to_string()).collect();
    args.extend([destination.to_owned(), format!("sh -c {}", word(&inner))]);
    Ok((waypipe.to_owned(), args))
}

/// Why "Show me" can't start an app of the machine named `name`, if it can't: waypipe isn't
/// installed here (`here`), or there, as the machine last said (`there`; `None`: it didn't say,
/// and it is tried). Empty when it can.
pub fn missing(name: &str, here: bool, there: Option<bool>) -> String {
    match (here, there) {
        (false, Some(false)) => format!("waypipe isn't installed on this computer or on {name}"),
        (false, _) => "waypipe isn't installed on this computer".to_owned(),
        (true, Some(false)) => format!("waypipe isn't installed on {name}"),
        (true, _) => String::new(),
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_option_is_no_destination_and_the_programs_are_the_ones_given() {
        assert!(command("waypipe", "ssh", "-oProxyCommand=x", "/w", "ls").is_err());
        let (program, args) = command("/opt/waypipe", "/usr/local/bin/ssh", "pc", "/w", "ls").unwrap();
        assert_eq!(program, "/opt/waypipe");
        assert_eq!(args[..2], ["--ssh-bin", "/usr/local/bin/ssh"]);
    }

    /// The script, run here: it starts in the folder, with the command's own quoting kept.
    #[test]
    fn the_script_runs_the_command_in_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("it's here");
        std::fs::create_dir(&folder).unwrap();
        let (_, args) = command("waypipe", "ssh", "pc", folder.to_str().unwrap(), "pwd; echo \"$((1 + 2))\" 'a  b'").unwrap();
        let out = std::process::Command::new("sh").args(["-c", &args[10]]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), format!("{}\n3 a  b\n", folder.display()));
    }

    #[test]
    fn what_is_missing_for_show_me() {
        assert_eq!(missing("PC", true, Some(true)), "");
        assert_eq!(missing("PC", true, None), "");
        assert_eq!(missing("PC", false, Some(true)), "waypipe isn't installed on this computer");
        assert_eq!(missing("PC", true, Some(false)), "waypipe isn't installed on PC");
        assert_eq!(missing("PC", false, Some(false)), "waypipe isn't installed on this computer or on PC");
    }
}
