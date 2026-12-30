//! What a tool call did, in parts a reader takes in: worked out from what the tool was given and
//! what came back, when it is shown, so that every chat has it, old ones too. Nothing an agent
//! gave is dropped: what the rules don't know follows as options or fields, and what doesn't
//! parse is shown as it is.

use serde::Serialize;
use serde_json::{Map, Value as Json};

use crate::change::{self, LineKind};
use crate::title::{head, words};
use crate::ToolKind;

/// A call as it is stored.
#[derive(Clone, Copy, Debug)]
pub struct Call<'a> {
    pub kind: ToolKind,
    pub title: &'a str,
    pub input: &'a str,
    pub output: &'a str,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shown {
    pub input: Vec<Part>,
    pub output: Vec<Part>,
    /// Whether each was JSON, to be copied as it was.
    pub input_json: bool,
    pub output_json: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "part", rename_all = "camelCase")]
pub enum Part {
    /// One quiet line: what the call is for, as its agent said (empty if it didn't), and its options.
    Line { said: String, options: Vec<String> },
    Code { text: String, lang: String },
    Diff { title: String, text: String },
    Fields { title: String, fields: Vec<Field> },
    Links { title: String, links: Vec<Link> },
    Steps { title: String, steps: Vec<Step> },
    Text { title: String, text: String },
}

/// A labelled value; what is under a group follows it, a step deeper.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Field {
    pub depth: u8,
    pub label: String,
    pub value: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "is", content = "text", rename_all = "camelCase")]
pub enum Value {
    Group,
    /// Null, or empty.
    None,
    Plain(String),
    /// Text of several lines, or a long one.
    Block(String),
}

impl Value {
    pub fn text(&self) -> &str {
        match self {
            Value::Group | Value::None => "",
            Value::Plain(text) | Value::Block(text) => text,
        }
    }

