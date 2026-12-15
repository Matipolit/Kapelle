//! The binary's remote modes, end to end: `--check-machine` through a fake ssh that runs
//! `kapelle --serve` here, which starts `kapelle --remote-service`; `--mcp-bridge`; and `--agy-hook`.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use kapelle_core::model::Id;
use kapelle_core::machine::PROTOCOL_VERSION;
use kapelle_core::machine::wire::{Hello, encode};

struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    fn new() -> Env {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config/kapelle/profiles/t");
        std::fs::create_dir_all(&config).unwrap();
        let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake_ssh.sh");
        std::fs::write(config.join("config.json"), format!(r#"{{"sshCommand": "{}"}}"#, fake.display())).unwrap();
        Env { dir }
    }

    fn kapelle(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_kapelle"));
        command
            .args(args)
            .env("XDG_DATA_HOME", self.dir.path().join("data"))
            .env("XDG_CONFIG_HOME", self.dir.path().join("config"))
            .env("XDG_RUNTIME_DIR", self.dir.path())
            .env("PATH", "/usr/bin:/bin")
            .env("KAPELLE_BIN", env!("CARGO_BIN_EXE_kapelle"))
            .env("KAPELLE_REMOTE_START", "direct")
            .env("KAPELLE_REMOTE_IDLE_SECS", "2")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("DISPLAY")
            .env_remove("QT_QPA_PLATFORM")
            .env_remove("KAPELLE_REMOTE_CAPTURE")
            .stdin(Stdio::null());
        command
    }

    fn check(&self, command: &mut Command) -> Output {
        let _ = self;
        command.output().unwrap()
    }

    fn socket(&self) -> std::path::PathBuf {
        self.dir.path().join("kapelle/t/remote.sock")
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn check_machine_reports_the_other_side() {
    let env = Env::new();
    let output = env.check(&mut env.kapelle(&["--check-machine", "fake-pc", "--data", "t"]));
    let text = stdout(&output);
    assert!(output.status.success(), "{text}\n{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(text.lines().next(), Some(concat!("Kapelle ", env!("CARGO_PKG_VERSION"), " on fake-pc")), "{text}");
    assert!(text.lines().any(|line| line.starts_with("machine ")), "{text}");
    assert!(text.lines().any(|line| line.starts_with("lingering: ")), "{text}");
    assert!(text.lines().any(|line| line.starts_with("GPUs: ")), "{text}");
    // Both ends are this computer, with the PATH `kapelle` gives them.
    let waypipe = if ["/usr/bin/waypipe", "/bin/waypipe"].iter().any(|path| Path::new(path).exists()) { "yes" } else { "no" };
    assert!(text.lines().any(|line| line == format!("waypipe: here {waypipe}, on fake-pc {waypipe}")), "{text}");
    assert!(text.lines().any(|line| line.starts_with("Invisible screen on fake-pc: ")), "{text}");
}

#[test]
fn check_machine_refuses_a_destination_ssh_would_take_for_an_option() {
    let env = Env::new();
    let output = env.check(&mut env.kapelle(&["--check-machine", "-oProxyCommand=true", "--data", "t"]));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("isn't an ssh destination"), "{stderr}");
    assert!(!env.socket().exists(), "ssh was run");
}

/// The processes of `kapelle --remote-service` of this temp dir.
fn services(dir: &Path) -> Vec<i32> {
    let Ok(entries) = std::fs::read_dir("/proc") else { return Vec::new() };
    entries
        .flatten()
        .filter(|entry| {
            let cmdline = std::fs::read(entry.path().join("cmdline")).unwrap_or_default();
            let environ = std::fs::read(entry.path().join("environ")).unwrap_or_default();
            let has = |hay: &[u8], needle: &[u8]| !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle);
            has(&cmdline, b"--remote-service") && has(&environ, dir.to_string_lossy().as_bytes())
        })
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .collect()
}

/// Whether a `kapelle --remote-service` of this temp dir is running.
fn service_running(dir: &Path) -> bool {
    !services(dir).is_empty()
}

#[test]
fn the_service_outlives_the_relay_and_then_idles_out() {
    let env = Env::new();
    let output = env.check(&mut env.kapelle(&["--check-machine", "fake-pc", "--data", "t"]));
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(UnixStream::connect(env.socket()).is_ok(), "the service is gone with the relay");
    // A look at the socket is a connection too, so it waits until the service has had time to idle out.
    std::thread::sleep(Duration::from_secs(4));
    assert!(UnixStream::connect(env.socket()).is_err(), "the service is still listening after its idle time");
    assert!(!service_running(env.dir.path()), "its process is still there");
}

#[test]
fn decode_reads_a_capture() {
    let env = Env::new();
    let capture = env.dir.path().join("capture");
    let output = env.check(env.kapelle(&["--check-machine", "fake-pc", "--data", "t"]).env("KAPELLE_REMOTE_CAPTURE", &capture));
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let file = std::fs::read_dir(&capture).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "out")).expect("no .out capture");
    let decoded = env.check(&mut env.kapelle(&["--decode", file.to_str().unwrap()]));
    let text = stdout(&decoded);
    assert!(decoded.status.success());
    assert!(text.lines().next().unwrap_or("").contains("Hello"), "{text}");
    assert!(text.lines().any(|line| line.contains("Status")), "{text}");
}

