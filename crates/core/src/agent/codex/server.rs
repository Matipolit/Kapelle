//! How the one `codex app-server` that Kapelle's Codex threads share is spoken to (`rpc`): what
//! comes for a thread goes to the session of that thread, by the `threadId` in it; what comes for
//! a thread of Codex's own subagents goes to the session of the thread it is a subagent of. Codex's
//! limits are the account's, of no thread: they go to the usage meter.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::{Value, json};
use tokio::sync::watch;

use crate::agent::rpc::Dialect;
use crate::usage::Limit;

use super::wire::{cancelled, codex_limits, kapelle_asks, started_child, subagent_threads};

pub struct Codex {
    /// Codex's subagents' threads, by the subscribed thread they report to (their parent's, or
    /// their parent's parent's).
    children: HashMap<String, String>,
    /// Subagents whose thread's session went: what they ask is answered as cancelled.
    orphans: HashSet<String>,
    /// Where Codex's limits go.
    limits: Arc<watch::Sender<Vec<Limit>>>,
}

impl Codex {
    pub fn new(limits: Arc<watch::Sender<Vec<Limit>>>) -> Codex {
        Codex { children: HashMap::new(), orphans: HashSet::new(), limits }
    }

    /// `child` is a subagent's thread reporting to `root`: unless it is a thread a session has
    /// itself (a resumed subagent, say), or already reports to another.
    fn adopt(&mut self, child: &str, root: &str, subscribed: &dyn Fn(&str) -> bool) {
        if child == root || subscribed(child) || self.children.get(child).is_some_and(|known| known != root) {
            return;
        }
        self.orphans.remove(child);
        self.children.insert(child.to_string(), root.to_string());
    }

    /// The subscribed thread that what comes for `thread` goes to: its own, or, for a subagent's,
    /// the one it reports to.
    fn root(&self, thread: &str, subscribed: &dyn Fn(&str) -> bool) -> Option<String> {
        if subscribed(thread) {
            return Some(thread.to_string());
        }
        self.children.get(thread).cloned()
    }
}

impl Dialect for Codex {
    const NAME: &'static str = "Codex";
    const TARGET: &'static str = "kapelle_core::agent::codex::server";
    const LOG: &'static str = "codex";
    const JSONRPC: bool = false;
    const NO_SUCH: &'static str = "Kapelle has no such thread";
    const INITIALIZED: Option<&'static str> = Some("initialized");

    fn opened(&self, result: &Value) -> Option<String> {
        result["thread"]["id"].as_str().map(str::to_string)
    }

    fn close(&mut self, thread: &str) -> (&'static str, Value) {
        let orphans: Vec<String> = self.children.iter().filter(|(_, root)| *root == thread).map(|(child, _)| child.clone()).collect();
        for child in orphans {
            self.children.remove(&child);
            self.orphans.insert(child);
        }
        ("thread/unsubscribe", json!({ "threadId": thread }))
    }

    fn route(&mut self, method: &str, id: Option<&Value>, params: &Value, subscribed: &dyn Fn(&str) -> bool) -> Option<(Option<String>, Option<String>)> {
        if method == "account/rateLimits/updated" && id.is_none() {
            let limits = codex_limits(params);
            // None given says nothing new: the last ones stand.
            if !limits.is_empty() {
                self.limits.send_replace(limits);
            }
            return None;
        }
        // `thread/started` names its thread inside.
        let thread = params["threadId"].as_str().or_else(|| params["thread"]["id"].as_str()).map(str::to_string);
        // A subagent's thread is its parent's session's from its start, or from the parent's item
        // that names it, whichever comes first.
        if method == "thread/started"
            && let Some((child, parent)) = started_child(params)
            && let Some(root) = self.root(parent, subscribed)
        {
            self.adopt(child, &root, subscribed);
        }
        let root = thread.as_deref().and_then(|thread| self.root(thread, subscribed));
        if let Some(root) = &root
            && method.starts_with("item/")
        {
            for child in subagent_threads(&params["item"]) {
                self.adopt(&child, root, subscribed);
            }
        }
        Some((thread, root))
    }

    /// A subagent left without its session: nobody is there to answer what it asks.
    fn unclaimed(&self, thread: Option<&str>, method: &str) -> Option<Value> {
        (thread.is_some_and(|thread| self.orphans.contains(thread)) && kapelle_asks(method)).then(cancelled)
    }

    /// An item's type, id and status (the whole of a subagent's activity or a collab call, whose
    /// fields only a live run shows), a turn's status, or the start of the rest.
    fn summary(&self, params: &Value) -> String {
        let item = &params["item"];
        if matches!(item["type"].as_str(), Some("subAgentActivity" | "collabAgentToolCall")) {
            return params.to_string();
        }
        if item.is_object() {
            return format!("{} {} {}", item["type"].as_str().unwrap_or("?"), item["id"].as_str().unwrap_or("?"), item["status"].as_str().unwrap_or(""));
        }
        if let Some(status) = params["turn"]["status"].as_str() {
            return format!("turn {} {status}", params["turn"]["id"].as_str().unwrap_or("?"));
        }
        params.to_string().chars().take(160).collect()
    }
}
