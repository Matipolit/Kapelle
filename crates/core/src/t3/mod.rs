//! T3 Code's chats, read from its database without ever writing to it: the
//! list to choose from, and a chosen chat with all its items.

mod attachments;
#[doc(hidden)]
pub mod fixture;
mod map;
pub(crate) mod time;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::model::Ts;

pub use attachments::{Attached, copy_attachment};
pub use map::items;
pub use time::parse_time;

/// The tables and columns read; a T3 Code without one of them is laid out
/// differently and isn't read at all.
pub const REQUIRED: &[(&str, &[&str])] = &[
    ("projection_projects", &["project_id", "title", "workspace_root", "deleted_at"]),
    (
        "orchestration_v2_projection_threads",
        &["thread_id", "project_id", "title", "default_provider", "active_provider_thread_id", "created_at", "updated_at", "deleted_at", "payload_json"],
    ),
    ("orchestration_v2_projection_provider_threads", &["provider_thread_id", "thread_id", "payload_json"]),
    ("orchestration_v2_projection_turn_items", &["thread_id", "run_id", "ordinal", "type", "status", "payload_json"]),
    ("orchestration_v2_projection_runs", &["run_id", "thread_id", "status"]),
    ("orchestration_v2_projection_thread_item_counts", &["thread_id", "item_count"]),
];

/// A chat as the list shows it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChatInfo {
    pub id: String,
    pub title: String,
    pub project_title: String,
    /// Where the chat ran.
    pub folder: PathBuf,
    pub project_root: PathBuf,
    /// Ran in a folder of its own under `<T3 home>/scratch/`.
    pub scratch: bool,
    /// `claude` or `codex`.
    pub provider: String,
    pub last_activity_at: Ts,
    pub items: u64,
    /// Already in Kapelle; the service says.
    pub imported: bool,
}

/// A chat with everything the import takes from it.
#[derive(Clone, Debug, PartialEq)]
pub struct Chat {
    pub info: ChatInfo,
    pub title_renamed: bool,
    pub model: Option<String>,
    pub options: BTreeMap<String, String>,
    pub created_at: Ts,
    pub settled_at: Option<Ts>,
    pub unsettled_at: Option<Ts>,
    /// The agent's own session id.
    pub session: Option<String>,
    /// In order.
    pub items: Vec<RawItem>,
    /// The runs the user rolled back; their items are still in `items`.
    pub rolled_back: HashSet<String>,
    /// The items of each subagent's own work, by the subagent item's
    /// `childThreadId`, subagents of subagents too.
    pub children: HashMap<String, Vec<RawItem>>,
}

/// One of T3's items, as stored.
#[derive(Clone, Debug, PartialEq)]
pub struct RawItem {
    pub ordinal: i64,
    pub kind: String,
    pub status: String,
    pub run_id: Option<String>,
    pub payload: Value,
}

/// T3 Code's home: `$T3CODE_HOME`, else `~/.t3`; or the `t3Home` its
/// `config.json` names.
pub fn default_home() -> PathBuf {
    let home = match std::env::var_os("T3CODE_HOME") {
        Some(home) if !home.is_empty() => PathBuf::from(home),
        _ => dirs::home_dir().unwrap_or_default().join(".t3"),
    };
    resolve_home(home)
}

/// `home`, or the home a string `t3Home` in its `config.json` names.
fn resolve_home(home: PathBuf) -> PathBuf {
    let config = std::fs::read(home.join("config.json")).ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    match config.as_ref().and_then(|config| config.get("t3Home")).and_then(Value::as_str) {
        Some(named) if !named.is_empty() => PathBuf::from(named),
        _ => home,
    }
}

