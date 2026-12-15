//! The invisible screen of a project on this machine: a KWin with no monitor (`kwin_wayland
//! --virtual`) that the agent's apps open their windows on, and that can be screenshotted without
//! touching the desktop.
//!
//! The service binds the screen's sockets itself, a Wayland socket in the runtime folder and an X
//! display (`/tmp/.X11-unix/X<n>` and its abstract twin, with a lock file and an Xauthority file of
//! its own), so jobs know where the screen is before anything runs on it. KWin is started only when
//! an app first connects to one of them ([`Screen::wanted`]): it is handed the sockets
//! (`--wayland-fd`, `--xwayland-fd`, as KWin's own wrapper does) and takes the connection waiting
//! there, and starts Xwayland when an X client comes. It runs in its own D-Bus session
//! (`dbus-run-session`), with the desktop's variables removed, in a session of its own (`setsid`),
//! so stopping it kills every process of that session ([`kill_session`]): KWin, Xwayland, the
//! private bus and what the bus started (a `knighttimed` outlived the spike by two hours).
//!
//! The private session has folders of its own for settings, state and data (`XDG_CONFIG_HOME` and
//! the like), and so has spectacle: run as the user with theirs, a virtual KWin and the services
//! its bus starts write the desktop's settings (`kwinoutputconfig.json` gained a `Virtual-0`
//! output, `kglobalshortcutsrc` and `gtkrc` were rewritten). It runs without a lock screen, which
//! would cover the screen after the idle timeout, global shortcuts or activities.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::os::fd::{AsFd, AsRawFd, OwnedFd, RawFd};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{SocketAddr, UnixListener};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::io::Interest;
use tokio::io::unix::AsyncFd;

use crate::remote::on_path;

pub const WIDTH: u32 = 1920;
pub const HEIGHT: u32 = 1080;
/// The first X display number tried: below are the desktops' (`:0`, `:1`, …).
const FIRST_DISPLAY: u32 = 10;
const LAST_DISPLAY: u32 = 99;
/// From SIGTERM to SIGKILL when a screen's session is stopped.
const KILL_GRACE: Duration = Duration::from_secs(2);
/// How long spectacle may take for a screenshot; with no pointer, `-u` was seen to wait 20 s.
const SHOT_TIMEOUT: Duration = Duration::from_secs(20);
/// The desktop's variables, which the screen's KWin must not see: it would talk to the desktop's
/// compositor, X server or bus.
pub const DESKTOP_VARS: &[&str] = &["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY", "XAUTHORITY", "DBUS_SESSION_BUS_ADDRESS", "KDE_FULL_SESSION", "XDG_CURRENT_DESKTOP", "XDG_SESSION_TYPE"];
/// Xauthority's family for any address, and the cookie's kind.
const FAMILY_WILD: u16 = 0xffff;
const COOKIE_NAME: &[u8] = b"MIT-MAGIC-COOKIE-1";

/// What this machine has for an invisible screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Support {
    pub kwin: bool,
    pub dbus_run_session: bool,
    pub xwayland: bool,
    pub spectacle: bool,
    /// `XDG_RUNTIME_DIR` is set: the Wayland socket goes there.
    pub runtime_dir: bool,
}

impl Support {
    /// Looks on `PATH`.
    pub fn probe() -> Support {
        Support {
            kwin: on_path("kwin_wayland"),
            dbus_run_session: on_path("dbus-run-session"),
            xwayland: on_path("Xwayland"),
            spectacle: on_path("spectacle"),
            runtime_dir: std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|dir| !dir.is_empty()),
        }
    }

    /// Everything there.
    pub fn all() -> Support {
        Support { kwin: true, dbus_run_session: true, xwayland: true, spectacle: true, runtime_dir: true }
    }

    /// Whether a screen can be had: KWin, a D-Bus session for it, and a runtime folder.
    pub fn usable(&self) -> bool {
        self.kwin && self.dbus_run_session && self.runtime_dir
    }

    /// What is missing, as `MachineStatus::screen_missing` names it: programs by name, and
    /// `XDG_RUNTIME_DIR`.
    pub fn missing(&self) -> Vec<String> {
        let named = [
            (self.kwin, "kwin_wayland"),
            (self.dbus_run_session, "dbus-run-session"),
            (self.runtime_dir, "XDG_RUNTIME_DIR"),
            (self.xwayland, "Xwayland"),
            (self.spectacle, "spectacle"),
        ];
        named.into_iter().filter(|(there, _)| !there).map(|(_, name)| name.to_owned()).collect()
    }
}

/// Where a screen's sockets and files go, and what runs it.
#[derive(Clone, Debug)]
pub struct ScreenConfig {
    /// `XDG_RUNTIME_DIR`: the Wayland socket's folder, as `WAYLAND_DISPLAY` names it.
    pub runtime_dir: PathBuf,
    /// A private folder for the Xauthority file, the bus's address and KWin's log.
    pub files: PathBuf,
    /// Where X display sockets are (`/tmp/.X11-unix`); `None`: the screen has no X display.
    pub x11_dir: Option<PathBuf>,
    /// Where X lock files are (`/tmp`).
    pub lock_dir: PathBuf,
    pub kwin: String,
    pub dbus_run_session: String,
    pub width: u32,
    pub height: u32,
}

