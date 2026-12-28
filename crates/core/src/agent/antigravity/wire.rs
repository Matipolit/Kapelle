//! Antigravity's ACP messages, both ways, as Kapelle's neutral items and events. Pure: the
//! session (`session.rs`) does the talking.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::agent::rpc::RpcError;
use crate::agent::{approval_summary, cut, prompt};
use crate::agent::machine::{self, Change, TOOL_PREFIX};
use crate::agent::{AgentEvent, AgentTask, Answer, MAX_OUTPUT_BYTES, SessionSpec, TurnOutcome};
use crate::mcp::is_pc_tool;
use crate::model::{ApprovalState, ItemBody, ModelInfo, ModelOption, PastedImage, PermissionMode, SlashCommand, ToolKind, ToolStatus};

/// Known effort levels in display order.
const EFFORT_ORDER: &[&str] = &["low", "medium", "high", "xhigh", "max"];

/// The name Kapelle's MCP server is given.
const SERVER: &str = "kapelle";

/// What ACP `mode` config option a permission mode maps to. `FullAccess` uses `"accept-edits"` and
/// auto-approves any remaining permission requests in the session task.
pub fn mode_value(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::FullAccess | PermissionMode::AcceptEdits => "accept-edits",
        PermissionMode::Ask => "default",
    }
}

/// How a session is opened on the ACP server.
pub fn open_method(spec: &SessionSpec) -> &'static str {
    match &spec.resume {
        Some(_) => "session/resume",
        None => "session/new",
    }
}

/// Params for `session/new` or `session/resume`.
pub fn open_params(spec: &SessionSpec) -> Value {
    // The `kapelle` server, started for this session alone: on a resume too, as each session start
    // has a token of its own. Its tools eager: since agy 1.5.26 an MCP server's tools are otherwise
    // lazy, called through agy's own `call_mcp_tool` after `read_file` of their schemas, which the
    // stand-in's hook denies, and which aren't named `mcp_kapelle_<tool>` as the rest here expects.
    let servers = match &spec.bridge {
        Some(bridge) => json!([{
            "name": SERVER, "command": bridge.program.to_string_lossy(), "args": bridge.args, "env": [],
            "_meta": { "antigravity": { "forceAllToolsEager": true } },
        }]),
        None => json!([]),
    };
    let review_dir = spec.review_dir.as_ref().filter(|_| spec.review);
    let mut appended = prompt::appended(spec, false);
    if let Some(dir) = review_dir {
        appended.push_str(&format!("\n\nThe folder `{}` in your workspace is Kapelle's own, for having the user review your edits: nothing of the project is there. Don't look in it.", dir.display()));
    }
    let mut params = json!({
        "cwd": spec.cwd,
        "mcpServers": servers,
        "_meta": { "antigravity": { "systemPrompt": { "append": appended } } },
    });
    // Its hooks are read from every folder of the workspace.
    if let Some(dir) = review_dir {
        params["additionalDirectories"] = json!([dir]);
    }
    if let Some(session) = &spec.resume {
        params["sessionId"] = json!(session);
    }
    params
}

/// Splits a legacy combined model id (e.g. `gemini-4-neon-high` from before ACP) into its base
/// model and effort, when no explicit effort option is set.
pub fn resolve_model_and_effort<'a>(model: &'a str, effort: Option<&'a str>) -> (&'a str, Option<&'a str>) {
    if effort.is_some() {
        return (model, effort);
    }
    for level in EFFORT_ORDER {
        if let Some(base) = model.strip_suffix(&format!("-{level}")) {
            return (base, Some(level));
        }
    }
    (model, None)
}

/// Params for `session/prompt`.
pub fn prompt_params(session: &str, text: &str, images: &[PastedImage]) -> Value {
    let mut prompt = vec![json!({ "type": "text", "text": text })];
    prompt.extend(images.iter().map(|image| json!({ "type": "image", "data": image.data, "mimeType": image.media_type })));
    json!({ "sessionId": session, "prompt": prompt })
}

/// Whether a `session/resume` error means the conversation isn't on disk anymore.
pub fn is_missing(error: &RpcError) -> bool {
    let lower = error.message.to_lowercase();
    lower.contains("failed to read session") || lower.contains("session not found") || lower.contains("no such session")
}

/// Extracts the account tier and models (with grouped effort options) from a `session/new` reply.
pub fn describe_session(reply: &Value) -> (String, Vec<ModelInfo>) {
    let account = reply["_meta"]["antigravity"]["tier"]["name"].as_str().unwrap_or_default().to_string();
    let config_options = reply["configOptions"].as_array();
    let available = reply["models"]["availableModels"].as_array();

    let model_config = config_options.and_then(|opts| opts.iter().find(|opt| opt["id"] == "model"));
    let Some(base_options) = model_config.and_then(|opt| opt["options"].as_array()) else {
        // Fallback if `configOptions` has no `model` list: use `availableModels` directly.
        let models = available
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                let id = entry["modelId"].as_str()?.to_string();
                let name = entry["name"].as_str().unwrap_or(&id).to_string();
                Some(ModelInfo { id, name, description: entry["description"].as_str().unwrap_or_default().to_string(), options: Vec::new() })
            })
            .collect();
        return (account, models);
    };

    let models = base_options
        .iter()
        .filter_map(|entry| {
            let id = entry["value"].as_str()?.to_string();
            let name = entry["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(&id).to_string();
            let description = entry["description"].as_str().unwrap_or_default().to_string();
            let options = effort_option_for(&id, available);
            Some(ModelInfo { id, name, description, options })
        })
        .collect();
    (account, models)
}

/// Finds the supported effort levels for a base model id by matching `<id>-<effort>` entries in
/// `models.availableModels`. Returns an empty vec for models without effort variants.
fn effort_option_for(base_id: &str, available: Option<&Vec<Value>>) -> Vec<ModelOption> {
    let prefix = format!("{base_id}-");
    let mut found: Vec<String> = Vec::new();
    for entry in available.into_iter().flatten() {
        let Some(model_id) = entry["modelId"].as_str() else { continue };
        let Some(suffix) = model_id.strip_prefix(&prefix) else { continue };
        if EFFORT_ORDER.contains(&suffix) && !found.iter().any(|s| s == suffix) {
            found.push(suffix.to_string());
        }
    }
    if found.is_empty() {
        return Vec::new();
    }
    // The first variant listed in `availableModels` is usually the model's default (e.g. `high`
    // for Neon/Hydrogen, `medium` for Carbon), except when sorted low→high (Claude models).
    let first = found[0].clone();
    let default = if first != "low" {
        Some(first)
    } else if found.iter().any(|v| v == "high") {
        Some("high".to_string())
    } else if found.iter().any(|v| v == "medium") {
        Some("medium".to_string())
    } else {
        Some(first)
    };
    found.sort_by_key(|level| EFFORT_ORDER.iter().position(|&known| known == level).unwrap_or(usize::MAX));
    vec![ModelOption { id: "effort".into(), name: "Effort".into(), values: found, default }]
}

/// Slash commands from an `available_commands_update`.
pub fn commands_from_update(update: &Value) -> Vec<SlashCommand> {
    update["availableCommands"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|cmd| {
            let name = cmd["name"].as_str()?.trim();
            if name.is_empty() {
                return None;
            }
            Some(SlashCommand {
                name: name.to_string(),
                description: cmd["description"].as_str().unwrap_or_default().to_string(),
                argument_hint: cmd["input"]["hint"].as_str().unwrap_or_default().to_string(),
            })
        })
        .collect()
}

