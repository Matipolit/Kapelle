//! Antigravity's ACP messages, both ways, as Kapelle's neutral items and events. Pure: the
//! session (`session.rs`) does the talking.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::server::RpcError;
use crate::agent::claude::KAPELLE_PROMPT;
use crate::agent::claude::wire::cut;
use crate::agent::{AgentEvent, Answer, MAX_OUTPUT_BYTES, SessionSpec, TurnOutcome};
use crate::model::{ApprovalState, ItemBody, ModelInfo, ModelOption, PastedImage, PermissionMode, SlashCommand, ToolKind, ToolStatus};

/// Known effort levels in display order.
const EFFORT_ORDER: &[&str] = &["low", "medium", "high", "xhigh", "max"];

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
    let append = match &spec.usage {
        Some(usage) => format!("{KAPELLE_PROMPT}\n\n{}", crate::agent::usage_line(&usage.file, false)),
        None => KAPELLE_PROMPT.to_owned(),
    };
    let mut params = json!({
        "cwd": spec.cwd,
        "mcpServers": [],
        "_meta": { "antigravity": { "systemPrompt": { "append": append } } },
    });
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

/// One session's ACP notifications and requests, translated into Kapelle events.
#[derive(Clone, Debug, Default)]
pub struct Translator {
    /// Unique prefix for message/reasoning keys in this session.
    prefix: String,
    seq: u64,
    /// Currently streaming assistant message `(key, accumulated_text)`.
    message: Option<(String, String)>,
    /// Currently streaming reasoning `(key, accumulated_text)`.
    reasoning: Option<(String, String)>,
    /// Tool calls already started, by `toolCallId`.
    tools: HashSet<String>,
    /// Approvals waiting for the user, by request id string.
    asked: HashMap<String, Asked>,
}

impl Translator {
    pub fn new(prefix: String) -> Translator {
        Translator { prefix, ..Default::default() }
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
                let body = tool_body(update);
                if self.tools.insert(call_id.to_string()) {
                    out.push(AgentEvent::ItemStarted { key, parent: None, body });
                } else {
                    out.push(AgentEvent::ItemUpdated { key, body });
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

    /// Translates a `session/request_permission` request into an `ApprovalAsked` event.
    pub fn permission_request(&mut self, id: &Value, params: &Value) -> Vec<AgentEvent> {
        let mut out = Vec::new();
        self.finish_reasoning(&mut out);
        self.finish_message(&mut out);
        let request = id.to_string();
        let tool_call = &params["toolCall"];
        let name = tool_call["name"].as_str().unwrap_or("tool");
        let input = if !tool_call["rawInput"].is_null() { &tool_call["rawInput"] } else { &tool_call["args"] };
        let summary = tool_call["title"].as_str().filter(|t| !t.is_empty()).map(String::from).unwrap_or_else(|| tool_title(name, input));
        let key = format!("{}-approval-{request}", self.prefix);
        let body = ItemBody::Approval { request: request.clone(), tool: name.to_string(), summary, state: ApprovalState::Pending };
        self.asked.insert(
            request,
            Asked { id: id.clone(), allow_option: permission_option_id(params, true), deny_option: permission_option_id(params, false) },
        );
        out.push(AgentEvent::ApprovalAsked { key, body, input: input.clone() });
        out
    }

    /// Turns the user's answer to a pending approval into a JSON-RPC reply.
    pub fn answer(&mut self, request: &str, answer: &Answer) -> Option<Reply> {
        let Asked { id, allow_option, deny_option } = self.asked.remove(request)?;
        let option = match answer {
            Answer::Allow => allow_option.as_deref(),
            Answer::Deny { .. } | Answer::Questions(_) => deny_option.as_deref(),
        };
        Some(Reply { id, result: permission_result(option) })
    }

    /// Cancels all pending approvals (e.g. when the turn stops).
    pub fn cancel_pending(&mut self) -> Vec<Reply> {
        self.asked.drain().map(|(_, asked)| Reply { id: asked.id, result: permission_result(None) }).collect()
    }
}

fn tool_body(update: &Value) -> ItemBody {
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
    let title = update["title"].as_str().filter(|t| !t.is_empty()).map(String::from).unwrap_or_else(|| tool_title(name, raw_input));
    let input = if raw_input.is_null() { String::new() } else { serde_json::to_string_pretty(raw_input).unwrap_or_default() };
    let output = cut(extract_output(update), MAX_OUTPUT_BYTES);
    let status = match update["status"].as_str() {
        Some("completed") => ToolStatus::Done,
        Some("failed" | "cancelled" | "error") => ToolStatus::Failed,
        _ => ToolStatus::Running,
    };
    ItemBody::ToolCall { tool, title, input, output, status, added: None, removed: None }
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
        if let Some(value) = parameters[field].as_str() {
            return value.to_string();
        }
    }
    tool.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
