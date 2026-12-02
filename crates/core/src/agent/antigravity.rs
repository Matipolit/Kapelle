//! Google Antigravity, run as its CLI `agy`: one `agy --print` process per turn, in stream-json, the
//! conversation carried on with `--conversation`. Print mode can't ask for approvals, so it runs
//! with full access only.

use std::path::PathBuf;
use std::process::Stdio;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::agent::{Adapter, AgentError, AgentEvent, Reply, SessionCommand, SessionHandle, SessionSpec, TextRequest, TurnOutcome};
use crate::model::{ItemBody, ModelInfo, PermissionMode, SlashCommand, ToolKind, ToolStatus};

#[derive(Clone)]
pub struct AntigravityAdapter {
    program: PathBuf,
    scratch: PathBuf,
}

impl AntigravityAdapter {
    /// `program`: `agy`, to be found on `PATH`, or a path to it.
    pub fn new(program: PathBuf) -> AntigravityAdapter {
        let scratch = dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("kapelle").join("empty");
        AntigravityAdapter { program, scratch }
    }

    fn start_error(&self, err: std::io::Error) -> AgentError {
        let program = self.program.display();
        AgentError(match err.kind() {
            std::io::ErrorKind::NotFound => format!("Kapelle looked for `{program}` and didn't find it."),
            _ => format!("`{program}` couldn't be started: {err}"),
        })
    }

    /// A turn's command: `prompt` said in `cwd`, carrying on `conversation`.
    fn turn(&self, cwd: &std::path::Path, model: &str, conversation: Option<&str>, prompt: &str) -> Command {
        let mut command = Command::new(&self.program);
        command.current_dir(cwd).arg("--output-format").arg("stream-json").arg("--dangerously-skip-permissions");
        if !model.is_empty() {
            command.arg("--model").arg(model);
        }
        if let Some(conversation) = conversation {
            command.arg("--conversation").arg(conversation);
        }
        command.arg(format!("--print={prompt}")).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        command
    }
}

impl Adapter for AntigravityAdapter {
    fn provider(&self) -> &'static str {
        "antigravity"
    }

    fn name(&self) -> &'static str {
        "Antigravity"
    }

    fn permission_modes(&self) -> Vec<PermissionMode> {
        vec![PermissionMode::FullAccess]
    }

    fn works_on_other_machines(&self) -> bool {
        false
    }

    fn start(&self, spec: SessionSpec, events: UnboundedSender<AgentEvent>) -> Result<SessionHandle, AgentError> {
        if spec.remote.is_some() {
            return Err(AgentError("Antigravity doesn't work in projects on another machine yet; pick a Claude model for this thread.".into()));
        }
        let (commands, receiver) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(run(self.clone(), spec, receiver, events));
        Ok(SessionHandle::new(commands))
    }

    fn describe(&self) -> Reply<(String, Vec<ModelInfo>)> {
        let adapter = self.clone();
        Box::pin(async move {
            let output = Command::new(&adapter.program).arg("models").stdin(Stdio::null()).output().await.map_err(|err| adapter.start_error(err))?;
            if !output.status.success() {
                return Err(AgentError(format!("`agy models` failed: {}", String::from_utf8_lossy(&output.stderr).trim())));
            }
            let models = String::from_utf8_lossy(&output.stdout)
                .lines()
                .filter_map(|line| line.split_once('\t'))
                .map(|(id, name)| ModelInfo { id: id.trim().into(), name: name.trim().into(), description: String::new(), options: Vec::new() })
                .collect::<Vec<_>>();
            if models.is_empty() {
                return Err(AgentError("Antigravity listed no models; is `agy` signed in?".into()));
            }
            Ok((String::new(), models))
        })
    }

    fn commands(&self, _cwd: PathBuf) -> Reply<Vec<SlashCommand>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn generate_text(&self, request: TextRequest) -> Reply<String> {
        let adapter = self.clone();
        Box::pin(async move {
            std::fs::create_dir_all(&adapter.scratch).map_err(|err| AgentError(format!("Kapelle couldn't make {}: {err}", adapter.scratch.display())))?;
            let prompt = format!("{}\n\n{}", request.instructions, request.input);
            let mut command = adapter.turn(&adapter.scratch, &request.model, None, &prompt);
            command.arg("--disable-slash-commands");
            let output = tokio::time::timeout(std::time::Duration::from_secs(120), command.output())
                .await
                .map_err(|_| AgentError("Antigravity took too long".into()))?
                .map_err(|err| adapter.start_error(err))?;
            let mut text = String::new();
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                if let Ok(event) = serde_json::from_str::<Value>(line)
                    && event["event"] == "result"
                {
                    text = event["result"]["response"].as_str().unwrap_or_default().trim().to_string();
                }
            }
            if text.is_empty() {
                return Err(AgentError("Antigravity gave no text".into()));
            }
            Ok(text)
        })
    }
}