impl ScreenConfig {
    /// The real places and programs; `None` without `XDG_RUNTIME_DIR`. With `xwayland` false the
    /// screen has no X display.
    pub fn new(files: PathBuf, xwayland: bool) -> Option<ScreenConfig> {
        let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty())?;
        Some(ScreenConfig {
            runtime_dir: PathBuf::from(runtime_dir),
            files,
            x11_dir: xwayland.then(|| PathBuf::from("/tmp/.X11-unix")),
            lock_dir: PathBuf::from("/tmp"),
            kwin: "kwin_wayland".into(),
            dbus_run_session: "dbus-run-session".into(),
            width: WIDTH,
            height: HEIGHT,
        })
    }
}

/// An X display the screen holds: its number, its sockets and its lock file.
struct XDisplay {
    number: u32,
    socket: UnixListener,
    /// The same socket's abstract twin, which X clients try first.
    abstract_socket: UnixListener,
    path: PathBuf,
    lock: PathBuf,
    xauthority: PathBuf,
}

/// A project's invisible screen: its sockets, always, and its KWin once an app needed it.
pub struct Screen {
    /// `kapelle-screen-<n>`: `WAYLAND_DISPLAY`.
    name: String,
    wayland: UnixListener,
    wayland_path: PathBuf,
    /// The Wayland socket's lock (`<socket>.lock`, held with `flock` while open).
    wayland_lock: (PathBuf, File),
    x: Option<XDisplay>,
    /// Where the private bus's address is written as KWin starts.
    bus_file: PathBuf,
    /// The private session's own settings, state and data folders' parent.
    home: PathBuf,
    log: PathBuf,
    /// KWin's session (the pid of `dbus-run-session`, which leads it), while it runs.
    session: Option<i32>,
}

impl Screen {
    /// Binds a new screen's sockets: the first free `kapelle-screen-<n>` and, if the config has an
    /// X folder, the first free X display from `:10` (one that can't be had leaves the screen
    /// without X, which is logged). Nothing runs yet.
    pub fn open(config: &ScreenConfig) -> io::Result<Screen> {
        crate::config::ensure_private_dir(&config.files)?;
        let (n, wayland_lock) = (1..1000)
            .find_map(|n| {
                let lock = config.runtime_dir.join(format!("kapelle-screen-{n}.lock"));
                lock_file(&lock).map(|file| (n, (lock, file)))
            })
            .ok_or_else(|| io::Error::other("no free kapelle-screen socket name"))?;
        let name = format!("kapelle-screen-{n}");
        let wayland_path = config.runtime_dir.join(&name);
        remove_if_there(&wayland_path)?;
        let wayland = UnixListener::bind(&wayland_path)?;
        let x = match &config.x11_dir {
            Some(dir) => match x_display(dir, &config.lock_dir, &config.files, &name) {
                Ok(x) => Some(x),
                Err(err) => {
                    log::warn!("remote: the invisible screen {name} has no X display, so X11 apps can't open on it: {err}");
                    None
                }
            },
            None => None,
        };
        Ok(Screen {
            bus_file: config.files.join(format!("{name}.bus")),
            home: config.files.join(format!("{name}.home")),
            log: config.files.join(format!("{name}.log")),
            name,
            wayland,
            wayland_path,
            wayland_lock,
            x,
            session: None,
        })
    }

    /// `WAYLAND_DISPLAY`.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// `DISPLAY`, if the screen has an X display.
    pub fn display(&self) -> Option<String> {
        self.x.as_ref().map(|x| format!(":{}", x.number))
    }

    /// What a job's environment gets for the screen: set, and removed (the desktop's X display, when
    /// the screen has none, so an X11 app doesn't open there instead).
    pub fn job_env(&self) -> (Vec<(String, String)>, Vec<&'static str>) {
        let mut set = vec![("WAYLAND_DISPLAY".to_owned(), self.name.clone())];
        match &self.x {
            Some(x) => {
                set.push(("DISPLAY".into(), format!(":{}", x.number)));
                set.push(("XAUTHORITY".into(), x.xauthority.to_string_lossy().into_owned()));
                (set, Vec::new())
            }
            None => (set, vec!["DISPLAY", "XAUTHORITY"]),
        }
    }

    pub fn is_running(&self) -> bool {
        self.session.is_some()
    }