/// The chats there are, newest first: not deleted (nor their project), not
/// a subagent's own thread, and with items. Only thread rows, projects and
/// counts are read.
pub fn list(home: &Path) -> Result<Vec<ChatInfo>, String> {
    let db = open(home)?;
    let sql = format!("{THREADS} WHERE t.deleted_at IS NULL AND p.deleted_at IS NULL AND n.item_count > 0");
    let mut statement = db.prepare(&sql).map_err(failed)?;
    let rows = statement.query_map([], |row| thread_row(home, row)).map_err(failed)?;
    let mut chats = Vec::new();
    for row in rows {
        let row = row.map_err(failed)?;
        if !is_subagent(&row.payload) {
            chats.push(row.info);
        }
    }
    chats.sort_by(|a, b| b.last_activity_at.cmp(&a.last_activity_at).then_with(|| a.id.cmp(&b.id)));
    Ok(chats)
}

/// The chat `id` with all its items and its subagents' work.
pub fn read_chat(home: &Path, id: &str) -> Result<Chat, String> {
    let mut db = open(home)?;
    // One read transaction: one state of the database, should T3 be writing.
    let db = db.transaction().map_err(failed)?;
    let sql = format!("{THREADS} WHERE t.thread_id = ?1");
    let thread = db.query_row(&sql, [id], |row| thread_row(home, row)).optional().map_err(failed)?;
    let Some(ThreadRow { info, payload, created_at, active_provider_thread }) = thread else {
        return Err(format!("T3 Code has no chat {id}."));
    };

    let session = match active_provider_thread {
        Some(active) => db
            .query_row("SELECT payload_json FROM orchestration_v2_projection_provider_threads WHERE provider_thread_id = ?1", [active], |row| {
                row.get::<_, Option<String>>(0)
            })
            .optional()
            .map_err(failed)?
            .map(json)
            .and_then(|provider_thread| text(provider_thread.pointer("/nativeThreadRef/nativeId"))),
        None => None,
    };

    let mut statement = db
        .prepare("SELECT run_id FROM orchestration_v2_projection_runs WHERE thread_id = ?1 AND status = 'rolled_back'")
        .map_err(failed)?;
    let rolled_back = statement
        .query_map([id], |row| row.get::<_, Option<String>>(0))
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(failed)?
        .into_iter()
        .flatten()
        .collect();

    let items = read_items(&db, id)?;
    let mut children = HashMap::new();
    let mut pending: Vec<String> = child_threads(&items).collect();
    while let Some(child) = pending.pop() {
        if child == id || children.contains_key(&child) {
            continue;
        }
        let work = read_items(&db, &child)?;
        pending.extend(child_threads(&work));
        children.insert(child, work);
    }

    let selection = payload.get("modelSelection");
    let settled = payload.get("settledOverride").and_then(Value::as_str) == Some("settled");
    Ok(Chat {
        info,
        title_renamed: payload.get("titleRenamed").and_then(Value::as_bool).unwrap_or(false),
        model: text(selection.and_then(|selection| selection.get("model"))),
        options: options(selection),
        created_at: created_at.as_deref().and_then(parse_time).unwrap_or(0),
        settled_at: if settled { payload.get("settledAt").and_then(Value::as_str).and_then(parse_time) } else { None },
        unsettled_at: payload.get("unsettledAt").and_then(Value::as_str).and_then(parse_time),
        session,
        items,
        rolled_back,
        children,
    })
}

/// A thread with its project and count; the `WHERE` is added.
const THREADS: &str = "
SELECT t.thread_id, t.title, t.default_provider, t.updated_at, t.payload_json, p.title, p.workspace_root, n.item_count,
       t.created_at, t.active_provider_thread_id
FROM orchestration_v2_projection_threads t
LEFT JOIN projection_projects p ON p.project_id = t.project_id
LEFT JOIN orchestration_v2_projection_thread_item_counts n ON n.thread_id = t.thread_id";

struct ThreadRow {
    info: ChatInfo,
    payload: Value,
    created_at: Option<String>,
    active_provider_thread: Option<String>,
}

