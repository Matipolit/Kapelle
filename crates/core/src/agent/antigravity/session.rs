//! One Kapelle session: a session on the shared `agy acp` server, its messages turned into events
//! and the session's commands into ACP requests, until it is closed or the process is gone.

use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::{Instant, sleep_until};

use crate::agent::rpc::{FromServer, NOT_HANDLED, RpcError, Server, Token};
use super::wire::{self, Translator};
use crate::agent::{AgentEvent, Graces, SessionCommand, SessionSpec, TurnOutcome};
use crate::model::PermissionMode;

/// What a `session/prompt` call finished with.
enum Done {
    Turn { id: u64, result: Result<Value, RpcError> },
}

/// Starts the session's task.
pub(super) fn spawn(server: Server, spec: SessionSpec, commands: UnboundedReceiver<SessionCommand>, events: UnboundedSender<AgentEvent>, graces: Graces) {
    crate::task::spawn(run(server, spec, commands, events, graces));
}

async fn run(server: Server, spec: SessionSpec, mut commands: UnboundedReceiver<SessionCommand>, events: UnboundedSender<AgentEvent>, graces: Graces) {
    let opener = server.clone();
    let method = wire::open_method(&spec);
    let params = wire::open_params(&spec);
    let known = spec.resume.clone();
    let folder = spec.cwd.clone();
    let open = async move { opener.open(method, params, known).await };
    tokio::pin!(open);
    let mut waiting: Vec<SessionCommand> = Vec::new();
    let opened = loop {
        tokio::select! {
            opened = &mut open => break opened,
            command = commands.recv() => match command {
                Some(SessionCommand::Close) | None => {
                    let _ = events.send(AgentEvent::Exited { detail: String::new() });
                    return;
                }
                Some(SessionCommand::Stop) => {
                    let before = waiting.len();
                    waiting.retain(|command| !matches!(command, SessionCommand::User { .. }));
                    if waiting.len() != before {
                        let _ = events.send(AgentEvent::TurnFinished { outcome: TurnOutcome::Stopped });
                    }
                }
                Some(command) => waiting.push(command),
            },
        }
    };
    let (result, from_server, token) = match opened {
        Ok(opened) => opened,
        Err(err) if wire::is_missing(&err) => {
            let _ = events.send(AgentEvent::SessionMissing);
            let _ = events.send(AgentEvent::Exited { detail: String::new() });
            return;
        }
        Err(err) => {
            let _ = events.send(AgentEvent::Exited { detail: err.message });
            return;
        }
    };
    let session_id = result["sessionId"].as_str().map(String::from).or_else(|| spec.resume.clone()).unwrap_or_default();
    if session_id.is_empty() {
        let _ = events.send(AgentEvent::Exited { detail: "Antigravity returned no sessionId".into() });
        return;
    }

    // Configure model, effort, and permission mode on the opened session.
    configure_session(&server, &session_id, &spec).await;

    let _ = events.send(AgentEvent::SessionStarted { session: session_id.clone() });
    let start = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or_default();
    let (done_tx, done) = unbounded_channel::<Done>();
    let mut session = Session {
        server,
        session_id,
        token,
        permission_mode: spec.permission_mode,
        events,
        graces,
        translator: Translator::new(format!("agy-{start}")).from_folder(&folder),
        done_tx,
        turn_seq: 0,
        active_turn: None,
        stop_by: None,
    };
    for command in waiting {
        if let Some(detail) = session.command(Some(command)) {
            let _ = session.events.send(AgentEvent::Exited { detail });
            return;
        }
    }
    let detail = session.run(commands, from_server, done).await;
    let _ = session.events.send(AgentEvent::Exited { detail });
}

async fn configure_session(server: &Server, session_id: &str, spec: &SessionSpec) {
    let (model, effort) = wire::resolve_model_and_effort(&spec.model, spec.options.get("effort").map(String::as_str));
    if !model.is_empty() {
        let res = server.call("session/set_config_option", json!({ "sessionId": session_id, "configId": "model", "value": model })).await;
        if res.is_err() {
            // Fallback for any full model id not accepted as a config option.
            let _ = server.call("session/set_model", json!({ "sessionId": session_id, "modelId": spec.model })).await;
        }
    }
    if let Some(effort) = effort {
        let _ = server.call("session/set_config_option", json!({ "sessionId": session_id, "configId": "thought_level", "value": effort })).await;
    }
    let _ = server.call("session/set_config_option", json!({ "sessionId": session_id, "configId": "mode", "value": wire::mode_value(spec.permission_mode) })).await;
}