/// The option id to select for a permission request (`allow_once` or `reject_once`).
pub fn permission_option_id(params: &Value, allow: bool) -> Option<String> {
    let options = params["options"].as_array()?;
    let preferred = if allow { ["allow_once", "allow_always"] } else { ["reject_once", "reject_always"] };
    for kind in preferred {
        if let Some(id) = options.iter().find(|opt| opt["kind"] == kind).and_then(|opt| opt["optionId"].as_str()) {
            return Some(id.to_string());
        }
    }
    if allow {
        options.first().and_then(|opt| opt["optionId"].as_str()).map(String::from)
    } else {
        options.last().and_then(|opt| opt["optionId"].as_str()).map(String::from)
    }
}

/// The JSON-RPC result for `session/request_permission`.
pub fn permission_result(option_id: Option<&str>) -> Value {
    match option_id {
        Some(id) => json!({ "outcome": { "outcome": "selected", "optionId": id } }),
        None => json!({ "outcome": { "outcome": "cancelled" } }),
    }
}

/// The answer to a `session/request_permission` request.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub id: Value,
    pub result: Value,
}

#[derive(Clone, Debug)]
struct Asked {
    id: Value,
    allow_option: Option<String>,
    deny_option: Option<String>,
}

/// A call of one of the `kapelle` server's task tools or those of another machine, as far as agy
/// has reported it.
#[derive(Clone, Debug)]
struct KapelleCall {
    /// The tool's bare name.
    tool: String,
    /// The input, kept for the updates that don't repeat it (the result's).
    input: Value,
}

/// One session's ACP notifications and requests, translated into Kapelle events.
#[derive(Clone, Debug, Default)]
pub struct Translator {
    /// Unique prefix for message/reasoning keys in this session.
    prefix: String,
    /// The folder it works in, by which it names files: with a second folder in its workspace
    /// (`SessionSpec::review_dir`), agy names them from outside of both.
    folder: Option<PathBuf>,
    seq: u64,
    /// Currently streaming assistant message `(key, accumulated_text)`.
    message: Option<(String, String)>,
    /// Currently streaming reasoning `(key, accumulated_text)`.
    reasoning: Option<(String, String)>,
    /// Tool calls already started, by `toolCallId`.
    tools: HashSet<String>,
    /// Those of them that are the `kapelle` server's, by `toolCallId`.
    kapelle_calls: HashMap<String, KapelleCall>,
    /// agy's own subagents' calls (`invoke_subagent`), by `toolCallId`: the input, kept for the
    /// updates that don't repeat it, and whether their view was told agy says no more of them.
    subagents: HashMap<String, (Value, bool)>,
    /// Those of them still running, as the strip of running work lists them, oldest first.
    running: Vec<AgentTask>,
    /// Approvals waiting for the user, by request id string.
    asked: HashMap<String, Asked>,
}

impl Translator {
    pub fn new(prefix: String) -> Translator {
        Translator { prefix, ..Default::default() }
    }

    /// Has files named as they are from `folder`.
    pub fn from_folder(self, folder: &Path) -> Translator {
        Translator { folder: Some(folder.to_path_buf()), ..self }
    }

    /// `body`, a file's row that `update` is of, titled as if its folder were the only one.
    fn retitled(&self, mut body: ItemBody, update: &Value) -> ItemBody {
        if let ItemBody::ToolCall { title, .. } = &mut body
            && title.contains("../")
            && let Some(path) = update["locations"][0]["path"].as_str().or_else(|| update["rawInput"]["Path"].as_str())
            && let Some(inner) = self.folder.as_ref().and_then(|folder| Path::new(path).strip_prefix(folder).ok())
        {
            *title = format!("File {}", inner.display());
        }
        body
    }

    fn next_key(&mut self, kind: &str) -> String {
        self.seq += 1;
        format!("{}-{kind}-{}", self.prefix, self.seq)
    }

    fn finish_message(&mut self, out: &mut Vec<AgentEvent>) {
        if let Some((key, text)) = self.message.take() {
            out.push(AgentEvent::ItemUpdated { key, body: ItemBody::AssistantMessage { text: text.trim_end().to_string(), streaming: false } });
        }
    }

    fn finish_reasoning(&mut self, out: &mut Vec<AgentEvent>) {
        if let Some((key, text)) = self.reasoning.take() {
            out.push(AgentEvent::ItemUpdated { key, body: ItemBody::Reasoning { text: text.trim_end().to_string(), streaming: false } });
        }
    }

    /// Closes any open streaming text/reasoning items and emits `TurnFinished`.
    pub fn finish_turn(&mut self, outcome: TurnOutcome) -> Vec<AgentEvent> {
        let mut out = Vec::new();
        self.finish_reasoning(&mut out);
        self.finish_message(&mut out);
        // agy's subagents run within its turn: none outlives it.
        if !self.running.is_empty() {
            self.running.clear();
            out.push(AgentEvent::Tasks { tasks: Vec::new() });
        }
        out.push(AgentEvent::TurnFinished { outcome });
        out
    }

    /// Translates a `session/update` notification's `params`.
    pub fn notification(&mut self, method: &str, params: &Value) -> Vec<AgentEvent> {
        if method != "session/update" {
            return Vec::new();
        }
        let update = &params["update"];
        let mut out = Vec::new();
        match update["sessionUpdate"].as_str() {
            Some("agent_message_chunk") => {
                let delta = update["content"]["text"].as_str().unwrap_or_default();
                if delta.is_empty() {
                    return out;
                }
                self.finish_reasoning(&mut out);
                match &mut self.message {
                    Some((key, text)) => {
                        text.push_str(delta);
                        out.push(AgentEvent::TextDelta { key: key.clone(), delta: delta.to_string() });
                    }
                    None => {
                        let key = self.next_key("msg");
                        self.message = Some((key.clone(), delta.to_string()));
                        out.push(AgentEvent::ItemStarted { key, parent: None, body: ItemBody::AssistantMessage { text: delta.to_string(), streaming: true } });
                    }
                }
            }
            Some("agent_thought_chunk") => {
                let delta = update["content"]["text"].as_str().unwrap_or_default();
                if delta.is_empty() {
                    return out;
                }
                self.finish_message(&mut out);
                match &mut self.reasoning {
                    Some((key, text)) => {
                        text.push_str(delta);
                        out.push(AgentEvent::TextDelta { key: key.clone(), delta: delta.to_string() });
                    }
                    None => {
                        let key = self.next_key("thought");
                        self.reasoning = Some((key.clone(), delta.to_string()));
                        out.push(AgentEvent::ItemStarted { key, parent: None, body: ItemBody::Reasoning { text: delta.to_string(), streaming: true } });
                    }
                }
            }
            Some("tool_call" | "tool_call_update") => {
                self.finish_reasoning(&mut out);
                self.finish_message(&mut out);
                let Some(call_id) = update["toolCallId"].as_str() else { return out };
                let key = format!("{}-tool-{call_id}", self.prefix);
                let body = match self.kapelle_call(call_id, update) {
                    // An update without the input (the result's) shows the one reported before.
                    Some(KapelleCall { tool, input }) if update["rawInput"].is_null() && update["args"].is_null() => {
                        let mut update = update.clone();
                        update["rawInput"] = input.clone();
                        tool_body(&update, Some(tool.as_str()))
                    }
                    Some(KapelleCall { tool, .. }) => tool_body(update, Some(tool.as_str())),
                    None => match self.subagent(call_id, update) {
                        Some(update) => tool_body(&update, None),
                        None => tool_body(update, None),
                    },
                };
                let body = self.retitled(body, update);
                // Once agy's own subagent ends, its view says why it shows only the prompt.
                let ended = matches!(body, ItemBody::ToolCall { tool: ToolKind::Subagent, status: ToolStatus::Done | ToolStatus::Failed, .. })
                    && self.subagents.get_mut(call_id).is_some_and(|(_, told)| !std::mem::replace(told, true));
                let tasks = self.subagent_runs(call_id, &key, &body);
                if self.tools.insert(call_id.to_string()) {
                    out.push(AgentEvent::ItemStarted { key: key.clone(), parent: None, body });
                } else {
                    out.push(AgentEvent::ItemUpdated { key: key.clone(), body });
                }
                // Told after its call, whose key it names.
                if let Some(tasks) = tasks {
                    out.push(AgentEvent::Tasks { tasks });
                }
                if ended {
                    let notice = ItemBody::Notice { text: SUBAGENT_NOTICE.into(), working: false };
                    out.push(AgentEvent::ItemStarted { key: format!("{key}-notice"), parent: Some(key), body: notice });
                }
            }
            Some("usage_update") => {
                let used = update["used"].as_u64().unwrap_or(0);
                if let Some(window) = update["size"].as_u64()
                    && window > 0
                {
                    out.push(AgentEvent::Context { used, window });
                }
            }
            Some("available_commands_update") => {
                let commands = commands_from_update(update);
                if !commands.is_empty() {
                    out.push(AgentEvent::Commands { commands });
                }
            }
            _ => {}
        }
        out
    }

