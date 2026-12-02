//! Codex, run as one shared `codex app-server` child (`server`) that every Codex thread of
//! Kapelle's is a thread on. The protocol is in `docs/research/codex-0.172.0-app-server.md`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::process::Command;
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::watch;

use crate::agent::{Adapter, AgentError, AgentEvent, Graces, Reply, SessionHandle, SessionSpec, TextRequest};
use crate::model::{ModelInfo, PermissionMode, SlashCommand};
use crate::usage::Limit;

#[doc(hidden)]
pub mod server;
mod session;
pub mod wire;

use server::{FromServer, Server};

#[derive(Clone)]
pub struct CodexAdapter {
    program: PathBuf,
    env: Vec<(String, String)>,
    graces: Graces,
    /// How long the shared process lives with no thread on it.
    idle: Duration,
    /// How long it is given to answer `initialize`.
    start_wait: Duration,
    /// Where the runs that aren't conversations are started.
    scratch: PathBuf,
    /// Kapelle's version, as `initialize` says it.
    version: String,
    /// The shared process, once started.
    server: Arc<Mutex<Option<Server>>>,
    /// Codex's limits, as its process last said them; they outlive the process.
    limits: Arc<watch::Sender<Vec<Limit>>>,
}

impl CodexAdapter {
    /// `program`: `codex`, to be found on `PATH`, or a path to it.
    pub fn new(program: PathBuf) -> CodexAdapter {
        let scratch = dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("kapelle").join("empty");
        CodexAdapter {
            program,
            env: Vec::new(),
            graces: Graces::default(),
            idle: Duration::from_secs(10 * 60),
            start_wait: Duration::from_secs(30),
            scratch,
            version: env!("CARGO_PKG_VERSION").into(),
            server: Arc::default(),
            limits: Arc::new(watch::Sender::new(Vec::new())),
        }
    }

    /// More environment for the process.
    pub fn env(mut self, key: &str, value: &str) -> CodexAdapter {
        self.env.push((key.to_string(), value.to_string()));
        self
    }

    pub fn graces(mut self, graces: Graces) -> CodexAdapter {
        self.graces = graces;
        self
    }

    /// How long the shared process lives with no thread on it.
    pub fn idle(mut self, idle: Duration) -> CodexAdapter {
        self.idle = idle;
        self
    }

    /// How long the process is given to answer when it starts.
    pub fn start_wait(mut self, wait: Duration) -> CodexAdapter {
        self.start_wait = wait;
        self
    }

    /// The folder the runs that aren't conversations are started in.
    pub fn scratch(mut self, folder: PathBuf) -> CodexAdapter {
        self.scratch = folder;
        self
    }

    /// Kapelle's version, as Codex is told it.
    pub fn version(mut self, version: &str) -> CodexAdapter {
        self.version = version.into();
        self
    }

    /// The shared process: the running one, or a new one if there is none or it is ending.
    /// Must be called inside a tokio runtime.
    pub fn server(&self) -> Result<Server, AgentError> {
        let mut shared = self.server.lock().expect("not poisoned");
        if let Some(server) = shared.as_ref().filter(|server| server.is_alive()) {
            return Ok(server.clone());
        }
        let mut command = Command::new(&self.program);
        command.arg("app-server").envs(self.env.iter().map(|(key, value)| (key, value)));
        if let Ok(folder) = self.scratch_folder() {
            command.current_dir(folder);
        }
        let server = Server::spawn(command, self.client(), self.idle, self.start_wait, self.graces, self.limits.clone()).map_err(|err| self.start_error(err))?;
        *shared = Some(server.clone());
        Ok(server)
    }

    /// What `initialize` says of Kapelle.
    fn client(&self) -> Value {
        json!({
            "clientInfo": { "name": "kapelle", "title": "Kapelle", "version": self.version },
            "capabilities": { "optOutNotificationMethods": ["remoteControl/status/changed"] },
        })
    }