    pub fn truncate(&mut self, end: usize) {
        if let Value::Plain(text) | Value::Block(text) = self {
            text.truncate(end);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Link {
    pub title: String,
    /// Empty for an address that isn't the web's, which isn't to be opened.
    pub url: String,
    /// The site's name, or that other address.
    pub site: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Step {
    pub title: String,
    pub state: StepState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StepState {
    Done,
    Now,
    Next,
}

/// A value longer than this is a block of its own.
const LONG: usize = 160;
/// An option no rule knows is said on the quiet line up to this long.
const SHORT: usize = 40;
/// Fields go no deeper: what is under them is shown as JSON.
pub const DEEPEST: u8 = 5;

pub fn shown(call: &Call) -> Shown {
    let (kind, title) = head(call.kind, call.title, call.input);
    let (input, input_json) = input_parts(kind, &title, call.input);
    let (output, output_json) = output_parts(kind, call);
    Shown { input, output, input_json, output_json }
}

/// Lines an edit added and removed, for one stored without them, once it is done: Antigravity's.
/// `None` where the input doesn't say (every occurrence replaced, a file written whole).
pub fn counts(call: &Call) -> Option<(u32, u32)> {
    if call.kind != ToolKind::FileChange || !(call.input.contains("\"Edits\"") || call.input.contains("\"Target\"")) {
        return None;
    }
    let change = change::of_input(call.input).filter(|change| !change.every)?;
    let kinds = change::kinds(&change.diff);
    let count = |of: LineKind| kinds.iter().filter(|kind| **kind == of).count() as u32;
    Some((count(LineKind::Added), count(LineKind::Removed)))
}

fn text(title: &str, text: &str) -> Part {
    Part::Text { title: title.into(), text: text.into() }
}

fn input_parts(kind: ToolKind, title: &str, input: &str) -> (Vec<Part>, bool) {
    if input.trim().is_empty() {
        return (Vec::new(), false);
    }
    let given = match serde_json::from_str::<Json>(input) {
        Ok(Json::Object(given)) => given,
        Ok(list @ Json::Array(_)) => return (vec![labelled("Input", &list, false)], true),
        // Codex's commands, reads and searches are the shell's command, bare.
        Err(_) if !input.trim_start().starts_with('{') && (kind == ToolKind::Command || matches!(kind, ToolKind::FileRead | ToolKind::Search) && input.trim().contains(' ')) => {
            return (vec![Part::Code { text: input.into(), lang: "sh".into() }], false);
        }
        // Codex's searches of the web are what the row says, and its subagents' prompts are bare.
        Err(_) if kind == ToolKind::Web && input.trim() == title => return (Vec::new(), false),
        Err(_) if kind == ToolKind::Subagent && !input.trim_start().starts_with('{') => return (vec![text("Prompt", input)], false),
        _ => return (vec![text("Input", input)], false),
    };
    (Given { left: given, title, said: String::new(), options: Vec::new(), parts: Vec::new() }.parts(kind, input), true)
}

/// What a tool was given, as it is put into parts: what a rule takes is taken out of `left`.
struct Given<'a> {
    left: Map<String, Json>,
    title: &'a str,
    said: String,
    options: Vec<String>,
    parts: Vec<Part>,
}

impl Given<'_> {
    fn parts(mut self, kind: ToolKind, input: &str) -> Vec<Part> {
        match kind {
            ToolKind::Command => self.command(),
            ToolKind::FileRead => self.read(),
            ToolKind::Search => self.search(),
            ToolKind::FileChange => self.change(input),
            ToolKind::Web => self.web(),
            ToolKind::Subagent => self.subagent(),
            ToolKind::Other => {}
        }
        self.summary();
        if kind == ToolKind::Other && !self.steps() && !self.left.is_empty() {
            let left = std::mem::take(&mut self.left);
            self.parts.push(labelled("Input", &Json::Object(left), true));
        }
        self.rest();
        if self.said.is_empty()
            && let Some(first) = self.options.first_mut()
        {
            *first = capital(first);
        }
        if !self.said.is_empty() || !self.options.is_empty() {
            self.parts.insert(0, Part::Line { said: self.said, options: self.options });
        }
        self.parts
    }

    fn command(&mut self) {
        self.said = self.text(&["description"]).unwrap_or_default();
        if let Some(timeout) = self.number("timeout") {
            self.options.push(format!("timeout {}", time(timeout)));
        }
        if let Some(wait) = self.number("WaitMsBeforeAsync") {
            self.options.push(format!("waits {}", time(wait)));
        }
        if let Some(seconds) = self.number("NotificationTimeoutSeconds") {
            self.options.push(format!("notifies after {}", time(seconds.saturating_mul(1000))));
        }
        self.flag("run_in_background", Some("in background"), None);
        self.unless_title("job_id", "job");
        self.flag("block", Some("waits for it"), Some("doesn't wait"));
        if let Some(timeout) = self.number("timeout_ms") {
            self.options.push(format!("up to {}", time(timeout)));
        }
        if let Some(command) = self.text(&["command", "CommandLine"]) {
            self.parts.push(Part::Code { text: command, lang: "sh".into() });
        }
    }

    fn read(&mut self) {
        self.path();
        let (from, count) = (self.number("offset"), self.number("limit"));
        let lines = match (from, count, self.number("StartLine"), self.number("EndLine")) {
            (Some(from), Some(count), ..) => Some(format!("lines {from}–{}", from.max(1).saturating_add(count).saturating_sub(1))),
            (Some(from), None, ..) | (_, _, Some(from), None) => Some(format!("from line {from}")),
            (None, Some(count), ..) => Some(format!("first {}", lines(count))),
            (_, _, Some(from), Some(to)) => Some(format!("lines {from}–{to}")),
            (_, _, None, Some(to)) => Some(format!("up to line {to}")),
            _ => None,
        };
        self.options.extend(lines);
        self.flag("allow_large", Some("allow large"), None);
    }

    fn search(&mut self) {
        if let Some(path) = self.text(&["path"]) {
            self.options.push(format!("in {path}"));
        }
        if let Some(glob) = self.text(&["glob"]) {
            self.options.push(format!("files {glob}"));
        }
        for (key, side) in [("-A", "after"), ("-B", "before"), ("-C", "around"), ("context", "around")] {
            if let Some(count) = self.number(key) {
                self.options.push(format!("{} {side}", lines(count)));
            }
        }
        self.flag("-i", Some("any case"), None);
        // How the lines found are written, which the output shows.
        self.left.remove("-n");
        let mode = self.left.get("output_mode").and_then(Json::as_str).and_then(|mode| match mode {
            "content" => Some(None),
            "files_with_matches" => Some(Some("file names only")),
            "count" => Some(Some("counts only")),
            _ => None,
        });
        if let Some(mode) = mode {
            self.left.remove("output_mode");
            self.options.extend(mode.map(String::from));
        }
        if let Some(most) = self.number("head_limit") {
            self.options.push(format!("first {most}"));
        }
        if let Some(pattern) = self.text(&["pattern"])
            && pattern.trim() != self.title
        {
            self.parts.push(Part::Code { text: pattern, lang: String::new() });
        }
    }

    fn change(&mut self, input: &str) {
        self.path();
        let Some(change) = change::of_input(input) else { return };
        // What each of several edits says besides, under its number.
        let more: Map<String, Json> = (self.left.get("Edits").and_then(Json::as_array).into_iter().flatten().enumerate())
            .filter_map(|(at, edit)| {
                let more: Map<String, Json> = edit.as_object()?.iter().filter(|(key, value)| !matches!(key.as_str(), "Target" | "Replacement") && !is_nothing(value) && **value != Json::Bool(false)).map(|(key, value)| (key.clone(), value.clone())).collect();
                (!more.is_empty()).then(|| ((at + 1).to_string(), Json::Object(more)))
            })
            .collect();
        for key in ["old_string", "new_string", "replace_all", "Target", "Replacement", "AllowMultiple", "Edits", "content", "Content", "new_source", "Overwrite", "landed"] {
            self.left.remove(key);
        }
        let title = match change.places {
            1 if change.every => "Change, every occurrence".to_string(),
            1 => "Change".to_string(),
            places => format!("Change, {places} places"),
        };
        self.parts.push(Part::Diff { title, text: change.diff });
        if !more.is_empty() {
            self.left.insert("Edits".into(), Json::Object(more));
        }
    }

    fn web(&mut self) {
        for key in ["url", "query"] {
            self.unless_title(key, key);
        }
        if let Some(question) = self.text(&["prompt"]) {
            self.parts.push(text("Question", &question));
        }
    }

    fn subagent(&mut self) {
        self.said = self.text(&["description"]).filter(|said| said.trim() != self.title).unwrap_or_default();
        self.unless_title("title", "title");
        if let Some(prompt) = self.text(&["prompt", "Prompt", "task"]) {
            self.parts.push(text("Prompt", &prompt));
        }
    }

    /// Antigravity's word on why it calls the tool: what is said, unless the call says it itself.
    fn summary(&mut self) {
        let Some(summary) = self.text(&["toolSummary"]) else { return };
        if self.said.is_empty() {
            self.said = summary;
        } else if !self.said.contains(summary.trim()) {
            self.options.push(summary);
        }
    }

    /// A plan's steps as a checklist, if that is all that is left and all they say.
    fn steps(&mut self) -> bool {
        let steps = || {
            let (key, steps) = self.left.iter().next().filter(|_| self.left.len() == 1)?;
            let steps = steps.as_array().filter(|steps| matches!(key.as_str(), "steps" | "todos") && !steps.is_empty())?;
            steps
                .iter()
                .map(|step| {
                    let step = step.as_object()?;
                    if step.keys().any(|key| !matches!(key.as_str(), "status" | "title" | "content" | "activeForm")) {
                        return None;
                    }
                    let title = step.get("title").or(step.get("content"))?.as_str()?;
                    let (state, more) = match step.get("status")?.as_str()? {
                        "done" | "completed" | "complete" => (StepState::Done, None),
                        "in_progress" | "running" | "active" | "current" => (StepState::Now, None),
                        "pending" | "todo" | "not_started" => (StepState::Next, None),
                        other => (StepState::Next, Some(other)),
                    };
                    Some(Step { title: more.map_or_else(|| title.to_string(), |more| format!("{title} ({})", phrase(more))), state })
                })
                .collect::<Option<Vec<_>>>()
        };
        let Some(steps) = steps() else { return false };
        self.left.clear();
        self.parts.push(Part::Steps { title: "Steps".into(), steps });
        true
    }

    /// What no rule took: short values as options, the others as fields.
    fn rest(&mut self) {
        let mut fields = Map::new();
        for (key, value) in std::mem::take(&mut self.left) {
            let name = phrase(&key);
            match &value {
                Json::Bool(true) => self.options.push(name),
                Json::Bool(false) => self.options.push(format!("{name}: no")),
                _ if is_nothing(&value) => {}
                _ => match flat(&value).filter(|said| said.chars().count() <= SHORT) {
                    Some(said) => self.options.push(format!("{name}: {said}")),
                    None => {
                        fields.insert(key, value);
                    }
                },
            }
        }
        if !fields.is_empty() {
            self.parts.push(labelled("Input", &Json::Object(fields), true));
        }
    }

    /// Takes the first of `keys` that holds text.
    fn text(&mut self, keys: &[&str]) -> Option<String> {
        let key = keys.iter().find(|key| self.left.get(**key).and_then(Json::as_str).is_some_and(|text| !text.is_empty()))?;
        match self.left.remove(*key) {
            Some(Json::String(text)) => Some(text),
            _ => None,
        }
    }

    fn number(&mut self, key: &str) -> Option<u64> {
        let number = self.left.get(key)?.as_u64()?;
        self.left.remove(key);
        Some(number)
    }

    /// Takes `key` if it is a yes or a no, and says it if there is something to say.
    fn flag(&mut self, key: &str, yes: Option<&str>, no: Option<&str>) {
        let Some(on) = self.left.get(key).and_then(Json::as_bool) else { return };
        self.left.remove(key);
        self.options.extend(if on { yes } else { no }.map(String::from));
    }

    /// Takes the text of `key`, and says it as `name` unless the call's title does.
    fn unless_title(&mut self, key: &str, name: &str) {
        if let Some(said) = self.text(&[key])
            && said.trim() != self.title
        {
            if said.chars().count() <= SHORT { self.options.push(format!("{name} {said}")) } else { self.parts.push(text(&words(name), &said)) }
        }
    }

    fn path(&mut self) {
        for key in ["file_path", "Path", "notebook_path"] {
            if let Some(path) = self.text(&[key])
                && path.trim() != self.title
            {
                self.options.push(path);
            }
        }
    }
}

fn output_parts(kind: ToolKind, call: &Call) -> (Vec<Part>, bool) {
    let output = call.output;
    if output.trim().is_empty() {
        return (Vec::new(), false);
    }
    let own = matches!(kind, ToolKind::Web | ToolKind::Other);
    // Antigravity's edits answer nothing, in JSON.
    if (own || kind == ToolKind::FileChange) && matches!(output.trim(), "{}" | "[]") {
        return (Vec::new(), false);
    }
    // Only what T3 Code imported has no input, and its output is the diff; another's error may
    // quote one it was given. Codex's come so too.
    if kind == ToolKind::FileChange && call.input.is_empty() && change::is_unified(output) {
        return (vec![Part::Diff { title: "Change".into(), text: output.into() }], false);
    }
    if own
        && output.trim_start().starts_with(['{', '['])
        && let Ok(value) = serde_json::from_str::<Json>(output)
    {
        return (vec![labelled("Output", unwrapped(&value), false)], true);
    }
    if kind == ToolKind::Web {
        return (found(output), false);
    }
    (vec![text("Output", output)], false)
}

/// What a reply holds, without the `data` some servers put all of it in.
fn unwrapped(value: &Json) -> &Json {
    match value.as_object() {
        Some(all) if all.len() == 1 => all.iter().next().filter(|(key, inner)| matches!(key.as_str(), "data" | "result" | "results") && !is_nothing(inner) && (inner.is_object() || inner.is_array())).map_or(value, |(_, inner)| inner),
        _ => value,
    }
}

/// A web search's answer: Claude Code has the results on one line as JSON, and text around them.
fn found(output: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut around: Vec<&str> = Vec::new();
    let end = |around: &mut Vec<&str>, parts: &mut Vec<Part>| {
        let said = around.join("\n");
        around.clear();
        if !said.trim().is_empty() {
            parts.push(text("Output", said.trim_matches('\n')));
        }
    };
    for (at, line) in output.lines().enumerate() {
        // What was searched for, which the row says.
        if at == 0 && line.starts_with("Web search results for query:") {
            continue;
        }
        match line.strip_prefix("Links: ").and_then(links) {
            Some(links) => {
                end(&mut around, &mut parts);
                parts.push(Part::Links { title: "Results".into(), links });
            }
            None => around.push(line),
        }
    }
    end(&mut around, &mut parts);
    if parts.is_empty() { vec![text("Output", output)] } else { parts }
}

fn links(json: &str) -> Option<Vec<Link>> {
    let all: Vec<Json> = serde_json::from_str(json).ok()?;
    let links = all.iter().map(|link| {
        let address = link["url"].as_str()?;
        let title = link["title"].as_str().filter(|title| !title.trim().is_empty()).unwrap_or(address).to_string();
        Some(match site(address) {
            Some(site) => Link { title, url: address.into(), site },
            None => Link { title, url: String::new(), site: address.into() },
        })
    });
    links.collect::<Option<Vec<_>>>().filter(|links| !links.is_empty())
}

/// The name of the site a web address is on; `None` for an address that isn't the web's.
fn site(address: &str) -> Option<String> {
    let (scheme, rest) = address.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return None;
    }
    let host = rest.split(['/', '?', '#', '\\']).next()?.rsplit('@').next()?;
    let host = if host.starts_with('[') { host } else { host.split(':').next()? }.to_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    (!host.is_empty()).then(|| host.to_string())
}

/// `params`: the first keys are what the tool takes, and so names, however they are written.
fn labelled(title: &str, value: &Json, params: bool) -> Part {
    let mut fields = Vec::new();
    match flat(value) {
        // A list of plain things: they are one value, of no name.
        Some(said) => fields.push(Field { depth: 0, label: String::new(), value: plain(said) }),
        None => under(value, 0, params, &mut fields),
    }
    Part::Fields { title: title.into(), fields }
}

/// The fields of an object, or of a list by their numbers.
fn under(value: &Json, depth: u8, params: bool, fields: &mut Vec<Field>) {
    match value {
        // What takes a line first, then texts, then what has more under it.
        Json::Object(all) => {
            let mut all: Vec<_> = all.iter().collect();
            all.sort_by_key(|(_, value)| {
                let mut value = *value;
                while let Some((_, inner)) = only(value) {
                    value = inner;
                }
                match flat(value).map(plain) {
                    Some(Value::Block(_)) => 1,
                    None if !is_nothing(value) => 2,
                    _ => 0,
                }
            });
            all.into_iter().for_each(|(key, value)| field(if params || is_name(key) { words(key) } else { key.clone() }, value, depth, fields));
        }
        Json::Array(all) => all.iter().enumerate().for_each(|(at, value)| field((at + 1).to_string(), value, depth, fields)),
        _ => {}
    }
}

/// Whether a key is written as programs name things (`issueIdOrKey`, `last_used_at`), and so may be
/// put into words. A reply's keys can be data: a file, an id, a package, a question.
fn is_name(key: &str) -> bool {
    let word = |part: &str| {
        let letters = part.trim_end_matches(|c: char| c.is_ascii_digit());
        !letters.is_empty() && part.len() - letters.len() <= 3 && letters.bytes().all(|b| b.is_ascii_alphabetic())
    };
    key.starts_with(|c: char| c.is_ascii_lowercase()) && key.split('_').all(word) && !(key.contains('_') && key.contains(|c: char| c.is_ascii_uppercase()))
}

fn field(mut label: String, mut value: &Json, depth: u8, fields: &mut Vec<Field>) {
    // One thing in one thing: on one line.
    while let Some((key, inner)) = only(value) {
        label = if is_name(key) { format!("{label} › {}", phrase(key)) } else { format!("{label} › {key}") };
        value = inner;
    }
    if is_nothing(value) {
        fields.push(Field { depth, label, value: Value::None });
    } else if let Some(said) = flat(value) {
        fields.push(Field { depth, label, value: plain(said) });
    } else if depth >= DEEPEST {
        fields.push(Field { depth, label, value: plain(value.to_string()) });
    } else {
        fields.push(Field { depth, label, value: Value::Group });
        under(value, depth + 1, false, fields);
    }
}

/// The one thing an object holds, if it is one.
fn only(value: &Json) -> Option<(&String, &Json)> {
    value.as_object().filter(|all| all.len() == 1)?.iter().next()
}

fn plain(said: String) -> Value {
    if said.contains('\n') || said.chars().count() > LONG { Value::Block(said) } else { Value::Plain(said) }
}

fn is_nothing(value: &Json) -> bool {
    match value {
        Json::Null => true,
        Json::String(text) => text.is_empty(),
        Json::Array(all) => all.is_empty(),
        Json::Object(all) => all.is_empty(),
        _ => false,
    }
}

/// A plain value, or a list of short ones, as text; `None` for what has more to it.
fn flat(value: &Json) -> Option<String> {
    match value {
        Json::String(text) => Some(text.clone()),
        Json::Number(number) => Some(number.to_string()),
        Json::Bool(on) => Some(if *on { "yes" } else { "no" }.into()),
        Json::Array(all) => {
            let said = all.iter().map(|one| if one.is_array() || is_nothing(one) { None } else { flat(one).filter(|said| !said.contains('\n')) }).collect::<Option<Vec<_>>>()?.join(", ");
            (!all.is_empty() && said.chars().count() <= LONG).then_some(said)
        }
        Json::Null | Json::Object(_) => None,
    }
}

/// A name of a program's in words, as inside a sentence.
fn phrase(name: &str) -> String {
    let words = words(name);
    let first = words.split(' ').next().unwrap_or("");
    if first.chars().skip(1).any(char::is_uppercase) { words } else { words.chars().take(1).flat_map(char::to_lowercase).chain(words.chars().skip(1)).collect() }
}

fn capital(said: &str) -> String {
    let mut letters = said.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

fn lines(count: u64) -> String {
    format!("{count} {}", if count == 1 { "line" } else { "lines" })
}

/// A time given in milliseconds, in the unit it is whole in.
fn time(ms: u64) -> String {
    match ms {
        ms if ms >= 3_600_000 && ms % 3_600_000 == 0 => format!("{} h", ms / 3_600_000),
        ms if ms >= 120_000 && ms % 60_000 == 0 => format!("{} min", ms / 60_000),
        ms if ms >= 1000 && ms % 1000 == 0 => format!("{} s", ms / 1000),
        ms if ms >= 1000 => format!("{:.1} s", ms as f64 / 1000.0),
        ms => format!("{ms} ms"),
    }
}

/// The keys whose value is said in other words, or left out where it says nothing.
const SAID_OTHERWISE: &[&str] = &[
    "timeout", "timeout_ms", "WaitMsBeforeAsync", "NotificationTimeoutSeconds", "run_in_background", "block", "offset", "limit", "StartLine", "EndLine", "-A", "-B", "-C", "-n", "-i", "context", "output_mode",
    "replace_all", "Overwrite", "status", "activeForm",
];

/// The keys of the input whose value `shown` doesn't show (or the call's title): to check the
/// rules by, never for a reader.
pub fn missing(call: &Call, shown: &Shown) -> Vec<String> {
    let mut said = head(call.kind, call.title, call.input).1;
    let mut add = |text: &str| {
        said.push('\n');
        said.push_str(text);
    };
    for part in &shown.input {
        match part {
            Part::Line { said, options } => std::iter::once(said).chain(options).for_each(|text| add(text)),
            Part::Code { text, .. } | Part::Text { text, .. } => add(text),
            // Its lines without their marks.
            Part::Diff { text, .. } => text.lines().for_each(|line| add(line.get(1..).unwrap_or(""))),
            Part::Fields { fields, .. } => {
                for field in fields {
                    add(&field.label);
                    match &field.value {
                        Value::Plain(text) | Value::Block(text) => add(text),
                        Value::Group | Value::None => {}
                    }
                }
            }
            Part::Links { links, .. } => links.iter().for_each(|link| add(&link.title)),
            Part::Steps { steps, .. } => steps.iter().for_each(|step| add(&step.title)),
        }
    }
    let said = said.to_lowercase();
    let mut lost = Vec::new();
    if let Ok(value) = serde_json::from_str::<Json>(call.input) {
        look(&value, String::new(), "", &said, &mut lost);
    }
    lost
}

fn look(value: &Json, at: String, key: &str, said: &str, lost: &mut Vec<String>) {
    let below = |name: &str| if at.is_empty() { name.to_string() } else { format!("{at}.{name}") };
    let there = match value {
        Json::Object(all) => return all.iter().for_each(|(key, value)| look(value, below(key), key, said, lost)),
        Json::Array(all) => return all.iter().enumerate().for_each(|(n, value)| look(value, below(&n.to_string()), key, said, lost)),
        _ if SAID_OTHERWISE.contains(&key) || at == "AllowMultiple" => true,
        Json::String(text) => text.lines().all(|line| said.contains(line.trim().to_lowercase().as_str())) || said.contains(&serde_json::to_string(text).unwrap_or_default().to_lowercase()),
        Json::Number(number) => said.contains(&number.to_string()),
        Json::Bool(true) => said.contains(&phrase(key).to_lowercase()) || said.contains(&key.to_lowercase()),
        Json::Bool(false) | Json::Null => true,
    };
    if !there {
        lost.push(at);
    }
}

#[cfg(test)]
mod tests;