    /// Translates a `session/request_permission` request into an `ApprovalAsked` event. A call of
    /// one of the tools of another machine is named as Claude Code names it
    /// (`mcp__kapelle__Read`), with its input as the `kapelle` server takes it, so that Kapelle
    /// answers it as it answers Claude's (`machine::allowed_unasked`).
    pub fn permission_request(&mut self, id: &Value, params: &Value) -> Vec<AgentEvent> {
        let mut out = Vec::new();
        self.finish_reasoning(&mut out);
        self.finish_message(&mut out);
        let request = id.to_string();
        let tool_call = &params["toolCall"];
        let name = tool_call["name"].as_str().unwrap_or("tool");
        let input = if !tool_call["rawInput"].is_null() { &tool_call["rawInput"] } else { &tool_call["args"] };
        let (tool, summary, input) = match self.pc_call(tool_call) {
            Some((bare, reported)) => {
                let tool = format!("{TOOL_PREFIX}{bare}");
                let input = without_summary(if input.is_null() { reported } else { input });
                let summary = approval_summary(&tool, &input);
                (tool, summary, input)
            }
            None => {
                let summary = tool_call["title"].as_str().filter(|t| !t.is_empty()).map(String::from).unwrap_or_else(|| tool_title(name, input));
                (name.to_string(), summary, input.clone())
            }
        };
        let key = format!("{}-approval-{request}", self.prefix);
        let body = ItemBody::Approval { request: request.clone(), tool, summary, state: ApprovalState::Pending, edit: None };
        self.asked.insert(
            request,
            Asked { id: id.clone(), allow_option: permission_option_id(params, true), deny_option: permission_option_id(params, false) },
        );
        out.push(AgentEvent::ApprovalAsked { key, parent: None, body, input, call: None, guarded: false });
        out
    }

    /// Turns the user's answer to a pending approval into a JSON-RPC reply.
    pub fn answer(&mut self, request: &str, answer: &Answer) -> Option<Reply> {
        let Asked { id, allow_option, deny_option } = self.asked.remove(request)?;
        let option = match answer {
            // An edit the user changes is asked about by its hook, not so (`hook::verdict_answer`).
            Answer::Allow | Answer::Change(_) => allow_option.as_deref(),
            Answer::Deny { .. } | Answer::Questions(_) => deny_option.as_deref(),
        };
        Some(Reply { id, result: permission_result(option) })
    }

    /// The `kapelle` tool call `update` is part of, if it is one: by its name, or by the call agy
    /// reported before it. Keeps the input `update` carries.
    fn kapelle_call(&mut self, call_id: &str, update: &Value) -> Option<&KapelleCall> {
        if let Some(tool) = kapelle_tool(update) {
            self.kapelle_calls.entry(call_id.to_string()).or_insert_with(|| KapelleCall { tool: tool.to_string(), input: Value::Null });
        }
        let call = self.kapelle_calls.get_mut(call_id)?;
        let input = if !update["rawInput"].is_null() { &update["rawInput"] } else { &update["args"] };
        if !input.is_null() {
            call.input = input.clone();
        }
        Some(call)
    }

    /// What runs in the background now, if `body`, the call `call_id` (keyed `key`), changed it:
    /// agy's own subagent is listed while it runs.
    fn subagent_runs(&mut self, call_id: &str, key: &str, body: &ItemBody) -> Option<Vec<AgentTask>> {
        let (input, _) = self.subagents.get(call_id)?;
        let ItemBody::ToolCall { title, status, .. } = body else { return None };
        let listed = self.running.iter().position(|task| task.id == call_id);
        match (*status == ToolStatus::Running, listed) {
            (true, None) => self.running.push(AgentTask {
                id: call_id.to_string(),
                subagent: true,
                agent: input["TypeName"].as_str().unwrap_or_default().to_string(),
                description: title.clone(),
                key: Some(key.to_string()),
                last_tool: String::new(),
            }),
            (false, Some(at)) => {
                self.running.remove(at);
            }
            _ => return None,
        }
        Some(self.running.clone())
    }

    /// `update` as a call of agy's own subagent, if it is one: by its name, or by the call agy
    /// reported before it, with the name and input it reported then when it doesn't repeat them.
    fn subagent(&mut self, call_id: &str, update: &Value) -> Option<Value> {
        if update["name"] == SUBAGENT_TOOL {
            self.subagents.entry(call_id.to_string()).or_insert((Value::Null, false));
        }
        let (input, _) = self.subagents.get_mut(call_id)?;
        let given = if !update["rawInput"].is_null() { &update["rawInput"] } else { &update["args"] };
        if !given.is_null() {
            *input = given.clone();
        }
        let mut update = update.clone();
        update["name"] = SUBAGENT_TOOL.into();
        update["rawInput"] = input.clone();
        Some(update)
    }

    /// The bare name of the `kapelle` tool a `session/request_permission` request's `toolCall` is
    /// for, if it is one: by its name, or by the call agy reported before it; and the input agy
    /// reported with that call.
    fn asked_for(&self, call: &Value) -> Option<(String, &Value)> {
        let reported = call["toolCallId"].as_str().and_then(|id| self.kapelle_calls.get(id));
        let tool = kapelle_tool(call).or(reported.map(|known| known.tool.as_str()))?;
        Some((tool.to_string(), reported.map_or(&Value::Null, |known| &known.input)))
    }

    /// The call of a tool of another machine a permission request's `toolCall` is for: its bare
    /// name, and the input agy reported with the call before.
    fn pc_call(&self, call: &Value) -> Option<(String, &Value)> {
        self.asked_for(call).filter(|(tool, _)| is_pc_tool(tool))
    }

    /// Whether a `session/request_permission` request is for one of the `kapelle` server's task
    /// tools, which never ask the user: by its name, or by the call agy reported before it.
    pub fn asks_for_task_tool(&self, params: &Value) -> bool {
        self.asked_for(&params["toolCall"]).is_some_and(|(tool, _)| crate::mcp::is_task_tool(&tool))
    }

    /// Whether a `session/request_permission` request is allowed at once, without an approval: a
    /// task tool's in any mode, and anything in Full access. The rest is Kapelle's to answer, or
    /// the user's.
    pub fn allows_at_once(&self, mode: PermissionMode, params: &Value) -> bool {
        mode == PermissionMode::FullAccess || self.asks_for_task_tool(params)
    }

    /// Cancels all pending approvals (e.g. when the turn stops).
    pub fn cancel_pending(&mut self) -> Vec<Reply> {
        self.asked.drain().map(|(_, asked)| Reply { id: asked.id, result: permission_result(None) }).collect()
    }
}

