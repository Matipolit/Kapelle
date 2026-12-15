//! Codex, run as one shared `codex app-server` child (`server`) that every Codex thread of
//! Kapelle's is a thread on, and a second one for the threads of projects on another machine,
//! started with a model catalog that leaves `apply_patch` out. The protocol is in
//! `docs/research/codex-0.172.0-app-server.md`.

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

use crate::agent::rpc::{FromServer, RpcError, Server};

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
    /// The shared process for projects on another machine, once started, and the models of the
    /// catalog it was started with; held while it starts, as its catalog is written first.
    pc_server: Arc<tokio::sync::Mutex<Option<(Server, Vec<String>)>>>,
    /// Where that process's model catalog is written.
    catalog: PathBuf,
    /// Codex's limits, as its process last said them; they outlive the process.
    limits: Arc<watch::Sender<Vec<Limit>>>,
}

impl CodexAdapter {
    /// `program`: `codex`, to be found on `PATH`, or a path to it.
    pub fn new(program: PathBuf) -> CodexAdapter {
        let cache = dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("kapelle");
        let (scratch, catalog) = (cache.join("empty"), cache.join("codex-models.json"));
        CodexAdapter {
            program,
            env: Vec::new(),
            graces: Graces::default(),
            idle: Duration::from_secs(10 * 60),
            start_wait: Duration::from_secs(30),
            scratch,
            version: env!("CARGO_PKG_VERSION").into(),
            server: Arc::default(),
            pc_server: Arc::default(),
            catalog,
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

    /// Where the model catalog of the process for projects on another machine is written.
    pub fn catalog(mut self, file: PathBuf) -> CodexAdapter {
        self.catalog = file;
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
        let server = self.spawn(&[])?;
        *shared = Some(server.clone());
        Ok(server)
    }

    /// The shared process for projects on another machine, for a thread with `model`: as
    /// `server`'s, but started with a model catalog that leaves `apply_patch` out, written first
    /// from `codex debug models`. A thread's `config` can switch off Codex's other tools of this
    /// computer, but not that one.
    ///
    /// A model missing from the running process's catalog would run there on Codex's fallback
    /// metadata, with `apply_patch`: Codex is asked for its catalog again, and if it lists the
    /// model now, the process is started anew with it, or, while threads are on the running one,
    /// the thread is refused until they have ended. A model it still doesn't list goes on the
    /// running process, as a new one wouldn't know it either.
    pub async fn pc_server(&self, model: &str) -> Result<Server, AgentError> {
        let mut shared = self.pc_server.lock().await;
        let running = shared.as_ref().filter(|(server, _)| server.is_alive()).cloned();
        if let Some((server, models)) = &running
            && (model.is_empty() || models.iter().any(|known| known == model))
        {
            return Ok(server.clone());
        }
        let catalog = self.list_catalog().await?;
        let models: Vec<String> = catalog["models"].as_array().into_iter().flatten().filter_map(|listed| listed["slug"].as_str()).map(String::from).collect();
        if let Some((server, _)) = running {
            if !models.iter().any(|listed| listed == model) {
                return Ok(server);
            }
            if server.is_busy() {
                return Err(AgentError(format!(
                    "Codex can't start a thread with `{model}` in a project on another machine yet: Codex's process for those projects was started before it listed that model, \
and other Codex threads on another machine are on it. Kapelle will pick the model up once they have ended."
                )));
            }
        }
        self.write_catalog(&catalog)?;
        // The value is TOML: the path as a string, which JSON's quoting is for any path.
        let server = self.spawn(&["-c".into(), format!("model_catalog_json={}", json!(self.catalog.to_string_lossy()))])?;
        *shared = Some((server.clone(), models));
        Ok(server)
    }

    /// `codex app-server` with `options`, started.
    fn spawn(&self, options: &[String]) -> Result<Server, AgentError> {
        let mut command = Command::new(&self.program);
        command.arg("app-server").args(options).envs(self.env.iter().map(|(key, value)| (key, value)));
        if let Ok(folder) = self.scratch_folder() {
            command.current_dir(folder);
        }
        Server::spawn(command, self.client(), server::Codex::new(self.limits.clone()), self.idle, self.start_wait, self.graces).map_err(|err| self.start_error(err))
    }

    /// Codex's model catalog without `apply_patch`, from `codex debug models`; given as long as
    /// the process is to answer when it starts.
    async fn list_catalog(&self) -> Result<Value, AgentError> {
        let mut command = Command::new(&self.program);
        command.args(["debug", "models"]).envs(self.env.iter().map(|(key, value)| (key, value))).stdin(std::process::Stdio::null()).kill_on_drop(true);
        if let Ok(folder) = self.scratch_folder() {
            command.current_dir(folder);
        }
        let output = match tokio::time::timeout(self.start_wait, command.output()).await {
            Ok(output) => output.map_err(|err| self.start_error(err))?,
            Err(_) => return Err(AgentError(format!("`codex debug models` didn't answer in {} s.", self.start_wait.as_secs_f32()))),
        };
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr).lines().rev().find(|line| !line.trim().is_empty()).unwrap_or_default().trim().to_string();
            return Err(AgentError(format!("`codex debug models` failed ({}): {said}", output.status)));
        }
        let catalog = serde_json::from_slice(&output.stdout).map_err(|err| err.to_string()).and_then(|listed| wire::catalog_without_apply_patch(&listed)).map_err(|why| {
            AgentError(format!(
                "Codex can't work in a project on another machine here: its model catalog (`codex debug models`) isn't as Kapelle knows it, \
so Kapelle can't take its `apply_patch` tool away ({why})."
            ))
        })?;
        Ok(catalog)
    }

