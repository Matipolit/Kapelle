//! The service's own database: the jobs it runs and the results of calls the laptop hasn't
//! acknowledged yet. Rows hold the protocol's messages as CBOR, so a row written by a newer
//! service that this build can't read is skipped.

use std::fs::{OpenOptions, Permissions};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

use crate::model::{Id, Ts};
use crate::machine::CALL_ID_DAYS;
use crate::machine::wire::{self, CallId, Decoded, Outcome};
use crate::machine::job::{JobId, JobInfo, JobStatus};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS jobs (
    id TEXT PRIMARY KEY,
    body BLOB NOT NULL,
    pid INTEGER,
    pid_start INTEGER,
    ended_at INTEGER
);
CREATE TABLE IF NOT EXISTS calls (
    id TEXT PRIMARY KEY,
    job TEXT,
    result BLOB,
    finished_at INTEGER
);
";

/// What each `user_version` adds to the one before; the database is at the version of the last one
/// it has had. Version 1 is `SCHEMA` itself.
const MIGRATIONS: &[&str] = &[
    // 2: the boot a job's process belongs to; when a call arrived; calls cancelled before they came.
    "ALTER TABLE jobs ADD COLUMN boot_id TEXT;
     ALTER TABLE calls ADD COLUMN recorded_at INTEGER;
     ALTER TABLE calls ADD COLUMN cancelled INTEGER NOT NULL DEFAULT 0;
     UPDATE calls SET recorded_at = CAST(strftime('%s', 'now') AS INTEGER) * 1000;",
];

const DAY_MS: i64 = 86_400_000;
/// The most jobs one `ListJobs` reply holds.
pub const JOBS_PER_PAGE: u32 = 200;

/// A call the service has seen: the job it started, if any, and its result once it has one.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CallRecord {
    pub job: Option<JobId>,
    pub result: Option<Outcome>,
    /// It had a result, kept until it was too old.
    pub expired: bool,
    /// The laptop cancelled it.
    pub cancelled: bool,
}

/// A job's process: its pid, when it started (in clock ticks since boot), and the boot it started
/// in. Together they name one process across pid reuse and reboots.
#[derive(Debug, Clone, PartialEq)]
pub struct Process {
    pub pid: i32,
    pub start: u64,
    /// `None` in a row from before boots were noted.
    pub boot: Option<String>,
}

pub struct JobStore {
    db: Connection,
}

/// When a job ended, if it has.
fn ended_at(status: &JobStatus) -> Option<Ts> {
    match status {
        JobStatus::Running => None,
        JobStatus::Exited { ended_at, .. } | JobStatus::Killed { ended_at, .. } | JobStatus::EndedUnknown { ended_at } => Some(*ended_at),
        JobStatus::Lost { noticed_at } => Some(*noticed_at),
    }
}

fn read_info(body: &[u8]) -> Option<JobInfo> {
    match wire::decode::<JobInfo>(body) {
        Ok(Decoded::Message(job)) => Some(job),
        Ok(Decoded::Skipped) => None,
        Err(err) => {
            log::warn!("remote: skipped a job row that doesn't decode: {err}");
            None
        }
    }
}

fn read_outcome(body: &[u8]) -> Option<Outcome> {
    match wire::decode::<Outcome>(body) {
        Ok(Decoded::Message(outcome)) => Some(outcome),
        Ok(Decoded::Skipped) => None,
        Err(err) => {
            log::warn!("remote: skipped a result row that doesn't decode: {err}");
            None
        }
    }
}

/// A job's body, pid, the pid's start time and its boot as stored.
type ProcessRow = (Vec<u8>, Option<i64>, Option<i64>, Option<String>);

fn process_of(pid: Option<i64>, start: Option<i64>, boot: Option<String>) -> Option<Process> {
    Some(Process { pid: i32::try_from(pid?).ok()?, start: u64::try_from(start?).ok()?, boot })
}

/// A read that fails is logged and reads as nothing.
fn or_empty<T: Default>(what: &str, result: rusqlite::Result<T>) -> T {
    result.unwrap_or_else(|err| {
        log::error!("remote: couldn't read {what}: {err}");
        T::default()
    })
}

