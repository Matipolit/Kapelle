//! The invisible screens of a PC's projects, through the service: a project's Bash jobs get its
//! screen, an app connecting to it starts KWin, Screenshot shows it, and the service's end stops it.
//! KWin, its D-Bus session and spectacle are stand-ins (`machine_common::stand_in_screens`); the
//! live test at the end starts the real ones on this computer, with `KAPELLE_LIVE=1`.

use crate::machine_common::{self, local};

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use kapelle_core::model::Id;
use kapelle_core::machine::server::screen::{Support, session_members};
use kapelle_core::machine::wire::{Outcome, Reply, Request, ToLaptop, ToPc};
use kapelle_core::machine::output::{Block, ToolOutput};
use machine_common::*;
use serde_json::{Value, json};
use tokio::time::{Instant, sleep};

async fn ask(r: &mut FramedRead, w: &mut FramedWrite, request: Request) -> Outcome {
    let call = call_id();
    w.send(&ToPc::Call { call, request }).await;
    loop {
        match r.next().await.expect("a result before the end") {
            ToLaptop::Result { call: got, outcome } if got == call => return outcome,
            _ => continue,
        }
    }
}

async fn run(r: &mut FramedRead, w: &mut FramedWrite, session: Id, dir: &Path, name: &str, input: Value) -> ToolOutput {
    let request = Request::Tool { session, dir: dir.to_str().unwrap().to_owned(), name: name.to_owned(), input: input.to_string() };
    match ask(r, w, request).await {
        Outcome::Done(Reply::Tool(out)) => out,
        other => panic!("not a tool's output: {other:?}"),
    }
}

fn text(out: &ToolOutput) -> String {
    out.blocks.iter().filter_map(|block| if let Block::Text(text) = block { Some(text.as_str()) } else { None }).collect()
}

/// A project's folder in the PC's folder.
fn project(tmp: &Path, name: &str) -> PathBuf {
    let dir = tmp.join(name);
    fs::create_dir_all(&dir).unwrap();
    fs::canonicalize(dir).unwrap()
}

