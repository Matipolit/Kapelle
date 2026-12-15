//! What the window does with a thread's jobs: stops one, and shows its output as it is written.

use super::*;

impl Service {
    /// The window stops `thread`'s job `job`: its end is told in a note, as any job's. A job that
    /// isn't the thread's, or isn't running, is left alone.
    pub(in crate::service) fn stop_job(&mut self, thread: Id, job: JobId) {
        let Some(machine) = self.running_job(thread, job) else {
            log::info!("job {job} isn't running for thread {thread}, so it isn't stopped");
            return;
        };
        match self.link_named(&machine) {
            // Answered `Stopped` at once: its end comes as its machine's word.
            Ok(link) => drop(link.call(Request::StopJob { job })),
            Err(err) => log::warn!("couldn't stop job {job}: {err}"),
        }
    }

    /// The window shows the output of `thread`'s job `job`, or no longer does. Its machine is asked
    /// how long the output is, and it is watched from its last `SHOWN_BYTES` on. Asked again, it
    /// starts over. Only a job running for the open thread is watched.
    pub(in crate::service) fn watch_job(&mut self, thread: Id, job: JobId, watch: bool) {
        if !watch {
            if self.machine_jobs.watched.get(&job).is_some_and(|watched| watched.thread == thread) {
                self.unwatch(job);
            }
            return;
        }
        let Some(machine) = self.running_job(thread, job).filter(|_| self.sink.is_open(thread)) else {
            log::info!("job {job} isn't running for thread {thread}, open, so its output isn't shown");
            return;
        };
        self.unwatch(job);
        let link = match self.link_named(&machine) {
            Ok(link) => link,
            Err(message) => return self.emit(Event::Problem { message }),
        };
        let (call, outcome) = link.call(Request::ReadOutput { job, from: u64::MAX, max: 0 });
        self.ask_until(call, Asked::OutputSize { thread, job }, outcome, self.timings.ask_wait);
        self.machine_jobs.watched.insert(job, Watch { thread, machine, sizing: Some(call), held: Vec::new() });
    }

    /// The machine `thread`'s job `job` runs on, and the job, if it runs.
    pub(in crate::service) fn running_job_info(&self, thread: Id, job: JobId) -> Option<(String, JobInfo)> {
        let running = self.machine_jobs.running.get(&job)?;
        (running.thread == thread && !running.ended).then(|| (running.machine.clone(), running.info.clone()))
    }

    /// The machine `thread`'s job `job` runs on, if it does.
    pub(super) fn running_job(&self, thread: Id, job: JobId) -> Option<String> {
        let running = self.machine_jobs.running.get(&job)?;
        (running.thread == thread && !running.ended).then(|| running.machine.clone())
    }

    /// How long `job`'s output is, asked by `call` to watch it: it is watched from its last
    /// `SHOWN_BYTES`. If it can't be said, it isn't, and the window is told why.
    ///
    /// A PC older than the question doesn't say: what it last listed the job as having written is
    /// the least it is. Knowing nothing, the output isn't shown: all of it would cross.
    pub(in crate::service) fn output_sized(&mut self, job: JobId, call: CallId, outcome: Option<Outcome>) {
        let Some(watch) = self.machine_jobs.watched.get(&job).filter(|watch| watch.sizing == Some(call)) else { return };
        let machine = watch.machine.clone();
        match outcome {
            Some(Outcome::Done(Reply::Output { size, .. })) => {
                let listed = self.machine_jobs.running.get(&job).map(|running| running.info.output_bytes).filter(|written| *written > 0);
                let Some(size) = size.or(listed) else {
                    self.machine_jobs.watched.remove(&job);
                    return self.emit(Event::Problem { message: format!("Update Kapelle on {machine} to see a job's output.") });
                };
                if let Some(watch) = self.machine_jobs.watched.get_mut(&job) {
                    watch.sizing = None;
                }
                match self.link_named(&machine) {
                    Ok(link) => link.watch(job, size.saturating_sub(SHOWN_BYTES)),
                    Err(message) => {
                        self.machine_jobs.watched.remove(&job);
                        self.emit(Event::Problem { message });
                    }
                }
            }
            Some(Outcome::Failed { message }) => {
                self.machine_jobs.watched.remove(&job);
                self.emit(Event::Problem { message });
            }
            other => {
                log::warn!("{machine} didn't say how long job {job}'s output is: {other:?}");
                self.machine_jobs.watched.remove(&job);
            }
        }
    }

