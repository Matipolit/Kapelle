//! One connection to the `kapelle` server: the token first, then MCP's JSON-RPC, each tool call a
//! task of its own.

use super::*;

/// One bridge's connection, shared by its reader and its calls.
pub(super) struct Connection {
    token: String,
    /// The tools this connection is offered, as the service said when the token was shown.
    offer: Offer,
    service: UnboundedSender<Internal>,
    writer: tokio::sync::Mutex<OwnedWriteHalf>,
    /// The calls still to be answered, by their request's id as JSON. A cancelled request leaves,
    /// and every one when the connection ends.
    waiting: Mutex<HashMap<String, Waiting>>,
}

/// A call still to be answered.
pub(super) enum Waiting {
    /// A call of one of the eleven, not sent yet: the service is asked whether it may go. Dropped,
    /// it lets go of the service's answer, which the service sees.
    Held { _let_go: oneshot::Sender<()> },
    /// A call of one of the eleven, sent to the thread's machine.
    Pc,
    /// A task tool's call, or `request_secret`'s. Dropped, it lets go of the service's answer,
    /// which the service sees.
    Task { _let_go: oneshot::Sender<()> },
}

pub(super) async fn connection(stream: UnixStream, service: UnboundedSender<Internal>) {
    let (read, write) = stream.into_split();
    let mut reader = BufReader::new(read);
    let token = match tokio::time::timeout(TOKEN_WAIT, read_line(&mut reader, MAX_TOKEN_LINE)).await {
        Ok(Ok(Some(line))) => String::from_utf8_lossy(&line).trim_end_matches('\r').to_owned(),
        Ok(Ok(None)) => return,
        Ok(Err(err)) => return log::warn!("mcp: a connection's first line isn't a token ({err}); closed"),
        Err(_) => return log::warn!("mcp: a connection showed no token in {} s; closed", TOKEN_WAIT.as_secs()),
    };
    let Some(offer) = ask(&service, |reply| Internal::McpHello { token: token.clone(), reply }).await.flatten() else {
        return log::warn!("mcp: a connection showed a token no session has; closed");
    };
    let connection = Arc::new(Connection { token, offer, service, writer: tokio::sync::Mutex::new(write), waiting: Mutex::default() });
    loop {
        match read_line(&mut reader, MAX_LINE).await {
            Ok(Some(line)) => connection.message(&line).await,
            Ok(None) => break,
            Err(err) => {
                log::warn!("mcp: {err}; the connection is closed");
                break;
            }
        }
    }
    // Calls still running can't be answered any more; the service's answers to task tools and held
    // calls are let go of.
    connection.waiting.lock().unwrap().clear();
    let _ = connection.writer.lock().await.shutdown().await;
}

/// The next line, without its newline; `None` at the end. A line over `max` bytes is an error.
pub(super) async fn read_line(reader: &mut BufReader<OwnedReadHalf>, max: usize) -> io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    if (&mut *reader).take(max as u64 + 1).read_until(b'\n', &mut line).await? == 0 {
        return Ok(None);
    }
    if line.last() == Some(&b'\n') {
        line.pop();
    } else if line.len() > max {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("a message over {max} bytes")));
    }
    Ok(Some(line))
}

