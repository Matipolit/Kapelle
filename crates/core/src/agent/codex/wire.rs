//! Codex's app-server messages, both ways, as Kapelle's neutral items and events. Pure: the
//! session (`session.rs`) does the talking.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde_json::{Value, json};

use crate::agent::rpc::RpcError;
use crate::agent::{cut, prompt};
use crate::agent::machine::{self, Change};
use crate::agent::{AgentError, AgentEvent, AgentTask, Answer, MAX_OUTPUT_BYTES, SessionSpec, TextRequest, TurnOutcome, is_task_tool};
use crate::mcp::is_pc_tool;
use crate::usage::Limit;
use crate::model::{ApprovalState, ItemBody, ModelInfo, ModelOption, PastedImage, PermissionMode, SlashCommand, ToolKind, ToolStatus};

/// What Codex is told for a permission mode: `(approvalPolicy, sandbox)`. Codex has no Accept
/// edits: its nearest runs ordinary commands unasked, so a thread in it asks as Ask does.
pub fn policy(mode: PermissionMode) -> (&'static str, &'static str) {
    match mode {
        PermissionMode::FullAccess => ("never", "danger-full-access"),
        PermissionMode::AcceptEdits | PermissionMode::Ask => ("untrusted", "danger-full-access"),
    }
}

/// `policy`'s approvals, for a session whose edits the user reviews if `review`: it asks before each
/// patch then, and before commands too, which Kapelle answers as the mode has it.
pub fn approvals(mode: PermissionMode, review: bool) -> &'static str {
    policy(if review { PermissionMode::Ask } else { mode }).0
}

/// How a session's thread is opened.
pub fn open_method(spec: &SessionSpec) -> &'static str {
    match (&spec.resume, spec.fork) {
        (None, _) => "thread/start",
        (Some(_), false) => "thread/resume",
        (Some(_), true) => "thread/fork",
    }
}

/// The params of `open_method(spec)`.
pub fn thread_params(spec: &SessionSpec) -> Value {
    let (approval, sandbox) = (approvals(spec.permission_mode, spec.review), policy(spec.permission_mode).1);
    // Projects with only a CLAUDE.md give Codex the same instructions.
    let mut config = json!({ "project_doc_fallback_filenames": ["CLAUDE.md"] });
    if let Some(effort) = spec.options.get("effort") {
        config["model_reasoning_effort"] = json!(effort);
    }
    // The `kapelle` server, started for this thread alone: on a resume or a fork too, as each
    // session start has a token of its own. Its tools are offered upfront rather than left for
    // `tool_search` to find, run unasked, and a call is given longer than `task_wait`'s 30 minutes.
    if let Some(bridge) = &spec.bridge {
        config["mcp_servers"] = json!({ "kapelle": {
            "command": bridge.program.to_string_lossy(),
            "args": bridge.args,
            "required": true,
            "default_tools_approval_mode": "approve",
            "tool_timeout_sec": if spec.remote.is_some() { crate::agent::USER_WAIT_SECONDS } else { 1900 },
            "omit_tools_from": ["deferred"],
        } });
    }
    // On another machine its own shell and image tools would work in the empty stand-in, on this
    // computer: the `kapelle` tools stand in for them. Its `apply_patch` is left out by the
    // process's model catalog (`catalog_without_apply_patch`); no thread's `config` can.
    if spec.remote.is_some() {
        config["features"] = json!({ "shell_tool": false, "view_image": false });
    }
    let mut params = json!({
        "cwd": spec.cwd,
        "model": spec.model,
        "approvalPolicy": approval,
        "sandbox": sandbox,
        "developerInstructions": prompt::appended(spec, false),
        "config": config,
    });
    if let Some(thread) = &spec.resume {
        params["threadId"] = json!(thread);
        params["excludeTurns"] = json!(true);
    }
    params
}

/// Codex's model catalog as `codex debug models` prints it, with `apply_patch` taken from every
/// model (`apply_patch_tool_type: null`): what the process for projects on another machine is
/// started with. An error says what Kapelle didn't find of the shape it knows: a catalog that has
/// changed might keep `apply_patch` under another name.
pub fn catalog_without_apply_patch(listed: &Value) -> Result<Value, String> {
    let mut catalog = listed.clone();
    let models = catalog.get_mut("models").and_then(Value::as_array_mut).ok_or("it has no `models` list")?;
    if models.is_empty() {
        return Err("it lists no models".into());
    }
    for (at, model) in models.iter_mut().enumerate() {
        let name = model["slug"].as_str().map_or_else(|| (at + 1).to_string(), |slug| format!("`{slug}`"));
        match model.as_object_mut() {
            Some(fields) if fields.contains_key("apply_patch_tool_type") => {
                fields.insert("apply_patch_tool_type".into(), Value::Null);
            }
            _ => return Err(format!("its model {name} has no `apply_patch_tool_type`")),
        }
    }
    Ok(catalog)
}

/// Codex's limits from `account/rateLimits/updated`: its primary and secondary windows, those it
/// gave. Empty when it gave none, as when signed in with an API key.
pub fn codex_limits(params: &Value) -> Vec<Limit> {
    let limits = &params["rateLimits"];
    ["primary", "secondary"]
        .iter()
        .filter_map(|window| {
            let window = &limits[*window];
            let percent = window["usedPercent"].as_f64()?;
            let label = match window["windowDurationMins"].as_u64() {
                Some(300) => "Codex · 5-hour".to_owned(),
                Some(10080) => "Codex · weekly".to_owned(),
                Some(minutes) => format!("Codex · {} h", minutes / 60),
                None => "Codex".to_owned(),
            };
            Some(Limit { kind: "codex".into(), label, percent, resets_at: window["resetsAt"].as_i64() })
        })
        .collect()
}

/// A user's message as `turn/start` takes it: the text, then each image as a data URL; and when
/// Codex asks from this turn on (`approvals`), if that changes.
pub fn turn_params(thread: &str, text: &str, images: &[PastedImage], approvals: Option<&str>) -> Value {
    let mut input = vec![json!({ "type": "text", "text": text, "text_elements": [] })];
    input.extend(images.iter().map(|image| json!({ "type": "image", "url": format!("data:{};base64,{}", image.media_type, image.data) })));
    let mut params = json!({ "threadId": thread, "input": input });
    if let Some(approvals) = approvals {
        params["approvalPolicy"] = approvals.into();
    }
    params
}

/// The thread asked for isn't on disk (any more).
pub fn is_missing(error: &RpcError) -> bool {
    error.message.starts_with("no rollout found for thread id")
}

/// Whether a request of Codex's is put to the user (an approval).
pub fn kapelle_asks(method: &str) -> bool {
    matches!(method, "item/commandExecution/requestApproval" | "item/fileChange/requestApproval")
}

/// What Kapelle answers a request of Codex's it knows but can't put to the user yet: each a
/// refusal that grants nothing. `None` for approvals, and for requests it doesn't know, which
/// get a JSON-RPC error: an empty answer might mean yes to a newer Codex.
pub fn refusal(method: &str) -> Option<Value> {
    match method {
        "item/permissions/requestApproval" => Some(json!({ "permissions": {}, "scope": "turn" })),
        "mcpServer/elicitation/request" => Some(json!({ "action": "decline" })),
        "item/tool/requestUserInput" => Some(json!({ "answers": {} })),
        "item/tool/call" => Some(json!({ "contentItems": [], "success": false })),
        _ => None,
    }
}

/// The threads of Codex's subagents an item names: those a collab call went to (`receiverThreadIds`,
/// and the keys of `agentsStates`), and the one a `subAgentActivity` is of.
pub fn subagent_threads(item: &Value) -> Vec<String> {
    let mut threads: Vec<String> = Vec::new();
    match item["type"].as_str() {
        Some("collabAgentToolCall") => {
            let receivers = item["receiverThreadIds"].as_array().into_iter().flatten().filter_map(Value::as_str);
            let states = item["agentsStates"].as_object().into_iter().flat_map(|states| states.keys().map(String::as_str));
            for thread in receivers.chain(states) {
                if !threads.iter().any(|known| known == thread) {
                    threads.push(thread.to_string());
                }
            }
        }
        // Seen live (Codex 0.173.0): a subagent's own thread has one naming the root it talks
        // to (`agentPath: "/root"`), which is no subagent.
        Some("subAgentActivity") if item["agentPath"] != "/root" => threads.extend(item["agentThreadId"].as_str().map(String::from)),
        _ => {}
    }
    threads
}

/// The thread a `thread/started` says began, and the thread it is a subagent of, if it is one.
pub fn started_child(params: &Value) -> Option<(&str, &str)> {
    let thread = &params["thread"];
    Some((thread["id"].as_str()?, thread["parentThreadId"].as_str()?))
}

/// The answer to a request of Codex's, and what to steer the turn with after it.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub id: Value,
    pub result: Value,
    /// A deny message, which Codex's answer has no room for: sent with `turn/steer`.
    pub steer: Option<String>,
    /// The subagent's thread that asked, steered in place of the session's own.
    pub thread: Option<String>,
}

/// An approval put to the user.
#[derive(Clone, Debug)]
struct Asked {
    id: Value,
    key: String,
    body: ItemBody,
    /// The subagent's thread that asked; `None` for the session's own.
    thread: Option<String>,
}

/// A subagent of Codex's: a thread of its own, whose messages come with its parent's.
#[derive(Clone, Debug, Default)]
struct Child {
    /// The key of the call that started it, once known.
    call: Option<String>,
    /// Its running turn.
    turn: Option<String>,
    description: String,
    running: bool,
    /// The title of the last tool it called.
    last_tool: String,
    /// Its row, when the row is a `subAgentActivity` of Kapelle's making (Codex 0.173 starts a
    /// subagent with one, not with a `spawnAgent` call): as last said.
    row: Option<ItemBody>,
    /// What it said last, its row's output.
    said: String,
}

/// One session's messages from Codex, as events. Its subagents' threads come with them: their
/// items under the call that started them, keyed `<thread>/<item>`.
#[derive(Clone, Debug, Default)]
pub struct Translator {
    /// The session's own thread; without it every message is taken as its own.
    thread: Option<String>,
    turn: Option<String>,
    /// Subagents, by thread, and their threads in the order they came.
    children: HashMap<String, Child>,
    order: Vec<String>,
    /// The last `spawnAgent` call: its key and its prompt's first line, for a subagent heard of
    /// before the call names it.
    spawned: Option<(String, String)>,
    /// The subagents last said to run.
    tasks: Vec<AgentTask>,
    /// Items started, by id.
    started: HashSet<String>,
    /// The changes of file changes (`changes`, as Codex tells them), by item id, for their approvals.
    changes: HashMap<String, Value>,
    /// Approvals waiting for the user, by request.
    asked: HashMap<String, Asked>,
    /// Kapelle's own notices, for their keys.
    notices: u64,
}

impl Translator {
    pub fn new() -> Translator {
        Translator::default()
    }

    /// For the session of `thread`: messages of other threads are its subagents'.
    pub fn of(thread: &str) -> Translator {
        Translator { thread: Some(thread.to_string()), ..Translator::default() }
    }

    /// The running turn's id.
    pub fn turn(&self) -> Option<&str> {
        self.turn.as_deref()
    }

