//! The shared process of Codex (`codex app-server`) and of Antigravity (`agy acp`) against the
//! fake `codex`, which stands in for both: what the two do alike is tested on each, by the same
//! tests.

/// The tests of what both servers do alike, for the one whose module this is used in. The module
/// says how its server is spoken to: `adapter`, `open`, `resume` and `drop_session`, and the names
/// its protocol has (`KEY`, `NOTIFIED`, `CLOSE`, `TWO`).
macro_rules! what_both_servers_do {
    () => {
        /// The next message for a session, waiting at most two seconds.
        async fn next(receiver: &mut tokio::sync::mpsc::UnboundedReceiver<FromServer>) -> Option<FromServer> {
            tokio::time::timeout(Duration::from_secs(2), receiver.recv()).await.expect("something comes")
        }

        #[tokio::test]
        async fn two_sessions_on_one_process() {
            let dir = tempfile::tempdir().unwrap();
            let log = dir.path().join("log");
            let adapter = adapter(TWO, &log);
            let server = adapter.server().unwrap();
            let (first, mut first_events, _) = open(&server, dir.path()).await.unwrap();
            let (second, mut second_events, _) = open(&adapter.server().unwrap(), dir.path()).await.unwrap();
            assert_eq!((first.as_str(), second.as_str()), ("thr-1", "thr-2"));
            assert_eq!(codex_processes(&log), 1);
            // Each hears only of its own.
            for (events, session) in [(&mut first_events, "thr-1"), (&mut second_events, "thr-2")] {
                match next(events).await {
                    Some(FromServer::Notification { method, params }) => {
                        assert_eq!(method, NOTIFIED);
                        assert_eq!(params[KEY], session);
                    }
                    other => panic!("{other:?}"),
                }
            }
            assert!(first_events.try_recv().is_err() && second_events.try_recv().is_err());
        }

        #[tokio::test]
        async fn a_dead_server_ends_every_session() {
            let dir = tempfile::tempdir().unwrap();
            let log = dir.path().join("log");
            let adapter = adapter("dies", &log);
            let server = adapter.server().unwrap();
            let (_, mut first, _) = open(&server, dir.path()).await.unwrap();
            let (_, mut second, _) = open(&server, dir.path()).await.unwrap();
            for events in [&mut first, &mut second] {
                match next(events).await {
                    Some(FromServer::Gone { detail }) => assert!(detail.contains("boom"), "{detail}"),
                    other => panic!("{other:?}"),
                }
                // Exactly once: the receiver ends after it.
                assert_eq!(next(events).await, None);
            }
            assert!(!server.is_alive());
            assert!(server.call("model/list", json!({})).await.is_err());
            // The next asks for a new process.
            let again = adapter.server().unwrap();
            open(&again, dir.path()).await.unwrap();
            assert_eq!(codex_processes(&log), 2);
        }

        #[tokio::test]
        async fn idle_server_closes() {
            let dir = tempfile::tempdir().unwrap();
            let log = dir.path().join("log");
            let server = adapter(TWO, &log).server().unwrap();
            let (_, _events, token) = open(&server, dir.path()).await.unwrap();
            drop_session(&server, "thr-1", token);
            tokio::time::sleep(CODEX_IDLE + GRACE).await;
            let entries = read_log(&log);
            assert!(entries.iter().any(|entry| entry["eof"] == true), "{entries:?}");
            let lines = codex_lines(&log);
            assert_eq!(lines.last().unwrap()["method"], CLOSE);
            assert_eq!(lines.last().unwrap()["params"][KEY], "thr-1");
            assert!(!server.is_alive());
        }

        #[tokio::test]
        async fn a_dropped_session_leaves_the_next_on_its_thread() {
            // A model change ends one session and resumes the same thread in the next.
            let dir = tempfile::tempdir().unwrap();
            let log = dir.path().join("log");
            let server = adapter(TWO, &log).server().unwrap();
            let (_, mut old, old_token) = open(&server, dir.path()).await.unwrap();
            let (_, mut new, _) = resume(&server, "thr-1").await.unwrap();
            drop_session(&server, "thr-1", old_token);
            match next(&mut new).await {
                Some(FromServer::Notification { method, .. }) => assert_eq!(method, NOTIFIED),
                other => panic!("{other:?}"),
            }
            // The old one hears nothing more, and the program wasn't told to drop the thread.
            while let Ok(message) = old.try_recv() {
                assert!(matches!(message, FromServer::Notification { .. }), "{message:?}");
            }
            assert!(codex_requests(&log).iter().all(|request| request["method"] != CLOSE));
        }

        #[tokio::test]
        async fn a_program_that_never_answers_is_given_up_on() {
            let dir = tempfile::tempdir().unwrap();
            let log = dir.path().join("log");
            let wait = Duration::from_millis(500);
            let adapter = adapter("silent", &log).start_wait(wait);
            let started = std::time::Instant::now();
            let err = tokio::time::timeout(Duration::from_secs(3), open(&adapter.server().unwrap(), dir.path()))
                .await
                .expect("it doesn't wait for ever")
                .err()
                .expect("it fails");
            assert_eq!(err.message, format!("{NAME} didn't answer when it was started (waited 0.5 s)."));
            assert!(started.elapsed() < wait + GRACE * 4, "{:?}", started.elapsed());
        }

        #[tokio::test]
        async fn a_child_holding_stderr_doesnt_hold_the_end() {
            let dir = tempfile::tempdir().unwrap();
            let log = dir.path().join("log");
            let server = adapter("dies_orphan", &log).server().unwrap();
            let (_, mut events, _) = open(&server, dir.path()).await.unwrap();
            let started = std::time::Instant::now();
            match tokio::time::timeout(Duration::from_millis(1500), events.recv()).await.expect("the end is told before the child ends") {
                Some(FromServer::Gone { detail }) => assert!(detail.contains("boom"), "{detail}"),
                other => panic!("{other:?}"),
            }
            assert!(started.elapsed() < Duration::from_millis(1500));
        }

        #[tokio::test]
        async fn missing_program_is_said_plainly() {
            let err = missing().server().err().expect("it fails");
            assert_eq!(err.0, "Kapelle looked for `no-such-program` on PATH and didn't find it.");
        }
    };
}

