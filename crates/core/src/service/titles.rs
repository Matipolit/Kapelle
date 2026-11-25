//! A thread's title, written by a model.

use super::{Internal, Service};
use crate::agent::TextRequest;
use crate::model::{Id, Item, ItemBody, TITLE_CHARS, TitleSource, first_line_title};

/// The title model is given at most this much of a conversation.
const INPUT_CHARS: usize = 4000;

/// What the title model is told.
pub const TITLE_INSTRUCTIONS: &str =
    "Write a title of at most six words for the conversation below. Reply with the title only: no quotes, no full stop.";

/// A model's answer made into a title: one clean line, or `None` if there
/// is nothing usable in it.
pub fn clean_title(raw: &str) -> Option<String> {
    let wrapping = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '“' | '”' | '‘' | '’' | '`' | '*' | '_' | '#');
    // The first line with anything on it is the answer, usable or not: a
    // model that says nothing and then apologises hasn't written a title.
    let line = raw.lines().find(|line| !line.trim().is_empty())?.trim_matches(wrapping);
    let line = line.trim_end_matches('.').trim_end_matches(wrapping);
    let title: String = line.chars().take(TITLE_CHARS).collect();
    (!title.is_empty()).then_some(title)
}

/// What the title model is given of a conversation: what the user said and
/// what the agent answered in the end, the newest kept when it is long.
pub fn title_input(items: &[Item]) -> String {
    let mut paragraphs: Vec<String> = Vec::new();
    // The agent's last message of the turn so far.
    let mut answer: Option<&str> = None;
    for item in items.iter().filter(|item| item.parent.is_none()) {
        match &item.body {
            ItemBody::UserMessage { text } => {
                paragraphs.extend(answer.take().map(|answer| format!("Assistant: {}", answer.trim())));
                paragraphs.push(format!("User: {}", text.trim()));
            }
            ItemBody::AssistantMessage { text, .. } if !text.trim().is_empty() => answer = Some(text),
            _ => {}
        }
    }
    paragraphs.extend(answer.map(|answer| format!("Assistant: {}", answer.trim())));
    // The oldest go first, until what is left fits.
    let size = |paragraphs: &[String]| paragraphs.iter().map(|p| p.chars().count() + 2).sum::<usize>().saturating_sub(2);
    let mut from = 0;
    while from + 1 < paragraphs.len() && size(&paragraphs[from..]) > INPUT_CHARS {
        from += 1;
    }
    let kept = paragraphs[from..].join("\n\n");
    if kept.chars().count() > INPUT_CHARS { kept.chars().take(INPUT_CHARS).collect() } else { kept }
}

impl Service {
    /// Asks the title model for a title, in the background. `replace`:
    /// even a title the user typed.
    pub(super) fn request_title(&mut self, thread: Id, input: String, replace: bool) {
        let Some(model) = self.config.title_model.clone() else { return };
        let Some(adapter) = self.adapter(&model.provider) else {
            return log::warn!("no agent called `{}` to write titles", model.provider);
        };
        let writing = adapter.generate_text(TextRequest { model: model.model, instructions: TITLE_INSTRUCTIONS.into(), input });
        let internal = self.internal.clone();
        tokio::spawn(async move {
            let _ = internal.send(Internal::Titled { thread, replace, result: writing.await });
        });
    }

    /// The title model answered.
    pub(super) fn titled(&mut self, thread: Id, replace: bool, raw: String) {
        let Some(title) = clean_title(&raw) else {
            return log::warn!("the title model's answer was no title: {raw:?}");
        };
        if self.threads.get(&thread).is_some_and(|known| replace || known.title_source != TitleSource::Manual) {
            self.change_thread(thread, |known| {
                known.title = title;
                known.title_source = TitleSource::Generated;
            });
        }
    }

    /// The user wants a new title, from the conversation as it is now.
    pub(super) fn regenerate_title(&mut self, thread: Id) {
        if !self.threads.contains_key(&thread) {
            return;
        }
        let items = self.check(self.store.items(thread)).unwrap_or_default();
        if self.config.title_model.is_some() {
            return self.request_title(thread, title_input(&items), true);
        }
        // Titles aren't generated: back to the first line of the first message.
        let first = items.iter().find_map(|item| match &item.body {
            ItemBody::UserMessage { text } => Some(first_line_title(text)),
            _ => None,
        });
        if let Some(title) = first {
            self.change_thread(thread, |known| {
                known.title = title;
                known.title_source = TitleSource::FirstLine;
            });
        }
    }

