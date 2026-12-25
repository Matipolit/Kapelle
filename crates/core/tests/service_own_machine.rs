//! A project that opens its programs on an invisible screen: its folder is here, and it runs
//! through this computer's own machine service, as one "files on PC" runs through the PC's. And
//! Show me over a `stream` connection, to the window that asks.

use crate::common;
use crate::machine_common;
use crate::service_access::machine_service_of;
use crate::service_machine_jobs::{Client, WAIT_FOR_GO, added, one_job_note, stand_in_waypipe};
use crate::service_sections::{Two, paired};

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use kapelle_core::access::stream::{self, ShowMe};
use kapelle_core::access::{Identity, Show};
use kapelle_core::config::{Allows, Config};
use kapelle_core::model::{Id, ItemBody, Project, ThreadState};
use kapelle_core::protocol::{Command, Event};
use kapelle_core::service;
use serde_json::json;

const FILES: Allows = Allows { steer: true, files: true, projects: true };

/// This computer's machine service for `h`, stopped with what is returned.
struct Own {
    _stop: tokio::sync::oneshot::Sender<()>,
    screens: tempfile::TempDir,
}

fn own_machine(h: &Harness) -> Own {
    let id = kapelle_core::store::Store::open(&h.paths().database()).unwrap().machine();
    let screens = tempfile::tempdir().unwrap();
    Own { _stop: machine_service_of(h, id, screens.path()), screens }
}

/// Stops the jobs the service in `h`'s folders started, when the test ends.
struct StopJobs(PathBuf);

impl Drop for StopJobs {
    fn drop(&mut self) {
        machine_common::stop_jobs(&self.0);
    }
}

fn stop_jobs_of(h: &Harness) -> StopJobs {
    StopJobs(h.project_dir().parent().unwrap().to_path_buf())
}

/// A project in a folder of its own on `h`, its programs on an invisible screen.
fn add_with_screen(h: &Harness) -> Project {
    let folder = h.project_dir().with_file_name("work");
    std::fs::create_dir(&folder).unwrap();
    h.send(Command::AddProject { path: folder.clone(), profile: None, machine: None, screen: true });
    let event = h.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.iter().any(|p| p.path == folder)));
    let Event::Sidebar { projects, .. } = event else { unreachable!() };
    projects.into_iter().find(|p| p.path == folder).unwrap()
}

/// A thread of `project`, open, whose first turn waits for the approval returned; and a
/// connection to the `kapelle` tools as its agent.
fn begin(h: &Harness, project: Id) -> (Id, Id, Client) {
    let thread = Id::new();
    h.send(Command::OpenThread { thread });
    h.send(send(thread, project, "Work."));
    let asked = h.wait(|e| added(e, |body| matches!(body, ItemBody::Approval { .. })));
    let Event::ItemAdded { item } = asked else { unreachable!() };
    let mut client = Client::connect(h, &h.mcp_token(thread));
    client.initialize();
    (thread, item.id, client)
}

fn approve(h: &Harness, thread: Id, approval: Id) {
    h.send(Command::AnswerApproval { thread, item: approval, allow: true });
    h.wait_thread(thread, |view| !view.turn_running);
}

