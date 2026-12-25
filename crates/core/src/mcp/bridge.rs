//! The side of the `kapelle` server that the agents start: the bridge, a stdio MCP server that
//! carries a session's JSON-RPC to the service's socket, and the note hook, which asks the service
//! for the notes waiting for a session's agent.

use super::*;

/// `kapelle --mcp-bridge <socket> <token>`, what Claude Code starts as the `kapelle` MCP server:
/// connects to the service, shows the token, then copies stdin to the socket and the socket to
/// stdout until either ends.
pub async fn bridge(socket: &Path, token: &str) -> io::Result<()> {
    let (mut from_service, mut to_service) = UnixStream::connect(socket).await?.into_split();
    to_service.write_all(format!("{token}\n").as_bytes()).await?;
    let up = async {
        tokio::io::copy(&mut tokio::io::stdin(), &mut to_service).await?;
        Ok(())
    };
    let down = async {
        let mut stdout = tokio::io::stdout();
        let mut buf = vec![0; 64 * 1024];
        loop {
            let read = from_service.read(&mut buf).await?;
            if read == 0 {
                return Ok(());
            }
            stdout.write_all(&buf[..read]).await?;
            stdout.flush().await?;
        }
    };
    tokio::select! {
        done = up => done,
        done = down => done,
    }
}

/// `kapelle --review-hook <socket> <token>`, what Antigravity runs before each edit of a session
/// under review: given the hook's JSON `input`, the hook's answer, which the service at `socket`
/// gives the session with `token` once the user has answered. Whatever goes wrong is a denial: no
/// edit lands unseen.
pub async fn review_hook(input: &str, socket: &Path, token: &str) -> String {
    let denied = |why: String| crate::agent::antigravity::hook::verdict_answer(Verdict::No(why)).to_string();
    let Ok(input) = serde_json::from_str::<Value>(input) else { return denied("Kapelle couldn't read the edit, so it was held back.".into()) };
    let call = &input["toolCall"];
    let ask = json!({ "jsonrpc": "2.0", "id": 1, "method": REVIEW, "params": { "call": call["id"], "tool": call["name"], "input": call["args"] } });
    match request(socket, token, &ask).await {
        Ok(answer) if answer["result"]["decision"].is_string() => answer["result"].to_string(),
        Ok(answer) => denied(format!("Kapelle couldn't have the user review this edit: {}", answer["error"]["message"].as_str().unwrap_or("it gave no answer"))),
        Err(err) => denied(format!("Kapelle couldn't be asked about this edit ({err}), and the user reviews every edit.")),
    }
}

/// The answer to `ask`, sent as the session with `token` to the service at `socket`.
async fn request(socket: &Path, token: &str, ask: &Value) -> io::Result<Value> {
    let (read, mut write) = UnixStream::connect(socket).await?.into_split();
    write.write_all(format!("{token}\n{ask}\n").as_bytes()).await?;
    let Some(line) = read_line(&mut BufReader::new(read), MAX_LINE).await? else {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the service closed the connection"));
    };
    serde_json::from_slice(&line).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}

/// How long the hook waits for its notes: past it, they wait in the queue, for after the turn.
pub(super) const NOTES_WAIT: Duration = Duration::from_secs(5);

/// `kapelle --note-hook <socket> <token>`, what Claude Code runs after each tool call of a session
/// that has the `kapelle` server: given the hook's JSON `input`, the hook's answer carrying the
/// notes waiting for the agent (that jobs, or tasks, ended), taken from the service at `socket` as
/// the session with `token`; `None` when there are none, or on anything wrong. A subagent's call
/// gets none: a note is for the agent that started the work.
pub async fn note_hook(input: &str, socket: &Path, token: &str) -> Option<String> {
    let event = notes_wanted(input)?;
    let notes = match tokio::time::timeout(NOTES_WAIT, take_notes(socket, token)).await {
        Ok(Ok(notes)) => notes?,
        Ok(Err(err)) => {
            eprintln!("kapelle: no notes from {}: {err}", socket.display());
            return None;
        }
        Err(_) => return None,
    };
    Some(json!({ "hookSpecificOutput": { "hookEventName": event, "additionalContext": notes } }).to_string())
}

/// The hook's event, if its `input` is one that notes go with: after a tool call of the session's
/// own agent, that succeeded or failed.
pub(super) fn notes_wanted(input: &str) -> Option<String> {
    let input: Value = serde_json::from_str(input).ok()?;
    let event = input["hook_event_name"].as_str().filter(|event| matches!(*event, "PostToolUse" | "PostToolUseFailure"))?;
    input.get("agent_id").is_none_or(Value::is_null).then(|| event.to_owned())
}

/// The notes waiting for the session with `token`, from the service at `socket`.
pub(super) async fn take_notes(socket: &Path, token: &str) -> io::Result<Option<String>> {
    let answer = request(socket, token, &json!({ "jsonrpc": "2.0", "id": 1, "method": NOTES })).await?;
    if let Some(error) = answer.get("error") {
        return Err(io::Error::other(error.to_string()));
    }
    Ok(answer["result"]["notes"].as_str().map(str::to_owned))
}