    /// Resolves when an app connects to one of the screen's sockets while KWin isn't running: the
    /// connection waits there until KWin takes it. Holds copies of the sockets, so it may outlive
    /// nothing: drop it before the screen. Must be polled on a tokio runtime.
    pub fn wanted(&self) -> io::Result<impl Future<Output = ()> + 'static> {
        let mut fds = vec![self.wayland.as_fd().try_clone_to_owned()?];
        if let Some(x) = &self.x {
            fds.push(x.socket.as_fd().try_clone_to_owned()?);
            fds.push(x.abstract_socket.as_fd().try_clone_to_owned()?);
        }
        // SAFETY: each AsyncFd owns its copy, which stays open and the same until it is dropped.
        let watched = fds.into_iter().map(|fd| unsafe { AsyncFd::register_with_interest(fd, Interest::READABLE) }.map_err(io::Error::from)).collect::<io::Result<Vec<AsyncFd<OwnedFd>>>>()?;
        Ok(async move {
            std::future::poll_fn(|cx| {
                // Readiness isn't cleared: the connection is KWin's to take.
                if watched.iter().any(|fd| fd.poll_read_ready(cx).is_ready()) { std::task::Poll::Ready(()) } else { std::task::Poll::Pending }
            })
            .await
        })
    }

    /// The program and arguments that start KWin for this screen: `dbus-run-session -- sh -c
    /// <script>`, the script writing the private bus's address to `bus_file` and then becoming
    /// KWin, given the sockets by number.
    pub fn command(&self, config: &ScreenConfig) -> (String, Vec<String>) {
        let mut kwin = vec![
            config.kwin.clone(),
            "--virtual".into(),
            "--width".into(),
            config.width.to_string(),
            "--height".into(),
            config.height.to_string(),
            "--wayland-fd".into(),
            self.wayland.as_raw_fd().to_string(),
            "--socket".into(),
            self.name.clone(),
            "--no-lockscreen".into(),
            "--no-global-shortcuts".into(),
            "--no-kactivities".into(),
        ];
        if let Some(x) = &self.x {
            kwin.extend([
                "--xwayland".into(),
                "--xwayland-fd".into(),
                x.socket.as_raw_fd().to_string(),
                "--xwayland-fd".into(),
                x.abstract_socket.as_raw_fd().to_string(),
                "--xwayland-display".into(),
                format!(":{}", x.number),
                "--xwayland-xauthority".into(),
                x.xauthority.to_string_lossy().into_owned(),
            ]);
        }
        let kwin: Vec<String> = kwin.iter().map(|arg| quote(arg)).collect();
        let script = format!("printf '%s' \"$DBUS_SESSION_BUS_ADDRESS\" > {} && exec {}", quote(&self.bus_file.to_string_lossy()), kwin.join(" "));
        (config.dbus_run_session.clone(), vec!["--".into(), "sh".into(), "-c".into(), script])
    }

    /// The sockets KWin is handed.
    fn fds(&self) -> Vec<RawFd> {
        let mut fds = vec![self.wayland.as_raw_fd()];
        if let Some(x) = &self.x {
            fds.extend([x.socket.as_raw_fd(), x.abstract_socket.as_raw_fd()]);
        }
        fds
    }

    /// Starts KWin, in a session of its own, with the desktop's variables removed; its output goes
    /// to its log. The child is the caller's to wait for; [`Screen::ended`] says it has gone.
    pub fn start(&mut self, config: &ScreenConfig) -> io::Result<tokio::process::Child> {
        let _ = std::fs::remove_file(&self.bus_file);
        let log = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&self.log)?;
        let (program, args) = self.command(config);
        let mut command = tokio::process::Command::new(&program);
        command.args(&args).stdin(Stdio::null()).stdout(log.try_clone()?).stderr(log);
        for var in DESKTOP_VARS {
            command.env_remove(var);
        }
        command.envs(private_folders(&self.home)?);
        let fds = self.fds();
        // SAFETY: only async-signal-safe calls (setsid, fcntl) between fork and exec.
        unsafe {
            command.pre_exec(move || {
                if libc::setsid() < 0 {
                    return Err(io::Error::last_os_error());
                }
                // The sockets are passed by number: they stay open across exec.
                for &fd in &fds {
                    if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }
        let child = command.spawn().map_err(|err| io::Error::new(err.kind(), format!("Couldn't start {program}: {err}")))?;
        self.session = child.id().and_then(|pid| i32::try_from(pid).ok());
        // For a later service, should this one die without stopping it.
        if let Some(pid) = self.session
            && let Some(start) = super::jobs::start_time(pid)
            && let Err(err) = std::fs::write(self.session_file(), format!("{pid} {start}\n"))
        {
            log::warn!("remote: couldn't note the invisible screen's session: {err}");
        }
        log::info!("remote: the invisible screen {} started (session {:?})", self.name, self.session);
        Ok(child)
    }

    /// KWin's session leader ended (it crashed, or was stopped): what is left of its session is
    /// the returned session's, to kill off the service's task. The sockets stay, for the next start.
    pub fn ended(&mut self) -> Option<i32> {
        let _ = std::fs::remove_file(self.session_file());
        self.session.take()
    }

    fn session_file(&self) -> PathBuf {
        self.bus_file.with_extension("session")
    }

    /// Turns away the apps waiting on the screen's sockets, when KWin couldn't start: their
    /// connections close, rather than wait for ever.
    pub fn refuse_waiting(&self) {
        let mut listeners = vec![&self.wayland];
        if let Some(x) = &self.x {
            listeners.extend([&x.socket, &x.abstract_socket]);
        }
        for listener in listeners {
            if listener.set_nonblocking(true).is_ok() {
                while listener.accept().is_ok() {}
                let _ = listener.set_nonblocking(false);
            }
        }
    }

    /// The private bus's address, once KWin's session has written it.
    pub fn bus(&self) -> Option<String> {
        read_bus(&self.bus_file)
    }

    /// Where a screenshot of this screen finds what it needs, once KWin is up.
    pub fn shot_source(&self) -> ShotSource {
        ShotSource { bus_file: self.bus_file.clone(), name: self.name.clone(), home: self.home.clone() }
    }

    /// The last lines of KWin's log, for saying why it didn't start.
    pub fn log_tail(&self) -> String {
        let text = std::fs::read_to_string(&self.log).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        lines[lines.len().saturating_sub(5)..].join("\n")
    }
}

impl Drop for Screen {
    /// Kills KWin's session if it runs, and removes the sockets and files. Blocks for up to
    /// `KILL_GRACE` while the session ends.
    fn drop(&mut self) {
        if let Some(session) = self.session.take() {
            kill_session(session);
        }
        for path in [&self.wayland_path, &self.bus_file, &self.session_file(), &self.wayland_lock.0] {
            let _ = std::fs::remove_file(path);
        }
        let _ = std::fs::remove_dir_all(&self.home);
        if let Some(x) = &self.x {
            for path in [&x.path, &x.lock, &x.xauthority] {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

/// The settings, state and data folders of a private session in `home`, made if missing, as the
/// variables that name them.
pub fn private_folders(home: &Path) -> io::Result<Vec<(String, String)>> {
    crate::config::ensure_private_dir(home)?;
    let mut vars = Vec::new();
    for (var, folder) in [("XDG_CONFIG_HOME", "config"), ("XDG_STATE_HOME", "state"), ("XDG_DATA_HOME", "data")] {
        let path = home.join(folder);
        crate::config::ensure_private_dir(&path)?;
        vars.push((var.to_owned(), path.to_string_lossy().into_owned()));
    }
    Ok(vars)
}

fn read_bus(file: &Path) -> Option<String> {
    std::fs::read_to_string(file).ok().filter(|bus| !bus.is_empty())
}

/// A running screen's bus and display, for a screenshot taken off the service's task.
#[derive(Clone, Debug)]
pub struct ShotSource {
    bus_file: PathBuf,
    name: String,
    home: PathBuf,
}

impl ShotSource {
    /// What spectacle needs to shoot the screen, its bus and display with the desktop's removed;
    /// waits up to `wait` for KWin's session to write its bus's address. Blocks.
    pub fn env(&self, wait: Duration) -> Option<ShotEnv> {
        let deadline = Instant::now() + wait;
        let bus = loop {
            match read_bus(&self.bus_file) {
                Some(bus) => break bus,
                None if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
                None => return None,
            }
        };
        let mut set = vec![("DBUS_SESSION_BUS_ADDRESS".to_owned(), bus), ("WAYLAND_DISPLAY".into(), self.name.clone()), ("QT_QPA_PLATFORM".into(), "wayland".into())];
        set.extend(private_folders(&self.home).ok()?);
        Some(ShotEnv { set, remove: DESKTOP_VARS.to_vec() })
    }
}

/// Kills the screens' sessions a service that died left running: each noted in a `.session` file
/// in `config.files`, if its leader is still the process noted (by its start time). The folder is
/// the profile's, whose service is this one: called before it makes a screen, every one noted is
/// a dead service's (the sockets' names, and so their locks, are shared with other profiles').
/// Blocks while they end.
pub fn sweep_stale(config: &ScreenConfig) {
    let Ok(entries) = std::fs::read_dir(&config.files) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()).and_then(|name| name.strip_suffix(".session")) else { continue };
        let noted = std::fs::read_to_string(&path).unwrap_or_default();
        let mut fields = noted.split_whitespace().map(str::parse::<u64>);
        if let (Some(Ok(pid)), Some(Ok(start))) = (fields.next(), fields.next())
            && let Ok(pid) = i32::try_from(pid)
            && super::jobs::start_time(pid) == Some(start)
        {
            log::info!("remote: the invisible screen {name} was left running by a service that ended; it is stopped");
            kill_session(pid);
        }
        let _ = std::fs::remove_file(&path);
    }
}

/// The environment a screenshot runs in: these set, these removed.
#[derive(Clone, Debug, PartialEq)]
pub struct ShotEnv {
    pub set: Vec<(String, String)>,
    pub remove: Vec<&'static str>,
}

impl ShotEnv {
    /// The service's own environment: the desktop's, when there is no invisible screen; spectacle's
    /// settings and state go in `home`, not the desktop's.
    pub fn desktop(home: &Path) -> io::Result<ShotEnv> {
        Ok(ShotEnv { set: private_folders(home)?, remove: Vec::new() })
    }
}

/// What to shoot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shot {
    Screen,
    /// The active window, with its frame.
    ActiveWindow,
}

/// spectacle's arguments for `shot`, written to `out`: in the background (`-b`), without a
/// notification (`-n`).
pub fn spectacle_args(shot: Shot, out: &Path) -> Vec<OsString> {
    let what = match shot {
        Shot::Screen => "-f",
        Shot::ActiveWindow => "-a",
    };
    ["-b", "-n", what, "-o"].into_iter().map(OsString::from).chain([out.as_os_str().to_owned()]).collect()
}

/// Takes a screenshot with `spectacle` into `out` and gives its bytes; the file goes. Waits up to
/// `SHOT_TIMEOUT`. Blocks: run it off the service's task.
pub fn screenshot(spectacle: &str, env: &ShotEnv, shot: Shot, out: &Path) -> Result<Vec<u8>, String> {
    let _ = std::fs::remove_file(out);
    let mut command = std::process::Command::new(spectacle);
    command.args(spectacle_args(shot, out)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    for var in &env.remove {
        command.env_remove(var);
    }
    command.envs(env.set.iter().map(|(k, v)| (k, v)));
    let mut child = command.spawn().map_err(|err| match err.kind() {
        io::ErrorKind::NotFound => format!("{spectacle} isn't installed on this machine, so no screenshot can be taken."),
        _ => format!("Couldn't start {spectacle}: {err}"),
    })?;
    let mut stderr = child.stderr.take();
    let reading = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(stderr) = stderr.as_mut() {
            let _ = stderr.read_to_string(&mut text);
        }
        text
    });
    let deadline = Instant::now() + SHOT_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = std::fs::remove_file(out);
                return Err(format!("{spectacle} took more than {} s, so it was stopped.", SHOT_TIMEOUT.as_secs()));
            }
            Err(err) => return Err(format!("Couldn't wait for {spectacle}: {err}")),
        }
    };
    let said = reading.join().unwrap_or_default();
    let bytes = std::fs::read(out);
    let _ = std::fs::remove_file(out);
    match bytes {
        Ok(bytes) if !bytes.is_empty() => Ok(bytes),
        _ => {
            // Its own lines about OCR and the like say nothing of why: the last few are kept.
            let lines: Vec<&str> = said.lines().filter(|line| !line.contains("Tesseract")).collect();
            let said = lines[lines.len().saturating_sub(3)..].join("\n");
            Err(format!("{spectacle} took no screenshot ({status}){}", if said.is_empty() { String::new() } else { format!(": {said}") }))
        }
    }
}