#[test]
fn a_project_with_a_screen_runs_its_jobs_through_the_machine_service() {
    let mut h = Harness::new("pc_jobs");
    let _jobs = stop_jobs_of(&h);
    let _own = own_machine(&h);
    let project = add_with_screen(&h);
    assert!(project.screen);
    let (thread, approval, mut client) = begin(&h, project.id);
    let job = client.background(2, "wait", WAIT_FOR_GO);
    approve(&h, thread, approval);
    h.wait_thread(thread, |view| view.jobs_running == 1);
    // The job is the machine service's: it outlives Kapelle.
    let kept = kapelle_core::machine::server::store::JobStore::open(&h.paths().remote_database()).unwrap().jobs_page(None, 0).0;
    assert_eq!(kept.iter().map(|info| info.id).collect::<Vec<_>>(), [job]);
    h.restart();
    h.wait(|e| matches!(e, Event::Sidebar { .. }));
    let restored = h.wait_thread(thread, |view| view.jobs_running == 1);
    assert_eq!((restored.state, restored.thread.pc_jobs[0].id), (ThreadState::Working, job));
    h.send(Command::OpenThread { thread });
    std::fs::write(project.path.join("go"), "").unwrap();
    let event = h.wait(|e| added(e, |body| matches!(body, ItemBody::JobNote { .. })));
    let Event::ItemAdded { item } = event else { unreachable!() };
    let ItemBody::JobNote { title, text, .. } = item.body else { unreachable!() };
    assert_eq!(text, one_job_note(&title, "wait", job));
    h.wait_thread(thread, |view| view.jobs_running == 0 && !view.turn_running);
    // This computer isn't one of the machines in the settings.
    assert!(!h.history().iter().any(|e| matches!(e, Event::Machines { machines, .. } if !machines.is_empty())));
    assert!(h.history().iter().any(|e| matches!(e, Event::Machines { own: Some(own), .. } if own.connected)));
}

#[test]
fn an_agent_in_such_a_project_has_kapelles_tools() {
    let h = Harness::new("pc_jobs");
    let _jobs = stop_jobs_of(&h);
    let _own = own_machine(&h);
    let project = add_with_screen(&h);
    let (thread, approval, mut client) = begin(&h, project.id);
    let argv = session_argvs(&h.log()).pop().unwrap();
    assert!(argv.iter().any(|arg| arg == "--tools"), "{argv:?}");
    let prompt = argv.iter().find(|arg| arg.contains("invisible screen")).expect("the prompt says where it works");
    assert!(prompt.contains(&*project.path.to_string_lossy()) && !prompt.contains("another machine"), "{prompt}");
    assert_eq!(session_cwds(&h.log()), [h.stand_in(project.id).to_str().unwrap()]);
    // They work in the project's folder.
    assert!(client.call(2, "Bash", json!({ "command": "pwd" })).contains(project.path.to_str().unwrap()));
    approve(&h, thread, approval);
}

#[test]
fn a_screenshot_comes_from_the_invisible_screen() {
    let h = Harness::new("pc_jobs");
    let _jobs = stop_jobs_of(&h);
    let own = own_machine(&h);
    let project = add_with_screen(&h);
    let (thread, approval, mut client) = begin(&h, project.id);
    client.call(2, "Bash", json!({ "command": "true" }));
    // A program connects to the screen: it starts, and can be seen.
    let _app = std::os::unix::net::UnixStream::connect(own.screens.path().join("screen-run/kapelle-screen-1")).unwrap();
    eventually("the screen starts", || own.screens.path().join("kwin.pid").exists());
    let result = client.request(3, "tools/call", json!({ "name": "Screenshot", "arguments": {} }))["result"].clone();
    let picture = result["content"].as_array().unwrap().iter().find(|block| block["type"] == "image").unwrap_or_else(|| panic!("{result}")).clone();
    assert_eq!(kapelle_core::files::base64_decode(picture["data"].as_str().unwrap()).unwrap(), machine_common::shot_png());
    approve(&h, thread, approval);
}

