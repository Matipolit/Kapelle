//! Codex, run as one shared `codex app-server` child (`server`) that every Codex thread of
//! Kapelle's is a thread on. The protocol is in `docs/research/codex-0.172.0-app-server.md`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::process::Command;
use tokio::sync::mpsc::UnboundedSender;

use crate::agent::{Adapter, AgentError, AgentEvent, Graces, Reply, SessionHandle, SessionSpec, TextRequest};
use crate::model::{ModelInfo, PermissionMode, SlashCommand};

#[doc(hidden)]
pub mod server;
mod session;
pub mod wire;

use server::Server;

#[derive(Clone)]
pub struct CodexAdapter {
    program: PathBuf,
    env: Vec<(String, String)>,
    graces: Graces,
    /// How long the shared process lives with no thread on it.
    idle: Duration,
    /// Where the runs that aren't conversations are started.
    scratch: PathBuf,
    /// Kapelle's version, as `initialize` says it.
    version: String,
    /// The shared process, once started.
    server: Arc<Mutex<Option<Server>>>,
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
            scratch,
            version: env!("CARGO_PKG_VERSION").into(),
            server: Arc::default(),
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
        let server = Server::spawn(command, self.client(), self.idle, self.graces).map_err(|err| self.start_error(err))?;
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
    fn provider(&self) -> &'static str {
        "codex"
    }

    fn name(&self) -> &'static str {
        "Codex"
    }

    fn permission_modes(&self) -> Vec<PermissionMode> {
        vec![PermissionMode::FullAccess, PermissionMode::Ask]
    }

    fn start(&self, spec: SessionSpec, events: UnboundedSender<AgentEvent>) -> Result<SessionHandle, AgentError> {
        let server = self.server()?;
        let (commands, receiver) = tokio::sync::mpsc::unbounded_channel();
        session::spawn(server, spec, receiver, events, self.graces);
        Ok(SessionHandle::new(commands))
    }

    fn describe(&self) -> Reply<(String, Vec<ModelInfo>)> {
        Box::pin(async { Err(AgentError("Codex isn't described yet".into())) })
    }

    fn commands(&self, _cwd: PathBuf) -> Reply<Vec<SlashCommand>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn generate_text(&self, _request: TextRequest) -> Reply<String> {
        Box::pin(async { Err(AgentError("Codex titles aren't there yet".into())) })
    }
}