    pub(super) fn rename_thread(&mut self, thread: Id, title: String) {
        let title = title.trim().to_string();
        if !title.is_empty() {
            self.change_thread(thread, |known| {
                known.title = title;
                known.title_source = TitleSource::Manual;
            });
        }
    }

    /// Which model writes titles, or `None` for none: kept in the config.
    pub(super) fn set_title_model(&mut self, model: Option<crate::model::ModelChoice>) {
        self.config.title_model = model;
        if let Err(err) = self.config.save(&self.paths.config_file) {
            self.emit(crate::protocol::Event::Problem { message: format!("Kapelle couldn't save its settings: {err}") });
        }
        self.emit_settings();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Id, ItemBody, ToolKind, ToolStatus};

    fn item(body: ItemBody, parent: Option<Id>) -> Item {
        Item { id: Id::new(), thread: Id(uuid::Uuid::nil()), parent, created_at: 0, updated_at: 0, body }
    }

    fn user(text: &str) -> Item {
        item(ItemBody::UserMessage { text: text.into() }, None)
    }

    fn assistant(text: &str) -> Item {
        item(ItemBody::AssistantMessage { text: text.into(), streaming: false }, None)
    }

    #[test]
    fn titles_are_cleaned() {
        assert_eq!(clean_title("\"Member list jumps.\"\n\nHope that helps!"), Some("Member list jumps".into()));
        assert_eq!(clean_title("## **Fix paging**"), Some("Fix paging".into()));
        assert_eq!(clean_title("\n  `Title:` plain  \n"), Some("Title:` plain".into()));
        assert_eq!(clean_title("“Smart quotes”"), Some("Smart quotes".into()));
        assert_eq!(clean_title(&"x".repeat(200)).unwrap().chars().count(), 60);
        assert_eq!(clean_title(&"é".repeat(200)).unwrap().chars().count(), 60);
        assert_eq!(clean_title("  \n\"\"\n"), None);
        assert_eq!(clean_title("\"\"\n\nSorry!"), None);
        assert_eq!(clean_title(""), None);
        assert_eq!(clean_title("..."), None);
    }

    #[test]
    fn title_input_is_what_was_said_and_answered() {
        let tool = ItemBody::ToolCall {
            tool: ToolKind::Command,
            title: "ls".into(),
            input: String::new(),
            output: "files".into(),
            status: ToolStatus::Done,
            added: None,
            removed: None,
        };
        let agent = Id::new();
        let items = [
            user("first"),
            item(ItemBody::Reasoning { text: "hm".into(), streaming: false }, None),
            assistant("working on it"),
            item(tool, None),
            // A subagent's own words aren't the conversation.
            item(ItemBody::AssistantMessage { text: "inner".into(), streaming: false }, Some(agent)),
            assistant("done"),
            user("second"),
            item(ItemBody::Notice { text: "Stopped.".into() }, None),
            user("third"),
            assistant("  ok  "),
        ];
        assert_eq!(title_input(&items), "User: first\n\nAssistant: done\n\nUser: second\n\nUser: third\n\nAssistant: ok");
        assert_eq!(title_input(&[]), "");
    }

    #[test]
    fn title_input_keeps_the_newest_and_fits() {
        let mut items = Vec::new();
        for turn in 0..50 {
            items.push(user(&format!("{turn:03} {}", "q".repeat(500))));
            items.push(assistant(&format!("{turn:03} {}", "a".repeat(500))));
        }
        let input = title_input(&items);
        assert!(input.chars().count() <= 4000, "{}", input.chars().count());
        assert!(input.ends_with(&format!("Assistant: 049 {}", "a".repeat(500))));
        assert!(input.starts_with("User: ") || input.starts_with("Assistant: "));
        assert!(input.chars().count() > 3000);
        // One message longer than everything allowed is cut, not dropped.
        let long = title_input(&[user(&"é".repeat(9000))]);
        assert_eq!(long.chars().count(), 4000);
        assert!(long.starts_with("User: é"));
    }
}
