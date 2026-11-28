//! `kapelle --add-project <machine>:<path>`, end to end: the "PC" is a `kapelle --serve` on this
//! machine, reached through a fake ssh (`fake_ssh.sh`), with its own data in the same temp dir.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use kapelle_core::model::Project;
use kapelle_core::store::Store;

struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    /// A config with the machine `PC`, reached through `ssh`.
    fn with_ssh(ssh: &Path) -> Env {
        let dir = tempfile::tempdir().unwrap();
        let env = Env { dir };
        std::fs::create_dir_all(env.config_file().parent().unwrap()).unwrap();
        let config = serde_json::json!({ "sshCommand": ssh, "machines": [{ "name": "PC", "ssh": "fake-pc" }] });
        std::fs::write(env.config_file(), config.to_string()).unwrap();
        env
    }

    /// Adds the profiles `Work` and `Personal` to the config, and gives back their ids.
    fn with_profiles(self) -> (Env, [String; 2]) {
        let ids = ["5b2f4e0a-6c1d-4f43-9a55-0d6f0a1b2c3d".to_owned(), "9c7e1a22-3b8f-4d0e-8f66-1e2d3c4b5a69".to_owned()];
        let mut config: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(self.config_file()).unwrap()).unwrap();
        config["profiles"] = serde_json::json!([{ "id": ids[0], "name": "Work" }, { "id": ids[1], "name": "Personal" }]);
        std::fs::write(self.config_file(), config.to_string()).unwrap();
        (self, ids)
    }

    fn new() -> Env {
        Env::with_ssh(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake_ssh.sh"))
    }

    fn config_file(&self) -> PathBuf {
        self.dir.path().join("config/kapelle/profiles/t/config.json")
    }

    fn kapelle(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_kapelle"));
        command
            .args(args)
            .env("XDG_DATA_HOME", self.dir.path().join("data"))
            .env("XDG_CONFIG_HOME", self.dir.path().join("config"))
            .env("XDG_RUNTIME_DIR", self.dir.path())
            .env("PATH", "/usr/bin:/bin")
            .env("KAPELLE_BIN", env!("CARGO_BIN_EXE_kapelle"))
            .env("KAPELLE_REMOTE_START", "direct")
            .env("KAPELLE_REMOTE_IDLE_SECS", "2")
            .env_remove("RUST_LOG")
            .env_remove("XDG_ACTIVATION_TOKEN")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("DISPLAY")
            .env_remove("QT_QPA_PLATFORM")
            .env_remove("KAPELLE_REMOTE_CAPTURE")
            .stdin(Stdio::null());
        command
    }

    fn add(&self, arg: &str) -> Output {
        self.kapelle(&["--data", "t", "--add-project", arg]).output().unwrap()
    }

    /// Waits until a Kapelle has claimed the data.
    fn wait_for_claim(&self) {
        // SAFETY: getuid can't fail.
        let sockets = self.dir.path().join(format!("kapelle-{}", unsafe { libc::getuid() }));
        let started = Instant::now();
        while !sockets.read_dir().is_ok_and(|mut entries| entries.next().is_some()) {
            assert!(started.elapsed() < Duration::from_secs(5), "no instance socket after 5 s");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// A folder on the "PC", which is this machine, by its real path.
    fn folder(&self, name: &str) -> PathBuf {
        let folder = self.dir.path().join("pc").join(name);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::canonicalize(folder).unwrap()
    }

    /// The projects in the laptop's data `t` that live on another machine.
    fn remote_projects(&self) -> Vec<Project> {
        let store = Store::open(&self.dir.path().join("data/kapelle/profiles/t/kapelle.sqlite")).unwrap();
        store.projects().unwrap().into_iter().filter(|project| project.machine != store.machine()).collect()
    }
}

fn texts(output: &Output) -> (String, String) {
    (String::from_utf8_lossy(&output.stdout).into_owned(), String::from_utf8_lossy(&output.stderr).into_owned())
}

#[test]
fn adds_a_project_once() {
    let env = Env::new();
    let folder = env.folder("my proj");
    // Through a link: the PC's answer, the folder's real path, is the one kept.
    let link = env.dir.path().join("link");
    std::os::unix::fs::symlink(&folder, &link).unwrap();
    let output = env.add(&format!("PC:{}", link.display()));
    let (stdout, stderr) = texts(&output);
    assert_eq!(output.status.code(), Some(0), "{stdout}{stderr}");
    assert_eq!(stdout, format!("Added PC:{}\n", folder.display()), "{stderr}");
    // Again, by its real path: the same project.
    let output = env.add(&format!("PC:{}", folder.display()));
    let (stdout, stderr) = texts(&output);
    assert_eq!(output.status.code(), Some(0), "{stdout}{stderr}");
    assert_eq!(stdout, format!("Added PC:{}\n", folder.display()), "{stderr}");
    let projects = env.remote_projects();
    assert_eq!(projects.iter().map(|project| (project.path.clone(), project.title.as_str())).collect::<Vec<_>>(), [(folder, "my proj")]);
}

#[test]
fn a_missing_folder_is_the_pcs_problem() {
    let env = Env::new();
    let missing = env.dir.path().join("pc/nowhere");
    let output = env.add(&format!("PC:{}", missing.display()));
    let (stdout, stderr) = texts(&output);
    assert_eq!(output.status.code(), Some(1), "{stdout}{stderr}");
    assert!(stderr.contains(&format!("{} isn't a folder on ", missing.display())), "{stderr}");
    assert!(env.remote_projects().is_empty());
}

#[test]
fn an_unknown_machine_is_named() {
    let env = Env::new();
    let output = env.add(&format!("Lab:{}", env.folder("work").display()));
    let (stdout, stderr) = texts(&output);
    assert_eq!(output.status.code(), Some(1), "{stdout}{stderr}");
    assert!(stderr.contains(&format!("No machine named \"Lab\" in {}", env.config_file().display())), "{stderr}");
}

#[test]
fn a_malformed_argument_is_a_usage_error() {
    let env = Env::new();
    for arg in ["PC", "PC:", ":/x", "PC:relative/path"] {
        let output = env.add(arg);
        let (stdout, stderr) = texts(&output);
        assert_eq!(output.status.code(), Some(2), "{arg}: {stdout}{stderr}");
        assert!(stderr.starts_with("error: --add-project"), "{arg}: {stderr}");
    }
}

#[test]
fn a_machine_that_never_answers_is_given_up() {
    // An "ssh" that connects nowhere and never ends.
    let dir = tempfile::tempdir().unwrap();
    let ssh = dir.path().join("ssh");
    std::fs::write(&ssh, "#!/bin/sh\nexec sleep 60\n").unwrap();
    std::fs::set_permissions(&ssh, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let env = Env::with_ssh(&ssh);
    let started = Instant::now();
    let output = env.kapelle(&["--data", "t", "--add-project", "PC:/home/me/proj"]).env("KAPELLE_ADD_PROJECT_SECS", "2").output().unwrap();
    let (stdout, stderr) = texts(&output);
    assert_eq!(output.status.code(), Some(1), "{stdout}{stderr}");
    assert!(stderr.contains("PC didn't answer within 2 seconds"), "{stderr}");
    assert!(started.elapsed() < Duration::from_secs(10), "took {:?}", started.elapsed());
}

/// A child that is killed if the test fails, so that it doesn't hold the test's output open.
struct Killed(Child);

impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Lines a child writes to its stderr, as they come.
fn lines_of(child: &mut Child) -> std::sync::mpsc::Receiver<String> {
    let (line, lines) = std::sync::mpsc::channel();
    let stderr = BufReader::new(child.stderr.take().unwrap());
    std::thread::spawn(move || {
        for text in stderr.lines().map_while(Result::ok) {
            let _ = line.send(text);
        }
    });
    lines
}

#[test]
fn a_running_kapelle_is_asked_to_add_it() {
    let env = Env::new();
    let folder = env.folder("work");
    let mut headless = Killed(env.kapelle(&["--headless", "--data", "t"]).stderr(Stdio::piped()).spawn().unwrap());
    let lines = lines_of(&mut headless.0);
    env.wait_for_claim();
    let output = env.add(&format!("PC:{}", folder.display()));
    let (stdout, stderr) = texts(&output);
    assert_eq!(output.status.code(), Some(0), "{stdout}{stderr}");
    assert!(stdout.starts_with(&format!("Asked the Kapelle running on this data to add PC:{}", folder.display())), "{stdout}");
    // The running one says so in its log, having no window.
    let added = format!("Added PC:{}", folder.display());
    let asked = Instant::now();
    let mut seen = Vec::new();
    while !seen.last().is_some_and(|line: &String| line.contains(&added)) {
        let left = Duration::from_secs(30).saturating_sub(asked.elapsed());
        match lines.recv_timeout(left) {
            Ok(line) => seen.push(line),
            Err(_) => panic!("the running Kapelle didn't say it added the project:\n{}", seen.join("\n")),
        }
    }
    // SAFETY: a signal to a process we started and haven't waited for.
    unsafe { libc::kill(headless.0.id() as libc::pid_t, libc::SIGTERM) };
    assert_eq!(headless.0.wait().unwrap().code(), Some(0));
    assert_eq!(env.remote_projects().into_iter().map(|project| project.path).collect::<Vec<_>>(), [folder]);
}

#[test]
fn an_add_handed_to_one_without_a_window_is_done_too() {
    // A PC slow to answer, so that the first add still waits when the second comes.
    let dir = tempfile::tempdir().unwrap();
    let ssh = dir.path().join("ssh");
    let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake_ssh.sh");
    std::fs::write(&ssh, format!("#!/bin/sh\nsleep 2\nexec '{}' \"$@\"\n", fake.display())).unwrap();
    std::fs::set_permissions(&ssh, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let env = Env::with_ssh(&ssh);
    let (one, two) = (env.folder("one"), env.folder("two"));
    let mut first = env.kapelle(&["--data", "t", "--add-project", &format!("PC:{}", one.display())]);
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || done.send(first.output().unwrap()));
    env.wait_for_claim();
    let output = env.add(&format!("PC:{}", two.display()));
    let (stdout, stderr) = texts(&output);
    assert_eq!(output.status.code(), Some(0), "{stdout}{stderr}");
    assert!(stdout.starts_with(&format!("Asked the Kapelle running on this data to add PC:{}", two.display())), "{stdout}");
    let output = finished.recv_timeout(Duration::from_secs(60)).expect("the first add still runs after 60 s");
    let (stdout, stderr) = texts(&output);
    assert_eq!(output.status.code(), Some(0), "{stdout}{stderr}");
    assert_eq!(stdout, format!("Added PC:{}\n", one.display()), "{stderr}");
    assert!(stderr.contains(&format!("Added PC:{}", two.display())), "{stderr}");
    let mut added: Vec<PathBuf> = env.remote_projects().into_iter().map(|project| project.path).collect();
    added.sort();
    assert_eq!(added, [one, two]);
}

#[test]
fn adds_a_project_into_a_profile() {
    let (env, ids) = Env::new().with_profiles();
    let folder = env.folder("work");
    let output = env.kapelle(&["--data", "t", "--add-project", &format!("PC:{}", folder.display()), "--in", "Personal"]).output().unwrap();
    let (stdout, stderr) = texts(&output);
    assert_eq!(output.status.code(), Some(0), "{stdout}{stderr}");
    let projects = env.remote_projects();
    assert_eq!(projects.iter().map(|project| (project.path.clone(), project.profile.map(|id| id.to_string()))).collect::<Vec<_>>(), [(folder, Some(ids[1].clone()))]);
}

#[test]
fn in_without_add_project_is_a_usage_error() {
    let (env, _) = Env::new().with_profiles();
    let output = env.kapelle(&["--data", "t", "--in", "Work"]).output().unwrap();
    let (stdout, stderr) = texts(&output);
    assert_eq!(output.status.code(), Some(2), "{stdout}{stderr}");
    assert!(stderr.starts_with("error: --in goes with --add-project"), "{stderr}");
}

#[test]
fn an_unknown_profile_is_refused_before_anything_starts() {
    let (env, _) = Env::new().with_profiles();
    // An "ssh" that leaves a mark if it is ever run.
    let dialed = env.dir.path().join("dialed");
    let ssh = env.dir.path().join("ssh");
    std::fs::write(&ssh, format!("#!/bin/sh\ntouch '{}'\nexec sleep 60\n", dialed.display())).unwrap();
    std::fs::set_permissions(&ssh, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let mut config: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(env.config_file()).unwrap()).unwrap();
    config["sshCommand"] = ssh.to_str().unwrap().into();
    std::fs::write(env.config_file(), config.to_string()).unwrap();
    let output = env.kapelle(&["--data", "t", "--add-project", "PC:/home/me/proj", "--in", "Lab"]).output().unwrap();
    let (stdout, stderr) = texts(&output);
    assert_eq!(output.status.code(), Some(1), "{stdout}{stderr}");
    assert!(stderr.contains(&format!("No profile named \"Lab\" in {}; the profiles are: Work, Personal", env.config_file().display())), "{stderr}");
    assert!(!dialed.exists(), "ssh was run");
    // Nor was the data claimed.
    // SAFETY: getuid can't fail.
    let sockets = env.dir.path().join(format!("kapelle-{}", unsafe { libc::getuid() }));
    assert!(!sockets.read_dir().is_ok_and(|mut entries| entries.next().is_some()), "an instance socket was left");
}
