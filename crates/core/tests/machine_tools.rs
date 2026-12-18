//! The PC's service running the `kapelle` tools: the file tools off its task, Bash as jobs that keep
//! a working folder, the job tools, a project's instructions and folder listings. Bash is checked
//! against Claude Code 2.1.332's own (`tests/corpus/claude-2.1.332/bash.json`), with the texts the
//! plan's rulings adapt.

use crate::machine_common::{self, local};

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use kapelle_core::config::Paths;
use kapelle_core::model::Id;
use kapelle_core::machine::wire::{Outcome, Reply, Request, ToLaptop, ToPc};
use kapelle_core::machine::job::{JobInfo, JobStatus};
use kapelle_core::machine::output::{Block, ToolOutput};
use machine_common::*;
use serde_json::{Value, json};
use tokio::time::{Instant, sleep, timeout};

const CORPUS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/corpus/claude-2.1.332");

/// A temp folder by its real path, as `pwd -P` prints it.
fn real_dir() -> (PcDir, PathBuf) {
    let tmp = pc_dir();
    let dir = fs::canonicalize(tmp.path()).unwrap();
    (tmp, dir)
}

fn s(path: &Path) -> &str {
    path.to_str().unwrap()
}

fn tool(session: Id, dir: &Path, name: &str, input: Value) -> Request {
    Request::Tool { session, dir: s(dir).to_owned(), name: name.to_owned(), input: input.to_string() }
}

/// Sends a call and waits for its result, setting aside anything else that comes.
async fn ask(r: &mut FramedRead, w: &mut FramedWrite, request: Request) -> Outcome {
    let call = call_id();
    w.send(&ToPc::Call { call, request }).await;
    result_of(r, call).await
}

async fn result_of(r: &mut FramedRead, call: Id) -> Outcome {
    loop {
        match r.next().await.expect("a result before the end") {
            ToLaptop::Result { call: got, outcome } if got == call => return outcome,
            _ => continue,
        }
    }
}

fn output(outcome: Outcome) -> ToolOutput {
    match outcome {
        Outcome::Done(Reply::Tool(out)) => out,
        other => panic!("not a tool's output: {other:?}"),
    }
}

fn text(out: &ToolOutput) -> String {
    out.blocks
        .iter()
        .map(|block| match block {
            Block::Text(text) => text.as_str(),
            Block::Image { .. } => panic!("an image block"),
        })
        .collect()
}

/// Runs a tool and gives its output.
async fn run(r: &mut FramedRead, w: &mut FramedWrite, session: Id, dir: &Path, name: &str, input: Value) -> ToolOutput {
    output(ask(r, w, tool(session, dir, name, input)).await)
}

/// The adapted texts the rulings call for, with `{id}` the job and `{t}` the timeout.
fn background_text(id: Id) -> String {
    format!("Command running in background with ID: {id}. You will be notified when it completes. To check interim output, use JobOutput with that ID.")
}

fn timeout_text(t: &str, id: Id) -> String {
    timeout_text_with_limit(t, "30m", id)
}

fn timeout_text_with_limit(t: &str, limit: &str, id: Id) -> String {
    format!(
        "Command did not complete within its {t} timeout and was moved to the background (ID: {id}). You will be notified when it completes. If it is still running after {limit} in the background, it will be stopped and you will be notified. It is running now: do not start a second copy while it runs. If it is no longer needed, stop it with JobStop. To check interim output, use JobOutput with that ID."
    )
}

/// The next end of `job` the laptop hears of, within 10 s.
async fn ended(r: &mut FramedRead, job: Id) -> kapelle_core::machine::job::JobInfo {
    timeout(Duration::from_secs(10), async {
        loop {
            if let Some(ToLaptop::JobEnded { job: info }) = r.recv().await
                && info.id == job
            {
                return info;
            }
        }
    })
    .await
    .expect("the job's end")
}

/// The persisted-output line naming the job instead of a file on the laptop.
fn kept_in_job(id: Id) -> String {
    format!("Full output kept in job {id}: read it with JobOutput.")
}

fn group_exists(pgid: i32) -> bool {
    // SAFETY: signal 0 only asks whether the group exists.
    unsafe { libc::kill(-pgid, 0) == 0 }
}

/// A process's group, field 5 of `/proc/<pid>/stat`.
fn pgrp_of(pid: i32) -> Option<i32> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat.rsplit_once(')')?.1.split_whitespace().nth(2)?.parse().ok()
}

async fn group_gone_within(pgid: i32, within: Duration) -> bool {
    let started = Instant::now();
    while group_exists(pgid) {
        if started.elapsed() > within {
            return false;
        }
        sleep(Duration::from_millis(20)).await;
    }
    true
}

