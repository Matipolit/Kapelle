//! A call from the laptop, from its arrival to its result being acknowledged: run at most once,
//! cancelled, asked for again after a reconnect, and its result delivered and kept until acked.

use super::*;

impl Server {
    pub(super) fn call(&mut self, laptop: Id, call: CallId, request: Request) {
        self.owners.insert(call, laptop);
        // Still being answered: the result goes to this laptop when it is there.
        if self.pending.contains(&call) {
            return;
        }
        if let Some(record) = self.store.call(call) {
            return self.call_again(call, record, Some(&request));
        }
        let outcome = match request {
            Request::Ping => Outcome::Done(Reply::Pong),
            // At once, with the GPUs found so far.
            Request::Status => Outcome::Done(Reply::Status(machine_status(&self.config.kapelle, &self.gpus.get().cloned().unwrap_or_default(), self.waypipe, &self.config.screen_support))),
            Request::RunJob { dir, command, label, thread, foreground } => match self.jobs.start(&dir, &command, &label, thread, foreground, Some(call), Some(laptop)) {
                Err(message) => Outcome::Failed { message },
                Ok(info) => {
                    self.running.insert(info.id);
                    if foreground {
                        // Answered when the job ends.
                        self.foreground.insert(info.id, call);
                        return;
                    }
                    Outcome::Done(Reply::JobStarted { job: info.id })
                }
            },
            Request::StopJob { job } => {
                self.jobs.stop(job);
                Outcome::Done(Reply::Stopped)
            }
            Request::ListJobs { ended_since, page } => {
                let (jobs, more) = self.list_jobs(ended_since, page.unwrap_or(0));
                Outcome::Done(Reply::Jobs { jobs, more })
            }
            Request::Tool { session, dir, name, input } => return self.tool(call, session, dir, &name, &input),
            Request::ProjectContext { dir } => {
                let (kapelle, gpus, waypipe, support) = (self.config.kapelle.clone(), self.gpus.clone(), self.waypipe, self.config.screen_support.clone());
                return self.off_task(call, move || {
                    let files = context::instructions(Path::new(&dir));
                    // The agent's prompt says which GPUs there are: it waits for them to be found
                    // (seconds at most, once per service), on this thread, not the service's task.
                    (Outcome::Done(Reply::ProjectContext { files, status: machine_status(&kapelle, gpus.wait(), waypipe, &support) }), None)
                });
            }
            Request::ListDir { path } => {
                let home = self.config.home.clone();
                return self.off_task(call, move || match context::list_dir(&path, home.as_deref()) {
                    Ok((path, folders)) => (Outcome::Done(Reply::Dir { path, folders }), None),
                    Err(message) => (Outcome::Failed { message }, None),
                });
            }
            Request::ListFiles { dir } => {
                return self.off_task(call, move || match crate::listing::list(Path::new(&dir)) {
                    Ok(listed) => (Outcome::Done(Reply::Files { paths: listed.paths, more: listed.more }), None),
                    Err(err) => (Outcome::Failed { message: format!("{dir} can't be read: {err}") }, None),
                });
            }
            Request::ReadFile { path, max } => {
                let home = self.config.home.clone();
                return self.off_task(call, move || match context::read_file(&path, max, home.as_deref()) {
                    Ok((path, kind, size, bytes)) => (Outcome::Done(Reply::File { path, kind, size, bytes: bytes.into() }), None),
                    Err(message) => (Outcome::Failed { message }, None),
                });
            }
            Request::PutSecret { thread, value } => self.put_secret(thread, value),
            Request::PutFile { thread, name, data } => {
                let dir = self.config.paths.attached_dir().join(thread.to_string());
                return self.off_task(call, move || match crate::attachments::attached::write_over(&dir, &name, &data) {
                    Ok(path) => (Outcome::Done(Reply::FilePath(path.to_string_lossy().into_owned())), None),
                    Err(message) => (Outcome::Failed { message }, None),
                });
            }
            Request::ReadSecret { thread, path } => {
                // Only one put here for that thread.
                let known = self.secret_files.get(&thread).and_then(|paths| paths.iter().find(|known| known.as_os_str() == path.as_str()));
                match known.map(std::fs::read_to_string) {
                    Some(Ok(value)) => Outcome::Done(Reply::Secret(Secret(value))),
                    Some(Err(err)) => Outcome::Failed { message: format!("Couldn't read the secret on the PC: {err}") },
                    None => Outcome::Failed { message: "The PC no longer has this secret.".into() },
                }
            }
            Request::DropFiles { thread } => {
                let (dir, database) = (self.config.paths.attached_dir().join(thread.to_string()), self.config.paths.database());
                return self.off_task(call, move || (drop_files(&dir, &database, thread), None));
            }
            Request::DropSecrets { thread } => {
                if let Some(paths) = self.secret_files.remove(&thread) {
                    secrets::remove(&paths);
                }
                // The thread settled or is gone: so is its tool session, whose id is the thread's.
                self.records.forget_session(thread);
                Outcome::Done(Reply::Done)
            }
            Request::ReadOutput { job, from, max } => match self.jobs.read(job, from, max) {
                Ok((bytes, ended, size)) => Outcome::Done(Reply::Output { from, bytes: bytes.into(), ended, size: Some(size) }),
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    Outcome::Failed { message: "The PC no longer has this job's output (finished jobs' output is kept 7 days, and 1 GB of it at most).".into() }
                }
                Err(err) => Outcome::Failed { message: format!("Couldn't read the job's output on the PC: {err}") },
            },
        };
        self.deliver(call, outcome);
    }

    /// Writes a secret put here for `thread`'s agent to a private file, which is kept until the
    /// thread's are dropped or the service ends; the value is dropped once written. The file's path.
    pub(super) fn put_secret(&mut self, thread: Id, value: Secret) -> Outcome {
        let Some(dir) = &self.config.secrets else { return Outcome::Failed { message: NO_RUNTIME_DIR.into() } };
        let written = secrets::write(dir, &value);
        drop(value);
        match written {
            Ok(path) => {
                let answer = path.to_string_lossy().into_owned();
                self.secret_files.entry(thread).or_default().push(path);
                Outcome::Done(Reply::SecretPath(answer))
            }
            Err(err) => {
                log::warn!("remote: couldn't write a secret in {}: {err}", dir.display());
                Outcome::Failed { message: format!("Kapelle couldn't write the secret to a file on this PC: {err}") }
            }
        }
    }

    /// Stops a foreground call's job; background jobs are stopped by StopJob alone. A call not seen
    /// yet is remembered, and answered `Cancelled.` when it comes, without running.
    pub(super) fn cancel(&mut self, call: CallId) {
        // Its answer says how far it got.
        if let Some(stop) = self.inputs.get(&call) {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            return;
        }
        // A foreground call waiting here is stopped whatever the store says, or can't say.
        let waiting = self.foreground.iter().find(|(_, waiting)| **waiting == call).map(|(job, _)| *job);
        let waiting = waiting.or_else(|| self.bash.iter().find(|(_, waiting)| waiting.call == call).map(|(job, _)| *job));
        let job = match (waiting, self.store.call(call)) {
            (Some(job), _) => Some(job),
            // Answered already, a background job's start among them.
            (None, Some(CallRecord { result: Some(_), .. } | CallRecord { expired: true, .. })) => return,
            (None, Some(record)) => record.job,
            (None, None) => None,
        };
        if let Err(err) = self.store.cancel(call, self.config.clock.now()) {
            log::error!("remote: couldn't note that call {call} was cancelled: {err}");
        }
        // A job without its call's result is a foreground one.
        if let Some(job) = job.filter(|job| self.running.contains(job)) {
            self.jobs.stop(job);
        }
    }

    /// A call this service has seen before is never run again. `request` is the call as sent again,
    /// if this build knows it: a Bash call is answered as one.
    pub(super) fn call_again(&mut self, call: CallId, record: CallRecord, request: Option<&Request>) {
        let bash = match request {
            Some(Request::Tool { session, name, input, .. }) if name == "Bash" => Some((*session, bash::timeout_of(input))),
            _ => None,
        };
        match record {
            CallRecord { result: Some(outcome), .. } => self.send_result(call, outcome),
            // Its result has gone; its id is kept longer, so it isn't run again.
            CallRecord { expired: true, .. } => self.send_result(call, Outcome::Expired),
            // A foreground call whose job still runs, from before a restart: answered when it ends.
            CallRecord { job: Some(job), result: None, .. } if self.running.contains(&job) => match bash {
                Some((session, timeout)) => self.wait_for_bash(call, session, job, timeout),
                None => {
                    self.foreground.insert(job, call);
                }
            },
            CallRecord { job: Some(job), result: None, .. } => match self.store.job(job) {
                Some(info) if !matches!(info.status, JobStatus::Running | JobStatus::Lost { .. }) => match bash {
                    Some((session, _)) => self.answer_bash(call, session, info),
                    None => self.answer_finished(call, info),
                },
                _ => self.deliver(call, Outcome::Failed { message: STOPPED_WHILE_RUNNING.into() }),
            },
            CallRecord { job: None, cancelled: true, .. } => self.deliver(call, Outcome::Failed { message: CANCELLED.into() }),
            CallRecord { job: None, .. } => self.deliver(call, Outcome::Failed { message: STOPPED_WHILE_RUNNING.into() }),
        }
    }

    /// Holds a call's result until it is acknowledged, and sends it to its laptop if connected. One
    /// too large for a frame is a failure instead, or it would end the connection each time it is sent.
    pub(super) fn deliver(&mut self, call: CallId, outcome: Outcome) {
        // A secret's value isn't written down: this once, or not at all.
        if matches!(outcome, Outcome::Done(Reply::Secret(_))) {
            return self.send_result(call, outcome);
        }
        // Encoded once: its size decides, and the store keeps these bytes.
        let mut encoded = wire::encode(&outcome);
        let outcome = if encoded.len() + RESULT_OVERHEAD > MAX_FRAME {
            log::warn!("remote: the result of call {call} takes {} bytes, more than a frame holds", encoded.len());
            let failed = Outcome::Failed { message: TOO_LARGE.into() };
            encoded = wire::encode(&failed);
            failed
        } else {
            outcome
        };
        if let Err(err) = self.store.finish_call(call, &encoded, self.config.clock.now()) {
            log::error!("remote: couldn't keep the result of call {call}: {err}");
        }
        self.send_result(call, outcome);
    }

    pub(super) fn send_result(&mut self, call: CallId, outcome: Outcome) {
        let Some(laptop) = self.owners.get(&call) else { return };
        let Some(key) = self.laptops.get(laptop).copied() else { return };
        let ended = self.ended_since(&outcome);
        if let Some(client) = self.clients.get_mut(&key) {
            client.send_result(call, outcome, ended);
        }
    }

    pub(super) fn ack(&mut self, calls: &[CallId]) {
        if let Err(err) = self.store.ack(calls) {
            log::error!("remote: couldn't forget acknowledged results: {err}");
        }
        for call in calls {
            self.owners.remove(call);
            for client in self.clients.values_mut() {
                client.sent.remove(call);
            }
        }
    }

    pub(super) fn job_ended(&mut self, mut info: JobInfo) {
        self.running.remove(&info.id);
        // A Bash call's timeout may have moved it to the background as it ended.
        if let Some(stored) = self.store.job(info.id) {
            info.foreground = stored.foreground;
        }
        if let Some(wait) = self.bash.remove(&info.id) {
            self.answer_bash(wait.call, wait.session, info.clone());
        }
        // A job moved to the background leaves the session's folder alone: the folder it recorded goes.
        if self.moved.remove(&info.id).is_some() {
            let job_cwd_file = self.job_cwd_file(info.id);
            crate::task::spawn_blocking(move || {
                if let Err(err) = std::fs::remove_file(&job_cwd_file) && err.kind() != io::ErrorKind::NotFound {
                    log::warn!("remote: couldn't remove {}: {err}", job_cwd_file.display());
                }
            });
        }
        for wait in self.output_waits.remove(&info.id).unwrap_or_default() {
            self.answer_output(wait.call, wait.session, info.id, Some(info.clone()));
        }
        for client in self.clients.values() {
            let _ = client.out.send(Out::Ended(info.clone()));
        }
        if let Some(call) = self.foreground.remove(&info.id) {
            match info.status {
                JobStatus::Lost { .. } => self.deliver(call, Outcome::Failed { message: STOPPED_WHILE_RUNNING.into() }),
                _ => self.answer_finished(call, info),
            }
        }
        // Jobs end often, one per command; sweeping after each would read every log's size each time.
        if self.sweep_at.is_none() {
            let now = self.config.clock.now();
            self.sweep_at = Some((now.div_euclid(HOUR_MS) + 1) * HOUR_MS);
        }
    }

    /// Answers a foreground call with how its job ended and the end of its output, read off the
    /// service's task.
    pub(super) fn answer_finished(&mut self, call: CallId, job: JobInfo) {
        let log = self.log_of(job.id);
        self.off_task(call, move || {
            let tail = match jobs::read_log(&log, job.output_bytes.saturating_sub(TAIL), TAIL as u32) {
                Ok((bytes, _)) => bytes,
                Err(err) => {
                    log::warn!("remote: no output of job {} to send with its end: {err}", job.id);
                    Vec::new()
                }
            };
            (Outcome::Done(Reply::JobFinished { job, tail: tail.into() }), None)
        });
    }
}

/// Deletes `dir`, the files attached to messages of `thread` elsewhere, unless the Kapelle here,
/// whose database is `database`, has that thread: it was moved here, and they are its own.
fn drop_files(dir: &Path, database: &Path, thread: Id) -> Outcome {
    match crate::store::has_thread(database, thread) {
        Ok(true) => return Outcome::Done(Reply::Done),
        Ok(false) => {}
        Err(err) => return Outcome::Failed { message: format!("Kapelle on this PC couldn't tell whether the thread is here, so its files stay: {err}") },
    }
    match std::fs::remove_dir_all(dir) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Outcome::Failed { message: format!("Couldn't delete {}: {err}", dir.display()) },
        _ => Outcome::Done(Reply::Done),
    }
}
