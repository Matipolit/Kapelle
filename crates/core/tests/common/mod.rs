//! What the tests that run the fake `claude` share.
#![allow(dead_code)]

pub mod mcp;

use std::path::{Path, PathBuf};
use std::time::Duration;

use kapelle_core::agent::antigravity::AntigravityAdapter;
use kapelle_core::agent::claude::ClaudeAdapter;
use kapelle_core::agent::codex::CodexAdapter;
use kapelle_core::agent::{AgentEvent, Graces};
use serde_json::Value;
use tokio::sync::mpsc::UnboundedReceiver;

pub fn fake_program() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake_claude.py")
}

pub fn scenario(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scenarios").join(format!("{name}.json"))
}

/// Short, so that tests of stopping and closing don't wait seconds.
pub const GRACE: Duration = Duration::from_millis(200);

/// An adapter on the fake, following `name`, logging to `log`.
pub fn fake_adapter(name: &str, log: &Path) -> ClaudeAdapter {
    ClaudeAdapter::new(fake_program())
        .env("FAKE_CLAUDE_SCENARIO", scenario(name).to_str().unwrap())
        .env("FAKE_CLAUDE_LOG", log.to_str().unwrap())
        .scratch(log.with_file_name("scratch"))
        .graces(Graces { stop: GRACE, close: GRACE })
}

pub fn fake_codex() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake_codex.py")
}

pub fn codex_scenario(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scenarios/codex").join(format!("{name}.json"))
}

/// How long the fake Codex's shared process lives with no thread on it.
pub const CODEX_IDLE: Duration = Duration::from_millis(300);

/// How long the fake Codex is given to answer `initialize` and `debug models`: a Python that starts
/// while the whole suite runs can take over half a second. A test of a program that never answers
/// sets its own, shorter.
pub const CODEX_START_WAIT: Duration = Duration::from_secs(10);

/// A Codex adapter on the fake, following `name`, logging to `log`.
pub fn fake_codex_adapter(name: &str, log: &Path) -> CodexAdapter {
    CodexAdapter::new(fake_codex())
        .env("FAKE_CODEX_SCENARIO", codex_scenario(name).to_str().unwrap())
        .env("FAKE_CODEX_LOG", log.to_str().unwrap())
        .scratch(log.with_file_name("codex-scratch"))
        .catalog(log.with_file_name("codex-models.json"))
        .graces(Graces { stop: GRACE, close: GRACE })
        .idle(CODEX_IDLE)
        .start_wait(CODEX_START_WAIT)
}