#[test]
fn a_project_added_here_has_no_screen_until_asked() {
    let me = Identity::generate();
    let port = crate::service_access::free_port();
    let device = json!({ "name": "phone", "key": me.key().to_string(), "paired": 0, "may": Allows { steer: true, files: true, projects: false } });
    let config = json!({ "remoteAccess": { "enabled": true, "listen": format!("127.0.0.1:{port}"), "devices": [device] } });
    let h = Harness::with_config("turn", config, service::ssh_dialer());
    let project = h.project();
    let screen = |h: &Harness| h.sidebar().0.iter().find(|p| p.id == project).unwrap().screen;
    assert!(!screen(&h));
    h.send(Command::SetProjectScreen { project, on: true });
    h.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.iter().any(|p| p.id == project && p.screen)));
    h.send(Command::SetProjectScreen { project, on: false });
    h.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.iter().any(|p| p.id == project && !p.screen)));
    // Adding it again with one asked for changes nothing: it is as its owner set it.
    h.send(Command::AddProject { path: h.project_dir(), profile: None, machine: None, screen: true });
    h.settle(Duration::from_millis(200));
    assert!(!screen(&h));
    // A key that may not add projects can't switch it.
    let mut c = crate::service_access::connected(&h, port, me);
    c.send(Command::SetProjectScreen { project, on: true });
    assert!(crate::service_access::refused(&mut c).contains("add projects"));
    assert!(!screen(&h));
}

#[test]
fn a_thread_goes_on_the_other_way_once_the_screen_is_switched() {
    let h = Harness::new("turn");
    let _jobs = stop_jobs_of(&h);
    let _own = own_machine(&h);
    let t = Id::new();
    h.send(send(t, h.project(), "one"));
    h.wait_thread(t, |view| view.state == ThreadState::Active);
    h.send(Command::SetProjectScreen { project: h.project(), on: true });
    h.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.iter().any(|p| p.screen)));
    // At once, with its process still there: the next message has another.
    h.send(send(t, h.project(), "two"));
    eventually("a process with Kapelle's tools", || session_argvs(&h.log()).last().is_some_and(|argv| argv.iter().any(|arg| arg == "--tools")));
}

/// `project` no longer opens its programs on an invisible screen.
fn screen_off(h: &Harness, project: Id) {
    h.send(Command::SetProjectScreen { project, on: false });
    h.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.iter().any(|p| p.id == project && !p.screen)));
}

#[test]
fn stop_stops_a_command_begun_before_the_screen_was_switched() {
    let h = Harness::new("pc_jobs");
    let _jobs = stop_jobs_of(&h);
    let _own = own_machine(&h);
    let project = add_with_screen(&h);
    let (thread, _, mut client) = begin(&h, project.id);
    client.start_bash(3, json!({ "command": "echo $$ > pid; until [ -e go ] || [ ! -d \"$PWD\" ]; do sleep 0.02; done", "description": "long" }));
    let pid = || std::fs::read_to_string(project.path.join("pid")).ok().and_then(|text| text.trim().parse::<i32>().ok());
    eventually("it runs", || pid().is_some());
    screen_off(&h, project.id);
    h.send(Command::Stop { thread });
    let pid = pid().unwrap();
    eventually("the command is stopped", || !machine_common::alive(pid));
}

#[test]
fn a_job_begun_after_the_screen_was_switched_is_the_threads() {
    let mut h = Harness::new("pc_jobs");
    let _jobs = stop_jobs_of(&h);
    let _own = own_machine(&h);
    let project = add_with_screen(&h);
    let (thread, approval, mut client) = begin(&h, project.id);
    screen_off(&h, project.id);
    // The turn goes on with the tools it began with.
    let job = client.background(3, "wait", WAIT_FOR_GO);
    approve(&h, thread, approval);
    let view = h.wait_thread(thread, |view| view.jobs_running == 1);
    assert_eq!(view.thread.pc_jobs.iter().map(|job| job.id).collect::<Vec<_>>(), [job]);
    // Nor is it lost with Kapelle closed.
    h.restart();
    h.wait(|e| matches!(e, Event::Sidebar { .. }));
    h.wait_thread(thread, |view| view.jobs_running == 1);
    std::fs::write(project.path.join("go"), "").unwrap();
    h.wait_thread(thread, |view| view.jobs_running == 0);
}

// ---- Show me