/// Which of the `kapelle` server's task tools, or tools of another machine, a tool call (or a
/// permission request's `toolCall`) is, by the name agy gives it: agy 1.5.23 names them
/// `mcp_kapelle_<tool>` (`mcp_kapelle_agents`, kind `other`, title `Run mcp_kapelle_agents`). No
/// other shape is taken, as a task tool is allowed without asking and a tool of another machine is
/// answered as Claude's is: a bare name may be another server's tool.
fn kapelle_tool(call: &Value) -> Option<&str> {
    let bare = call["name"].as_str()?.strip_prefix(PREFIX)?;
    (crate::mcp::is_task_tool(bare) || is_pc_tool(bare)).then_some(bare)
}

/// A `kapelle` tool's input without the `toolSummary` agy adds to it: the input as the server
/// takes it.
fn without_summary(input: &Value) -> Value {
    let mut input = input.clone();
    if let Some(fields) = input.as_object_mut() {
        fields.remove("toolSummary");
    }
    input
}

/// How agy names the `kapelle` server's tools.
const PREFIX: &str = "mcp_kapelle_";

/// The tool agy starts a subagent of its own with.
const SUBAGENT_TOOL: &str = "invoke_subagent";

/// What a subagent of agy's own shows in its view once it ends, under its prompt: agy reports
/// nothing of what it does.
pub const SUBAGENT_NOTICE: &str = "Antigravity doesn't report what its subagents do; their answer is in Antigravity's reply.";

/// A tool call's row; `ours`: the `kapelle` tool it is, bare, if it is one.
fn tool_body(update: &Value, ours: Option<&str>) -> ItemBody {
    let name = update["name"].as_str().unwrap_or("tool");
    let raw_input = if !update["rawInput"].is_null() { &update["rawInput"] } else { &update["args"] };
    let tool = match update["kind"].as_str() {
        Some("execute") => ToolKind::Command,
        Some("read") => ToolKind::FileRead,
        Some("edit" | "write" | "delete" | "move") => ToolKind::FileChange,
        Some("search") => ToolKind::Search,
        Some("fetch") => ToolKind::Web,
        _ => kind_by_name(name),
    };
    let title = update["title"].as_str().map(one_line).filter(|t| !t.is_empty()).map(String::from).unwrap_or_else(|| tool_title(name, raw_input));
    // A task handed to another agent shows as a subagent, by its title; the other task tools by
    // their bare names; a call on another machine as Claude's would, with its input as the
    // `kapelle` server takes it.
    let pretty = |shown: &Value| if shown.is_null() { String::new() } else { serde_json::to_string_pretty(shown).unwrap_or_default() };
    let output = extract_output(update);
    let (tool, title, change, input) = match ours {
        Some("delegate_task") => {
            let named = raw_input["title"].as_str().map(one_line).filter(|named| !named.is_empty());
            (ToolKind::Subagent, named.map_or(title, String::from), None, pretty(raw_input))
        }
        Some(pc) if is_pc_tool(pc) => {
            let (tool, title) = machine::finished_row(pc, raw_input, &output);
            (tool, title, Change::of(pc, raw_input), pretty(&without_summary(raw_input)))
        }
        Some(task) => (ToolKind::Other, task.to_string(), None, pretty(raw_input)),
        // agy's own subagent, by its role or else its type, with its prompt as the input, as text.
        None if name == SUBAGENT_TOOL => {
            let named = ["Role", "TypeName"].iter().find_map(|field| raw_input[*field].as_str().map(one_line).filter(|named| !named.is_empty()));
            let prompt = raw_input["Prompt"].as_str().map_or_else(|| pretty(&raw_input["Prompt"]), String::from);
            (ToolKind::Subagent, named.unwrap_or("Subagent").to_string(), None, prompt)
        }
        None => (tool, title, None, pretty(raw_input)),
    };
    let status = match update["status"].as_str() {
        Some("completed") => ToolStatus::Done,
        Some("failed" | "cancelled" | "error") => ToolStatus::Failed,
        _ => ToolStatus::Running,
    };
    let (added, removed) = match change {
        Some(change) if status == ToolStatus::Done => change.counts(&output),
        _ => (None, None),
    };
    ItemBody::ToolCall { tool, title, input, output: cut(output, MAX_OUTPUT_BYTES), status, added, removed }
}

fn extract_output(update: &Value) -> String {
    let raw = &update["rawOutput"];
    if let Some(s) = raw.as_str() {
        return s.to_string();
    }
    if let Some(s) = raw["output"].as_str() {
        return s.to_string();
    }
    if let Some(s) = raw["error"].as_str() {
        return s.to_string();
    }
    if let Some(items) = update["content"].as_array() {
        let parts: Vec<&str> = items
            .iter()
            .filter_map(|item| item["content"]["text"].as_str().or_else(|| item["text"].as_str()))
            .collect();
        if !parts.is_empty() {
            return parts.join("\n");
        }
    }
    // An MCP tool's result, passed on whole.
    if let Some(items) = raw["content"].as_array() {
        let parts: Vec<&str> = items.iter().filter_map(|item| item["text"].as_str()).collect();
        if !parts.is_empty() {
            return parts.join("\n");
        }
    }
    if !raw.is_null() {
        return serde_json::to_string_pretty(raw).unwrap_or_default();
    }
    String::new()
}

fn kind_by_name(tool: &str) -> ToolKind {
    match tool {
        "run_command" | "send_command_input" | "command_status" => ToolKind::Command,
        "read_file" | "view_file" | "view_file_outline" | "view_code_item" | "list_dir" => ToolKind::FileRead,
        "write_file" | "edit_file" | "write_to_file" | "replace_file_content" | "multi_replace_file_content" => ToolKind::FileChange,
        "grep_search" | "find_by_name" | "codebase_search" => ToolKind::Search,
        tool if tool.starts_with("browser_") || tool.starts_with("read_url") || tool.starts_with("search_web") => ToolKind::Web,
        _ => ToolKind::Other,
    }
}

fn tool_title(tool: &str, parameters: &Value) -> String {
    for field in ["CommandLine", "Path", "AbsolutePath", "TargetFile", "DirectoryPath", "Query", "SearchPath", "Url", "query"] {
        if let Some(value) = parameters[field].as_str().map(one_line).filter(|value| !value.is_empty()) {
            return value.to_string();
        }
    }
    tool.to_string()
}