    /// The running turn of `thread`, a subagent's, or the session's own for `None`.
    pub fn turn_of(&self, thread: Option<&str>) -> Option<&str> {
        match thread {
            None => self.turn(),
            Some(thread) => self.children.get(thread).and_then(|child| child.turn.as_deref()),
        }
    }

    /// The subagent's thread a message is of; `None` for the session's own.
    fn child_of(&self, params: &Value) -> Option<String> {
        let thread = params["threadId"].as_str()?;
        self.thread.as_deref().is_some_and(|own| own != thread).then(|| thread.to_string())
    }

    fn child(&mut self, thread: &str) -> &mut Child {
        if !self.children.contains_key(thread) {
            self.order.push(thread.to_string());
        }
        self.children.entry(thread.to_string()).or_default()
    }

    /// The call a subagent's items go under: the one that named it, or else the last
    /// `spawnAgent`, which it is then taken to be of.
    fn call_of(&mut self, thread: &str) -> Option<String> {
        let spawned = self.spawned.clone();
        let child = self.child(thread);
        if child.call.is_none()
            && let Some((key, description)) = spawned
        {
            child.call = Some(key);
            if child.description.is_empty() {
                child.description = description;
            }
        }
        child.call.clone()
    }

    /// `Tasks`, if the subagents running changed.
    fn tasks_changed(&mut self) -> Option<AgentEvent> {
        let tasks: Vec<AgentTask> = self
            .order
            .iter()
            .filter_map(|thread| Some((thread, self.children.get(thread).filter(|child| child.running)?)))
            .map(|(thread, child)| AgentTask {
                id: thread.clone(),
                subagent: true,
                agent: String::new(),
                description: child.description.clone(),
                key: child.call.clone(),
                last_tool: child.last_tool.clone(),
            })
            .collect();
        if tasks == self.tasks {
            return None;
        }
        self.tasks = tasks.clone();
        Some(AgentEvent::Tasks { tasks })
    }

    /// What a collab call says of the subagents: which call each is of, and whether it runs.
    fn subagents(&mut self, item: &Value, key: &str) {
        match item["type"].as_str() {
            Some("collabAgentToolCall") => {
                let spawn = item["tool"].as_str().is_none_or(|tool| tool == "spawnAgent");
                if spawn {
                    let description = first_line(item["prompt"].as_str().unwrap_or_default());
                    let named = subagent_threads(item);
                    // Only a call that hasn't named its subagent yet is a guess for one heard
                    // of first; once it names them, they are its and it is no guess.
                    if named.is_empty() {
                        self.spawned = Some((key.to_string(), description.clone()));
                    } else if self.spawned.as_ref().is_some_and(|(spawned, _)| spawned == key) {
                        self.spawned = None;
                    }
                    for thread in named {
                        let child = self.child(&thread);
                        if child.call.as_deref() != Some(key) {
                            child.running = true;
                        }
                        child.call = Some(key.to_string());
                        child.description = description.clone();
                    }
                }
                for (thread, state) in item["agentsStates"].as_object().into_iter().flatten() {
                    // Of the subagents it knows: a spawn has just named its own.
                    if let (Some(status), Some(child)) = (state["status"].as_str(), self.children.get_mut(thread)) {
                        child.running = agent_runs(status);
                    }
                }
            }
            _ => {}
        }
    }

    /// A `subAgentActivity`, in the thread `from` (`None`: the session's own). The first naming a
    /// subagent with no call yet is its Subagent row, keyed `key`; later ones about it (another
    /// item each) update that row rather than add one, and say whether it runs.
    fn activity(&mut self, item: &Value, key: &str, from: Option<&str>) -> Vec<AgentEvent> {
        // The thread it is in, the session's own, or the root are no subagent of its.
        let Some(agent) = item["agentThreadId"].as_str() else { return Vec::new() };
        if Some(agent) == from || Some(agent) == self.thread.as_deref() || subagent_threads(item).is_empty() {
            return Vec::new();
        }
        let parent = from.and_then(|from| self.call_of(from));
        let (status, running) = match item["kind"].as_str() {
            Some("completed") => (ToolStatus::Done, false),
            Some("interrupted") => (ToolStatus::Failed, false),
            _ => (ToolStatus::Running, true),
        };
        let mut out = Vec::new();
        let child = self.child(agent);
        child.running = running;
        match (&child.call, &mut child.row) {
            (None, _) => {
                let text = |field: &str| item[field].as_str().map(str::trim).filter(|text| !text.is_empty());
                let path = text("agentPath").and_then(|path| path.rsplit('/').find(|part| !part.is_empty()));
                let title = text("agentNickname").or(text("agentRole")).or(path).unwrap_or("Subagent").to_string();
                let input = text("prompt").unwrap_or_default().to_string();
                let body = call(ToolKind::Subagent, title.clone(), input, child.said.clone(), status);
                child.call = Some(key.to_string());
                child.row = Some(body.clone());
                if child.description.is_empty() {
                    child.description = title;
                }
                out.push(AgentEvent::ItemStarted { key: key.to_string(), parent, body });
            }
            // Its row ends once; a row at rest isn't woken.
            (Some(call), Some(ItemBody::ToolCall { status: was, output, .. })) if *was == ToolStatus::Running && status != ToolStatus::Running => {
                *was = status;
                *output = cut(child.said.clone(), MAX_OUTPUT_BYTES);
                out.push(AgentEvent::ItemUpdated { key: call.clone(), body: child.row.clone().expect("a row") });
            }
            // Started by a `spawnAgent` call, which is its row; or nothing new.
            _ => {}
        }
        out.extend(self.tasks_changed());
        out
    }

    /// The Subagent rows of `subagents` that still run, at rest: their subagent is done for now
    /// and its parent's turn is over.
    fn rest_rows(&mut self, subagents: Vec<String>) -> Vec<AgentEvent> {
        let mut out = Vec::new();
        for thread in subagents {
            let Some(child) = self.children.get_mut(&thread) else { continue };
            if let (Some(call), Some(ItemBody::ToolCall { status, output, .. })) = (&child.call, &mut child.row)
                && *status == ToolStatus::Running
            {
                *status = ToolStatus::Done;
                *output = cut(child.said.clone(), MAX_OUTPUT_BYTES);
                out.push(AgentEvent::ItemUpdated { key: call.clone(), body: child.row.clone().expect("a row") });
            }
        }
        out
    }

    /// A subagent's thread began.
    fn thread_started(&mut self, params: &Value) -> Vec<AgentEvent> {
        match started_child(params) {
            Some((thread, _)) if self.thread.as_deref().is_some_and(|own| own != thread) => {
                self.call_of(thread);
                self.child(thread).running = true;
                self.tasks_changed().into_iter().collect()
            }
            _ => Vec::new(),
        }
    }

    /// A message of a subagent's thread: its items, under its call; its turn tells only whether
    /// it runs.
    fn of_child(&mut self, thread: &str, method: &str, params: &Value) -> Vec<AgentEvent> {
        match method {
            "turn/started" => {
                let child = self.child(thread);
                child.turn = params["turn"]["id"].as_str().map(String::from);
                child.running = true;
                self.tasks_changed().into_iter().collect()
            }
            "turn/completed" => {
                let child = self.child(thread);
                child.turn = None;
                child.running = false;
                // With its parent's turn over too, it is done.
                let mut out = if self.turn.is_none() { self.rest_rows(vec![thread.to_string()]) } else { Vec::new() };
                out.extend(self.tasks_changed());
                out
            }
            "item/started" => self.item(&params["item"], false, Some(thread)),
            "item/completed" => self.item(&params["item"], true, Some(thread)),
            "item/agentMessage/delta" | "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" | "item/reasoning/summaryPartAdded" | "serverRequest/resolved" => {
                self.shared(method, params, Some(thread))
            }
            _ => Vec::new(),
        }
    }

    fn notice(&mut self, text: String) -> AgentEvent {
        self.notices += 1;
        AgentEvent::ItemStarted { key: format!("notice-{}", self.notices), parent: None, body: ItemBody::notice(text) }
    }

    pub fn notification(&mut self, method: &str, params: &Value) -> Vec<AgentEvent> {
        if method == "thread/started" {
            return self.thread_started(params);
        }
        if let Some(thread) = self.child_of(params) {
            return self.of_child(&thread, method, params);
        }
        match method {
            "turn/started" => {
                self.turn = params["turn"]["id"].as_str().map(String::from);
                vec![AgentEvent::TurnStarted]
            }
            "turn/completed" => {
                self.turn = None;
                let turn = &params["turn"];
                let outcome = match turn["status"].as_str() {
                    Some("interrupted") => TurnOutcome::Stopped,
                    Some("failed") => TurnOutcome::Failed(turn["error"]["message"].as_str().unwrap_or("Codex's turn failed").to_string()),
                    _ => TurnOutcome::Completed,
                };
                // Only a subagent whose own turn still runs outlives it: no other keeps the
                // thread at work.
                for child in self.children.values_mut() {
                    child.running &= child.turn.is_some();
                }
                let idle: Vec<String> = self.order.iter().filter(|thread| self.children.get(*thread).is_some_and(|child| child.turn.is_none())).cloned().collect();
                let mut out = self.rest_rows(idle);
                out.extend(self.tasks_changed());
                out.push(AgentEvent::TurnFinished { outcome });
                out
            }
            "item/started" => self.item(&params["item"], false, None),
            "item/completed" => self.item(&params["item"], true, None),
            "item/agentMessage/delta" | "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" | "item/reasoning/summaryPartAdded" | "serverRequest/resolved" => {
                self.shared(method, params, None)
            }
            "thread/tokenUsage/updated" => {
                let usage = &params["tokenUsage"];
                let used = usage["last"]["inputTokens"].as_u64().unwrap_or(0) + usage["last"]["outputTokens"].as_u64().unwrap_or(0);
                match usage["modelContextWindow"].as_u64() {
                    Some(window) if window > 0 => vec![AgentEvent::Context { used, window }],
                    _ => Vec::new(),
                }
            }
            // Codex tries again by itself: said, not a failure. One it gives up on ends the turn.
            "error" if params["willRetry"].as_bool() == Some(true) => {
                let error = &params["error"];
                let message = error["message"].as_str().unwrap_or("Codex had a problem");
                let text = match error["additionalDetails"].as_str() {
                    Some(details) if !details.is_empty() => format!("{message} ({details})"),
                    _ => message.to_string(),
                };
                vec![self.notice(text)]
            }
            "warning" => match params["message"].as_str() {
                Some(message) => vec![self.notice(format!("Codex: {message}"))],
                None => Vec::new(),
            },
            "model/rerouted" => {
                let (from, to) = (params["fromModel"].as_str().unwrap_or("?"), params["toModel"].as_str().unwrap_or("?"));
                vec![self.notice(format!("Codex moved this turn from {from} to {to}."))]
            }
            _ => Vec::new(),
        }
    }

