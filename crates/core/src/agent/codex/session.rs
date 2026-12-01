//! One Kapelle session: a thread on the shared app-server, its messages turned into events and
//! the session's commands into requests, until it is closed or the process is gone.

use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::{Instant, sleep_until};

use super::server::{FromServer, RpcError, Server};
use super::wire::{self, Translator};
use crate::agent::{AgentEvent, Graces, SessionCommand, SessionSpec, TurnOutcome};

/// What a request made on the side came back with.
enum Done {
    /// `turn/start` failed: the turn never began.
    TurnRefused(RpcError),
}

/// Starts the session's task.
pub(super) fn spawn(server: Server, spec: SessionSpec, commands: UnboundedReceiver<SessionCommand>, events: UnboundedSender<AgentEvent>, graces: Graces) {
    tokio::spawn(run(server, spec, commands, events, graces));
}

async fn run(server: Server, spec: SessionSpec, mut commands: UnboundedReceiver<SessionCommand>, events: UnboundedSender<AgentEvent>, graces: Graces) {
    // Commands that come meanwhile wait in their channel.
    let (result, mut from_server) = match server.open(wire::open_method(&spec), wire::thread_params(&spec)).await {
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
    let thread = result["thread"]["id"].as_str().unwrap_or_default().to_string();
    let _ = events.send(AgentEvent::SessionStarted { session: thread.clone() });

    let mut translator = Translator::new();
    let (done_tx, mut done) = unbounded_channel::<Done>();
    // When a stop that was asked for must have ended the turn.
    let mut stop_by: Option<Instant> = None;
    // A stop asked for before the turn had said its id.
    let mut stop_wanted = false;
    // The turn Kapelle gave up waiting on: its own end, if it comes, is not told again.
    let mut abandoned: Option<String> = None;
    let detail = loop {
        tokio::select! {
            message = from_server.recv() => match message {
                Some(FromServer::Notification { method, params }) => {
                    if method == "turn/completed" && abandoned.is_some() && params["turn"]["id"].as_str() == abandoned.as_deref() {
                        abandoned = None;
                        continue;
                    }
                    for event in translator.notification(&method, &params) {
                        match event {
                            AgentEvent::TurnFinished { .. } => stop_by = None,
                            AgentEvent::TurnStarted if std::mem::take(&mut stop_wanted) => interrupt(&server, &thread, translator.turn()),
                            _ => {}
                        }
                        let _ = events.send(event);
                    }
                }
                Some(FromServer::Request { id, method, params }) => {
                    if let Some(result) = wire::refusal(&method) {
                        server.respond(id.clone(), result);
                    }
                    for event in translator.request(&id, &method, &params) {
                        let _ = events.send(event);
                    }
                }
                Some(FromServer::Gone { detail }) => break detail,
                // Dropped by the server: it is gone.
                None => break String::new(),
            },
            command = commands.recv() => match command {
                Some(SessionCommand::User { text, images }) => {
                    let (server, done_tx, params) = (server.clone(), done_tx.clone(), wire::turn_params(&thread, &text, &images));
                    tokio::spawn(async move {
                        if let Err(err) = server.call("turn/start", params).await {
                            let _ = done_tx.send(Done::TurnRefused(err));
                        }
                    });
                }
                Some(SessionCommand::Stop) => {
                    match translator.turn() {
                        Some(turn) => interrupt(&server, &thread, Some(turn)),
                        None => stop_wanted = true,
                    }
                    stop_by = Some(Instant::now() + graces.stop);
                }
                Some(SessionCommand::Answer { request, answer }) => {
                    if let Some(reply) = translator.answer(&request, &answer) {
                        server.respond(reply.id, reply.result);
                        if let (Some(message), Some(turn)) = (reply.steer, translator.turn()) {
                            let params = json!({ "threadId": thread, "input": [{ "type": "text", "text": message, "text_elements": [] }], "expectedTurnId": turn });
                            let server = server.clone();
                            tokio::spawn(async move {
                                let _ = server.call("turn/steer", params).await;
                            });
                        }
                    }
                }
                Some(SessionCommand::Close) | None => {
                    server.drop_thread(&thread);
                    break String::new();
                }
            },
            Some(done) = done.recv() => match done {
                Done::TurnRefused(err) => {
                    stop_by = None;
                    let _ = events.send(AgentEvent::TurnFinished { outcome: TurnOutcome::Failed(err.message) });
                }
            },
            _ = sleep_until(stop_by.unwrap_or_else(Instant::now)), if stop_by.is_some() => {
                // Codex didn't end the turn when asked: Kapelle stops waiting on it.
                stop_by = None;
                stop_wanted = false;
                abandoned = translator.turn().map(String::from);
                translator.notification("turn/completed", &json!({ "turn": { "status": "interrupted" } }));
                let _ = events.send(AgentEvent::TurnFinished { outcome: TurnOutcome::Stopped });
            },
        }
    };
    let _ = events.send(AgentEvent::Exited { detail });
}

/// Asks Codex to end the running turn; what it answers doesn't matter, the turn's end does.
fn interrupt(server: &Server, thread: &str, turn: Option<&str>) {
    let Some(turn) = turn else { return };
    let (server, params): (Server, Value) = (server.clone(), json!({ "threadId": thread, "turnId": turn }));
    tokio::spawn(async move {
        let _ = server.call("turn/interrupt", params).await;
    });
}
