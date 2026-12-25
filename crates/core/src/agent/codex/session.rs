//! One Kapelle session: a thread on the shared app-server, its messages turned into events and
//! the session's commands into requests, until it is closed or the process is gone.

use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::{Instant, sleep_until};

use crate::agent::rpc::{FromServer, NOT_HANDLED, RpcError, Server, Token};
use super::wire::{self, Translator};
use crate::agent::{AgentEvent, Graces, SessionCommand, SessionSpec, TurnOutcome};
use crate::model::PermissionMode;

/// What a request made on the side came back with.
enum Done {
    /// `turn/start` failed: the turn never began.
    TurnRefused(RpcError),
}

/// Starts the session's task.
pub(super) fn spawn(server: Server, spec: SessionSpec, commands: UnboundedReceiver<SessionCommand>, events: UnboundedSender<AgentEvent>, graces: Graces) {
    crate::task::spawn(run(server, spec, commands, events, graces));
}

async fn run(server: Server, spec: SessionSpec, mut commands: UnboundedReceiver<SessionCommand>, events: UnboundedSender<AgentEvent>, graces: Graces) {
    let (spec_mode, spec_review) = (spec.permission_mode, spec.review);
    // While the thread opens, a stop or a close is heard; the rest waits for it.
    let opener = server.clone();
    let open = async move { opener.open(wire::open_method(&spec), wire::thread_params(&spec), None).await };
    tokio::pin!(open);
    let mut waiting: Vec<SessionCommand> = Vec::new();
    let opened = loop {
        tokio::select! {
            opened = &mut open => break opened,
            command = commands.recv() => match command {
                Some(SessionCommand::Close) | None => {
                    // The thread, if it opens after all, is dropped when its first message
                    // finds no one to take it.
                    let _ = events.send(AgentEvent::Exited { detail: String::new() });
                    return;
                }
                // Nothing has started: the message that was to start a turn goes, and the turn
                // is over.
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
    let (mode, review) = (spec_mode, spec_review);
    let thread = result["thread"]["id"].as_str().unwrap_or_default().to_string();
    let _ = events.send(AgentEvent::SessionStarted { session: thread.clone() });
    let (done_tx, done) = unbounded_channel::<Done>();
    let mut session = Session {
        server,
        thread: thread.clone(),
        token,
        events,
        graces,
        translator: Translator::of(&thread),
        done_tx,
        stop_by: None,
        starting: 0,
        stop_wanted: false,
        abandoned: None,
        mode,
        review,
        approvals: Some(wire::approvals(mode, review)),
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

struct Session {
    server: Server,
    thread: String,
    token: Token,
    events: UnboundedSender<AgentEvent>,
    graces: Graces,
    translator: Translator,
    done_tx: UnboundedSender<Done>,
    /// When a stop that was asked for must have ended the turn.
    stop_by: Option<Instant>,
    /// Turns asked for that haven't said they began.
    starting: usize,
    /// A stop asked for before the turn had said its id.
    stop_wanted: bool,
    /// The turn Kapelle gave up waiting on: nothing more of it is told.
    abandoned: Option<String>,
    mode: PermissionMode,
    /// Whether its edits are to be reviewed from its next turn on.
    review: bool,
    /// When it was last told to ask; `None`: it may not have taken it.
    approvals: Option<&'static str>,
}

impl Session {
    /// Until the session ends: what it ended with.
    async fn run(&mut self, mut commands: UnboundedReceiver<SessionCommand>, mut from_server: UnboundedReceiver<FromServer>, mut done: UnboundedReceiver<Done>) -> String {
        loop {
            tokio::select! {
                message = from_server.recv() => match message {
                    Some(FromServer::Notification { method, params }) => self.notification(&method, &params),
                    Some(FromServer::Request { id, method, params }) => self.request(id, &method, &params),
                    Some(FromServer::Gone { detail }) => return detail,
                    // Dropped by the server: it is gone.
                    None => return String::new(),
                },
                command = commands.recv() => {
                    if let Some(detail) = self.command(command) {
                        return detail;
                    }
                },
                Some(done) = done.recv() => match done {
                    Done::TurnRefused(err) => {
                        self.starting = self.starting.saturating_sub(1);
                        self.stop_by = None;
                        self.approvals = None;
                        self.send(AgentEvent::TurnFinished { outcome: TurnOutcome::Failed(err.message) });
                    }
                },
                _ = sleep_until(self.stop_by.unwrap_or_else(Instant::now)), if self.stop_by.is_some() => self.give_up_on_the_turn(),
            }
        }
    }

    fn send(&self, event: AgentEvent) {
        let _ = self.events.send(event);
    }

    /// Whether a message of Codex's belongs to the turn Kapelle gave up on.
    fn of_abandoned(&self, params: &Value) -> bool {
        let turn = params["turnId"].as_str().or(params["turn"]["id"].as_str());
        self.abandoned.is_some() && turn == self.abandoned.as_deref()
    }

    fn notification(&mut self, method: &str, params: &Value) {
        if self.of_abandoned(params) {
            if method == "turn/completed" {
                self.abandoned = None;
            }
            return;
        }
        for event in self.translator.notification(method, params) {
            match event {
                AgentEvent::TurnFinished { .. } => self.stop_by = None,
                AgentEvent::TurnStarted => {
                    self.starting = self.starting.saturating_sub(1);
                    if std::mem::take(&mut self.stop_wanted) {
                        self.interrupt();
                    }
                }
                _ => {}
            }
            self.send(event);
        }
    }

    fn request(&mut self, id: Value, method: &str, params: &Value) {
        // What the turn given up on still asks is declined unseen.
        if self.of_abandoned(params) {
            match wire::refusal(method) {
                Some(result) => self.server.respond(id, result),
                None if wire::kapelle_asks(method) => self.server.respond(id, json!({ "decision": "decline" })),
                None => self.server.respond_error(id, NOT_HANDLED, "Kapelle doesn't handle this request"),
            }
            return;
        }
        if !wire::kapelle_asks(method) {
            match wire::refusal(method) {
                Some(result) => self.server.respond(id.clone(), result),
                None => self.server.respond_error(id.clone(), NOT_HANDLED, "Kapelle doesn't handle this request"),
            }
        }
        for event in self.translator.request(&id, method, params) {
            self.send(event);
        }
    }

    /// A command of Kapelle's; `Some` when the session ends with it.
    fn command(&mut self, command: Option<SessionCommand>) -> Option<String> {
        match command {
            Some(SessionCommand::User { text, images }) => {
                self.starting += 1;
                let approvals = wire::approvals(self.mode, self.review);
                let changed = (self.approvals != Some(approvals)).then_some(approvals);
                self.approvals = Some(approvals);
                let (server, done_tx, params) = (self.server.clone(), self.done_tx.clone(), wire::turn_params(&self.thread, &text, &images, changed));
                crate::task::spawn(async move {
                    if let Err(err) = server.call("turn/start", params).await {
                        let _ = done_tx.send(Done::TurnRefused(err));
                    }
                });
            }
            Some(SessionCommand::Stop) => {
                if self.translator.turn().is_some() {
                    self.interrupt();
                } else if self.starting > 0 {
                    self.stop_wanted = true;
                } else {
                    // The turn already ended: nothing to stop.
                    return None;
                }
                self.stop_by = Some(Instant::now() + self.graces.stop);
            }
            // With its next turn's start.
            Some(SessionCommand::Review(on)) => self.review = on,
            Some(SessionCommand::Answer { request, answer }) => {
                if let Some(reply) = self.translator.answer(&request, &answer) {
                    self.server.respond(reply.id, reply.result);
                    // A subagent's approval steers the subagent's turn.
                    if let (Some(message), Some(turn)) = (reply.steer, self.translator.turn_of(reply.thread.as_deref())) {
                        let input = json!([{ "type": "text", "text": message, "text_elements": [] }]);
                        let thread = reply.thread.as_deref().unwrap_or(&self.thread);
                        self.server.send("turn/steer", json!({ "threadId": thread, "input": input, "expectedTurnId": turn }));
                    }
                }
            }
            Some(SessionCommand::Close) | None => {
                // Its turn ends with it, as a Claude Code process's does. Its subagents may
                // outlive it: what they still ask nobody will answer.
                for reply in self.translator.withdraw_subagents() {
                    self.server.respond(reply.id, reply.result);
                }
                self.interrupt();
                self.server.close(&self.thread, self.token);
                return Some(String::new());
            }
        }
        None
    }

    /// Asks Codex to end the running turn, if there is one.
    fn interrupt(&self) {
        if let Some(turn) = self.translator.turn() {
            self.server.send("turn/interrupt", json!({ "threadId": self.thread, "turnId": turn }));
        }
    }

    /// Codex didn't end the turn when asked: Kapelle stops waiting on it, and hears no more of it.
    fn give_up_on_the_turn(&mut self) {
        self.stop_by = None;
        self.stop_wanted = false;
        self.starting = 0;
        self.abandoned = self.translator.turn().map(String::from);
        self.translator.notification("turn/completed", &json!({ "turn": { "status": "interrupted" } }));
        self.send(AgentEvent::TurnFinished { outcome: TurnOutcome::Stopped });
    }
}
