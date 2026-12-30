//! Kapelle's own database: projects, threads, what each conversation
//! showed, and messages waiting their turn. Only the service thread uses it.
//!
//! Rows are the model's structs as JSON beside the few columns SQLite needs
//! (ids, what belongs to what, order), so a field added to a struct needs no
//! migration.

use std::fmt;
use std::path::Path;

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::model::{Id, Item, ItemBody, Project, ProviderInfo, QueuedMessage, Thread};

/// Adds a thread, or replaces the one with its id; its items stay.
const PUT_THREAD: &str = "INSERT INTO threads (id, project, body) VALUES (?1, ?2, ?3)
     ON CONFLICT (id) DO UPDATE SET project = excluded.project, body = excluded.body";

/// Adds a thread; fails if there is one with its id.
const ADD_THREAD: &str = "INSERT INTO threads (id, project, body) VALUES (?1, ?2, ?3)";

/// Adds a waiting message; fails if there is one with its id.
const ADD_QUEUED: &str = "INSERT INTO queued (id, thread, created_at, body) VALUES (?1, ?2, ?3, ?4)";

/// Puts an item at the end of its thread.
const APPEND_ITEM: &str = "INSERT INTO items (id, thread, position, body)
     VALUES (?1, ?2, (SELECT coalesce(max(position), -1) + 1 FROM items WHERE thread = ?2), ?3)";

/// Adds a waiting message, or replaces the one with its id.
const PUT_QUEUED: &str = "INSERT INTO queued (id, thread, created_at, body) VALUES (?1, ?2, ?3, ?4)
     ON CONFLICT (id) DO UPDATE SET body = excluded.body";

/// What `PRAGMA user_version` says of a database this code wrote.
const SCHEMA_VERSION: i64 = 1;

const SCHEMA: &str = "
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE projects (id TEXT PRIMARY KEY, body TEXT NOT NULL);
CREATE TABLE threads (
    id TEXT PRIMARY KEY,
    project TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    body TEXT NOT NULL
);
CREATE TABLE items (
    id TEXT PRIMARY KEY,
    thread TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    body TEXT NOT NULL
);
CREATE INDEX items_by_thread ON items (thread, position);
CREATE TABLE queued (
    id TEXT PRIMARY KEY,
    thread TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    body TEXT NOT NULL
);
CREATE TABLE providers (id INTEGER PRIMARY KEY CHECK (id = 1), body TEXT NOT NULL);
";

#[derive(Debug)]
pub enum StoreError {
    Sqlite(rusqlite::Error),
    Json(serde_json::Error),
    Io(std::io::Error),
    /// The file is from a Kapelle that knows more than this one.
    Newer(i64),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Sqlite(err) => write!(f, "the database failed: {err}"),
            StoreError::Json(err) => write!(f, "the database holds something unreadable: {err}"),
            StoreError::Io(err) => write!(f, "couldn't make the database's folder: {err}"),
            StoreError::Newer(version) => write!(
                f,
                "the database was written by a newer version of Kapelle (format {version}, this one knows {SCHEMA_VERSION})"
            ),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<rusqlite::Error> for StoreError {
    fn from(err: rusqlite::Error) -> StoreError {
        StoreError::Sqlite(err)
    }
}

impl From<serde_json::Error> for StoreError {
    fn from(err: serde_json::Error) -> StoreError {
        StoreError::Json(err)
    }
}

pub type StoreResult<T> = Result<T, StoreError>;

pub struct Store {
    db: Connection,
    machine: Id,
    scratch: Id,
}

/// An id kept in `meta` under `key`: made the first time, the same ever after.
fn meta_id(db: &Connection, key: &str) -> StoreResult<Id> {
    let stored: Option<String> = db.query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| row.get(0)).optional()?;
    if let Some(id) = stored.and_then(|value| value.parse().ok()) {
        return Ok(id);
    }
    let id = Id::new();
    db.execute("INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)", [key, &id.to_string()])?;
    Ok(id)
}

/// Whether the database at `path` has a thread with the id `thread`, for a process that isn't its
/// Kapelle: only read. No database there has none.
pub fn has_thread(path: &Path, thread: Id) -> StoreResult<bool> {
    if !path.exists() {
        return Ok(false);
    }
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    let found: Option<i64> = db.query_row("SELECT 1 FROM threads WHERE id = ?1", [thread.to_string()], |row| row.get(0)).optional()?;
    Ok(found.is_some())
}