struct Session {
    server: Server,
    session_id: String,
    token: Token,
    permission_mode: PermissionMode,
    events: UnboundedSender<AgentEvent>,
    graces: Graces,
    translator: Translator,
    done_tx: UnboundedSender<Done>,
    turn_seq: u64,
    active_turn: Option<u64>,
    stop_by: Option<Instant>,
}

impl Session {
    async fn run(&mut self, mut commands: UnboundedReceiver<SessionCommand>, mut from_server: UnboundedReceiver<FromServer>, mut done: UnboundedReceiver<Done>) -> String {
        loop {
            tokio::select! {
                message = from_server.recv() => match message {
                    Some(FromServer::Notification { method, params }) => {
                        if params["update"]["sessionUpdate"] == "tool_call" {
                            let update = &params["update"];
                            log::debug!("antigravity: tool call {} {} {}", update["name"], update["kind"], update["status"]);
                        }
                        for event in self.translator.notification(&method, &params) {
                            self.send(event);
                        }
                    }
                    Some(FromServer::Request { id, method, params }) => self.request(id, &method, &params),
                    Some(FromServer::Gone { detail }) => return detail,
                    None => return String::new(),
                },
                command = commands.recv() => {
                    if let Some(detail) = self.command(command) {
                        return detail;
                    }
                },
                Some(Done::Turn { id, result }) = done.recv() => {
                    if self.active_turn != Some(id) {
                        continue;
                    }
                    self.active_turn = None;
                    self.stop_by = None;
                    let outcome = match result {
                        Ok(val) if val["stopReason"] == "cancelled" => TurnOutcome::Stopped,
                        Ok(_) => TurnOutcome::Completed,
                        Err(err) => TurnOutcome::Failed(err.message),
                    };
                    for event in self.translator.finish_turn(outcome) {
                        self.send(event);
                    }
                },
                _ = sleep_until(self.stop_by.unwrap_or_else(Instant::now)), if self.stop_by.is_some() => {
                    self.give_up_on_the_turn();
                }
            }
        }
    }

    fn send(&self, event: AgentEvent) {
        let _ = self.events.send(event);
    }

    fn request(&mut self, id: Value, method: &str, params: &Value) {
        if method != "session/request_permission" {
            self.server.respond_error(id, NOT_HANDLED, "Kapelle doesn't handle this request");
            return;
        }
        let call = &params["toolCall"];
        log::debug!("antigravity: asked about {} {} {}", call["name"], call["kind"], call["status"]);
        // A task tool never asks the user, in any mode; nothing does in Full access.
        if self.translator.allows_at_once(self.permission_mode, params) {
            let allow = wire::permission_option_id(params, true);
            self.server.respond(id, wire::permission_result(allow.as_deref()));
            return;
        }
        for event in self.translator.permission_request(&id, params) {
            self.send(event);
        }
    }

    fn command(&mut self, command: Option<SessionCommand>) -> Option<String> {
        match command {
            Some(SessionCommand::User { text, images }) => {
                self.turn_seq += 1;
                let id = self.turn_seq;
                self.active_turn = Some(id);
                self.send(AgentEvent::TurnStarted);
                let (server, done_tx, params) = (self.server.clone(), self.done_tx.clone(), wire::prompt_params(&self.session_id, &text, &images));
                crate::task::spawn(async move {
                    let result = server.call("session/prompt", params).await;
                    let _ = done_tx.send(Done::Turn { id, result });
                });
            }
            Some(SessionCommand::Stop) => {
                if self.active_turn.is_none() {
                    return None;
                }
                for reply in self.translator.cancel_pending() {
                    self.server.respond(reply.id, reply.result);
                }
                self.server.notify("session/cancel", json!({ "sessionId": self.session_id }));
                self.stop_by = Some(Instant::now() + self.graces.stop);
            }
            // Its hook asks Kapelle each time, if it was started with it.
            Some(SessionCommand::Review(_)) => {}
            Some(SessionCommand::Answer { request, answer }) => {
                if let Some(reply) = self.translator.answer(&request, &answer) {
                    self.server.respond(reply.id, reply.result);
                }
            }
            Some(SessionCommand::Close) | None => {
                if self.active_turn.is_some() {
                    self.server.notify("session/cancel", json!({ "sessionId": self.session_id }));
                }
                self.server.close(&self.session_id, self.token);
                return Some(String::new());
            }
        }
        None
    }

    fn give_up_on_the_turn(&mut self) {
        self.stop_by = None;
        self.active_turn = None;
        for reply in self.translator.cancel_pending() {
            self.server.respond(reply.id, reply.result);
        }
        for event in self.translator.finish_turn(TurnOutcome::Stopped) {
            self.send(event);
        }
    }
}