/// Stand-ins for waypipe: the server's end says what it was asked to run, over two connections,
/// as a program that opens two does; the client's end keeps what comes over each in a file.
fn stand_in_ends(pc: &Harness, laptop: &Harness) -> PathBuf {
    let shown = laptop.project_dir().with_file_name("shown");
    std::fs::create_dir(&shown).unwrap();
    // `waypipe --socket <path> server -- sh -c <script>`
    let server = r#"exec python3 - "$@" <<'E'
import socket, sys
path, script = sys.argv[2], sys.argv[-1]
for n in (1, 2):
    s = socket.socket(socket.AF_UNIX); s.connect(path); s.sendall(f"shown {n}: {script}".encode()); s.shutdown(socket.SHUT_WR); s.recv(1); s.close()
E"#;
    let client = format!(
        r#"exec python3 - "$@" <<'E'
import os, socket, sys, threading
path = sys.argv[2]
s = socket.socket(socket.AF_UNIX); s.bind(path); s.listen()
def take(c):
    data = b""
    while (piece := c.recv(65536)): data += piece
    name = data[:7].decode().replace(" ", "")
    open("{0}/" + name + ".part", "wb").write(data); os.rename("{0}/" + name + ".part", "{0}/" + name)
    c.close()
while True:
    c, _ = s.accept(); threading.Thread(target=take, args=(c,), daemon=True).start()
E"#,
        shown.display()
    );
    stand_in_waypipe(pc, server);
    stand_in_waypipe(laptop, &client);
    shown
}

fn show(two: &Two, what: Show) -> Result<ShowMe, String> {
    runtime().block_on(stream::show(two.host.clone(), two.me.clone(), "laptop".into(), what, two.laptop.waypipe(), &two.laptop.paths().runtime_dir.join("show-me")))
}

/// Shows until it ends.
fn show_whole(two: &Two, what: Show) -> Result<(), String> {
    runtime().block_on(async {
        let mut shown = stream::show(two.host.clone(), two.me.clone(), "laptop".into(), what, two.laptop.waypipe(), &two.laptop.paths().runtime_dir.join("show-me")).await?;
        shown.ended().await
    })
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
}

/// A job running in a project with a screen on `pc`: its thread, itself, and the folder.
fn job_on(pc: &Harness) -> (Id, Id, PathBuf) {
    let project = add_with_screen(pc);
    let thread = Id::new();
    pc.send(Command::OpenThread { thread });
    // The harness of two paired services runs plain turns: the test is the agent.
    pc.send(send(thread, project.id, "Work."));
    pc.wait_thread(thread, |view| view.state == ThreadState::Active);
    let mut client = Client::connect(pc, &pc.mcp_token(thread));
    client.initialize();
    let job = client.background(2, "wait", WAIT_FOR_GO);
    pc.wait_thread(thread, |view| view.jobs_running == 1);
    (thread, job, project.path)
}

fn shown_text(dir: &Path, n: u32) -> String {
    let file = dir.join(format!("shown{n}"));
    eventually_within("the window's end got it", Duration::from_secs(10), || file.exists());
    std::fs::read_to_string(file).unwrap()
}

#[test]
fn show_me_streams_a_jobs_program_to_the_window_that_asks() {
    // Steering is enough for a job of a thread it may see.
    let two = paired(Allows { steer: true, files: false, projects: false });
    let _jobs = stop_jobs_of(&two.pc);
    let _own = own_machine(&two.pc);
    let (thread, job, folder) = job_on(&two.pc);
    let shown = stand_in_ends(&two.pc, &two.laptop);
    show_whole(&two, Show::Job { thread, job }).unwrap();
    for n in [1, 2] {
        let text = shown_text(&shown, n);
        let quoted = WAIT_FOR_GO.replace('\'', "'\\''");
        assert_eq!(text, format!("shown {n}: cd -- {} && exec bash -lc '{quoted}'", folder.display()));
    }
    // It isn't a job of the thread's, and nothing is left behind.
    two.pc.settle(Duration::from_millis(100));
    assert_eq!(two.pc.wait_thread(thread, |_| true).jobs_running, 1);
    for h in [&two.pc, &two.laptop] {
        let left: Vec<_> = std::fs::read_dir(h.paths().runtime_dir.join("show-me")).map(|dir| dir.flatten().map(|entry| entry.path()).collect()).unwrap_or_default();
        assert!(left.is_empty(), "{left:?}");
    }
}