/// Kills every process of the session `session`: SIGTERM, then SIGKILL to what is left after
/// `KILL_GRACE`. Processes a session's bus started have another parent but the same session.
/// Blocks while it waits.
pub fn kill_session(session: i32) {
    kill_sessions(&[session]);
}

/// [`kill_session`] for several sessions at once, with one grace for all.
pub fn kill_sessions(sessions: &[i32]) {
    let own = own_session();
    let sessions: Vec<i32> = sessions.iter().copied().filter(|&session| session > 1 && session != own).collect();
    let members = || sessions.iter().flat_map(|&session| session_members(session)).collect::<Vec<i32>>();
    let first = members();
    if first.is_empty() {
        return;
    }
    for &pid in &first {
        signal(pid, libc::SIGTERM);
    }
    let deadline = Instant::now() + KILL_GRACE;
    while Instant::now() < deadline {
        if members().is_empty() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let left = members();
    log::info!("remote: {} processes of invisible screens' sessions outlived SIGTERM, so they are killed", left.len());
    for pid in left {
        signal(pid, libc::SIGKILL);
    }
}

/// The processes whose session is `session`.
pub fn session_members(session: i32) -> Vec<i32> {
    let Ok(entries) = std::fs::read_dir("/proc") else { return Vec::new() };
    entries
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<i32>().ok())
        .filter(|&pid| session_of(pid) == Some(session))
        .collect()
}