/// A row of `THREADS`. The folder is the thread's own (`worktreePath`) or
/// its project's root; a chat whose folder is under `<home>/scratch/` is a
/// scratch chat, of no project.
fn thread_row(home: &Path, row: &Row) -> rusqlite::Result<ThreadRow> {
    let payload = json(row.get(4)?);
    let project_root = PathBuf::from(row.get::<_, Option<String>>(6)?.unwrap_or_default());
    let folder = match text(payload.get("worktreePath")) {
        Some(folder) => PathBuf::from(folder),
        None => project_root.clone(),
    };
    let scratch = !folder.as_os_str().is_empty() && folder.starts_with(home.join("scratch"));
    let project_title = if scratch { "No project".to_string() } else { row.get::<_, Option<String>>(5)?.unwrap_or_default() };
    let provider = row.get::<_, Option<String>>(2)?.unwrap_or_default();
    let info = ChatInfo {
        id: row.get(0)?,
        title: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
        project_title,
        folder,
        project_root,
        scratch,
        provider: if provider.starts_with("codex") { "codex" } else { "claude" }.into(),
        last_activity_at: row.get::<_, Option<String>>(3)?.as_deref().and_then(parse_time).unwrap_or(0),
        items: row.get::<_, Option<i64>>(7)?.unwrap_or(0).max(0) as u64,
        imported: false,
    };
    Ok(ThreadRow { info, payload, created_at: row.get(8)?, active_provider_thread: row.get(9)? })
}

/// A subagent's own thread, not a chat.
fn is_subagent(payload: &Value) -> bool {
    payload.pointer("/lineage/relationshipToParent").and_then(Value::as_str) == Some("subagent")
}

/// The model's options: T3's `options` list of `{id, value}`, and any other
/// text beside the model (but the provider's `instanceId`).
fn options(selection: Option<&Value>) -> BTreeMap<String, String> {
    let mut options = BTreeMap::new();
    let Some(selection) = selection.and_then(Value::as_object) else { return options };
    for (key, value) in selection {
        if let (false, Some(value)) = (matches!(key.as_str(), "instanceId" | "model"), value.as_str()) {
            options.insert(key.clone(), value.to_string());
        }
    }
    for option in selection.get("options").and_then(Value::as_array).into_iter().flatten() {
        let Some(id) = option.get("id").and_then(Value::as_str) else { continue };
        let value = match option.get("value") {
            Some(Value::String(value)) => value.clone(),
            Some(value @ (Value::Bool(_) | Value::Number(_))) => value.to_string(),
            _ => continue,
        };
        options.insert(id.to_string(), value);
    }
    options
}

/// A thread's items, in order.
fn read_items(db: &Connection, thread_id: &str) -> Result<Vec<RawItem>, String> {
    let mut statement = db
        .prepare_cached("SELECT ordinal, type, status, run_id, payload_json FROM orchestration_v2_projection_turn_items WHERE thread_id = ?1 ORDER BY ordinal")
        .map_err(failed)?;
    let rows = statement
        .query_map([thread_id], |row| {
            Ok(RawItem {
                ordinal: row.get(0)?,
                kind: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                status: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                run_id: row.get(3)?,
                payload: json(row.get(4)?),
            })
        })
        .map_err(failed)?;
    rows.collect::<rusqlite::Result<_>>().map_err(failed)
}

/// The threads of the subagents among `items`.
fn child_threads(items: &[RawItem]) -> impl Iterator<Item = String> + '_ {
    items.iter().filter(|item| item.kind == "subagent").filter_map(|item| text(item.payload.get("childThreadId")))
}

/// T3's database, once it is seen to hold what is read. Opened read-only
/// (what `mode=ro` asks), so SQLite never writes to it; not `immutable`, as
/// T3 may be writing.
fn open(home: &Path) -> Result<Connection, String> {
    let path = home.join("userdata").join("statev2.sqlite");
    if !path.is_file() {
        return Err(format!("No T3 Code database at {}.", path.display()));
    }
    let db = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(failed)?;
    // T3 may be writing: wait for it a while rather than fail.
    db.busy_timeout(Duration::from_secs(5)).map_err(failed)?;
    let mut statement = db.prepare("SELECT name FROM pragma_table_info(?1)").map_err(failed)?;
    for (table, columns) in REQUIRED {
        let present: HashSet<String> = statement.query_map([table], |row| row.get(0)).and_then(|rows| rows.collect()).map_err(failed)?;
        if let Some(column) = columns.iter().find(|column| !present.contains(**column)) {
            return Err(format!("T3 Code's database isn't laid out as Kapelle knows it (no {table}.{column}); this T3 Code is newer than the import."));
        }
    }
    drop(statement);
    Ok(db)
}