    /// `catalog` written to `catalog`.
    fn write_catalog(&self, catalog: &Value) -> Result<(), AgentError> {
        let unwritten = |err: std::io::Error| AgentError(format!("Kapelle couldn't write Codex's model catalog to {}: {err}", self.catalog.display()));
        if let Some(folder) = self.catalog.parent() {
            std::fs::create_dir_all(folder).map_err(unwritten)?;
        }
        // Written aside and moved in place: a process starting meanwhile never reads half of it.
        let aside = self.catalog.with_extension(format!("json.{}", std::process::id()));
        std::fs::write(&aside, serde_json::to_vec(catalog).expect("JSON")).map_err(unwritten)?;
        std::fs::rename(&aside, &self.catalog).map_err(unwritten)?;
        Ok(())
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

    /// On its own process (`pc_server`), with the `kapelle` tools in place of its own.
    fn works_on_other_machines(&self) -> bool {
        true
    }

    /// It is told to approve the `kapelle` tools itself (`default_tools_approval_mode`): it can't
    /// say which of them it would ask about.
    fn asks_about_tools(&self) -> bool {
        false
    }

    fn start(&self, spec: SessionSpec, events: UnboundedSender<AgentEvent>) -> Result<SessionHandle, AgentError> {
        let (commands, receiver) = tokio::sync::mpsc::unbounded_channel();
        if spec.remote.is_none() {
            let server = self.server()?;
            session::spawn(server, spec, receiver, events, self.graces);
            return Ok(SessionHandle::new(commands));
        }
        // Its process may have to be started, its catalog written first: the session's commands
        // wait meanwhile, and a process that can't be had ends the session, saying why, as a
        // session that never began.
        let adapter = self.clone();
        tokio::spawn(async move {
            match adapter.pc_server(&spec.model).await {
                Ok(server) => session::spawn(server, spec, receiver, events, adapter.graces),
                Err(err) => {
                    let _ = events.send(AgentEvent::NotStarted { reason: err.0 });
                    let _ = events.send(AgentEvent::Exited { detail: String::new() });
                }
            }
        });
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
            let (opened, mut events, token) = server.open("thread/start", wire::title_params(&cwd, &request), None).await.map_err(said)?;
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
            server.close(&thread, token);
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
fn said(err: RpcError) -> AgentError {
    AgentError(err.message)
}