    /// More of a watched job's output: the window is shown it.
    pub(in crate::service) fn job_output(&mut self, job: JobId, bytes: Vec<u8>) {
        // Not watched, or watched anew and not from here yet.
        let Some(watch) = self.machine_jobs.watched.get_mut(&job).filter(|watch| watch.sizing.is_none()) else { return };
        let text = decode(&mut watch.held, bytes);
        if !text.is_empty() {
            let thread = watch.thread;
            self.emit(Event::JobOutput { thread, job, text });
        }
    }

    /// `job` ended: all of its output has come, and it is no longer watched.
    pub(super) fn watch_ended(&mut self, job: JobId) {
        let Some(watch) = self.machine_jobs.watched.get(&job) else { return };
        if !watch.held.is_empty() {
            let text = String::from_utf8_lossy(&watch.held).into_owned();
            self.emit(Event::JobOutput { thread: watch.thread, job, text });
        }
        self.unwatch(job);
    }

    /// Another thread is opened, or none: the jobs of threads nobody has open are no longer watched.
    pub(in crate::service) fn thread_shown(&mut self) {
        let open = self.sink.open_threads();
        self.unwatch_jobs(|watch| !open.contains(&watch.thread));
    }

    pub(super) fn unwatch_jobs(&mut self, which: impl Fn(&Watch) -> bool) {
        let jobs: Vec<JobId> = self.machine_jobs.watched.iter().filter(|(_, watch)| which(watch)).map(|(job, _)| *job).collect();
        for job in jobs {
            self.unwatch(job);
        }
    }

    pub(super) fn unwatch(&mut self, job: JobId) {
        let Some(watch) = self.machine_jobs.watched.remove(&job) else { return };
        // One still being sized isn't watched on its link yet.
        if watch.sizing.is_none()
            && let Some(link) = self.link_if_any(&watch.machine)
        {
            link.unwatch(job);
        }
    }
}

/// `bytes`, after what was held back before them, as text: what isn't UTF-8 is replaced, and a
/// character cut off at the end is held back for what comes next.
pub(super) fn decode(held: &mut Vec<u8>, bytes: Vec<u8>) -> String {
    let mut bytes = match std::mem::take(held) {
        before if before.is_empty() => bytes,
        mut before => {
            before.extend(bytes);
            before
        }
    };
    *held = bytes.split_off(bytes.len() - cut_off(&bytes));
    String::from_utf8_lossy(&bytes).into_owned()
}

/// How many bytes at the end of `bytes` begin a character that isn't all there.
pub(super) fn cut_off(bytes: &[u8]) -> usize {
    // A character is at most four bytes, so one cut off starts among the last three.
    let Some(start) = (bytes.len().saturating_sub(3)..bytes.len()).rev().find(|at| bytes[*at] & 0xc0 != 0x80) else { return 0 };
    match std::str::from_utf8(&bytes[start..]) {
        Err(err) if err.valid_up_to() == 0 && err.error_len().is_none() => bytes.len() - start,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_text_even_cut_inside_a_character() {
        let mut held = Vec::new();
        // "é€" cut after the first byte of "€", then the rest.
        assert_eq!(decode(&mut held, vec![b'a', 0xc3, 0xa9, 0xe2]), "aé");
        assert_eq!(held, [0xe2]);
        assert_eq!(decode(&mut held, vec![0x82]), "");
        assert_eq!(decode(&mut held, vec![0xac, b'\n']), "€\n");
        assert!(held.is_empty());
        // What can never be text is replaced, wherever it is.
        assert_eq!(decode(&mut held, vec![0xff, b'b', 0xfe]), "\u{fffd}b\u{fffd}");
        assert!(held.is_empty());
        // Continuations with no start are replaced too.
        assert_eq!(decode(&mut held, vec![b'c', 0x80, 0x80, 0x80]), "c\u{fffd}\u{fffd}\u{fffd}");
        assert!(held.is_empty());
    }
}
