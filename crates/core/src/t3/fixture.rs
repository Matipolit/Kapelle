//! A T3 Code home for tests: its database with only the tables and columns
//! the import reads, filled a row at a time. Not part of Kapelle itself.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, params};
use serde_json::{Value, json};

use super::REQUIRED;

pub struct T3Home {
    pub dir: PathBuf,
    db: Connection,
}

impl T3Home {
    /// Makes `<dir>/userdata/statev2.sqlite` with the tables `REQUIRED` lists.
    pub fn new(dir: &Path) -> T3Home {
        let userdata = dir.join("userdata");
        std::fs::create_dir_all(&userdata).unwrap();
        let db = Connection::open(userdata.join("statev2.sqlite")).unwrap();
        db.execute_batch(&schema(&[])).unwrap();
        T3Home { dir: dir.to_path_buf(), db }
    }

    pub fn project(&self, id: &str, title: &str, root: &Path) {
        self.db
            .execute(
                "INSERT INTO projection_projects (project_id, title, workspace_root, deleted_at) VALUES (?1, ?2, ?3, NULL)",
                params![id, title, root.to_string_lossy()],
            )
            .unwrap();
    }

    /// A thread whose columns are taken from its payload, as T3 keeps them:
    /// `title`, `createdAt`, `updatedAt` (`createdAt` if missing),
    /// `deletedAt`, `activeProviderThreadId`, and `modelSelection.instanceId`
    /// as the provider (`claudeAgent` if missing).
    pub fn thread(&self, id: &str, project_id: &str, payload: Value) {
        let text = |key: &str| payload.get(key).and_then(Value::as_str).map(str::to_string);
        let created_at = text("createdAt").unwrap_or_default();
        let provider = payload.pointer("/modelSelection/instanceId").and_then(Value::as_str).unwrap_or("claudeAgent");
        self.db
            .execute(
                "INSERT INTO orchestration_v2_projection_threads (thread_id, project_id, title, default_provider, active_provider_thread_id, created_at, updated_at, deleted_at, payload_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    id,
                    project_id,
                    text("title").unwrap_or_default(),
                    provider,
                    text("activeProviderThreadId"),
                    created_at,
                    text("updatedAt").unwrap_or_else(|| created_at.clone()),
                    text("deletedAt"),
                    payload.to_string()
                ],
            )
            .unwrap();
    }

    /// A provider thread whose agent's session is `native_id`.
    pub fn provider_thread(&self, id: &str, thread_id: &str, native_id: &str) {
        let payload = json!({ "id": id, "appThreadId": thread_id, "nativeThreadRef": { "driver": "claudeAgent", "nativeId": native_id, "strength": "strong" } });
        self.db
            .execute(
                "INSERT INTO orchestration_v2_projection_provider_threads (provider_thread_id, thread_id, payload_json) VALUES (?1, ?2, ?3)",
                params![id, thread_id, payload.to_string()],
            )
            .unwrap();
    }

    /// An item; its `type` and `status` columns are the payload's.
    pub fn item(&self, thread_id: &str, ordinal: i64, run_id: Option<&str>, payload: Value) {
        let text = |key: &str| payload.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
        self.db
            .execute(
                "INSERT INTO orchestration_v2_projection_turn_items (thread_id, run_id, ordinal, type, status, payload_json) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![thread_id, run_id, ordinal, text("type"), text("status"), payload.to_string()],
            )
            .unwrap();
    }

    pub fn run(&self, run_id: &str, thread_id: &str, status: &str) {
        self.db
            .execute("INSERT INTO orchestration_v2_projection_runs (run_id, thread_id, status) VALUES (?1, ?2, ?3)", params![run_id, thread_id, status])
            .unwrap();
    }

    /// Writes a file into `userdata/attachments/` and gives its path.
    pub fn attachment(&self, file_name: &str, bytes: &[u8]) -> PathBuf {
        let dir = self.dir.join("userdata").join("attachments");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(file_name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    /// Sets how many items T3 counts for a thread.
    pub fn count(&self, thread_id: &str, n: u64) {
        self.db
            .execute(
                "INSERT OR REPLACE INTO orchestration_v2_projection_thread_item_counts (thread_id, item_count) VALUES (?1, ?2)",
                params![thread_id, n as i64],
            )
            .unwrap();
    }
}

/// The `CREATE TABLE`s for `REQUIRED`, leaving out the `table.column`s in
/// `without`.
pub fn schema(without: &[(&str, &str)]) -> String {
    let mut sql = String::new();
    for (table, columns) in REQUIRED {
        let columns: Vec<String> = columns
            .iter()
            .filter(|column| !without.contains(&(*table, **column)))
            .map(|column| {
                let kind = if matches!(*column, "ordinal" | "item_count") { "INTEGER" } else { "TEXT" };
                let key = if matches!((*table, *column), ("orchestration_v2_projection_thread_item_counts", "thread_id")) { " PRIMARY KEY" } else { "" };
                format!("{column} {kind}{key}")
            })
            .collect();
        sql.push_str(&format!("CREATE TABLE {table} ({});\n", columns.join(", ")));
    }
    sql
}
