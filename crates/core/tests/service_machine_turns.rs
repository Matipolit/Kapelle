//! Claude Code for a project on another machine: started in a stand-in folder with the `kapelle`
//! tools, once the PC has said what the project's instructions are.

use crate::common;
use crate::machine_common;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{Harness, has_pair, read_log, send, session_argvs, session_cwds, session_envs, stdin_lines, user_texts};
use kapelle_core::agent::prompt::TASKS_PROMPT;
use kapelle_core::agent::antigravity::hook;
use kapelle_core::agent::prompt::KAPELLE_PROMPT;
use kapelle_core::model::{Id, ItemBody, ModelChoice, PermissionMode};
use kapelle_core::protocol::{Command, Event};
use machine_common::{Gate, MACHINE, Pc, Swap};
use serde_json::{Value, json};

fn config() -> Value {
    json!({ "machines": [{ "name": "PC", "ssh": "pc" }] })
}

/// A project in `folder` on the PC, once added.
fn project_on_pc(h: &Harness, folder: &Path) -> Id {
    h.send(Command::AddProject { path: folder.to_path_buf(), profile: None, machine: Some("PC".into()), screen: false });
    let event = h.seen_or_wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.len() == 2));
    let Event::Sidebar { projects, .. } = event else { unreachable!() };
    projects.iter().find(|p| p.id != h.project()).unwrap().id
}

/// A service on `scenario` with a project in the PC's folder `work`, which holds a CLAUDE.md; the
/// service is started again with the gate closed, so the link to the PC waits at it.
fn behind_closed_gate(scenario: &str, context_wait: Duration) -> (Pc, Arc<Gate>, Harness, Id) {
    let pc = Pc::start(MACHINE);
    let gate = Gate::new(&pc);
    let mut h = Harness::with_context_wait(scenario, config(), gate.dialer(), context_wait);
    let folder = pc.folder("work");
    std::fs::write(folder.join("CLAUDE.md"), "Use tabs.\n").unwrap();
    let project = project_on_pc(&h, &folder);
    gate.close();
    h.restart();
    h.wait(|e| matches!(e, Event::Sidebar { .. }));
    (pc, gate, h, project)
}

/// What follows `flag`.
fn value_of<'a>(argv: &'a [String], flag: &str) -> &'a str {
    let at = argv.iter().position(|arg| arg == flag).unwrap_or_else(|| panic!("no {flag} in {argv:?}"));
    &argv[at + 1]
}

/// The prompt a session was started with, but for what it says of the task tools, last.
fn appended(argv: &[String]) -> &str {
    let prompt = value_of(argv, "--append-system-prompt");
    prompt.strip_suffix(&format!("\n\n{TASKS_PROMPT}")).unwrap_or_else(|| panic!("the task tools last: {prompt}"))
}