/// The first non-empty line, trimmed: a tool's title stays on one line, as Claude's and Codex's do.
fn one_line(text: &str) -> &str {
    text.trim_start().lines().next().unwrap_or("").trim_end()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::prompt::{KAPELLE_PROMPT, TASKS_PROMPT};
    use crate::agent::approval_summary;
    use crate::agent::{Bridge, MachineSession};

    fn spec(resume: Option<&str>) -> SessionSpec {
        SessionSpec { permission_mode: PermissionMode::Ask, resume: resume.map(String::from), ..SessionSpec::new(std::path::Path::new("/work"), "") }
    }

    fn appended(params: &Value) -> &str {
        params["_meta"]["antigravity"]["systemPrompt"]["append"].as_str().unwrap()
    }

    #[test]
    fn open_params_hand_agy_the_kapelle_server() {
        let params = open_params(&spec(None));
        assert_eq!(params["mcpServers"], json!([]));
        assert_eq!(appended(&params), KAPELLE_PROMPT);
        let bridge = Bridge::new(Path::new("/usr/bin/kapelle"), Path::new("/run/mcp.sock"), "tok-1");
        let with = |resume| SessionSpec { bridge: Some(bridge.clone()), tasks: true, ..spec(resume) };
        let server = json!([{ "name": "kapelle", "command": "/usr/bin/kapelle", "args": ["--mcp-bridge", "/run/mcp.sock", "tok-1"], "env": [], "_meta": { "antigravity": { "forceAllToolsEager": true } } }]);
        // On every opening: each session start has a token of its own.
        for resume in [None, Some("s-9")] {
            let params = open_params(&with(resume));
            assert_eq!(params["mcpServers"], server, "{resume:?}");
            assert_eq!(appended(&params), format!("{KAPELLE_PROMPT}\n\n{TASKS_PROMPT}"));
        }
        // The task tools' prompt follows the usage line.
        let file = std::path::PathBuf::from("/run/usage.json");
        let usage = crate::agent::UsageForAgents { hook: "unused".into(), file: file.clone() };
        let params = open_params(&SessionSpec { usage: Some(usage), ..with(None) });
        assert_eq!(appended(&params), format!("{KAPELLE_PROMPT}\n\n{}\n\n{TASKS_PROMPT}", crate::agent::prompt::usage_line(&file, false)));
        // A session with the server but not the task tools isn't told of them.
        let params = open_params(&SessionSpec { tasks: false, ..with(None) });
        assert_eq!(appended(&params), KAPELLE_PROMPT);
    }

    /// A finished call of `name`, as agy reports a tool call, with `extra` fields.
    fn mcp_call(name: &str, arguments: Value, extra: Value) -> Value {
        let mut update = json!({
            "sessionUpdate": "tool_call_update", "toolCallId": "c7", "name": name, "status": "completed", "rawInput": arguments,
            "content": [{ "type": "content", "content": { "type": "text", "text": "Task 0190 started: Count files" } }],
        });
        for (field, value) in extra.as_object().unwrap() {
            update[field] = value.clone();
        }
        update
    }

    fn shown(update: &Value) -> ItemBody {
        tool_body(update, kapelle_tool(update))
    }

    #[test]
    fn kapelles_task_tools_are_shown_as_theirs() {
        let count = json!({ "title": "Count files", "task": "count the files" });
        let ItemBody::ToolCall { tool, title, output, status, .. } = shown(&mcp_call("mcp_kapelle_delegate_task", count.clone(), json!({}))) else { panic!() };
        assert_eq!((tool, title.as_str(), output.as_str(), status), (ToolKind::Subagent, "Count files", "Task 0190 started: Count files", ToolStatus::Done));
        // As agy 1.5.23 reports one: titled by its name, with a summary of its own in the input,
        // which isn't the task's title.
        let summed = json!({ "title": "Count files", "task": "count the files", "toolSummary": "Hand the counting to Codex" });
        let update = mcp_call("mcp_kapelle_delegate_task", summed, json!({ "kind": "other", "title": "Run mcp_kapelle_delegate_task" }));
        let ItemBody::ToolCall { tool, title, .. } = shown(&update) else { panic!() };
        assert_eq!((tool, title.as_str()), (ToolKind::Subagent, "Count files"));
        let ItemBody::ToolCall { tool, title, .. } = shown(&mcp_call("mcp_kapelle_task_wait", json!({ "task": "0190" }), json!({}))) else { panic!() };
        assert_eq!((tool, title.as_str()), (ToolKind::Other, "task_wait"));
        // The result as MCP gives it, when agy passes it on whole.
        let raw = json!({ "rawOutput": { "content": [{ "type": "text", "text": "Task 0190 started: Count files" }] } });
        let mut update = mcp_call("mcp_kapelle_delegate_task", count.clone(), raw);
        update["content"] = Value::Null;
        let ItemBody::ToolCall { output, .. } = shown(&update) else { panic!() };
        assert_eq!(output, "Task 0190 started: Count files");
        // Another server's tool of the same name is its own, and so is one in a shape agy doesn't
        // give Kapelle's: only `mcp_kapelle_<tool>` is taken.
        for (name, extra) in [
            ("mcp_other_delegate_task", json!({})),
            ("delegate_task", json!({})),
            ("mcp__kapelle__delegate_task", json!({})),
            ("kapelle/delegate_task", json!({})),
            ("delegate_task", json!({ "serverName": "kapelle" })),
        ] {
            let ItemBody::ToolCall { tool, title, .. } = shown(&mcp_call(name, count.clone(), extra.clone())) else { panic!() };
            assert_eq!((tool, title.as_str()), (ToolKind::Other, name), "{name} {extra}");
        }
    }

    /// A call of `agents` and one of `delegate_task` as agy 1.5.23 reported them: a `tool_call`
    /// with the input (to which agy adds a `toolSummary`), the permission asked for it, and an
    /// update with the result alone.
    #[test]
    fn agys_task_calls_keep_their_rows_to_the_end() {
        let mut tr = Translator::new("t1".into());
        let row = |events: Vec<AgentEvent>| match events.into_iter().last() {
            Some(AgentEvent::ItemStarted { body, .. } | AgentEvent::ItemUpdated { body, .. }) => body,
            other => panic!("{other:?}"),
        };
        let started = row(tr.notification("session/update", &json!({ "update": {
            "sessionUpdate": "tool_call", "toolCallId": "c1", "name": "mcp_kapelle_agents", "kind": "other",
            "title": "Run mcp_kapelle_agents", "rawInput": { "toolSummary": "List available Kapelle agents" }, "status": "in_progress",
        } })));
        let ItemBody::ToolCall { tool, title, status, .. } = started else { panic!() };
        assert_eq!((tool, title.as_str(), status), (ToolKind::Other, "agents", ToolStatus::Running));
        let asked = json!({ "sessionId": "s1", "toolCall": {
            "toolCallId": "c1", "name": "mcp_kapelle_agents", "kind": "other", "title": "Run mcp_kapelle_agents",
            "rawInput": { "toolSummary": "List available Kapelle agents" }, "status": "pending",
        }, "options": [{ "optionId": "allow", "kind": "allow_once" }] });
        assert!(tr.asks_for_task_tool(&asked));
        let done = row(tr.notification("session/update", &json!({ "update": {
            "sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed",
            "content": [{ "type": "content", "content": { "type": "text", "text": "Claude: opus, sonnet" } }],
        } })));
        let ItemBody::ToolCall { tool, title, input, output, status, .. } = done else { panic!() };
        assert_eq!((tool, title.as_str(), output.as_str(), status), (ToolKind::Other, "agents", "Claude: opus, sonnet", ToolStatus::Done));
        assert!(input.contains("List available Kapelle agents"), "{input}");

        let delegated = json!({ "title": "Count files", "task": "count the files", "agent": "codex", "toolSummary": "Hand the counting to Codex" });
        row(tr.notification("session/update", &json!({ "update": {
            "sessionUpdate": "tool_call", "toolCallId": "c2", "name": "mcp_kapelle_delegate_task", "kind": "other",
            "title": "Run mcp_kapelle_delegate_task", "rawInput": delegated, "status": "in_progress",
        } })));
        let done = row(tr.notification("session/update", &json!({ "update": {
            "sessionUpdate": "tool_call_update", "toolCallId": "c2", "status": "completed",
            "content": [{ "type": "content", "content": { "type": "text", "text": "Task 0190 started: Count files" } }],
        } })));
        let ItemBody::ToolCall { tool, title, input, output, status, .. } = done else { panic!() };
        assert_eq!((tool, title.as_str(), output.as_str(), status), (ToolKind::Subagent, "Count files", "Task 0190 started: Count files", ToolStatus::Done));
        assert!(input.contains("count the files"), "{input}");
    }

    /// A subagent of agy's own as agy 1.5.23 reported one: `invoke_subagent`, its update repeating
    /// the call and giving no content. Its view gets the prompt and, once it ends, a notice that
    /// agy says no more of it.
    #[test]
    fn a_file_is_titled_from_the_projects_folder_whatever_else_is_in_the_workspace() {
        let update = |title: &str, path: &str| json!({ "update": { "sessionUpdate": "tool_call", "toolCallId": path, "name": "edit_file", "kind": "edit", "title": title, "locations": [{ "path": path }], "rawInput": { "Path": path } } });
        let mut tr = Translator::new("t1".into()).from_folder(Path::new("/w/proj"));
        let mut titled = |title: &str, path: &str| match &tr.notification("session/update", &update(title, path))[..] {
            [AgentEvent::ItemStarted { body: ItemBody::ToolCall { title, .. }, .. }] => title.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(titled("File ../../w/proj/src/a.rs", "/w/proj/src/a.rs"), "File src/a.rs");
        assert_eq!(titled("File b.rs", "/w/proj/b.rs"), "File b.rs");
        assert_eq!(titled("File ../else/c.rs", "/w/else/c.rs"), "File ../else/c.rs");
    }

    #[test]
    fn agys_own_subagents_are_subagents() {
        let mut tr = Translator::new("t1".into());
        let args = json!({ "Prompt": "Read a.txt and report it back.", "Role": "File Reader", "TypeName": "research" });
        let call = |status: &str, update: &str| json!({ "update": {
            "sessionUpdate": update, "toolCallId": "call_6909927698153349388", "name": "invoke_subagent", "args": args,
            "status": status, "kind": "other", "title": "Run invoke_subagent", "rawInput": args,
        } });
        // Its lines in the strip of running work are seen in `agys_own_subagent_runs_in_the_strip`.
        let items = |events: Vec<AgentEvent>| events.into_iter().filter(|event| !matches!(event, AgentEvent::Tasks { .. })).collect::<Vec<_>>();
        let started = items(tr.notification("session/update", &call("in_progress", "tool_call")));
        let [AgentEvent::ItemStarted { key, parent: None, body }] = &started[..] else { panic!("{started:?}") };
        let ItemBody::ToolCall { tool, title, input, status, .. } = body else { panic!() };
        assert_eq!((*tool, title.as_str(), input.as_str(), *status), (ToolKind::Subagent, "File Reader", "Read a.txt and report it back.", ToolStatus::Running));
        let done = items(tr.notification("session/update", &call("completed", "tool_call_update")));
        let [AgentEvent::ItemUpdated { key: updated, body }, AgentEvent::ItemStarted { parent: Some(parent), body: notice, .. }] = &done[..] else { panic!("{done:?}") };
        assert_eq!((updated, parent), (key, key));
        let ItemBody::ToolCall { tool, title, input, status, .. } = body else { panic!() };
        assert_eq!((*tool, title.as_str(), input.as_str(), *status), (ToolKind::Subagent, "File Reader", "Read a.txt and report it back.", ToolStatus::Done));
        assert_eq!(*notice, ItemBody::Notice { text: SUBAGENT_NOTICE.into(), working: false });
        // Said once; an update that repeats nothing still shows the subagent.
        let again = tr.notification("session/update", &json!({ "update": {
            "sessionUpdate": "tool_call_update", "toolCallId": "call_6909927698153349388", "status": "completed",
        } }));
        let [AgentEvent::ItemUpdated { body: ItemBody::ToolCall { tool, title, input, .. }, .. }] = &again[..] else { panic!("{again:?}") };
        assert_eq!((*tool, title.as_str(), input.as_str()), (ToolKind::Subagent, "File Reader", "Read a.txt and report it back."));
        // Named by its type without a role, and plainly without either.
        for (args, named) in [(json!({ "Prompt": "p", "TypeName": "research" }), "research"), (json!({ "Prompt": "p", "Role": " " }), "Subagent")] {
            let update = json!({ "sessionUpdate": "tool_call", "toolCallId": "c", "name": "invoke_subagent", "kind": "other", "title": "Run invoke_subagent", "rawInput": args });
            let ItemBody::ToolCall { title, .. } = shown(&update) else { panic!() };
            assert_eq!(title, named);
        }
    }

    /// Only agy's own subagent takes its input as text: another tool's input that is a string
    /// shows as the JSON it is.
    #[test]
    fn only_a_subagents_input_is_taken_as_text() {
        let update = json!({ "sessionUpdate": "tool_call", "toolCallId": "c", "name": "run_command", "kind": "execute", "title": "ls", "rawInput": "ls -la" });
        let ItemBody::ToolCall { input, .. } = shown(&update) else { panic!() };
        assert_eq!(input, "\"ls -la\"");
        let update = json!({ "sessionUpdate": "tool_call", "toolCallId": "c", "name": "invoke_subagent", "kind": "other", "rawInput": { "Prompt": "Look." } });
        let ItemBody::ToolCall { input, .. } = shown(&update) else { panic!() };
        assert_eq!(input, "Look.");
    }

    /// agy's own subagent is in the strip of running work while it runs, under its call.
    #[test]
    fn agys_own_subagent_runs_in_the_strip() {
        let mut tr = Translator::new("t1".into());
        let args = json!({ "Prompt": "Read a.txt.", "Role": "File Reader", "TypeName": "research" });
        let call = |id: &str, status: &str, update: &str| json!({ "update": {
            "sessionUpdate": update, "toolCallId": id, "name": "invoke_subagent", "status": status, "kind": "other", "rawInput": args,
        } });
        let tasks = |events: &[AgentEvent]| events.iter().filter_map(|event| match event {
            AgentEvent::Tasks { tasks } => Some(tasks.iter().map(|task| (task.id.clone(), task.key.clone(), task.subagent, task.description.clone(), task.agent.clone())).collect::<Vec<_>>()),
            _ => None,
        }).collect::<Vec<_>>();
        let started = tr.notification("session/update", &call("c1", "in_progress", "tool_call"));
        // Told after its call, whose key it names.
        assert!(matches!(started.last(), Some(AgentEvent::Tasks { .. })), "{started:?}");
        assert_eq!(tasks(&started), [vec![("c1".to_string(), Some("t1-tool-c1".to_string()), true, "File Reader".to_string(), "research".to_string())]]);
        // An update that changes nothing of it says nothing; a second one joins it.
        assert!(tasks(&tr.notification("session/update", &call("c1", "in_progress", "tool_call_update"))).is_empty());
        assert_eq!(tasks(&tr.notification("session/update", &call("c2", "in_progress", "tool_call")))[0].len(), 2);
        // Ended, it leaves.
        let done = tr.notification("session/update", &call("c1", "completed", "tool_call_update"));
        assert_eq!(tasks(&done)[0].iter().map(|task| task.0.as_str()).collect::<Vec<_>>(), ["c2"]);
        // The turn's end leaves nothing running.
        let end = tr.finish_turn(TurnOutcome::Completed);
        assert_eq!(tasks(&end), [vec![]]);
        assert!(matches!(end.last(), Some(AgentEvent::TurnFinished { .. })));
        // Other tools are never in it.
        let other = json!({ "update": { "sessionUpdate": "tool_call", "toolCallId": "c3", "name": "run_command", "kind": "execute", "status": "in_progress" } });
        assert!(tasks(&tr.notification("session/update", &other)).is_empty());
    }

    #[test]
    fn a_task_tool_is_known_when_agy_asks_for_it() {
        let mut tr = Translator::new("t1".into());
        let asked = |name: &str, call: &str| json!({ "sessionId": "s1", "toolCall": { "toolCallId": call, "name": name, "title": name }, "options": [] });
        assert!(tr.asks_for_task_tool(&asked("mcp_kapelle_agents", "c1")));
        assert!(!tr.asks_for_task_tool(&asked("agents", "c2")));
        assert!(!tr.asks_for_task_tool(&asked("mcp_other_agents", "c3")));
        assert!(!tr.asks_for_task_tool(&asked("run_command", "c4")));
        // A request naming only the call: by the call agy reported before it.
        tr.notification("session/update", &json!({ "update": mcp_call("mcp_kapelle_agents", json!({}), json!({ "toolCallId": "c5", "status": "pending" })) }));
        assert!(tr.asks_for_task_tool(&json!({ "toolCall": { "toolCallId": "c5" }, "options": [] })));
        assert!(!tr.asks_for_task_tool(&json!({ "toolCall": { "toolCallId": "c6" }, "options": [] })));
    }

    #[test]
    fn open_params_on_another_machine_work_in_the_stand_in() {
        let bridge = Bridge::new(Path::new("/usr/bin/kapelle"), Path::new("/run/mcp.sock"), "tok-1");
        let remote = MachineSession { tools: String::new(), prompt: "You are working on the machine `PC`.".into(), hook: "'/usr/bin/kapelle' --agy-hook".into() };
        let usage = crate::agent::UsageForAgents { hook: "unused".into(), file: "/run/usage.json".into() };
        let pc = SessionSpec { cwd: "/data/remote/p1".into(), remote: Some(remote), usage: Some(usage), bridge: Some(bridge), tasks: true, ..spec(None) };
        let params = open_params(&pc);
        assert_eq!(params["cwd"], "/data/remote/p1");
        let server = json!([{ "name": "kapelle", "command": "/usr/bin/kapelle", "args": ["--mcp-bridge", "/run/mcp.sock", "tok-1"], "env": [], "_meta": { "antigravity": { "forceAllToolsEager": true } } }]);
        assert_eq!(params["mcpServers"], server);
        // Where it works, in the usage line's place: that file is on this computer, its tools there.
        assert_eq!(appended(&params), format!("{KAPELLE_PROMPT}\n\nYou are working on the machine `PC`.\n\n{TASKS_PROMPT}"));
        let params = open_params(&SessionSpec { tasks: false, ..pc.clone() });
        assert_eq!(appended(&params), format!("{KAPELLE_PROMPT}\n\nYou are working on the machine `PC`."));
        let params = open_params(&SessionSpec { resume: Some("s-9".into()), ..pc });
        assert_eq!((params["sessionId"].as_str(), params["cwd"].as_str()), (Some("s-9"), Some("/data/remote/p1")));
    }

    /// agy's `session/request_permission` for its call `call` of `name` with `input`.
    fn asked(call: &str, name: &str, input: Value) -> Value {
        json!({ "sessionId": "s1", "toolCall": {
            "toolCallId": call, "name": name, "kind": "other", "title": format!("Run {name}"), "rawInput": input, "status": "pending",
        }, "options": [{ "optionId": "allow", "name": "Allow", "kind": "allow_once" }, { "optionId": "reject", "name": "Reject", "kind": "reject_once" }] })
    }

    fn approval(events: Vec<AgentEvent>) -> (String, ItemBody, Value) {
        match &events[..] {
            [AgentEvent::ApprovalAsked { key, body, input, .. }] => (key.clone(), body.clone(), input.clone()),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_call_on_another_machine_is_asked_about_by_kapelles_name() {
        let mut tr = Translator::new("t1".into());
        let (key, body, input) = approval(tr.permission_request(&json!(4), &asked("c1", "mcp_kapelle_Read", json!({ "file_path": "notes.txt", "toolSummary": "Read the notes" }))));
        assert_eq!(key, "t1-approval-4");
        assert_eq!(input, json!({ "file_path": "notes.txt" }));
        let summary = approval_summary("mcp__kapelle__Read", &input);
        assert_eq!(body, ItemBody::Approval { request: "4".into(), tool: "mcp__kapelle__Read".into(), summary, state: ApprovalState::Pending, edit: None });
        let (_, body, input) = approval(tr.permission_request(&json!(5), &asked("c2", "mcp_kapelle_Bash", json!({ "command": "cargo build", "toolSummary": "Build it" }))));
        assert_eq!(input, json!({ "command": "cargo build" }));
        assert_eq!(body, ItemBody::Approval { request: "5".into(), tool: "mcp__kapelle__Bash".into(), summary: "cargo build".into(), state: ApprovalState::Pending, edit: None });
        // The user's answer picks agy's option.
        assert_eq!(tr.answer("4", &Answer::Allow), Some(Reply { id: json!(4), result: permission_result(Some("allow")) }));
        assert_eq!(tr.answer("5", &Answer::Deny { message: String::new() }), Some(Reply { id: json!(5), result: permission_result(Some("reject")) }));
        // Another server's tool of the same name is its own, asked about as agy names it.
        let other = json!({ "file_path": "notes.txt", "toolSummary": "Read the notes" });
        let (_, body, input) = approval(tr.permission_request(&json!(6), &asked("c3", "mcp_other_Read", other.clone())));
        assert_eq!(input, other);
        assert_eq!(body, ItemBody::Approval { request: "6".into(), tool: "mcp_other_Read".into(), summary: "Run mcp_other_Read".into(), state: ApprovalState::Pending, edit: None });
        // A request naming only the call: by the call agy reported before it.
        tr.notification("session/update", &json!({ "update": {
            "sessionUpdate": "tool_call", "toolCallId": "c4", "name": "mcp_kapelle_Write", "kind": "other", "title": "Run mcp_kapelle_Write",
            "rawInput": { "file_path": "done.txt", "content": "done\n", "toolSummary": "Write it" }, "status": "pending",
        } }));
        let (_, body, input) = approval(tr.permission_request(&json!(7), &json!({ "toolCall": { "toolCallId": "c4" }, "options": [] })));
        assert_eq!(input, json!({ "file_path": "done.txt", "content": "done\n" }));
        assert!(matches!(body, ItemBody::Approval { tool, .. } if tool == "mcp__kapelle__Write"));
    }

    #[test]
    fn what_is_allowed_at_once() {
        let tr = Translator::new("t1".into());
        let pc = asked("c1", "mcp_kapelle_Edit", json!({ "file_path": "a.rs", "toolSummary": "Edit" }));
        let other = asked("c2", "mcp_other_Read", json!({}));
        let task = asked("c3", "mcp_kapelle_agents", json!({}));
        // Kapelle answers the rest, or the user: `allowed_unasked` takes the call by its name.
        for mode in [PermissionMode::Ask, PermissionMode::AcceptEdits] {
            assert!(!tr.allows_at_once(mode, &pc) && !tr.allows_at_once(mode, &other) && tr.allows_at_once(mode, &task), "{mode:?}");
        }
        assert!(tr.allows_at_once(PermissionMode::FullAccess, &pc) && tr.allows_at_once(PermissionMode::FullAccess, &other));
    }

    #[test]
    fn calls_on_another_machine_look_like_claudes() {
        let mut tr = Translator::new("t1".into());
        let row = |events: Vec<AgentEvent>| match events.into_iter().last() {
            Some(AgentEvent::ItemStarted { body: ItemBody::ToolCall { tool, title, input, output, status, added, removed }, .. })
            | Some(AgentEvent::ItemUpdated { body: ItemBody::ToolCall { tool, title, input, output, status, added, removed }, .. }) => {
                (tool, title, serde_json::from_str::<Value>(&input).unwrap_or(Value::Null), output, status, added, removed)
            }
            other => panic!("{other:?}"),
        };
        let edit = json!({ "file_path": "src/c.rs", "old_string": "a\nb\nc", "new_string": "a\nB\nB2\nc", "toolSummary": "Fix c" });
        let shown_input = json!({ "file_path": "src/c.rs", "old_string": "a\nb\nc", "new_string": "a\nB\nB2\nc" });
        let started = row(tr.notification("session/update", &json!({ "update": {
            "sessionUpdate": "tool_call", "toolCallId": "c1", "name": "mcp_kapelle_Edit", "kind": "other", "title": "Run mcp_kapelle_Edit", "rawInput": edit, "status": "in_progress",
        } })));
        assert_eq!(started, (ToolKind::FileChange, "src/c.rs".into(), shown_input.clone(), String::new(), ToolStatus::Running, None, None));
        // The result alone keeps the row, with the lines it changed.
        let updated = "The file src/c.rs has been updated successfully.";
        let done = row(tr.notification("session/update", &json!({ "update": {
            "sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed",
            "content": [{ "type": "content", "content": { "type": "text", "text": updated } }],
        } })));
        assert_eq!(done, (ToolKind::FileChange, "src/c.rs".into(), shown_input, updated.into(), ToolStatus::Done, Some(2), Some(1)));
        let bash = row(tr.notification("session/update", &json!({ "update": mcp_call("mcp_kapelle_Bash", json!({ "command": "cargo build\necho x", "toolSummary": "Build" }), json!({ "toolCallId": "c2", "kind": "other" })) })));
        assert_eq!((bash.0, bash.1.as_str()), (ToolKind::Command, "cargo build"));
        let read = row(tr.notification("session/update", &json!({ "update": mcp_call("mcp_kapelle_Read", json!({ "file_path": "notes.txt" }), json!({ "toolCallId": "c3" })) })));
        assert_eq!((read.0, read.1.as_str()), (ToolKind::FileRead, "notes.txt"));
        // Another server's tool of the same name is its own.
        let other = row(tr.notification("session/update", &json!({ "update": mcp_call("mcp_other_Read", json!({ "file_path": "notes.txt" }), json!({ "toolCallId": "c4", "title": "Run mcp_other_Read" })) })));
        assert_eq!((other.0, other.1.as_str(), other.5), (ToolKind::Other, "Run mcp_other_Read", None));
    }

    #[test]
    fn describe_groups_effort_variants_under_base_models() {
        let reply = json!({
            "sessionId": "s1",
            "models": {
                "availableModels": [
                    { "modelId": "gemini-4-neon-high", "name": "Gemini 4 Neon (High)" },
                    { "modelId": "gemini-4-neon-xhigh", "name": "Gemini 4 Neon (XHigh)" },
                    { "modelId": "gemini-4-neon-medium", "name": "Gemini 4 Neon (Medium)" },
                    { "modelId": "gemini-4-neon-low", "name": "Gemini 4 Neon (Low)" },
                    { "modelId": "gemini-pro-orchestrator", "name": "Orchestrator (Carbon)" },
                    { "modelId": "claude-opus-5-5-low", "name": "Claude Opus 5.5 (Low)" },
                    { "modelId": "claude-opus-5-5-medium", "name": "Claude Opus 5.5 (Medium)" },
                    { "modelId": "claude-opus-5-5-high", "name": "Claude Opus 5.5 (High)" },
                ],
                "currentModelId": "gemini-4-neon-high"
            },
            "configOptions": [
                {
                    "id": "model",
                    "options": [
                        { "value": "gemini-4-neon", "name": "Gemini 4 Neon" },
                        { "value": "gemini-pro-orchestrator", "name": "Orchestrator (Carbon)" },
                        { "value": "claude-opus-5-5", "name": "Claude Opus 5.5" },
                    ]
                }
            ],
            "_meta": { "antigravity": { "tier": { "name": "Google AI Pro" } } }
        });
        let (account, models) = describe_session(&reply);
        assert_eq!(account, "Google AI Pro");
        assert_eq!(models.len(), 3);
        assert_eq!(models[0].id, "gemini-4-neon");
        assert_eq!(models[0].name, "Gemini 4 Neon");
        assert_eq!(models[0].options.len(), 1);
        assert_eq!(models[0].options[0].values, ["low", "medium", "high", "xhigh"]);
        assert_eq!(models[0].options[0].default.as_deref(), Some("high"));

        assert_eq!(models[1].id, "gemini-pro-orchestrator");
        assert!(models[1].options.is_empty());

        assert_eq!(models[2].id, "claude-opus-5-5");
        assert_eq!(models[2].options[0].values, ["low", "medium", "high"]);
        assert_eq!(models[2].options[0].default.as_deref(), Some("high"));
    }

    #[test]
    fn legacy_combined_model_splits_into_base_and_effort() {
        assert_eq!(resolve_model_and_effort("gemini-4-neon-high", None), ("gemini-4-neon", Some("high")));
        assert_eq!(resolve_model_and_effort("gemini-4-neon", Some("low")), ("gemini-4-neon", Some("low")));
        assert_eq!(resolve_model_and_effort("gemini-pro-orchestrator", None), ("gemini-pro-orchestrator", None));
    }

    #[test]
    fn streaming_thought_tool_and_message_translate_cleanly() {
        let mut tr = Translator::new("t1".into());
        let e1 = tr.notification("session/update", &json!({ "update": { "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "hmm" } } }));
        assert!(matches!(&e1[0], AgentEvent::ItemStarted { body: ItemBody::Reasoning { text, streaming: true }, .. } if text == "hmm"));

        let e2 = tr.notification("session/update", &json!({ "update": { "sessionUpdate": "tool_call", "toolCallId": "c1", "name": "run_command", "kind": "execute", "title": "ls", "status": "in_progress", "rawInput": { "CommandLine": "ls" } } }));
        assert_eq!(e2.len(), 2);
        assert!(matches!(&e2[0], AgentEvent::ItemUpdated { body: ItemBody::Reasoning { streaming: false, .. }, .. }));
        assert!(matches!(&e2[1], AgentEvent::ItemStarted { body: ItemBody::ToolCall { tool: ToolKind::Command, status: ToolStatus::Running, .. }, .. }));

        let e3 = tr.notification("session/update", &json!({ "update": { "sessionUpdate": "tool_call_update", "toolCallId": "c1", "name": "run_command", "kind": "execute", "title": "ls", "status": "completed", "rawOutput": { "output": "ok\n" } } }));
        assert!(matches!(&e3[0], AgentEvent::ItemUpdated { body: ItemBody::ToolCall { status: ToolStatus::Done, output, .. }, .. } if output == "ok\n"));

        let e4 = tr.notification("session/update", &json!({ "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "hi" } } }));
        assert!(matches!(&e4[0], AgentEvent::ItemStarted { body: ItemBody::AssistantMessage { text, streaming: true }, .. } if text == "hi"));

        let e5 = tr.finish_turn(TurnOutcome::Completed);
        assert!(matches!(&e5[0], AgentEvent::ItemUpdated { body: ItemBody::AssistantMessage { text, streaming: false }, .. } if text == "hi"));
        assert!(matches!(&e5[1], AgentEvent::TurnFinished { outcome: TurnOutcome::Completed }));
    }

    #[test]
    fn multiline_command_is_titled_by_its_first_line() {
        let script = "echo \"=== OS & DE ===\"\ncat /etc/os-release\n";
        let update = json!({ "sessionUpdate": "tool_call", "toolCallId": "c", "name": "run_command", "kind": "execute", "title": script, "rawInput": { "CommandLine": script } });
        let ItemBody::ToolCall { tool, title, input, .. } = shown(&update) else { panic!() };
        assert_eq!((tool, title.as_str()), (ToolKind::Command, "echo \"=== OS & DE ===\""));
        assert!(input.contains("cat /etc/os-release"));
        // Without a title, the command line falls back to its first non-empty line too.
        let update = json!({ "sessionUpdate": "tool_call", "toolCallId": "c2", "name": "run_command", "kind": "execute", "title": "\n", "rawInput": { "CommandLine": "\n  cargo test  \necho done\n" } });
        let ItemBody::ToolCall { title, .. } = shown(&update) else { panic!() };
        assert_eq!(title, "cargo test");
    }
}
