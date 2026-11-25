//! The service's own database: the jobs it runs and the results of calls the laptop hasn't
//! acknowledged yet. Rows hold the protocol's messages as CBOR, so a row written by a newer
//! service that this build can't read is skipped.

use std::fs::{OpenOptions, Permissions};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};

use crate::model::{Id, Ts};
use crate::remote::wire::{self, CallId, Decoded, JobId, JobInfo, JobStatus, Outcome};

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

const DAY_MS: i64 = 86_400_000;

/// A call the service has seen: the job it started, if any, and its result once it has one.
#[derive(Debug, Clone, PartialEq)]
pub struct CallRecord {
    pub job: Option<JobId>,
    pub result: Option<Outcome>,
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

/// A job's body, pid and the pid's start time as stored.
type ProcessRow = (Vec<u8>, Option<i64>, Option<i64>);

fn pid_of(pid: Option<i64>, start: Option<i64>) -> Option<(i32, u64)> {
    Some((i32::try_from(pid?).ok()?, u64::try_from(start?).ok()?))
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

    /// Adds a job or replaces what is known of it, with its process if it has one.
    pub fn put_job(&self, job: &JobInfo, pid: Option<(i32, u64)>) -> rusqlite::Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO jobs (id, body, pid, pid_start, ended_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![job.id.to_string(), wire::encode(job), pid.map(|(pid, _)| pid), pid.map(|(_, start)| start as i64), ended_at(&job.status)],
        )?;
        Ok(())
    }

    pub fn job(&self, id: JobId) -> Option<JobInfo> {
        let body: Option<Vec<u8>> = or_empty("a job", self.db.query_row("SELECT body FROM jobs WHERE id = ?1", [id.to_string()], |row| row.get(0)).optional());
        read_info(&body?)
    }

    /// Every running job, and those that ended at or after `ended_since`; all of them when `None`.
    pub fn jobs(&self, ended_since: Option<Ts>) -> Vec<JobInfo> {
        let rows = || -> rusqlite::Result<Vec<Vec<u8>>> {
            let mut stmt = self.db.prepare("SELECT body FROM jobs WHERE ended_at IS NULL OR ended_at >= ?1 ORDER BY rowid")?;
            stmt.query_map([ended_since.unwrap_or(Ts::MIN)], |row| row.get(0))?.collect()
        };
        or_empty("the jobs", rows()).iter().filter_map(|body| read_info(body)).collect()
    }

    /// The jobs not known to have ended, each with its process.
    pub fn running(&self) -> Vec<(JobInfo, Option<(i32, u64)>)> {
        let rows = || -> rusqlite::Result<Vec<ProcessRow>> {
            let mut stmt = self.db.prepare("SELECT body, pid, pid_start FROM jobs WHERE ended_at IS NULL ORDER BY rowid")?;
            stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?.collect()
        };
        or_empty("the running jobs", rows()).into_iter().filter_map(|(body, pid, start)| Some((read_info(&body)?, pid_of(pid, start)))).collect()
    }

    /// Notes that a call arrived, and the job it started if it started one.
    pub fn record_call(&self, call: CallId, job: Option<JobId>) -> rusqlite::Result<()> {
        self.db.execute("INSERT OR IGNORE INTO calls (id, job) VALUES (?1, ?2)", params![call.to_string(), job.map(|job| job.to_string())])?;
        Ok(())
    }

    pub fn call(&self, call: CallId) -> Option<CallRecord> {
        let row: Option<(Option<String>, Option<Vec<u8>>)> =
            or_empty("a call", self.db.query_row("SELECT job, result FROM calls WHERE id = ?1", [call.to_string()], |row| Ok((row.get(0)?, row.get(1)?))).optional());
        let (job, result) = row?;
        Some(CallRecord { job: job.and_then(|job| job.parse::<Id>().ok()), result: result.and_then(|body| read_outcome(&body)) })
    }