/// An Antigravity adapter on the fake Codex, which stands in for `agy acp` too, following
/// `scenarios/agy/<name>.json`, logging to `log`.
pub fn fake_agy_adapter(name: &str, log: &Path) -> AntigravityAdapter {
    AntigravityAdapter::new(fake_codex())
        .env("FAKE_CODEX_SCENARIO", Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scenarios/agy").join(format!("{name}.json")).to_str().unwrap())
        .env("FAKE_CODEX_LOG", log.to_str().unwrap())
        .scratch(log.with_file_name("agy-scratch"))
        .graces(Graces { stop: GRACE, close: GRACE })
        .idle(CODEX_IDLE)
        .start_wait(CODEX_START_WAIT)
}

/// The JSON-RPC requests Kapelle sent the fake Codex, in order, every process's.
pub fn codex_requests(log: &Path) -> Vec<Value> {
    read_log(log).into_iter().filter_map(|mut entry| entry.get_mut("in").map(Value::take)).filter(|line| line.get("method").is_some() && line.get("id").is_some()).collect()
}

/// Everything Kapelle wrote to the fake Codex, in order.
pub fn codex_lines(log: &Path) -> Vec<Value> {
    read_log(log).into_iter().filter_map(|mut entry| entry.get_mut("in").map(Value::take)).collect()
}

/// How many fake Codex processes were started.
pub fn codex_processes(log: &Path) -> usize {
    read_log(log).iter().filter(|entry| entry.get("argv").is_some()).count()
}

/// The environment of the fake's conversation processes that `fake_claude.py` notes, in order.
pub fn session_envs(log: &Path) -> Vec<Value> {
    read_log(log)
        .into_iter()
        .filter(|entry| entry["argv"].as_array().is_some_and(|argv| argv.iter().any(|arg| arg == "--session-id" || arg == "--resume")))
        .map(|entry| entry["env"].clone())
        .collect()
}

/// What the fake wrote down: see `fake_claude.py`.
pub fn read_log(log: &Path) -> Vec<Value> {
    std::fs::read_to_string(log).unwrap_or_default().lines().map(|line| serde_json::from_str(line).unwrap()).collect()
}

/// The command lines the fake was started with, in order.
pub fn argvs(log: &Path) -> Vec<Vec<String>> {
    read_log(log)
        .iter()
        .filter_map(|entry| entry["argv"].as_array())
        .map(|argv| argv.iter().map(|arg| arg.as_str().unwrap().to_string()).collect())
        .collect()
}

/// The command lines of the conversations the fake was started for: not
/// the runs that only ask for the models or for one piece of text.
pub fn session_argvs(log: &Path) -> Vec<Vec<String>> {
    argvs(log).into_iter().filter(|argv| is_session(argv)).collect()
}

fn is_session(argv: &[String]) -> bool {
    argv.iter().any(|arg| arg == "--session-id" || arg == "--resume")
}

/// The folders the fake's conversation processes were started in, in order.
pub fn session_cwds(log: &Path) -> Vec<String> {
    read_log(log)
        .iter()
        .filter(|entry| entry["argv"].as_array().is_some_and(|argv| argv.iter().any(|arg| arg == "--session-id" || arg == "--resume")))
        .map(|entry| entry["cwd"].as_str().unwrap().to_string())
        .collect()
}

/// How many of the fake's conversation processes had their stdin closed.
pub fn closed_sessions(log: &Path) -> usize {
    let entries = read_log(log);
    let sessions: Vec<&Value> = entries
        .iter()
        .filter(|entry| entry["argv"].as_array().is_some_and(|argv| argv.iter().any(|arg| arg == "--session-id" || arg == "--resume")))
        .map(|entry| &entry["pid"])
        .collect();
    entries.iter().filter(|entry| entry["eof"] == true && sessions.contains(&&entry["pid"])).count()
}

/// Whether `argv` has `flag` followed by `value`.
pub fn has_pair(argv: &[String], flag: &str, value: &str) -> bool {
    argv.windows(2).any(|pair| pair[0] == flag && pair[1] == value)
}

/// The JSON lines the fake read on stdin.
pub fn stdin_lines(log: &Path) -> Vec<Value> {
    read_log(log).into_iter().filter_map(|mut entry| entry.get_mut("stdin").map(Value::take)).collect()
}

/// The texts of the user messages the fake was sent.
pub fn user_texts(log: &Path) -> Vec<String> {
    stdin_lines(log)
        .iter()
        .filter(|line| line["type"] == "user")
        .map(|line| line["message"]["content"][0]["text"].as_str().unwrap().to_string())
        .collect()
}

/// For each user message the fake was sent, what came after its text (images).
pub fn user_images(log: &Path) -> Vec<Vec<Value>> {
    stdin_lines(log)
        .iter()
        .filter(|line| line["type"] == "user")
        .map(|line| line["message"]["content"].as_array().unwrap()[1..].to_vec())
        .collect()
}

/// A tiny PNG as pasted: the start of one and a few bytes.
pub const PNG_BASE64: &str = "iVBORw0KGgowMTIzNDU2Nzg5";

pub fn png() -> PastedImage {
    PastedImage { media_type: "image/png".into(), data: PNG_BASE64.into() }
}

/// Events up to and including the first that `until` accepts.
pub async fn collect(events: &mut UnboundedReceiver<AgentEvent>, until: impl Fn(&AgentEvent) -> bool) -> Vec<AgentEvent> {
    let mut seen = Vec::new();
    loop {
        match tokio::time::timeout(Duration::from_secs(10), events.recv()).await {
            Ok(Some(event)) => {
                let done = until(&event);
                seen.push(event);
                if done {
                    return seen;
                }
            }
            Ok(None) => panic!("the events ended; seen: {seen:#?}"),
            Err(_) => panic!("nothing for 10 s; seen: {seen:#?}"),
        }
    }
}

// ---- The service, run on the fake -------------------------------------

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Instant;

use kapelle_core::agent::Adapter;
use kapelle_core::config::Paths;
use kapelle_core::model::{Id, ModelChoice, PastedImage, PermissionMode, Project, Thread, Ts};
use kapelle_core::protocol::{Command, Event, ThreadView};
use kapelle_core::clock::Clock;
use kapelle_core::service::{self, Dialer, Handle, ServiceConfig, Timings};

/// The system's clock, moved by however much a test says.
#[derive(Default)]
pub struct OffsetClock {
    offset: AtomicI64,
}

impl OffsetClock {
    pub fn advance(&self, by: Duration) {
        self.offset.fetch_add(by.as_millis() as i64, Ordering::SeqCst);
    }
}

impl Clock for OffsetClock {
    fn now(&self) -> Ts {
        kapelle_core::clock::SystemClock.now() + self.offset.load(Ordering::SeqCst)
    }
}

/// How long a wait may take before the test fails.
const PATIENCE: Duration = Duration::from_secs(5);

/// How long a session of a project on another machine waits for the project's instructions,
/// unless a test says.
const CONTEXT_WAIT: Duration = Duration::from_secs(15);

/// How long the window waits for another machine's answer, unless a test says.
const ASK_WAIT: Duration = Duration::from_secs(35);

/// How long a link is kept with nothing of its machine left, unless a test says: Kapelle's own.
const LINK_GRACE: Duration = Duration::from_secs(300);

/// How long an agent's request for a secret waits for the user, unless a test says: Kapelle's own.
const SECRET_WAIT: Duration = Duration::from_secs(30 * 60);

/// The model a test sends with unless it says otherwise.
pub fn default_model() -> ModelChoice {
    ModelChoice { provider: "claude".into(), model: "default".into(), options: [("effort".into(), "high".into())].into() }
}

/// A first or further message to `thread`.
/// A message with pasted images.
pub fn send_images(thread: Id, project: Id, text: &str, images: Vec<PastedImage>) -> Command {
    Command::Send { thread, project, text: text.into(), images, files: Vec::new(), model: default_model(), permission_mode: PermissionMode::FullAccess, profile: None }
}

pub fn send(thread: Id, project: Id, text: &str) -> Command {
    Command::Send { thread, project, text: text.into(), images: Vec::new(), files: Vec::new(), model: default_model(), permission_mode: PermissionMode::FullAccess, profile: None }
}

/// A service on throwaway folders, its agent the fake `claude` following
/// one scenario, with one project already added.
pub struct Harness {
    dir: tempfile::TempDir,
    scenario: String,
    program: PathBuf,
    handle: Option<Handle>,
    events: Receiver<Event>,
    /// Every event taken from `events` so far.
    seen: RefCell<Vec<Event>>,
    pub clock: Arc<OffsetClock>,
    project: Id,
    scratch: Id,
    /// How the service reaches other machines.
    dialer: Dialer,
    waits: Waits,
    /// The Codex there is besides Claude: its scenario, and the program in `codex`'s place.
    codex: Option<(String, PathBuf)>,
    /// The program in `agy`'s place, when there is an Antigravity besides Claude.
    antigravity: Option<PathBuf>,
}

/// How long the service waits for other machines and for the user's secrets, and whether it has
/// a runtime folder to write secrets in.
#[derive(Clone, Copy)]
struct Waits {
    /// For the project's instructions, a session of a project on another machine.
    context: Duration,
    /// For another machine's answer, the window.
    ask: Duration,
    /// To close a link once nothing of its machine is left.
    link_grace: Duration,
    /// For the user to give or refuse a secret an agent asked for.
    secret: Duration,
    /// Secrets are written in `Harness::secrets_dir`; without, there is no runtime folder.
    secrets: bool,
}

/// Unless a test says.
const WAITS: Waits = Waits { context: CONTEXT_WAIT, ask: ASK_WAIT, link_grace: LINK_GRACE, secret: SECRET_WAIT, secrets: true };

impl Harness {
    pub fn new(scenario: &str) -> Harness {
        Harness::with_program(scenario, fake_program())
    }

    /// With something else in `claude`'s place.
    pub fn with_program(scenario: &str, program: PathBuf) -> Harness {
        Harness::starting(scenario, program, None, service::ssh_dialer(), WAITS, None, None, None)
    }

    /// With Codex too, on the fake following `codex` (`scenarios/codex/<codex>.json`).
    pub fn with_codex(scenario: &str, codex: &str) -> Harness {
        Harness::starting(scenario, fake_program(), None, service::ssh_dialer(), WAITS, Some((codex.into(), fake_codex())), None, None)
    }

    /// With Codex too, `program` in `codex`'s place.
    pub fn with_codex_program(scenario: &str, program: PathBuf) -> Harness {
        Harness::starting(scenario, fake_program(), None, service::ssh_dialer(), WAITS, Some((String::new(), program)), None, None)
    }

    /// As `with_config`, with Codex too, on the fake following `codex`.
    pub fn with_config_and_codex(scenario: &str, config: Value, dialer: Dialer, codex: &str) -> Harness {
        Harness::starting(scenario, fake_program(), Some(config), dialer, WAITS, Some((codex.into(), fake_codex())), None, None)
    }

    /// With `config` in the config file from the start, and other machines
    /// reached through `dialer`.
    pub fn with_config(scenario: &str, config: Value, dialer: Dialer) -> Harness {
        Harness::starting(scenario, fake_program(), Some(config), dialer, WAITS, None, None, None)
    }

    /// As `with_config`, a session of a project on another machine waiting `context_wait` for
    /// the project's instructions.
    pub fn with_context_wait(scenario: &str, config: Value, dialer: Dialer, context_wait: Duration) -> Harness {
        Harness::starting(scenario, fake_program(), Some(config), dialer, Waits { context: context_wait, ..WAITS }, None, None, None)
    }

    /// As `with_config`, the window waiting `ask_wait` for another machine's answer.
    pub fn with_ask_wait(scenario: &str, config: Value, dialer: Dialer, ask_wait: Duration) -> Harness {
        Harness::starting(scenario, fake_program(), Some(config), dialer, Waits { ask: ask_wait, ..WAITS }, None, None, None)
    }

    /// As `with_config`, a link kept `link_grace` once nothing of its machine is left.
    pub fn with_link_grace(scenario: &str, config: Value, dialer: Dialer, link_grace: Duration) -> Harness {
        Harness::starting(scenario, fake_program(), Some(config), dialer, Waits { link_grace, ..WAITS }, None, None, None)
    }

    /// An agent's request for a secret waiting `secret_wait` for the user.
    pub fn with_secret_wait(scenario: &str, secret_wait: Duration) -> Harness {
        Harness::starting(scenario, fake_program(), None, service::ssh_dialer(), Waits { secret: secret_wait, ..WAITS }, None, None, None)
    }

    /// With no runtime folder to write secrets in, as without `XDG_RUNTIME_DIR`.
    pub fn without_runtime_dir(scenario: &str) -> Harness {
        Harness::starting(scenario, fake_program(), None, service::ssh_dialer(), Waits { secrets: false, ..WAITS }, None, None, None)
    }

    /// With Codex too, on the fake following `codex`, and the plan's usage kept, its shared reading
    /// holding `response` (fresh, so nothing is fetched).
    pub fn with_codex_and_usage(scenario: &str, codex: &str, response: Value) -> Harness {
        Harness::starting(scenario, fake_program(), None, service::ssh_dialer(), WAITS, Some((codex.into(), fake_codex())), Some(response), None)
    }

    /// As `with_config`, with Antigravity too, `program` in `agy`'s place.
    pub fn with_config_and_antigravity(scenario: &str, config: Value, dialer: Dialer, program: PathBuf) -> Harness {
        Harness::starting(scenario, fake_program(), Some(config), dialer, WAITS, None, None, Some(program))
    }

    fn starting(scenario: &str, program: PathBuf, config: Option<Value>, dialer: Dialer, waits: Waits, codex: Option<(String, PathBuf)>, usage: Option<Value>, antigravity: Option<PathBuf>) -> Harness {
        let dir = tempfile::tempdir().unwrap();
        if let Some(response) = usage {
            // Signed in, with a reading fetched just now.
            std::fs::write(dir.path().join("credentials.json"), r#"{"claudeAiOauth": {"accessToken": "t"}}"#).unwrap();
            let fetched_at = kapelle_core::clock::SystemClock.now() / 1000;
            let file = kapelle_core::usage::UsageFile { version: 1, fetched_at: Some(fetched_at), response: Some(response), error: None, retry_after: None };
            file.write(&dir.path().join("shared/usage.json")).unwrap();
        }
        std::fs::create_dir(dir.path().join("project")).unwrap();
        std::fs::create_dir(dir.path().join("t3")).unwrap();
        if let Some(config) = config {
            std::fs::create_dir(dir.path().join("config")).unwrap();
            std::fs::write(dir.path().join("config/config.json"), serde_json::to_string_pretty(&config).unwrap()).unwrap();
        }
        let clock = Arc::new(OffsetClock::default());
        let (handle, events) = start(dir.path(), scenario, &program, clock.clone(), dialer.clone(), waits, codex.as_ref(), antigravity.as_ref());
        let mut harness = Harness {
            dir,
            scenario: scenario.into(),
            program,
            handle: Some(handle),
            events,
            seen: RefCell::default(),
            clock,
            project: Id::new(),
            scratch: Id::new(),
            dialer,
            waits,
            codex,
            antigravity,
        };
        harness.send(Command::AddProject { path: harness.project_dir(), profile: None, machine: None, screen: false });
        let added = harness.wait(|event| matches!(event, Event::Sidebar { projects, .. } if !projects.is_empty()));
        let Event::Sidebar { projects, scratch, .. } = added else { unreachable!() };
        harness.project = projects[0].id;
        harness.scratch = scratch.expect("the service names the scratch project");
        harness
    }

    pub fn project(&self) -> Id {
        self.project
    }

    pub fn project_dir(&self) -> PathBuf {
        self.dir.path().join("project")
    }

    /// The id of the project kept for scratch chats, made or not.
    pub fn scratch(&self) -> Id {
        self.scratch
    }

    /// Where the service keeps things, as it was started with.
    pub fn paths(&self) -> Paths {
        let dir = self.dir.path();
        Paths { data_dir: dir.join("data"), config_file: dir.join("config/config.json"), runtime_dir: dir.join("run") }
    }

    /// The service's config file.
    pub fn config_file(&self) -> PathBuf {
        self.dir.path().join("config/config.json")
    }

    /// Where pasted images are kept.
    pub fn pasted_dir(&self) -> PathBuf {
        self.dir.path().join("data/pasted")
    }

    /// Where scratch chats' folders are made.
    pub fn scratch_root(&self) -> PathBuf {
        self.dir.path().join("data/scratch")
    }

    /// The folder a session of `project`, on another machine, is started in on this one.
    pub fn stand_in(&self, project: Id) -> PathBuf {
        self.dir.path().join("data/remote").join(project.to_string())
    }

    /// T3 Code's home as the service sees it: empty until a test fills it.
    pub fn t3_home(&self) -> PathBuf {
        self.dir.path().join("t3")
    }

    /// `thread` as the sidebar last showed it.
    pub fn thread(&self, thread: Id) -> Thread {
        self.sidebar().1.into_iter().find(|view| view.thread.id == thread).expect("the thread is in the sidebar").thread
    }

    /// Where the fake writes what it was started with and sent.
    pub fn log(&self) -> PathBuf {
        self.dir.path().join("fake.log")
    }

    /// What the fake Codex wrote down.
    pub fn codex_log(&self) -> PathBuf {
        self.dir.path().join("codex.log")
    }

    pub fn send(&self, command: Command) {
        self.handle.as_ref().expect("the service is running").send(command);
    }

    /// Where the service looks for waypipe, for Show me: nothing is there until a test puts a
    /// stand-in.
    pub fn waypipe(&self) -> PathBuf {
        self.dir.path().join("waypipe")
    }

    /// Where the service writes the secrets the user gives agents.
    pub fn secrets_dir(&self) -> PathBuf {
        self.dir.path().join("secrets")
    }

    /// Where the service listens for the `kapelle` MCP tools' bridges.
    pub fn mcp_socket(&self) -> PathBuf {
        self.dir.path().join("run/mcp.sock")
    }

    /// The token a bridge for `thread`'s session shows.
    pub fn mcp_token(&self, thread: Id) -> String {
        self.handle.as_ref().expect("the service is running").mcp_token(thread)
    }

    /// The next event `wanted` accepts, of those not looked at yet.
    pub fn wait(&self, wanted: impl Fn(&Event) -> bool) -> Event {
        let deadline = Instant::now() + PATIENCE;
        loop {
            match self.events.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(event) => {
                    self.seen.borrow_mut().push(event.clone());
                    if wanted(&event) {
                        return event;
                    }
                }
                Err(RecvTimeoutError::Timeout) => panic!("waited {PATIENCE:?} in vain; seen: {:#?}", self.seen.borrow()),
                Err(RecvTimeoutError::Disconnected) => panic!("the service ended; seen: {:#?}", self.seen.borrow()),
            }
        }
    }

    /// The newest event `wanted` accepts: one already looked at, or the
    /// next to come. For events that may have gone by during an earlier wait.
    pub fn seen_or_wait(&self, wanted: impl Fn(&Event) -> bool) -> Event {
        let seen = self.seen.borrow().iter().rev().find(|event| wanted(event)).cloned();
        seen.unwrap_or_else(|| self.wait(wanted))
    }

    /// Whether an event `wanted` accepts was looked at already.
    pub fn has_seen(&self, wanted: impl Fn(&Event) -> bool) -> bool {
        self.seen.borrow().iter().any(wanted)
    }

    /// Takes what has arrived for the next `time`, matching nothing.
    pub fn settle(&self, time: Duration) {
        let deadline = Instant::now() + time;
        while let Ok(event) = self.events.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            self.seen.borrow_mut().push(event);
        }
    }

    /// Every event looked at so far, oldest first.
    pub fn history(&self) -> Vec<Event> {
        self.seen.borrow().clone()
    }

    /// The sidebar as last sent.
    pub fn sidebar(&self) -> (Vec<Project>, Vec<ThreadView>) {
        self.settle(Duration::ZERO);
        self.seen
            .borrow()
            .iter()
            .rev()
            .find_map(|event| match event {
                Event::Sidebar { projects, threads, .. } => Some((projects.clone(), threads.clone())),
                _ => None,
            })
            .expect("a sidebar")
    }

    /// `thread` as the sidebar shows it, once `wanted` accepts it.
    pub fn wait_thread(&self, thread: Id, wanted: impl Fn(&ThreadView) -> bool) -> ThreadView {
        let find = |threads: &[ThreadView]| threads.iter().find(|view| view.thread.id == thread && wanted(view)).cloned();
        if let Some(view) = find(&self.sidebar().1) {
            return view;
        }
        let event = self.wait(|event| matches!(event, Event::Sidebar { threads, .. } if find(threads).is_some()));
        let Event::Sidebar { threads, .. } = event else { unreachable!() };
        find(&threads).unwrap()
    }

    /// Stops the service and starts it again on the same folders.
    pub fn restart(&mut self) {
        self.stop();
        let (handle, events) = start(self.dir.path(), &self.scenario, &self.program, self.clock.clone(), self.dialer.clone(), self.waits, self.codex.as_ref(), self.antigravity.as_ref());
        self.handle = Some(handle);
        self.events = events;
        self.seen.borrow_mut().clear();
    }

    /// Stops the service as Kapelle restarting itself does (`Handle::restart`: an update, Restart
    /// now), and starts it again on the same folders.
    pub fn restart_itself(&mut self) {
        if let Some(handle) = self.handle.take() {
            handle.restart();
        }
        self.restart();
    }

    /// Stops the service; it has ended when this returns.
    pub fn stop(&mut self) {
        self.handle = None;
    }

    /// The database's file, for looking inside once the service stopped.
    pub fn database(&self) -> PathBuf {
        self.dir.path().join("data/kapelle.sqlite")
    }
}