#[test]
fn a_window_asks_for_a_job_of_the_pcs_itself() {
    let two = paired(Allows::PHONE);
    let _jobs = stop_jobs_of(&two.pc);
    let _own = own_machine(&two.pc);
    let (thread, job, _) = job_on(&two.pc);
    let shown = stand_in_ends(&two.pc, &two.laptop);
    let mut window = crate::service_sections::Window::new(two.me.clone());
    window.computers.sync(std::slice::from_ref(&two.host));
    let (key, dir) = (two.host.key.to_string(), two.laptop.paths().runtime_dir.join("show-me"));
    window.computers.show_job(&key, thread, job, two.laptop.waypipe(), dir.clone());
    assert!(shown_text(&shown, 1).starts_with("shown 1: cd -- "));
    // One that can't be shown says why, as that computer's word.
    window.computers.show_job(&key, thread, Id::new(), two.laptop.waypipe(), dir);
    let (origin, _) = window.wait(|e| matches!(e, Event::Problem { message } if message == "Show me couldn't start it: That job isn't running any more."));
    assert_eq!(origin, kapelle_core::window::computers::Origin::Computer(key));
}

#[test]
fn show_me_of_a_job_is_refused_to_a_key_that_may_not_steer() {
    let two = paired(Allows { steer: false, files: true, projects: false });
    let _jobs = stop_jobs_of(&two.pc);
    let _own = own_machine(&two.pc);
    let (thread, job, _) = job_on(&two.pc);
    stand_in_ends(&two.pc, &two.laptop);
    let refused = show(&two, Show::Job { thread, job }).err().unwrap();
    assert!(refused.contains("see its threads"), "{refused}");
}

#[test]
fn show_me_of_a_command_needs_files() {
    let two = paired(Allows::PHONE);
    let shown = stand_in_ends(&two.pc, &two.laptop);
    let what = || Show::Command { cwd: "/tmp".into(), command: "xclock".into() };
    let refused = show(&two, what()).err().unwrap();
    assert!(refused.contains("use its files and commands"), "{refused}");
    let laptop = two.me.key().to_string();
    two.pc.send(Command::SetAllows { key: laptop.clone(), may: FILES });
    two.pc.wait(|e| matches!(e, Event::RemoteAccess { view } if view.paired.iter().any(|p| p.may.files)));
    show_whole(&two, what()).unwrap();
    assert_eq!(shown_text(&shown, 1), "shown 1: cd -- /tmp && exec bash -lc xclock");
}

#[test]
fn turning_files_off_ends_a_command_shown() {
    let two = paired(FILES);
    stand_in_ends(&two.pc, &two.laptop);
    // The program runs on, its window up.
    let started = stand_in_waypipe(&two.pc, "exec sleep 60");
    let (ended, wait) = std::sync::mpsc::channel();
    let (host, me, waypipe, dir) = (two.host.clone(), two.me.clone(), two.laptop.waypipe(), two.laptop.paths().runtime_dir.join("show-me"));
    std::thread::spawn(move || {
        runtime().block_on(async {
            let mut shown = stream::show(host, me, "laptop".into(), Show::Command { cwd: "/tmp".into(), command: "xclock".into() }, waypipe, &dir).await.unwrap();
            let _ = ended.send(shown.ended().await);
        })
    });
    eventually("it runs", || started.exists());
    let pid: i32 = std::fs::read_to_string(&started).unwrap().lines().next().unwrap().parse().unwrap();
    assert!(machine_common::alive(pid));
    two.pc.send(Command::SetAllows { key: two.me.key().to_string(), may: Allows::PHONE });
    wait.recv_timeout(Duration::from_secs(5)).expect("it ends with the switch").ok();
    eventually("the program is stopped", || !machine_common::alive(pid));
}