    /// Holds a call's result until the laptop acknowledges it.
    pub fn finish_call(&self, call: CallId, outcome: &Outcome, at: Ts) -> rusqlite::Result<()> {
        self.db.execute(
            "INSERT INTO calls (id, result, finished_at) VALUES (?1, ?2, ?3) ON CONFLICT(id) DO UPDATE SET result = excluded.result, finished_at = excluded.finished_at",
            params![call.to_string(), wire::encode(outcome), at],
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

    /// Lets go of what is old or too big. Results held more than `keep_days` go. So do jobs that ended
    /// more than `keep_days` ago, with their logs in `logs`. Then the logs of finished jobs go, oldest
    /// first, until they take at most `max_bytes`; those jobs stay listed. A running job's log stays.
    pub fn sweep(&self, now: Ts, logs: &Path, keep_days: u32, max_bytes: u64) -> rusqlite::Result<()> {
        let cutoff = now.saturating_sub(i64::from(keep_days) * DAY_MS);
        self.db.execute("DELETE FROM calls WHERE finished_at IS NOT NULL AND finished_at < ?1", [cutoff])?;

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
    use crate::remote::wire::Reply;

    fn id(n: u8) -> Id {
        Id(uuid::Uuid::from_bytes([n; 16]))
    }

    fn job(n: u8, status: JobStatus) -> JobInfo {
        JobInfo { id: id(n), dir: "/work".into(), command: "make".into(), label: "build".into(), thread: None, started_at: 1000, status, output_bytes: 5 }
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
        store.put_job(&running, Some((42, 777))).unwrap();
        store.put_job(&old, None).unwrap();
        store.put_job(&recent, None).unwrap();
        assert_eq!(store.job(id(1)), Some(running.clone()));
        assert_eq!(store.job(id(9)), None);
        assert_eq!(store.jobs(None), vec![running.clone(), old.clone(), recent.clone()]);
        assert_eq!(store.jobs(Some(5000)), vec![running.clone(), recent.clone()]);
        assert_eq!(store.running(), vec![(running.clone(), Some((42, 777)))]);

        let finished = job(1, exited(9500));
        store.put_job(&finished, None).unwrap();
        assert_eq!(store.job(id(1)), Some(finished));
        assert!(store.running().is_empty());
    }

    #[test]
    fn calls_hold_results_until_acked() {
        let dir = tempfile::tempdir().unwrap();
        let store = open(&dir);
        store.record_call(id(1), Some(id(7))).unwrap();
        assert_eq!(store.call(id(1)), Some(CallRecord { job: Some(id(7)), result: None }));
        assert!(store.unacked_results().is_empty());
        store.finish_call(id(1), &Outcome::Done(Reply::JobStarted { job: id(7) }), 100).unwrap();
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
        assert_eq!(store.jobs(None).len(), 1);
        assert_eq!(store.running().len(), 1);
        assert_eq!(store.job(id(1)), None);
        assert!(store.unacked_results().is_empty());
        assert_eq!(store.call(id(2)), Some(CallRecord { job: None, result: None }));
    }

    #[test]
    fn sweep_by_age() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("jobs");
        std::fs::create_dir(&logs).unwrap();
        let store = open(&dir);
        let now = 100 * DAY_MS;
        store.finish_call(id(1), &Outcome::Expired, now - 8 * DAY_MS).unwrap();
        store.finish_call(id(2), &Outcome::Expired, now - 6 * DAY_MS).unwrap();
        store.put_job(&job(3, exited(now - 8 * DAY_MS)), None).unwrap();
        store.put_job(&job(4, exited(now - 6 * DAY_MS)), None).unwrap();
        for n in [3, 4] {
            std::fs::write(logs.join(format!("{}.log", id(n))), b"output").unwrap();
        }
        store.sweep(now, &logs, 7, u64::MAX).unwrap();
        assert_eq!(store.unacked_results().into_iter().map(|(call, _)| call).collect::<Vec<_>>(), vec![id(2)]);
        assert_eq!(store.job(id(3)), None);
        assert!(store.job(id(4)).is_some());
        assert!(!logs.join(format!("{}.log", id(3))).exists());
        assert!(logs.join(format!("{}.log", id(4))).exists());
    }

    #[test]
    fn sweep_by_size() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("jobs");
        std::fs::create_dir(&logs).unwrap();
        let store = open(&dir);
        let now = 100 * DAY_MS;
        store.put_job(&job(1, JobStatus::Running), Some((1, 1))).unwrap();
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
        assert_eq!(store.jobs(None).len(), 4, "the rows stay");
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