/// Waits up to two seconds for Kapelle's answer to the fake's request `id`.
async fn answer_to(log: &std::path::Path, id: u64) -> serde_json::Value {
    for _ in 0..200 {
        if let Some(answer) = crate::common::codex_lines(log).into_iter().find(|line| line["id"] == id && line.get("method").is_none()) {
            return answer;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("no answer to {id}");
}

mod codex {
    use std::path::Path;
    use std::time::Duration;

    use kapelle_core::agent::codex::CodexAdapter;
    use kapelle_core::agent::rpc::{FromServer, RpcError, Server, Token};
    use serde_json::{Value, json};
    use tokio::sync::mpsc::UnboundedReceiver;

    use super::answer_to;
    use crate::common::*;

    const NAME: &str = "Codex";
    const KEY: &str = "threadId";
    const NOTIFIED: &str = "thread/status/changed";
    const CLOSE: &str = "thread/unsubscribe";
    const TWO: &str = "two_threads";

    fn adapter(name: &str, log: &Path) -> CodexAdapter {
        fake_codex_adapter(name, log)
    }

    fn missing() -> CodexAdapter {
        CodexAdapter::new("no-such-program".into())
    }

    fn start(cwd: &Path) -> Value {
        json!({ "cwd": cwd, "model": "gpt-6.2-sol" })
    }

    /// A new thread: its name, what comes for it, and its subscription.
    async fn open(server: &Server, cwd: &Path) -> Result<(String, UnboundedReceiver<FromServer>, Token), RpcError> {
        let (opened, events, token) = server.open("thread/start", start(cwd), None).await?;
        Ok((opened["thread"]["id"].as_str().unwrap().to_string(), events, token))
    }

    async fn resume(server: &Server, thread: &str) -> Result<(Value, UnboundedReceiver<FromServer>, Token), RpcError> {
        server.open("thread/resume", json!({ "threadId": thread }), None).await
    }

    fn drop_session(server: &Server, thread: &str, token: Token) {
        server.close(thread, token);
    }

    what_both_servers_do!();

    #[tokio::test]
    async fn initialize_comes_first() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let server = fake_codex_adapter("two_threads", &log).server().unwrap();
        server.open("thread/start", start(dir.path()), None).await.unwrap();
        let lines = codex_lines(&log);
        assert_eq!(lines[0]["method"], "initialize");
        assert_eq!(lines[0]["params"]["clientInfo"]["name"], "kapelle");
        assert_eq!(lines[0]["params"]["clientInfo"]["title"], "Kapelle");
        assert_eq!(lines[0]["params"]["capabilities"]["optOutNotificationMethods"], json!(["remoteControl/status/changed"]));
        assert_eq!(lines[1], json!({ "method": "initialized" }));
        assert_eq!(lines[2]["method"], "thread/start");
        // Codex's JSON-RPC names no version.
        assert!(lines.iter().all(|line| line.get("jsonrpc").is_none()), "{lines:?}");
    }

    #[tokio::test]
    async fn a_subagents_thread_comes_with_its_parents_and_is_cancelled_without_it() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let server = fake_codex_adapter("subagent_orphan", &log).server().unwrap();
        let (thread, mut events, token) = open(&server, dir.path()).await.unwrap();
        server.call("turn/start", json!({ "threadId": thread, "input": [] })).await.unwrap();
        // The subagent's start comes on the parent's receiver.
        match next(&mut events).await {
            Some(FromServer::Notification { method, params }) => {
                assert_eq!(method, "thread/started");
                assert_eq!(params["thread"]["id"], "child-1");
            }
            other => panic!("{other:?}"),
        }
        // Its parent's session goes: what it asks after is answered as cancelled.
        server.close(&thread, token);
        assert_eq!(answer_to(&log, 1001).await["result"], json!({ "decision": "cancel" }));
    }

    #[tokio::test]
    async fn a_subagent_goes_only_to_its_parents_session() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let server = fake_codex_adapter("subagent_two", &log).server().unwrap();
        let (_, mut first, _) = open(&server, dir.path()).await.unwrap();
        let (_, mut second, _) = open(&server, dir.path()).await.unwrap();
        server.call("turn/start", json!({ "threadId": "thr-2", "input": [], "case": "children" })).await.unwrap();
        let mut heard = Vec::new();
        while heard.len() < 3 {
            match next(&mut second).await {
                Some(FromServer::Notification { method, params }) => heard.push((method, params["threadId"].as_str().or(params["thread"]["id"].as_str()).unwrap_or_default().to_string())),
                Some(FromServer::Request { id, params, .. }) => {
                    heard.push(("request".into(), params["threadId"].as_str().unwrap_or_default().to_string()));
                    assert_eq!(id, json!(1002));
                }
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(heard, [("thread/started".to_string(), "child-b".to_string()), ("thread/status/changed".into(), "child-b".into()), ("request".into(), "child-b".into())]);
        // The thread of no session's was refused; the other session heard nothing.
        assert_eq!(answer_to(&log, 1001).await["error"], json!({ "code": -32603, "message": "Kapelle has no such thread" }));
        assert!(first.try_recv().is_err());
    }

    #[tokio::test]
    async fn a_subagents_thread_with_a_session_of_its_own_is_that_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let server = fake_codex_adapter("subagent_two", &log).server().unwrap();
        let (_, mut parent, _) = open(&server, dir.path()).await.unwrap();
        let (_, mut own, token) = open(&server, dir.path()).await.unwrap();
        server.call("turn/start", json!({ "threadId": "thr-2", "input": [], "case": "resumed" })).await.unwrap();
        match next(&mut own).await {
            Some(FromServer::Notification { method, .. }) => assert_eq!(method, "thread/started"),
            other => panic!("{other:?}"),
        }
        // Its session goes: what comes for it after goes to nobody, not to its parent's session.
        server.close("thr-2", token);
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(parent.try_recv().is_err());
    }
}