impl JobStore {
    /// Opens the database at `path`, making it and its folder if needed. It holds command lines and
    /// the ends of their output, so it and its `-wal` and `-shm` files are readable by their owner alone.
    pub fn open(path: &Path) -> rusqlite::Result<JobStore> {
        let io_error = |err: std::io::Error| rusqlite::Error::ToSqlConversionFailure(Box::new(err));
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(io_error)?;
        }
        // SQLite gives the -wal and -shm files the database file's mode, so it is made first.
        OpenOptions::new().write(true).create(true).truncate(false).mode(0o600).open(path).map_err(io_error)?;
        let db = Connection::open(path)?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.execute_batch(SCHEMA)?;
        migrate(&db)?;
        // Ones made before, by a build that left them readable to others.
        for suffix in ["", "-wal", "-shm"] {
            let mut file = path.as_os_str().to_owned();
            file.push(suffix);
            match std::fs::set_permissions(&file, Permissions::from_mode(0o600)) {
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(io_error(err)),
                _ => {}
            }
        }
        Ok(JobStore { db })
    }

    /// The database at `path` as it is, to be read only; `None`: there is none, or it can't be read.
    pub fn read(path: &Path) -> Option<JobStore> {
        if !path.exists() {
            return None;
        }
        let opened = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX);
        opened.inspect_err(|err| log::warn!("remote: couldn't read {}: {err}", path.display())).ok().map(|db| JobStore { db })
    }

    /// Adds a job or replaces what is known of it, with its process if it has one. A job keeps its
    /// place among the others, the order they started in.
    pub fn put_job(&self, job: &JobInfo, process: Option<&Process>) -> rusqlite::Result<()> {
        self.db.execute(
            "INSERT INTO jobs (id, body, pid, pid_start, boot_id, ended_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET body = excluded.body, pid = excluded.pid, pid_start = excluded.pid_start,
                 boot_id = excluded.boot_id, ended_at = excluded.ended_at",
            params![
                job.id.to_string(),
                wire::encode(job),
                process.map(|p| p.pid),
                process.map(|p| p.start as i64),
                process.and_then(|p| p.boot.as_deref()),
                ended_at(&job.status)
            ],
        )?;
        Ok(())
    }

    /// Notes a job about to start, before it has a process, and the call that starts it, at once:
    /// a call is never without the job it started, nor a job without its call.
    pub fn start_job(&self, job: &JobInfo, call: Option<CallId>) -> rusqlite::Result<()> {
        let tx = self.db.unchecked_transaction()?;
        self.put_job(job, None)?;
        if let Some(call) = call {
            tx.execute("INSERT INTO calls (id, job, recorded_at) VALUES (?1, ?2, ?3)", params![call.to_string(), job.id.to_string(), job.started_at])?;
        }
        tx.commit()
    }

    /// Makes a job a background one.
    pub fn set_background(&self, job: JobId) -> rusqlite::Result<()> {
        let Some(mut info) = self.job(job) else { return Ok(()) };
        info.foreground = false;
        self.db.execute("UPDATE jobs SET body = ?2 WHERE id = ?1", params![job.to_string(), wire::encode(&info)])?;
        Ok(())
    }

    /// Notes a call that starts no job as it arrives, so one sent again after a restart isn't run again.
    pub fn note_call(&self, call: CallId, at: Ts) -> rusqlite::Result<()> {
        self.db.execute("INSERT INTO calls (id, recorded_at) VALUES (?1, ?2) ON CONFLICT(id) DO NOTHING", params![call.to_string(), at])?;
        Ok(())
    }

    /// Forgets a job that never started.
    pub fn forget_job(&self, job: JobId) -> rusqlite::Result<()> {
        self.db.execute("DELETE FROM jobs WHERE id = ?1", [job.to_string()])?;
        Ok(())
    }

    pub fn job(&self, id: JobId) -> Option<JobInfo> {
        let body: Option<Vec<u8>> = or_empty("a job", self.db.query_row("SELECT body FROM jobs WHERE id = ?1", [id.to_string()], |row| row.get(0)).optional());
        read_info(&body?)
    }

    /// A page of the jobs, newest first: every running one, and those that ended at or after
    /// `ended_since` (all of them when `None`); and whether a later page has more.
    pub fn jobs_page(&self, ended_since: Option<Ts>, page: u32) -> (Vec<JobInfo>, bool) {
        let rows = || -> rusqlite::Result<Vec<Vec<u8>>> {
            let mut stmt = self.db.prepare("SELECT body FROM jobs WHERE ended_at IS NULL OR ended_at >= ?1 ORDER BY rowid DESC LIMIT ?2 OFFSET ?3")?;
            // One more than a page, to know whether there are more.
            let limit = i64::from(JOBS_PER_PAGE) + 1;
            stmt.query_map(params![ended_since.unwrap_or(Ts::MIN), limit, i64::from(page) * i64::from(JOBS_PER_PAGE)], |row| row.get(0))?.collect()
        };
        let mut rows = or_empty("the jobs", rows());
        let more = rows.len() > JOBS_PER_PAGE as usize;
        rows.truncate(JOBS_PER_PAGE as usize);
        (rows.iter().filter_map(|body| read_info(body)).collect(), more)
    }

    /// The jobs not known to have ended, each with its process.
    pub fn running(&self) -> Vec<(JobInfo, Option<Process>)> {
        let rows = || -> rusqlite::Result<Vec<ProcessRow>> {
            let mut stmt = self.db.prepare("SELECT body, pid, pid_start, boot_id FROM jobs WHERE ended_at IS NULL ORDER BY rowid")?;
            stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?.collect()
        };
        or_empty("the running jobs", rows()).into_iter().filter_map(|(body, pid, start, boot)| Some((read_info(&body)?, process_of(pid, start, boot)))).collect()
    }

    pub fn call(&self, call: CallId) -> Option<CallRecord> {
        type Row = (Option<String>, Option<Vec<u8>>, Option<Ts>, bool);
        let row: Option<Row> = or_empty(
            "a call",
            self.db
                .query_row("SELECT job, result, finished_at, cancelled FROM calls WHERE id = ?1", [call.to_string()], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))
                .optional(),
        );
        let (job, result, finished_at, cancelled) = row?;
        let expired = finished_at.is_some() && result.is_none();
        Some(CallRecord { job: job.and_then(|job| job.parse::<Id>().ok()), result: result.and_then(|body| read_outcome(&body)), expired, cancelled })
    }

    /// Notes that the laptop cancelled a call, which may not have arrived yet.
    pub fn cancel(&self, call: CallId, at: Ts) -> rusqlite::Result<()> {
        self.db.execute(
            "INSERT INTO calls (id, cancelled, recorded_at) VALUES (?1, 1, ?2) ON CONFLICT(id) DO UPDATE SET cancelled = 1",
            params![call.to_string(), at],
        )?;
        Ok(())
    }

    /// Holds a call's result until the laptop acknowledges it: `result` is its outcome as
    /// `wire::encode` gives it, which the caller has already, to tell whether it fits a frame.
    pub fn finish_call(&self, call: CallId, result: &[u8], at: Ts) -> rusqlite::Result<()> {
        self.db.execute(
            "INSERT INTO calls (id, result, finished_at, recorded_at) VALUES (?1, ?2, ?3, ?3)
             ON CONFLICT(id) DO UPDATE SET result = excluded.result, finished_at = excluded.finished_at",
            params![call.to_string(), result, at],
        )?;
        Ok(())
    }

    /// Forgets calls whose results the laptop has.
    pub fn ack(&self, calls: &[CallId]) -> rusqlite::Result<()> {
        let mut stmt = self.db.prepare("DELETE FROM calls WHERE id = ?1")?;
        for call in calls {
            stmt.execute([call.to_string()])?;
        }
        Ok(())
    }

    /// The results held for calls the laptop hasn't acknowledged, oldest first.
    pub fn unacked_results(&self) -> Vec<(CallId, Outcome)> {
        let rows = || -> rusqlite::Result<Vec<(String, Vec<u8>)>> {
            let mut stmt = self.db.prepare("SELECT id, result FROM calls WHERE result IS NOT NULL ORDER BY finished_at, rowid")?;
            stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?.collect()
        };
        or_empty("the held results", rows()).into_iter().filter_map(|(id, body)| Some((id.parse::<Id>().ok()?, read_outcome(&body)?))).collect()
    }

    /// Lets go of what is old or too big. Results held more than `keep_days` go, but their calls are
    /// remembered `CALL_ID_DAYS` (as are calls that never got a result, unless their job still runs),
    /// so one sent again is answered `Expired` rather than run again. Jobs that ended more than
    /// `keep_days` ago go, with their logs in `logs`. Then the logs of finished jobs go, oldest first,
    /// until they take at most `max_bytes`; those jobs stay listed. A running job's log stays.
    pub fn sweep(&self, now: Ts, logs: &Path, keep_days: u32, max_bytes: u64) -> rusqlite::Result<()> {
        let cutoff = now.saturating_sub(i64::from(keep_days) * DAY_MS);
        let ids_cutoff = now.saturating_sub(i64::from(keep_days.max(CALL_ID_DAYS)) * DAY_MS);
        self.db.execute("UPDATE calls SET result = NULL WHERE result IS NOT NULL AND finished_at < ?1", [cutoff])?;
        self.db.execute("DELETE FROM calls WHERE finished_at IS NOT NULL AND finished_at < ?1", [ids_cutoff])?;
        self.db.execute(
            "DELETE FROM calls WHERE finished_at IS NULL AND recorded_at < ?1
                 AND (job IS NULL OR job NOT IN (SELECT id FROM jobs WHERE ended_at IS NULL))",
            [ids_cutoff],
        )?;

        let old: Vec<String> = {
            let mut stmt = self.db.prepare("SELECT id FROM jobs WHERE ended_at IS NOT NULL AND ended_at < ?1")?;
            stmt.query_map([cutoff], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        for id in &old {
            remove_log(logs, id);
            self.db.execute("DELETE FROM jobs WHERE id = ?1", [id])?;
        }

        let finished: Vec<String> = {
            let mut stmt = self.db.prepare("SELECT id FROM jobs WHERE ended_at IS NOT NULL ORDER BY ended_at, rowid")?;
            stmt.query_map([], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        let sizes: Vec<(&String, u64)> = finished.iter().filter_map(|id| Some((id, std::fs::metadata(log_path(logs, id)).ok()?.len()))).collect();
        let mut total: u64 = sizes.iter().map(|(_, size)| size).sum();
        for (id, size) in sizes {
            if total <= max_bytes {
                break;
            }
            remove_log(logs, id);
            total -= size;
        }
        Ok(())
    }
}

/// Brings the database up to this build's version, one step at a time.
fn migrate(db: &Connection) -> rusqlite::Result<()> {
    let version: i64 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
    // Version 0, a database before versions were noted, has `SCHEMA` as version 1 does.
    let done = usize::try_from(version.max(1) - 1).unwrap_or(usize::MAX);
    for (at, step) in MIGRATIONS.iter().enumerate().skip(done) {
        let tx = db.unchecked_transaction()?;
        tx.execute_batch(step)?;
        tx.pragma_update(None, "user_version", at as i64 + 2)?;
        tx.commit()?;
    }
    Ok(())
}

fn log_path(logs: &Path, id: &str) -> std::path::PathBuf {
    logs.join(format!("{id}.log"))
}

fn remove_log(logs: &Path, id: &str) {
    if let Err(err) = std::fs::remove_file(log_path(logs, id)) && err.kind() != std::io::ErrorKind::NotFound {
        log::warn!("remote: couldn't remove the log of job {id}: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::wire::Reply;

    fn id(n: u8) -> Id {
        Id(uuid::Uuid::from_bytes([n; 16]))
    }

    fn job(n: u8, status: JobStatus) -> JobInfo {
        JobInfo { id: id(n), dir: "/work".into(), command: "make".into(), label: "build".into(), thread: None, started_at: 1000, status, output_bytes: 5, foreground: false, cwd: None, by: None }
    }

    fn exited(at: Ts) -> JobStatus {
        JobStatus::Exited { code: 0, ended_at: at }
    }

    fn open(dir: &tempfile::TempDir) -> JobStore {
        JobStore::open(&dir.path().join("remote.sqlite")).unwrap()
    }

    #[test]
    fn jobs_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let store = open(&dir);
        let running = job(1, JobStatus::Running);
        let old = job(2, exited(2000));
        let recent = job(3, exited(9000));
        let process = Process { pid: 42, start: 777, boot: Some("boot".into()) };
        store.put_job(&running, Some(&process)).unwrap();
        store.put_job(&old, None).unwrap();
        store.put_job(&recent, None).unwrap();
        assert_eq!(store.job(id(1)), Some(running.clone()));
        assert_eq!(store.job(id(9)), None);
        assert_eq!(store.jobs_page(None, 0), (vec![recent.clone(), old.clone(), running.clone()], false));
        assert_eq!(store.jobs_page(Some(5000), 0), (vec![recent.clone(), running.clone()], false));
        assert_eq!(store.running(), vec![(running.clone(), Some(process))]);

        let finished = job(1, exited(9500));
        store.put_job(&finished, None).unwrap();
        assert_eq!(store.job(id(1)), Some(finished));
        assert!(store.running().is_empty());
    }

    #[test]
    fn calls_hold_results_until_acked() {
        let dir = tempfile::tempdir().unwrap();
        let store = open(&dir);
        store.start_job(&job(7, JobStatus::Running), Some(id(1))).unwrap();
        assert_eq!(store.call(id(1)), Some(CallRecord { job: Some(id(7)), ..CallRecord::default() }));
        assert!(store.unacked_results().is_empty());
        store.finish_call(id(1), &wire::encode(&Outcome::Done(Reply::JobStarted { job: id(7) })), 100).unwrap();
        assert_eq!(store.call(id(1)).unwrap().result, Some(Outcome::Done(Reply::JobStarted { job: id(7) })));
        assert_eq!(store.unacked_results(), vec![(id(1), Outcome::Done(Reply::JobStarted { job: id(7) }))]);
        store.ack(&[id(1)]).unwrap();
        assert!(store.unacked_results().is_empty());
        assert_eq!(store.call(id(1)), None);
    }

    #[test]
    fn a_row_this_build_cannot_read_is_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let store = open(&dir);
        store.db.execute("INSERT INTO jobs (id, body, ended_at) VALUES (?1, X'ff', NULL)", [id(1).to_string()]).unwrap();
        store.db.execute("INSERT INTO calls (id, result, finished_at) VALUES (?1, X'ff', 1)", [id(2).to_string()]).unwrap();
        store.put_job(&job(3, JobStatus::Running), None).unwrap();
        assert_eq!(store.jobs_page(None, 0).0.len(), 1);
        assert_eq!(store.running().len(), 1);
        assert_eq!(store.job(id(1)), None);
        assert!(store.unacked_results().is_empty());
        assert_eq!(store.call(id(2)), Some(CallRecord::default()));
    }

    #[test]
    fn sweep_by_age() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("jobs");
        std::fs::create_dir(&logs).unwrap();
        let store = open(&dir);
        let now = 100 * DAY_MS;
        store.finish_call(id(1), &wire::encode(&Outcome::Expired), now - 8 * DAY_MS).unwrap();
        store.finish_call(id(2), &wire::encode(&Outcome::Expired), now - 6 * DAY_MS).unwrap();
        store.put_job(&job(3, exited(now - 8 * DAY_MS)), None).unwrap();
        store.put_job(&job(4, exited(now - 6 * DAY_MS)), None).unwrap();
        for n in [3, 4] {
            std::fs::write(logs.join(format!("{}.log", id(n))), b"output").unwrap();
        }
        store.sweep(now, &logs, 7, u64::MAX).unwrap();
        assert_eq!(store.unacked_results().into_iter().map(|(call, _)| call).collect::<Vec<_>>(), vec![id(2)]);
        assert_eq!(store.call(id(1)), Some(CallRecord { expired: true, ..CallRecord::default() }), "its result has gone, not the call");
        assert_eq!(store.job(id(3)), None);
        assert!(store.job(id(4)).is_some());
        assert!(!logs.join(format!("{}.log", id(3))).exists());
        assert!(logs.join(format!("{}.log", id(4))).exists());
    }

    #[test]
    fn call_ids_go_after_thirty_days() {
        let dir = tempfile::tempdir().unwrap();
        let store = open(&dir);
        let now = 100 * DAY_MS;
        store.finish_call(id(1), &wire::encode(&Outcome::Expired), now - 31 * DAY_MS).unwrap();
        store.finish_call(id(2), &wire::encode(&Outcome::Expired), now - 29 * DAY_MS).unwrap();
        store.sweep(now, dir.path(), 7, u64::MAX).unwrap();
        assert_eq!(store.call(id(1)), None);
        assert_eq!(store.call(id(2)), Some(CallRecord { expired: true, ..CallRecord::default() }));
    }

    #[test]
    fn unfinished_call_rows_swept() {
        let dir = tempfile::tempdir().unwrap();
        let store = open(&dir);
        let now = 100 * DAY_MS;
        let then = now - 31 * DAY_MS;
        // Calls that never got a result, 31 days old: one whose job still runs, one whose job ended
        // while no laptop waited, one cancelled before it came; and a cancel from yesterday.
        store.start_job(&JobInfo { started_at: then, ..job(1, JobStatus::Running) }, Some(id(11))).unwrap();
        store.start_job(&JobInfo { started_at: then, ..job(2, JobStatus::Running) }, Some(id(12))).unwrap();
        store.put_job(&job(2, exited(now - DAY_MS)), None).unwrap();
        store.cancel(id(13), then).unwrap();
        store.cancel(id(14), now - DAY_MS).unwrap();
        store.sweep(now, dir.path(), 7, u64::MAX).unwrap();
        assert!(store.call(id(11)).is_some(), "its job still runs");
        assert_eq!(store.call(id(12)), None);
        assert_eq!(store.call(id(13)), None);
        assert!(store.call(id(14)).is_some());
    }

    #[test]
    fn a_database_from_before_versions_is_brought_up_to_date() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("remote.sqlite");
        {
            let db = Connection::open(&path).unwrap();
            db.execute_batch(SCHEMA).unwrap();
            db.execute("INSERT INTO calls (id, job) VALUES (?1, ?2)", [id(1).to_string(), id(7).to_string()]).unwrap();
            db.execute("INSERT INTO jobs (id, body, pid, pid_start) VALUES (?1, ?2, 42, 777)", params![id(7).to_string(), wire::encode(&job(7, JobStatus::Running))]).unwrap();
        }
        let store = JobStore::open(&path).unwrap();
        assert_eq!(store.call(id(1)), Some(CallRecord { job: Some(id(7)), ..CallRecord::default() }));
        assert_eq!(store.running(), vec![(job(7, JobStatus::Running), Some(Process { pid: 42, start: 777, boot: None }))]);
        let version: i64 = store.db.pragma_query_value(None, "user_version", |row| row.get(0)).unwrap();
        assert_eq!(version, MIGRATIONS.len() as i64 + 1);
        drop(store);
        // Opened again, nothing is added twice.
        JobStore::open(&path).unwrap();
    }

    #[test]
    fn sweep_by_size() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("jobs");
        std::fs::create_dir(&logs).unwrap();
        let store = open(&dir);
        let now = 100 * DAY_MS;
        store.put_job(&job(1, JobStatus::Running), Some(&Process { pid: 1, start: 1, boot: None })).unwrap();
        for (n, ended) in [(2, now - 3000), (3, now - 2000), (4, now - 1000)] {
            store.put_job(&job(n, exited(ended)), None).unwrap();
        }
        for n in 1..=4 {
            std::fs::write(logs.join(format!("{}.log", id(n))), [b'x'; 400]).unwrap();
        }
        store.sweep(now, &logs, 7, 900).unwrap();
        let exists = |n: u8| logs.join(format!("{}.log", id(n))).exists();
        assert!(exists(1), "a running job's log stays");
        assert!(!exists(2), "the oldest finished log goes");
        assert!(exists(3) && exists(4));
        assert_eq!(store.jobs_page(None, 0).0.len(), 4, "the rows stay");
    }

    #[test]
    fn the_database_is_only_its_owners() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("remote.sqlite");
        let mode = |suffix: &str| std::fs::metadata(dir.path().join(format!("remote.sqlite{suffix}"))).unwrap().permissions().mode() & 0o777;
        let store = JobStore::open(&path).unwrap();
        store.put_job(&job(1, JobStatus::Running), None).unwrap();
        for suffix in ["", "-wal", "-shm"] {
            assert_eq!(mode(suffix), 0o600, "remote.sqlite{suffix}");
        }
        drop(store);
        // One made before, readable by others, is made private when opened.
        for suffix in ["", "-wal", "-shm"] {
            let file = dir.path().join(format!("remote.sqlite{suffix}"));
            if file.exists() {
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
            }
        }
        let _store = JobStore::open(&path).unwrap();
        for suffix in ["", "-wal", "-shm"] {
            if dir.path().join(format!("remote.sqlite{suffix}")).exists() {
                assert_eq!(mode(suffix), 0o600, "remote.sqlite{suffix} again");
            }
        }
    }
}
