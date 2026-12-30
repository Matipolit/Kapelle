//! What a tool call is called in a row, whichever agent made it and however long ago: worked out
//! from the stored title when it is shown.

use serde_json::Value;

use crate::ToolKind;

/// How Antigravity titles a call of the `kapelle` server's tool; some of its versions put a hash
/// of eight digits before the tool's name.
const ANTIGRAVITYS: &str = "Run mcp_kapelle_";

/// What a call's row shows: its kind and its title. `input` is read only where the title needs
/// it: this is asked for every row of a thread.
pub fn head(kind: ToolKind, title: &str, input: &str) -> (ToolKind, String) {
    if let Some(tool) = antigravitys(title) {
        return match own(tool, &serde_json::from_str(input).unwrap_or(Value::Null)) {
            (ToolKind::Other, title) if title == tool => (ToolKind::Other, words(tool)),
            shown => shown,
        };
    }
    // Antigravity names a file by the way to it from its folder, which opens nothing.
    if title.starts_with("File ") && matches!(kind, ToolKind::FileRead | ToolKind::FileChange)
        && let Some(path) = serde_json::from_str::<Value>(input).ok().as_ref().and_then(|input| input["Path"].as_str()).filter(|path| !path.is_empty())
    {
        return (kind, path.to_string());
    }
    (kind, if kind == ToolKind::Other { in_words(title).unwrap_or_else(|| title.to_string()) } else { title.to_string() })
}

/// A call's title where nothing else of it is known: only what can't be anything but a tool's
/// name is changed.
pub fn alone(title: &str) -> String {
    match antigravitys(title) {
        Some(tool) => tool.to_string(),
        None if title.starts_with("mcp__") => in_words(title).unwrap_or_else(|| title.to_string()),
        None => title.to_string(),
    }
}

/// What a call of one of the `kapelle` server's tools (`Read`, bare) shows as: as Claude Code's
/// own tool of that name, by the file, pattern or command's first line it is about, or by the
/// tool's name when that is empty.
pub fn own(tool: &str, input: &Value) -> (ToolKind, String) {
    let field = |key: &str| input[key].as_str().unwrap_or("");
    let (kind, title) = match tool {
        "Bash" => (ToolKind::Command, field("command").lines().next().unwrap_or("")),
        "JobOutput" | "JobStop" => (ToolKind::Command, field("job_id")),
        "Jobs" => (ToolKind::Command, "jobs"),
        "Screenshot" => (ToolKind::Other, if field("window") == "active" { "active window" } else { "screen" }),
        "Read" => (ToolKind::FileRead, field("file_path")),
        "Edit" | "Write" => (ToolKind::FileChange, field("file_path")),
        "Grep" | "Glob" => (ToolKind::Search, field("pattern")),
        _ => (ToolKind::Other, ""),
    };
    let title = title.trim();
    (kind, if title.is_empty() { tool.to_string() } else { title.to_string() })
}

/// The `kapelle` tool a title of Antigravity's names.
fn antigravitys(title: &str) -> Option<&str> {
    let tool = title.strip_prefix(ANTIGRAVITYS)?;
    Some(match tool.split_once('_') {
        Some((hash, tool)) if hash.len() == 8 && hash.bytes().all(|b| b.is_ascii_hexdigit()) => tool,
        _ => tool,
    })
}

/// A tool's name in words, by its server when it says one (`mcp__server__tool`, Codex's
/// `server.tool`); `None` for what isn't a name.
fn in_words(title: &str) -> Option<String> {
    let name = |part: &str| part.starts_with(|c: char| c.is_ascii_alphabetic()) && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    let of = |server: &str, tool: &str| (name(server) && name(tool)).then(|| format!("{} · {}", servers(server), words(tool)));
    if let Some((server, tool)) = title.strip_prefix("mcp__").and_then(|rest| rest.split_once("__")) {
        return of(server, tool);
    }
    match title.split_once('.') {
        // What a Screenshot is of (`own`), not a name.
        _ if title == "screen" => None,
        Some((server, tool)) => of(server, tool),
        None => name(title).then(|| words(title)),
    }
}

/// A server's name: Claude's connectors are written as they are read (`claude_ai_Google_Sheets`).
fn servers(server: &str) -> String {
    let server = server.strip_prefix("claude_ai_").unwrap_or(server);
    if server.contains(char::is_uppercase) { server.replace('_', " ") } else { words(server) }
}

/// Words that keep their own capitals wherever they stand.
const NAMES: &[&str] = &["Jira", "Confluence", "Google", "GitHub", "Slack", "JQL", "JSON", "URL", "HTML", "API", "SQL", "PDF"];

