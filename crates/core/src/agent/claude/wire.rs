//! Claude Code's streaming JSON (`claude -p --output-format stream-json`),
//! read line by line into agent events, and our lines for its stdin.
//! `docs/research/claude-code-2.1.332-stream-json.md` has what it sends.
//!
//! Lenient throughout: a line or a shape this doesn't know gives no events.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};

use crate::agent::machine::{self, Change, TOOL_PREFIX};
use crate::agent::{AgentEvent, AgentTask, Answer, MAX_OUTPUT_BYTES, TurnOutcome, approval_summary, cut, is_task_tool};
use crate::mcp::is_pc_tool;
use crate::model::{
    ApprovalState, ItemBody, ModelInfo, ModelOption, PastedImage, Question, QuestionOption, RequestState, SlashCommand, ToolKind,
    ToolStatus,
};

/// The tool Claude Code asks the user questions with. It reaches us as a
/// request to answer, so its call is no tool row of its own.
const ASK_TOOL: &str = "AskUserQuestion";

pub struct Translator {
    resumed: bool,
    session: Option<String>,
    /// Whether any turn has begun on this process.
    begun: bool,
    /// We asked for the turn to end.
    interrupted: bool,
    /// Messages and reasoning still streaming, oldest first.
    streaming: Vec<Streaming>,
    /// Tool calls waiting for their result, by tool use id.
    tools: HashMap<String, ItemBody>,
    /// The Screenshot calls among them, whose row becomes a read of the picture they kept.
    shots: HashSet<String>,
    /// What those of them that are `kapelle` file changes change.
    changes: HashMap<String, Change>,
    /// The ids of calls to `ASK_TOOL`.
    asks: HashSet<String>,
    /// The subagent's call each of a subagent's tool uses is under, by tool use id, until its
    /// result: a request for one of them hangs there too.
    parents: HashMap<String, String>,
    /// Requests waiting for the user, by request id: the tool's input.
    requests: HashMap<String, Value>,
    /// For the keys of blocks that weren't streamed first.
    unstreamed: u64,
    /// Background tasks running, in the order they began.
    tasks: Vec<AgentTask>,
    /// The tokens the last top-level message was given and wrote, and
    /// the model it came from.
    last_use: Option<(u64, String)>,
    /// Each model's context window, as results report it.
    windows: HashMap<String, u64>,
    /// The model the process said it runs.
    model: Option<String>,
    /// The key of the notice of a compaction under way.
    compacting: Option<String>,
    /// For the keys of compaction notices.
    compactions: u64,
}

struct Streaming {
    key: String,
    message: String,
    reasoning: bool,
}

impl Translator {
    /// `resumed`: the process was started with `--resume`.
    pub fn new(resumed: bool) -> Translator {
        Translator {
            resumed,
            session: None,
            begun: false,
            interrupted: false,
            streaming: Vec::new(),
            tools: HashMap::new(),
            shots: HashSet::new(),
            changes: HashMap::new(),
            asks: HashSet::new(),
            parents: HashMap::new(),
            requests: HashMap::new(),
            unstreamed: 0,
            tasks: Vec::new(),
            last_use: None,
            windows: HashMap::new(),
            model: None,
            compacting: None,
            compactions: 0,
        }
    }

    /// One line of Claude Code's stdout in, what it means out.
    pub fn feed(&mut self, line: &str) -> Vec<AgentEvent> {
        let Ok(event) = serde_json::from_str::<Value>(line) else { return Vec::new() };
        let parent = event["parent_tool_use_id"].as_str().map(String::from);
        match event["type"].as_str() {
            Some("system") => self.system(&event),
            Some("stream_event") => self.stream(&event, parent),
            Some("assistant") => self.assistant(&event, parent),
            Some("user") => self.user(&event),
            Some("control_request") => self.request(&event),
            Some("control_response") if event["response"]["request_id"].as_str().is_some_and(|id| id.starts_with(MODE_ID)) => {
                match event["response"]["subtype"].as_str() {
                    Some("error") => vec![AgentEvent::ReviewRefused { message: event["response"]["error"].as_str().unwrap_or("Claude Code gave no reason").to_string() }],
                    _ => Vec::new(),
                }
            }
            Some("control_response") => match commands_from_initialize(&event) {
                Some(commands) => vec![AgentEvent::Commands { commands }],
                None => Vec::new(),
            },
            Some("result") => self.result(&event),
            _ => Vec::new(),
        }
    }

    /// We sent an interrupt: the error result that follows is a stop.
    pub fn interrupt_sent(&mut self) {
        self.interrupted = true;
    }

    /// The stdin line answering a question or approval we were asked;
    /// `None` if nothing by that name is waiting.
    pub fn reply(&mut self, request: &str, answer: &Answer) -> Option<String> {
        let input = self.requests.remove(request)?;
        let response = match answer {
            Answer::Questions(answers) => {
                let mut input = input;
                let joined: serde_json::Map<String, Value> =
                    answers.iter().map(|(question, chosen)| (question.clone(), Value::from(chosen.join(", ")))).collect();
                if let Some(fields) = input.as_object_mut() {
                    fields.insert("answers".into(), Value::Object(joined));
                }
                json!({"behavior": "allow", "updatedInput": input})
            }
            Answer::Allow => json!({"behavior": "allow", "updatedInput": input}),
            Answer::Change(input) => json!({"behavior": "allow", "updatedInput": input}),
            Answer::Deny { message } => json!({"behavior": "deny", "message": message}),
        };
        Some(
            json!({"type": "control_response", "response": {"subtype": "success", "request_id": request, "response": response}})
                .to_string(),
        )
    }

    fn system(&mut self, event: &Value) -> Vec<AgentEvent> {
        match event["subtype"].as_str() {
            Some("init") => {
                let mut out = Vec::new();
                if let Some(session) = event["session_id"].as_str()
                    && self.session.as_deref() != Some(session)
                {
                    self.session = Some(session.to_string());
                    out.push(AgentEvent::SessionStarted { session: session.to_string() });
                }
                if let Some(model) = event["model"].as_str() {
                    self.model = Some(model.to_string());
                }
                self.begun = true;
                out.push(AgentEvent::TurnStarted);
                out
            }
            Some("background_tasks_changed") => {
                let Some(listed) = event["tasks"].as_array() else { return Vec::new() };
                let mut tasks = Vec::new();
                for task in listed {
                    let Some(id) = task["task_id"].as_str() else { continue };
                    // What was learnt of it before stays.
                    let known = self.tasks.iter().find(|known| known.id == id);
                    tasks.push(AgentTask {
                        id: id.to_string(),
                        subagent: task["task_type"].as_str().is_none_or(|kind| kind == "local_agent"),
                        agent: text_of(&task["subagent_type"]),
                        description: task_description(task),
                        key: known.and_then(|known| known.key.clone()),
                        last_tool: known.map(|known| known.last_tool.clone()).unwrap_or_default(),
                    });
                }
                self.tasks = tasks;
                vec![AgentEvent::Tasks { tasks: self.tasks.clone() }]
            }
            Some("task_started" | "task_progress") => {
                let Some(task) = event["task_id"].as_str().and_then(|id| self.tasks.iter_mut().find(|task| task.id == id))
                else {
                    return Vec::new();
                };
                let before = task.clone();
                if let Some(key) = event["tool_use_id"].as_str() {
                    task.key = Some(key.to_string());
                }
                if let Some(tool) = event["last_tool_name"].as_str() {
                    task.last_tool = tool.to_string();
                }
                if *task == before {
                    return Vec::new();
                }
                vec![AgentEvent::Tasks { tasks: self.tasks.clone() }]
            }
            // Compacting the conversation: it begins, and fails or ends at
            // a boundary saying how much is left.
            Some("status") => match (event["status"].as_str(), event["compact_result"].as_str()) {
                (Some("compacting"), _) if self.compacting.is_none() => {
                    self.compactions += 1;
                    let key = format!("compact:{}", self.compactions);
                    self.compacting = Some(key.clone());
                    let body = ItemBody::Notice { text: "Compacting the conversation…".into(), working: true };
                    vec![AgentEvent::ItemStarted { key, parent: None, body }]
                }
                (_, Some("failed")) => vec![self.compacted("Couldn't compact the conversation.".into())],
                _ => Vec::new(),
            },
            Some("compact_boundary") => {
                let metadata = &event["compact_metadata"];
                let (Some(before), Some(after)) = (metadata["pre_tokens"].as_u64(), metadata["post_tokens"].as_u64()) else {
                    return vec![self.compacted("Compacted the conversation.".into())];
                };
                let text = match metadata["trigger"].as_str() {
                    Some("auto") => "The context was full, so the conversation was compacted",
                    _ => "Compacted the conversation",
                };
                let mut out = vec![self.compacted(format!("{text}: {} → {} tokens.", tokens(before), tokens(after)))];
                // What is left is the context now, until a message says more.
                if let Some(model) = self.last_use.take().map(|(_, model)| model).or_else(|| self.model.clone()) {
                    if let Some(window) = self.windows.get(&model) {
                        out.push(AgentEvent::Context { used: after, window: *window });
                    }
                    self.last_use = Some((after, model));
                }
                out
            }
            _ => Vec::new(),
        }
    }

