//! The modes of the binary that talk to or are a Kapelle service on another machine, the bridge
//! Claude Code starts for the `kapelle` tools and the hooks the agents run: they load no Qt and
//! don't claim the data's instance, so they run on a PC with no display and beside a running window.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use kapelle_core::config::{Config, Paths};
use kapelle_core::mcp;
use kapelle_core::remote::decode::decode_stream;
use kapelle_core::remote::on_path;
use kapelle_core::remote::link::{LinkConfig, LinkEvent, SshDial, spawn_link};
use kapelle_core::remote::relay::{DirectStarter, Starter, SystemdStarter, relay};
use kapelle_core::remote::server::{ServeError, ServerConfig, serve};
use kapelle_core::remote::wire::{Outcome, Reply, Request};
use kapelle_core::store::Store;
use kapelle_core::model::Id;
use tokio::io::AsyncWriteExt;
use tokio::sync::oneshot;
use tokio::task::LocalSet;

/// How long `--check-machine` waits for a connection and an answer.
const CHECK_WAIT: Duration = Duration::from_secs(15);

/// Runs the async part on a current-thread runtime with a `LocalSet`, as the core expects.
fn block_on<T>(future: impl Future<Output = T>) -> Result<T, String> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|err| format!("couldn't start: {err}"))?;
    Ok(LocalSet::new().block_on(&runtime, future))
}

/// `--serve`: what ssh starts on the PC. Its stdout is the protocol stream, so only errors are printed, to stderr.
pub fn serve_mode(paths: &Paths, profile: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|err| format!("couldn't tell which program this is: {err}"))?;
    // Tests only: no systemd, a process of its own.
    let starter: Box<dyn Starter> = if std::env::var("KAPELLE_REMOTE_START").is_ok_and(|how| how == "direct") {
        let profile = profile.to_owned();
        Box::new(DirectStarter(Box::new(move || {
            let status = std::process::Command::new("setsid")
                .args(["-f"])
                .arg(&exe)
                .args(["--remote-service", "--profile", &profile])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()?;
            if status.success() { Ok(()) } else { Err(std::io::Error::other(format!("setsid failed: {status}"))) }
        })))
    } else {
        Box::new(SystemdStarter { exe, profile: profile.to_owned() })
    };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|err| format!("couldn't start: {err}"))?;
    let done = LocalSet::new().block_on(&runtime, async {
        let mut stdout = tokio::io::stdout();
        let done = relay(paths, starter.as_ref(), tokio::io::stdin(), &mut stdout).await;
        let _ = stdout.flush().await;
        done.map_err(|err| err.to_string())
    });
    // Reading stdin is a blocking read nothing can cancel, and dropping the runtime would wait for it:
    // the relay would stay, ssh with it, and the laptop would think it was still connected.
    runtime.shutdown_background();
    done
}

/// `--mcp-bridge <socket> <token>`: the `kapelle` MCP server as Claude Code starts it, carrying its
/// stdin and stdout to the running Kapelle's socket. Its stdout is MCP's, so only errors are
/// printed, to stderr. It ends when either side does.
pub fn mcp_bridge_mode(socket: &Path, token: &str) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|err| format!("couldn't start: {err}"))?;
    let done = runtime.block_on(mcp::bridge(socket, token));
    // A read of stdin may still be waiting, and nothing can cancel it: don't wait for it.
    runtime.shutdown_background();
    done.map_err(|err| format!("Kapelle's tools at {}: {err}", socket.display()))
}

/// `--usage-hook`: Claude Code's hook input on stdin, Kapelle's notes of the plan's limits on
/// stdout when there are new ones. Always succeeds, so no tool call is held up by it.
pub fn usage_hook_mode(paths: &Paths) -> Result<(), String> {
    let input = kapelle_core::usage::hook::read_input(std::io::stdin());
    let file = kapelle_core::usage::SharedPaths::default_place().and_then(|shared| kapelle_core::usage::UsageFile::read(&shared.file()));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_secs() as i64);
    if let Some(said) = kapelle_core::usage::hook::respond(&input, file.as_ref(), &paths.usage_said(), now) {
        println!("{said}");
    }
    Ok(())
}

/// `--note-hook <socket> <token>`: Claude Code's hook input on stdin; on stdout, when any wait,
/// the notes for the agent of the session with `token`, from the running Kapelle's socket. Always
/// succeeds, so no tool call is held up by it.
pub fn note_hook_mode(socket: &Path, token: &str) -> Result<(), String> {
    let input = kapelle_core::usage::hook::read_input(std::io::stdin());
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return Ok(()) };
    if let Some(notes) = runtime.block_on(mcp::note_hook(&input, socket, token)) {
        println!("{notes}");
    }
    Ok(())
}