fn failed(err: rusqlite::Error) -> String {
    format!("T3 Code's database couldn't be read: {err}")
}

/// A payload; `null` when there is none or it isn't JSON.
fn json(text: Option<String>) -> Value {
    text.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or(Value::Null)
}

/// A string that isn't empty.
fn text(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).filter(|text| !text.is_empty()).map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::fixture::{T3Home, schema};
    use super::*;
    use rusqlite::Connection;
    use serde_json::json;

    const SETTLED: &str = "2026-10-06T13:45:55.769Z";

    /// A thread's payload, much as T3 writes one.
    fn payload(title: &str, at: &str) -> Value {
        json!({
            "title": title,
            "createdAt": at,
            "updatedAt": at,
            "modelSelection": { "instanceId": "claudeAgent", "model": "claude-opus-5-5", "options": [{ "id": "effort", "value": "high" }] },
            "titleRenamed": null,
            "settledOverride": null,
            "settledAt": null,
            "unsettledAt": null,
            "worktreePath": null,
            "lineage": null,
        })
    }

    fn info(id: &str, title: &str, project_title: &str, folder: &Path, project_root: &Path, at: &str, items: u64) -> ChatInfo {
        ChatInfo {
            id: id.into(),
            title: title.into(),
            project_title: project_title.into(),
            folder: folder.into(),
            project_root: project_root.into(),
            scratch: false,
            provider: "claude".into(),
            last_activity_at: parse_time(at).unwrap(),
            items,
            imported: false,
        }
    }

    #[test]
    fn chats_are_listed_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let t3 = T3Home::new(home);
        let garden = Path::new("/work/garden");
        let scratch_root = home.join("scratch");
        let scratch_folder = scratch_root.join("2026-10-01-x-abcd1234");
        t3.project("p-garden", "Garden", garden);
        t3.project("p-none", "Loose ends", &scratch_root);

        t3.thread("t-old", "p-garden", payload("Water the beans", "2026-10-01T09:00:00.000Z"));
        t3.count("t-old", 4);
        let mut codex = payload("Prune the hedge", "2026-10-03T09:00:00.000Z");
        codex["modelSelection"] = json!({ "instanceId": "codex_0a1b2c3d", "model": "gpt-6.2-sol" });
        t3.thread("t-codex", "p-garden", codex);
        t3.count("t-codex", 2);
        let mut scratch = payload("Sort the seeds", "2026-10-02T09:00:00.000Z");
        scratch["worktreePath"] = json!(scratch_folder);
        t3.thread("t-scratch", "p-none", scratch);
        t3.count("t-scratch", 7);

        let mut deleted = payload("Gone", "2026-10-04T09:00:00.000Z");
        deleted["deletedAt"] = json!("2026-10-05T09:00:00.000Z");
        t3.thread("t-deleted", "p-garden", deleted);
        t3.count("t-deleted", 3);
        let mut subagent = payload("A subagent's work", "2026-10-04T09:00:00.000Z");
        subagent["lineage"] = json!({ "relationshipToParent": "subagent" });
        t3.thread("t-sub", "p-garden", subagent);
        t3.count("t-sub", 5);
        t3.thread("t-empty", "p-garden", payload("Nothing yet", "2026-10-04T09:00:00.000Z"));
        t3.count("t-empty", 0);
        t3.thread("t-uncounted", "p-garden", payload("Never counted", "2026-10-04T09:00:00.000Z"));

        let mut codex = info("t-codex", "Prune the hedge", "Garden", garden, garden, "2026-10-03T09:00:00.000Z", 2);
        codex.provider = "codex".into();
        let mut scratch = info("t-scratch", "Sort the seeds", "No project", &scratch_folder, &scratch_root, "2026-10-02T09:00:00.000Z", 7);
        scratch.scratch = true;
        let old = info("t-old", "Water the beans", "Garden", garden, garden, "2026-10-01T09:00:00.000Z", 4);
        assert_eq!(list(home).unwrap(), vec![codex, scratch, old]);
    }

    /// A chat of four items whose third is a subagent with a subagent of
    /// its own, and whose second run was rolled back.
    fn chat_with_subagents(home: &Path) -> T3Home {
        let t3 = T3Home::new(home);
        t3.project("p-garden", "Garden", Path::new("/work/garden"));
        let mut main = payload("Plan the beds", "2026-10-05T08:00:00.000Z");
        main["updatedAt"] = json!("2026-10-06T14:00:00.000Z");
        main["titleRenamed"] = json!(true);
        main["modelSelection"] = json!({
            "instanceId": "claudeAgent",
            "model": "claude-opus-5-5",
            "options": [{ "id": "effort", "value": "high" }, { "id": "fastMode", "value": false }],
        });
        main["settledOverride"] = json!("settled");
        main["settledAt"] = json!(SETTLED);
        main["activeProviderThreadId"] = json!("pt-new");
        t3.thread("t-main", "p-garden", main);
        t3.count("t-main", 4);
        t3.provider_thread("pt-old", "t-main", "sess-0");
        t3.provider_thread("pt-new", "t-main", "sess-1");

        t3.item("t-main", 2, Some("r1"), json!({ "type": "assistant_message", "status": "completed", "text": "Beds go north." }));
        t3.item("t-main", 4, Some("r2"), json!({ "type": "assistant_message", "status": "completed", "text": "Done." }));
        t3.item("t-main", 1, Some("r1"), json!({ "type": "user_message", "status": "completed", "text": "Where do the beds go?" }));
        t3.item("t-main", 3, Some("r2"), json!({ "type": "subagent", "status": "completed", "childThreadId": "sub-1" }));
        t3.item("sub-1", 1, None, json!({ "type": "command_execution", "status": "completed", "command": "ls" }));
        t3.item("sub-1", 2, None, json!({ "type": "subagent", "status": "failed", "childThreadId": "sub-2" }));
        t3.item("sub-2", 1, None, json!({ "type": "assistant_message", "status": "completed", "text": "Nothing here." }));
        t3.run("r1", "t-main", "completed");
        t3.run("r2", "t-main", "rolled_back");
        t3.run("r9", "t-elsewhere", "rolled_back");
        t3
    }

    #[test]
    fn a_chat_is_read_with_its_subagents_work() {
        let dir = tempfile::tempdir().unwrap();
        chat_with_subagents(dir.path());
        let chat = read_chat(dir.path(), "t-main").unwrap();

        let garden = Path::new("/work/garden");
        assert_eq!(chat.info, info("t-main", "Plan the beds", "Garden", garden, garden, "2026-10-06T14:00:00.000Z", 4));
        assert!(chat.title_renamed);
        assert_eq!(chat.model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(chat.options, BTreeMap::from([("effort".to_string(), "high".to_string()), ("fastMode".to_string(), "false".to_string())]));
        assert_eq!(chat.created_at, parse_time("2026-10-05T08:00:00.000Z").unwrap());
        assert_eq!(chat.settled_at, Some(1_791_294_355_769));
        assert_eq!(chat.unsettled_at, None);
        assert_eq!(chat.session.as_deref(), Some("sess-1"));
        assert_eq!(chat.rolled_back, HashSet::from(["r2".to_string()]));

        let ordinals = |items: &[RawItem]| items.iter().map(|item| item.ordinal).collect::<Vec<_>>();
        assert_eq!(ordinals(&chat.items), [1, 2, 3, 4]);
        let first = &chat.items[0];
        assert_eq!((first.kind.as_str(), first.status.as_str(), first.run_id.as_deref()), ("user_message", "completed", Some("r1")));
        assert_eq!(first.payload["text"], "Where do the beds go?");
        assert_eq!(chat.children.len(), 2);
        assert_eq!(ordinals(&chat.children["sub-1"]), [1, 2]);
        assert_eq!(chat.children["sub-1"][1].status, "failed");
        assert_eq!(chat.children["sub-2"][0].payload["text"], "Nothing here.");

        assert!(read_chat(dir.path(), "t-missing").is_err());
    }

    #[test]
    fn an_unknown_layout_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("userdata")).unwrap();
        let db = Connection::open(dir.path().join("userdata").join("statev2.sqlite")).unwrap();
        db.execute_batch(&schema(&[("orchestration_v2_projection_turn_items", "payload_json")])).unwrap();
        drop(db);
        for err in [list(dir.path()).unwrap_err(), read_chat(dir.path(), "t-main").unwrap_err()] {
            assert_eq!(
                err,
                "T3 Code's database isn't laid out as Kapelle knows it (no orchestration_v2_projection_turn_items.payload_json); this T3 Code is newer than the import."
            );
        }
    }

    #[test]
    fn looking_for_no_database_makes_none() {
        let dir = tempfile::tempdir().unwrap();
        assert!(list(dir.path()).is_err() && read_chat(dir.path(), "t-main").is_err());
        assert!(!dir.path().join("userdata").exists());
    }

    #[test]
    fn the_database_is_opened_read_only() {
        let dir = tempfile::tempdir().unwrap();
        drop(chat_with_subagents(dir.path()));
        let userdata = dir.path().join("userdata");
        let file = userdata.join("statev2.sqlite");
        let state = || (std::fs::read(&file).unwrap(), std::fs::metadata(&file).unwrap().modified().unwrap());
        let before = state();
        let names = || {
            let mut names: Vec<_> = std::fs::read_dir(&userdata).unwrap().map(|entry| entry.unwrap().file_name()).collect();
            names.sort();
            names
        };
        let names_before = names();

        assert_eq!(list(dir.path()).unwrap().len(), 1);
        assert_eq!(read_chat(dir.path(), "t-main").unwrap().items.len(), 4);

        assert!(state() == before, "the database file changed");
        assert_eq!(names(), names_before);
    }

    #[test]
    fn a_busy_database_is_waited_for() {
        let dir = tempfile::tempdir().unwrap();
        drop(chat_with_subagents(dir.path()));
        // T3 writing: its lock held a while, then let go.
        let writer = Connection::open(dir.path().join("userdata").join("statev2.sqlite")).unwrap();
        writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let held = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            writer.execute_batch("COMMIT").unwrap();
        });
        assert_eq!(list(dir.path()).unwrap().len(), 1);
        held.join().unwrap();
    }

    #[test]
    fn times_are_read() {
        assert_eq!(parse_time("2026-10-06T13:45:55.769Z"), Some(1_791_294_355_769));
        assert_eq!(parse_time("2026-10-06T13:45:55Z"), Some(1_791_294_355_000));
        assert_eq!(parse_time("1970-01-01T00:00:00.5Z"), Some(500));
        assert_eq!(parse_time("nonsense"), None);
        assert_eq!(parse_time("2026-13-06T13:45:55Z"), None);
        assert_eq!(parse_time(""), None);
    }

    #[test]
    fn the_home_can_be_named_in_its_config() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(resolve_home(dir.path().to_path_buf()), dir.path());
        std::fs::write(dir.path().join("config.json"), r#"{"t3Home": "/elsewhere/t3"}"#).unwrap();
        assert_eq!(resolve_home(dir.path().to_path_buf()), Path::new("/elsewhere/t3"));
        std::fs::write(dir.path().join("config.json"), r#"{"t3Home": 3}"#).unwrap();
        assert_eq!(resolve_home(dir.path().to_path_buf()), dir.path());
    }
}