/// Waits up to 5 s for `done`.
fn eventually(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < deadline, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn added(event: &Event, wanted: impl Fn(&ItemBody) -> bool) -> bool {
    matches!(event, Event::ItemAdded { item } if wanted(&item.body))
}

const FIRST: &str = "You are working on the machine `PC`";
const TOOLS_SAY: &str = "Your file and shell tools are the `kapelle` tools (Read, Edit, Write, Glob, Grep, Bash, JobOutput, JobStop, Jobs, Screenshot and ScreenInput); every path they take is on that machine. \
This computer's folder is a stand-in; don't use it. Apps with a window that your commands start there open on the project's invisible screen on that machine; Screenshot shows it to you, and ScreenInput clicks and types on it.";

#[test]
fn pc_session_starts_after_context() {
    let (pc, gate, h, project) = behind_closed_gate("hang", Duration::from_secs(15));
    let folder = pc.folder("work");
    let thread = Id::new();
    h.send(Command::OpenThread { thread });
    h.send(send(thread, project, "Build it."));
    // Shown, and working, at once.
    h.wait(|e| added(e, |body| matches!(body, ItemBody::UserMessage { text } if text == "Build it.")));
    h.wait_thread(thread, |view| view.turn_running);
    h.settle(Duration::from_millis(300));
    assert!(session_argvs(&h.log()).is_empty(), "started before the PC answered");
    gate.open();
    // The agent began on the message.
    h.wait(|e| added(e, |body| matches!(body, ItemBody::AssistantMessage { .. })));
    let argvs = session_argvs(&h.log());
    assert_eq!(argvs.len(), 1);
    let prompt = appended(&argvs[0]);
    let ours = prompt.strip_prefix(&format!("{KAPELLE_PROMPT}\n\n")).expect("Kapelle's prompt first");
    assert!(ours.starts_with(&format!("{FIRST} (")), "{ours}");
    assert!(ours.contains(&format!(" CPUs), in the folder `{}`. {TOOLS_SAY}\n\n", folder.display())), "{ours}");
    let instructions = format!("\n\nThe project's instructions, from that machine:\n\nContents of {}:\n\nUse tabs.\n", folder.join("CLAUDE.md").display());
    assert!(ours.ends_with(&instructions), "{ours}");
    // Its tools are the PC's, through a bridge that shows the thread's token.
    let mcp: Value = serde_json::from_str(value_of(&argvs[0], "--mcp-config")).unwrap();
    let bridge = &mcp["mcpServers"]["kapelle"];
    assert_eq!((&bridge["type"], &bridge["command"]), (&json!("stdio"), &json!("/usr/bin/kapelle")));
    assert_eq!(bridge["args"], json!(["--mcp-bridge", h.mcp_socket(), h.mcp_token(thread)]));
    assert!(has_pair(&argvs[0], "--tools", "Task,AskUserQuestion,CronCreate,CronDelete,CronList,ListAgents,ReportFindings,ScheduleWakeup,SendMessage,Skill,TaskStop,ToolSearch,WebFetch,WebSearch,RemoteTrigger"));
    assert_eq!(session_envs(&h.log()), [json!({ "MCP_TOOL_TIMEOUT": "2073600000", "MAX_MCP_OUTPUT_TOKENS": "100000" })]);
    assert_eq!(user_texts(&h.log()), ["Build it."]);
}

#[test]
fn an_antigravity_thread_on_the_pc_is_started_with_the_stand_ins_hook() {
    let pc = Pc::start(MACHINE);
    let h = Harness::with_config_and_antigravity("turn", config(), pc.dialer(), "/nonexistent/agy".into());
    let project = project_on_pc(&h, &pc.folder("work"));
    let thread = Id::new();
    h.send(Command::OpenThread { thread });
    let model = ModelChoice { provider: "antigravity".into(), model: "gemini-4-neon".into(), options: Default::default() };
    h.send(Command::Send { thread, project, text: "Build it.".into(), images: Vec::new(), files: Vec::new(), model, permission_mode: PermissionMode::Ask, profile: None });
    // Taken, not refused: its start fails only for want of agy here, once the hook is in place.
    let failed = h.wait(|e| added(e, |body| matches!(body, ItemBody::Error { .. })));
    let Event::ItemAdded { item } = failed else { unreachable!() };
    let ItemBody::Error { message } = item.body else { unreachable!() };
    assert!(message.starts_with("Couldn't start Antigravity: Kapelle looked for `/nonexistent/agy` and didn't find it."), "{message}");
    assert!(!h.history().iter().any(|e| matches!(e, Event::SendFailed { .. })));
    let hooks: Value = serde_json::from_str(&std::fs::read_to_string(h.stand_in(project).join(".agents/hooks.json")).unwrap()).unwrap();
    let command = hook::command(Path::new("/usr/bin/kapelle"));
    assert_eq!(hooks, json!({"kapelle": {"PreToolUse": [{"matcher": "*", "hooks": [{"command": command, "timeout": 10}]}]}}));
}

#[test]
fn pc_session_works_in_a_stand_in_folder() {
    let pc = Pc::start(MACHINE);
    let h = Harness::with_config("turn", config(), pc.dialer());
    // The PC's folder is on this computer too, as it is in these tests: it mustn't be used.
    let folder = pc.folder("work");
    let project = project_on_pc(&h, &folder);
    let thread = Id::new();
    h.send(send(thread, project, "Build it."));
    h.wait_thread(thread, |view| !view.turn_running);
    let stand_in = h.stand_in(project);
    assert_eq!(session_cwds(&h.log()), [stand_in.to_str().unwrap()]);
    assert!(stand_in.is_dir());
    // Kept for the project's life, and gone with it; the folder on the PC isn't touched.
    h.send(Command::RemoveProject { project });
    h.wait(|e| matches!(e, Event::Sidebar { projects, .. } if projects.len() == 1));
    assert!(!stand_in.exists());
    assert!(folder.is_dir());
    // A project on this computer works in its own folder, with its own tools (the `kapelle` server
    // offers it only the task tools).
    let local = Id::new();
    h.send(send(local, h.project(), "Here."));
    h.wait_thread(local, |view| !view.turn_running);
    assert_eq!(session_cwds(&h.log())[1], h.project_dir().to_str().unwrap());
    let argv = &session_argvs(&h.log())[1];
    assert!(!argv.iter().any(|arg| arg == "--tools"), "{argv:?}");
    assert_eq!(session_envs(&h.log())[1], json!({ "MCP_TOOL_TIMEOUT": "3600000" }));
}

#[test]
fn pc_project_commands_come_from_its_stand_in() {
    let pc = Pc::start(MACHINE);
    let h = Harness::with_config("turn", config(), pc.dialer());
    let folder = pc.folder("work");
    let project = project_on_pc(&h, &folder);
    let stand_in = h.stand_in(project);
    assert!(!stand_in.exists());
    h.send(Command::ListCommands { project, provider: None });
    let Event::Commands { commands, .. } = h.wait(|e| matches!(e, Event::Commands { project: p, .. } if *p == project)) else { unreachable!() };
    assert!(!commands.is_empty());
    // Asked in the stand-in, made for it: the project's own `.claude` on the PC isn't loaded.
    let cwds: Vec<Value> = read_log(&h.log()).into_iter().filter_map(|entry| entry.get("cwd").cloned()).collect();
    assert!(cwds.contains(&json!(stand_in.to_str().unwrap())), "{cwds:?}");
    assert!(!cwds.contains(&json!(folder.to_str().unwrap())), "{cwds:?}");
    assert!(session_argvs(&h.log()).is_empty());
}

#[test]
fn pc_session_context_timeout_uses_fallback_prompt() {
    let (pc, _gate, h, project) = behind_closed_gate("turn", Duration::from_millis(300));
    let folder = pc.folder("work");
    let thread = Id::new();
    h.send(send(thread, project, "Build it."));
    h.wait_thread(thread, |view| view.turn_running);
    // The PC never answers: the agent starts anyway, told to read the instructions itself.
    h.wait_thread(thread, |view| !view.turn_running);
    let argvs = session_argvs(&h.log());
    assert_eq!(argvs.len(), 1);
    let fallback = format!(
        "{KAPELLE_PROMPT}\n\n{FIRST}, in the folder `{}`. {TOOLS_SAY}\n\n\
The project's instructions (its CLAUDE.md files) couldn't be read from `PC`: it didn't answer in time. Read them with the `kapelle` Read tool before starting.",
        folder.display()
    );
    assert_eq!(appended(&argvs[0]), fallback);
    assert_eq!(user_texts(&h.log()), ["Build it."]);
}

#[test]
fn pc_session_resume_fetches_context_too() {
    let pc = Pc::start(MACHINE);
    let gate = Gate::new(&pc);
    let h = Harness::with_context_wait("turn", config(), gate.dialer(), Duration::from_secs(15));
    let folder = pc.folder("work");
    std::fs::write(folder.join("CLAUDE.md"), "Use tabs.\n").unwrap();
    let project = project_on_pc(&h, &folder);
    let thread = Id::new();
    h.send(Command::OpenThread { thread });
    h.send(send(thread, project, "One."));
    h.wait_thread(thread, |view| !view.turn_running);
    // Closed when idle; and the PC can't be reached for now.
    eventually("the idle session is closed", || common::closed_sessions(&h.log()) == 1);
    gate.close();
    gate.cut.cut();
    h.wait(|e| matches!(e, Event::Machines { machines, .. } if !machines[0].connected));
    // Carrying the conversation on waits for the instructions too; a Stop meanwhile starts nothing.
    h.send(send(thread, project, "Two."));
    h.wait_thread(thread, |view| view.turn_running);
    h.settle(Duration::from_millis(300));
    assert_eq!(session_argvs(&h.log()).len(), 1, "started before the PC answered");
    h.send(Command::Stop { thread });
    h.wait(|e| added(e, |body| matches!(body, ItemBody::Notice { text, .. } if text == "Stopped.")));
    h.wait_thread(thread, |view| !view.turn_running);
    h.send(send(thread, project, "Three."));
    h.wait_thread(thread, |view| view.turn_running);
    h.settle(Duration::from_millis(300));
    assert_eq!(session_argvs(&h.log()).len(), 1, "started before the PC answered");
    gate.open();
    h.wait_thread(thread, |view| !view.turn_running);
    let argvs = session_argvs(&h.log());
    assert_eq!(argvs.len(), 2);
    assert!(argvs[1].iter().any(|arg| arg == "--resume"), "{:?}", argvs[1]);
    // The whole prompt again, the instructions with it: the same as the first process's.
    let prompt = appended(&argvs[1]);
    assert!(prompt.ends_with(&format!("Contents of {}:\n\nUse tabs.\n", folder.join("CLAUDE.md").display())), "{prompt}");
    assert!(prompt.starts_with(&format!("{KAPELLE_PROMPT}\n\n{FIRST} (")), "{prompt}");
    assert_eq!(prompt, appended(&argvs[0]));
    assert_eq!(user_texts(&h.log()), ["One.", "Three."]);
}

#[test]
fn stop_while_fetching_context_starts_nothing() {
    let (_pc, gate, h, project) = behind_closed_gate("turn", Duration::from_millis(500));
    let thread = Id::new();
    h.send(Command::OpenThread { thread });
    h.send(send(thread, project, "Build it."));
    h.wait_thread(thread, |view| view.turn_running);
    h.send(Command::Stop { thread });
    h.wait(|e| added(e, |body| matches!(body, ItemBody::Notice { text, .. } if text == "Stopped.")));
    let view = h.wait_thread(thread, |view| !view.turn_running);
    assert!(!view.failed);
    // Past the wait, and with the PC there again: nothing starts.
    h.settle(Duration::from_millis(800));
    gate.open();
    h.wait(|e| matches!(e, Event::Machines { machines, .. } if machines[0].connected));
    h.settle(Duration::from_millis(300));
    assert!(session_argvs(&h.log()).is_empty());
    // The message stays as sent.
    h.send(Command::OpenThread { thread });
    let opened = h.wait(|e| matches!(e, Event::ThreadOpened { .. }));
    let Event::ThreadOpened { items, .. } = opened else { unreachable!() };
    let bodies: Vec<&ItemBody> = items.iter().map(|item| &item.body).collect();
    assert!(matches!(bodies.as_slice(), [ItemBody::UserMessage { text }, ItemBody::Notice { .. }] if text == "Build it."), "{bodies:?}");
}

#[test]
fn a_message_sent_while_fetching_context_waits_its_turn() {
    let (_pc, gate, h, project) = behind_closed_gate("turn", Duration::from_secs(15));
    let thread = Id::new();
    h.send(Command::OpenThread { thread });
    h.send(send(thread, project, "One."));
    h.wait_thread(thread, |view| view.turn_running);
    h.send(send(thread, project, "Two."));
    h.wait(|e| matches!(e, Event::QueueChanged { queue, .. } if queue.len() == 1 && queue[0].text == "Two."));
    gate.open();
    eventually("both messages reach the agent, in turn", || user_texts(&h.log()) == ["One.", "Two."]);
    assert_eq!(session_argvs(&h.log()).len(), 1);
}

#[test]
fn a_message_queued_while_starting_keeps_its_own_mode() {
    let (_pc, gate, h, project) = behind_closed_gate("turn", Duration::from_secs(15));
    let thread = Id::new();
    let message = |text: &str, permission_mode| {
        Command::Send { thread, project, text: text.into(), images: Vec::new(), files: Vec::new(), model: common::default_model(), permission_mode, profile: None }
    };
    h.send(Command::OpenThread { thread });
    h.send(message("One.", PermissionMode::Ask));
    h.wait_thread(thread, |view| view.turn_running);
    h.send(message("Two.", PermissionMode::FullAccess));
    h.wait(|e| matches!(e, Event::QueueChanged { queue, .. } if queue.len() == 1 && queue[0].text == "Two."));
    gate.open();
    eventually("both messages reach the agent, in turn", || user_texts(&h.log()) == ["One.", "Two."]);
    // The first in the mode it was sent in; the second in its own, in a process of its own.
    let argvs = session_argvs(&h.log());
    assert_eq!(argvs.len(), 2);
    assert_eq!(value_of(&argvs[0], "--permission-mode"), "manual");
    assert_eq!(value_of(&argvs[1], "--permission-mode"), "bypassPermissions");
    assert!(argvs[1].iter().any(|arg| arg == "--resume"), "{:?}", argvs[1]);
}

#[test]
fn ask_mode_allows_reads_on_pc() {
    let pc = Pc::start(MACHINE);
    let h = Harness::with_config("pc_approvals", config(), pc.dialer());
    let project = project_on_pc(&h, &pc.folder("work"));
    let thread = Id::new();
    h.send(Command::OpenThread { thread });
    let model = common::default_model();
    h.send(Command::Send { thread, project, text: "Look.".into(), images: Vec::new(), files: Vec::new(), model, permission_mode: PermissionMode::Ask, profile: None });
    // Running a command is asked.
    let asked = h.wait(|e| added(e, |body| matches!(body, ItemBody::Approval { .. })));
    let Event::ItemAdded { item } = asked else { unreachable!() };
    let ItemBody::Approval { tool, .. } = &item.body else { unreachable!() };
    assert_eq!(tool, "mcp__kapelle__Bash");
    // Reading was allowed without asking.
    let responses: Vec<Value> = stdin_lines(&h.log()).into_iter().filter(|line| line["type"] == "control_response").collect();
    assert_eq!(responses.len(), 1, "{responses:?}");
    assert_eq!(responses[0]["response"]["request_id"], "r-read");
    assert_eq!(responses[0]["response"]["response"], json!({ "behavior": "allow", "updatedInput": { "file_path": "notes.txt" } }));
    h.send(Command::AnswerApproval { thread, item: item.id, allow: true });
    h.wait_thread(thread, |view| !view.turn_running);
    let approvals = h.history().iter().filter(|e| added(e, |body| matches!(body, ItemBody::Approval { .. }))).count();
    assert_eq!(approvals, 1);
}

#[test]
fn ask_mode_asks_for_reads_outside_the_project_on_pc() {
    let pc = Pc::start(MACHINE);
    let h = Harness::with_config("pc_reads_outside", config(), pc.dialer());
    let project = project_on_pc(&h, &pc.folder("work"));
    let thread = Id::new();
    h.send(Command::OpenThread { thread });
    let model = common::default_model();
    h.send(Command::Send { thread, project, text: "Look.".into(), images: Vec::new(), files: Vec::new(), model, permission_mode: PermissionMode::Ask, profile: None });
    // A file in the home folder is asked, as Claude Code asks for its own Read outside its folder.
    let asked = h.wait(|e| added(e, |body| matches!(body, ItemBody::Approval { .. })));
    let Event::ItemAdded { item } = asked else { unreachable!() };
    let ItemBody::Approval { tool, summary, .. } = &item.body else { unreachable!() };
    assert_eq!(tool, "mcp__kapelle__Read");
    assert!(summary.contains("~/.ssh/id_ed25519"), "{summary}");
    // A file in the project, and a search with no path, were allowed without asking.
    let responses: Vec<Value> = stdin_lines(&h.log()).into_iter().filter(|line| line["type"] == "control_response").collect();
    let answered: Vec<&Value> = responses.iter().map(|line| &line["response"]["request_id"]).collect();
    assert_eq!(answered, ["r-inside", "r-glob"]);
    h.send(Command::AnswerApproval { thread, item: item.id, allow: true });
    h.wait_thread(thread, |view| !view.turn_running);
}

#[test]
fn pc_session_on_a_refused_machine_starts_at_once() {
    let (pc, other) = (Pc::start(MACHINE), Pc::start(Id::new()));
    let swap = Swap::new(&pc);
    let h = Harness::with_context_wait("turn", config(), swap.dialer(), Duration::from_secs(15));
    let folder = pc.folder("work");
    let project = project_on_pc(&h, &folder);
    swap.to(&other);
    let another = "PC answered as a different computer than before, so Kapelle won't send it anything. If it is the same PC with its Kapelle set up again, choose Use this computer for it in Settings → Computers.";
    h.wait(|e| matches!(e, Event::Machines { machines, .. } if machines[0].reason.as_deref() == Some(another)));
    let thread = Id::new();
    h.send(send(thread, project, "Build it."));
    // Without waiting for an answer that can't come.
    eventually("the session starts", || session_argvs(&h.log()).len() == 1);
    let argvs = session_argvs(&h.log());
    let prompt = appended(&argvs[0]);
    let said = format!("couldn't be read from `PC`: {}. Read them with the `kapelle` Read tool before starting.", another.trim_end_matches('.'));
    assert!(prompt.ends_with(&said), "{prompt}");
}

#[test]
fn pc_session_waiting_when_its_machine_is_refused_starts_at_once() {
    let (pc, other) = (Pc::start(MACHINE), Pc::start(Id::new()));
    let swap = Swap::new(&pc);
    let h = Harness::with_context_wait("turn", config(), swap.dialer(), Duration::from_secs(15));
    let project = project_on_pc(&h, &pc.folder("work"));
    // The link dials again a second after the cut, and is refused then; the session waits meanwhile.
    swap.to(&other);
    let thread = Id::new();
    h.send(send(thread, project, "Build it."));
    eventually("the session starts", || session_argvs(&h.log()).len() == 1);
    let prompt = appended(&session_argvs(&h.log())[0]).to_owned();
    assert!(prompt.ends_with("couldn't be read from `PC`: PC answered as a different computer than before, so Kapelle won't send it anything. \
If it is the same PC with its Kapelle set up again, choose Use this computer for it in Settings → Computers. Read them with the `kapelle` Read tool before starting."), "{prompt}");
}