    /// That folder, made if it wasn't there.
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

impl Adapter for CodexAdapter {
    fn limits(&self) -> Option<watch::Receiver<Vec<Limit>>> {
        Some(self.limits.subscribe())
    }

    fn provider(&self) -> &'static str {
        "codex"
    }

    fn name(&self) -> &'static str {
        "Codex"
    }

    fn permission_modes(&self) -> Vec<PermissionMode> {
        vec![PermissionMode::FullAccess, PermissionMode::Ask]
    }

    /// Not yet: its own tools can't all be put aside per thread (`apply_patch`).
    fn works_on_other_machines(&self) -> bool {
        false
    }

    fn start(&self, spec: SessionSpec, events: UnboundedSender<AgentEvent>) -> Result<SessionHandle, AgentError> {
        // Its own tools would work here, in the project's empty stand-in, not on the machine.
        if spec.remote.is_some() {
            return Err(AgentError("Codex doesn't work in projects on another machine yet; pick a Claude model for this thread.".into()));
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
            let account = wire::account(&server.call("account/read", json!({ "refreshToken": false })).await.map_err(said)?)?;
            let mut models = Vec::new();
            let mut cursor = Value::Null;
            loop {
                let page = server.call("model/list", json!({ "cursor": cursor })).await.map_err(said)?;
                models.extend(wire::models(&page));
                match page["nextCursor"].as_str() {
                    Some(next) if !next.is_empty() => cursor = json!(next),
                    _ => break,
                }
            }
            Ok((account, models))
        })
    }

    fn commands(&self, cwd: PathBuf) -> Reply<Vec<SlashCommand>> {
        let adapter = self.clone();
        Box::pin(async move {
            let server = adapter.server()?;
            Ok(wire::skills(&server.call("skills/list", json!({ "cwds": [cwd] })).await.map_err(said)?))
        })
    }

    fn generate_text(&self, request: TextRequest) -> Reply<String> {
        let adapter = self.clone();
        Box::pin(async move {
            let server = adapter.server()?;
            let cwd = adapter.scratch_folder().map_err(|err| AgentError(format!("Kapelle couldn't make {}: {err}", adapter.scratch.display())))?.to_path_buf();
            let (opened, mut events, token) = server.open("thread/start", wire::title_params(&cwd, &request)).await.map_err(said)?;
            let thread = opened["thread"]["id"].as_str().unwrap_or_default().to_string();
            let turn = json!({ "threadId": thread, "effort": "low", "input": [{ "type": "text", "text": request.input, "text_elements": [] }] });
            let answer = async {
                server.call("turn/start", turn).await.map_err(said)?;
                let mut text = String::new();
                while let Some(message) = events.recv().await {
                    match message {
                        FromServer::Notification { method, params } if method == "item/completed" && params["item"]["type"] == "agentMessage" => {
                            text = params["item"]["text"].as_str().unwrap_or_default().to_string();
                        }
                        FromServer::Notification { method, params } if method == "turn/completed" => {
                            if params["turn"]["status"] == "failed" {
                                let message = params["turn"]["error"]["message"].as_str().unwrap_or("Codex's turn failed");
                                return Err(AgentError(message.to_string()));
                            }
                            return Ok(text);
                        }
                        FromServer::Gone { detail } => return Err(AgentError(if detail.is_empty() { "Codex ended".into() } else { detail })),
                        _ => {}
                    }
                }
                Err(AgentError("Codex ended".into()))
            };
            let answer = tokio::time::timeout(ONE_OFF, answer).await.unwrap_or_else(|_| Err(AgentError("Codex took too long".into())));
            server.drop_thread(&thread, token);
            let text = answer?.trim().to_string();
            if text.is_empty() {
                return Err(AgentError("Codex gave no text".into()));
            }
            Ok(text)
        })
    }
}

/// How long a piece of text outside any conversation may take.
const ONE_OFF: Duration = Duration::from_secs(120);

/// An error Codex answered, in words for the user.
fn said(err: server::RpcError) -> AgentError {
    AgentError(err.message)
}