/// A name of a program's (`issueIdOrKey`, `run_in_background`) in words: "Issue id or key".
pub fn words(name: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut before = '_';
    for (at, c) in name.char_indices() {
        if matches!(c, '_' | '-' | ' ') {
            before = '_';
            continue;
        }
        // A word begins after a break, at a capital after a small letter, and at the last capital
        // of a run before a small letter (`HTMLPage`).
        let next_small = name[at + c.len_utf8()..].chars().next().is_some_and(char::is_lowercase);
        let begins = before == '_' || c.is_uppercase() && (!before.is_uppercase() || next_small);
        match parts.last_mut() {
            Some(word) if !begins => word.push(c),
            _ => parts.push(c.to_string()),
        }
        before = c;
    }
    for (n, word) in parts.iter_mut().enumerate() {
        *word = match NAMES.iter().find(|known| known.eq_ignore_ascii_case(word)) {
            Some(known) => known.to_string(),
            None if n == 0 => {
                let small = word.to_lowercase();
                let mut letters = small.chars();
                letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
            }
            None => word.to_lowercase(),
        };
    }
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn other(title: &str) -> String {
        let (kind, title) = head(ToolKind::Other, title, "{}");
        assert_eq!(kind, ToolKind::Other);
        title
    }

    #[test]
    fn a_tools_name_is_put_into_words() {
        assert_eq!(other("mcp__atlassian__getJiraIssue"), "Atlassian · Get Jira issue");
        assert_eq!(other("mcp__atlassian__searchJiraIssuesUsingJql"), "Atlassian · Search Jira issues using JQL");
        assert_eq!(other("mcp__claude_ai_Google_Sheets__get_values"), "Google Sheets · Get values");
        assert_eq!(other("mcp__t3-code__t3_background_wait"), "T3 code · T3 background wait");
        assert_eq!(other("other.task_wait"), "Other · Task wait");
        assert_eq!(other("update_steps"), "Update steps");
        assert_eq!(other("ToolSearch"), "Tool search");
        assert_eq!(other("task_wait"), "Task wait");
        assert_eq!(other("Skill"), "Skill");
    }

    #[test]
    fn what_is_words_already_stays() {
        for said in ["click 10,20, type “hi”", "active window", "screen", "Read a.txt", "", "3.5", "v1.2 of it"] {
            assert_eq!(other(said), said);
        }
    }

    #[test]
    fn only_a_nameless_kind_of_tool_is_renamed() {
        for (kind, title) in [(ToolKind::Command, "git log a.b"), (ToolKind::Search, "mcp__x__y"), (ToolKind::Subagent, "Find_it"), (ToolKind::Web, "example.com")] {
            assert_eq!(head(kind, title, "{}"), (kind, title.to_string()));
        }
    }

    #[test]
    fn kapelles_own_tool_under_antigravitys_name_shows_as_everywhere() {
        let shown = |title: &str, input: &str| head(ToolKind::Other, title, input);
        assert_eq!(shown("Run mcp_kapelle_be5802e6_Read", r#"{"file_path":"/a/b.rs"}"#), (ToolKind::FileRead, "/a/b.rs".into()));
        assert_eq!(shown("Run mcp_kapelle_Bash", r#"{"command":"ls\npwd"}"#), (ToolKind::Command, "ls".into()));
        assert_eq!(shown("Run mcp_kapelle_be5802e6_Grep", r#"{"pattern":"x"}"#), (ToolKind::Search, "x".into()));
        assert_eq!(shown("Run mcp_kapelle_be5802e6_task_wait", "{}"), (ToolKind::Other, "Task wait".into()));
        assert_eq!(shown("Run mcp_kapelle_be5802e6_Read", "cut off"), (ToolKind::FileRead, "Read".into()));
        assert_eq!(shown("Run mcp_other_Read", "{}"), (ToolKind::Other, "Run mcp_other_Read".into()));
    }

    #[test]
    fn a_file_is_named_by_its_whole_path() {
        assert_eq!(head(ToolKind::FileChange, "File ../../x/y.rs", r#"{"Path":"/home/x/y.rs"}"#), (ToolKind::FileChange, "/home/x/y.rs".into()));
        assert_eq!(head(ToolKind::FileRead, "File ../../x/y.rs", "cut off"), (ToolKind::FileRead, "File ../../x/y.rs".into()));
    }

    #[test]
    fn a_title_alone_says_what_it_can() {
        assert_eq!(alone("Run mcp_kapelle_be5802e6_Read"), "Read");
        assert_eq!(alone("mcp__atlassian__getJiraIssue"), "Atlassian · Get Jira issue");
        assert_eq!(alone("cargo test"), "cargo test");
        assert_eq!(alone("a_file.rs"), "a_file.rs");
    }
}
