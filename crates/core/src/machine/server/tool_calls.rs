//! The tool calls: the file tools run off the service's task, Bash as a job with its foreground
//! wait, and the job tools.

use super::*;

impl Server {
    pub(super) fn tool(&mut self, call: CallId, session: Id, dir: String, name: &str, input: &str) {
        let done = |out: ToolOutput| Outcome::Done(Reply::Tool(out));
        let input: serde_json::Value = match serde_json::from_str(input) {
            Ok(input) => input,
            Err(err) => return self.deliver(call, done(ToolOutput::error(format!("<tool_use_error>The tool's input isn't JSON: {err}</tool_use_error>")))),
        };
        if name == "Bash" {
            return self.start_bash(call, session, dir, &input);
        }
        if name == "Screenshot" {
            return self.screenshot(call, &dir, &input);
        }
        if name == "ScreenInput" {
            return self.screen_input(call, &dir, &input);
        }
        if let Some(job_call) = bash::job_call(name, &input) {
            return match job_call {
                Ok(job_call) => self.job_tool(call, session, &dir, job_call),
                Err(out) => self.deliver(call, done(out)),
            };
        }
        // Noted before it runs: one sent again after a restart isn't run twice.
        if let Err(err) = self.store.note_call(call, self.config.clock.now()) {
            log::error!("remote: couldn't note call {call}: {err}");
        }
        let (records, name) = (self.records.clone(), name.to_owned());
        self.off_task(call, move || {
            let ctx = ToolContext { session, dir: Path::new(&dir), records: &records };
            // Claude Code's words for a tool it doesn't have.
            let out = run_file_tool(&name, &input, &ctx).unwrap_or_else(|| ToolOutput::error(crate::machine::tools::no_such_tool(&name)));
            (done(out), None)
        });
    }

    /// The file keeping a tool session's shell folder.
    pub(super) fn cwd_file(&self, session: Id) -> std::path::PathBuf {
        self.config.paths.remote_shells().join(format!("{session}.cwd"))
    }

    /// The file a foreground Bash job records its final folder in, for its call to carry over.
    pub(super) fn job_cwd_file(&self, job: JobId) -> std::path::PathBuf {
        self.config.paths.remote_shells().join(format!("{job}.cwd"))
    }

    pub(super) fn log_of(&self, job: JobId) -> std::path::PathBuf {
        self.config.paths.job_logs().join(format!("{job}.log"))
    }

    /// A Bash call is a job: a background one is answered at once, a foreground one when it ends
    /// or at its timeout.
    pub(super) fn start_bash(&mut self, call: CallId, session: Id, dir: String, input: &serde_json::Value) {
        let failed = |message: String| Outcome::Done(Reply::Tool(ToolOutput::error(message)));
        let bash = match bash::parse(input) {
            Ok(bash) => bash,
            Err(out) => return self.deliver(call, Outcome::Done(Reply::Tool(out))),
        };
        let shells = self.config.paths.remote_shells();
        if let Err(err) = ensure_private_dir(&shells) {
            return self.deliver(call, failed(format!("Couldn't keep the shell's folder in {}: {err}", shells.display())));
        }
        let (id, cwd_file) = (Id::new(), self.cwd_file(session));
        let runs = if bash.background {
            bash::wrap_background(&bash.command, &cwd_file, &dir)
        } else {
            bash::wrap(&bash.command, &cwd_file, &self.job_cwd_file(id), &dir)
        };
        let (env, unset) = self.screen(&dir).map(Screen::job_env).unwrap_or_default();
        // Where the session's shell is: Show me starts the command again there. A small file, read
        // as the script will.
        let cwd = std::fs::read_to_string(&cwd_file).ok().and_then(|text| text.lines().next().map(str::to_owned)).filter(|cwd| !cwd.is_empty() && *cwd != dir);
        let script = Script { id, command: &bash.command, runs: &runs, cwd: cwd.as_deref(), env: &env, unset: &unset, by: self.owners.get(&call).copied() };
        let info = match self.jobs.start_script(&dir, script, &bash.label, Some(session), !bash.background, Some(call)) {
            Ok(info) => info,
            Err(message) => return self.deliver(call, failed(message)),
        };
        self.running.insert(info.id);
        if bash.background {
            self.deliver(call, Outcome::Done(Reply::Tool(bash::background_started(&info))));
        } else {
            self.wait_for_bash(call, session, info.id, bash.timeout);
        }
    }

    pub(super) fn wait_for_bash(&mut self, call: CallId, session: Id, job: JobId, timeout: Duration) {
        self.pending.insert(call);
        let deadline = self.after(timeout, Event::BashTimeout { job });
        self.bash.insert(job, BashWait { call, session, timeout, _deadline: deadline });
    }

    /// A foreground Bash call's answer, from its job's log, once the job has ended.
    pub(super) fn answer_bash(&mut self, call: CallId, session: Id, info: JobInfo) {
        let (log, cwd_file, job_cwd_file) = (self.log_of(info.id), self.cwd_file(session), self.job_cwd_file(info.id));
        self.off_task(call, move || (Outcome::Done(Reply::Tool(bash::finished(&info, &log, &cwd_file, &job_cwd_file))), None));
    }

