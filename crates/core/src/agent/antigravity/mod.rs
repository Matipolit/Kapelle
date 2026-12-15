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

use crate::agent::rpc::{FromServer, RpcError, Server};

#[derive(Clone)]
pub struct AntigravityAdapter {
    program: PathBuf,
    env: Vec<(String, String)>,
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
            env: Vec::new(),
            graces: Graces::default(),
            idle: Duration::from_secs(10 * 60),
            start_wait: Duration::from_secs(30),
            scratch,
            version: env!("CARGO_PKG_VERSION").into(),
            server: Arc::default(),
        }
    }

    /// More environment for the process.
    pub fn env(mut self, key: &str, value: &str) -> AntigravityAdapter {
        self.env.push((key.to_string(), value.to_string()));
        self
    }

    pub fn graces(mut self, graces: Graces) -> AntigravityAdapter {
        self.graces = graces;
        self
    }

    /// Where the runs that aren't conversations, and the shared process, are started.
    pub fn scratch(mut self, folder: PathBuf) -> AntigravityAdapter {
        self.scratch = folder;
        self
    }

    /// How long the shared process lives with no session on it.
    pub fn idle(mut self, idle: Duration) -> AntigravityAdapter {
        self.idle = idle;
        self
    }

    /// How long the process is given to answer when it starts.
    pub fn start_wait(mut self, wait: Duration) -> AntigravityAdapter {
        self.start_wait = wait;
        self
    }

    /// The shared `agy acp` process: the running one, or a new one if there is none or it is ending.
    pub fn server(&self) -> Result<Server, AgentError> {
        let mut shared = self.server.lock().expect("not poisoned");
        if let Some(server) = shared.as_ref().filter(|server| server.is_alive()) {
            return Ok(server.clone());
        }
        let mut command = Command::new(&self.program);
        command.arg("acp").envs(self.env.iter().map(|(key, value)| (key, value)));
        if let Ok(folder) = self.scratch_folder() {
            command.current_dir(folder);
        }
        let server = Server::spawn(command, self.client(), server::Antigravity, self.idle, self.start_wait, self.graces).map_err(|err| self.start_error(err))?;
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

    /// In the stand-in, with a hook that denies its own tools (`hook`) and the `kapelle` ones in
    /// their place.
    fn works_on_other_machines(&self) -> bool {
        true
    }

    /// agy cuts a longer message's end off, the user's question after a handed history with it.
    fn message_bytes(&self) -> Option<usize> {
        Some(MESSAGE_BYTES)
    }

    fn start(&self, spec: SessionSpec, events: UnboundedSender<AgentEvent>) -> Result<SessionHandle, AgentError> {
        // Its own tools would work on this computer: never without the hook. Written on every
        // start, as the stand-in's may have been changed meanwhile.
        if let Some(remote) = &spec.remote {
            hook::install(&spec.cwd, &remote.hook)?;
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
                server.close(session_id, token);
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
                server.close(&session_id, token);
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
                server.close(&session_id, token);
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

/// What agy 1.5.30 keeps of a message, wrapped in its `<USER_REQUEST>`: 192 000 bytes, then
/// `<truncated N bytes>` in place of the rest. Less, to leave room for its wrapping.
const MESSAGE_BYTES: usize = 180_000;

fn said(err: RpcError) -> AgentError {
    AgentError(err.message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::RemoteSession;
    use crate::model::Id;

    fn spec(cwd: &std::path::Path, remote: Option<RemoteSession>) -> SessionSpec {
        SessionSpec {
            cwd: cwd.to_path_buf(),
            model: String::new(),
            options: Default::default(),
            permission_mode: PermissionMode::Ask,
            resume: None,
            fork: false,
            new_session: Id::new(),
            remote,
            usage: None,
            bridge: None,
            tasks: false,
            read_dirs: Vec::new(),
        }
    }

    #[tokio::test]
    async fn a_start_on_another_machine_writes_the_stand_ins_hooks() {
        let dir = tempfile::tempdir().unwrap();
        let adapter = AntigravityAdapter::new("/nonexistent/agy".into()).scratch(dir.path().join("scratch"));
        let stand_in = dir.path().join("stand-in");
        std::fs::create_dir(&stand_in).unwrap();
        let remote = RemoteSession { tools: String::new(), prompt: "You are working on the machine `PC`.".into(), hook: "'/usr/bin/kapelle' --agy-hook".into() };
        let (events, _receiver) = tokio::sync::mpsc::unbounded_channel();
        // Written before agy is looked for: here it isn't there.
        let Err(err) = adapter.start(spec(&stand_in, Some(remote)), events.clone()) else { panic!("agy started") };
        assert_eq!(err.0, "Kapelle looked for `/nonexistent/agy` and didn't find it.");
        let written: Value = serde_json::from_str(&std::fs::read_to_string(stand_in.join(".agents/hooks.json")).unwrap()).unwrap();
        assert_eq!(written, hook::hooks_file("'/usr/bin/kapelle' --agy-hook"));
        // A project on this computer is left as it is.
        let here = dir.path().join("here");
        std::fs::create_dir(&here).unwrap();
        let Err(err) = adapter.start(spec(&here, None), events) else { panic!("agy started") };
        assert_eq!(err.0, "Kapelle looked for `/nonexistent/agy` and didn't find it.");
        assert!(!here.join(".agents").exists());
    }

    #[tokio::test]
    async fn a_stand_in_that_cant_take_the_hooks_isnt_started_in() {
        let dir = tempfile::tempdir().unwrap();
        let adapter = AntigravityAdapter::new("/nonexistent/agy".into()).scratch(dir.path().join("scratch"));
        // `.agents` is a file: no hooks can be written under it.
        std::fs::write(dir.path().join(".agents"), "").unwrap();
        let remote = RemoteSession { tools: String::new(), prompt: String::new(), hook: "'/usr/bin/kapelle' --agy-hook".into() };
        let (events, _receiver) = tokio::sync::mpsc::unbounded_channel();
        let Err(err) = adapter.start(spec(dir.path(), Some(remote)), events) else { panic!("agy started") };
        assert!(err.0.starts_with(&format!("Kapelle couldn't write {}:", dir.path().join(".agents/hooks.json").display())), "{err}");
    }
}