#[test]
fn show_me_says_when_waypipe_is_missing() {
    let two = paired(FILES);
    let what = || Show::Command { cwd: "/tmp".into(), command: "xclock".into() };
    assert_eq!(show(&two, what()).err().unwrap(), "waypipe isn't installed on this computer");
    stand_in_waypipe(&two.laptop, "exec sleep 60");
    assert_eq!(show(&two, what()).err().unwrap(), format!("waypipe isn't installed on {}", two.host.name));
}

#[test]
fn show_me_that_fails_there_says_why() {
    let two = paired(FILES);
    stand_in_ends(&two.pc, &two.laptop);
    stand_in_waypipe(&two.pc, "echo 'bash: xclock: command not found' >&2; exit 127");
    let said = show_whole(&two, Show::Command { cwd: "/tmp".into(), command: "xclock".into() }).err().unwrap();
    assert_eq!(said, "bash: xclock: command not found");
}

#[test]
fn a_job_that_ended_isnt_shown() {
    let two = paired(FILES);
    let _own = own_machine(&two.pc);
    stand_in_ends(&two.pc, &two.laptop);
    let refused = show(&two, Show::Job { thread: Id::new(), job: Id::new() }).err().unwrap();
    assert!(refused.contains("isn't running"), "{refused}");
}

#[test]
fn a_files_on_pc_project_shows_over_stream_not_ssh() {
    let two = paired(FILES);
    let _jobs = stop_jobs_of(&two.pc);
    let _own = own_machine(&two.pc);
    let name = Config::load(&two.laptop.config_file()).machines[0].name.clone();
    assert_eq!(Config::load(&two.laptop.config_file()).machines[0].ssh, "");
    let folder = two.pc.project_dir().with_file_name("code");
    std::fs::create_dir(&folder).unwrap();
    two.laptop.send(Command::AddProject { path: folder.clone(), profile: None, machine: Some(name), screen: false });
    let added = two.laptop.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.iter().any(|p| p.path == folder)));
    let Event::Sidebar { projects, .. } = added else { unreachable!() };
    let project = projects.iter().find(|p| p.path == folder).unwrap().id;
    let thread = Id::new();
    two.laptop.send(send(thread, project, "Work."));
    two.laptop.wait_thread(thread, |view| view.state == ThreadState::Active);
    let mut client = Client::connect(&two.laptop, &two.laptop.mcp_token(thread));
    client.initialize();
    let job = client.background(2, "wait", WAIT_FOR_GO);
    two.laptop.wait_thread(thread, |view| view.jobs_running == 1);
    let shown = stand_in_ends(&two.pc, &two.laptop);
    two.laptop.send(Command::ShowJob { thread, job });
    assert!(shown_text(&shown, 1).starts_with(&format!("shown 1: cd -- {} && exec bash -lc", folder.display())));
    two.laptop.settle(Duration::from_millis(300));
    assert!(!two.laptop.history().iter().any(|e| matches!(e, Event::Problem { .. })), "{:#?}", two.laptop.history());
}

#[test]
fn at_the_computer_itself_show_me_needs_no_waypipe() {
    let h = Harness::new("pc_jobs");
    let _jobs = stop_jobs_of(&h);
    let _own = own_machine(&h);
    let project = add_with_screen(&h);
    let (thread, approval, mut client) = begin(&h, project.id);
    // Run a second time, by the user: it leaves its mark in the folder.
    let job = client.background(2, "mark", "echo x >> marks; until [ -e go ] || [ ! -d \"$PWD\" ]; do sleep 0.02; done");
    approve(&h, thread, approval);
    let marks = || std::fs::read_to_string(project.path.join("marks")).unwrap_or_default().lines().count();
    eventually("the job runs", || marks() == 1);
    h.send(Command::ShowJob { thread, job });
    eventually("it is started again", || marks() == 2);
    std::fs::write(project.path.join("go"), "").unwrap();
}

