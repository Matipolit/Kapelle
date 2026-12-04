//! Google Antigravity, run as one shared `agy acp` child (`server`) that every Antigravity thread
//! of Kapelle's is a session on.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::process::Command;
use tokio::sync::mpsc::UnboundedSender;

use crate::agent::{Adapter, AgentError, AgentEvent, Graces, Reply, SessionHandle, SessionSpec, TextRequest};
use crate::model::{ModelInfo, PermissionMode, SlashCommand};

pub mod hook;
#[doc(hidden)]
pub mod server;
mod session;
pub mod wire;

use server::{FromServer, Server};

#[derive(Clone)]
pub struct AntigravityAdapter {
    program: PathBuf,
    graces: Graces,
    /// How long the shared process lives with no session on it.
    idle: Duration,
    /// How long it is given to answer `initialize`.
    start_wait: Duration,
    /// Where the runs that aren't conversations are started.
    scratch: PathBuf,
    /// Kapelle's version, as `initialize` says it.
    version: String,
    /// The shared process, once started.
    server: Arc<Mutex<Option<Server>>>,
}

impl AntigravityAdapter {
    /// `program`: `agy`, to be found on `PATH`, or a path to it.
    pub fn new(program: PathBuf) -> AntigravityAdapter {
        let scratch = dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("kapelle").join("empty");
        AntigravityAdapter {
            program,
            graces: Graces::default(),
            idle: Duration::from_secs(10 * 60),
            start_wait: Duration::from_secs(30),
            scratch,
            version: env!("CARGO_PKG_VERSION").into(),
            server: Arc::default(),
        }
    }

    pub fn graces(mut self, graces: Graces) -> AntigravityAdapter {
        self.graces = graces;
        self
    }

    /// How long the shared process lives with no session on it.
    pub fn idle(mut self, idle: Duration) -> AntigravityAdapter {
        self.idle = idle;
        self
    }

    /// The shared `agy acp` process: the running one, or a new one if there is none or it is ending.
    pub fn server(&self) -> Result<Server, AgentError> {
        let mut shared = self.server.lock().expect("not poisoned");
        if let Some(server) = shared.as_ref().filter(|server| server.is_alive()) {
            return Ok(server.clone());
        }
        let mut command = Command::new(&self.program);
        command.arg("acp");
        if let Ok(folder) = self.scratch_folder() {
            command.current_dir(folder);
        }
        let server = Server::spawn(command, self.client(), self.idle, self.start_wait, self.graces).map_err(|err| self.start_error(err))?;
        *shared = Some(server.clone());
        Ok(server)
    }

    fn client(&self) -> Value {
        json!({
            "protocolVersion": 1,
            "clientInfo": { "name": "kapelle", "title": "Kapelle", "version": self.version },
            "clientCapabilities": {},
        })
    }

    fn scratch_folder(&self) -> std::io::Result<&std::path::Path> {
        std::fs::create_dir_all(&self.scratch)?;
        Ok(&self.scratch)
    }

    fn start_error(&self, err: std::io::Error) -> AgentError {
        let program = self.program.display();
        AgentError(match err.kind() {
            std::io::ErrorKind::NotFound if self.program.components().count() == 1 => {
                format!("Kapelle looked for `{program}` on PATH and didn't find it.")
            }
            std::io::ErrorKind::NotFound => format!("Kapelle looked for `{program}` and didn't find it."),
            _ => format!("`{program}` couldn't be started: {err}"),
        })
    }
}