/// Field 6 of `/proc/<pid>/stat`: the session id. Fields are counted from the command name's
/// closing parenthesis, as the name may hold anything.
fn session_of(pid: i32) -> Option<i32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    // State, ppid, pgrp, session.
    let state = *fields.first()?;
    // A zombie is gone already, waiting for its parent.
    if state == "Z" {
        return None;
    }
    fields.get(3)?.parse().ok()
}

fn own_session() -> i32 {
    // SAFETY: getsid(0) only reads this process's session id.
    unsafe { libc::getsid(0) }
}

fn signal(pid: i32, signal: i32) {
    if pid > 1 {
        // SAFETY: a signal to one process of the screen's session.
        unsafe {
            libc::kill(pid, signal);
        }
    }
}

/// Opens and locks `path` with `flock`; `None` if another holds it.
fn lock_file(path: &Path) -> Option<File> {
    let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).mode(0o600).open(path).ok()?;
    // SAFETY: flock on a descriptor this function owns.
    (unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0).then_some(file)
}

fn remove_if_there(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

/// Takes the first free X display from `FIRST_DISPLAY`: its lock file (`.X<n>-lock` in `lock_dir`,
/// this process's pid in it, as X servers write theirs), its socket in `dir` and the socket's
/// abstract twin, and an Xauthority file in `files` with a new cookie.
fn x_display(dir: &Path, lock_dir: &Path, files: &Path, name: &str) -> io::Result<XDisplay> {
    if !dir.is_dir() {
        std::fs::create_dir(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o1777))?;
    }
    for number in FIRST_DISPLAY..=LAST_DISPLAY {
        let lock = lock_dir.join(format!(".X{number}-lock"));
        if !take_x_lock(&lock)? {
            continue;
        }
        let path = dir.join(format!("X{number}"));
        // The abstract socket first: if another X server has it, its socket file is left alone.
        let abstract_socket = match SocketAddr::from_abstract_name(path.as_os_str().as_encoded_bytes()).and_then(|name| UnixListener::bind_addr(&name)) {
            Ok(socket) => socket,
            Err(err) => {
                log::debug!("remote: X display :{number} can't be had: {err}");
                let _ = std::fs::remove_file(&lock);
                continue;
            }
        };
        // A file there that can't be replaced (another user's, in a sticky folder): the next.
        let socket = match remove_if_there(&path).and_then(|()| UnixListener::bind(&path)) {
            Ok(socket) => socket,
            Err(err) => {
                log::debug!("remote: X display :{number}'s socket can't be made: {err}");
                let _ = std::fs::remove_file(&lock);
                continue;
            }
        };
        let xauthority = files.join(format!("{name}.xauth"));
        let mut cookie = [0u8; 16];
        cookie.copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        if let Err(err) = write_private(&xauthority, &xauthority_entry(number, &cookie)) {
            // What it made goes: the screen has no X display.
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_file(&lock);
            return Err(err);
        }
        return Ok(XDisplay { number, socket, abstract_socket, path, lock, xauthority });
    }
    Err(io::Error::other(format!("no free X display from :{FIRST_DISPLAY} to :{LAST_DISPLAY}")))
}

