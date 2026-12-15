//! How the one `agy acp` process that Kapelle's Antigravity threads share is spoken to (`rpc`):
//! JSON-RPC 2.0, and what comes for a session goes to it by `params.sessionId`.

use serde_json::{Value, json};

use crate::agent::rpc::Dialect;

pub struct Antigravity;

impl Dialect for Antigravity {
    const NAME: &'static str = "Antigravity";
    const TARGET: &'static str = "kapelle_core::agent::antigravity::server";
    const LOG: &'static str = "antigravity";
    const JSONRPC: bool = true;
    const NO_SUCH: &'static str = "Kapelle has no such session";
    const INITIALIZED: Option<&'static str> = None;

    fn opened(&self, result: &Value) -> Option<String> {
        result["sessionId"].as_str().map(str::to_string)
    }

    fn close(&mut self, session: &str) -> (&'static str, Value) {
        ("session/close", json!({ "sessionId": session }))
    }

    fn route(&mut self, _method: &str, _id: Option<&Value>, params: &Value, subscribed: &dyn Fn(&str) -> bool) -> Option<(Option<String>, Option<String>)> {
        let session = params["sessionId"].as_str().map(str::to_string);
        let root = session.clone().filter(|session| subscribed(session));
        Some((session, root))
    }
}
