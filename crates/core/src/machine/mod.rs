//! The link between Kapelle and a Kapelle service on another machine: frames
//! on a byte stream and the messages that travel in them.

pub mod frame;
pub mod job;
pub mod link;
pub mod output;
pub mod serve;
pub mod server;
pub mod show_me;
pub mod status;
pub mod tools;
pub mod wire;

/// The version of the protocol this build speaks. Fields and variants are only ever added.
pub const PROTOCOL_VERSION: u32 = 1;
/// The most a frame may carry, so a broken peer can't make the other side allocate without end.
pub const MAX_FRAME: usize = 16 * 1024 * 1024;
/// The most job output that travels in one message.
pub const OUTPUT_PIECE: usize = 64 * 1024;
/// The most one read of job output returns.
pub const MAX_READ: usize = 1024 * 1024;
/// How long the PC's service remembers a call it has seen, so one sent again isn't run again: from
/// its result, or from its arrival if it has none. Longer than results are kept.
pub const CALL_ID_DAYS: u32 = 30;

/// What Test says of the invisible screen on the machine named `name`: whether it can have one
/// (`screen`, `None` from a Kapelle that doesn't say) and what it lacks (`screen_missing`).
pub fn screen_report(name: &str, screen: Option<bool>, missing: &[String]) -> String {
    let lacks = |what: &str| missing.iter().any(|missing| missing == what);
    match screen {
        None => format!("Invisible screen on {name}: unknown (its Kapelle is older)"),
        Some(true) => {
            let without: Vec<&str> = [("Xwayland", "Xwayland (no X11 apps)"), ("spectacle", "spectacle (no screenshots)")]
                .into_iter()
                .filter(|(program, _)| lacks(program))
                .map(|(_, said)| said)
                .collect();
            match without.as_slice() {
                [] => format!("Invisible screen on {name}: yes"),
                said => format!("Invisible screen on {name}: yes, without {}", said.join(" and ")),
            }
        }
        Some(false) => {
            let programs: Vec<&str> = ["kwin_wayland", "dbus-run-session"].into_iter().filter(|program| lacks(program)).collect();
            let why = match (programs.as_slice(), lacks("XDG_RUNTIME_DIR")) {
                ([], true) => "its service has no XDG_RUNTIME_DIR".to_owned(),
                (programs, false) => format!("{} not installed there", programs.join(" and ")),
                (programs, true) => format!("{} not installed there, and its service has no XDG_RUNTIME_DIR", programs.join(" and ")),
            };
            format!("Invisible screen on {name}: no — {why}; windows open on its own desktop")
        }
    }
}

/// What a computer's own machine service goes by in its Kapelle, among the machines' names: the
/// one that projects there with a screen run through (`Project::screen`). No machine in the
/// settings has it.
pub const OWN_MACHINE: &str = "this computer";

/// Whether `program` can be run: an executable file at its path, or on `PATH` if it is a bare name.
pub fn program_there(program: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    if program.contains('/') {
        std::fs::metadata(program).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    } else {
        on_path(program)
    }
}

/// Whether `program` is an executable file in one of `PATH`'s folders.
pub fn on_path(program: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let Some(path) = std::env::var_os("PATH") else { return false };
    std::env::split_paths(&path).filter(|dir| !dir.as_os_str().is_empty()).any(|dir| {
        std::fs::metadata(dir.join(program)).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_says_what_the_screen_lacks() {
        let missing = |names: &[&str]| names.iter().map(|name| name.to_string()).collect::<Vec<_>>();
        assert_eq!(screen_report("PC", None, &[]), "Invisible screen on PC: unknown (its Kapelle is older)");
        assert_eq!(screen_report("PC", Some(true), &[]), "Invisible screen on PC: yes");
        assert_eq!(screen_report("PC", Some(true), &missing(&["Xwayland"])), "Invisible screen on PC: yes, without Xwayland (no X11 apps)");
        assert_eq!(
            screen_report("PC", Some(true), &missing(&["Xwayland", "spectacle"])),
            "Invisible screen on PC: yes, without Xwayland (no X11 apps) and spectacle (no screenshots)"
        );
        assert_eq!(
            screen_report("PC", Some(false), &missing(&["kwin_wayland", "spectacle"])),
            "Invisible screen on PC: no — kwin_wayland not installed there; windows open on its own desktop"
        );
        assert_eq!(
            screen_report("PC", Some(false), &missing(&["kwin_wayland", "dbus-run-session", "XDG_RUNTIME_DIR"])),
            "Invisible screen on PC: no — kwin_wayland and dbus-run-session not installed there, and its service has no XDG_RUNTIME_DIR; windows open on its own desktop"
        );
        assert_eq!(screen_report("PC", Some(false), &missing(&["XDG_RUNTIME_DIR"])), "Invisible screen on PC: no — its service has no XDG_RUNTIME_DIR; windows open on its own desktop");
    }
}