#[test]
fn serve_needs_no_display() {
    let env = Env::new();
    let mut child = env.kapelle(&["--serve", "--data", "t"]).stdin(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    drop(child.stdin.take().map(|mut stdin| stdin.flush()));
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(output.stdout.is_empty());
}

#[test]
fn serve_ends_when_the_service_goes_away_though_its_input_stays_open() {
    let env = Env::new();
    // Its stdin is a pipe this test keeps open and never writes to, as ssh's would be.
    let mut child = env.kapelle(&["--serve", "--data", "t"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    // A hello, and the service's hello back, so the relay is connected to the service.
    let hello = encode(&Hello { machine: Id::new(), kapelle: "0.1.0".into(), protocol: PROTOCOL_VERSION });
    stdin.write_all(&(hello.len() as u32).to_be_bytes()).unwrap();
    stdin.write_all(&hello).unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let (got, answered) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut header = [0u8; 4];
        let _ = got.send(stdout.read_exact(&mut header).map(|()| stdout));
    });
    let _stdout = answered.recv_timeout(Duration::from_secs(10)).expect("no hello back in time").expect("no hello back");
    let pids = services(env.dir.path());
    assert!(!pids.is_empty(), "no service process");
    for pid in pids {
        // SAFETY: a signal to a process this test started.
        unsafe { libc::kill(pid, libc::SIGTERM) };
    }
    let stopped = Instant::now();
    let ended = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if stopped.elapsed() > Duration::from_secs(3) {
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let took = stopped.elapsed();
    let _ = child.kill();
    let output = child.wait_with_output().unwrap();
    drop(stdin);
    let status = ended.unwrap_or_else(|| panic!("--serve still runs 3 s after its service went away: {}", String::from_utf8_lossy(&output.stderr)));
    // The service needs a moment to see the signal and close its connections.
    assert!(took < Duration::from_millis(1500), "--serve took {took:?} to end");
    assert!(status.success(), "{}", String::from_utf8_lossy(&output.stderr));
}

#[test]
fn mcp_bridge_relays() {
    let env = Env::new();
    // Stands in for the service: it echoes what the bridge sends.
    let socket = env.dir.path().join("mcp.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut child = env
        .kapelle(&["--mcp-bridge", socket.to_str().unwrap(), "f00d"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let (line, lines) = std::sync::mpsc::channel();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    std::thread::spawn(move || {
        let mut text = String::new();
        while stdout.read_line(&mut text).is_ok_and(|read| read > 0) {
            let _ = line.send(std::mem::take(&mut text));
        }
    });
    let started = Instant::now();
    let mut service = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock && started.elapsed() < Duration::from_secs(10) => std::thread::sleep(Duration::from_millis(10)),
            Err(err) => panic!("the bridge never connected: {err}"),
        }
    };
    service.set_nonblocking(false).unwrap();
    service.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut from_bridge = BufReader::new(service.try_clone().unwrap());
    let mut read = || {
        let mut text = String::new();
        from_bridge.read_line(&mut text).unwrap();
        text
    };
    assert_eq!(read(), "f00d\n");
    // Claude Code to the service, and the service's answer back.
    let request = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n";
    stdin.write_all(request.as_bytes()).unwrap();
    let got = read();
    assert_eq!(got, request);
    service.write_all(got.as_bytes()).unwrap();
    assert_eq!(lines.recv_timeout(Duration::from_secs(10)).as_deref(), Ok(request));
    // The service may speak first.
    service.write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/tools/list_changed\"}\n").unwrap();
    assert_eq!(lines.recv_timeout(Duration::from_secs(10)).as_deref(), Ok("{\"jsonrpc\":\"2.0\",\"method\":\"notifications/tools/list_changed\"}\n"));
    // Claude Code closing its end ends the bridge, cleanly.
    drop(stdin);
    let closed = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(closed.elapsed() < Duration::from_secs(5), "the bridge still runs 5 s after its input closed");
        std::thread::sleep(Duration::from_millis(10));
    };
    let mut stderr = String::new();
    child.stderr.take().unwrap().read_to_string(&mut stderr).unwrap();
    assert!(status.success(), "{status}: {stderr}");
    assert_eq!(read(), "", "the bridge's connection is still open");
}

#[test]
fn mcp_bridge_ends_with_the_service_though_its_input_stays_open() {
    let env = Env::new();
    let socket = env.dir.path().join("mcp.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let mut child = env.kapelle(&["--mcp-bridge", socket.to_str().unwrap(), "f00d"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    // Kept open and never written to, as Claude Code's would be.
    let stdin = child.stdin.take().unwrap();
    let (service, _) = listener.accept().unwrap();
    let mut token = String::new();
    BufReader::new(&service).read_line(&mut token).unwrap();
    assert_eq!(token, "f00d\n");
    // Kapelle quits.
    drop(service);
    let closed = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(closed.elapsed() < Duration::from_secs(5), "the bridge still runs 5 s after the service closed its connection");
        std::thread::sleep(Duration::from_millis(10));
    };
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert!(status.success(), "{status}: {}", String::from_utf8_lossy(&output.stderr));
    assert!(output.stdout.is_empty());
}

#[test]
fn mcp_bridge_without_kapelle_says_so() {
    let env = Env::new();
    let socket = env.dir.path().join("mcp.sock");
    let output = env.check(&mut env.kapelle(&["--mcp-bridge", socket.to_str().unwrap(), "f00d"]));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains(&format!("Kapelle's tools at {}: ", socket.display())), "{stderr}");
}