impl Connection {
    pub(super) async fn message(self: &Arc<Self>, line: &[u8]) {
        if line.iter().all(u8::is_ascii_whitespace) {
            return;
        }
        let message: Value = match serde_json::from_slice(line) {
            Ok(message) => message,
            Err(err) => return self.answer(&Value::Null, Err((PARSE_ERROR, format!("Not JSON: {err}")))).await,
        };
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            // Something else than a request, or a response: nothing is asked of the client.
            if !(message.get("result").is_some() || message.get("error").is_some()) {
                self.answer(&Value::Null, Err((INVALID_REQUEST, "Not a JSON-RPC request.".into()))).await;
            }
            return;
        };
        let params = message.get("params").unwrap_or(&Value::Null);
        // A notification: never answered.
        let Some(id) = message.get("id") else {
            if method == "notifications/cancelled"
                && let Some(request) = params.get("requestId")
            {
                self.cancelled(request).await;
            }
            return;
        };
        let result = match method {
            "initialize" => Ok(initialized(params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": self.offer.tools().collect::<Vec<_>>() })),
            "tools/call" => return self.call(id, params).await,
            REVIEW => {
                let (let_go, gone) = oneshot::channel();
                let key = id.to_string();
                self.waiting.lock().unwrap().insert(key.clone(), Waiting::Held { _let_go: let_go });
                crate::task::spawn(self.clone().run_review(id.clone(), key, params.clone(), gone));
                return;
            }
            NOTES => {
                let notes = ask(&self.service, |reply| Internal::McpNotes { token: self.token.clone(), reply }).await.flatten();
                Ok(json!({ "notes": notes }))
            }
            _ => Err((METHOD_NOT_FOUND, format!("Method not found: {method}"))),
        };
        self.answer(id, result).await;
    }

    /// Starts a `tools/call` on a task of its own.
    pub(super) async fn call(self: &Arc<Self>, id: &Value, params: &Value) {
        let name = params.get("name").and_then(Value::as_str);
        let Some(name) = name.filter(|name| self.offer.offers(name)) else {
            return self.answer(id, Err((INVALID_PARAMS, format!("Unknown tool: {}", name.unwrap_or_default())))).await;
        };
        let input = match params.get("arguments") {
            None | Some(Value::Null) => json!({}),
            Some(arguments) => arguments.clone(),
        };
        let key = id.to_string();
        if is_task_tool(name) {
            let (let_go, gone) = oneshot::channel();
            self.waiting.lock().unwrap().insert(key.clone(), Waiting::Task { _let_go: let_go });
            crate::task::spawn(self.clone().run_task_tool(id.clone(), key, name.to_owned(), input, gone));
        } else {
            let (let_go, gone) = oneshot::channel();
            self.waiting.lock().unwrap().insert(key.clone(), Waiting::Held { _let_go: let_go });
            crate::task::spawn(self.clone().run_call(id.clone(), key, name.to_owned(), input, gone));
        }
    }

    /// Has the service answer a task tool's call, and answers with that if the request is still
    /// waiting. Once `gone`, the request isn't: the service's answer is let go of, and the service
    /// is told to look (what it shows the user for the call, a secret's card, goes).
    pub(super) async fn run_task_tool(self: Arc<Self>, id: Value, key: String, name: String, input: Value, gone: oneshot::Receiver<()>) {
        let asked = ask(&self.service, |reply| Internal::TaskTool { token: self.token.clone(), name, input, reply });
        // The question is dropped with the select: the service's answer is let go of before it looks.
        let answer = tokio::select! {
            answer = asked => Some(answer),
            _ = gone => None,
        };
        let Some(answer) = answer else {
            let _ = self.service.send(Internal::McpLetGo);
            return;
        };
        let result = match answer.unwrap_or_else(|| Err("Kapelle is quitting.".into())) {
            Ok(text) => json!({ "content": [{ "type": "text", "text": text }], "isError": false }),
            Err(message) => tool_error(&message),
        };
        self.answer_call(&id, &key, result).await;
    }

    /// Asks the service about an edit Antigravity is about to make (`REVIEW`), and answers with what
    /// its hook says to that. Once `gone`, the service lets go of it.
    async fn run_review(self: Arc<Self>, id: Value, key: String, params: Value, gone: oneshot::Receiver<()>) {
        let text = |field: &str| params[field].as_str().unwrap_or_default().to_owned();
        let (call, tool) = (text("call"), text("tool"));
        let asked = ask(&self.service, |reply| Internal::McpReview { token: self.token.clone(), call, tool, input: params["input"].clone(), reply });
        let verdict = tokio::select! {
            verdict = asked => verdict.unwrap_or(Verdict::No("Kapelle is quitting.".into())),
            _ = gone => {
                let _ = self.service.send(Internal::McpLetGo);
                return;
            }
        };
        self.answer_call(&id, &key, crate::agent::antigravity::hook::verdict_answer(verdict)).await;
    }

    /// Asks the service where the call goes and whether it may go, makes it there and answers with
    /// its outcome if the request is still waiting. Until the service says it may go, the request
    /// going away (`gone`) ends it, and the service is told to look; once sent, calls that went
    /// away keep waiting for their outcome, which the service is told of.
    pub(super) async fn run_call(self: Arc<Self>, id: Value, key: String, name: String, input: Value, gone: oneshot::Receiver<()>) {
        let route = ask(&self.service, |reply| Internal::McpRoute { token: self.token.clone(), reply }).await;
        let Route { thread, link, dir } = match route.unwrap_or_else(|| Err("Kapelle is quitting.".into())) {
            Ok(route) => route,
            Err(message) => {
                self.answer_call(&id, &key, tool_error(&message)).await;
                return;
            }
        };
        let asked = ask(&self.service, |reply| Internal::McpMayRun { token: self.token.clone(), name: name.clone(), input: input.clone(), reply });
        // The question is dropped with the select: the service's answer is let go of before it looks.
        let may = tokio::select! {
            may = asked => Some(may),
            _ = gone => None,
        };
        let Some(may) = may else {
            let _ = self.service.send(Internal::McpLetGo);
            return;
        };
        let changed = match may.unwrap_or(Verdict::No("Kapelle is quitting.".into())) {
            Verdict::No(message) => {
                self.answer_call(&id, &key, tool_error(&message)).await;
                return;
            }
            Verdict::Go(changed) => changed,
            Verdict::Usual { .. } => None,
        };
        let by_user = changed.is_some();
        let input = changed.unwrap_or(input);
        // It goes: from here on it waits for its outcome. A request gone meanwhile isn't sent.
        match self.waiting.lock().unwrap().get_mut(&key) {
            Some(waiting) => *waiting = Waiting::Pc,
            None => return,
        }
        let (call, outcome) = link.call(Request::Tool { session: thread, dir, name: name.clone(), input: input.to_string() });
        let _ = self.service.send(Internal::ToolCallStarted { thread, call, name: name.clone() });
        let outcome = outcome.await.ok();
        let outcome = if is_unknown_there(&name, outcome.as_ref()) { Some(Outcome::Failed { message: TOO_OLD.into() }) } else { outcome };
        let mut result = call_result(outcome.as_ref());
        // As Claude Code says it of its own.
        if by_user && result["isError"] == false
            && let Some(content) = result["content"].as_array_mut()
        {
            content.push(json!({ "type": "text", "text": CHANGED }));
        }
        let delivered = self.answer_call(&id, &key, result).await;
        let _ = self.service.send(Internal::ToolCallEnded { thread, call, outcome, delivered });
    }

    /// The agent gave up on a call: its answer isn't wanted any more. A task tool's call, and a
    /// call held for the user, let go of the service's answer, which drops what it held for it. A
    /// call sent to the thread's machine goes on, and its end is still heard of; if it waits for a
    /// machine that is away, the agent is told so, in case it still listens.
    pub(super) async fn cancelled(&self, request: &Value) {
        let key = request.to_string();
        {
            let mut waiting = self.waiting.lock().unwrap();
            match waiting.get(&key) {
                None => return,
                Some(Waiting::Task { .. } | Waiting::Held { .. }) => {
                    waiting.remove(&key);
                    return;
                }
                Some(Waiting::Pc) => {}
            }
        }
        match ask(&self.service, |reply| Internal::McpAway { token: self.token.clone(), reply }).await.flatten() {
            Some(machine) => {
                self.answer_call(request, &key, tool_error(&format!("{machine} disconnected."))).await;
            }
            None => {
                self.waiting.lock().unwrap().remove(&key);
            }
        }
    }

    /// Answers a call if its request is still waiting; whether the answer went.
    pub(super) async fn answer_call(&self, id: &Value, key: &str, result: Value) -> bool {
        let waiting = self.waiting.lock().unwrap().remove(key).is_some();
        waiting && self.write(&json!({ "jsonrpc": "2.0", "id": id, "result": result })).await
    }

    pub(super) async fn answer(&self, id: &Value, result: Result<Value, (i64, String)>) {
        let message = match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, message)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
        };
        self.write(&message).await;
    }

    /// Writes one message; whether it was written.
    pub(super) async fn write(&self, message: &Value) -> bool {
        let mut line = message.to_string();
        line.push('\n');
        self.writer.lock().await.write_all(line.as_bytes()).await.is_ok()
    }
}