/// A session: a turn's process for each message, one at a time.
async fn run(adapter: AntigravityAdapter, spec: SessionSpec, mut commands: UnboundedReceiver<SessionCommand>, events: UnboundedSender<AgentEvent>) {
    let mut conversation = spec.resume.clone();
    if let Some(conversation) = &conversation {
        let _ = events.send(AgentEvent::SessionStarted { session: conversation.clone() });
    }
    // Keys never repeat in a session, and a resumed one starts again from step 0.
    let start = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or_default();
    let mut turns = 0u32;
    let mut detail = String::new();
    while let Some(command) = commands.recv().await {
        let text = match command {
            SessionCommand::User { text, .. } => text,
            SessionCommand::Close => break,
            SessionCommand::Stop | SessionCommand::Answer { .. } => continue,
        };
        turns += 1;
        let prefix = format!("{start}-{turns}");
        let mut child = match adapter.turn(&spec.cwd, &spec.model, conversation.as_deref(), &text).spawn() {
            Ok(child) => child,
            Err(err) => {
                detail = adapter.start_error(err).0;
                break;
            }
        };
        let _ = events.send(AgentEvent::TurnStarted);
        let mut lines = BufReader::new(child.stdout.take().expect("piped")).lines();
        let mut turn = Turn { prefix, texts: Default::default(), finished: None };
        let mut closing = false;
        loop {
            tokio::select! {
                line = lines.next_line() => match line {
                    Ok(Some(line)) => {
                        let Ok(event) = serde_json::from_str::<Value>(&line) else { continue };
                        if let Some(id) = event[event["event"].as_str().unwrap_or_default()]["conversation_id"].as_str()
                            && conversation.as_deref() != Some(id)
                        {
                            conversation = Some(id.to_string());
                            let _ = events.send(AgentEvent::SessionStarted { session: id.to_string() });
                        }
                        for out in turn.read(&event) {
                            let _ = events.send(out);
                        }
                    }
                    _ => break,
                },
                command = commands.recv() => match command {
                    Some(SessionCommand::Stop) => {
                        let _ = child.start_kill();
                        turn.finished = Some(TurnOutcome::Stopped);
                    }
                    Some(SessionCommand::User { .. } | SessionCommand::Answer { .. }) => {}
                    Some(SessionCommand::Close) | None => {
                        let _ = child.start_kill();
                        turn.finished = Some(TurnOutcome::Stopped);
                        closing = true;
                    }
                },
            }
        }
        let status = child.wait().await;
        let outcome = turn.finished.take().unwrap_or_else(|| {
            TurnOutcome::Failed(match status {
                Ok(status) => format!("Antigravity ended without finishing the turn ({status})"),
                Err(err) => format!("Antigravity ended without finishing the turn: {err}"),
            })
        });
        let _ = events.send(AgentEvent::TurnFinished { outcome });
        if closing {
            break;
        }
    }
    let _ = events.send(AgentEvent::Exited { detail });
}