/// Waits for `file` to be written, and gives what it holds.
async fn written(file: &Path) -> String {
    let started = Instant::now();
    loop {
        if let Ok(text) = fs::read_to_string(file)
            && !text.is_empty()
        {
            return text;
        }
        assert!(started.elapsed() < Duration::from_secs(10), "{} was never written", file.display());
        sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_projects_bash_jobs_get_its_screen() {
    local(async {
        let tmp = pc_dir();
        let (paths, _service) = start_service(tmp.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let (one, two) = (project(tmp.path(), "one"), project(tmp.path(), "two"));
        let env = "printf '%s %s ' \"$WAYLAND_DISPLAY\" \"$DISPLAY\"; cat \"$XAUTHORITY\" | wc -c";
        let session = Id::new();
        let out = run(&mut r, &mut w, session, &one, "Bash", json!({ "command": env })).await;
        // The Xauthority file holds one entry: family 2, address 2+0, number 2+2, name 2+18, cookie 2+16.
        assert_eq!(text(&out).trim(), "kapelle-screen-1 :10 46", "{out:?}");
        // Another project has a screen of its own; the first keeps its.
        let out = run(&mut r, &mut w, Id::new(), &two, "Bash", json!({ "command": env })).await;
        assert_eq!(text(&out).trim(), "kapelle-screen-2 :11 46");
        let out = run(&mut r, &mut w, session, &one, "Bash", json!({ "command": env, "run_in_background": false })).await;
        assert_eq!(text(&out).trim(), "kapelle-screen-1 :10 46");
        // Nothing connected to either, so no KWin was started.
        assert!(!tmp.path().join("kwin.pid").exists());
        assert!(tmp.path().join("screen-run/kapelle-screen-1").exists() && tmp.path().join("x11/X11").exists());
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_screenshot_before_any_app_says_nothing_is_there() {
    local(async {
        let tmp = pc_dir();
        let (paths, _service) = start_service(tmp.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let dir = project(tmp.path(), "p");
        let out = run(&mut r, &mut w, Id::new(), &dir, "Screenshot", json!({})).await;
        assert!(!out.is_error, "{out:?}");
        assert_eq!(
            text(&out),
            "Nothing has opened a window on this project's invisible screen yet, so there is nothing to see. Apps started with Bash open there: its commands have WAYLAND_DISPLAY=kapelle-screen-1 and DISPLAY=:10 set."
        );
        // A wrong window is the agent's mistake, told as Claude Code tells it.
        let out = run(&mut r, &mut w, Id::new(), &dir, "Screenshot", json!({ "window": "kcalc" })).await;
        assert!(out.is_error && text(&out).contains("\"screen\" or \"active\""), "{out:?}");
        assert!(!tmp.path().join("spectacle.args").exists());
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn an_app_starts_the_screen_a_screenshot_shows_it_and_the_service_stops_it() {
    local(async {
        let tmp = pc_dir();
        let (paths, service) = start_service(tmp.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let dir = project(tmp.path(), "p");
        run(&mut r, &mut w, Id::new(), &dir, "Bash", json!({ "command": "true" })).await;
        // An app connects, as a Wayland client does: KWin starts and is handed the socket.
        let _app = std::os::unix::net::UnixStream::connect(tmp.path().join("screen-run/kapelle-screen-1")).unwrap();
        let kwin: i32 = written(&tmp.path().join("kwin.pid")).await.trim().parse().unwrap();
        let out = run(&mut r, &mut w, Id::new(), &dir, "Screenshot", json!({})).await;
        assert!(!out.is_error, "{out:?}");
        assert_eq!(out.blocks.len(), 2);
        let said = text(&out);
        let kept = said.strip_prefix("This project's invisible screen (1920x1080; WAYLAND_DISPLAY=kapelle-screen-1 and DISPLAY=:10). Kept on the PC as `").and_then(|rest| rest.strip_suffix("`.")).unwrap_or_else(|| panic!("{said}"));
        // Kept in the service's data, for the user to open from the chat.
        assert!(Path::new(kept).starts_with(paths.data_dir.join("screenshots")), "{kept}");
        assert_eq!(fs::read(kept).unwrap(), shot_png());
        assert_eq!(out.blocks[1], Block::Image { mime: "image/png".into(), data: shot_png().into() });
        // spectacle ran in the screen's own bus, on its display, with none of the desktop's.
        let env = fs::read_to_string(tmp.path().join("spectacle.env")).unwrap();
        let config_home = format!("XDG_CONFIG_HOME={}", tmp.path().join("screen-files/kapelle-screen-1.home/config").display());
        for wanted in ["DBUS_SESSION_BUS_ADDRESS=unix:path=/stand-in/bus", "WAYLAND_DISPLAY=kapelle-screen-1", "QT_QPA_PLATFORM=wayland", config_home.as_str()] {
            assert!(env.lines().any(|line| line == wanted), "{wanted} in\n{env}");
        }
        for unwanted in ["DISPLAY=", "XAUTHORITY=", "KDE_FULL_SESSION=", "XDG_CURRENT_DESKTOP="] {
            assert!(!env.lines().any(|line| line.starts_with(unwanted)), "{unwanted} in\n{env}");
        }
        assert!(fs::read_to_string(tmp.path().join("spectacle.args")).unwrap().starts_with("-b -n -f -o "));
        let out = run(&mut r, &mut w, Id::new(), &dir, "Screenshot", json!({ "window": "active" })).await;
        assert!(text(&out).starts_with("The active window of this project's invisible screen"), "{out:?}");
        assert!(fs::read_to_string(tmp.path().join("spectacle.args")).unwrap().starts_with("-b -n -a -o "));
        // No screenshot is left behind.
        let shots: Vec<_> = fs::read_dir(paths.runtime_dir.join("screens")).unwrap().flatten().collect();
        assert!(shots.is_empty(), "{shots:?}");
        // The service's end stops KWin's whole session and takes the sockets away.
        assert!(!session_members(kwin).is_empty());
        service.abort();
        let _ = service.await;
        assert!(session_members(kwin).is_empty());
        for gone in ["screen-run/kapelle-screen-1", "x11/X10", ".X10-lock"] {
            assert!(!tmp.path().join(gone).exists(), "{gone}");
        }
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_screen_whose_kwin_ended_starts_again_for_the_next_app() {
    local(async {
        let tmp = pc_dir();
        let (paths, _service) = start_service(tmp.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let dir = project(tmp.path(), "p");
        run(&mut r, &mut w, Id::new(), &dir, "Bash", json!({ "command": "true" })).await;
        let socket = tmp.path().join("screen-run/kapelle-screen-1");
        let app = std::os::unix::net::UnixStream::connect(&socket).unwrap();
        let pid_file = tmp.path().join("kwin.pid");
        let first: i32 = written(&pid_file).await.trim().parse().unwrap();
        fs::remove_file(&pid_file).unwrap();
        drop(app);
        // KWin crashes.
        // SAFETY: a signal to the stand-in KWin this test started.
        unsafe { libc::kill(first, libc::SIGKILL) };
        let started = Instant::now();
        while !session_members(first).is_empty() {
            assert!(started.elapsed() < Duration::from_secs(5));
            sleep(Duration::from_millis(20)).await;
        }
        // Meanwhile the screen is "not running": a screenshot says nothing is there.
        let out = run(&mut r, &mut w, Id::new(), &dir, "Screenshot", json!({})).await;
        assert!(text(&out).starts_with("Nothing has opened a window"), "{out:?}");
        let _app = std::os::unix::net::UnixStream::connect(&socket).unwrap();
        let second: i32 = written(&pid_file).await.trim().parse().unwrap();
        assert_ne!(first, second);
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_kwin_that_fails_at_once_turns_the_app_away_and_waits_before_trying_again() {
    use std::os::unix::fs::PermissionsExt;
    local(async {
        let tmp = pc_dir();
        let mut config = config_in(tmp.path());
        // It fails after a moment, as one under load would: the screen runs until it has ended.
        let (failing, starts) = (tmp.path().join("screen-bin/failing-kwin"), tmp.path().join("starts"));
        fs::write(&failing, format!("#!/bin/sh\necho start >> {}\necho 'kwin: no EGL' >&2\nsleep 0.3\nexit 1\n", starts.display())).unwrap();
        fs::set_permissions(&failing, fs::Permissions::from_mode(0o755)).unwrap();
        config.screens.as_mut().unwrap().kwin = failing.to_string_lossy().into_owned();
        let paths = config.paths.clone();
        let _service = spawn_service(config);
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let dir = project(tmp.path(), "p");
        run(&mut r, &mut w, Id::new(), &dir, "Bash", json!({ "command": "true" })).await;
        let socket = tmp.path().join("screen-run/kapelle-screen-1");
        // The app is turned away: its connection closes, rather than wait for a KWin that won't come.
        let mut app = std::os::unix::net::UnixStream::connect(&socket).unwrap();
        turned_away(&mut app).await;
        // Started once, not again and again.
        sleep(Duration::from_millis(500)).await;
        assert_eq!(fs::read_to_string(&starts).unwrap().lines().count(), 1);
        // After the pause (1 s the first time), the next app starts it again, and is turned away.
        sleep(Duration::from_millis(800)).await;
        let mut again = std::os::unix::net::UnixStream::connect(&socket).unwrap();
        let started = Instant::now();
        while fs::read_to_string(&starts).unwrap().lines().count() < 2 {
            assert!(started.elapsed() < Duration::from_secs(5), "never tried again");
            sleep(Duration::from_millis(20)).await;
        }
        turned_away(&mut again).await;
        // Meanwhile Screenshot says nothing is there, and the service goes on.
        let out = run(&mut r, &mut w, Id::new(), &dir, "Screenshot", json!({})).await;
        assert!(text(&out).starts_with("Nothing has opened a window"), "{out:?}");
    })
    .await;
}

/// Waits for the screen to close `app`'s connection: its KWin ended, so it is no longer running.
async fn turned_away(app: &mut std::os::unix::net::UnixStream) {
    use std::io::Read as _;
    app.set_nonblocking(true).unwrap();
    let started = Instant::now();
    loop {
        match app.read(&mut [0; 1]) {
            Ok(0) => return,
            Ok(_) => panic!("a KWin answered"),
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(_) => return,
        }
        assert!(started.elapsed() < Duration::from_secs(5), "the app still waits");
        sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_pc_says_whether_it_can_have_a_screen() {
    local(async {
        let tmp = pc_dir();
        let (paths, _service) = start_service(tmp.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let Outcome::Done(Reply::Status(status)) = ask(&mut r, &mut w, Request::Status).await else { panic!("no status") };
        assert_eq!((status.screen, status.screen_missing.clone()), (Some(true), vec![]));
        drop((r, w));
        let other = pc_dir();
        let mut config = config_in(other.path());
        config.screens = None;
        config.screen_support = Support { kwin: false, dbus_run_session: true, xwayland: true, spectacle: false, runtime_dir: true };
        let paths = config.paths.clone();
        let _service = spawn_service(config);
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let Outcome::Done(Reply::Status(status)) = ask(&mut r, &mut w, Request::Status).await else { panic!("no status") };
        assert_eq!((status.screen, status.screen_missing), (Some(false), vec!["kwin_wayland".to_owned(), "spectacle".to_owned()]));
        // Without a screen, jobs keep the service's own environment.
        let dir = project(other.path(), "p");
        let out = run(&mut r, &mut w, Id::new(), &dir, "Bash", json!({ "command": "printf '%s' \"${WAYLAND_DISPLAY-unset}\"" })).await;
        let own = std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "unset".into());
        assert_eq!(text(&out), own);
    })
    .await;
}

/// The real thing on this computer: the service gives a project an invisible screen with the real
/// KWin, a GUI app the agent runs opens on it, Screenshot shows it, and when the service ends
/// nothing of the screen's session is left (no `kwin_wayland --virtual`, Xwayland, private
/// dbus-daemon or `knighttimed`). The desktop's session is not touched: the screen has its own
/// bus and none of the desktop's variables.
///
///   KAPELLE_LIVE=1 cargo test -p kapelle-core --test integration machine_screen::live -- --ignored --nocapture
#[tokio::test(flavor = "current_thread")]
#[ignore = "starts a real kwin_wayland --virtual; KAPELLE_LIVE=1"]
async fn live_an_app_on_a_real_invisible_screen() {
    if std::env::var("KAPELLE_LIVE").as_deref() != Ok("1") {
        eprintln!("KAPELLE_LIVE isn't 1: skipped");
        return;
    }
    let support = Support::probe();
    assert!(support.usable() && support.spectacle, "this computer lacks {:?}", support.missing());
    // An X11 app if Xwayland is there (it starts Xwayland too), else a Wayland one.
    let app = ["glxgears", "xmessage", "kcalc", "vkcube"].into_iter().find(|app| kapelle_core::machine::on_path(app)).expect("an app to run: glxgears, xmessage, kcalc or vkcube");
    // What a virtual KWin run with the user's own settings folder rewrote: they must stay as they are.
    let home = PathBuf::from(std::env::var("HOME").unwrap());
    let desktop_files: Vec<PathBuf> = [".config/kwinoutputconfig.json", ".config/kglobalshortcutsrc", ".config/kwinrc", ".config/spectaclerc", ".config/gtkrc", ".config/Trolltech.conf", ".local/state/kwinstaterc"]
        .iter()
        .map(|file| home.join(file))
        .collect();
    let stamps = |files: &[PathBuf]| files.iter().map(|file| fs::metadata(file).and_then(|meta| meta.modified()).ok()).collect::<Vec<_>>();
    let before = stamps(&desktop_files);
    local(async move {
        let tmp = pc_dir();
        let mut config = config_in(tmp.path());
        // The real programs and places.
        config.screen_support = support.clone();
        config.screens = kapelle_core::machine::server::screen::ScreenConfig::new(tmp.path().join("screen-files"), support.xwayland);
        config.spectacle = "spectacle".into();
        let paths = config.paths.clone();
        let service = spawn_service(config);
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let dir = project(tmp.path(), "p");
        let session = Id::new();
        let started = Instant::now();
        let out = run(&mut r, &mut w, session, &dir, "Bash", json!({ "command": app, "run_in_background": true })).await;
        eprintln!("{app}: {}", text(&out));
        let mut shot = None;
        // KWin took up to 6 s to come up in the spike; the app draws once it has.
        while started.elapsed() < Duration::from_secs(30) {
            sleep(Duration::from_secs(2)).await;
            let out = run(&mut r, &mut w, session, &dir, "Screenshot", json!({})).await;
            eprintln!("Screenshot after {:.1} s: {}", started.elapsed().as_secs_f32(), text(&out));
            if out.blocks.iter().any(|block| matches!(block, Block::Image { .. })) {
                shot = Some(out);
                break;
            }
        }
        let shot = shot.expect("a screenshot of the invisible screen");
        let Block::Image { data, .. } = &shot.blocks[1] else { panic!() };
        let picture = image::load_from_memory(data).unwrap();
        eprintln!("the screenshot is {}x{}, {} bytes", picture.width(), picture.height(), data.len());
        assert_eq!((picture.width(), picture.height()), (1920, 1080));
        if let Ok(keep) = std::env::var("KAPELLE_LIVE_SHOT") {
            fs::write(&keep, &data[..]).unwrap();
            eprintln!("kept in {keep}");
        }
        let window = run(&mut r, &mut w, session, &dir, "Screenshot", json!({ "window": "active" })).await;
        if let Some(Block::Image { data, .. }) = window.blocks.get(1) {
            let picture = image::load_from_memory(data).unwrap();
            eprintln!("the active window is {}x{}", picture.width(), picture.height());
            assert!(picture.width() < 1920 && picture.height() < 1080);
        } else {
            panic!("no picture of the active window: {}", text(&window));
        }
        // Started by its name, so its command line begins with it (the desktop's has a path and no --virtual).
        let kwin = pgrep("^kwin_wayland --virtual");
        assert_eq!(kwin.len(), 1, "one virtual KWin runs");
        let kwin_session = session_of(kwin[0]).expect("KWin's session");
        let session_of_kwin = kapelle_core::machine::server::screen::session_members(kwin_session);
        eprintln!("the screen's session {kwin_session}: {} processes", session_of_kwin.len());
        assert!(session_of_kwin.len() >= 3, "KWin, its bus and Xwayland at least: {session_of_kwin:?}");
        // What it costs, by resident memory (KWin's smaps aren't readable: it has capabilities).
        let mut total = 0;
        for pid in &session_of_kwin {
            let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
            let field = |name: &str| status.lines().find_map(|line| line.strip_prefix(name)).map(|value| value.trim().to_owned()).unwrap_or_default();
            let kb: u64 = field("VmRSS:").trim_end_matches(" kB").parse().unwrap_or(0);
            total += kb;
            eprintln!("  {:<20} {kb:>7} kB", field("Name:"));
        }
        eprintln!("  the screen's session: {} MB resident", total / 1024);
        // The service ends, which stops the screen; the app's job is stopped first, as the agent would.
        let Outcome::Done(Reply::Tool(listed)) = ask(&mut r, &mut w, Request::Tool { session, dir: dir.to_str().unwrap().into(), name: "Jobs".into(), input: "{}".into() }).await else { panic!() };
        eprintln!("{}", text(&listed));
        service.abort();
        let _ = service.await;
        sleep(Duration::from_millis(500)).await;
        for left in ["kwin_wayland", "Xwayland", "knighttimed", "dbus-daemon"] {
            let found: Vec<i32> = pgrep(left).into_iter().filter(|pid| session_of_kwin.contains(pid)).collect();
            assert!(found.is_empty(), "{left} left running: {found:?}");
        }
        assert!(pgrep("^kwin_wayland --virtual").is_empty());
        assert!(kapelle_core::machine::server::screen::session_members(kwin_session).is_empty());
        eprintln!("nothing of the screen's session is left");
    })
    .await;
    assert_eq!(stamps(&desktop_files), before, "the desktop's settings were written: {desktop_files:?}");
    eprintln!("the desktop's settings are as they were");
}

/// A process's session, field 6 of `/proc/<pid>/stat`.
/// The stand-in KWin that takes input, in place of the one that only sleeps.
fn with_input(config: &mut kapelle_core::machine::server::ServerConfig, tmp: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let script = tmp.join("screen-bin/kwin_with_input");
    let program = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake_kwin.py");
    fs::write(&script, format!("#!/bin/sh\necho $$ > {0}/kwin.pid\necho $KWIN_WAYLAND_NO_PERMISSION_CHECKS > {0}/kwin.checks\nexec python3 {1} {0}/input.log \"$@\"\n", tmp.display(), program.display())).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    config.screens.as_mut().unwrap().kwin = script.to_string_lossy().into_owned();
}

#[tokio::test(flavor = "current_thread")]
async fn an_agent_clicks_and_types_on_the_screen() {
    local(async {
        let tmp = pc_dir();
        let mut config = config_in(tmp.path());
        with_input(&mut config, tmp.path());
        let paths = config.paths.clone();
        let _service = spawn_service(config);
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let dir = project(tmp.path(), "p");
        run(&mut r, &mut w, Id::new(), &dir, "Bash", json!({ "command": "true" })).await;
        let click = json!({ "actions": [{ "action": "click", "x": 100, "y": 50 }, { "action": "type", "text": "ok" }] });
        // Nothing is there to be clicked: said, and no KWin is started for it.
        let out = run(&mut r, &mut w, Id::new(), &dir, "ScreenInput", click.clone()).await;
        assert!(out.is_error && text(&out).starts_with("Nothing has opened a window"), "{out:?}");
        assert!(!tmp.path().join("kwin.pid").exists());
        let _app = std::os::unix::net::UnixStream::connect(tmp.path().join("screen-run/kapelle-screen-1")).unwrap();
        written(&tmp.path().join("kwin.pid")).await;
        let out = run(&mut r, &mut w, Id::new(), &dir, "ScreenInput", click).await;
        assert!(!out.is_error, "{out:?}");
        assert!(text(&out).starts_with("Done: click 100,50; type “ok”.\nThis project's invisible screen (1920x1080; "), "{out:?}");
        assert!(matches!(out.blocks.last(), Some(Block::Image { .. })), "{out:?}");
        assert_eq!(fs::read_to_string(tmp.path().join("kwin.checks")).unwrap().trim(), "1");
        // Motion, the left button down and up, then the two letters.
        let log = || fs::read_to_string(tmp.path().join("input.log")).unwrap().lines().map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(log(), ["9 25600 12800", "2 272 1", "2 272 0", "12 111 1", "12 111 0", "12 107 1", "12 107 0"]);
        // A mistake in the last of them, and none is done; without a picture, none is taken.
        let out = run(&mut r, &mut w, Id::new(), &dir, "ScreenInput", json!({ "actions": [{ "action": "click" }, { "action": "key", "keys": "nokey" }] })).await;
        assert!(out.is_error && text(&out).contains("Action 2 (nothing was done)"), "{out:?}");
        assert_eq!(log().len(), 7);
        let out = run(&mut r, &mut w, Id::new(), &dir, "ScreenInput", json!({ "actions": [{ "action": "key", "keys": "ctrl+s" }], "screenshot": "none" })).await;
        assert_eq!((text(&out).as_str(), out.blocks.len()), ("Done: press ctrl+s.", 1));
        assert_eq!(log()[7..], ["10 29 1", "10 31 1", "10 31 0", "10 29 0"]);
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_stop_stops_the_typing_and_what_waits_for_the_screen() {
    local(async {
        let tmp = pc_dir();
        let mut config = config_in(tmp.path());
        with_input(&mut config, tmp.path());
        let paths = config.paths.clone();
        let _service = spawn_service(config);
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let dir = project(tmp.path(), "p");
        run(&mut r, &mut w, Id::new(), &dir, "Bash", json!({ "command": "true" })).await;
        let _app = std::os::unix::net::UnixStream::connect(tmp.path().join("screen-run/kapelle-screen-1")).unwrap();
        written(&tmp.path().join("kwin.pid")).await;
        let started = Instant::now();
        let calls = [call_id(), call_id()];
        for call in calls {
            let input = json!({ "actions": [{ "action": "wait", "ms": 9000 }, { "action": "type", "text": "no" }] });
            w.send(&ToPc::Call { call, request: Request::Tool { session: Id::new(), dir: dir.to_str().unwrap().into(), name: "ScreenInput".into(), input: input.to_string() } }).await;
        }
        sleep(Duration::from_millis(500)).await;
        for call in calls {
            w.send(&ToPc::Cancel { call }).await;
        }
        let mut left = calls.to_vec();
        while !left.is_empty() {
            if let ToLaptop::Result { call, outcome: Outcome::Done(Reply::Tool(out)) } = r.next().await.unwrap() {
                assert!(out.is_error && text(&out).contains("The user stopped this at action 1 of 2"), "{out:?}");
                left.retain(|of| *of != call);
            }
        }
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
        assert!(!fs::read_to_string(tmp.path().join("input.log")).unwrap_or_default().contains("12 "));
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn without_an_invisible_screen_nothing_is_clicked() {
    local(async {
        let tmp = pc_dir();
        let mut config = config_in(tmp.path());
        config.screens = None;
        config.screen_support = Support { kwin: false, ..config.screen_support };
        let paths = config.paths.clone();
        let _service = spawn_service(config);
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let dir = project(tmp.path(), "p");
        let out = run(&mut r, &mut w, Id::new(), &dir, "ScreenInput", json!({ "actions": [{ "action": "click" }] })).await;
        assert!(out.is_error);
        assert_eq!(text(&out), "There is no invisible screen on this PC (kwin_wayland not installed), and Kapelle never clicks or types on its desktop.");
    })
    .await;
}

/// The real KWin, and Kate on it, as a Wayland app and as an X11 one: text typed into it, saved with
/// its shortcut, and read back.
///
///   KAPELLE_LIVE=1 cargo test -p kapelle-core --test integration machine_screen::live_kate -- --ignored --nocapture
#[tokio::test(flavor = "current_thread")]
#[ignore = "starts a real kwin_wayland --virtual and Kate; KAPELLE_LIVE=1"]
async fn live_kate_is_typed_into() {
    if std::env::var("KAPELLE_LIVE").as_deref() != Ok("1") {
        return eprintln!("KAPELLE_LIVE isn't 1: skipped");
    }
    let support = Support::probe();
    local(async move {
        let tmp = pc_dir();
        let mut config = config_in(tmp.path());
        config.screen_support = support.clone();
        config.screens = kapelle_core::machine::server::screen::ScreenConfig::new(tmp.path().join("screen-files"), support.xwayland);
        config.spectacle = "spectacle".into();
        let paths = config.paths.clone();
        let service = spawn_service(config);
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let dir = project(tmp.path(), "p");
        let session = Id::new();
        for platform in ["wayland", "xcb"] {
            let file = dir.join(format!("{platform}.txt"));
            let lines: String = (0..200).map(|n| format!("line {n}\n")).collect();
            fs::write(&file, &lines).unwrap();
            let command = format!("QT_QPA_PLATFORM={platform} XDG_CONFIG_HOME={0}/c XDG_DATA_HOME={0}/d XDG_STATE_HOME={0}/s kate -n -b {1}", tmp.path().display(), file.display());
            run(&mut r, &mut w, session, &dir, "Bash", json!({ "command": command, "run_in_background": true })).await;
            sleep(Duration::from_secs(8)).await;
            // An X11 app takes what a US keyboard has, and nothing else.
            let typed = if platform == "wayland" { "Zażółć gęślą jaźń, é 你好 € ~!" } else { "Hello, World! {~}" };
            let actions = json!([
                { "action": "click", "x": 900, "y": 500 },
                { "action": "key", "keys": "ctrl+Home" },
                { "action": "type", "text": typed },
                { "action": "key", "keys": "ctrl+s" },
            ]);
            let out = run(&mut r, &mut w, session, &dir, "ScreenInput", json!({ "actions": actions })).await;
            eprintln!("{platform}: {}", text(&out));
            if let (Ok(keep), Some(Block::Image { data, .. })) = (std::env::var("KAPELLE_LIVE_SHOT"), out.blocks.last()) {
                fs::write(format!("{keep}-{platform}.png"), &data[..]).unwrap();
            }
            let started = Instant::now();
            while fs::read_to_string(&file).unwrap() != format!("{typed}{lines}") {
                assert!(started.elapsed() < Duration::from_secs(5), "{platform}: {:?}", fs::read_to_string(&file).unwrap().lines().next());
                sleep(Duration::from_millis(50)).await;
            }
            // Scrolled down, what is under the pointer is a line far from the first.
            let actions = json!([
                { "action": "scroll", "x": 900, "y": 500, "amount": 20 },
                { "action": "click", "x": 900, "y": 500 },
                { "action": "key", "keys": "Home" },
                { "action": "type", "text": "HERE " },
                { "action": "key", "keys": "ctrl+s" },
            ]);
            run(&mut r, &mut w, session, &dir, "ScreenInput", json!({ "actions": actions, "screenshot": "none" })).await;
            sleep(Duration::from_secs(1)).await;
            let at = fs::read_to_string(&file).unwrap().lines().position(|line| line.starts_with("HERE "));
            eprintln!("{platform}: scrolled to line {at:?}");
            assert!(at.is_some_and(|at| at > 30), "{platform}: {at:?}");
            run(&mut r, &mut w, session, &dir, "ScreenInput", json!({ "actions": [{ "action": "key", "keys": "ctrl+q" }], "screenshot": "none" })).await;
        }
        service.abort();
        let _ = service.await;
    })
    .await;
}

fn session_of(pid: i32) -> Option<i32> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat.rsplit_once(')')?.1.split_whitespace().nth(3)?.parse().ok()
}

/// The pids of processes whose command line matches `pattern`.
fn pgrep(pattern: &str) -> Vec<i32> {
    let out = std::process::Command::new("pgrep").args(["-f", pattern]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().filter_map(|line| line.trim().parse().ok()).collect()
}