/// With the real waypipe and a real program, on an invisible desktop of its own: needs KWin,
/// waypipe and wayland-info, so it runs only when asked:
/// `cargo test -p kapelle-core --test integration -- --ignored a_real_program`.
#[test]
#[ignore]
fn a_real_program_is_shown_through_waypipe() {
    let run = tempfile::tempdir().unwrap();
    std::fs::set_permissions(run.path(), std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let mut kwin = std::process::Command::new("dbus-run-session")
        .args(["kwin_wayland", "--virtual", "--socket", "show-me-test", "--no-lockscreen"])
        .env("XDG_RUNTIME_DIR", run.path())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    eventually_within("KWin listens", Duration::from_secs(20), || run.path().join("show-me-test").exists());
    let two = paired(FILES);
    // The laptop's end shows on that desktop; the PC's end has none.
    let script = format!("export XDG_RUNTIME_DIR={} WAYLAND_DISPLAY=show-me-test\nexec waypipe \"$@\"", run.path().display());
    stand_in_waypipe(&two.laptop, &script);
    stand_in_waypipe(&two.pc, "unset WAYLAND_DISPLAY DISPLAY\nexec waypipe \"$@\"");
    let out = run.path().join("info");
    // Two programs in turn, and two at once: each has a connection of its own.
    let command = format!("wayland-info > {0}.1; wayland-info > {0}.2 & wayland-info > {0}.3; wait", out.display());
    let shown = show_whole(&two, Show::Command { cwd: "/tmp".into(), command });
    let _ = kwin.kill();
    let _ = kwin.wait();
    shown.unwrap();
    for n in 1..=3 {
        let info = std::fs::read_to_string(format!("{}.{n}", out.display())).unwrap();
        assert!(info.contains("wl_compositor") && info.contains("xdg_wm_base"), "{info}");
    }
}


/// A laptop paired with a PC that lets it use its files, with a project there and a job of its
/// thread's running: the PC, its machine service, the laptop, the job and its folder.
fn a_job_from_the_laptop() -> (Harness, Own, Harness, Id, PathBuf) {
    let port = crate::service_access::free_port();
    let pc = crate::service_access::host(port, &[]);
    let own = own_machine(&pc);
    pc.send(Command::PairDevice { may: Some(FILES) });
    let shown = crate::service_access::view(&pc, |view| view.pairing.is_some()).pairing.unwrap();
    let mut link = kapelle_core::access::pairing::PairingLink::parse(&shown.link).unwrap();
    link.direct = vec![format!("127.0.0.1:{port}")];
    let laptop = Harness::new("pc_jobs");
    laptop.send(Command::PairWithHost { link: link.to_url() });
    let machines = laptop.wait(|e| matches!(e, Event::Machines { machines, .. } if !machines.is_empty()));
    let Event::Machines { machines, .. } = machines else { unreachable!() };
    let folder = pc.project_dir().with_file_name("work");
    std::fs::create_dir(&folder).unwrap();
    laptop.send(Command::AddProject { path: folder.clone(), profile: None, machine: Some(machines[0].name.clone()), screen: false });
    let event = laptop.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.iter().any(|p| p.path == folder)));
    let Event::Sidebar { projects, .. } = event else { unreachable!() };
    let project = projects.into_iter().find(|p| p.path == folder).unwrap();
    let (thread, approval, mut client) = begin(&laptop, project.id);
    let job = client.background(2, "wait", WAIT_FOR_GO);
    approve(&laptop, thread, approval);
    laptop.wait_thread(thread, |view| view.jobs_running == 1);
    (pc, own, laptop, job, folder)
}