/// The answer to `initialize`: the client's own version of MCP, and tools.
pub(super) fn initialized(params: &Value) -> Value {
    let version = params.get("protocolVersion").and_then(Value::as_str).unwrap_or(MCP_VERSION);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "kapelle", "version": env!("CARGO_PKG_VERSION") },
    })
}

/// Said of an edit the user changed before it landed.
const CHANGED: &str = "The user changed this edit before it landed, so the file doesn't hold what you wrote: what they left is what they want. Read the file again before you go on.";

/// Said of a tool newer than the Kapelle on the thread's machine.
const TOO_OLD: &str = "The Kapelle on the project's machine is too old for this tool; ask the user to update it there.";

/// Whether the machine doesn't have the tool `name`, which only one older than the tool says.
fn is_unknown_there(name: &str, outcome: Option<&Outcome>) -> bool {
    let Some(Outcome::Done(Reply::Tool(output))) = outcome else { return false };
    output.is_error && output.blocks.iter().any(|block| matches!(block, Block::Text(text) if *text == crate::machine::tools::no_such_tool(name)))
}

/// A `tools/call` result from the machine's outcome; `None`: the call was given up.
pub(super) fn call_result(outcome: Option<&Outcome>) -> Value {
    match outcome {
        Some(Outcome::Done(Reply::Tool(output))) => {
            let content: Vec<Value> = output
                .blocks
                .iter()
                .map(|block| match block {
                    Block::Text(text) => json!({ "type": "text", "text": text }),
                    Block::Image { mime, data } => json!({ "type": "image", "data": crate::files::base64(data), "mimeType": mime }),
                })
                .collect();
            json!({ "content": content, "isError": output.is_error })
        }
        Some(Outcome::Failed { message }) => tool_error(message),
        Some(Outcome::Expired) => tool_error(RESULT_GONE),
        Some(Outcome::Done(_)) => tool_error("The other machine answered with something else than the tool's result."),
        None => tool_error("The call was given up before it was answered."),
    }
}

pub(super) fn tool_error(text: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": true })
}

/// Asks the service a question; `None` if it has ended.
pub(super) async fn ask<T>(service: &UnboundedSender<Internal>, question: impl FnOnce(oneshot::Sender<T>) -> Internal) -> Option<T> {
    let (reply, answer) = oneshot::channel();
    service.send(question(reply)).ok()?;
    answer.await.ok()
}