    /// What the session's thread and its subagents' say alike: text as it streams, and requests
    /// Codex withdrew.
    fn shared(&mut self, method: &str, params: &Value, thread: Option<&str>) -> Vec<AgentEvent> {
        match method {
            "item/agentMessage/delta" | "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => match (params["itemId"].as_str(), params["delta"].as_str()) {
                (Some(id), Some(delta)) if !delta.is_empty() => vec![AgentEvent::TextDelta { key: keyed(thread, id), delta: delta.into() }],
                _ => Vec::new(),
            },
            // A second part of the summary starts a paragraph of its own.
            "item/reasoning/summaryPartAdded" => match (params["itemId"].as_str(), params["summaryIndex"].as_u64()) {
                (Some(id), Some(index)) if index > 0 => vec![AgentEvent::TextDelta { key: keyed(thread, id), delta: "\n\n".into() }],
                _ => Vec::new(),
            },
            "serverRequest/resolved" => {
                let request = params["requestId"].to_string();
                match self.asked.remove(&request) {
                    Some(Asked { key, body: ItemBody::Approval { request, tool, summary, .. }, .. }) => {
                        vec![AgentEvent::ItemUpdated { key, body: ItemBody::Approval { request, tool, summary, state: ApprovalState::Cancelled, edit: None } }]
                    }
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        }
    }

    /// An item started or completed, of the session's thread or of the subagent's `thread`.
    fn item(&mut self, item: &Value, done: bool, thread: Option<&str>) -> Vec<AgentEvent> {
        let Some(id) = item["id"].as_str() else { return Vec::new() };
        let key = keyed(thread, id);
        if item["type"] == "fileChange" {
            self.changes.insert(key.clone(), item["changes"].clone());
        }
        if item["type"] == "subAgentActivity" {
            return self.activity(item, &key, thread);
        }
        self.subagents(item, &key);
        let parent = thread.and_then(|thread| self.call_of(thread));
        let mut out = Vec::new();
        if let Some(body) = body(item, done) {
            match (thread, &body) {
                (Some(thread), ItemBody::ToolCall { title, .. }) => self.child(thread).last_tool = title.clone(),
                (Some(thread), ItemBody::AssistantMessage { text, .. }) if done => self.child(thread).said = text.clone(),
                _ => {}
            }
            let first = self.started.insert(key.clone());
            if first {
                // Text streams from nothing: what came with the start comes again in deltas.
                let start = match &body {
                    ItemBody::AssistantMessage { .. } if !done => ItemBody::AssistantMessage { text: String::new(), streaming: true },
                    ItemBody::Reasoning { .. } if !done => ItemBody::Reasoning { text: String::new(), streaming: true },
                    body => body.clone(),
                };
                out.push(AgentEvent::ItemStarted { key: key.clone(), parent, body: start });
            }
            if done {
                out.push(AgentEvent::ItemUpdated { key, body });
            }
        }
        // After the call's row, which the tasks name.
        out.extend(self.tasks_changed());
        out
    }

    /// A request of Codex's: an approval to put to the user, or something Kapelle can't put
    /// yet, which the session declines (`refusal`) and the thread is told of.
    pub fn request(&mut self, id: &Value, method: &str, params: &Value) -> Vec<AgentEvent> {
        let request = id.to_string();
        let thread = self.child_of(params);
        let call = params["itemId"].as_str().map(|item| keyed(thread.as_deref(), item));
        // The changes a patch is asked about are in its item, not in the request.
        let mut input = params.clone();
        if method == "item/fileChange/requestApproval"
            && let Some(changes) = call.as_ref().and_then(|call| self.changes.get(call))
        {
            input["changes"] = changes.clone();
        }
        let (tool, summary) = match method {
            "item/commandExecution/requestApproval" => ("Bash", raw_command(params)),
            "item/fileChange/requestApproval" => {
                let paths: Vec<&str> = input["changes"].as_array().into_iter().flatten().filter_map(|change| change["path"].as_str()).collect();
                ("Edit", paths.join(", "))
            }
            _ => return vec![self.notice(format!("Codex asked for something Kapelle can't answer yet ({method}); it was declined."))],
        };
        let key = format!("approval-{request}");
        let body = ItemBody::Approval { request: request.clone(), tool: tool.into(), summary, state: ApprovalState::Pending, edit: None };
        // A subagent's is under its call, as its items are.
        let parent = thread.as_deref().and_then(|thread| self.call_of(thread));
        self.asked.insert(request, Asked { id: id.clone(), key: key.clone(), body: body.clone(), thread });
        vec![AgentEvent::ApprovalAsked { key, parent, body, input, call, guarded: false }]
    }

    /// The user's answer to `request`, as Codex takes it; `None` if it isn't waiting.
    pub fn answer(&mut self, request: &str, answer: &Answer) -> Option<Reply> {
        let Asked { id, thread, .. } = self.asked.remove(request)?;
        let (decision, steer) = match answer {
            // What the user changes in a patch is written by Kapelle, and the patch declined.
            Answer::Allow | Answer::Change(_) => ("accept", None),
            Answer::Deny { message } => ("decline", Some(message.clone()).filter(|message| !message.trim().is_empty())),
            Answer::Questions(_) => ("decline", None),
        };
        Some(Reply { id, result: json!({ "decision": decision }), steer, thread })
    }

    /// The session is closing: its subagents' approvals still waiting, answered as cancelled,
    /// as nobody is left to answer them. Its own thread's end with its turn.
    pub fn withdraw_subagents(&mut self) -> Vec<Reply> {
        let theirs: Vec<String> = self.asked.iter().filter(|(_, asked)| asked.thread.is_some()).map(|(request, _)| request.clone()).collect();
        theirs
            .into_iter()
            .filter_map(|request| self.asked.remove(&request))
            .map(|Asked { id, thread, .. }| Reply { id, result: cancelled(), steer: None, thread })
            .collect()
    }
}

/// The answer to an approval nobody is left to give.
pub fn cancelled() -> Value {
    json!({ "decision": "cancel" })
}

/// A subagent's item's key: its thread's id before the item's, so that it never clashes.
fn keyed(thread: Option<&str>, id: &str) -> String {
    match thread {
        Some(thread) => format!("{thread}/{id}"),
        None => id.to_string(),
    }
}

fn first_line(text: &str) -> String {
    text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default().to_string()
}

/// Whether a subagent with a status of `agentsStates` runs: only while it starts or runs. Any
/// other (`completed`, `errored`, `shutdown`, `notFound`, `interrupted`, `idle`, or one Kapelle
/// doesn't know) says it doesn't, so that nothing keeps the thread at work for ever.
fn agent_runs(status: &str) -> bool {
    matches!(status, "pendingInit" | "running")
}

/// The models `model/list` offers, the default first; hidden ones left out. Each has one
/// option, its effort.
pub fn models(reply: &Value) -> Vec<ModelInfo> {
    let mut models: Vec<(bool, ModelInfo)> = reply["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|model| model["hidden"].as_bool() != Some(true))
        .filter_map(|model| {
            let id = model["id"].as_str()?.to_string();
            let values: Vec<String> =
                model["supportedReasoningEfforts"].as_array().into_iter().flatten().filter_map(|effort| effort["reasoningEffort"].as_str()).map(String::from).collect();
            let options = if values.is_empty() {
                Vec::new()
            } else {
                let default = model["defaultReasoningEffort"].as_str().map(String::from);
                vec![ModelOption { id: "effort".into(), name: "Effort".into(), values, default }]
            };
            let name = model["displayName"].as_str().filter(|name| !name.is_empty()).unwrap_or(&id).to_string();
            let description = model["description"].as_str().unwrap_or_default().to_string();
            Some((model["isDefault"].as_bool() == Some(true), ModelInfo { id, name, description, options }))
        })
        .collect();
    // Stable: the rest keep Codex's order.
    models.sort_by_key(|(default, _)| !*default);
    models.into_iter().map(|(_, model)| model).collect()
}

/// The account `account/read` names, as Settings shows it.
pub fn account(reply: &Value) -> Result<String, AgentError> {
    let account = &reply["account"];
    match account["type"].as_str() {
        Some("chatgpt") => Ok(account["email"].as_str().unwrap_or("ChatGPT").to_string()),
        Some("apiKey") => Ok("API key".to_string()),
        Some(other) => Ok(other.to_string()),
        None => Err(AgentError("Codex isn't signed in; run `codex login`.".into())),
    }
}

/// A folder's skills, offered as commands.
pub fn skills(reply: &Value) -> Vec<SlashCommand> {
    reply["data"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|folder| folder["skills"].as_array().cloned().unwrap_or_default())
        .filter(|skill| skill["enabled"].as_bool() != Some(false))
        .filter_map(|skill| {
            let name = skill["name"].as_str()?.to_string();
            let description = skill["shortDescription"].as_str().filter(|text| !text.is_empty()).or(skill["description"].as_str()).unwrap_or_default().to_string();
            Some(SlashCommand { name, description, argument_hint: String::new() })
        })
        .collect()
}

/// A thread for one piece of text (a title): left on no disk, with the request's instructions in
/// place of Codex's own and as few tools as it lets go of.
pub fn title_params(cwd: &Path, request: &TextRequest) -> Value {
    json!({
        "cwd": cwd,
        "model": request.model,
        "ephemeral": true,
        "approvalPolicy": "never",
        "sandbox": "read-only",
        "baseInstructions": request.instructions,
        "config": {
            "features": { "shell_tool": false, "view_image": false, "multi_agent": false, "apps": false, "goals": false },
            "web_search": "disabled",
            "include_permissions_instructions": false,
            "include_environment_context": false,
            "include_apps_instructions": false,
            "include_collaboration_mode_instructions": false,
            "skills": { "include_instructions": false },
            "project_doc_max_bytes": 0,
        },
    })
}

/// A command as the model wrote it, without the shell around it.
fn raw_command(item: &Value) -> String {
    match item["commandActions"].as_array().map(Vec::as_slice) {
        Some([action]) if action["command"].is_string() => action["command"].as_str().unwrap_or_default().to_string(),
        _ => {
            let command = item["command"].as_str().unwrap_or_default();
            command
                .strip_prefix("/bin/bash -lc ")
                .or_else(|| command.strip_prefix("bash -lc "))
                .map(|inner| inner.trim_matches('\'').to_string())
                .unwrap_or_else(|| command.to_string())
        }
    }
}

fn status(item: &Value, done: bool) -> ToolStatus {
    match item["status"].as_str() {
        _ if !done => ToolStatus::Running,
        Some("failed" | "declined") => ToolStatus::Failed,
        _ if item["exitCode"].as_i64().is_some_and(|code| code != 0) => ToolStatus::Failed,
        _ if item["success"].as_bool() == Some(false) => ToolStatus::Failed,
        _ => ToolStatus::Done,
    }
}

fn call(tool: ToolKind, title: String, input: String, output: String, status: ToolStatus) -> ItemBody {
    ItemBody::ToolCall { tool, title, input: cut(input, MAX_OUTPUT_BYTES), output: cut(output, MAX_OUTPUT_BYTES), status, added: None, removed: None }
}

/// The text of a tool's result: its text parts.
fn result_text(content: &Value) -> String {
    content.as_array().into_iter().flatten().filter_map(|part| part["text"].as_str()).collect::<Vec<_>>().join("\n")
}

/// An item as Kapelle shows it; `None` for those it doesn't.
fn body(item: &Value, done: bool) -> Option<ItemBody> {
    let text = |field: &str| item[field].as_str().unwrap_or_default().to_string();
    Some(match item["type"].as_str()? {
        "agentMessage" => ItemBody::AssistantMessage { text: text("text"), streaming: !done },
        "plan" => ItemBody::AssistantMessage { text: text("text"), streaming: false },
        "reasoning" => {
            let parts = |field: &str| item[field].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join("\n\n");
            let summary = parts("summary");
            ItemBody::Reasoning { text: if summary.is_empty() { parts("content") } else { summary }, streaming: !done }
        }
        "commandExecution" => {
            let command = raw_command(item);
            let output = text("aggregatedOutput");
            let status = status(item, done);
            match item["commandActions"].as_array().map(Vec::as_slice) {
                Some([action]) if action["type"] == "read" => {
                    let title = action["name"].as_str().map(String::from).or_else(|| action["path"].as_str().map(short_path)).unwrap_or_else(|| command.clone());
                    call(ToolKind::FileRead, title, command, output, status)
                }
                Some([action]) if matches!(action["type"].as_str(), Some("search" | "listFiles")) => call(ToolKind::Search, command.clone(), command, output, status),
                _ => {
                    // Titled by its first line, as Claude's commands are.
                    let title = command.trim_start().lines().next().unwrap_or("").trim_end().to_string();
                    call(ToolKind::Command, title, command, output, status)
                }
            }
        }
        "fileChange" => {
            let changes = item["changes"].as_array().cloned().unwrap_or_default();
            let paths: Vec<String> = changes.iter().filter_map(|change| change["path"].as_str()).map(short_path).collect();
            let diff = changes.iter().map(unified).collect::<Vec<_>>().join("\n");
            let (added, removed) = counts(&diff);
            ItemBody::ToolCall {
                tool: ToolKind::FileChange,
                title: paths.join(", "),
                input: String::new(),
                output: cut(diff, MAX_OUTPUT_BYTES),
                status: status(item, done),
                added: done.then_some(added),
                removed: done.then_some(removed),
            }
        }
        "mcpToolCall" => {
            let output = match item["error"]["message"].as_str() {
                Some(error) => error.to_string(),
                None => result_text(&item["result"]["content"]),
            };
            let title = format!("{}.{}", text("server"), text("tool"));
            let arguments = &item["arguments"];
            // Codex names the tool bare, by its server: only the `kapelle` server's are the task
            // tools and those of another machine. A task handed to another agent shows as a
            // subagent, by its title; a call on another machine as Claude's would.
            let (kind, title, change) = match (item["server"].as_str(), item["tool"].as_str()) {
                (Some("kapelle"), Some("delegate_task")) => {
                    let named = arguments["title"].as_str().map(str::trim).filter(|named| !named.is_empty());
                    (ToolKind::Subagent, named.map_or(title, String::from), None)
                }
                (Some("kapelle"), Some(tool)) if is_task_tool(tool) => (ToolKind::Other, tool.to_string(), None),
                (Some("kapelle"), Some(tool)) if is_pc_tool(tool) => {
                    let (kind, title) = machine::finished_row(tool, arguments, &output);
                    (kind, title, Change::of(tool, arguments))
                }
                _ => (ToolKind::Other, title, None),
            };
            let status = status(item, done);
            let (added, removed) = match change {
                Some(change) if status == ToolStatus::Done => change.counts(&output),
                _ => (None, None),
            };
            ItemBody::ToolCall {
                tool: kind,
                title,
                input: cut(pretty(arguments), MAX_OUTPUT_BYTES),
                output: cut(output, MAX_OUTPUT_BYTES),
                status,
                added,
                removed,
            }
        }
        "dynamicToolCall" => {
            let title = format!("{}.{}", text("namespace"), text("tool"));
            call(ToolKind::Other, title, pretty(&item["arguments"]), result_text(&item["contentItems"]), status(item, done))
        }
        "webSearch" => call(ToolKind::Web, text("query"), text("query"), String::new(), status(item, done)),
        "imageView" => call(ToolKind::FileRead, short_path(item["path"].as_str().unwrap_or_default()), text("path"), String::new(), status(item, done)),
        // Spawning a subagent is its row; the other collab calls (`wait`, `sendInput`,
        // `closeAgent`, …) are calls of their own. The subagents' last words are their output.
        "collabAgentToolCall" => {
            let prompt = text("prompt");
            let said: Vec<&str> = item["agentsStates"].as_object().into_iter().flatten().filter_map(|(_, state)| state["message"].as_str()).filter(|said| !said.trim().is_empty()).collect();
            let tool = text("tool");
            if tool.is_empty() || tool == "spawnAgent" {
                let title = Some(first_line(&prompt)).filter(|line| !line.is_empty()).unwrap_or_else(|| "spawnAgent".into());
                call(ToolKind::Subagent, title, prompt, said.join("\n\n"), status(item, done))
            } else {
                call(ToolKind::Other, tool, prompt, said.join("\n\n"), status(item, done))
            }
        }
        "contextCompaction" => ItemBody::notice("Codex compacted the conversation."),
        _ => return None,
    })
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

/// A path as a row's title shows it: the file's name and its folder.
fn short_path(path: &str) -> String {
    let parts: Vec<&str> = path.rsplit('/').take(2).collect();
    match parts.as_slice() {
        [name, folder] if !folder.is_empty() && path.matches('/').count() > 2 => format!("{folder}/{name}"),
        _ => path.to_string(),
    }
}

/// One change of a `fileChange` as a unified diff with its file's headers.
fn unified(change: &Value) -> String {
    let path = change["path"].as_str().unwrap_or_default();
    let diff = change["diff"].as_str().unwrap_or_default();
    match change["kind"]["type"].as_str() {
        // A new file's diff is its text.
        Some("add") => {
            let lines: Vec<String> = diff.lines().map(|line| format!("+{line}")).collect();
            format!("--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{} @@\n{}", lines.len(), lines.join("\n"))
        }
        Some("delete") => {
            let lines: Vec<String> = diff.lines().map(|line| format!("-{line}")).collect();
            format!("--- a/{path}\n+++ /dev/null\n@@ -1,{} +0,0 @@\n{}", lines.len(), lines.join("\n"))
        }
        _ => format!("--- a/{path}\n+++ b/{path}\n{}", diff.trim_end_matches('\n')),
    }
}

/// Lines added and removed in a unified diff, its file headers not counted.
fn counts(diff: &str) -> (u32, u32) {
    let mut counts = (0, 0);
    for line in diff.lines() {
        if line.starts_with("+++") || line.starts_with("---") {
            continue;
        }
        if line.starts_with('+') {
            counts.0 += 1;
        } else if line.starts_with('-') {
            counts.1 += 1;
        }
    }
    counts
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::{Value, json};

    use super::*;
    use crate::agent::prompt::KAPELLE_PROMPT;
    use crate::agent::rpc::RpcError;
    use crate::agent::prompt::TASKS_PROMPT;
    use crate::agent::{AgentEvent, Answer, Bridge, SessionSpec, TurnOutcome};
    use crate::model::{ApprovalState, ItemBody, PastedImage, PermissionMode, ToolKind, ToolStatus};



    fn fixture(name: &str) -> Vec<Value> {
        let text = match name {
            "turn" => include_str!("../../../tests/fixtures/codex/turn.jsonl"),
            "approval" => include_str!("../../../tests/fixtures/codex/approval.jsonl"),
            "failed" => include_str!("../../../tests/fixtures/codex/failed.jsonl"),
            "interrupt" => include_str!("../../../tests/fixtures/codex/interrupt.jsonl"),
            "missing" => include_str!("../../../tests/fixtures/codex/missing.jsonl"),
            "live-code-mode" => include_str!("../../../tests/fixtures/codex/live-code-mode.jsonl"),
            "live-subagent-0173" => include_str!("../../../tests/fixtures/codex/live-subagent-0173.jsonl"),
            _ => unreachable!(),
        };
        text.lines().filter(|line| !line.trim().is_empty()).map(|line| serde_json::from_str(line).unwrap()).collect()
    }

    /// What the translator makes of a recording's notifications and requests.
    fn events(name: &str) -> (Translator, Vec<AgentEvent>) {
        let mut translator = Translator::new();
        let mut out = Vec::new();
        for message in fixture(name) {
            let Some(method) = message["method"].as_str() else { continue };
            match message.get("id") {
                Some(id) => out.extend(translator.request(id, method, &message["params"])),
                None => out.extend(translator.notification(method, &message["params"])),
            }
        }
        (translator, out)
    }

    fn spec(resume: Option<&str>, fork: bool, effort: Option<&str>) -> SessionSpec {
        let options = effort.map(|effort| BTreeMap::from([("effort".to_string(), effort.to_string())])).unwrap_or_default();
        SessionSpec { options, resume: resume.map(String::from), fork, ..SessionSpec::new(std::path::Path::new("/w"), "gpt-6.2-sol") }
    }

    #[test]
    fn codex_is_told_where_the_file_is() {
        let file = std::path::PathBuf::from("/run/user/1000/claude-usage/usage.json");
        let usage = crate::agent::UsageForAgents { hook: "unused".into(), file: file.clone() };
        let params = thread_params(&SessionSpec { usage: Some(usage), ..spec(None, false, None) });
        assert_eq!(params["developerInstructions"].as_str().unwrap(), format!("{KAPELLE_PROMPT}\n\n{}", crate::agent::prompt::usage_line(&file, false)));
        assert!(!crate::agent::prompt::usage_line(&file, false).contains("tells you"));
    }

    #[test]
    fn codex_limits_are_read() {
        let params = json!({"rateLimits": {
            "primary": {"usedPercent": 42, "windowDurationMins": 300, "resetsAt": 1_796_277_540},
            "secondary": {"usedPercent": 7.5, "windowDurationMins": 10080, "resetsAt": 1_796_800_000},
        }});
        let limit = |label: &str, percent, resets_at| crate::usage::Limit { kind: "codex".into(), label: label.into(), percent, resets_at: Some(resets_at) };
        assert_eq!(codex_limits(&params), [limit("Codex · 5-hour", 42.0, 1_796_277_540), limit("Codex · weekly", 7.5, 1_796_800_000)]);
        let odd = json!({"rateLimits": {"primary": {"usedPercent": 3, "windowDurationMins": 1440}}});
        assert_eq!(codex_limits(&odd), [crate::usage::Limit { kind: "codex".into(), label: "Codex · 24 h".into(), percent: 3.0, resets_at: None }]);
    }

    #[test]
    fn null_codex_limits_are_none() {
        let recorded = json!({"rateLimits": {"limitId": "codex", "limitName": null, "normalModelSlug": null, "primary": null, "secondary": null, "credits": null}});
        assert!(codex_limits(&recorded).is_empty());
        assert!(codex_limits(&json!({})).is_empty());
    }

    #[test]
    fn policies() {
        assert_eq!(policy(PermissionMode::FullAccess), ("never", "danger-full-access"));
        assert_eq!(policy(PermissionMode::Ask), ("untrusted", "danger-full-access"));
        assert_eq!(policy(PermissionMode::AcceptEdits), ("untrusted", "danger-full-access"));
    }

    #[test]
    fn thread_params_carry_the_instructions() {
        let params = thread_params(&spec(None, false, Some("high")));
        assert_eq!(params["cwd"], "/w");
        assert_eq!(params["model"], "gpt-6.2-sol");
        assert_eq!((params["approvalPolicy"].as_str(), params["sandbox"].as_str()), (Some("never"), Some("danger-full-access")));
        assert_eq!(params["config"]["project_doc_fallback_filenames"], json!(["CLAUDE.md"]));
        assert_eq!(params["config"]["model_reasoning_effort"], "high");
        assert_eq!(params["developerInstructions"], KAPELLE_PROMPT);
        assert!(params.get("threadId").is_none());
        assert_eq!(open_method(&spec(None, false, None)), "thread/start");
        assert!(thread_params(&spec(None, false, None))["config"].get("model_reasoning_effort").is_none());

        let resumed = thread_params(&spec(Some("thr-9"), false, None));
        assert_eq!((resumed["threadId"].as_str(), resumed["excludeTurns"].as_bool()), (Some("thr-9"), Some(true)));
        assert_eq!(open_method(&spec(Some("thr-9"), false, None)), "thread/resume");
        assert_eq!(open_method(&spec(Some("thr-9"), true, None)), "thread/fork");
        // A fork names what it copies, but takes no history back.
        assert_eq!(thread_params(&spec(Some("thr-9"), true, None))["threadId"], "thr-9");
    }

    #[test]
    fn thread_params_hand_codex_the_kapelle_server() {
        assert!(thread_params(&spec(None, false, None))["config"].get("mcp_servers").is_none());
        let bridge = Bridge::new(Path::new("/usr/bin/kapelle"), Path::new("/run/mcp.sock"), "tok-1");
        let with = |resume, fork| SessionSpec { bridge: Some(bridge.clone()), tasks: true, ..spec(resume, fork, None) };
        let server = json!({
            "command": "/usr/bin/kapelle",
            "args": ["--mcp-bridge", "/run/mcp.sock", "tok-1"],
            "required": true,
            "default_tools_approval_mode": "approve",
            "tool_timeout_sec": 1900,
            "omit_tools_from": ["deferred"],
        });
        // On every opening: each session start has a token of its own.
        for (resume, fork) in [(None, false), (Some("thr-9"), false), (Some("thr-9"), true)] {
            let params = thread_params(&with(resume, fork));
            assert_eq!(params["config"]["mcp_servers"]["kapelle"], server, "{resume:?} {fork}");
            assert_eq!(params["developerInstructions"].as_str().unwrap(), format!("{KAPELLE_PROMPT}\n\n{TASKS_PROMPT}"));
        }
        // The task tools' prompt follows the usage line.
        let file = std::path::PathBuf::from("/run/usage.json");
        let usage = crate::agent::UsageForAgents { hook: "unused".into(), file: file.clone() };
        let params = thread_params(&SessionSpec { usage: Some(usage), ..with(None, false) });
        assert_eq!(params["developerInstructions"].as_str().unwrap(), format!("{KAPELLE_PROMPT}\n\n{}\n\n{TASKS_PROMPT}", crate::agent::prompt::usage_line(&file, false)));
        // A session with the server but not the task tools isn't told of them.
        let params = thread_params(&SessionSpec { tasks: false, ..with(None, false) });
        assert_eq!(params["developerInstructions"], KAPELLE_PROMPT);
    }

    #[test]
    fn thread_params_for_a_project_on_another_machine() {
        let bridge = Bridge::new(Path::new("/usr/bin/kapelle"), Path::new("/run/mcp.sock"), "tok-1");
        let remote = crate::agent::MachineSession { tools: "WebSearch".into(), prompt: "You are working on the machine `PC`.".into(), hook: String::new() };
        let usage = crate::agent::UsageForAgents { hook: "unused".into(), file: "/run/usage.json".into() };
        let pc = SessionSpec { cwd: "/stand-in".into(), remote: Some(remote), bridge: Some(bridge), usage: Some(usage), tasks: true, ..spec(None, false, None) };
        let params = thread_params(&pc);
        assert_eq!(params["cwd"], "/stand-in");
        assert_eq!(params["config"]["features"], json!({ "shell_tool": false, "view_image": false }));
        assert_eq!(params["config"]["mcp_servers"]["kapelle"]["args"], json!(["--mcp-bridge", "/run/mcp.sock", "tok-1"]));
        assert_eq!(params["config"]["mcp_servers"]["kapelle"]["default_tools_approval_mode"], "approve");
        // Web search stays, as Claude's does.
        assert!(params["config"].get("web_search").is_none());
        // The remote prompt in place of the usage line, which names a file on this computer.
        assert_eq!(params["developerInstructions"].as_str().unwrap(), format!("{KAPELLE_PROMPT}\n\nYou are working on the machine `PC`.\n\n{TASKS_PROMPT}"));
        let without_tasks = thread_params(&SessionSpec { tasks: false, ..pc });
        assert_eq!(without_tasks["developerInstructions"].as_str().unwrap(), format!("{KAPELLE_PROMPT}\n\nYou are working on the machine `PC`."));
        // A local thread keeps its own tools.
        assert!(thread_params(&spec(None, false, None))["config"].get("features").is_none());
    }

    #[test]
    fn the_catalog_leaves_apply_patch_out() {
        let listed = json!({ "models": [
            { "slug": "gpt-6-luna", "display_name": "GPT-6 Luna", "apply_patch_tool_type": "freeform", "tool_mode": "code_mode_only", "context_window": 272000 },
            { "slug": "gpt-5.5", "display_name": "GPT-5.5", "apply_patch_tool_type": "freeform", "tool_mode": null },
        ] });
        let catalog = catalog_without_apply_patch(&listed).unwrap();
        let mut expected = listed.clone();
        expected["models"][0]["apply_patch_tool_type"] = Value::Null;
        expected["models"][1]["apply_patch_tool_type"] = Value::Null;
        // Nothing else of it changes.
        assert_eq!(catalog, expected);
        // One already without it stays so.
        assert_eq!(catalog_without_apply_patch(&catalog).unwrap(), catalog);
    }

    #[test]
    fn a_catalog_of_another_shape_is_refused() {
        assert_eq!(catalog_without_apply_patch(&json!({ "data": [] })), Err("it has no `models` list".into()));
        assert_eq!(catalog_without_apply_patch(&json!({ "models": [] })), Err("it lists no models".into()));
        assert_eq!(catalog_without_apply_patch(&json!([])), Err("it has no `models` list".into()));
        // A model without the field may have it under another name now: `apply_patch` could stay.
        let renamed = json!({ "models": [{ "slug": "gpt-5.5", "apply_patch_tool_type": "freeform" }, { "slug": "gpt-7", "apply_patch_tool": "freeform" }] });
        assert_eq!(catalog_without_apply_patch(&renamed), Err("its model `gpt-7` has no `apply_patch_tool_type`".into()));
        assert_eq!(catalog_without_apply_patch(&json!({ "models": ["gpt-5.5"] })), Err("its model 1 has no `apply_patch_tool_type`".into()));
    }

    fn mcp_call(server: &str, tool: &str, arguments: Value) -> ItemBody {
        mcp_result(server, tool, arguments, "Task 0190 started: Count files", "completed")
    }

    /// A finished call of `server`'s `tool` that answered `text`, its `status` `completed` or `failed`.
    fn mcp_result(server: &str, tool: &str, arguments: Value, text: &str, status: &str) -> ItemBody {
        let item = json!({
            "type": "mcpToolCall", "id": "call_1", "server": server, "tool": tool, "arguments": arguments, "status": status,
            "result": { "content": [{ "type": "text", "text": text }], "structuredContent": null }, "error": null,
        });
        body(&item, true).unwrap()
    }

    #[test]
    fn calls_on_another_machine_look_like_claudes() {
        let row = |body: ItemBody| match body {
            ItemBody::ToolCall { tool, title, output, status, added, removed, .. } => (tool, title, output, status, added, removed),
            other => panic!("{other:?}"),
        };
        let read = mcp_result("kapelle", "Read", json!({ "file_path": "/srv/app/src/main.rs" }), "1\tfn main() {}", "completed");
        assert_eq!(row(read), (ToolKind::FileRead, "/srv/app/src/main.rs".into(), "1\tfn main() {}".into(), ToolStatus::Done, None, None));
        // The lines an edit changes, from what it replaced.
        let edit = json!({ "file_path": "/srv/app/src/c.rs", "old_string": "a\nb\nc", "new_string": "a\nB\nB2\nc", "replace_all": false });
        let updated = "The file /srv/app/src/c.rs has been updated successfully.";
        assert_eq!(row(mcp_result("kapelle", "Edit", edit.clone(), updated, "completed")),
            (ToolKind::FileChange, "/srv/app/src/c.rs".into(), updated.into(), ToolStatus::Done, Some(2), Some(1)));
        let missing = "String to replace not found in file.";
        assert_eq!(row(mcp_result("kapelle", "Edit", edit, missing, "failed")),
            (ToolKind::FileChange, "/srv/app/src/c.rs".into(), missing.into(), ToolStatus::Failed, None, None));
        // A new file is all added; a file written over, not known.
        let write = json!({ "file_path": "/srv/app/new.txt", "content": "one\ntwo\n" });
        let created = "File created successfully at: /srv/app/new.txt (file state is current in your context — no need to Read it back)";
        assert_eq!(row(mcp_result("kapelle", "Write", write.clone(), created, "completed")),
            (ToolKind::FileChange, "/srv/app/new.txt".into(), created.into(), ToolStatus::Done, Some(2), Some(0)));
        let overwritten = "The file /srv/app/new.txt has been updated successfully.";
        assert_eq!(row(mcp_result("kapelle", "Write", write, overwritten, "completed")),
            (ToolKind::FileChange, "/srv/app/new.txt".into(), overwritten.into(), ToolStatus::Done, None, None));
        let ItemBody::ToolCall { tool, title, .. } = mcp_call("kapelle", "Bash", json!({ "command": "cargo build\necho x" })) else { panic!() };
        assert_eq!((tool, title.as_str()), (ToolKind::Command, "cargo build"));
        let ItemBody::ToolCall { tool, title, .. } = mcp_call("kapelle", "Grep", json!({ "pattern": "fn main" })) else { panic!() };
        assert_eq!((tool, title.as_str()), (ToolKind::Search, "fn main"));
        // Another server's tool of the same name is its own.
        let ItemBody::ToolCall { tool, title, added, .. } = mcp_call("other", "Read", json!({ "file_path": "/x" })) else { panic!() };
        assert_eq!((tool, title.as_str(), added), (ToolKind::Other, "other.Read", None));
    }

    #[test]
    fn kapelles_task_tools_are_shown_as_theirs() {
        let ItemBody::ToolCall { tool, title, output, status, .. } = mcp_call("kapelle", "delegate_task", json!({ "title": "Count files", "task": "count the files" })) else { panic!() };
        assert_eq!((tool, title.as_str(), output.as_str(), status), (ToolKind::Subagent, "Count files", "Task 0190 started: Count files", ToolStatus::Done));
        let ItemBody::ToolCall { tool, title, .. } = mcp_call("kapelle", "task_wait", json!({ "task": "0190" })) else { panic!() };
        assert_eq!((tool, title.as_str()), (ToolKind::Other, "task_wait"));
        // Another server's tool of the same name is its own.
        let ItemBody::ToolCall { tool, title, .. } = mcp_call("other", "delegate_task", json!({ "title": "Count files" })) else { panic!() };
        assert_eq!((tool, title.as_str()), (ToolKind::Other, "other.delegate_task"));
        let ItemBody::ToolCall { tool, title, .. } = mcp_call("other", "task_wait", json!({})) else { panic!() };
        assert_eq!((tool, title.as_str()), (ToolKind::Other, "other.task_wait"));
    }

    #[test]
    fn under_review_it_asks_whatever_its_mode() {
        assert_eq!((approvals(PermissionMode::FullAccess, false), approvals(PermissionMode::FullAccess, true), approvals(PermissionMode::Ask, true)), ("never", "untrusted", "untrusted"));
        assert_eq!(turn_params("t", "x", &[], Some("untrusted"))["approvalPolicy"], "untrusted");
        assert_eq!(turn_params("t", "x", &[], None).get("approvalPolicy"), None);
    }

    #[test]
    fn turn_params_send_images_as_data_urls() {
        let png = PastedImage { media_type: "image/png".into(), data: "iVBORw0KGgo=".into() };
        let params = turn_params("thr-1", "look", &[png], None);
        assert_eq!(params["threadId"], "thr-1");
        assert_eq!(params["input"][0], json!({ "type": "text", "text": "look", "text_elements": [] }));
        assert_eq!(params["input"][1], json!({ "type": "image", "url": "data:image/png;base64,iVBORw0KGgo=" }));
    }

    fn started(events: &[AgentEvent]) -> Vec<&ItemBody> {
        events.iter().filter_map(|event| if let AgentEvent::ItemStarted { body, .. } = event { Some(body) } else { None }).collect()
    }

    fn updated(events: &[AgentEvent]) -> Vec<&ItemBody> {
        events.iter().filter_map(|event| if let AgentEvent::ItemUpdated { body, .. } = event { Some(body) } else { None }).collect()
    }

    #[test]
    fn a_turn_becomes_events() {
        let (translator, events) = events("turn");
        assert_eq!(events[0], AgentEvent::TurnStarted);
        assert!(translator.turn().is_none(), "the turn is over");
        // The user's own message isn't the agent's.
        assert!(!started(&events).iter().any(|body| matches!(body, ItemBody::UserMessage { .. })));
        // The reply streams: it starts empty, its text comes in deltas, and it ends whole.
        let (key, first) = events
            .iter()
            .find_map(|event| match event {
                AgentEvent::ItemStarted { key, body: body @ ItemBody::AssistantMessage { .. }, .. } => Some((key.clone(), body.clone())),
                _ => None,
            })
            .unwrap();
        assert_eq!(first, ItemBody::AssistantMessage { text: String::new(), streaming: true });
        let streamed: String = events
            .iter()
            .filter_map(|event| match event {
                AgentEvent::TextDelta { key: of, delta } if *of == key => Some(delta.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(streamed, "Changed the first line to done.");
        assert!(updated(&events).contains(&&ItemBody::AssistantMessage { text: "Changed the first line to done.".into(), streaming: false }));
        // The reasoning summary streams too.
        assert!(updated(&events).contains(&&ItemBody::Reasoning { text: "Looking at the notes first.".into(), streaming: false }));
        // `cat notes.txt` only reads a file.
        let read = updated(&events).into_iter().find(|body| matches!(body, ItemBody::ToolCall { tool: ToolKind::FileRead, .. })).unwrap();
        let ItemBody::ToolCall { title, input, output, status, .. } = read else { unreachable!() };
        assert_eq!((title.as_str(), input.as_str(), output.as_str(), *status), ("notes.txt", "cat notes.txt", "first line\nsecond line\n", ToolStatus::Done));
        // The patch: a diff, and how many lines it moved.
        let change = updated(&events).into_iter().find(|body| matches!(body, ItemBody::ToolCall { tool: ToolKind::FileChange, .. })).unwrap();
        let ItemBody::ToolCall { title, input, output, status, added, removed, .. } = change else { unreachable!() };
        assert!(title.ends_with("notes.txt"), "{title}");
        assert!(input.is_empty());
        assert!(output.contains("@@ -1,2 +1,2 @@") && output.contains("+done"), "{output}");
        assert_eq!((*status, *added, *removed), (ToolStatus::Done, Some(1), Some(1)));
        // How full the context is.
        assert!(events.contains(&AgentEvent::Context { used: 2020, window: 258400 }));
        assert_eq!(events.last(), Some(&AgentEvent::TurnFinished { outcome: TurnOutcome::Completed }));
    }

    /// A real turn on gpt-6-luna (2026-12-01), a model that calls its tools from code: each call
    /// still comes as an item of its own.
    #[test]
    fn a_code_mode_turn_shows_each_tool() {
        let (_, events) = events("live-code-mode");
        let tools: Vec<(ToolKind, &str, ToolStatus)> = updated(&events)
            .into_iter()
            .filter_map(|body| match body {
                ItemBody::ToolCall { tool, title, status, .. } => Some((*tool, title.as_str(), *status)),
                _ => None,
            })
            .collect();
        assert_eq!(tools.len(), 2, "{tools:?}");
        assert_eq!(tools[0], (ToolKind::FileRead, "notes.txt", ToolStatus::Done));
        assert_eq!((tools[1].0, tools[1].2), (ToolKind::Command, ToolStatus::Done));
        assert!(tools[1].1.starts_with("python3 -c"), "{}", tools[1].1);
        assert!(updated(&events).contains(&&ItemBody::AssistantMessage { text: "Done".into(), streaming: false }));
        assert!(events.contains(&AgentEvent::Context { used: 15222, window: 258400 }));
        assert_eq!(events.last(), Some(&AgentEvent::TurnFinished { outcome: TurnOutcome::Completed }));
    }

    #[test]
    fn failures_and_retries() {
        let (_, events) = events("failed");
        let notice = started(&events).into_iter().find_map(|body| match body {
            ItemBody::Notice { text, .. } => Some(text.clone()),
            _ => None,
        });
        assert!(notice.is_some_and(|text| text.contains("Reconnecting") && text.contains("stand-in failure")));
        assert_eq!(
            events.last(),
            Some(&AgentEvent::TurnFinished { outcome: TurnOutcome::Failed("stream disconnected before completion: stand-in failure".into()) })
        );
    }

    #[test]
    fn an_approval_and_its_answers() {
        let mut translator = Translator::new();
        let mut asked = None;
        for message in fixture("approval") {
            let Some(method) = message["method"].as_str() else { continue };
            if let Some(id) = message.get("id") {
                asked = translator.request(id, method, &message["params"]).into_iter().next();
                break;
            }
            translator.notification(method, &message["params"]);
        }
        let Some(AgentEvent::ApprovalAsked { key, body, .. }) = asked else { panic!("{asked:?}") };
        assert_eq!(key, "approval-0");
        assert_eq!(body, ItemBody::Approval { request: "0".into(), tool: "Bash".into(), summary: "touch made-here".into(), state: ApprovalState::Pending, edit: None });

        let mut allow = translator.clone();
        let reply = allow.answer("0", &Answer::Allow).unwrap();
        assert_eq!((reply.id, reply.result, reply.steer), (json!(0), json!({ "decision": "accept" }), None));
        // Answered once only.
        assert!(allow.answer("0", &Answer::Allow).is_none());

        let mut deny = translator.clone();
        let reply = deny.answer("0", &Answer::Deny { message: "not there".into() }).unwrap();
        assert_eq!((reply.result, reply.steer), (json!({ "decision": "decline" }), Some("not there".into())));
        let reply = translator.answer("0", &Answer::Deny { message: String::new() }).unwrap();
        assert_eq!(reply.steer, None);
    }

    #[test]
    fn an_approval_codex_withdrew_is_cancelled() {
        let mut translator = Translator::new();
        let params = json!({ "threadId": "t", "turnId": "u", "itemId": "call_1", "command": "/bin/bash -lc 'rm x'", "commandActions": [{ "type": "unknown", "command": "rm x" }] });
        translator.request(&json!(4), "item/commandExecution/requestApproval", &params);
        let events = translator.notification("serverRequest/resolved", &json!({ "threadId": "t", "requestId": 4 }));
        assert_eq!(
            events,
            vec![AgentEvent::ItemUpdated {
                key: "approval-4".into(),
                body: ItemBody::Approval { request: "4".into(), tool: "Bash".into(), summary: "rm x".into(), state: ApprovalState::Cancelled, edit: None },
            }]
        );
        // One Kapelle answered isn't.
        translator.request(&json!(5), "item/commandExecution/requestApproval", &params);
        translator.answer("5", &Answer::Allow);
        assert!(translator.notification("serverRequest/resolved", &json!({ "threadId": "t", "requestId": 5 })).is_empty());
    }

    #[test]
    fn what_kapelle_cant_answer_is_declined() {
        assert_eq!(refusal("mcpServer/elicitation/request"), Some(json!({ "action": "decline" })));
        assert_eq!(refusal("item/tool/requestUserInput"), Some(json!({ "answers": {} })));
        assert!(refusal("item/commandExecution/requestApproval").is_none() && kapelle_asks("item/commandExecution/requestApproval"));
        // One Kapelle doesn't know gets no answer that could be read as a yes.
        assert!(refusal("item/brandNew/requestSomething").is_none() && !kapelle_asks("item/brandNew/requestSomething"));
        let mut translator = Translator::new();
        let events = translator.request(&json!(9), "item/tool/requestUserInput", &json!({ "threadId": "t" }));
        assert!(matches!(started(&events)[..], [ItemBody::Notice { .. }]), "{events:?}");
    }

    #[test]
    fn missing_is_recognised() {
        let error = &fixture("missing")[0]["error"];
        let error = RpcError { code: error["code"].as_i64().unwrap(), message: error["message"].as_str().unwrap().into() };
        assert!(is_missing(&error));
        let other = RpcError { code: -32600, message: "invalid session id: invalid character".into() };
        assert!(!is_missing(&other));
    }

    /// The result of the recording's one reply.
    fn reply(name: &str) -> Value {
        let text = match name {
            "models" => include_str!("../../../tests/fixtures/codex/models.jsonl"),
            "account" => include_str!("../../../tests/fixtures/codex/account.jsonl"),
            "skills" => include_str!("../../../tests/fixtures/codex/skills.jsonl"),
            _ => unreachable!(),
        };
        text.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()).find(|line| line.get("result").is_some()).unwrap()["result"].clone()
    }

    #[test]
    fn models_from_the_list() {
        let models = models(&reply("models"));
        let ids: Vec<&str> = models.iter().map(|model| model.id.as_str()).collect();
        assert_eq!(ids[0], "gpt-6.2-sol", "the default comes first");
        assert!(!ids.contains(&"gpt-reserve") && !ids.contains(&"codex-auto-review"), "hidden ones are left out: {ids:?}");
        assert_eq!(ids.len(), 10);
        let luna = models.iter().find(|model| model.id == "gpt-6-luna").unwrap();
        assert_eq!(luna.name, "GPT-6-Luna");
        assert_eq!(luna.options.len(), 1);
        let effort = &luna.options[0];
        assert_eq!((effort.id.as_str(), effort.name.as_str(), effort.default.as_deref()), ("effort", "Effort", Some("medium")));
        assert_eq!(effort.values, ["low", "medium", "high", "xhigh", "max"]);
    }

    #[test]
    fn accounts() {
        assert_eq!(account(&reply("account")), Ok("user@example.com".to_string()));
        let out = account(&json!({ "account": null, "requiresOpenaiAuth": true })).unwrap_err();
        assert!(out.0.contains("codex login"), "{}", out.0);
        assert_eq!(account(&json!({ "account": { "type": "apiKey" } })), Ok("API key".to_string()));
        assert_eq!(account(&json!({ "account": { "type": "amazonBedrock" } })), Ok("amazonBedrock".to_string()));
    }

    #[test]
    fn skills_as_commands() {
        let mut listed = reply("skills");
        // One switched off isn't offered.
        listed["data"][0]["skills"][0]["enabled"] = json!(false);
        let commands = skills(&listed);
        let names: Vec<&str> = commands.iter().map(|command| command.name.as_str()).collect();
        assert_eq!(names, ["imagegen", "openai-docs", "review-agent", "skill-creator", "skill-installer"]);
        assert!(commands.iter().all(|command| !command.description.is_empty() && command.argument_hint.is_empty()));
    }

    #[test]
    fn title_params_ask_for_little() {
        let request = TextRequest { model: "gpt-6-luna".into(), instructions: "Write a title.".into(), input: "the chat".into() };
        let params = title_params(Path::new("/scratch"), &request);
        assert_eq!((params["ephemeral"].as_bool(), params["model"].as_str()), (Some(true), Some("gpt-6-luna")));
        assert_eq!(params["baseInstructions"], "Write a title.");
        assert_eq!((params["approvalPolicy"].as_str(), params["sandbox"].as_str()), (Some("never"), Some("read-only")));
        assert_eq!(params["config"]["features"]["shell_tool"], false);
        assert_eq!(params["config"]["web_search"], "disabled");
        assert_eq!(params["cwd"], "/scratch");
    }

    /// A turn of `thr-1` whose `spawnAgent` call runs a subagent on the thread `child-1`, as
    /// Codex's schema says it comes (not yet seen live).
    fn subagent_turn() -> Vec<(&'static str, Value)> {
        let spawn = |status: &str, receivers: Value, states: Value| {
            json!({ "id": "call-1", "type": "collabAgentToolCall", "tool": "spawnAgent", "status": status, "senderThreadId": "thr-1",
                    "receiverThreadIds": receivers, "prompt": "Read notes.txt\nand say what it holds.", "agentsStates": states })
        };
        let command = |done: bool| {
            json!({ "id": "cmd-1", "type": "commandExecution", "command": "/bin/bash -lc 'cat notes.txt'", "status": if done { "completed" } else { "inProgress" },
                    "commandActions": [{ "type": "read", "command": "cat notes.txt", "name": "notes.txt", "path": "/p/notes.txt" }], "aggregatedOutput": "first line", "exitCode": 0 })
        };
        vec![
            ("turn/started", json!({ "threadId": "thr-1", "turn": { "id": "turn-1" } })),
            ("item/started", json!({ "threadId": "thr-1", "turnId": "turn-1", "item": spawn("inProgress", json!([]), json!({})) })),
            ("thread/started", json!({ "thread": { "id": "child-1", "parentThreadId": "thr-1" } })),
            ("turn/started", json!({ "threadId": "child-1", "turn": { "id": "turn-c" } })),
            ("item/started", json!({ "threadId": "child-1", "turnId": "turn-c", "item": command(false) })),
            ("item/completed", json!({ "threadId": "child-1", "turnId": "turn-c", "item": command(true) })),
            ("item/started", json!({ "threadId": "child-1", "turnId": "turn-c", "item": { "id": "msg-1", "type": "agentMessage", "text": "" } })),
            ("item/agentMessage/delta", json!({ "threadId": "child-1", "turnId": "turn-c", "itemId": "msg-1", "delta": "It says first line." })),
            ("item/completed", json!({ "threadId": "child-1", "turnId": "turn-c", "item": { "id": "msg-1", "type": "agentMessage", "text": "It says first line." } })),
            ("thread/tokenUsage/updated", json!({ "threadId": "child-1", "tokenUsage": { "last": { "inputTokens": 5, "outputTokens": 5 }, "modelContextWindow": 1000 } })),
            ("turn/completed", json!({ "threadId": "child-1", "turn": { "id": "turn-c", "status": "completed" } })),
            ("item/completed", json!({ "threadId": "thr-1", "turnId": "turn-1", "item": spawn("completed", json!(["child-1"]), json!({ "child-1": { "status": "completed", "message": "It says first line." } })) })),
        ]
    }

    #[test]
    fn a_subagents_items_are_under_its_call() {
        let mut translator = Translator::of("thr-1");
        let mut events = Vec::new();
        for (method, params) in subagent_turn() {
            events.extend(translator.notification(method, &params));
        }
        let parents: Vec<(&str, Option<&str>)> = events
            .iter()
            .filter_map(|event| if let AgentEvent::ItemStarted { key, parent, .. } = event { Some((key.as_str(), parent.as_deref())) } else { None })
            .collect();
        assert_eq!(parents, [("call-1", None), ("child-1/cmd-1", Some("call-1")), ("child-1/msg-1", Some("call-1"))]);
        assert!(events.contains(&AgentEvent::TextDelta { key: "child-1/msg-1".into(), delta: "It says first line.".into() }), "{events:#?}");
        let ItemBody::ToolCall { tool, title, input, output, status, .. } = updated(&events).last().unwrap() else { panic!() };
        assert_eq!((tool, title.as_str(), input.as_str(), output.as_str(), status), (&ToolKind::Subagent, "Read notes.txt", "Read notes.txt\nand say what it holds.", "It says first line.", &ToolStatus::Done));
        // It runs from its thread's start to its turn's end, under the call, with its last tool.
        let tasks: Vec<Vec<(String, Option<String>, String, String)>> = events
            .iter()
            .filter_map(|event| if let AgentEvent::Tasks { tasks } = event { Some(tasks) } else { None })
            .map(|tasks| tasks.iter().inspect(|task| assert!(task.subagent)).map(|task| (task.id.clone(), task.key.clone(), task.description.clone(), task.last_tool.clone())).collect())
            .collect();
        let running = |tool: &str| vec![("child-1".to_string(), Some("call-1".to_string()), "Read notes.txt".to_string(), tool.to_string())];
        assert_eq!(tasks, [running(""), running("notes.txt"), Vec::new()]);
        // The subagent's turn and context aren't the session's.
        assert_eq!(events.iter().filter(|event| matches!(event, AgentEvent::TurnStarted)).count(), 1);
        assert!(!events.iter().any(|event| matches!(event, AgentEvent::TurnFinished { .. } | AgentEvent::Context { .. })), "{events:#?}");
        assert_eq!(translator.turn(), Some("turn-1"));
    }

    #[test]
    fn a_subagent_named_first_by_its_call_is_under_it_too() {
        let mut translator = Translator::of("thr-1");
        // No `thread/started`, and the call names the thread before the thread says anything.
        let call = json!({ "id": "call-2", "type": "collabAgentToolCall", "tool": "spawnAgent", "status": "inProgress", "receiverThreadIds": ["child-2"], "prompt": "Look around" });
        translator.notification("item/started", &json!({ "threadId": "thr-1", "item": call }));
        let events = translator.notification("item/started", &json!({ "threadId": "child-2", "item": { "id": "r", "type": "reasoning", "summary": [] } }));
        assert!(matches!(&events[..], [AgentEvent::ItemStarted { key, parent: Some(parent), .. }] if key == "child-2/r" && parent == "call-2"), "{events:#?}");
        // Its activity ends it.
        let activity = json!({ "id": "a-1", "type": "subAgentActivity", "kind": "completed", "agentThreadId": "child-2" });
        let events = translator.notification("item/completed", &json!({ "threadId": "thr-1", "item": activity }));
        assert_eq!(events, [AgentEvent::Tasks { tasks: Vec::new() }]);
    }

    #[test]
    fn other_collab_calls_are_calls_of_their_own() {
        let mut translator = Translator::of("thr-1");
        let wait = json!({ "id": "w-1", "type": "collabAgentToolCall", "tool": "wait", "status": "completed", "receiverThreadIds": ["child-1"], "prompt": null,
                           "agentsStates": { "child-1": { "status": "completed", "message": "done" } } });
        let events = translator.notification("item/completed", &json!({ "threadId": "thr-1", "item": wait }));
        let ItemBody::ToolCall { tool, title, output, .. } = started(&events)[0] else { panic!() };
        assert_eq!((tool, title.as_str(), output.as_str()), (&ToolKind::Other, "wait", "done"));
        // A wait isn't where the subagent came from.
        let events = translator.notification("item/started", &json!({ "threadId": "child-1", "item": { "id": "m", "type": "agentMessage", "text": "" } }));
        assert!(matches!(&events[..], [AgentEvent::ItemStarted { parent: None, .. }]), "{events:#?}");
    }

    #[test]
    fn withdrawing_the_subagents_cancels_only_what_they_asked() {
        let mut translator = Translator::of("thr-1");
        for (method, params) in subagent_turn().into_iter().take(4) {
            translator.notification(method, &params);
        }
        let change = json!({ "id": "fc-1", "type": "fileChange", "status": "inProgress", "changes": [{ "path": "/p/notes.txt", "kind": { "type": "update" }, "diff": "" }] });
        translator.notification("item/started", &json!({ "threadId": "child-1", "item": change }));
        translator.request(&json!(1001), "item/fileChange/requestApproval", &json!({ "threadId": "child-1", "turnId": "turn-c", "itemId": "fc-1" }));
        // The session's own approvals stay to end with its turn; the subagent's are cancelled.
        translator.request(&json!(7), "item/commandExecution/requestApproval", &json!({ "threadId": "thr-1", "command": "ls" }));
        let withdrawn = translator.withdraw_subagents();
        assert_eq!(withdrawn, [Reply { id: json!(1001), result: json!({ "decision": "cancel" }), steer: None, thread: Some("child-1".into()) }]);
        assert!(translator.answer("7", &Answer::Allow).is_some());
    }

    #[test]
    fn subagent_threads_are_read_from_either_field() {
        let call = json!({ "type": "collabAgentToolCall", "receiverThreadIds": ["a"], "agentsStates": { "a": {}, "b": {} } });
        assert_eq!(subagent_threads(&call), ["a", "b"]);
        assert_eq!(subagent_threads(&json!({ "type": "subAgentActivity", "agentThreadId": "c" })), ["c"]);
        assert!(subagent_threads(&json!({ "type": "agentMessage" })).is_empty());
        assert_eq!(started_child(&json!({ "thread": { "id": "c", "parentThreadId": "p" } })), Some(("c", "p")));
        assert_eq!(started_child(&json!({ "thread": { "id": "p", "parentThreadId": null } })), None);
    }

    /// The ids of the subagents each `Tasks` among `events` lists.
    fn listed(events: &[AgentEvent]) -> Vec<Vec<String>> {
        events.iter().filter_map(|event| if let AgentEvent::Tasks { tasks } = event { Some(tasks.iter().map(|task| task.id.clone()).collect()) } else { None }).collect()
    }

    #[test]
    fn a_subagent_at_rest_is_no_longer_listed() {
        for status in ["idle", "shutdown", "completed", "errored", "notFound", "something new"] {
            let mut translator = Translator::of("thr-1");
            let spawn = json!({ "id": "call-1", "type": "collabAgentToolCall", "tool": "spawnAgent", "status": "completed", "receiverThreadIds": ["child-1"], "prompt": "Go",
                                "agentsStates": { "child-1": { "status": "running" } } });
            assert_eq!(listed(&translator.notification("item/completed", &json!({ "threadId": "thr-1", "item": spawn }))), [vec!["child-1".to_string()]]);
            let wait = json!({ "id": "w-1", "type": "collabAgentToolCall", "tool": "wait", "status": "completed", "receiverThreadIds": ["child-1"],
                               "agentsStates": { "child-1": { "status": status } } });
            assert_eq!(listed(&translator.notification("item/completed", &json!({ "threadId": "thr-1", "item": wait }))), [Vec::<String>::new()], "{status}");
        }
    }

    #[test]
    fn the_parents_turn_ending_ends_its_subagents_but_those_still_in_a_turn() {
        let mut translator = Translator::of("thr-1");
        translator.notification("turn/started", &json!({ "threadId": "thr-1", "turn": { "id": "turn-1" } }));
        let spawn = json!({ "id": "call-1", "type": "collabAgentToolCall", "tool": "spawnAgent", "status": "inProgress", "receiverThreadIds": ["quiet", "busy"], "prompt": "Go" });
        translator.notification("item/started", &json!({ "threadId": "thr-1", "item": spawn }));
        translator.notification("turn/started", &json!({ "threadId": "busy", "turn": { "id": "turn-b" } }));
        // `quiet` was said to run and never began a turn: it doesn't hold the thread.
        let events = translator.notification("turn/completed", &json!({ "threadId": "thr-1", "turn": { "id": "turn-1", "status": "completed" } }));
        assert_eq!(listed(&events), [vec!["busy".to_string()]]);
        assert!(matches!(events.last(), Some(AgentEvent::TurnFinished { outcome: TurnOutcome::Completed })), "{events:#?}");
        let events = translator.notification("turn/completed", &json!({ "threadId": "busy", "turn": { "id": "turn-b", "status": "completed" } }));
        assert_eq!(listed(&events), [Vec::<String>::new()]);
    }

    #[test]
    fn a_subagents_word_with_its_root_names_no_subagent() {
        // Seen live: a subagent's thread has a `subAgentActivity` naming the root's thread.
        let mut translator = Translator::of("thr-1");
        for (method, params) in subagent_turn().into_iter().take(4) {
            translator.notification(method, &params);
        }
        let to_root = json!({ "id": "a-1", "type": "subAgentActivity", "kind": "interacted", "agentPath": "/root", "agentThreadId": "thr-1" });
        let events = translator.notification("item/completed", &json!({ "threadId": "child-1", "item": to_root }));
        assert!(listed(&events).is_empty() && started(&events).is_empty(), "{events:#?}");
        // Its own thread, named from within, isn't a subagent of its either.
        let to_itself = json!({ "id": "a-2", "type": "subAgentActivity", "kind": "started", "agentThreadId": "child-1" });
        let events = translator.notification("item/completed", &json!({ "threadId": "child-1", "item": to_itself }));
        assert!(listed(&events).is_empty() && started(&events).is_empty(), "{events:#?}");
        assert!(subagent_threads(&to_root).is_empty());
        // Its turn and the session's end, and nothing is left running.
        let mut events = translator.notification("turn/completed", &json!({ "threadId": "child-1", "turn": { "id": "turn-c", "status": "completed" } }));
        events.extend(translator.notification("turn/completed", &json!({ "threadId": "thr-1", "turn": { "id": "turn-1", "status": "completed" } })));
        assert_eq!(listed(&events).last(), Some(&Vec::new()), "{events:#?}");
        assert!(matches!(events.last(), Some(AgentEvent::TurnFinished { .. })), "{events:#?}");
    }

    #[test]
    fn a_spawn_that_named_its_subagent_is_no_guess_for_another() {
        let mut translator = Translator::of("thr-1");
        let first = json!({ "id": "call-1", "type": "collabAgentToolCall", "tool": "spawnAgent", "status": "inProgress", "receiverThreadIds": ["child-1"], "prompt": "One" });
        let second = json!({ "id": "call-2", "type": "collabAgentToolCall", "tool": "spawnAgent", "status": "inProgress", "receiverThreadIds": [], "prompt": "Two" });
        translator.notification("item/started", &json!({ "threadId": "thr-1", "item": second }));
        translator.notification("item/started", &json!({ "threadId": "thr-1", "item": first }));
        // A thread not named yet goes under the call still waiting for its subagent.
        let events = translator.notification("item/started", &json!({ "threadId": "child-2", "item": { "id": "m", "type": "agentMessage", "text": "" } }));
        assert!(matches!(&events[..], [AgentEvent::ItemStarted { parent: Some(parent), .. }, ..] if parent == "call-2"), "{events:#?}");
    }

    #[test]
    fn a_subagent_started_by_its_activity_as_codex_0_173_does() {
        // The subagent's lines are a live run's (Codex 0.173.0); the parent's activities and
        // its `wait` are written from the schema, as that run logged only their ids.
        let parent = "01a2408f-823f-70b0-936e-d2fbc131847d";
        let child = "01a2408f-8c50-7231-b48d-fba052ab9a37";
        let spawn = "call_27d1574f4ebf4a528b3dcafe702ee301";
        let mut translator = Translator::of(parent);
        let mut events = Vec::new();
        for message in fixture("live-subagent-0173") {
            events.extend(translator.notification(message["method"].as_str().unwrap(), &message["params"]));
        }
        let placed: Vec<(String, Option<&str>)> = events
            .iter()
            .filter_map(|event| if let AgentEvent::ItemStarted { key, parent, .. } = event { Some((key.clone(), parent.as_deref())) } else { None })
            .collect();
        let exec = format!("{child}/exec-fab74b0d-5a1c-48a4-a7db-d105c1e8358e");
        let message = format!("{child}/msg_00d5bbb1d3bee2c6016b12935ad35887d2b747730bf1cf400a");
        assert_eq!(
            placed,
            [
                (spawn.to_string(), None),
                ("call_3c5c61b6491243cba3b3156a44f92271".into(), None),
                (exec, Some(spawn)),
                (message, Some(spawn)),
                ("msg_0ffbfbaff096d843016b12935b959c87d2b4bdbb16d0fb2058".into(), None),
            ]
        );
        // One Subagent row, the activity's; the wait is a call of its own.
        let rows: Vec<&ItemBody> = started(&events).into_iter().filter(|body| matches!(body, ItemBody::ToolCall { tool: ToolKind::Subagent, .. })).collect();
        assert_eq!(rows, [&call(ToolKind::Subagent, "Subagent".into(), String::new(), String::new(), ToolStatus::Running)]);
        assert!(matches!(started(&events)[1], ItemBody::ToolCall { tool: ToolKind::Other, title, .. } if title == "wait"));
        // Its row ends when the activity says it completed, with what it said.
        let ended: Vec<&ItemBody> = events.iter().filter_map(|event| if let AgentEvent::ItemUpdated { key, body } = event { (key == spawn).then_some(body) } else { None }).collect();
        assert_eq!(ended, [&call(ToolKind::Subagent, "Subagent".into(), String::new(), "the owl flies at noon".into(), ToolStatus::Done)]);
        // It ran under its row, and nothing runs once the turn is over.
        let Some(AgentEvent::Tasks { tasks }) = events.iter().find(|event| matches!(event, AgentEvent::Tasks { .. })) else { panic!("{events:#?}") };
        assert_eq!((tasks[0].id.as_str(), tasks[0].key.as_deref()), (child, Some(spawn)));
        assert_eq!(listed(&events).last(), Some(&Vec::new()));
        assert_eq!(events.last(), Some(&AgentEvent::TurnFinished { outcome: TurnOutcome::Completed }));
    }

    #[test]
    fn a_subagents_activities_name_it_and_update_its_one_row() {
        let mut translator = Translator::of("thr-1");
        let activity = |id: &str, kind: &str| json!({ "threadId": "thr-1", "item": { "id": id, "type": "subAgentActivity", "kind": kind, "agentThreadId": "child-1", "agentPath": "/root/notes_reader", "prompt": "Read the notes" } });
        let events = translator.notification("item/started", &activity("a-1", "started"));
        let [AgentEvent::ItemStarted { key, parent: None, body: ItemBody::ToolCall { tool: ToolKind::Subagent, title, input, status: ToolStatus::Running, .. } }, AgentEvent::Tasks { .. }] = &events[..] else { panic!("{events:#?}") };
        assert_eq!((key.as_str(), title.as_str(), input.as_str()), ("a-1", "notes_reader", "Read the notes"));
        // Talking to it again adds no row, and changes nothing while it runs.
        assert!(translator.notification("item/completed", &activity("a-2", "interacted")).is_empty());
        let events = translator.notification("item/completed", &activity("a-3", "interrupted"));
        assert!(matches!(&events[..], [AgentEvent::ItemUpdated { key, body: ItemBody::ToolCall { status: ToolStatus::Failed, .. } }, AgentEvent::Tasks { .. }] if key == "a-1"), "{events:#?}");
        // A row at rest stays so.
        assert!(translator.notification("item/completed", &activity("a-4", "completed")).is_empty());
        // A nickname names it over its path.
        let mut translator = Translator::of("thr-1");
        let named = json!({ "threadId": "thr-1", "item": { "id": "a-1", "type": "subAgentActivity", "kind": "started", "agentThreadId": "child-1", "agentNickname": "Ada", "agentPath": "/root/x" } });
        assert!(matches!(started(&translator.notification("item/started", &named))[..], [ItemBody::ToolCall { title, .. }] if title == "Ada"));
    }

    #[test]
    fn an_activity_row_rests_when_its_subagent_and_the_turn_are_done() {
        // No activity says it completed: it is done once its turn and its parent's are over.
        let mut translator = Translator::of("thr-1");
        translator.notification("turn/started", &json!({ "threadId": "thr-1", "turn": { "id": "turn-1" } }));
        translator.notification("item/started", &json!({ "threadId": "thr-1", "item": { "id": "a-1", "type": "subAgentActivity", "kind": "started", "agentThreadId": "child-1" } }));
        translator.notification("turn/started", &json!({ "threadId": "child-1", "turn": { "id": "turn-c" } }));
        let events = translator.notification("turn/completed", &json!({ "threadId": "thr-1", "turn": { "id": "turn-1", "status": "completed" } }));
        assert!(!events.iter().any(|event| matches!(event, AgentEvent::ItemUpdated { .. })), "{events:#?}");
        let events = translator.notification("turn/completed", &json!({ "threadId": "child-1", "turn": { "id": "turn-c", "status": "completed" } }));
        assert!(matches!(&events[..], [AgentEvent::ItemUpdated { key, body: ItemBody::ToolCall { status: ToolStatus::Done, .. } }, AgentEvent::Tasks { tasks }] if key == "a-1" && tasks.is_empty()), "{events:#?}");
    }
}
