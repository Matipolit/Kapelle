//! What a client that asked for lean threads is sent of an event: not what it shows folded. A tool
//! call comes without its input and output, and says that there is `more`; what a subagent did
//! doesn't come at all, but for what it asks the user, which goes under the row it is part of.
//! Once the client asked for an item whole (`Command::ReadItem`), that one comes as it is, and so
//! do the items right under it.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

/// A tool's title is one line on a phone; some are whole scripts.
const TITLE_CHARS: usize = 200;
/// What the sidebar has of a thread that such a client has no use for.
const UNUSED: [&str; 11] = ["session", "titleSource", "createdAt", "settledAt", "unsettledAt", "folder", "imported", "pcCalls", "switched", "arrived", "forkSession"];

#[derive(Default)]
pub struct Lean {
    /// The items seen of the open thread that are under another seen before them, and that one.
    under: HashMap<String, String>,
    seen: HashSet<String>,
    /// The items the client has whole.
    open: HashSet<String>,
    /// Requests of the steps left out that the client was sent.
    asked: HashSet<String>,
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

impl Lean {
    /// Leaves out of `event` what the client doesn't show; false when that is all of it.
    pub fn trim(&mut self, event: &mut Value) -> bool {
        let kind = text(event, "type").to_string();
        match kind.as_str() {
            "sidebar" => {
                for thread in event.get_mut("threads").and_then(Value::as_array_mut).into_iter().flatten().filter_map(Value::as_object_mut) {
                    thread.retain(|key, _| !UNUSED.contains(&key.as_str()));
                }
            }
            "threadOpened" => {
                *self = Lean::default();
                self.trim_list(event);
            }
            "itemsRead" => self.trim_list(event),
            "itemRead" => {
                if let Some(id) = event.pointer("/items/0/id").and_then(Value::as_str) {
                    self.open.insert(id.to_string());
                }
                self.trim_list(event);
            }
            "itemAdded" | "itemChanged" => {
                let Some(item) = event.get_mut("item") else { return true };
                self.see(item);
                return self.trim_item(item, false);
            }
            "textAppended" => return !self.is_step(text(event, "item")),
            _ => {}
        }
        true
    }

    fn trim_list(&mut self, event: &mut Value) {
        let Some(items) = event.get_mut("items").and_then(Value::as_array_mut) else { return };
        // All of them first: what is above an item may come after it.
        items.iter().for_each(|item| {
            self.seen.insert(text(item, "id").to_string());
        });
        items.iter().for_each(|item| self.see(item));
        let parents: HashSet<String> = items.iter().map(|item| text(item, "parent").to_string()).collect();
        items.retain_mut(|item| {
            let more = parents.contains(text(item, "id"));
            self.trim_item(item, more)
        });
    }

    fn see(&mut self, item: &Value) {
        let (id, parent) = (text(item, "id"), text(item, "parent"));
        self.seen.insert(id.to_string());
        if self.seen.contains(parent) {
            self.under.insert(id.to_string(), parent.to_string());
        }
    }

    /// Whether the item `id` is a step the client isn't shown: under another that it doesn't have
    /// whole.
    fn is_step(&self, id: &str) -> bool {
        self.under.get(id).is_some_and(|parent| !self.open.contains(parent))
    }

    /// The item shown that `id` is, or is under.
    fn shown(&self, id: &str) -> String {
        let mut at = id;
        // At most as many steps as there are items: a loop of parents ends too.
        for _ in 0..self.under.len() {
            match self.under.get(at) {
                Some(parent) if self.is_step(at) => at = parent,
                _ => break,
            }
        }
        at.to_string()
    }