/// `--agy-hook` with `input` on stdin: its exit status and its stdout, which must be the answer alone.
fn agy_hook(input: &str) -> (std::process::ExitStatus, serde_json::Value) {
    let env = Env::new();
    let mut child = env.kapelle(&["--agy-hook"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let output = child.wait_with_output().unwrap();
    let answer = serde_json::from_slice(&output.stdout).unwrap_or_else(|err| panic!("{err}: {:?} (stderr {:?})", stdout(&output), String::from_utf8_lossy(&output.stderr)));
    (output.status, answer)
}

#[test]
fn agy_hook_answers_on_stdout() {
    let call = |name: &str| format!(r#"{{"toolCall": {{"id": "c1", "name": "{name}", "args": {{}}}}, "cwd": "/tmp/stand-in", "conversationId": "v1", "hookEventName": "PreToolUse"}}"#);
    let (status, answer) = agy_hook(&call("mcp_kapelle_Read"));
    assert!(status.success(), "{status}");
    assert_eq!(answer, serde_json::json!({"decision": "force_ask"}));
    for input in [call("run_command"), "not json".to_owned()] {
        let (status, answer) = agy_hook(&input);
        assert!(status.success(), "{status}");
        assert_eq!(answer["decision"], "deny", "{answer}");
        assert_eq!(answer["reason"], kapelle_core::agent::antigravity::hook::DENY_REASON, "{answer}");
    }
}