/// Takes an X lock file: made new with this process's pid, or taken over from a process that is
/// gone. False if a live process holds it.
fn take_x_lock(lock: &Path) -> io::Result<bool> {
    for _ in 0..2 {
        match OpenOptions::new().write(true).create_new(true).mode(0o444).open(lock) {
            Ok(mut file) => {
                writeln!(file, "{:>10}", std::process::id())?;
                return Ok(true);
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                let holder = std::fs::read_to_string(lock).ok().and_then(|text| text.trim().parse::<i32>().ok());
                let alive = holder.is_some_and(|pid| pid > 0 && Path::new(&format!("/proc/{pid}")).exists());
                if alive || holder.is_none() {
                    return Ok(false);
                }
                // Left by a process that is gone.
                let _ = std::fs::remove_file(lock);
            }
            Err(err) => return Err(err),
        }
    }
    Ok(false)
}

/// An Xauthority file's one entry: any host (`FamilyWild`), display `number`, the cookie. Each
/// field is a big-endian length and its bytes.
pub fn xauthority_entry(number: u32, cookie: &[u8; 16]) -> Vec<u8> {
    let field = |bytes: &[u8], out: &mut Vec<u8>| {
        out.extend((bytes.len() as u16).to_be_bytes());
        out.extend(bytes);
    };
    let mut out = FAMILY_WILD.to_be_bytes().to_vec();
    field(b"", &mut out);
    field(number.to_string().as_bytes(), &mut out);
    field(COOKIE_NAME, &mut out);
    field(cookie, &mut out);
    out
}

fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let _ = std::fs::remove_file(path);
    let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    file.write_all(bytes)
}