    /// Trims `item`, which has others under it if `more`; false when it isn't to be sent.
    fn trim_item(&mut self, item: &mut Value, more: bool) -> bool {
        let id = text(item, "id").to_string();
        let body = item.get("body").cloned().unwrap_or(Value::Null);
        if self.is_step(&id) {
            let asks = matches!(text(&body, "kind"), "approval" | "question");
            // One answered is told only to who was asked.
            if !asks || !(text(&body, "state") == "pending" || self.asked.contains(&id)) {
                return false;
            }
            self.asked.insert(id.clone());
            item["parent"] = Value::from(self.shown(&id));
        }
        let Some(fields) = item.as_object_mut() else { return true };
        fields.remove("updatedAt");
        if let Some(body) = fields.get_mut("body").and_then(Value::as_object_mut)
            && body.get("kind").and_then(Value::as_str) == Some("toolCall")
            && !self.open.contains(&id)
        {
            trim_tool(body, more);
        }
        true
    }
}

fn trim_tool(body: &mut Map<String, Value>, mut more: bool) {
    // The words for a subagent's task come with its first step, or never.
    more |= body.get("tool").and_then(Value::as_str) == Some("subagent");
    for key in ["input", "output"] {
        more |= body.remove(key).is_some_and(|said| said.as_str().is_some_and(|said| !said.is_empty()));
    }
    if let Some(Value::String(title)) = body.get_mut("title")
        && let Some((cut, _)) = title.char_indices().nth(TITLE_CHARS)
    {
        title.truncate(cut);
        title.push('…');
        more = true;
    }
    if more {
        body.insert("more".into(), Value::Bool(true));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tool(id: &str, parent: Option<&str>, kind: &str) -> Value {
        json!({"id": id, "thread": "t", "parent": parent, "createdAt": 1, "updatedAt": 2, "body": {"kind": "toolCall", "tool": kind, "title": "ls", "input": "ls -l", "output": "a\nb", "status": "done", "added": null, "removed": null}})
    }

    fn ask(id: &str, parent: &str, state: &str) -> Value {
        json!({"id": id, "thread": "t", "parent": parent, "body": {"kind": "approval", "request": "r", "tool": "Bash", "summary": "rm", "state": state}})
    }

    fn sent(lean: &mut Lean, mut event: Value) -> Option<Value> {
        lean.trim(&mut event).then_some(event)
    }

    fn opened(lean: &mut Lean, items: Vec<Value>) -> Vec<Value> {
        sent(lean, json!({"type": "threadOpened", "thread": "t", "items": items})).unwrap()["items"].as_array().unwrap().clone()
    }

    fn ids(items: &[Value]) -> Vec<&str> {
        items.iter().map(|item| text(item, "id")).collect()
    }

    #[test]
    fn a_tool_call_says_only_that_there_is_more() {
        let mut lean = Lean::default();
        let items = opened(&mut lean, vec![tool("a", None, "command")]);
        assert_eq!(items, [json!({"id": "a", "thread": "t", "parent": null, "createdAt": 1, "body": {"kind": "toolCall", "tool": "command", "title": "ls", "status": "done", "added": null, "removed": null, "more": true}})]);
        // One that has nothing says nothing.
        let mut bare = tool("b", None, "command");
        (bare["body"]["input"], bare["body"]["output"]) = (json!(""), json!(""));
        let sent = sent(&mut lean, json!({"type": "itemAdded", "item": bare})).unwrap();
        assert_eq!(sent.pointer("/item/body/more"), None);
        let mut long = tool("c", None, "command");
        long["body"]["title"] = json!("ż".repeat(300));
        assert_eq!(opened(&mut lean, vec![long])[0]["body"]["title"], json!("ż".repeat(200) + "…"));
    }

    #[test]
    fn a_subagents_steps_stay_and_what_it_asks_comes() {
        let mut lean = Lean::default();
        let message = json!({"id": "said", "thread": "t", "parent": "sub", "body": {"kind": "assistantMessage", "text": "", "streaming": true}});
        // A subagent, its step, a subagent of its own with a request under it, and a row after them.
        let items = opened(&mut lean, vec![tool("sub", None, "subagent"), tool("step", Some("sub"), "command"), tool("deep", Some("sub"), "subagent"), ask("old", "deep", "allowed"), ask("ask", "deep", "pending"), message.clone(), tool("row", None, "command")]);
        assert_eq!(ids(&items), ["sub", "ask", "row"]);
        assert_eq!(items[1]["parent"], json!("sub"));
        // Live as well, text and all.
        let added = |item: Value| json!({"type": "itemAdded", "item": item});
        assert_eq!(sent(&mut lean, added(tool("step2", Some("sub"), "command"))), None);
        assert_eq!(sent(&mut lean, json!({"type": "textAppended", "thread": "t", "item": "said", "delta": "x"})), None);
        assert!(sent(&mut lean, json!({"type": "textAppended", "thread": "t", "item": "row", "delta": "x"})).is_some());
        assert_eq!(sent(&mut lean, added(ask("ask2", "step2", "pending"))).unwrap()["item"]["parent"], json!("sub"));
        // Answered, it is told; one never asked here isn't.
        let changed = |item: Value| json!({"type": "itemChanged", "item": item});
        assert_eq!(sent(&mut lean, changed(ask("ask2", "step2", "denied"))).unwrap()["item"]["body"]["state"], json!("denied"));
        assert_eq!(sent(&mut lean, changed(ask("old", "deep", "denied"))), None);
        // An item under one the client never had is a row of its own.
        assert!(sent(&mut lean, added(tool("stray", Some("elsewhere"), "command"))).is_some());
    }

    #[test]
    fn an_item_asked_for_comes_whole_and_goes_on_so() {
        let mut lean = Lean::default();
        opened(&mut lean, vec![tool("sub", None, "subagent"), tool("deep", Some("sub"), "subagent"), ask("ask", "deep", "pending")]);
        let read = sent(&mut lean, json!({"type": "itemRead", "thread": "t", "items": [tool("sub", None, "subagent"), tool("deep", Some("sub"), "subagent")]})).unwrap();
        assert_eq!(read["items"][0]["body"]["output"], json!("a\nb"));
        assert_eq!((read["items"][1]["body"].get("output"), &read["items"][1]["body"]["more"]), (None, &json!(true)));
        // Its next step comes, trimmed; a step of its step doesn't.
        let added = |item: Value| json!({"type": "itemAdded", "item": item});
        assert_eq!(sent(&mut lean, added(tool("next", Some("sub"), "command"))).unwrap()["item"]["body"]["more"], json!(true));
        assert_eq!(sent(&mut lean, added(tool("deeper", Some("deep"), "command"))), None);
        assert_eq!(sent(&mut lean, added(ask("ask2", "deep", "pending"))).unwrap()["item"]["parent"], json!("deep"));
        assert_eq!(sent(&mut lean, json!({"type": "itemChanged", "item": tool("sub", None, "subagent")})).unwrap()["item"]["body"]["output"], json!("a\nb"));
        // Opened again, it is folded again.
        assert_eq!(ids(&opened(&mut lean, vec![tool("sub", None, "subagent"), tool("next", Some("sub"), "command")])), ["sub"]);
    }

    #[test]
    fn the_sidebar_has_what_is_shown_of_a_thread() {
        let mut event = json!({"type": "sidebar", "projects": [{"id": "p", "createdAt": 1}], "threads": [{"id": "t", "session": "s", "title": "x", "createdAt": 1, "state": "active"}]});
        assert!(Lean::default().trim(&mut event));
        assert_eq!(event["threads"], json!([{"id": "t", "title": "x", "state": "active"}]));
        assert_eq!(event["projects"], json!([{"id": "p", "createdAt": 1}]));
    }
}