    /// The notice of a compaction says how it ended: the one under way, or
    /// one of its own if Claude Code began it unannounced.
    fn compacted(&mut self, text: String) -> AgentEvent {
        let body = ItemBody::notice(text);
        match self.compacting.take() {
            Some(key) => AgentEvent::ItemUpdated { key, body },
            None => {
                self.compactions += 1;
                AgentEvent::ItemStarted { key: format!("compact:{}", self.compactions), parent: None, body }
            }
        }
    }

    /// The live preview of a message: a block begins, text arrives.
    fn stream(&mut self, event: &Value, parent: Option<String>) -> Vec<AgentEvent> {
        let inner = &event["event"];
        let (Some(message), Some(index)) = (event["api_message_id"].as_str(), inner["index"].as_u64()) else {
            return Vec::new();
        };
        let key = format!("{message}:{index}");
        match inner["type"].as_str() {
            Some("content_block_start") => {
                let block = &inner["content_block"];
                let (body, reasoning) = match block["type"].as_str() {
                    Some("text") => (ItemBody::AssistantMessage { text: text_of(&block["text"]), streaming: true }, false),
                    Some("thinking") => (ItemBody::Reasoning { text: text_of(&block["thinking"]), streaming: true }, true),
                    _ => return Vec::new(),
                };
                self.streaming.push(Streaming { key: key.clone(), message: message.to_string(), reasoning });
                vec![AgentEvent::ItemStarted { key, parent, body }]
            }
            Some("content_block_delta") => {
                let delta = &inner["delta"];
                let text = match delta["type"].as_str() {
                    Some("text_delta") => delta["text"].as_str(),
                    Some("thinking_delta") => delta["thinking"].as_str(),
                    _ => None,
                };
                match text {
                    Some(text) if !text.is_empty() && self.streaming.iter().any(|s| s.key == key) => {
                        vec![AgentEvent::TextDelta { key, delta: text.to_string() }]
                    }
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        }
    }

    /// A finished block: the last word on what streamed, or a tool call.
    fn assistant(&mut self, event: &Value, parent: Option<String>) -> Vec<AgentEvent> {
        let message = &event["message"];
        let Some(blocks) = message["content"].as_array() else { return Vec::new() };
        let id = message["id"].as_str().unwrap_or("");
        let mut out = Vec::new();
        out.extend(self.context_of(message, parent.is_some()));
        for block in blocks {
            match block["type"].as_str() {
                Some("text") => {
                    let body = ItemBody::AssistantMessage { text: text_of(&block["text"]), streaming: false };
                    out.push(self.finish_block(id, false, body, parent.clone()));
                }
                Some("thinking") => {
                    let body = ItemBody::Reasoning { text: text_of(&block["thinking"]), streaming: false };
                    out.push(self.finish_block(id, true, body, parent.clone()));
                }
                Some("tool_use") => {
                    let (Some(call), Some(name)) = (block["id"].as_str(), block["name"].as_str()) else { continue };
                    if let Some(parent) = &parent {
                        self.parents.insert(call.to_string(), parent.clone());
                    }
                    if name == ASK_TOOL {
                        self.asks.insert(call.to_string());
                        continue;
                    }
                    let (tool, title) = describe_tool(name, &block["input"]);
                    let body = ItemBody::ToolCall {
                        tool,
                        title,
                        input: cut(serde_json::to_string_pretty(&block["input"]).unwrap_or_default(), MAX_OUTPUT_BYTES),
                        output: String::new(),
                        status: ToolStatus::Running,
                        added: None,
                        removed: None,
                    };
                    self.tools.insert(call.to_string(), body.clone());
                    if name.strip_prefix(TOOL_PREFIX) == Some("Screenshot") {
                        self.shots.insert(call.to_string());
                    }
                    if let Some(change) = kapelle_change(name, &block["input"]) {
                        self.changes.insert(call.to_string(), change);
                    }
                    out.push(AgentEvent::ItemStarted { key: call.to_string(), parent: parent.clone(), body });
                }
                _ => {}
            }
        }
        out
    }

    /// How full the context is after a top-level message, once the model's
    /// window is known. A subagent's messages fill its own context, and a
    /// local command's answer (`<synthetic>`, all zeros) none.
    fn context_of(&mut self, message: &Value, subagent: bool) -> Option<AgentEvent> {
        let model = message["model"].as_str()?;
        let usage = &message["usage"];
        if subagent || model == "<synthetic>" || !usage.is_object() {
            return None;
        }
        let used = ["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens", "output_tokens"]
            .iter()
            .filter_map(|field| usage[*field].as_u64())
            .sum::<u64>();
        if used == 0 {
            return None;
        }
        self.last_use = Some((used, model.to_string()));
        let window = *self.windows.get(model)?;
        Some(AgentEvent::Context { used, window })
    }

    /// `body` replaces the oldest block of its kind still streaming for
    /// this message, or is an item of its own if none was streamed.
    fn finish_block(&mut self, message: &str, reasoning: bool, body: ItemBody, parent: Option<String>) -> AgentEvent {
        match self.streaming.iter().position(|s| s.message == message && s.reasoning == reasoning) {
            Some(at) => AgentEvent::ItemUpdated { key: self.streaming.remove(at).key, body },
            None => {
                self.unstreamed += 1;
                AgentEvent::ItemStarted { key: format!("{message}:whole{}", self.unstreamed), parent, body }
            }
        }
    }

    /// Tool results come back as user messages.
    fn user(&mut self, event: &Value) -> Vec<AgentEvent> {
        let Some(blocks) = event["message"]["content"].as_array() else { return Vec::new() };
        let mut out = Vec::new();
        for block in blocks {
            if block["type"].as_str() != Some("tool_result") {
                continue;
            }
            let Some(call) = block["tool_use_id"].as_str() else { continue };
            self.parents.remove(call);
            if self.asks.remove(call) {
                continue;
            }
            let Some(ItemBody::ToolCall { tool, title, input, .. }) = self.tools.remove(call) else { continue };
            let change = self.changes.remove(call);
            let failed = block["is_error"].as_bool() == Some(true);
            let output = result_text(&block["content"]);
            // A Screenshot that kept its picture opens it.
            let (tool, title) = match (self.shots.remove(call), crate::machine::tools::screenshot::kept_shot(&output)) {
                (true, Some(path)) => (ToolKind::FileRead, path),
                _ => (tool, title),
            };
            let (added, removed) = match (changed_lines(&event["tool_use_result"]), change) {
                (Some((added, removed)), _) if tool == ToolKind::FileChange => (Some(added), Some(removed)),
                (_, Some(change)) if !failed => change.counts(&output),
                _ => (None, None),
            };
            // Changed by the user before it landed: what landed, not what the agent asked for.
            let result = &event["tool_use_result"];
            let input = match crate::edits::landed(&result["structuredPatch"]).filter(|_| result["userModified"].as_bool() == Some(true)) {
                Some(landed) => cut(json!({"file_path": result["filePath"], "landed": landed}).to_string(), MAX_OUTPUT_BYTES),
                None => input,
            };
            let body = ItemBody::ToolCall {
                tool,
                title,
                input,
                output: cut(output, MAX_OUTPUT_BYTES),
                status: if failed { ToolStatus::Failed } else { ToolStatus::Done },
                added,
                removed,
            };
            out.push(AgentEvent::ItemUpdated { key: call.to_string(), body });
        }
        out
    }

    /// Claude Code asks us something: a question for the user, or whether
    /// a tool may run.
    fn request(&mut self, event: &Value) -> Vec<AgentEvent> {
        let request = &event["request"];
        let (Some("can_use_tool"), Some(id), Some(name)) =
            (request["subtype"].as_str(), event["request_id"].as_str(), request["tool_name"].as_str())
        else {
            return Vec::new();
        };
        let input = &request["input"];
        self.requests.insert(id.to_string(), input.clone());
        let key = format!("req:{id}");
        // A subagent's request names the tool use it is for, which hangs under the subagent's call.
        let parent = request["tool_use_id"].as_str().and_then(|call| self.parents.get(call)).cloned();
        if name == ASK_TOOL {
            let body = ItemBody::Question {
                request: id.to_string(),
                questions: input["questions"].as_array().map(|all| all.iter().map(question).collect()).unwrap_or_default(),
                state: RequestState::Pending,
                answers: Default::default(),
            };
            return vec![AgentEvent::ItemStarted { key, parent, body }];
        }
        let body = ItemBody::Approval {
            request: id.to_string(),
            tool: name.to_string(),
            summary: approval_summary(name, input),
            state: ApprovalState::Pending,
            edit: None,
        };
        // What bypassPermissions asks too (tried live): the user's own rules to ask, and sensitive
        // commands, though not edits of sensitive files. A rule of the flags' is `ask_line`'s.
        let guarded = match request["decision_reason_type"].as_str() {
            Some("safetyCheck") => !crate::edits::is_edit(name),
            Some("rule") => request["decision_reason_rule_source"].as_str() != Some("flagSettings"),
            _ => false,
        } || request["requires_user_interaction"].as_bool() == Some(true);
        let call = request["tool_use_id"].as_str().map(str::to_string);
        vec![AgentEvent::ApprovalAsked { key, parent, body, input: input.clone(), call, guarded }]
    }

    /// The end of a turn.
    fn result(&mut self, event: &Value) -> Vec<AgentEvent> {
        let interrupted = std::mem::take(&mut self.interrupted);
        self.streaming.clear();
        let mut out = Vec::new();
        if self.compacting.is_some() {
            out.push(self.compacted("Compacting didn't finish.".into()));
        }
        if let Some(models) = event["modelUsage"].as_object() {
            for (model, usage) in models {
                if let Some(window) = usage["contextWindow"].as_u64().filter(|window| *window > 0) {
                    self.windows.insert(model.clone(), window);
                }
            }
            if let Some((used, model)) = &self.last_use
                && let Some(window) = self.windows.get(model)
            {
                out.push(AgentEvent::Context { used: *used, window: *window });
            }
        }
        out.push(self.outcome(event, interrupted));
        out
    }

    fn outcome(&self, event: &Value, interrupted: bool) -> AgentEvent {
        if event["is_error"].as_bool() != Some(true) {
            return AgentEvent::TurnFinished { outcome: TurnOutcome::Completed };
        }
        if interrupted {
            return AgentEvent::TurnFinished { outcome: TurnOutcome::Stopped };
        }
        if self.resumed && !self.begun && event["num_turns"].as_u64() == Some(0) {
            return AgentEvent::SessionMissing;
        }
        let text = [event["result"].as_str(), event["errors"][0].as_str(), event["subtype"].as_str()]
            .into_iter()
            .flatten()
            .find(|text| !text.is_empty())
            .unwrap_or("The turn failed.");
        AgentEvent::TurnFinished { outcome: TurnOutcome::Failed(text.to_string()) }
    }
}

/// A count of tokens, short: "950", "27.4k", "158k".
fn tokens(count: u64) -> String {
    let tenths = (count + 50) / 100;
    match count {
        ..1_000 => count.to_string(),
        _ if tenths >= 1_000 => format!("{}k", (count + 500) / 1_000),
        _ if tenths.is_multiple_of(10) => format!("{}k", tenths / 10),
        _ => format!("{}.{}k", tenths / 10, tenths % 10),
    }
}

fn text_of(value: &Value) -> String {
    value.as_str().unwrap_or("").to_string()
}

/// What a background task is said to be doing: its description, or for a
/// command the command.
fn task_description(task: &Value) -> String {
    [&task["description"], &task["command"]]
        .into_iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .find(|text| !text.is_empty())
        .map(|text| text.lines().next().unwrap_or(text).to_string())
        .unwrap_or_default()
}

/// The commands from the reply to `initialize`.
pub fn commands_from_initialize(event: &Value) -> Option<Vec<SlashCommand>> {
    let listed = event["response"]["response"]["commands"].as_array()?;
    Some(
        listed
            .iter()
            .filter_map(|command| {
                let name = command["name"].as_str()?.trim_start_matches('/');
                (!name.is_empty()).then(|| SlashCommand {
                    name: name.to_string(),
                    description: text_of(&command["description"]),
                    argument_hint: text_of(&command["argumentHint"]),
                })
            })
            .collect(),
    )
}

fn question(value: &Value) -> Question {
    Question {
        question: text_of(&value["question"]),
        header: text_of(&value["header"]),
        options: value["options"]
            .as_array()
            .map(|options| {
                options
                    .iter()
                    .map(|o| QuestionOption { label: text_of(&o["label"]), description: text_of(&o["description"]) })
                    .collect()
            })
            .unwrap_or_default(),
        multi_select: value["multiSelect"].as_bool() == Some(true),
    }
}

/// A tool result's text: a string, or text parts to join.
fn result_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts.iter().filter_map(|part| part["text"].as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

/// Lines added and removed, from what Claude Code says of a file change:
/// its patch, or for a new file the lines written.
fn changed_lines(result: &Value) -> Option<(u32, u32)> {
    let hunks = result["structuredPatch"].as_array()?;
    if hunks.is_empty() {
        return match (result["type"].as_str(), result["content"].as_str()) {
            (Some("create"), Some(content)) => Some((content.lines().count() as u32, 0)),
            _ => None,
        };
    }
    let (mut added, mut removed) = (0, 0);
    for line in hunks.iter().filter_map(|hunk| hunk["lines"].as_array()).flatten().filter_map(Value::as_str) {
        match line.as_bytes().first() {
            Some(b'+') => added += 1,
            Some(b'-') => removed += 1,
            _ => {}
        }
    }
    Some((added, removed))
}

/// For a call of a `kapelle` tool that changes a file, what it changes.
fn kapelle_change(name: &str, input: &Value) -> Option<Change> {
    Change::of(name.strip_prefix(TOOL_PREFIX)?, input)
}

const INITIALIZE_ID: &str = "kapelle-initialize";

/// The first line Claude Code is sent; its reply lists the models.
pub fn initialize_line() -> String {
    json!({"type": "control_request", "request_id": INITIALIZE_ID, "request": {"subtype": "initialize"}}).to_string()
}

/// The user's message, its images after the text as Claude takes them.
pub fn user_line(text: &str, images: &[PastedImage]) -> String {
    let mut content = vec![json!({"type": "text", "text": text})];
    content.extend(images.iter().map(|image| {
        json!({"type": "image", "source": {"type": "base64", "media_type": image.media_type, "data": image.data}})
    }));
    json!({"type": "user", "message": {"role": "user", "content": content}}).to_string()
}

/// What the names of requests for another permission mode begin with.
const MODE_ID: &str = "kapelle-review-";

/// Asks for another permission mode, from the agent's next tool call on.
pub fn mode_line(mode: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = format!("{MODE_ID}{}", NEXT.fetch_add(1, Ordering::Relaxed));
    json!({"type": "control_request", "request_id": id, "request": {"subtype": "set_permission_mode", "mode": mode}}).to_string()
}

/// Has Claude Code ask before every edit, or no more: a mode alone lets those by that the user's
/// own settings allow, and a rule to ask goes before one to allow. The rest of what the session
/// was given with `--settings` stays (tried live).
pub fn ask_line(on: bool) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = format!("kapelle-ask-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let ask = if on { crate::edits::EDITS.to_vec() } else { Vec::new() };
    json!({"type": "control_request", "request_id": id, "request": {"subtype": "apply_flag_settings", "settings": {"permissions": {"ask": ask}}}}).to_string()
}

pub fn interrupt_line() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = format!("kapelle-interrupt-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    json!({"type": "control_request", "request_id": id, "request": {"subtype": "interrupt"}}).to_string()
}

/// What kind of call this is and what to show for it. The `kapelle` tools
/// that run on another machine show as Claude Code's own; a task handed to
/// another agent as a subagent, by its title.
pub fn describe_tool(name: &str, input: &Value) -> (ToolKind, String) {
    let field = |key: &str| input[key].as_str().unwrap_or("");
    let ours = name.strip_prefix(TOOL_PREFIX);
    if let Some(tool) = ours.filter(|tool| is_pc_tool(tool)) {
        return machine::row(tool, input);
    }
    let (kind, title) = match ours.unwrap_or(name) {
        "Bash" => (ToolKind::Command, field("command").lines().next().unwrap_or("")),
        "Read" => (ToolKind::FileRead, field("file_path")),
        "Edit" | "Write" => (ToolKind::FileChange, field("file_path")),
        "NotebookEdit" => (ToolKind::FileChange, field("notebook_path")),
        "Grep" | "Glob" => (ToolKind::Search, field("pattern")),
        "WebFetch" => (ToolKind::Web, field("url")),
        "WebSearch" => (ToolKind::Web, field("query")),
        "Agent" | "Task" => (ToolKind::Subagent, field("description")),
        "delegate_task" if ours.is_some() => (ToolKind::Subagent, field("title")),
        tool if ours.is_some() && is_task_tool(tool) => (ToolKind::Other, tool),
        _ => (ToolKind::Other, ""),
    };
    let title = title.trim();
    (kind, if title.is_empty() { name.to_string() } else { title.to_string() })
}

/// The account and the models from the reply to `initialize`.
pub fn providers_from_initialize(line: &str) -> Option<(String, Vec<ModelInfo>)> {
    let event: Value = serde_json::from_str(line).ok()?;
    if event["type"].as_str() != Some("control_response") {
        return None;
    }
    let body = &event["response"]["response"];
    let models = body["models"]
        .as_array()?
        .iter()
        .filter_map(|model| {
            let efforts: Vec<String> = model["supportedEffortLevels"]
                .as_array()
                .map(|levels| levels.iter().filter_map(Value::as_str).map(String::from).collect())
                .unwrap_or_default();
            let options = if model["supportsEffort"].as_bool() == Some(true) && !efforts.is_empty() {
                let default = efforts.iter().find(|level| *level == "high").or(efforts.first()).cloned();
                vec![ModelOption { id: "effort".into(), name: "Effort".into(), values: efforts, default }]
            } else {
                Vec::new()
            };
            let id = model["value"].as_str()?.to_string();
            Some(ModelInfo {
                name: model["displayName"].as_str().unwrap_or(&id).to_string(),
                description: text_of(&model["description"]),
                id,
                options,
            })
        })
        .collect();
    Some((text_of(&body["account"]["email"]), models))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{RequestState, ToolStatus};

    fn lines(fixture: &str) -> Vec<String> {
        let path = format!("{}/tests/fixtures/claude/{fixture}.ndjson", env!("CARGO_MANIFEST_DIR"));
        std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{path}: {err}")).lines().map(String::from).collect()
    }

    fn feed_all(translator: &mut Translator, fixture: &str) -> Vec<AgentEvent> {
        lines(fixture).iter().flat_map(|line| translator.feed(line)).collect()
    }

    fn events(fixture: &str) -> Vec<AgentEvent> {
        feed_all(&mut Translator::new(false), fixture)
    }

    fn events_resumed(fixture: &str) -> Vec<AgentEvent> {
        feed_all(&mut Translator::new(true), fixture)
    }

    fn count(events: &[AgentEvent], wanted: impl Fn(&AgentEvent) -> bool) -> usize {
        events.iter().filter(|e| wanted(e)).count()
    }

    /// Every item as started: key, parent, body.
    fn started(events: &[AgentEvent]) -> impl Iterator<Item = (&str, Option<&str>, &ItemBody)> {
        events.iter().filter_map(|e| match e {
            AgentEvent::ItemStarted { key, parent, body } => Some((key.as_str(), parent.as_deref(), body)),
            AgentEvent::ApprovalAsked { key, parent, body, .. } => Some((key.as_str(), parent.as_deref(), body)),
            _ => None,
        })
    }

    /// Every item's body as last heard of, in the order the items started.
    fn finals(events: &[AgentEvent]) -> Vec<ItemBody> {
        let mut order: Vec<&str> = Vec::new();
        let mut bodies: HashMap<&str, &ItemBody> = HashMap::new();
        for event in events {
            match event {
                AgentEvent::ItemStarted { key, body, .. } | AgentEvent::ApprovalAsked { key, body, .. } => {
                    assert!(!bodies.contains_key(key.as_str()), "{key} started twice");
                    order.push(key);
                    bodies.insert(key, body);
                }
                AgentEvent::ItemUpdated { key, body } => {
                    assert!(bodies.contains_key(key.as_str()), "{key} updated before it started");
                    bodies.insert(key, body);
                }
                _ => {}
            }
        }
        order.iter().map(|key| bodies[key].clone()).collect()
    }

    fn final_texts(events: &[AgentEvent]) -> Vec<String> {
        finals(events)
            .into_iter()
            .filter_map(|body| match body {
                ItemBody::AssistantMessage { text, streaming: false } => Some(text),
                _ => None,
            })
            .collect()
    }

    fn tool_calls(events: &[AgentEvent]) -> Vec<(ToolKind, String, ToolStatus, Option<u32>, Option<u32>)> {
        finals(events)
            .into_iter()
            .filter_map(|body| match body {
                ItemBody::ToolCall { tool, title, status, added, removed, .. } => Some((tool, title, status, added, removed)),
                _ => None,
            })
            .collect()
    }

    fn outcomes(events: &[AgentEvent]) -> Vec<TurnOutcome> {
        events
            .iter()
            .filter_map(|e| match e {
                AgentEvent::TurnFinished { outcome } => Some(outcome.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_plain_turn() {
        let e = events("turns");
        assert_eq!(count(&e, |e| matches!(e, AgentEvent::SessionStarted { .. })), 1);
        assert_eq!(count(&e, |e| matches!(e, AgentEvent::TurnStarted)), 2);
        assert_eq!(final_texts(&e), ["one", "two"]);
        assert_eq!(outcomes(&e), [TurnOutcome::Completed, TurnOutcome::Completed]);
        // What streamed in is what the message ended as.
        let mut streamed: HashMap<&str, String> = HashMap::new();
        for event in &e {
            match event {
                AgentEvent::ItemStarted { key, body: ItemBody::AssistantMessage { text, streaming: true }, .. } => {
                    streamed.insert(key, text.clone());
                }
                AgentEvent::TextDelta { key, delta } => {
                    streamed.get_mut(key.as_str()).unwrap_or_else(|| panic!("a delta for {key} before it started")).push_str(delta)
                }
                AgentEvent::ItemUpdated { key, body: ItemBody::AssistantMessage { text, .. } } => {
                    assert_eq!(&streamed[key.as_str()], text);
                }
                _ => {}
            }
        }
        assert_eq!(streamed.len(), 2);
    }

    #[test]
    fn how_full_the_context_is() {
        let e = events("turns");
        let reports: Vec<(u64, u64)> = e
            .iter()
            .filter_map(|e| match e {
                AgentEvent::Context { used, window } => Some((*used, *window)),
                _ => None,
            })
            .collect();
        // The window is first known at the end of the first turn; from then
        // on every top-level message says how full it is.
        assert!(reports.len() >= 2, "{reports:?}");
        assert!(reports.iter().all(|(used, window)| *window == 1_000_000 && *used > 40_000 && used < window));
        // A local command's answer says nothing of it.
        let mut t = Translator::new(false);
        let synthetic = json!({"type": "assistant", "message": {"id": "s1", "model": "<synthetic>",
            "content": [{"type": "text", "text": "## Context Usage"}],
            "usage": {"input_tokens": 0, "output_tokens": 0, "cache_read_input_tokens": 0}}});
        assert!(!t.feed(&synthetic.to_string()).iter().any(|e| matches!(e, AgentEvent::Context { .. })));
        // Nor does a subagent's message.
        let mut t = Translator::new(false);
        t.windows.insert("m".into(), 100);
        let message = |parent: Value| json!({"type": "assistant", "parent_tool_use_id": parent, "message": {"id": "a",
            "model": "m", "content": [], "usage": {"input_tokens": 5, "output_tokens": 2}}});
        assert!(t.feed(&message(json!("toolu_1")).to_string()).is_empty());
        assert_eq!(t.feed(&message(Value::Null).to_string()), [AgentEvent::Context { used: 7, window: 100 }]);
    }

    fn notices(events: &[AgentEvent]) -> Vec<(String, bool)> {
        finals(events)
            .into_iter()
            .filter_map(|body| match body {
                ItemBody::Notice { text, working } => Some((text, working)),
                _ => None,
            })
            .collect()
    }

    fn contexts(events: &[AgentEvent]) -> Vec<u64> {
        events
            .iter()
            .filter_map(|e| match e {
                AgentEvent::Context { used, .. } => Some(*used),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_compactions_own_words_are_not_shown() {
        let e = events("compact");
        // Nothing of Claude Code's own (the summary, "Compacted") is shown: only the two
        // answers, and the compaction's turn ends as any other.
        assert_eq!(final_texts(&e).len(), 2);
        assert_eq!(outcomes(&e), vec![TurnOutcome::Completed; 3]);
    }

    #[test]
    fn a_compaction_that_fails_says_so() {
        let e = events("compact-failed");
        assert_eq!(notices(&e), [("Couldn't compact the conversation.".to_string(), false)]);
        // Claude Code says why.
        assert_eq!(final_texts(&e), ["Not enough messages to compact."]);
        assert!(contexts(&e).is_empty());
    }

    #[test]
    fn a_compaction_cut_short_is_not_left_running() {
        let mut t = Translator::new(false);
        let mut e = t.feed(&json!({"type": "system", "subtype": "status", "status": "compacting"}).to_string());
        e.extend(t.feed(&json!({"type": "result", "subtype": "error_during_execution", "is_error": true}).to_string()));
        assert_eq!(notices(&e), [("Compacting didn't finish.".to_string(), false)]);
    }

    #[test]
    fn a_compaction_claude_code_starts_itself() {
        let mut t = Translator::new(false);
        t.windows.insert("m".into(), 200_000);
        let message = json!({"type": "assistant", "message": {"id": "a", "model": "m", "content": [],
            "usage": {"input_tokens": 190_000, "output_tokens": 500}}});
        let mut e = t.feed(&message.to_string());
        // No word of it beginning: the boundary is all there is.
        e.extend(t.feed(&json!({"type": "system", "subtype": "compact_boundary",
            "compact_metadata": {"trigger": "auto", "pre_tokens": 190_500, "post_tokens": 30_250}}).to_string()));
        assert_eq!(notices(&e), [("The context was full, so the conversation was compacted: 191k → 30.3k tokens.".to_string(), false)]);
        assert_eq!(contexts(&e), [190_500, 30_250]);
    }

    #[test]
    fn token_counts_are_short() {
        assert_eq!(tokens(950), "950");
        assert_eq!(tokens(8_000), "8k");
        assert_eq!(tokens(27_403), "27.4k");
        assert_eq!(tokens(99_960), "100k");
        assert_eq!(tokens(158_400), "158k");
    }

    #[test]
    fn commands_come_with_the_reply_to_initialize() {
        let e = events("turns");
        let commands = e
            .iter()
            .find_map(|e| match e {
                AgentEvent::Commands { commands } => Some(commands),
                _ => None,
            })
            .expect("the commands");
        assert!(!commands.is_empty());
        assert!(commands.iter().all(|c| !c.name.is_empty() && !c.name.starts_with('/')));
        let reply = json!({"type": "control_response", "response": {"response": {"commands": [
            {"name": "compact", "description": "Free up context", "argumentHint": "<instructions>"},
            {"name": "", "description": "nameless"}, {"description": "no name"}]}}});
        assert_eq!(
            commands_from_initialize(&reply).unwrap(),
            [SlashCommand { name: "compact".into(), description: "Free up context".into(), argument_hint: "<instructions>".into() }]
        );
    }

    #[test]
    fn tool_calls_and_their_results() {
        let tools = tool_calls(&events("tools"));
        assert_eq!(tools.len(), 5, "{tools:?}");
        assert_eq!(tools[0].0, ToolKind::FileChange);
        assert!(tools[0].1.ends_with("a.txt"), "{tools:?}");
        // A new file of three lines.
        assert_eq!((tools[0].3, tools[0].4), (Some(3), Some(0)));
        assert_eq!((tools[1].0, tools[1].2), (ToolKind::FileRead, ToolStatus::Done));
        // Edit: beta became BETA.
        assert_eq!((tools[2].0, tools[2].3, tools[2].4), (ToolKind::FileChange, Some(1), Some(1)));
        assert_eq!((tools[3].0, tools[3].2), (ToolKind::Command, ToolStatus::Done));
        assert!(tools[3].1.starts_with("grep"), "{tools:?}");
        // `false`.
        assert_eq!(tools[4].2, ToolStatus::Failed);
        let outputs: Vec<String> = finals(&events("tools"))
            .into_iter()
            .filter_map(|b| match b {
                ItemBody::ToolCall { output, .. } => Some(output),
                _ => None,
            })
            .collect();
        assert_eq!(outputs[3], "BETA");
        assert_eq!(outputs[4], "Exit code 1");
    }

    #[test]
    fn a_subagent_nests_and_runs_in_the_background() {
        let e = events("subagent");
        let agent = started(&e)
            .find(|(_, _, b)| matches!(b, ItemBody::ToolCall { tool: ToolKind::Subagent, .. }))
            .expect("the Agent call");
        assert_eq!(agent.1, None);
        assert!(matches!(agent.2, ItemBody::ToolCall { title, .. } if title == "Run echo from subagent"));
        assert!(started(&e).any(|(_, parent, b)| parent == Some(agent.0)
            && matches!(b, ItemBody::ToolCall { tool: ToolKind::Command, title, .. } if title == "echo from-subagent")));
        // Its own answer is its child too.
        assert!(started(&e).any(|(_, parent, b)| parent == Some(agent.0)
            && matches!(b, ItemBody::AssistantMessage { text, .. } if text == "from-subagent")));
        let tasks: Vec<&Vec<AgentTask>> = e
            .iter()
            .filter_map(|e| match e {
                AgentEvent::Tasks { tasks } => Some(tasks),
                _ => None,
            })
            .collect();
        // Listed, tied to its Agent call, its last tool learnt, then gone.
        assert_eq!(tasks.len(), 4, "{tasks:?}");
        let first = &tasks[0][0];
        assert_eq!((first.subagent, first.agent.as_str(), first.description.as_str()), (true, "general-purpose", "Run echo from subagent"));
        assert_eq!(tasks[1][0].key.as_deref(), Some(agent.0));
        assert_eq!(tasks[2][0].last_tool, "Bash");
        assert!(tasks[3].is_empty());
        // The second turn is one Claude Code started itself.
        assert_eq!(count(&e, |e| matches!(e, AgentEvent::TurnStarted)), 2);
        assert_eq!(outcomes(&e), [TurnOutcome::Completed, TurnOutcome::Completed]);
        // The Agent call's own result is a list of text parts.
        assert!(finals(&e).iter().any(|b| matches!(b, ItemBody::ToolCall { tool: ToolKind::Subagent, status: ToolStatus::Done, output, .. } if output.starts_with("Async agent launched"))));
    }

    #[test]
    fn reasoning_with_no_text() {
        let e = events("thinking");
        assert!(started(&e).any(|(_, _, b)| matches!(b, ItemBody::Reasoning { streaming: true, .. })));
        assert!(finals(&e).iter().any(|b| matches!(b, ItemBody::Reasoning { streaming: false, .. })));
        assert!(!e.iter().any(|e| matches!(e, AgentEvent::TextDelta { delta, .. } if delta.is_empty())));
        assert_eq!(final_texts(&e), ["0.05"]);
    }

    #[test]
    fn a_question_and_its_answers() {
        let mut t = Translator::new(false);
        let e = feed_all(&mut t, "question-multi");
        // The question is the request; the AskUserQuestion call itself is no tool row.
        assert!(tool_calls(&e).is_empty());
        let (key, _, body) = started(&e).find(|(_, _, b)| matches!(b, ItemBody::Question { .. })).expect("a question");
        let ItemBody::Question { request, questions, state, answers } = body else { unreachable!() };
        assert!(key.starts_with("req:"));
        assert_eq!(*state, RequestState::Pending);
        assert!(answers.is_empty());
        assert!(questions[0].multi_select);
        assert_eq!(questions[0].options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), ["Tea", "Coffee", "Water"]);
        assert!(!questions[0].header.is_empty() && !questions[0].options[0].description.is_empty());
        let answer = Answer::Questions([(questions[0].question.clone(), vec!["Tea".to_string(), "Water".to_string()])].into());
        let line = t.reply(request, &answer).expect("a reply");
        assert!(!line.contains('\n'));
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["type"], "control_response");
        assert_eq!(v["response"]["subtype"], "success");
        assert_eq!(v["response"]["request_id"], request.as_str());
        assert_eq!(v["response"]["response"]["behavior"], "allow");
        assert_eq!(v["response"]["response"]["updatedInput"]["answers"][&questions[0].question], "Tea, Water");
        assert_eq!(v["response"]["response"]["updatedInput"]["questions"][0]["question"], questions[0].question.as_str());
        // Answered once.
        assert!(t.reply(request, &answer).is_none());
        assert!(t.reply("nope", &Answer::Allow).is_none());
    }

    #[test]
    fn an_error_result_without_a_stop_is_a_failure() {
        // The interrupt fixture, the translator not told of a stop.
        let outcomes = outcomes(&events("interrupt"));
        assert!(matches!(&outcomes[0], TurnOutcome::Failed(text) if !text.is_empty()), "{outcomes:?}");
        assert_eq!(outcomes[1], TurnOutcome::Completed);
    }

    #[test]
    fn a_missing_session() {
        assert_eq!(events_resumed("missing"), vec![AgentEvent::SessionMissing]);
        // The same result on a session we didn't resume is a failed turn.
        assert!(matches!(events("missing").as_slice(), [AgentEvent::TurnFinished { outcome: TurnOutcome::Failed(_) }]));
    }

    #[test]
    fn huge_output_is_cut() {
        let mut t = Translator::new(false);
        let call = json!({"type": "assistant", "message": {"id": "m1", "content": [
            {"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "cat big"}}]}});
        assert_eq!(t.feed(&call.to_string()).len(), 1);
        let result = json!({"type": "user", "message": {"content": [
            {"type": "tool_result", "tool_use_id": "t1", "content": "é".repeat(512 * 1024)}]}});
        let events = t.feed(&result.to_string());
        let [AgentEvent::ItemUpdated { key, body: ItemBody::ToolCall { output, status, .. } }] = events.as_slice() else {
            panic!("{} events", events.len())
        };
        assert_eq!((key.as_str(), *status), ("t1", ToolStatus::Done));
        assert!(output.len() <= MAX_OUTPUT_BYTES + 20, "{}", output.len());
        assert!(output.len() > MAX_OUTPUT_BYTES - 8);
        assert!(output.ends_with("\n… (truncated)"));
    }

    /// A subagent's approval and question hang under its call, found by the tool use they are
    /// for; the thread's own under nothing.
    #[test]
    fn what_asks_in_any_mode_is_guarded() {
        for (tool, more, guarded) in [
            ("Bash", json!({}), false),
            ("Bash", json!({"decision_reason_type": "safetyCheck"}), true),
            // The user's own rule to ask, which Full access keeps too (tried live).
            ("Bash", json!({"decision_reason_type": "rule", "decision_reason_rule_source": "projectSettings"}), true),
            ("Edit", json!({"decision_reason_type": "rule", "decision_reason_rule_source": "userSettings"}), true),
            ("ExitPlanMode", json!({"requires_user_interaction": true}), true),
            // An edit of a sensitive file runs unasked in Full access (tried live).
            ("Edit", json!({"decision_reason_type": "safetyCheck"}), false),
            // Kapelle's own rule, there for the review.
            ("Edit", json!({"decision_reason_type": "rule", "decision_reason_rule_source": "flagSettings"}), false),
            ("Edit", json!({"matched_ask_rule": {"source": "flagSettings", "tool_name": "Edit"}}), false),
        ] {
            let mut request = json!({"subtype": "can_use_tool", "tool_name": tool, "input": {}});
            request.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            let events = Translator::new(false).feed(&json!({"type": "control_request", "request_id": "r1", "request": request}).to_string());
            assert!(matches!(&events[..], [AgentEvent::ApprovalAsked { guarded: said, .. }] if said == &guarded), "{request}: {events:?}");
        }
    }

    #[test]
    fn a_subagents_requests_are_under_its_call() {
        let mut t = Translator::new(false);
        let uses = |parent: Value, id: &str, name: &str| json!({"type": "assistant", "parent_tool_use_id": parent, "message": {"id": format!("m-{id}"),
            "content": [{"type": "tool_use", "id": id, "name": name, "input": {"command": "rm x"}}]}});
        let asks = |request: &str, tool: &str, tool_use: &str| json!({"type": "control_request", "request_id": request,
            "request": {"subtype": "can_use_tool", "tool_name": tool, "input": {"command": "rm x", "questions": []}, "tool_use_id": tool_use}});
        t.feed(&uses(Value::Null, "toolu_task", "Task").to_string());
        t.feed(&uses(json!("toolu_task"), "toolu_bash", "Bash").to_string());
        t.feed(&uses(json!("toolu_task"), "toolu_ask", ASK_TOOL).to_string());
        t.feed(&uses(Value::Null, "toolu_own", "Bash").to_string());
        let parent_of = |events: Vec<AgentEvent>| match events.as_slice() {
            [AgentEvent::ApprovalAsked { parent, .. } | AgentEvent::ItemStarted { parent, .. }] => parent.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(parent_of(t.feed(&asks("r1", "Bash", "toolu_bash").to_string())), Some("toolu_task".into()));
        assert_eq!(parent_of(t.feed(&asks("r2", ASK_TOOL, "toolu_ask").to_string())), Some("toolu_task".into()));
        assert_eq!(parent_of(t.feed(&asks("r3", "Bash", "toolu_own").to_string())), None);
        // A request that names no tool use, as older Claude Codes sent them.
        assert_eq!(parent_of(t.feed(&asks("r4", "Bash", "").to_string().replace(",\"tool_use_id\":\"\"", ""))), None);
    }

    /// A `can_use_tool` request for a tool with this input, as an approval's summary.
    fn approval_for(tool: &str, input: Value) -> String {
        let request = json!({"type": "control_request", "request_id": "r1",
            "request": {"subtype": "can_use_tool", "tool_name": tool, "input": input}});
        match Translator::new(false).feed(&request.to_string()).as_slice() {
            [AgentEvent::ApprovalAsked { body: ItemBody::Approval { summary, .. }, input: given, .. }] => {
                assert_eq!(*given, input);
                summary.clone()
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn an_approval_shows_all_of_what_it_approves() {
        // Every line of a command, not the first.
        assert_eq!(approval_for("Bash", json!({"command": "echo hi\nrm -rf ~", "description": "greet"})), "echo hi\nrm -rf ~");
        // What a file change would write, not only where.
        let edit = approval_for("Edit", json!({"file_path": "/w/a.rs", "old_string": "safe()", "new_string": "danger()"}));
        assert!(edit.contains("/w/a.rs") && edit.contains("safe()") && edit.contains("danger()"), "{edit}");
        // A tool Kapelle doesn't know: its name and what it was given.
        let other = approval_for("mcp__x__send", json!({"to": "someone", "body": "secret"}));
        assert!(other.contains("someone") && other.contains("secret"), "{other}");
        // Long, but not without end.
        let long = approval_for("Bash", json!({"command": "x".repeat(100_000)}));
        assert!(long.len() < 9_000 && long.ends_with("… (truncated)"), "{}", long.len());
    }

    #[test]
    fn a_changed_input_goes_back() {
        let mut t = Translator::new(false);
        t.feed(&json!({"type": "control_request", "request_id": "r1", "request": {"subtype": "can_use_tool", "tool_name": "Edit", "input": {"file_path": "/w/a", "old_string": "a", "new_string": "b"}}}).to_string());
        let changed = json!({"file_path": "/w/a", "old_string": "a", "new_string": "mine"});
        let line: Value = serde_json::from_str(&t.reply("r1", &Answer::Change(changed.clone())).unwrap()).unwrap();
        assert_eq!(line["response"]["response"], json!({"behavior": "allow", "updatedInput": changed}));
    }

    #[test]
    fn what_landed_is_kept_when_the_user_changed_it() {
        let landed = |modified: bool| {
            let mut t = Translator::new(false);
            t.feed(&json!({"type": "assistant", "message": {"id": "m1", "content": [{"type": "tool_use", "id": "t1", "name": "Edit", "input": {"file_path": "/w/a", "old_string": "a", "new_string": "b"}}]}}).to_string());
            let events = t.feed(&json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1", "content": "updated"}]},
                "tool_use_result": {"filePath": "/w/a", "userModified": modified, "structuredPatch": [{"lines": ["-a", "+mine", "+too"]}]}}).to_string());
            let [AgentEvent::ItemUpdated { body: ItemBody::ToolCall { input, added, removed, .. }, .. }] = events.as_slice() else { panic!("{events:?}") };
            assert_eq!((*added, *removed), (Some(2), Some(1)));
            crate::window::change::of_input(input).unwrap().diff
        };
        assert_eq!(landed(false), "-a\n+b");
        assert_eq!(landed(true), "-a\n+mine\n+too");
    }

    #[test]
    fn huge_input_is_cut() {
        let mut t = Translator::new(false);
        let call = json!({"type": "assistant", "message": {"id": "m1", "content": [
            {"type": "tool_use", "id": "t1", "name": "Write", "input": {"file_path": "/w/big.txt", "content": "é".repeat(512 * 1024)}}]}});
        let events = t.feed(&call.to_string());
        let [AgentEvent::ItemStarted { body: ItemBody::ToolCall { input, title, .. }, .. }] = events.as_slice() else {
            panic!("{} events", events.len())
        };
        assert_eq!(title, "/w/big.txt");
        assert!(input.len() <= MAX_OUTPUT_BYTES + 20 && input.ends_with("\n… (truncated)"), "{}", input.len());
    }

    #[test]
    fn rubbish_is_ignored() {
        let mut t = Translator::new(false);
        for line in [
            "",
            "not json",
            "{}",
            "[1,2]",
            r#"{"type":"from_the_future","x":1}"#,
            r#"{"type":"assistant"}"#,
            r#"{"type":"assistant","message":{"content":"text"}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"unknown","content":"x"}]}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"x"}}}"#,
            r#"{"type":"control_request","request":{"subtype":"something_new"}}"#,
            r#"{"type":"system","subtype":"status","status":"requesting"}"#,
        ] {
            assert!(t.feed(line).is_empty(), "{line}");
        }
    }

    #[test]
    fn models_from_initialize() {
        let (account, models) = providers_from_initialize(&lines("initialize")[0]).expect("models");
        assert_eq!(account, "user@example.com");
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["default", "opus", "claude-fable-5-2[1m]", "sonnet", "haiku"]
        );
        assert_eq!(models[4].name, "Haiku");
        assert!(models[4].description.contains("Haiku 5.5"));
        assert_eq!(models[0].options[0].id, "effort");
        assert_eq!(models[0].options[0].values, ["low", "medium", "high", "xhigh", "max"]);
        assert!(providers_from_initialize("{}").is_none());
    }

    #[test]
    fn tool_titles() {
        assert_eq!(describe_tool("Bash", &json!({"command": "ls -la\necho x"})), (ToolKind::Command, "ls -la".into()));
        assert_eq!(describe_tool("Read", &json!({"file_path": "/a/b.rs"})), (ToolKind::FileRead, "/a/b.rs".into()));
        assert_eq!(describe_tool("Write", &json!({"file_path": "/a/c.rs"})), (ToolKind::FileChange, "/a/c.rs".into()));
        assert_eq!(describe_tool("Grep", &json!({"pattern": "fn main"})), (ToolKind::Search, "fn main".into()));
        assert_eq!(describe_tool("WebSearch", &json!({"query": "qt"})), (ToolKind::Web, "qt".into()));
        assert_eq!(describe_tool("Agent", &json!({"description": "Find it"})), (ToolKind::Subagent, "Find it".into()));
        assert_eq!(describe_tool("mcp__x__y", &json!({})), (ToolKind::Other, "mcp__x__y".into()));
        // Nothing to show: the tool's name.
        assert_eq!(describe_tool("Bash", &json!({})), (ToolKind::Command, "Bash".into()));
    }

    #[test]
    fn task_tool_titles() {
        let delegate = describe_tool("mcp__kapelle__delegate_task", &json!({"title": "Count files", "task": "x"}));
        assert_eq!(delegate, (ToolKind::Subagent, "Count files".into()));
        for tool in ["agents", "task_status", "task_wait", "task_cancel"] {
            assert_eq!(describe_tool(&format!("mcp__kapelle__{tool}"), &json!({"tasks": ["a"]})), (ToolKind::Other, tool.into()));
        }
        // Another server's are its own.
        assert_eq!(describe_tool("mcp__other__delegate_task", &json!({"title": "t"})), (ToolKind::Other, "mcp__other__delegate_task".into()));
    }

    /// A `kapelle` tool's call and its result, as Claude Code reports MCP calls: the result's
    /// text alone, no patch.
    fn kapelle_call(tool: &str, input: Value, result: &str, is_error: bool) -> ItemBody {
        let mut translator = Translator::new(false);
        let name = format!("mcp__kapelle__{tool}");
        let call = json!({"type": "assistant", "message": {"id": "m1", "content": [{"type": "tool_use", "id": "t1", "name": name, "input": input}]}});
        let content = json!([{"type": "text", "text": result}]);
        let answer = json!({"type": "user", "tool_use_result": content.clone(),
            "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t1", "content": content, "is_error": is_error}]}});
        translator.feed(&call.to_string());
        match translator.feed(&answer.to_string()).as_slice() {
            [AgentEvent::ItemUpdated { body, .. }] => body.clone(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_screenshot_that_kept_its_picture_opens_it() {
        let said = "The active window of this project's invisible screen. Kept on the PC as `/home/u/.local/share/kapelle/screenshots/1.png`.";
        let ItemBody::ToolCall { tool, title, .. } = kapelle_call("Screenshot", json!({"window": "active"}), said, false) else { panic!() };
        assert_eq!((tool, title.as_str()), (ToolKind::FileRead, "/home/u/.local/share/kapelle/screenshots/1.png"));
        let ItemBody::ToolCall { tool, title, .. } = kapelle_call("Screenshot", json!({"window": "active"}), "Nothing has opened a window yet.", false) else { panic!() };
        assert_eq!((tool, title.as_str()), (ToolKind::Other, "active window"));
        // Only a Screenshot's answer is taken to name its picture.
        let ItemBody::ToolCall { tool, .. } = kapelle_call("Bash", json!({"command": "cat notes"}), said, false) else { panic!() };
        assert_eq!(tool, ToolKind::Command);
    }

    #[test]
    fn mcp_tool_names_map_to_kinds() {
        let ours = |tool: &str, input: Value| describe_tool(&format!("mcp__kapelle__{tool}"), &input);
        assert_eq!(ours("Read", json!({"file_path": "/a/b.rs"})), (ToolKind::FileRead, "/a/b.rs".into()));
        assert_eq!(ours("Edit", json!({"file_path": "/a/c.rs"})), (ToolKind::FileChange, "/a/c.rs".into()));
        assert_eq!(ours("Write", json!({"file_path": "/a/d.rs"})), (ToolKind::FileChange, "/a/d.rs".into()));
        assert_eq!(ours("Glob", json!({"pattern": "**/*.rs"})), (ToolKind::Search, "**/*.rs".into()));
        assert_eq!(ours("Grep", json!({"pattern": "fn main"})), (ToolKind::Search, "fn main".into()));
        assert_eq!(ours("Bash", json!({"command": "cargo build\necho x"})), (ToolKind::Command, "cargo build".into()));
        assert_eq!(ours("JobOutput", json!({"job_id": "j-7"})), (ToolKind::Command, "j-7".into()));
        assert_eq!(ours("JobStop", json!({"job_id": "j-8"})), (ToolKind::Command, "j-8".into()));
        assert_eq!(ours("Jobs", json!({})), (ToolKind::Command, "jobs".into()));
        assert_eq!(ours("Screenshot", json!({})), (ToolKind::Other, "screen".into()));
        assert_eq!(ours("Screenshot", json!({"window": "active"})), (ToolKind::Other, "active window".into()));
        // Another server's tools aren't ours.
        assert_eq!(describe_tool("mcp__other__Read", &json!({"file_path": "/x"})), (ToolKind::Other, "mcp__other__Read".into()));

        let counts = |body: ItemBody| match body {
            ItemBody::ToolCall { tool, added, removed, .. } => (tool, added, removed),
            other => panic!("{other:?}"),
        };
        // The lines an edit changes, from what it replaced.
        let edit = json!({"file_path": "/a/c.rs", "old_string": "a\nb\nc", "new_string": "a\nB\nB2\nc", "replace_all": false});
        let updated = "The file /a/c.rs has been updated successfully.";
        assert_eq!(counts(kapelle_call("Edit", edit.clone(), updated, false)), (ToolKind::FileChange, Some(2), Some(1)));
        let one = json!({"file_path": "/a/c.rs", "old_string": "beta", "new_string": "BETA", "replace_all": false});
        assert_eq!(counts(kapelle_call("Edit", one, updated, false)), (ToolKind::FileChange, Some(1), Some(1)));
        assert_eq!(counts(kapelle_call("Edit", edit, "<tool_use_error>String to replace not found in file.</tool_use_error>", true)), (ToolKind::FileChange, None, None));
        // A new file is all added; a file written over, not known.
        let write = json!({"file_path": "/a/new.txt", "content": "one\ntwo\n"});
        let created = "File created successfully at: /a/new.txt (file state is current in your context — no need to Read it back)";
        assert_eq!(counts(kapelle_call("Write", write.clone(), created, false)), (ToolKind::FileChange, Some(2), Some(0)));
        assert_eq!(counts(kapelle_call("Write", write, "The file /a/new.txt has been updated successfully.", false)), (ToolKind::FileChange, None, None));
        // An approval shows a command as the built-in Bash's does.
        assert_eq!(approval_for("mcp__kapelle__Bash", json!({"command": "cargo build --release"})), "cargo build --release");
    }

    #[test]
    fn our_lines() {
        let v: Value = serde_json::from_str(&initialize_line()).unwrap();
        assert_eq!((v["type"].as_str(), v["request"]["subtype"].as_str()), (Some("control_request"), Some("initialize")));
        let v: Value = serde_json::from_str(&user_line("hi \"there\"\nyou", &[])).unwrap();
        assert_eq!(v["type"], "user");
        assert_eq!(v["message"]["role"], "user");
        assert_eq!(v["message"]["content"], json!([{"type": "text", "text": "hi \"there\"\nyou"}]));
        assert!(!user_line("a\nb", &[]).contains('\n'));
        let png = PastedImage { media_type: "image/png".into(), data: "AAAA".into() };
        let v: Value = serde_json::from_str(&user_line("hi", &[png])).unwrap();
        assert_eq!(
            v["message"]["content"],
            json!([
                {"type": "text", "text": "hi"},
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AAAA"}},
            ])
        );
        let (a, b): (Value, Value) =
            (serde_json::from_str(&interrupt_line()).unwrap(), serde_json::from_str(&interrupt_line()).unwrap());
        assert_eq!(a["request"]["subtype"], "interrupt");
        assert_ne!(a["request_id"], b["request_id"]);
    }
}