/// `--agy-hook`: Antigravity's `PreToolUse` input on stdin, the answer on stdout: in a stand-in,
/// its own tools are denied and the `kapelle` ones go on. Always succeeds, and always answers.
pub fn agy_hook_mode() -> Result<(), String> {
    use kapelle_core::agent::antigravity::hook;
    let input = kapelle_core::usage::hook::read_input(std::io::stdin());
    let schemas = std::env::var_os("HOME").filter(|home| !home.is_empty()).map(|home| hook::schemas_folder(std::path::Path::new(&home)));
    println!("{}", hook::respond(&input, schemas.as_deref()));
    Ok(())
}

/// `--remote-service`: the service itself, until it has been idle for a while.
pub fn service_mode(paths: &Paths) -> Result<(), String> {
    let machine = Store::open(&paths.database()).map_err(|err| format!("couldn't open the database: {err}"))?.machine();
    let mut config = ServerConfig::new(paths.clone(), machine);
    if let Some(secs) = std::env::var("KAPELLE_REMOTE_IDLE_SECS").ok().and_then(|secs| secs.parse().ok()) {
        config.idle_quit = Duration::from_secs(secs);
    }
    match block_on(serve(config))? {
        Ok(()) | Err(ServeError::AlreadyRunning) => Ok(()),
        Err(err) => Err(err.to_string()),
    }
}

/// `--decode <file>`: a captured stream, one line per message.
pub fn decode_mode(file: &Path) -> Result<(), String> {
    let bytes = std::fs::read(file).map_err(|err| format!("couldn't read {}: {err}", file.display()))?;
    for line in decode_stream(&bytes) {
        println!("{line}");
    }
    Ok(())
}

/// `--check-machine <destination>`: connects, asks for the machine's status and prints it.
pub fn check_machine_mode(paths: &Paths, profile: &str, destination: &str) -> Result<(), String> {
    let dial = SshDial::new(&Config::load(&paths.config_file).ssh_command, destination, profile)?;
    let machine = Store::open(&paths.database()).map_err(|err| format!("couldn't open the database: {err}"))?.machine();
    block_on(async {
        let (events, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let link = spawn_link(LinkConfig::new(destination, machine, None), Arc::new(dial), events);
        let mut reason = "Kapelle got no connection.".to_owned();
        // Their id and the answer to the status call, once connected.
        let mut asked: Option<(Id, oneshot::Receiver<Outcome>)> = None;
        let checked = tokio::time::timeout(CHECK_WAIT, async {
            loop {
                let answered = async {
                    match &mut asked {
                        Some((_, outcome)) => outcome.await.ok(),
                        None => std::future::pending().await,
                    }
                };
                tokio::select! {
                    outcome = answered => {
                        let id = asked.take().map(|(id, _)| id)?;
                        return match outcome? {
                            Outcome::Done(Reply::Status(status)) => Some(Ok((id, status))),
                            Outcome::Failed { message } => Some(Err(message)),
                            _ => Some(Err("The other side answered something unexpected.".to_owned())),
                        };
                    }
                    event = receiver.recv() => match event {
                        Some(LinkEvent::Connected { machine, .. }) if asked.is_none() => asked = Some((machine, link.call(Request::Status).1)),
                        Some(LinkEvent::Refused { message, .. }) => return Some(Err(message)),
                        Some(LinkEvent::Disconnected { reason: why }) => reason = why,
                        Some(_) => {}
                        None => return None,
                    },
                }
            }
        })
        .await;
        match checked {
            Ok(Some(Ok((id, status)))) => {
                println!("Kapelle {} on {destination}", status.kapelle);
                println!("machine {id}");
                println!("{}, {} CPUs", status.os, status.cpus);
                println!("GPUs: {}", if status.gpus.is_empty() { "none found".to_owned() } else { status.gpus.join(", ") });
                println!("lingering: {} — without it, work stops when you log out of {destination}", if status.lingering { "on" } else { "off" });
                let there = match status.waypipe {
                    Some(true) => "yes",
                    Some(false) => "no",
                    None => "unknown",
                };
                println!("waypipe: here {}, on {destination} {there}", if on_path("waypipe") { "yes" } else { "no" });
                println!("{}", kapelle_core::remote::screen_report(destination, status.screen, &status.screen_missing));
                Ok(())
            }
            Ok(Some(Err(message))) => Err(message),
            Ok(None) | Err(_) => Err(reason),
        }
    })?
}
