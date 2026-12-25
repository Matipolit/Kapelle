//! The jobs paired computers started on this one, for their rows in Settings → Computers. A switch
//! turned off, or a computer removed, ends its connections and not its jobs, as a lost connection
//! doesn't: so that they aren't invisible, its row says how many run, with what stops them, and is
//! kept for that alone after the computer is removed, until they end.
//!
//! The machine service runs the jobs, and notes who started each (`JobInfo::by`, the id the other
//! computer goes by). Its database is only read here. It is read as the page opens, as a
//! computer's connection goes, when the service says that it started a job (`Paths::jobs_started`),
//! and when one of the jobs known ends: each one's process is watched, and nothing is looked at on
//! a clock.

use std::collections::{HashMap, HashSet};

use super::{Internal, Service};
use crate::access::Key;
use crate::config::Departed;
use crate::machine::OWN_MACHINE;
use crate::machine::job::JobId;
use crate::machine::server::jobs::{each_started, running_jobs};
use crate::machine::wire::Request;
use crate::model::Id;

#[derive(Default)]
pub(super) struct JobsHere {
    /// The jobs running, by who started them.
    by: HashMap<Id, Vec<JobId>>,
    /// Those whose end will be told (`Internal::JobHereEnded`).
    watched: HashSet<JobId>,
    /// The jobs that start are told of (`Internal::JobHereStarted`).
    starts_watched: bool,
}

impl Service {
    /// Has the jobs that start here told of from now on, once a computer is paired that may start some.
    pub(super) fn watch_jobs_here(&mut self) {
        if self.jobs_here.starts_watched || !self.config.remote_access.devices.iter().any(|device| device.id.is_some()) {
            return;
        }
        self.jobs_here.starts_watched = true;
        let (file, internal) = (self.paths.jobs_started(), self.internal.clone());
        crate::task::spawn(async move {
            if let Err(err) = each_started(&file, || internal.send(Internal::JobHereStarted).is_ok()).await {
                log::warn!("the jobs paired computers start here are counted only as the page opens: {}: {err}", file.display());
            }
        });
    }

    /// Reads which jobs run here for paired computers, and tells the windows if that changed.
    pub(super) fn read_jobs_here(&mut self) {
        self.watch_jobs_here();
        let access = &self.config.remote_access;
        let known: HashSet<Id> = access.devices.iter().filter_map(|device| device.id).chain(access.departed.iter().map(|gone| gone.id)).collect();
        if known.is_empty() {
            return;
        }
        // What is known stays: a computer that left is forgotten only once its jobs are known to be over.
        let Some(running) = running_jobs(&self.paths.remote_database()) else { return };
        let mut by: HashMap<Id, Vec<JobId>> = HashMap::new();
        for job in running {
            let Some(who) = job.by.filter(|who| known.contains(who)) else { continue };
            by.entry(who).or_default().push(job.id);
            if self.jobs_here.watched.insert(job.id) {
                let (internal, id) = (self.internal.clone(), job.id);
                crate::task::spawn(async move {
                    job.ended().await;
                    let _ = internal.send(Internal::JobHereEnded { job: id });
                });
            }
        }
        let changed = by != self.jobs_here.by;
        self.jobs_here.by = by;
        // A computer that was removed is listed for its jobs alone.
        let before = self.config.remote_access.departed.len();
        self.config.remote_access.departed.retain(|gone| self.jobs_here.by.contains_key(&gone.id));
        let left = self.config.remote_access.departed.len() != before;
        if left {
            self.save_config();
        }
        if changed || left {
            self.emit_remote_access();
        }
    }

    pub(super) fn job_here_ended(&mut self, job: JobId) {
        self.jobs_here.watched.remove(&job);
        // Its process is gone, whether or not the machine service has written that down yet.
        self.read_jobs_here();
    }

    /// How many jobs the computer that goes by `id` has running here.
    pub(super) fn jobs_here_of(&self, id: Option<Id>) -> u32 {
        id.and_then(|id| self.jobs_here.by.get(&id)).map_or(0, |jobs| jobs.len() as u32)
    }

    /// The paired computer with `key` is being removed: its jobs that run here stay listed.
    pub(super) fn departs(&mut self, key: Key) {
        self.read_jobs_here();
        let access = &mut self.config.remote_access;
        let Some(device) = access.devices.iter().find(|device| device.key == key) else { return };
        if let Some(id) = device.id.filter(|id| self.jobs_here.by.contains_key(id)) {
            access.departed.retain(|gone| gone.key != key);
            access.departed.push(Departed { name: device.name.clone(), key, id });
        }
    }

    /// Stops the jobs the computer with `key` started here.
    pub(super) fn stop_jobs_of(&mut self, key: &str) {
        let Ok(key) = key.parse::<Key>() else { return };
        self.read_jobs_here();
        let access = &self.config.remote_access;
        let device = access.devices.iter().find(|device| device.key == key).and_then(|device| device.id);
        let id = device.or_else(|| access.departed.iter().find(|gone| gone.key == key).map(|gone| gone.id));
        let Some(jobs) = id.and_then(|id| self.jobs_here.by.get(&id)).cloned() else { return };
        let link = match self.link_named(OWN_MACHINE) {
            Ok(link) => link,
            Err(message) => return self.emit(crate::protocol::Event::Problem { message }),
        };
        for job in jobs {
            let (_, stopped) = link.call(Request::StopJob { job });
            // Its end is what is waited for; the answer only says that it was asked.
            crate::task::spawn(async move {
                let _ = stopped.await;
            });
        }
    }
}