#[tokio::test]
async fn read_edit_round_trip_through_service() {
    local(async {
        let tmp = pc_dir();
        let (_work, dir) = real_dir();
        let (paths, _service) = start_service(tmp.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let session = Id::new();
        let file = dir.join("notes.txt");

        let out = run(&mut r, &mut w, session, &dir, "Write", json!({"file_path": s(&file), "content": "one\ntwo\n"})).await;
        assert!(!out.is_error, "{out:?}");
        assert!(text(&out).starts_with(&format!("File created successfully at: {}", s(&file))), "{}", text(&out));

        let out = run(&mut r, &mut w, session, &dir, "Read", json!({"file_path": "notes.txt"})).await;
        assert_eq!((text(&out).as_str(), out.is_error), ("1\tone\n2\ttwo\n3\t", false));

        let out = run(&mut r, &mut w, session, &dir, "Edit", json!({"file_path": s(&file), "old_string": "one", "new_string": "ONE", "replace_all": false})).await;
        assert!(!out.is_error, "{out:?}");
        assert!(text(&out).starts_with(&format!("The file {} has been updated successfully.", s(&file))), "{}", text(&out));
        assert_eq!(fs::read_to_string(&file).unwrap(), "ONE\ntwo\n");

        // A tool this service doesn't have is an error, in Claude Code's words, not a failed call.
        let out = run(&mut r, &mut w, session, &dir, "Frobnicate", json!({})).await;
        assert!(out.is_error);
        assert_eq!(text(&out), "<tool_use_error>Error: No such tool available: Frobnicate</tool_use_error>");
    })
    .await;
}

#[tokio::test]
async fn a_settled_threads_reads_are_forgotten() {
    local(async {
        let tmp = pc_dir();
        let (_work, dir) = real_dir();
        let (paths, _service) = start_service(tmp.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let thread = Id::new();
        let file = dir.join("notes.txt");
        fs::write(&file, "one\n").unwrap();
        let out = run(&mut r, &mut w, thread, &dir, "Read", json!({"file_path": s(&file)})).await;
        assert!(!out.is_error, "{out:?}");
        fs::write(&file, "changed outside\n").unwrap();
        let out = run(&mut r, &mut w, thread, &dir, "Write", json!({"file_path": s(&file), "content": "two\n"})).await;
        assert!(out.is_error, "the session read it before it changed: {out:?}");
        assert_eq!(ask(&mut r, &mut w, Request::DropSecrets { thread }).await, Outcome::Done(Reply::Done));
        // The session's records went with the thread: nothing says the file changed since.
        let out = run(&mut r, &mut w, thread, &dir, "Write", json!({"file_path": s(&file), "content": "two\n"})).await;
        assert!(!out.is_error, "{out:?}");
        assert_eq!(fs::read_to_string(&file).unwrap(), "two\n");
    })
    .await;
}

#[tokio::test]
async fn a_tool_call_sent_again_runs_once() {
    local(async {
        let tmp = pc_dir();
        let (_work, dir) = real_dir();
        let (paths, _service) = start_service(tmp.path());
        let laptop = Id::new();
        let session = Id::new();
        for (name, input) in [
            ("Bash", json!({"command": "echo x >> bash.txt; sleep 0.3"})),
            ("Edit", json!({"file_path": "edit.txt", "old_string": "", "new_string": "made\n"})),
        ] {
            let (mut r, mut w) = raw_client(&paths, laptop).await;
            let call = call_id();
            let request = tool(session, &dir, name, input);
            // Sent twice while it runs: run once, answered once.
            w.send(&ToPc::Call { call, request: request.clone() }).await;
            w.send(&ToPc::Call { call, request: request.clone() }).await;
            let first = output(result_of(&mut r, call).await);
            assert!(!first.is_error, "{name}: {first:?}");
            // Sent again on a new connection after its result: the same result, not a second run.
            drop((r, w));
            let (mut r, mut w) = raw_client(&paths, laptop).await;
            w.send(&ToPc::Call { call, request }).await;
            let again = output(result_of(&mut r, call).await);
            assert_eq!(again, first, "{name}");
            w.send(&ToPc::Ack { calls: vec![call] }).await;
        }
        assert_eq!(fs::read_to_string(dir.join("bash.txt")).unwrap(), "x\n");
        assert_eq!(fs::read_to_string(dir.join("edit.txt")).unwrap(), "made\n");
    })
    .await;
}

#[tokio::test]
async fn bash_keeps_cwd_between_calls() {
    local(async {
        let tmp = pc_dir();
        let (_work, dir) = real_dir();
        fs::create_dir_all(dir.join("sub/deeper")).unwrap();
        let (paths, _service) = start_service(tmp.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let (a, b) = (Id::new(), Id::new());
        let mut bash = async |session: Id, command: &str| text(&run(&mut r, &mut w, session, &dir, "Bash", json!({"command": command})).await);

        assert_eq!(bash(a, "cd sub").await, "(Bash completed with no output)");
        assert_eq!(bash(a, "pwd").await, format!("{}/sub", s(&dir)));
        // Each session has its own.
        assert_eq!(bash(b, "pwd").await, s(&dir));
        // A command that fails leaves the folder where it was.
        assert_eq!(bash(a, "cd deeper; false").await, "Exit code 1");
        assert_eq!(bash(a, "pwd").await, format!("{}/sub", s(&dir)));
        // Out of the project, the folder is set back, and the answer says so after the output.
        assert_eq!(bash(a, "cd /; echo moved").await, format!("moved\nShell cwd was reset to {}", s(&dir)));
        assert_eq!(bash(a, "pwd").await, s(&dir));
        // The working folder is kept on disk, per session.
        let kept = paths.data_dir.join("remote-shells").join(format!("{a}.cwd"));
        assert!(!kept.exists() || fs::read_to_string(&kept).unwrap().trim() == s(&dir), "{kept:?}");
        assert_eq!(bash(a, "cd sub/deeper").await, "(Bash completed with no output)");
        assert_eq!(fs::read_to_string(&kept).unwrap().trim(), format!("{}/sub/deeper", s(&dir)));
        // A folder that has gone since: the next call starts in the project's.
        fs::remove_dir(dir.join("sub/deeper")).unwrap();
        assert_eq!(bash(a, "pwd").await, s(&dir));
    })
    .await;
}

#[tokio::test]
async fn a_job_says_the_folder_its_command_started_in() {
    local(async {
        let tmp = pc_dir();
        let (_work, dir) = real_dir();
        fs::create_dir_all(dir.join("sub")).unwrap();
        let (paths, _service) = start_service(tmp.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let (a, b) = (Id::new(), Id::new());
        run(&mut r, &mut w, a, &dir, "Bash", json!({"command": "cd sub"})).await;
        // Where the session's shell had moved to: Show me starts the command again there.
        let moved = run(&mut r, &mut w, a, &dir, "Bash", json!({"command": "true", "run_in_background": true})).await;
        assert_eq!(moved.job_info.and_then(|info| info.cwd), Some(format!("{}/sub", s(&dir))));
        // In the project's folder, it says nothing: that is the job's `dir`.
        let stayed = run(&mut r, &mut w, b, &dir, "Bash", json!({"command": "true", "run_in_background": true})).await;
        assert_eq!(stayed.job_info.map(|info| (info.dir, info.cwd)), Some((s(&dir).to_owned(), None)));
    })
    .await;
}

/// A corpus step's expected text as a pattern: `$DIR` the case's folder, `$ANY` any text within a
/// line (lazily), `$REST` anything to the end, `$JOB` the job the output names.
fn matches(pattern: &str, text: &str) -> bool {
    enum Tok<'a> {
        Lit(&'a str),
        Any,
        Rest,
    }
    let mut toks = Vec::new();
    let mut rest = pattern;
    while let Some(i) = rest.find('$') {
        let (lit, after) = rest.split_at(i);
        if let Some(r) = after.strip_prefix("$ANY") {
            toks.extend([Tok::Lit(lit), Tok::Any]);
            rest = r;
        } else if let Some(r) = after.strip_prefix("$REST") {
            toks.extend([Tok::Lit(lit), Tok::Rest]);
            rest = r;
        } else {
            toks.push(Tok::Lit(&rest[..i + 1]));
            rest = &rest[i + 1..];
        }
    }
    toks.push(Tok::Lit(rest));
    fn go(toks: &[Tok], text: &str) -> bool {
        match toks.split_first() {
            None => text.is_empty(),
            Some((Tok::Lit(l), more)) => text.strip_prefix(l).is_some_and(|t| go(more, t)),
            Some((Tok::Any, more)) => text
                .char_indices()
                .skip(1)
                .map(|(i, _)| i)
                .chain([text.len()])
                .take_while(|&i| !text[..i].contains('\n'))
                .any(|i| go(more, &text[i..])),
            Some((Tok::Rest, more)) => (0..=text.len()).filter(|&i| text.is_char_boundary(i)).any(|i| go(more, &text[i..])),
        }
    }
    go(&toks, text)
}

/// What Kapelle answers where the rulings change Claude Code's text: the background and timeout
/// texts name the job and the job tools; the persisted output names the job instead of a file on
/// the laptop; a bare `sleep` past its timeout moves to the background like any other command.
fn adapted(case: &str, recorded: &str, job: Id) -> String {
    let kept = recorded.replace("Full output saved to: $ANY", &kept_in_job(job));
    match case {
        "bash-background" => background_text(job),
        "bash-sleep-timeout" => timeout_text("1s", job),
        "bash-sleep-inside-timeout" | "bash-slow-timeout" => format!("before\n{}", timeout_text("1s", job)),
        _ => kept,
    }
}

#[tokio::test]
async fn bash_output_matches_corpus() {
    local(async {
        let tmp = pc_dir();
        let (paths, _service) = start_service(tmp.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let cases: Vec<Value> = serde_json::from_str(&fs::read_to_string(format!("{CORPUS}/bash.json")).unwrap()).unwrap();
        let mut left_running = Vec::new();
        for case in &cases {
            let name = case["name"].as_str().unwrap();
            let (_work, dir) = real_dir();
            for (path, content) in case["setup"]["files"].as_object().unwrap() {
                let path = dir.join(path);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, content.as_str().unwrap()).unwrap();
            }
            let session = Id::new();
            for (n, step) in case["steps"].as_array().unwrap().iter().enumerate() {
                let at = format!("{name}, step {n}");
                let input: Value = serde_json::from_str(&step["input"].to_string().replace("$DIR", s(&dir))).unwrap();
                let out = run(&mut r, &mut w, session, &dir, step["tool"].as_str().unwrap(), input.clone()).await;
                let job = out.job.unwrap_or_else(|| panic!("{at}: every Bash call is a job"));
                assert_eq!(out.job_info.as_ref().map(|info| info.id), Some(job), "{at}: the answer says how its job stands");
                let got = text(&out);
                let want = adapted(name, step["output"].as_str().unwrap(), job).replace("$DIR", s(&dir));
                assert!(matches(&want, &got), "{at}:\nwant {want:?}\n got {got:?}");
                // Claude Code killed the bare `sleep` with an error; Kapelle moves it to the background.
                let is_error = step["is_error"].as_bool().unwrap() && name != "bash-sleep-timeout";
                assert_eq!(out.is_error, is_error, "{at}: is_error");
                if got.contains("JobStop") {
                    left_running.push(job);
                }
            }
            for (path, content) in case["after"]["files"].as_object().unwrap() {
                assert_eq!(fs::read_to_string(dir.join(path)).unwrap(), content.as_str().unwrap(), "{name}: {path}");
            }
        }
        assert_eq!(cases.len(), 19);
        for job in left_running {
            let out = run(&mut r, &mut w, Id::new(), Path::new("/"), "JobStop", json!({"job_id": job.to_string()})).await;
            assert!(!out.is_error, "{out:?}");
        }
    })
    .await;
}

/// The one job the service has running, waiting up to 5 s for it.
async fn pid_of_job(paths: &Paths) -> i32 {
    running_pid(paths).await
}

#[tokio::test]
async fn bash_timeout_goes_background_and_stop_kills_group() {
    local(async {
        let tmp = pc_dir();
        let (_work, dir) = real_dir();
        let (paths, _service) = start_service(tmp.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let session = Id::new();
        let started = Instant::now();
        let out = run(&mut r, &mut w, session, &dir, "Bash", json!({"command": "sleep 100 & sleep 100", "timeout": 1000})).await;
        assert!(started.elapsed() < Duration::from_secs(4), "answered at the timeout");
        let job = out.job.expect("its job");
        assert_eq!(text(&out), timeout_text("1s", job));
        assert!(!out.is_error);
        // Still running, both sleeps with it.
        let pgid = pid_of_job(&paths).await;
        sleep(Duration::from_millis(300)).await;
        assert!(group_exists(pgid), "the job keeps running");
        let sleeps = fs::read_dir("/proc")
            .unwrap()
            .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<i32>().ok())
            .filter(|pid| pgrp_of(*pid) == Some(pgid))
            .filter(|pid| fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|comm| comm.trim() == "sleep"))
            .count();
        assert_eq!(sleeps, 2, "both sleeps run in the job's group");

        let out = run(&mut r, &mut w, session, &dir, "JobStop", json!({"job_id": job.to_string()})).await;
        assert_eq!((text(&out).as_str(), out.is_error), (format!("Stopped job {job}.").as_str(), false));
        assert!(group_gone_within(pgid, Duration::from_secs(7)).await, "the whole group is stopped");
        // Its end is a background job's: the laptop makes a note of it.
        let ended = timeout(Duration::from_secs(10), async {
            loop {
                if let Some(ToLaptop::JobEnded { job: info }) = r.recv().await
                    && info.id == job
                {
                    return info;
                }
            }
        })
        .await
        .expect("the job's end");
        assert!(!ended.foreground, "moved to the background");
        assert!(matches!(ended.status, JobStatus::Killed { .. } | JobStatus::Exited { .. }), "{:?}", ended.status);
    })
    .await;
}

#[tokio::test]
async fn bash_background_then_job_output_then_stop() {
    local(async {
        let tmp = pc_dir();
        let (_work, dir) = real_dir();
        let (paths, _service) = start_service(tmp.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let (a, b) = (Id::new(), Id::new());
        let out = run(&mut r, &mut w, a, &dir, "Bash", json!({"command": "echo one; sleep 0.5; echo two; sleep 100", "run_in_background": true, "description": "Count slowly"})).await;
        let job = out.job.expect("its job");
        assert_eq!((text(&out), out.is_error), (background_text(job), false));
        let id = job.to_string();

        // Blocking waits for the end or the deadline, whichever comes first: here the deadline.
        let started = Instant::now();
        let out = run(&mut r, &mut w, a, &dir, "JobOutput", json!({"job_id": id, "block": true, "timeout_ms": 1500})).await;
        assert!(started.elapsed() >= Duration::from_millis(1400), "waited for the deadline");
        assert_eq!(text(&out), "status: running\n\none\ntwo\n");
        // Only what is new since this session's last read.
        let out = run(&mut r, &mut w, a, &dir, "JobOutput", json!({"job_id": id})).await;
        assert_eq!(text(&out), "status: running\n\n(no new output)");
        // Another session reads from the start.
        let out = run(&mut r, &mut w, b, &dir, "JobOutput", json!({"job_id": id})).await;
        assert_eq!(text(&out), "status: running\n\none\ntwo\n");

        // A blocking read answers when the job ends.
        let call = call_id();
        w.send(&ToPc::Call { call, request: tool(a, &dir, "JobOutput", json!({"job_id": id, "block": true})) }).await;
        let out = run(&mut r, &mut w, b, &dir, "JobStop", json!({"job_id": id})).await;
        assert_eq!(text(&out), format!("Stopped job {job}."));
        let out = output(result_of(&mut r, call).await);
        assert_eq!(text(&out), "status: killed\n\n(no new output)");
        let out = run(&mut r, &mut w, a, &dir, "JobStop", json!({"job_id": id})).await;
        assert_eq!(text(&out), format!("Job {job} had already ended: killed."));

        let out = run(&mut r, &mut w, a, &dir, "JobOutput", json!({"job_id": Id::new().to_string()})).await;
        assert!(out.is_error && text(&out).starts_with("No job "), "{out:?}");
    })
    .await;
}

#[tokio::test]
async fn job_output_comes_30000_characters_at_a_time() {
    local(async {
        let tmp = pc_dir();
        let (_work, dir) = real_dir();
        let (paths, _service) = start_service(tmp.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let session = Id::new();
        // 20 000 lines of 6 bytes, then a two-byte character on every line of 'é' rows.
        let out = run(&mut r, &mut w, session, &dir, "Bash", json!({"command": "seq -w 10000 29999; for i in $(seq 1 1000); do echo éééé; done", "run_in_background": true})).await;
        let id = out.job.unwrap().to_string();
        let mut all = String::new();
        let mut answers = 0;
        loop {
            let out = run(&mut r, &mut w, session, &dir, "JobOutput", json!({"job_id": id, "block": true})).await;
            let got = text(&out);
            answers += 1;
            let (header, chunk) = got.split_once("\n\n").unwrap();
            let mut header = header.lines();
            assert_eq!(header.next(), Some("status: exit 0"));
            match header.next() {
                Some(note) => {
                    assert_eq!(chunk.chars().count(), 30_000, "a full answer");
                    let left = note.strip_prefix('(').and_then(|n| n.strip_suffix(" more bytes of output: call JobOutput again to read them.)")).expect(note);
                    assert!(left.parse::<u64>().unwrap() > 0, "{note}");
                    all.push_str(chunk);
                }
                None => {
                    all.push_str(chunk);
                    break;
                }
            }
        }
        let want: String = (10000..30000).map(|n| format!("{n}\n")).chain((0..1000).map(|_| "éééé\n".to_owned())).collect();
        assert_eq!(all, want);
        assert_eq!(answers, want.chars().count().div_ceil(30_000));
    })
    .await;
}

/// The preview of an output of `y` lines: 2 000 characters cut back to the last newline.
fn y_preview() -> String {
    vec!["y"; 1000].join("\n")
}

#[tokio::test]
async fn bash_megabytes_of_output_are_cut() {
    local(async {
        let tmp = pc_dir();
        let (_work, dir) = real_dir();
        let (paths, _service) = start_service(tmp.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let session = Id::new();
        let out = run(&mut r, &mut w, session, &dir, "Bash", json!({"command": "yes | head -c 3000000"})).await;
        let job = out.job.unwrap();
        let want = format!("<persisted-output>\nOutput too large (2.9MB). {}\n\nPreview (first 2KB):\n{}\n...\n</persisted-output>", kept_in_job(job), y_preview());
        assert_eq!((text(&out), out.is_error), (want, false));

        // The same, still running at its timeout: what it wrote so far, cut, then the timeout's text.
        let started = Instant::now();
        let out = run(&mut r, &mut w, session, &dir, "Bash", json!({"command": "yes | head -c 3000000; sleep 100", "timeout": 1000})).await;
        assert!(started.elapsed() < Duration::from_secs(4), "answered at the timeout");
        let job = out.job.unwrap();
        let want = format!(
            "<persisted-output>\nOutput too large (2.9MB). {}\n\nPreview (first 2KB):\n{}\n...\n</persisted-output>\n{}",
            kept_in_job(job),
            y_preview(),
            timeout_text("1s", job)
        );
        assert_eq!((text(&out), out.is_error), (want, false));
        let out = run(&mut r, &mut w, session, &dir, "JobStop", json!({"job_id": job.to_string()})).await;
        assert_eq!(text(&out), format!("Stopped job {job}."));
    })
    .await;
}

/// The processes whose working folder is `dir`.
fn processes_in(dir: &Path) -> Vec<i32> {
    fs::read_dir("/proc")
        .unwrap()
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<i32>().ok())
        .filter(|pid| fs::read_link(format!("/proc/{pid}/cwd")).is_ok_and(|cwd| cwd == dir))
        .collect()
}

#[tokio::test]
async fn bash_answers_when_the_shell_ends_though_a_child_stays() {
    local(async {
        let tmp = pc_dir();
        let (_work, dir) = real_dir();
        let (paths, _service) = start_service(tmp.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let started = Instant::now();
        let out = run(&mut r, &mut w, Id::new(), &dir, "Bash", json!({"command": "sleep 1000 & echo hi"})).await;
        assert!(started.elapsed() < Duration::from_secs(3), "answered when the shell ended");
        assert_eq!((text(&out).as_str(), out.is_error), ("hi", false));
        let left = processes_in(&dir);
        assert_eq!(left.len(), 1, "the sleep stays");
        let pgid = pgrp_of(left[0]).unwrap();
        kill_group(pgid);
        assert!(group_gone_within(pgid, Duration::from_secs(5)).await);
    })
    .await;
}

#[tokio::test]
async fn bash_result_survives_disconnect() {
    local(async {
        let tmp = pc_dir();
        let (_work, dir) = real_dir();
        let (paths, _service) = start_service(tmp.path());
        let laptop = Id::new();
        let (r, mut w) = raw_client(&paths, laptop).await;
        let call = call_id();
        let request = tool(Id::new(), &dir, "Bash", json!({"command": "sleep 2; echo done"}));
        w.send(&ToPc::Call { call, request: request.clone() }).await;
        sleep(Duration::from_millis(300)).await;
        // Cut as a network cuts it: the service's end stays open, unaware, until the laptop's next
        // hello replaces it.
        let cut = (r, w);
        let (mut r, mut w) = raw_client(&paths, laptop).await;
        // The link sends again what it has no result for.
        w.send(&ToPc::Call { call, request }).await;
        let out = output(result_of(&mut r, call).await);
        assert_eq!((text(&out).as_str(), out.is_error), ("done", false));
        // Once.
        let again = timeout(Duration::from_millis(1500), async {
            loop {
                if let Some(ToLaptop::Result { call: got, .. }) = r.recv().await
                    && got == call
                {
                    return;
                }
            }
        })
        .await;
        assert!(again.is_err(), "the result came twice");
        drop(cut);

        // Ended while the laptop was away: held for it, sent on its hello, and once though it is
        // asked again.
        w.send(&ToPc::Ack { calls: vec![call] }).await;
        let call = call_id();
        let request = tool(Id::new(), &dir, "Bash", json!({"command": "sleep 0.5; echo later"}));
        w.send(&ToPc::Call { call, request: request.clone() }).await;
        let cut = (r, w);
        sleep(Duration::from_millis(1500)).await;
        let (mut r, mut w) = raw_client(&paths, laptop).await;
        w.send(&ToPc::Call { call, request }).await;
        let out = output(result_of(&mut r, call).await);
        assert_eq!(text(&out), "later");
        let again = timeout(Duration::from_millis(1000), async {
            loop {
                if let Some(ToLaptop::Result { call: got, .. }) = r.recv().await
                    && got == call
                {
                    return;
                }
            }
        })
        .await;
        assert!(again.is_err(), "the result came twice");
        drop(cut);
    })
    .await;
}

#[tokio::test]
async fn jobs_lists_earlier_sessions() {
    local(async {
        let tmp = pc_dir();
        let (_work, dir) = real_dir();
        let (_other, elsewhere) = real_dir();
        let (paths, _service) = start_service(tmp.path());
        let laptop = Id::new();
        let (mut r, mut w) = raw_client(&paths, laptop).await;
        let earlier = Id::new();
        let nap = run(&mut r, &mut w, earlier, &dir, "Bash", json!({"command": "sleep 100", "run_in_background": true, "description": "A long nap"})).await.job.unwrap();
        let quick = run(&mut r, &mut w, earlier, &dir, "Bash", json!({"command": "echo 'quick one'\necho more", "run_in_background": true})).await.job.unwrap();
        // Foreground calls that ended are calls, not jobs to list; another project's jobs aren't listed.
        run(&mut r, &mut w, earlier, &dir, "Bash", json!({"command": "echo hi"})).await;
        run(&mut r, &mut w, earlier, &elsewhere, "Bash", json!({"command": "sleep 100", "run_in_background": true})).await;
        sleep(Duration::from_millis(300)).await;
        drop((r, w));

        let (mut r, mut w) = raw_client(&paths, laptop).await;
        let out = run(&mut r, &mut w, Id::new(), &dir, "Jobs", json!({})).await;
        let listed = text(&out);
        let lines: Vec<&str> = listed.lines().collect();
        assert_eq!(lines.len(), 2, "{listed}");
        assert!(lines[0].starts_with(&format!("{quick}  exit 0  ")), "newest first: {listed}");
        assert!(lines[0].ends_with("  echo 'quick one': echo 'quick one'"), "{listed}");
        assert!(lines[1].starts_with(&format!("{nap}  running  ")), "{listed}");
        assert!(lines[1].ends_with("  A long nap: sleep 100"), "{listed}");
        // The start, in local time: `YYYY-MM-DD HH:MM:SS`.
        let when = &lines[1][format!("{nap}  running  ").len()..][..19];
        assert!(when.as_bytes().iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b' ',
            13 | 16 => *c == b':',
            _ => c.is_ascii_digit(),
        }), "{when}");

        // A foreground call still running is listed: another session may want it.
        let call = call_id();
        w.send(&ToPc::Call { call, request: tool(Id::new(), &dir, "Bash", json!({"command": "sleep 100"})) }).await;
        let started = Instant::now();
        let waiting = loop {
            let listed = text(&run(&mut r, &mut w, Id::new(), &dir, "Jobs", json!({})).await);
            if let Some(line) = listed.lines().find(|line| line.ends_with("  sleep 100: sleep 100")) {
                break line.to_owned();
            }
            assert!(started.elapsed() < Duration::from_secs(5), "{listed}");
            sleep(Duration::from_millis(50)).await;
        };
        let (waiting, rest) = waiting.split_once("  ").unwrap();
        assert!(rest.starts_with("running  "), "{rest}");
        run(&mut r, &mut w, Id::new(), &dir, "JobStop", json!({"job_id": waiting})).await;
        let out = output(result_of(&mut r, call).await);
        assert!(out.is_error && text(&out).starts_with("Exit code 143"), "{out:?}");

        let (_empty, nothing) = real_dir();
        let out = run(&mut r, &mut w, Id::new(), &nothing, "Jobs", json!({})).await;
        assert_eq!(text(&out), format!("No jobs in {}.", s(&nothing)));
        for job in [nap] {
            run(&mut r, &mut w, Id::new(), &dir, "JobStop", json!({"job_id": job.to_string()})).await;
        }
        let out = run(&mut r, &mut w, Id::new(), &elsewhere, "Jobs", json!({})).await;
        let job: Id = text(&out).split_whitespace().next().unwrap().parse().unwrap();
        run(&mut r, &mut w, Id::new(), &dir, "JobStop", json!({"job_id": job.to_string()})).await;
    })
    .await;
}

#[tokio::test]
async fn a_job_moved_to_the_background_is_stopped_after_its_limit() {
    local(async {
        let tmp = pc_dir();
        let (_work, dir) = real_dir();
        let mut config = config_in(tmp.path());
        config.background_limit = Duration::from_secs(2);
        let paths = config.paths.clone();
        let _service = spawn_service(config);
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let session = Id::new();
        let out = run(&mut r, &mut w, session, &dir, "Bash", json!({"command": "sleep 100", "run_in_background": true})).await;
        let started = out.job.unwrap();
        // Each answer says how its job stands: running, in the background.
        let stands = |info: &Option<Box<JobInfo>>| info.as_ref().map(|info| (info.id, info.status.clone(), info.foreground));
        assert_eq!(stands(&out.job_info), Some((started, JobStatus::Running, false)));
        let out = run(&mut r, &mut w, session, &dir, "Bash", json!({"command": "sleep 100", "timeout": 300})).await;
        let moved = out.job.unwrap();
        let at = Instant::now();
        assert_eq!(text(&out), timeout_text_with_limit("0.3s", "2s", moved));
        assert_eq!(stands(&out.job_info), Some((moved, JobStatus::Running, false)));
        // Stopped, its whole group, once it has run its limit in the background.
        let info = ended(&mut r, moved).await;
        assert!(at.elapsed() >= Duration::from_millis(1500), "{:?}", at.elapsed());
        assert!(matches!(info.status, JobStatus::Killed { .. }), "{:?}", info.status);
        assert!(!info.foreground);
        // One the model started in the background runs on.
        sleep(Duration::from_millis(500)).await;
        let out = run(&mut r, &mut w, session, &dir, "JobOutput", json!({"job_id": started.to_string()})).await;
        assert!(text(&out).starts_with("status: running\n"), "{}", text(&out));
        let out = run(&mut r, &mut w, session, &dir, "JobStop", json!({"job_id": started.to_string()})).await;
        assert_eq!(text(&out), format!("Stopped job {started}."));
        ended(&mut r, started).await;
    })
    .await;
}

#[tokio::test]
async fn a_job_moved_to_the_background_leaves_the_session_folder_alone() {
    local(async {
        let tmp = pc_dir();
        let (_work, dir) = real_dir();
        fs::create_dir(dir.join("sub")).unwrap();
        let (paths, _service) = start_service(tmp.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let session = Id::new();
        let mut bash = async |command: Value| run(&mut r, &mut w, session, &dir, "Bash", command).await;
        // Leaves the project, succeeding, after its call has gone on.
        let out = bash(json!({"command": "sleep 1; cd /", "timeout": 300})).await;
        let moved = out.job.unwrap();
        assert_eq!(text(&out), timeout_text("0.3s", moved));
        assert_eq!(text(&bash(json!({"command": "cd sub"})).await), "(Bash completed with no output)");
        ended(&mut r, moved).await;
        // Neither its folder nor its reset is anyone's.
        let out = run(&mut r, &mut w, session, &dir, "Bash", json!({"command": "pwd"})).await;
        assert_eq!(text(&out), format!("{}/sub", s(&dir)));
        let shells = paths.data_dir.join("remote-shells");
        let started = Instant::now();
        while shells.join(format!("{moved}.cwd")).exists() {
            assert!(started.elapsed() < Duration::from_secs(5), "the moved job's folder file stays");
            sleep(Duration::from_millis(20)).await;
        }
        // A call that ends in time leaves no file of its own either.
        let names: Vec<String> = fs::read_dir(&shells).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, [format!("{session}.cwd")]);
    })
    .await;
}

#[tokio::test]
async fn project_context_reads_claude_md_upwards() {
    local(async {
        let tmp = pc_dir();
        let (_work, root) = real_dir();
        let dir = root.join("a/b");
        fs::create_dir_all(dir.join(".claude")).unwrap();
        fs::write(root.join("CLAUDE.md"), "outer\n").unwrap();
        fs::write(dir.join("CLAUDE.md"), "x".repeat(50_000)).unwrap();
        fs::write(dir.join("CLAUDE.local.md"), "mine\n").unwrap();
        // Project memory, at each level as Claude Code reads it.
        fs::write(dir.join(".claude/CLAUDE.md"), "memory\n").unwrap();
        fs::create_dir(root.join(".claude")).unwrap();
        fs::write(root.join(".claude/CLAUDE.md"), "outer memory\n").unwrap();
        // Not one of the files read.
        fs::write(root.join("a/CLAUDE.local.md"), "not the project's\n").unwrap();
        let (paths, _service) = start_service(tmp.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let (files, status) = match ask(&mut r, &mut w, Request::ProjectContext { dir: s(&dir).to_owned() }).await {
            Outcome::Done(Reply::ProjectContext { files, status }) => (files, status),
            other => panic!("{other:?}"),
        };
        assert_eq!(status.kapelle, env!("CARGO_PKG_VERSION"));
        let ours: Vec<(String, String)> = files.into_iter().filter(|file| file.path.starts_with(s(&root))).map(|file| (file.path, file.text)).collect();
        assert_eq!(
            ours,
            vec![
                (format!("{}/CLAUDE.md", s(&root)), "outer\n".to_owned()),
                (format!("{}/.claude/CLAUDE.md", s(&root)), "outer memory\n".to_owned()),
                (format!("{}/CLAUDE.md", s(&dir)), "x".repeat(40_000)),
                (format!("{}/.claude/CLAUDE.md", s(&dir)), "memory\n".to_owned()),
                (format!("{}/CLAUDE.local.md", s(&dir)), "mine\n".to_owned()),
            ]
        );
        // A folder that isn't there has no instructions.
        match ask(&mut r, &mut w, Request::ProjectContext { dir: s(&root.join("missing")).to_owned() }).await {
            Outcome::Done(Reply::ProjectContext { files, .. }) => assert!(files.iter().all(|file| !file.path.starts_with(s(&root)))),
            other => panic!("{other:?}"),
        }
    })
    .await;
}

fn hostname() -> String {
    fs::read_to_string("/proc/sys/kernel/hostname").unwrap().trim().to_owned()
}

#[tokio::test]
async fn list_dir_home_and_missing() {
    local(async {
        let tmp = pc_dir();
        let (_work, dir) = real_dir();
        for folder in ["beta", "Alpha", ".hidden", "alpha2"] {
            fs::create_dir(dir.join(folder)).unwrap();
        }
        fs::write(dir.join("file.txt"), "").unwrap();
        std::os::unix::fs::symlink(dir.join("beta"), dir.join("link-to-beta")).unwrap();
        std::os::unix::fs::symlink(dir.join("file.txt"), dir.join("link-to-file")).unwrap();
        // The service's own home, not this process's.
        let (_home, home) = real_dir();
        for folder in ["b", ".config", "A"] {
            fs::create_dir(home.join(folder)).unwrap();
        }
        let mut config = config_in(tmp.path());
        config.home = Some(home.clone());
        let paths = config.paths.clone();
        let _service = spawn_service(config);
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let mut list = async |path: &str| ask(&mut r, &mut w, Request::ListDir { path: path.to_owned() }).await;

        for path in ["", "~", "~/"] {
            let listed = Outcome::Done(Reply::Dir { path: s(&home).to_owned(), folders: vec!["A".into(), "b".into(), ".config".into()] });
            assert_eq!(list(path).await, listed, "{path:?}");
        }
        let through_link = format!("{}/beta/../", s(&dir));
        match list(&through_link).await {
            Outcome::Done(Reply::Dir { path, folders }) => {
                assert_eq!(path, s(&dir));
                assert_eq!(folders, ["Alpha", "alpha2", "beta", "link-to-beta", ".hidden"]);
            }
            other => panic!("{other:?}"),
        }
        for missing in [format!("{}/nope", s(&dir)), format!("{}/file.txt", s(&dir))] {
            assert_eq!(list(&missing).await, Outcome::Failed { message: format!("{missing} isn't a folder on {}.", hostname()) });
        }
    })
    .await;
}

#[tokio::test]
async fn file_tools_do_not_block_service() {
    local(async {
        let tmp = pc_dir();
        let (_work, dir) = real_dir();
        for n in 0..20_000 {
            let sub = dir.join(format!("d{}", n / 500));
            if n % 500 == 0 {
                fs::create_dir(&sub).unwrap();
            }
            fs::write(sub.join(format!("f{n}.txt")), format!("line {n}\nneedle {n}\n")).unwrap();
        }
        let (paths, _service) = start_service(tmp.path());
        let (mut r, mut w) = raw_client(&paths, Id::new()).await;
        let (grep, ping) = (call_id(), call_id());
        w.send(&ToPc::Call { call: grep, request: tool(Id::new(), &dir, "Grep", json!({"pattern": "needle", "output_mode": "count"})) }).await;
        w.send(&ToPc::Call { call: ping, request: Request::Ping }).await;
        let (first, outcome) = r.result().await;
        assert_eq!((first, outcome), (ping, Outcome::Done(Reply::Pong)), "the Pong comes first");
        let out = output(result_of(&mut r, grep).await);
        assert!(text(&out).ends_with("Found 20000 total occurrences across 20000 files."), "{}", &text(&out)[text(&out).len().saturating_sub(200)..]);
    })
    .await;
}

#[tokio::test]
async fn an_answer_saying_its_job_runs_that_comes_late_is_followed_by_the_jobs_end() {
    local(async {
        let tmp = pc_dir();
        let (_work, dir) = real_dir();
        let (paths, _service) = start_service(tmp.path());
        let laptop = Id::new();
        let (mut r, mut w) = raw_client(&paths, laptop).await;
        // The answer is never acknowledged, as when it is lost on the way to a laptop going away.
        let out = run(&mut r, &mut w, Id::new(), &dir, "Bash", json!({"command": "sleep 0.3", "run_in_background": true})).await;
        let job = out.job.unwrap();
        drop((r, w));
        // It ends while no one is connected.
        let store = kapelle_core::machine::server::store::JobStore::open(&paths.remote_database()).unwrap();
        let started = Instant::now();
        while store.job(job).unwrap().status == JobStatus::Running {
            assert!(started.elapsed() < Duration::from_secs(5), "the job never ended");
            sleep(Duration::from_millis(10)).await;
        }
        // Back: the answer still says the job runs, so its end follows it.
        let (mut r, _w) = raw_client(&paths, laptop).await;
        match r.next().await {
            Some(ToLaptop::Result { outcome, .. }) => assert_eq!(output(outcome).job_info.map(|info| info.status), Some(JobStatus::Running)),
            other => panic!("{other:?}"),
        }
        match r.next().await {
            Some(ToLaptop::JobEnded { job: info }) => assert_eq!((info.id, info.status.clone()), (job, store.job(job).unwrap().status)),
            other => panic!("{other:?}"),
        }
    })
    .await;
}