    /// A foreground Bash call still running at its timeout: its job goes on in the background, for
    /// `background_limit` at most, and the call is answered with what it wrote so far.
    pub(super) fn bash_timed_out(&mut self, job: JobId) {
        let Some(wait) = self.bash.remove(&job) else { return };
        self.jobs.to_background(job);
        let limit = self.config.background_limit;
        let deadline = self.after(limit, Event::BackgroundLimit { job });
        self.moved.insert(job, deadline);
        let (log, info) = (self.log_of(job), self.store.job(job));
        self.off_task(wait.call, move || (Outcome::Done(Reply::Tool(bash::moved_to_background(&log, wait.timeout, limit, job, info.as_ref()))), None));
    }

    pub(super) fn job_tool(&mut self, call: CallId, session: Id, dir: &str, job_call: JobCall) {
        let done = |out: ToolOutput| Outcome::Done(Reply::Tool(out));
        let known = |job: Result<JobId, String>| match job {
            Ok(job) => self.store.job(job).ok_or_else(|| bash::no_job(&job.to_string())),
            Err(given) => Err(bash::no_job(&given)),
        };
        match job_call {
            JobCall::Output { job, wait } => {
                let info = match known(job) {
                    Ok(info) => info,
                    Err(out) => return self.deliver(call, done(out)),
                };
                match wait {
                    Some(wait) if self.running.contains(&info.id) => {
                        self.pending.insert(call);
                        let deadline = self.after(wait, Event::OutputTimeout { job: info.id, call });
                        self.output_waits.entry(info.id).or_default().push(OutputWait { call, session, _deadline: deadline });
                    }
                    _ => self.answer_output(call, session, info.id, Some(info)),
                }
            }
            // The answer says how the job stood: the laptop learns that the agent knows of its end.
            JobCall::Stop { job } => {
                let out = match known(job) {
                    Ok(info) if self.running.contains(&info.id) => {
                        self.jobs.stop(info.id);
                        ToolOutput { job_info: Some(Box::new(info.clone())), ..bash::stopped(info.id) }
                    }
                    Ok(info) => ToolOutput { job_info: Some(Box::new(info.clone())), ..bash::already_ended(info.id, &info.status) },
                    Err(out) => out,
                };
                self.deliver(call, done(out));
            }
            JobCall::List => {
                let jobs = self.jobs_in(dir);
                self.deliver(call, done(bash::jobs_list(dir, &jobs)));
            }
        }
    }

    /// A JobOutput answer: the job's output since `session` last read it, and the job as it stands
    /// (`info`; running if it isn't known), which tells the laptop when the agent learns of its end.
    pub(super) fn answer_output(&mut self, call: CallId, session: Id, job: JobId, info: Option<JobInfo>) {
        let from = self.read_to.get(&(session, job)).copied().unwrap_or(0);
        let log = self.log_of(job);
        self.off_task(call, move || {
            let status = info.as_ref().map_or(JobStatus::Running, |info| info.status.clone());
            let (out, to) = bash::job_output(&log, from, &status, job);
            let out = ToolOutput { job_info: info.map(Box::new), ..out };
            (Outcome::Done(Reply::Tool(out)), Some(ReadTo { session, job, to }))
        });
    }

    /// The jobs of the project in `dir`, newest first, `bash::JOBS_LISTED` at most: the background
    /// ones and every running one, a foreground call's among them (another session may be waiting on
    /// it). A foreground call that ended was a call, not a job: its output was its answer.
    pub(super) fn jobs_in(&self, dir: &str) -> Vec<JobInfo> {
        let mut found = Vec::new();
        for page in 0.. {
            let (jobs, more) = self.store.jobs_page(None, page);
            found.extend(jobs.into_iter().filter(|job| job.dir == dir && (!job.foreground || self.running.contains(&job.id))));
            if !more || found.len() >= bash::JOBS_LISTED {
                break;
            }
        }
        found.truncate(bash::JOBS_LISTED);
        found
    }

    pub(super) fn sweep_if_due(&mut self) {
        let now = self.config.clock.now();
        if self.sweep_at.is_none_or(|at| now < at) {
            return;
        }
        self.sweep_at = None;
        if let Err(err) = self.store.sweep(now, &self.config.paths.job_logs(), self.config.keep_days, self.config.max_log_bytes) {
            log::error!("remote: couldn't let go of old jobs and results: {err}");
        }
    }

    /// The jobs, with what running ones have written so far.
    pub(super) fn list_jobs(&self, ended_since: Option<Ts>, page: u32) -> (Vec<JobInfo>, bool) {
        let (mut jobs, more) = self.store.jobs_page(ended_since, page);
        for job in jobs.iter_mut().filter(|job| job.status == JobStatus::Running) {
            job.output_bytes = std::fs::metadata(self.config.paths.job_logs().join(format!("{}.log", job.id))).map_or(0, |meta| meta.len());
        }
        (jobs, more)
    }
}