mod agy {
    use std::path::Path;
    use std::time::Duration;

    use kapelle_core::agent::antigravity::AntigravityAdapter;
    use kapelle_core::agent::rpc::{FromServer, RpcError, Server, Token};
    use serde_json::{Value, json};
    use tokio::sync::mpsc::UnboundedReceiver;

    use super::answer_to;
    use crate::common::*;

    const NAME: &str = "Antigravity";
    const KEY: &str = "sessionId";
    const NOTIFIED: &str = "session/update";
    const CLOSE: &str = "session/close";
    const TWO: &str = "two_sessions";

    fn adapter(name: &str, log: &Path) -> AntigravityAdapter {
        fake_agy_adapter(name, log)
    }

    fn missing() -> AntigravityAdapter {
        AntigravityAdapter::new("no-such-program".into())
    }

    /// A new session: its name, what comes for it, and its subscription.
    async fn open(server: &Server, cwd: &Path) -> Result<(String, UnboundedReceiver<FromServer>, Token), RpcError> {
        let (opened, events, token) = server.open("session/new", json!({ "cwd": cwd, "mcpServers": [] }), None).await?;
        Ok((opened["sessionId"].as_str().unwrap().to_string(), events, token))
    }

    async fn resume(server: &Server, session: &str) -> Result<(Value, UnboundedReceiver<FromServer>, Token), RpcError> {
        server.open("session/resume", json!({ "sessionId": session }), Some(session.to_string())).await
    }