impl Adapter for AntigravityAdapter {
    fn provider(&self) -> &'static str {
        "antigravity"
    }

    fn name(&self) -> &'static str {
        "Antigravity"
    }

    fn fetch_limits(&self) -> Option<Reply<Vec<crate::usage::Limit>>> {
        let program = self.program.clone();
        Some(Box::pin(async move {
            crate::usage::fetch_antigravity_limits(&program).await.map_err(AgentError)
        }))
    }

    fn permission_modes(&self) -> Vec<PermissionMode> {
        vec![PermissionMode::FullAccess, PermissionMode::AcceptEdits, PermissionMode::Ask]
    }

    fn works_on_other_machines(&self) -> bool {
        false
    }

    fn start(&self, spec: SessionSpec, events: UnboundedSender<AgentEvent>) -> Result<SessionHandle, AgentError> {
        if spec.remote.is_some() {
            return Err(AgentError("Antigravity doesn't work in projects on another machine yet; pick a Claude model for this thread.".into()));
        }
        let server = self.server()?;
        let (commands, receiver) = tokio::sync::mpsc::unbounded_channel();
        session::spawn(server, spec, receiver, events, self.graces);
        Ok(SessionHandle::new(commands))
    }

    fn describe(&self) -> Reply<(String, Vec<ModelInfo>)> {
        let adapter = self.clone();
        Box::pin(async move {
            let server = adapter.server()?;
            let cwd = adapter.scratch_folder().map_err(|err| AgentError(format!("Kapelle couldn't make {}: {err}", adapter.scratch.display())))?.to_path_buf();
            let (opened, _events, token) = server.open("session/new", json!({ "cwd": cwd, "mcpServers": [] }), None).await.map_err(said)?;
            if let Some(session_id) = opened["sessionId"].as_str() {
                server.drop_session(session_id, token);
            }
            let (account, models) = wire::describe_session(&opened);
            if models.is_empty() {
                return Err(AgentError("Antigravity listed no models; is `agy` signed in?".into()));
            }
            Ok((account, models))
        })
    }

    fn commands(&self, cwd: PathBuf) -> Reply<Vec<SlashCommand>> {
        let adapter = self.clone();
        Box::pin(async move {
            let server = adapter.server()?;
            let (opened, mut events, token) = server.open("session/new", json!({ "cwd": cwd, "mcpServers": [] }), None).await.map_err(said)?;
            let session_id = opened["sessionId"].as_str().unwrap_or_default().to_string();
            let got = tokio::time::timeout(Duration::from_secs(2), async {
                while let Some(message) = events.recv().await {
                    if let FromServer::Notification { method, params } = message
                        && method == "session/update"
                        && params["update"]["sessionUpdate"] == "available_commands_update"
                    {
                        return wire::commands_from_update(&params["update"]);
                    }
                }
                Vec::new()
            })
            .await
            .unwrap_or_default();
            if !session_id.is_empty() {
                server.drop_session(&session_id, token);
            }
            Ok(got)
        })
    }

    fn generate_text(&self, request: TextRequest) -> Reply<String> {
        let adapter = self.clone();
        Box::pin(async move {
            let server = adapter.server()?;
            let cwd = adapter.scratch_folder().map_err(|err| AgentError(format!("Kapelle couldn't make {}: {err}", adapter.scratch.display())))?.to_path_buf();
            let params = json!({
                "cwd": cwd,
                "mcpServers": [],
                "_meta": { "antigravity": { "systemPrompt": { "append": request.instructions } } },
            });
            let (opened, mut events, token) = server.open("session/new", params, None).await.map_err(said)?;
            let session_id = opened["sessionId"].as_str().unwrap_or_default().to_string();
            let (model, _) = wire::resolve_model_and_effort(&request.model, None);
            if !model.is_empty() {
                let _ = server.call("session/set_config_option", json!({ "sessionId": session_id, "configId": "model", "value": model })).await;
            }
            let _ = server.call("session/set_config_option", json!({ "sessionId": session_id, "configId": "thought_level", "value": "low" })).await;
            let prompt_call = server.call("session/prompt", wire::prompt_params(&session_id, &request.input, &[]));
            tokio::pin!(prompt_call);
            let answer = async {
                let mut text = String::new();
                loop {
                    tokio::select! {
                        res = &mut prompt_call => {
                            res.map_err(said)?;
                            return Ok(text);
                        }
                        msg = events.recv() => match msg {
                            Some(FromServer::Notification { method, params }) if method == "session/update" => {
                                if params["update"]["sessionUpdate"] == "agent_message_chunk"
                                    && let Some(chunk) = params["update"]["content"]["text"].as_str()
                                {
                                    text.push_str(chunk);
                                }
                            }
                            Some(FromServer::Request { id, method, params }) if method == "session/request_permission" => {
                                let deny = wire::permission_option_id(&params, false);
                                server.respond(id, wire::permission_result(deny.as_deref()));
                            }
                            Some(FromServer::Gone { detail }) => {
                                return Err(AgentError(if detail.is_empty() { "Antigravity ended".into() } else { detail }));
                            }
                            None => return Err(AgentError("Antigravity ended".into())),
                            _ => {}
                        }
                    }
                }
            };
            let answer = tokio::time::timeout(ONE_OFF, answer).await.unwrap_or_else(|_| Err(AgentError("Antigravity took too long".into())));
            if !session_id.is_empty() {
                server.drop_session(&session_id, token);
            }
            let text = answer?.trim().to_string();
            if text.is_empty() {
                return Err(AgentError("Antigravity gave no text".into()));
            }
            Ok(text)
        })
    }
}

const ONE_OFF: Duration = Duration::from_secs(120);

fn said(err: server::RpcError) -> AgentError {
    AgentError(err.message)
}