/// `text` as one word for `sh`.
fn quote(text: &str) -> String {
    if !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:=,".contains(c)) {
        return text.to_owned();
    }
    format!("'{}'", text.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt;

    use super::*;

    fn config(dir: &Path) -> ScreenConfig {
        std::fs::create_dir_all(dir.join("run")).unwrap();
        ScreenConfig {
            runtime_dir: dir.join("run"),
            files: dir.join("files"),
            x11_dir: Some(dir.join("x11")),
            lock_dir: dir.to_path_buf(),
            kwin: "kwin_wayland".into(),
            dbus_run_session: "dbus-run-session".into(),
            width: 1920,
            height: 1080,
        }
    }

    #[test]
    fn what_is_missing_is_named() {
        assert!(Support::all().usable() && Support::all().missing().is_empty());
        let none = Support { kwin: false, dbus_run_session: false, xwayland: false, spectacle: false, runtime_dir: false };
        assert!(!none.usable());
        assert_eq!(none.missing(), ["kwin_wayland", "dbus-run-session", "XDG_RUNTIME_DIR", "Xwayland", "spectacle"]);
        // Without Xwayland or spectacle a screen can still be had.
        assert!(Support { xwayland: false, spectacle: false, ..Support::all() }.usable());
    }

    #[test]
    fn the_xauthority_entry_is_xaus_format() {
        let entry = xauthority_entry(12, &[7; 16]);
        let mut want = vec![0xff, 0xff, 0, 0, 0, 2, b'1', b'2', 0, 18];
        want.extend(b"MIT-MAGIC-COOKIE-1");
        want.extend([0, 16]);
        want.extend([7; 16]);
        assert_eq!(entry, want);
    }

    #[test]
    fn a_screen_binds_its_sockets_and_says_where_they_are() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let screen = Screen::open(&config).unwrap();
        assert_eq!(screen.name(), "kapelle-screen-1");
        assert!(dir.path().join("run/kapelle-screen-1").exists());
        assert_eq!(screen.display().as_deref(), Some(":10"));
        assert!(dir.path().join("x11/X10").exists());
        let lock = std::fs::read_to_string(dir.path().join(".X10-lock")).unwrap();
        assert_eq!(lock, format!("{:>10}\n", std::process::id()));
        let xauth = dir.path().join("files/kapelle-screen-1.xauth");
        assert_eq!(std::fs::metadata(&xauth).unwrap().permissions().mode() & 0o777, 0o600);
        let (set, removed) = screen.job_env();
        assert_eq!(set, [("WAYLAND_DISPLAY".to_owned(), "kapelle-screen-1".to_owned()), ("DISPLAY".into(), ":10".into()), ("XAUTHORITY".into(), xauth.to_string_lossy().into_owned())]);
        assert!(removed.is_empty());
        // A second one takes the next names.
        let second = Screen::open(&config).unwrap();
        assert_eq!((second.name(), second.display().as_deref()), ("kapelle-screen-2", Some(":11")));
        drop(screen);
        // Gone, with everything it made.
        for gone in ["run/kapelle-screen-1", "run/kapelle-screen-1.lock", "x11/X10", ".X10-lock", "files/kapelle-screen-1.xauth"] {
            assert!(!dir.path().join(gone).exists(), "{gone}");
        }
        assert!(dir.path().join("x11/X11").exists());
    }

    #[test]
    fn a_stale_x_lock_is_taken_over_and_a_live_one_left() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        // A pid that can't be running, and one that is.
        std::fs::write(dir.path().join(".X10-lock"), format!("{:>10}\n", i32::MAX)).unwrap();
        std::fs::write(dir.path().join(".X11-lock"), format!("{:>10}\n", 1)).unwrap();
        std::fs::create_dir_all(dir.path().join("x11")).unwrap();
        let screen = Screen::open(&config).unwrap();
        assert_eq!(screen.display().as_deref(), Some(":10"));
        let second = Screen::open(&config).unwrap();
        assert_eq!(second.display().as_deref(), Some(":12"));
    }

    #[test]
    fn without_an_x_folder_the_screen_has_no_display_and_jobs_none() {
        let dir = tempfile::tempdir().unwrap();
        let config = ScreenConfig { x11_dir: None, ..config(dir.path()) };
        let screen = Screen::open(&config).unwrap();
        assert_eq!(screen.display(), None);
        let (set, removed) = screen.job_env();
        assert_eq!(set, [("WAYLAND_DISPLAY".to_owned(), "kapelle-screen-1".to_owned())]);
        assert_eq!(removed, ["DISPLAY", "XAUTHORITY"]);
        let (_, args) = screen.command(&config);
        assert!(!args[3].contains("xwayland"), "{}", args[3]);
    }

    #[test]
    fn kwin_gets_the_sockets_by_number_in_its_own_bus() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let screen = Screen::open(&config).unwrap();
        let (program, args) = screen.command(&config);
        assert_eq!(program, "dbus-run-session");
        assert_eq!(&args[..3], ["--", "sh", "-c"]);
        let fds = screen.fds();
        let bus = dir.path().join("files/kapelle-screen-1.bus");
        let xauth = dir.path().join("files/kapelle-screen-1.xauth");
        assert_eq!(
            args[3],
            format!(
                "printf '%s' \"$DBUS_SESSION_BUS_ADDRESS\" > {} && exec kwin_wayland --virtual --width 1920 --height 1080 --wayland-fd {} --socket kapelle-screen-1 \
--no-lockscreen --no-global-shortcuts --no-kactivities --xwayland --xwayland-fd {} --xwayland-fd {} --xwayland-display :10 --xwayland-xauthority {}",
                bus.display(),
                fds[0],
                fds[1],
                fds[2],
                xauth.display()
            )
        );
    }

    #[test]
    fn spectacle_shoots_in_the_background_without_a_notification() {
        let out = Path::new("/tmp/shot.png");
        assert_eq!(spectacle_args(Shot::Screen, out), ["-b", "-n", "-f", "-o", "/tmp/shot.png"]);
        assert_eq!(spectacle_args(Shot::ActiveWindow, out), ["-b", "-n", "-a", "-o", "/tmp/shot.png"]);
    }

    #[test]
    fn words_are_quoted_for_sh() {
        assert_eq!(quote("/run/user/1000/kapelle/screens/a.bus"), "/run/user/1000/kapelle/screens/a.bus");
        assert_eq!(quote("/home/me/my files/it's"), "'/home/me/my files/it'\\''s'");
        assert_eq!(quote(""), "''");
    }

    #[test]
    fn a_session_a_dead_service_left_is_killed_and_another_process_left() {
        use std::os::unix::process::CommandExt;
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        std::fs::create_dir_all(&config.files).unwrap();
        let start = |name: &str| {
            let mut command = std::process::Command::new("sleep");
            command.arg("300");
            // SAFETY: setsid alone between fork and exec.
            unsafe {
                command.pre_exec(|| if libc::setsid() < 0 { Err(io::Error::last_os_error()) } else { Ok(()) });
            }
            let child = command.spawn().unwrap();
            let pid = child.id() as i32;
            let start = super::super::jobs::start_time(pid).unwrap();
            std::fs::write(config.files.join(format!("{name}.session")), format!("{pid} {start}\n")).unwrap();
            child
        };
        let mut left = start("kapelle-screen-1");
        let mut other = start("kapelle-screen-2");
        // Another profile's service holding the socket's name changes nothing.
        let _held = lock_file(&config.runtime_dir.join("kapelle-screen-1.lock")).unwrap();
        // A pid noted with another start time is another process now: left alone.
        let pid = other.id();
        std::fs::write(config.files.join("kapelle-screen-2.session"), format!("{pid} 1\n")).unwrap();
        sweep_stale(&config);
        assert!(left.wait().unwrap().signal().is_some());
        assert!(!config.files.join("kapelle-screen-1.session").exists());
        assert!(other.try_wait().unwrap().is_none());
        assert!(!config.files.join("kapelle-screen-2.session").exists());
        let _ = other.kill();
        let _ = other.wait();
    }

    /// A stand-in KWin: it says whether it was started with its socket open, leaves a process
    /// behind as a bus's service would (in its session), and runs until stopped.
    #[tokio::test(flavor = "current_thread")]
    async fn an_app_connecting_starts_kwin_and_stopping_kills_its_whole_session() {
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("fake");
        std::fs::create_dir_all(&fake).unwrap();
        let said = dir.path().join("said");
        let script = |path: &Path, body: &str| {
            std::fs::write(path, format!("#!/bin/sh\n{body}")).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        // `dbus-run-session -- cmd...`: a bus address, then the command.
        script(&fake.join("dbus-run-session"), "shift\nDBUS_SESSION_BUS_ADDRESS=unix:path=/fake/bus exec \"$@\"\n");
        script(
            &fake.join("kwin_wayland"),
            &format!(
                "fd=$7\n[ -e /proc/self/fd/$fd ] && echo \"open $fd\" > {said} || echo \"closed $fd\" > {said}\n\
                 env | grep -q '^WAYLAND_DISPLAY=' && echo desktop >> {said}\n\
                 echo \"config $XDG_CONFIG_HOME\" >> {said}\n\
                 sh -c 'exec sleep 301' >/dev/null 2>&1 < /dev/null &\nexec sleep 302\n",
                said = said.display()
            ),
        );
        let config = ScreenConfig {
            kwin: fake.join("kwin_wayland").to_string_lossy().into_owned(),
            dbus_run_session: fake.join("dbus-run-session").to_string_lossy().into_owned(),
            ..config(dir.path())
        };
        let mut screen = Screen::open(&config).unwrap();
        let wanted = screen.wanted().unwrap();
        tokio::pin!(wanted);
        // Nothing connected: not wanted.
        assert!(tokio::time::timeout(Duration::from_millis(100), &mut wanted).await.is_err());
        let _app = std::os::unix::net::UnixStream::connect(dir.path().join("run/kapelle-screen-1")).unwrap();
        tokio::time::timeout(Duration::from_secs(5), &mut wanted).await.expect("an app connecting wants the screen");
        let mut child = screen.start(&config).unwrap();
        let session = child.id().unwrap() as i32;
        let started = Instant::now();
        while session_members(session).len() < 2 && started.elapsed() < Duration::from_secs(5) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let members = session_members(session);
        assert_eq!(members.len(), 2, "dbus-run-session's stand-in became KWin's, which left a sleep in its session: {members:?}");
        assert_eq!(screen.bus().as_deref(), Some("unix:path=/fake/bus"));
        let said_text = std::fs::read_to_string(&said).unwrap();
        assert!(said_text.starts_with("open "), "{said_text}");
        assert!(!said_text.contains("desktop"), "{said_text}");
        // Settings of its own, not the desktop's.
        let config_home = dir.path().join("files/kapelle-screen-1.home/config");
        assert!(said_text.contains(&format!("config {}", config_home.display())), "{said_text}");
        drop(screen);
        assert!(session_members(session).is_empty());
        let _ = child.wait().await;
    }
}