    fn drop_session(server: &Server, session: &str, token: Token) {
        server.close(session, token);
    }

    what_both_servers_do!();

    #[tokio::test]
    async fn initialize_comes_first() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let server = fake_agy_adapter("two_sessions", &log).server().unwrap();
        open(&server, dir.path()).await.unwrap();
        let lines = codex_lines(&log);
        assert_eq!(lines[0]["method"], "initialize");
        assert_eq!(lines[0]["params"]["protocolVersion"], 1);
        assert_eq!(lines[0]["params"]["clientInfo"]["name"], "kapelle");
        assert_eq!(lines[0]["params"]["clientCapabilities"], json!({}));
        // No `initialized` follows, as ACP has none.
        assert_eq!(lines[1]["method"], "session/new");
        // Every line says its JSON-RPC version.
        assert!(lines.iter().all(|line| line["jsonrpc"] == "2.0"), "{lines:?}");
    }

    #[tokio::test]
    async fn a_resumed_session_hears_what_comes_before_the_reply() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let server = fake_agy_adapter("resume", &log).server().unwrap();
        // The reply names no session: it is the one asked for.
        let (opened, mut events, token) = resume(&server, "s-9").await.unwrap();
        assert_eq!(opened, json!({}));
        match next(&mut events).await {
            Some(FromServer::Notification { method, params }) => assert_eq!((method.as_str(), &params["sessionId"]), ("session/update", &json!("s-9"))),
            other => panic!("{other:?}"),
        }
        // And it is that session the server is told to close.
        server.close("s-9", token);
        tokio::time::sleep(CODEX_IDLE + GRACE).await;
        let closed: Vec<Value> = codex_requests(&log).into_iter().filter(|request| request["method"] == "session/close").collect();
        assert_eq!(closed.len(), 1, "{closed:?}");
        assert_eq!(closed[0]["params"], json!({ "sessionId": "s-9" }));
    }

    #[tokio::test]
    async fn a_resume_that_fails_leaves_no_session() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let server = fake_agy_adapter("resume", &log).server().unwrap();
        let err = resume(&server, "s-gone").await.err().expect("it fails");
        assert_eq!(err.message, "session not found");
        // What agy asks of it after is refused, and nothing is there to close.
        assert_eq!(answer_to(&log, 1001).await["error"], json!({ "code": -32603, "message": "Kapelle has no such session" }));
        assert!(codex_requests(&log).iter().all(|request| request["method"] != "session/close"));
        // Answered as agy's JSON-RPC is.
        assert_eq!(answer_to(&log, 1001).await["jsonrpc"], "2.0");
    }

    #[tokio::test]
    async fn a_notification_is_written_without_an_id() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let server = fake_agy_adapter("two_sessions", &log).server().unwrap();
        open(&server, dir.path()).await.unwrap();
        server.notify("session/cancel", json!({ "sessionId": "thr-1" }));
        // In order with what is sent around it.
        server.call("session/close", json!({ "sessionId": "thr-1" })).await.unwrap();
        let lines = codex_lines(&log);
        assert_eq!(lines[lines.len() - 2], json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": "thr-1" } }));
    }
}