impl Store {
    /// Opens the database at `path`, making it and its folders if needed.
    pub fn open(path: &Path) -> StoreResult<Store> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(StoreError::Io)?;
        }
        let db = Connection::open(path)?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version > SCHEMA_VERSION {
            return Err(StoreError::Newer(version));
        }
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "foreign_keys", true)?;
        if version == 0 {
            db.execute_batch(&format!("BEGIN; {SCHEMA} PRAGMA user_version = {SCHEMA_VERSION}; COMMIT;"))?;
        }
        let machine = meta_id(&db, "machine")?;
        let scratch = meta_id(&db, "scratch")?;
        Ok(Store { db, machine, scratch })
    }

    /// This installation's id: made the first time, the same ever after.
    pub fn machine(&self) -> Id {
        self.machine
    }

    /// The id of the project kept for scratch chats, whether it was made
    /// yet or not: made the first time, the same ever after.
    pub fn scratch(&self) -> Id {
        self.scratch
    }

    pub fn projects(&self) -> StoreResult<Vec<Project>> {
        self.bodies("SELECT body FROM projects ORDER BY rowid", [])
    }

    /// Adds the project, or replaces the one with its id.
    pub fn put_project(&self, project: &Project) -> StoreResult<()> {
        // Not INSERT OR REPLACE: replacing deletes the old row first, and
        // what hangs on it would go with it.
        self.exec(
            "INSERT INTO projects (id, body) VALUES (?1, ?2) ON CONFLICT (id) DO UPDATE SET body = excluded.body",
            params![project.id.to_string(), json(project)?],
        )
    }

    /// Its threads, their items and queued messages go too.
    pub fn delete_project(&self, id: Id) -> StoreResult<()> {
        self.exec("DELETE FROM projects WHERE id = ?1", [id.to_string()])
    }

    pub fn threads(&self) -> StoreResult<Vec<Thread>> {
        self.bodies("SELECT body FROM threads ORDER BY rowid", [])
    }

    /// Adds the thread, or replaces the one with its id; its items stay.
    pub fn put_thread(&self, thread: &Thread) -> StoreResult<()> {
        self.exec(PUT_THREAD, params![thread.id.to_string(), thread.project.to_string(), json(thread)?])
    }

    /// The thread and its items, in order, all or none.
    pub fn import_thread(&self, thread: &Thread, items: &[Item]) -> StoreResult<()> {
        self.import_threads(&[], std::slice::from_ref(thread), items, &[])
    }

    /// The threads, their items (each thread's in order) and the messages waiting in them, all or
    /// none: in the place of the threads `instead`, which go with all that is theirs. None may be
    /// there otherwise: nothing else is replaced.
    pub fn import_threads(&self, instead: &[Id], threads: &[Thread], items: &[Item], queue: &[QueuedMessage]) -> StoreResult<()> {
        let tx = self.db.unchecked_transaction()?;
        for thread in instead {
            tx.execute("DELETE FROM threads WHERE id = ?1", [thread.to_string()])?;
        }
        for thread in threads {
            tx.execute(ADD_THREAD, params![thread.id.to_string(), thread.project.to_string(), json(thread)?])?;
        }
        for item in items {
            tx.execute(APPEND_ITEM, params![item.id.to_string(), item.thread.to_string(), json(item)?])?;
        }
        for message in queue {
            tx.execute(ADD_QUEUED, params![message.id.to_string(), message.thread.to_string(), message.created_at, json(message)?])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn delete_thread(&self, id: Id) -> StoreResult<()> {
        self.exec("DELETE FROM threads WHERE id = ?1", [id.to_string()])
    }

    /// In the order they were appended.
    pub fn items(&self, thread: Id) -> StoreResult<Vec<Item>> {
        self.bodies("SELECT body FROM items WHERE thread = ?1 ORDER BY position", [thread.to_string()])
    }

    /// The item `id` of a thread and those right under it, in the order they were appended.
    pub fn item_and_under(&self, thread: Id, id: Id) -> StoreResult<Vec<Item>> {
        // Only what names it is read as JSON: a long thread's items are tens of megabytes.
        let mut items: Vec<Item> = self.bodies("SELECT body FROM items WHERE thread = ?1 AND instr(body, ?2) ORDER BY position", [thread.to_string(), id.to_string()])?;
        items.retain(|item| item.id == id || item.parent == Some(id));
        Ok(items)
    }

    /// The text of the agent's latest message in the thread's last turn, among its last items: not
    /// a subagent's, and none from a turn before, so a turn that said nothing has none.
    pub fn last_reply(&self, thread: Id) -> StoreResult<Option<String>> {
        let latest = self.latest(thread)?;
        let turn = latest.iter().take_while(|item| {
            !matches!(item.body, ItemBody::UserMessage { .. } | ItemBody::TurnStart | ItemBody::JobNote { in_turn: false, .. })
        });
        Ok(turn.filter(|item| item.parent.is_none()).find_map(|item| match &item.body {
            ItemBody::AssistantMessage { text, .. } => Some(text.clone()),
            _ => None,
        }))
    }

    /// The message of the thread's latest error, among its last items.
    pub fn last_error(&self, thread: Id) -> StoreResult<Option<String>> {
        Ok(self.latest(thread)?.into_iter().find_map(|item| match item.body {
            ItemBody::Error { message } => Some(message),
            _ => None,
        }))
    }

    /// The title of the last tool call in the thread, however far back.
    pub fn last_tool(&self, thread: Id) -> StoreResult<Option<String>> {
        Ok(self.last_of(thread, "toolCall", false)?.and_then(|item| match item.body {
            ItemBody::ToolCall { title, .. } => Some(title),
            _ => None,
        }))
    }

    /// The text of the agent's last message in the thread, however far back: not a subagent's.
    pub fn last_said(&self, thread: Id) -> StoreResult<Option<String>> {
        Ok(self.last_of(thread, "assistantMessage", true)?.and_then(|item| match item.body {
            ItemBody::AssistantMessage { text, .. } => Some(text),
            _ => None,
        }))
    }

    /// The message of the last error in the thread, however far back.
    pub fn last_failure(&self, thread: Id) -> StoreResult<Option<String>> {
        Ok(self.last_of(thread, "error", false)?.and_then(|item| match item.body {
            ItemBody::Error { message } => Some(message),
            _ => None,
        }))
    }

    /// The thread's last item whose body is of `kind`, as the body's JSON names it; `top_level`:
    /// among those of no subagent. That one row is read, not the thread.
    fn last_of(&self, thread: Id, kind: &str, top_level: bool) -> StoreResult<Option<Item>> {
        let sql = if top_level {
            "SELECT body FROM items WHERE thread = ?1 AND json_extract(body, '$.body.kind') = ?2 AND json_extract(body, '$.parent') IS NULL
             ORDER BY position DESC LIMIT 1"
        } else {
            "SELECT body FROM items WHERE thread = ?1 AND json_extract(body, '$.body.kind') = ?2 ORDER BY position DESC LIMIT 1"
        };
        Ok(self.bodies(sql, params![thread.to_string(), kind])?.pop())
    }

    /// The last items of a thread, newest first: as far back as anything looks for the last of a kind.
    fn latest(&self, thread: Id) -> StoreResult<Vec<Item>> {
        self.bodies("SELECT body FROM items WHERE thread = ?1 ORDER BY position DESC LIMIT 200", [thread.to_string()])
    }

    /// Puts the item at the end of its thread.
    pub fn append_item(&self, item: &Item) -> StoreResult<()> {
        self.exec(APPEND_ITEM, params![item.id.to_string(), item.thread.to_string(), json(item)?])
    }

    /// Replaces the item with this id; it keeps its place.
    pub fn update_item(&self, item: &Item) -> StoreResult<()> {
        self.exec("UPDATE items SET body = ?2 WHERE id = ?1", params![item.id.to_string(), json(item)?])
    }

    pub fn delete_item(&self, id: Id) -> StoreResult<()> {
        self.exec("DELETE FROM items WHERE id = ?1", [id.to_string()])
    }

    /// Oldest first.
    pub fn queue(&self, thread: Id) -> StoreResult<Vec<QueuedMessage>> {
        self.bodies("SELECT body FROM queued WHERE thread = ?1 ORDER BY created_at, rowid", [thread.to_string()])
    }

    pub fn put_queued(&self, message: &QueuedMessage) -> StoreResult<()> {
        self.exec(
            PUT_QUEUED,
            params![message.id.to_string(), message.thread.to_string(), message.created_at, json(message)?],
        )
    }

    pub fn delete_queued(&self, id: Id) -> StoreResult<()> {
        self.exec("DELETE FROM queued WHERE id = ?1", [id.to_string()])
    }

    /// Every queued message of every thread waits for the user from now on.
    pub fn hold_all_queued(&self) -> StoreResult<()> {
        self.exec("UPDATE queued SET body = json_set(body, '$.held', json('true'))", [])
    }

    /// The providers and their models as last seen.
    pub fn providers(&self) -> StoreResult<Vec<ProviderInfo>> {
        let body: Option<String> = self.db.query_row("SELECT body FROM providers WHERE id = 1", [], |row| row.get(0)).optional()?;
        Ok(match body {
            Some(body) => serde_json::from_str(&body)?,
            None => Vec::new(),
        })
    }

    pub fn set_providers(&self, providers: &[ProviderInfo]) -> StoreResult<()> {
        self.exec("INSERT INTO providers (id, body) VALUES (1, ?1) ON CONFLICT (id) DO UPDATE SET body = excluded.body", [json(&providers)?])
    }

    /// Runs one statement that answers nothing.
    fn exec<P: rusqlite::Params>(&self, sql: &str, params: P) -> StoreResult<()> {
        self.db.execute(sql, params)?;
        Ok(())
    }

    /// The rows of a query for one `body` column, read back as `T`.
    fn bodies<T: DeserializeOwned, P: rusqlite::Params>(&self, sql: &str, params: P) -> StoreResult<Vec<T>> {
        let mut statement = self.db.prepare_cached(sql)?;
        let rows = statement.query_map(params, |row| row.get::<_, String>(0))?;
        let mut out = Vec::new();
        for body in rows {
            out.push(serde_json::from_str(&body?)?);
        }
        Ok(out)
    }
}

fn json<T: Serialize + ?Sized>(value: &T) -> StoreResult<String> {
    Ok(serde_json::to_string(value)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::thread_at;
    use crate::model::{ItemBody, ModelInfo, PcCall, PcJob, PermissionMode, ToolKind, ToolStatus, Ts};

    fn project(at: Ts) -> Project {
        Project { id: Id::new(), machine: Id::new(), title: "p".into(), path: "/w/p".into(), created_at: at, last_used_at: at, color: None, scratch: false, profile: None, screen: false }
    }

    #[test]
    fn the_scratch_project_id_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("k.sqlite");
        let first = Store::open(&path).unwrap().scratch();
        assert_eq!(Store::open(&path).unwrap().scratch(), first);
        assert_ne!(first, Store::open(&path).unwrap().machine());
    }

    fn item(thread: Id, text: &str) -> Item {
        Item {
            id: Id::new(),
            thread,
            parent: None,
            created_at: 1,
            updated_at: 1,
            body: ItemBody::UserMessage { text: text.into() },
        }
    }

    fn queued(thread: Id, text: &str, at: Ts) -> QueuedMessage {
        QueuedMessage { id: Id::new(), thread, text: text.into(), held: false, created_at: at, note: None }
    }

    /// A store with one project and one thread in it.
    fn seeded(path: &Path) -> (Store, Project, Thread) {
        let store = Store::open(path).unwrap();
        let project = project(1);
        let mut thread = thread_at(2);
        thread.project = project.id;
        store.put_project(&project).unwrap();
        store.put_thread(&thread).unwrap();
        (store, project, thread)
    }

    #[test]
    fn machine_id_survives_reopening() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/kapelle.sqlite");
        let first = Store::open(&path).unwrap().machine();
        assert_eq!(Store::open(&path).unwrap().machine(), first);
    }

    #[test]
    fn projects_threads_items_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kapelle.sqlite");
        let (store, project, thread) = seeded(&path);
        let items = [item(thread.id, "a"), item(thread.id, "b"), item(thread.id, "c")];
        for item in &items {
            store.append_item(item).unwrap();
        }
        drop(store);
        let store = Store::open(&path).unwrap();
        assert_eq!(store.projects().unwrap(), [project]);
        assert_eq!(store.threads().unwrap(), [thread.clone()]);
        assert_eq!(store.items(thread.id).unwrap(), items);
    }

    #[test]
    fn an_item_comes_with_those_right_under_it() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _, thread) = seeded(&dir.path().join("k.sqlite"));
        let call = item(thread.id, "a call");
        let step = Item { parent: Some(call.id), ..item(thread.id, "its step") };
        let deeper = Item { parent: Some(step.id), ..item(thread.id, "a step of that") };
        // Naming it isn't being under it.
        let names = item(thread.id, &call.id.to_string());
        for item in [&call, &step, &deeper, &names] {
            store.append_item(item).unwrap();
        }
        assert_eq!(store.item_and_under(thread.id, call.id).unwrap(), [call, step]);
        assert_eq!(store.item_and_under(thread.id, Id::new()).unwrap(), []);
    }

    #[test]
    fn import_thread_is_all_or_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _, first) = seeded(&dir.path().join("k.sqlite"));
        let (a, b) = (item(first.id, "a"), item(first.id, "b"));
        let mut imported = thread_at(3);
        imported.project = first.project;
        let (a, b) = (Item { thread: imported.id, ..a }, Item { thread: imported.id, ..b });
        store.import_thread(&imported, &[a.clone(), b.clone()]).unwrap();
        assert_eq!(store.items(imported.id).unwrap(), [a, b]);

        let mut broken = thread_at(4);
        broken.project = first.project;
        let twice = item(broken.id, "twice");
        assert!(store.import_thread(&broken, &[twice.clone(), twice]).is_err());
        assert!(!store.threads().unwrap().iter().any(|thread| thread.id == broken.id));
        assert!(store.items(broken.id).unwrap().is_empty());
    }

    #[test]
    fn an_older_thread_reads_without_import_fields() {
        let mut body = serde_json::to_value(thread_at(1)).unwrap();
        assert!(body.get("forkSession").is_none(), "{body}");
        body.as_object_mut().unwrap().remove("imported");
        let read: Thread = serde_json::from_value(body).unwrap();
        assert_eq!((read.imported, read.fork_session), (None, false));
    }

    #[test]
    fn a_thread_from_before_reads_without_the_new_fields() {
        let body = serde_json::to_value(thread_at(1)).unwrap();
        assert!(body.get("pcJobs").is_none() && body.get("pcCalls").is_none() && body.get("held").is_none(), "{body}");
        let read: Thread = serde_json::from_value(body).unwrap();
        assert_eq!((read.pc_jobs, read.pc_calls, read.held), (Vec::new(), Vec::new(), false));
        // With them, they are written and read back.
        let job = PcJob { id: Id::new(), label: "train".into(), command: "make train".into(), started_at: 5, ended: true };
        let call = PcCall { call: Id::new(), sent_at: 4 };
        let thread = Thread { pc_jobs: vec![job], pc_calls: vec![call], held: true, ..thread_at(1) };
        let body = serde_json::to_value(&thread).unwrap();
        assert_eq!((body["pcJobs"][0]["ended"].as_bool(), body["pcCalls"][0]["sentAt"].as_i64(), body["held"].as_bool()), (Some(true), Some(4), Some(true)), "{body}");
        assert_eq!(serde_json::from_value::<Thread>(body).unwrap(), thread);
    }

    #[test]
    fn putting_a_thread_again_keeps_its_items() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _, mut thread) = seeded(&dir.path().join("k.sqlite"));
        store.append_item(&item(thread.id, "a")).unwrap();
        thread.title = "renamed".into();
        store.put_thread(&thread).unwrap();
        assert_eq!(store.threads().unwrap()[0].title, "renamed");
        assert_eq!(store.items(thread.id).unwrap().len(), 1);
    }

    #[test]
    fn update_item_keeps_its_place() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _, thread) = seeded(&dir.path().join("k.sqlite"));
        let (a, mut b, c) = (item(thread.id, "a"), item(thread.id, "b"), item(thread.id, "c"));
        for item in [&a, &b, &c] {
            store.append_item(item).unwrap();
        }
        b.body = ItemBody::UserMessage { text: "b2".into() };
        store.update_item(&b).unwrap();
        assert_eq!(store.items(thread.id).unwrap(), [a.clone(), b, c.clone()]);
        store.delete_item(a.id).unwrap();
        assert_eq!(store.items(thread.id).unwrap().len(), 2);
        // A new item still goes to the end.
        let d = item(thread.id, "d");
        store.append_item(&d).unwrap();
        assert_eq!(store.items(thread.id).unwrap().last(), Some(&d));
    }

    #[test]
    fn the_last_of_a_kind_is_found_however_far_back() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _, thread) = seeded(&dir.path().join("k.sqlite"));
        assert_eq!((store.last_tool(thread.id).unwrap(), store.last_said(thread.id).unwrap(), store.last_failure(thread.id).unwrap()), (None, None, None));
        let with = |body: ItemBody, parent: Option<Id>| Item { body, parent, ..item(thread.id, "") };
        let said = |text: &str, parent| with(ItemBody::AssistantMessage { text: text.into(), streaming: false }, parent);
        let tool = |title: &str| {
            with(ItemBody::ToolCall { tool: ToolKind::Command, title: title.into(), input: String::new(), output: String::new(), status: ToolStatus::Done, added: None, removed: None }, None)
        };
        let agent = Id::new();
        let mut items = vec![with(ItemBody::Error { message: "first".into() }, None), said("mine", None), with(ItemBody::Error { message: "why".into() }, Some(agent)), tool("ls")];
        // Further back than `latest` looks.
        items.extend((0..250).map(|n| said(&format!("inner {n}"), Some(agent))));
        for item in &items {
            store.append_item(item).unwrap();
        }
        assert_eq!(store.last_tool(thread.id).unwrap().as_deref(), Some("ls"));
        assert_eq!(store.last_said(thread.id).unwrap().as_deref(), Some("mine"));
        assert_eq!(store.last_failure(thread.id).unwrap().as_deref(), Some("why"));
        // As reading every item finds them.
        let all = store.items(thread.id).unwrap();
        let last_said = all.iter().rev().find_map(|item| match &item.body {
            ItemBody::AssistantMessage { text, .. } if item.parent.is_none() => Some(text.clone()),
            _ => None,
        });
        assert_eq!(store.last_said(thread.id).unwrap(), last_said);
    }

    #[test]
    fn deleting_a_project_takes_everything_under_it() {
        let dir = tempfile::tempdir().unwrap();
        let (store, project, thread) = seeded(&dir.path().join("k.sqlite"));
        store.append_item(&item(thread.id, "a")).unwrap();
        store.put_queued(&queued(thread.id, "q", 1)).unwrap();
        store.delete_project(project.id).unwrap();
        assert!(store.projects().unwrap().is_empty());
        assert!(store.threads().unwrap().is_empty());
        assert!(store.items(thread.id).unwrap().is_empty());
        assert!(store.queue(thread.id).unwrap().is_empty());
    }

    #[test]
    fn deleting_a_thread_takes_its_items() {
        let dir = tempfile::tempdir().unwrap();
        let (store, project, thread) = seeded(&dir.path().join("k.sqlite"));
        store.append_item(&item(thread.id, "a")).unwrap();
        store.delete_thread(thread.id).unwrap();
        assert!(store.threads().unwrap().is_empty());
        assert!(store.items(thread.id).unwrap().is_empty());
        assert_eq!(store.projects().unwrap(), [project]);
    }

    #[test]
    fn queue_is_oldest_first_and_can_be_held() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _, thread) = seeded(&dir.path().join("k.sqlite"));
        let (late, early) = (queued(thread.id, "late", 20), queued(thread.id, "early", 10));
        store.put_queued(&late).unwrap();
        store.put_queued(&early).unwrap();
        assert_eq!(store.queue(thread.id).unwrap(), [early.clone(), late.clone()]);
        store.hold_all_queued().unwrap();
        let held = store.queue(thread.id).unwrap();
        assert_eq!(held.iter().map(|q| (q.text.as_str(), q.held)).collect::<Vec<_>>(), [("early", true), ("late", true)]);
        store.delete_queued(early.id).unwrap();
        assert_eq!(store.queue(thread.id).unwrap().len(), 1);
    }

    #[test]
    fn providers_cache_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("k.sqlite")).unwrap();
        assert!(store.providers().unwrap().is_empty());
        let providers = [ProviderInfo {
            id: "claude".into(),
            name: "Claude".into(),
            account: "a@b.c".into(),
            available: true,
            problem: String::new(),
            models: vec![ModelInfo { id: "haiku".into(), name: "Haiku".into(), description: "d".into(), options: vec![] }],
            permission_modes: vec![PermissionMode::FullAccess],
            reviews_edits: true,
            reviews_everywhere: true,
        }];
        store.set_providers(&providers).unwrap();
        store.set_providers(&providers).unwrap();
        assert_eq!(store.providers().unwrap(), providers);
    }

    #[test]
    fn a_newer_database_is_refused_not_wiped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("k.sqlite");
        drop(seeded(&path));
        Connection::open(&path).unwrap().pragma_update(None, "user_version", 999).unwrap();
        let size = std::fs::metadata(&path).unwrap().len();
        let err = Store::open(&path).err().expect("a newer database must be refused");
        assert!(err.to_string().contains("newer version of Kapelle"), "{err}");
        assert_eq!(std::fs::metadata(&path).unwrap().len(), size);
        assert_eq!(Connection::open(&path).unwrap().query_row("SELECT count(*) FROM threads", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    }
}