/// One turn's events, read into Kapelle's.
struct Turn {
    prefix: String,
    /// The messages started so far, by step, with their text.
    texts: std::collections::HashMap<u64, String>,
    finished: Option<TurnOutcome>,
}

impl Turn {
    fn read(&mut self, event: &Value) -> Vec<AgentEvent> {
        let mut out = Vec::new();
        match event["event"].as_str() {
            Some("step_update") => {
                let step = &event["step_update"];
                let index = step["step_index"].as_u64().unwrap_or_default();
                let key = format!("{}-{index}", self.prefix);
                let done = step["state"] != "ACTIVE";
                match step["step_type"].as_str() {
                    Some("agent_response") => {
                        let delta = step["text_delta"].as_str().unwrap_or_default();
                        match self.texts.get_mut(&index) {
                            Some(text) => {
                                text.push_str(delta);
                                if !delta.is_empty() {
                                    out.push(AgentEvent::TextDelta { key: key.clone(), delta: delta.into() });
                                }
                            }
                            None if !delta.is_empty() => {
                                self.texts.insert(index, delta.into());
                                out.push(AgentEvent::ItemStarted { key: key.clone(), parent: None, body: ItemBody::AssistantMessage { text: delta.into(), streaming: true } });
                            }
                            None => {}
                        }
                        if done && let Some(text) = self.texts.get(&index) {
                            out.push(AgentEvent::ItemUpdated { key, body: ItemBody::AssistantMessage { text: text.trim_end().into(), streaming: false } });
                        }
                    }
                    Some("tool") => {
                        let info = &step["tool_info"];
                        let name = info["name"].as_str().or(step["tool_name"].as_str()).unwrap_or("tool").to_string();
                        let parameters = &info["parameters"];
                        let status = match step["state"].as_str() {
                            Some("ACTIVE") => ToolStatus::Running,
                            Some("DONE") => ToolStatus::Done,
                            _ => ToolStatus::Failed,
                        };
                        let body = ItemBody::ToolCall {
                            tool: kind(&name),
                            title: title(&name, parameters),
                            input: serde_json::to_string_pretty(parameters).unwrap_or_default(),
                            output: info["output"].as_str().map(str::to_string).unwrap_or_else(|| if info["output"].is_null() { String::new() } else { info["output"].to_string() }),
                            status,
                            added: None,
                            removed: None,
                        };
                        if self.texts.insert(index, String::new()).is_none() {
                            out.push(AgentEvent::ItemStarted { key: key.clone(), parent: None, body: body.clone() });
                        }
                        if done {
                            out.push(AgentEvent::ItemUpdated { key, body });
                        }
                    }
                    _ => {}
                }
            }
            Some("result") => {
                let result = &event["result"];
                self.finished = Some(match result["status"].as_str() {
                    Some("SUCCESS") => TurnOutcome::Completed,
                    _ => TurnOutcome::Failed(result["error"].as_str().unwrap_or("Antigravity's turn failed").to_string()),
                });
            }
            _ => {}
        }
        out
    }
}

fn kind(tool: &str) -> ToolKind {
    match tool {
        "run_command" | "send_command_input" | "command_status" => ToolKind::Command,
        "view_file" | "view_file_outline" | "view_code_item" | "list_dir" => ToolKind::FileRead,
        "write_to_file" | "replace_file_content" | "multi_replace_file_content" => ToolKind::FileChange,
        "grep_search" | "find_by_name" | "codebase_search" => ToolKind::Search,
        tool if tool.starts_with("browser_") || tool.starts_with("read_url") || tool.starts_with("search_web") => ToolKind::Web,
        _ => ToolKind::Other,
    }
}

/// The row's title: the command, the file, or the tool's name.
fn title(tool: &str, parameters: &Value) -> String {
    for field in ["CommandLine", "AbsolutePath", "TargetFile", "DirectoryPath", "Query", "SearchPath", "Url"] {
        if let Some(value) = parameters[field].as_str() {
            return value.to_string();
        }
    }
    tool.to_string()
}