fn start(dir: &Path, scenario: &str, program: &Path, clock: Arc<OffsetClock>, dialer: Dialer, waits: Waits, codex: Option<&(String, PathBuf)>, antigravity: Option<&PathBuf>) -> (Handle, Receiver<Event>) {
    let adapter = ClaudeAdapter::new(program.to_path_buf())
        .env("FAKE_CLAUDE_SCENARIO", self::scenario(scenario).to_str().unwrap())
        .env("FAKE_CLAUDE_LOG", dir.join("fake.log").to_str().unwrap())
        .scratch(dir.join("scratch"))
        .graces(Graces { stop: GRACE, close: GRACE });
    let config = ServiceConfig {
        paths: Paths { data_dir: dir.join("data"), config_file: dir.join("config/config.json"), runtime_dir: dir.join("run") },
        adapters: {
            let mut adapters = vec![Arc::new(adapter) as Arc<dyn Adapter>];
            if let Some((codex, program)) = codex {
                let codex = CodexAdapter::new(program.clone())
                    .env("FAKE_CODEX_SCENARIO", codex_scenario(codex).to_str().unwrap())
                    .env("FAKE_CODEX_LOG", dir.join("codex.log").to_str().unwrap())
                    .scratch(dir.join("codex-scratch"))
                    .catalog(dir.join("codex-models.json"))
                    .graces(Graces { stop: GRACE, close: GRACE })
                    .idle(CODEX_IDLE)
                    .start_wait(CODEX_START_WAIT);
                adapters.push(Arc::new(codex) as Arc<dyn Adapter>);
            }
            if let Some(program) = antigravity {
                adapters.push(Arc::new(AntigravityAdapter::new(program.clone()).scratch(dir.join("agy-scratch"))) as Arc<dyn Adapter>);
            }
            adapters
        },
        clock,
        t3_home: dir.join("t3"),
        timings: Timings {
            flush: Duration::from_millis(20),
            persist: Duration::from_millis(100),
            idle_close: Some(Duration::from_millis(300)),
            context_wait: waits.context,
            ask_wait: waits.ask,
            link_grace: waits.link_grace,
            secret_wait: waits.secret,
        },
        dialer,
        // The real one, for a live test whose agent runs it.
        bridge_program: std::env::var_os("KAPELLE_LIVE_PROGRAM").map_or_else(|| PathBuf::from("/usr/bin/kapelle"), PathBuf::from),
        secrets: waits.secrets.then(|| dir.join("secrets")),
        waypipe: dir.join("waypipe").to_string_lossy().into_owned(),
        machine_starter: None,
        window_socket: Some(dir.join("run/window.sock")),
        // The session's tools are fakes a test writes there: see `service_windows`.
        unit: Some(kapelle_core::service::unit::Unit {
            dir: dir.join("systemd"),
            program: PathBuf::from("/usr/bin/kapelle"),
            data: "test".into(),
            systemctl: dir.join("systemctl"),
            loginctl: dir.join("loginctl"),
            linger_file: dir.join("linger"),
        }),
        // Only where a test put a reading: see `with_codex_and_usage`.
        usage: dir.join("shared/usage.json").exists().then(|| kapelle_core::usage::Fetcher {
            shared: kapelle_core::usage::SharedPaths { dir: dir.join("shared") },
            credentials: dir.join("credentials.json"),
            curl: "/bin/false".into(),
            claude: "/bin/true".into(),
        }),
    };
    let (sender, events) = channel();
    let handle = service::spawn(
        config,
        Arc::new(move |event| {
            let _ = sender.send(event);
        }),
    )
    .expect("the service starts");
    (handle, events)
}

/// The items of `thread`, as opening it shows them.
pub fn items(h: &Harness, thread: Id) -> Vec<kapelle_core::model::Item> {
    h.send(Command::OpenThread { thread });
    let Event::ThreadOpened { items, .. } = h.wait(|e| matches!(e, Event::ThreadOpened { thread: opened, .. } if *opened == thread)) else { unreachable!() };
    items
}

/// Waits, for up to two seconds, until `done` says so.
pub fn eventually(what: &str, done: impl Fn() -> bool) {
    eventually_within(what, Duration::from_secs(2), done);
}

/// Waits, for up to `time`, until `done` says so.
pub fn eventually_within(what: &str, time: Duration, done: impl Fn() -> bool) {
    let deadline = Instant::now() + time;
    while !done() {
        assert!(Instant::now() < deadline, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}