/// How many jobs the PC says the laptop has there, and whether it is listed for them alone.
fn jobs_said(pc: &Harness) -> Vec<(u32, bool)> {
    pc.send(Command::CheckComputers);
    pc.settle(Duration::from_millis(150));
    let view = pc.history().into_iter().rev().find_map(|e| if let Event::RemoteAccess { view } = e { Some(view) } else { None });
    view.unwrap().paired.iter().map(|paired| (paired.jobs_here, paired.gone)).collect()
}

#[test]
fn a_computers_jobs_here_are_counted_and_stopped() {
    let (pc, _own, laptop, _job, _folder) = a_job_from_the_laptop();
    let _jobs = stop_jobs_of(&pc);
    assert_eq!(jobs_said(&pc), [(1, false)]);
    // Its connection lost, and its switch turned off: the job runs on, and is still said.
    let key = pc.history().into_iter().rev().find_map(|e| if let Event::RemoteAccess { view } = e { Some(view.paired[0].key.clone()) } else { None }).unwrap();
    pc.send(Command::SetAllows { key: key.clone(), may: Allows::default() });
    assert_eq!(jobs_said(&pc), [(1, false)]);
    pc.send(Command::StopJobsOf { key });
    pc.wait(|e| matches!(e, Event::RemoteAccess { view } if view.paired[0].jobs_here == 0));
    drop(laptop);
}

#[test]
fn a_job_that_starts_is_counted_by_itself() {
    let (pc, _own, laptop, _job, _folder) = a_job_from_the_laptop();
    let _jobs = stop_jobs_of(&pc);
    // Nobody opened the page, and the laptop is still connected.
    pc.seen_or_wait(|e| matches!(e, Event::RemoteAccess { view } if view.paired.iter().any(|paired| paired.jobs_here == 1)));
    drop(laptop);
}

#[test]
fn a_computers_jobs_are_still_listed_after_it_is_removed() {
    let (mut pc, _own, laptop, _job, folder) = a_job_from_the_laptop();
    let _jobs = stop_jobs_of(&pc);
    assert_eq!(jobs_said(&pc), [(1, false)]);
    let (name, key) = pc.history().into_iter().rev().find_map(|e| if let Event::RemoteAccess { view } = e { Some((view.paired[0].name.clone(), view.paired[0].key.clone())) } else { None }).unwrap();
    pc.send(Command::RemoveDevice { key: key.clone() });
    let gone = pc.wait(|e| matches!(e, Event::RemoteAccess { view } if view.paired.iter().any(|paired| paired.gone)));
    let Event::RemoteAccess { view } = gone else { unreachable!() };
    assert_eq!((view.paired.len(), view.paired[0].name.clone(), view.paired[0].jobs_here, view.paired[0].host), (1, name, 1, false));
    // A database that can't be read says nothing of its jobs: it stays listed.
    let database = pc.paths().remote_database();
    let aside = database.with_extension("aside");
    std::fs::rename(&database, &aside).unwrap();
    std::fs::write(&database, "not a database, for now").unwrap();
    pc.send(Command::CheckComputers);
    pc.settle(Duration::from_millis(200));
    assert_eq!(Config::load(&pc.config_file()).remote_access.departed.len(), 1);
    std::fs::rename(&aside, &database).unwrap();
    // Over a restart too, and gone with the job's end, told by its process alone.
    pc.restart();
    pc.wait(|e| matches!(e, Event::RemoteAccess { view } if view.paired.iter().any(|paired| paired.gone && paired.jobs_here == 1)));
    std::fs::write(folder.join("go"), "").unwrap();
    pc.wait(|e| matches!(e, Event::RemoteAccess { view } if view.paired.is_empty()));
    assert!(Config::load(&pc.config_file()).remote_access.departed.is_empty());
    drop(laptop);
}
