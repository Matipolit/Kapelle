mod activities;
mod add_project;
mod clipboard;
mod composer_style;
mod images;
mod instance;
mod login_env;
mod qml_cache;
mod shared;
mod windowless;
mod ui;
mod zwin;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use kapelle_core::agent::Adapter;
use kapelle_core::agent::claude::ClaudeAdapter;
use kapelle_core::agent::antigravity::AntigravityAdapter;
use kapelle_core::agent::codex::CodexAdapter;
use kapelle_core::config::{Config, MachineConfig, Paths};
use kapelle_core::protocol::{Command, Event};
use kapelle_core::clock::{Clock, SystemClock};
use kapelle_core::service::{ServiceConfig, Timings};
use kapelle_core::store::Store;
use qtbridge::QApp;

use crate::shared::start;

#[cxx::bridge(namespace = "kapelle")]
mod ffi {
    unsafe extern "C++" {
        include!("kapelle/src/app_icon.h");
        include!("kapelle/src/cursor_blink.h");

        fn set_app_icon();
        /// Text cursors blink in QML from here on: `qml/TextCursor.qml`.
        fn take_cursor_blink();
    }
}

const USAGE: &str = "\
kapelle - a desktop app for working with coding agents

Usage: kapelle [options]

Options:
  --data <name>      Separate data: projects, threads and settings, side by
                     side (default: \"default\")
  --claude <path>    The Claude Code program to run, for this start only
                     (default: the config's, or `claude` on PATH)
  --codex <path>     The Codex program to run, for this start only
                     (default: the config's, or `codex` on PATH)
  --antigravity <path>
                     The Antigravity (`agy`) program to run, for this start only
                     (default: the config's, or `agy` on PATH)
  --headless        No window: only the part that runs the agents, until
                     it is told to stop (Ctrl+C, SIGTERM)
  --serve            What ssh runs on a PC for another computer's Kapelle:
                     connects it to this PC's Kapelle service, starting the
                     service if needed
  --check-machine <ssh destination>
                     Try reaching another computer's Kapelle over ssh and
                     say what is there
  --add-project <machine>:<path>
                     Add the folder <path> on another computer (a machine
                     named in config.json, with no : in its name) as a
                     project: through the Kapelle running on this data, or
                     without a window
  --in <profile>     With --add-project: put the project in the profile named
                     <profile> (in config.json) instead of the one shown
  --remote <name>    A window on the other Kapelle named <name> (paired with
                     --pair or in Settings → Computers): its threads,
                     run there
  --pair <link>      Pair with another Kapelle by the pairing link it shows
                     (Settings → Computers → Pair a phone or computer), to open it
                     with --remote
  --name <name>      With --pair: what that Kapelle lists this one as
                     (default: this computer's name)
  --pair-device      Print a pairing link, and its QR code, good for one
                     device for 10 minutes (remote access must be on)
  --decode <file>    Print a captured link stream (KAPELLE_REMOTE_CAPTURE),
                     one line per message
  --seed-pc <ssh command>
                     Put a made-up project on a machine \"PC\", with jobs
                     running there, into the data, and write PC and <ssh
                     command> into its config.json; only into new data,
                     never the default (--data <new name>), for pictures
                     and tests
  --qt               The window drawn with Qt, as before 0.9, instead of
                     zax (or KAPELLE_QT=1)
  -h, --help         Show this help

Set RUST_LOG=debug for verbose logs.";

#[derive(Default)]
struct Args {
    /// `--data`: which data folder.
    data: String,
    claude: Option<PathBuf>,
    codex: Option<PathBuf>,
    antigravity: Option<PathBuf>,
    /// `--seed-demo [N]`: put a made-up project into the data and exit.
    seed_demo: Option<usize>,
    /// `--seed-t3 <dir>`: make a made-up T3 Code home there and exit.
    seed_t3: Option<PathBuf>,
    /// `--seed-pc <ssh command>`: put a made-up project on a machine into
    /// the data, and that machine into its config, and exit.
    seed_pc: Option<String>,
    /// `--shot <file>`: Main.qml takes the picture; here it only means the
    /// newest thread is opened for it.
    shot: bool,
    /// `--open-file <target>`: with `--shot`, that file in the reader.
    open_file: Option<String>,
    /// `--open-newest`: the thread last active is opened at start.
    open_newest: bool,
    /// `--send <text>`: and sent this message (for measuring).
    send: Option<String>,
    /// `--attach <file>`, each: the opened thread's composer holds these
    /// files, as if picked (for pictures).
    attach: Vec<String>,
    headless: bool,
    serve: bool,
    remote_service: bool,
    decode: Option<PathBuf>,
    check_machine: Option<String>,
    add_project: Option<add_project::Target>,
    /// `--in <profile>`: the name of the profile `--add-project` puts the project in.
    add_project_in: Option<String>,
    /// `--mcp-bridge <socket> <token>`.
    mcp_bridge: Option<(PathBuf, String)>,
    /// `--usage-hook`: what Claude Code runs to be told its limits are near.
    usage_hook: bool,
    /// `--note-hook <socket> <token>`: what Claude Code runs to be told of jobs and tasks that ended.
    note_hook: Option<(PathBuf, String)>,
    /// `--agy-hook`: what Antigravity runs before each tool call in a stand-in folder.
    agy_hook: bool,
    /// `--remote <name>`: a window on that other Kapelle.
    remote: Option<String>,
    /// `--pair <link>`, with `--name`.
    pair: Option<String>,
    pair_name: Option<String>,
    pair_device: bool,
    /// `--after <pid>`: wait for that process to end first (a window restarting onto the service).
    after: Option<i32>,
    /// `--from-unit`: started by the user unit; the login shell's environment is taken first.
    from_unit: bool,
    /// `--qt` (or `KAPELLE_QT=1`): the window drawn with Qt (`ui`) instead of zax (`zwin`).
    qt: bool,
}

/// Whether the window is drawn with zax: unless `--qt`.
static ZAX: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

fn parse_args() -> Result<Args, String> {
    let mut args = Args { data: "default".into(), ..Args::default() };
    let mut it = std::env::args().skip(1).peekable();
    while let Some(arg) = it.next() {
        let mut value = |flag: &str| it.next().ok_or_else(|| format!("{flag} needs a value"));
        match arg.as_str() {
            // `--profile`: its name before profiles were groups of projects;
            // kept, as an older Kapelle on another machine passes it.
            "--data" | "--profile" => {
                args.data = value(&arg)?;
                let plain = !args.data.is_empty() && args.data.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_');
                if !plain {
                    return Err("a data folder's name is letters, digits, - and _".into());
                }
            }
            "--qt" => args.qt = true,
            // The default since 0.9; still taken, as an older Kapelle restarting passes it.
            "--zax" => {}
            "--claude" => args.claude = Some(value("--claude")?.into()),
            "--codex" => args.codex = Some(value("--codex")?.into()),
            "--antigravity" => args.antigravity = Some(value("--antigravity")?.into()),
            "--seed-demo" => {
                let count = it.next_if(|next| next.parse::<usize>().is_ok()).and_then(|next| next.parse().ok());
                args.seed_demo = Some(count.unwrap_or(40));
            }
            "--seed-t3" => args.seed_t3 = Some(value("--seed-t3")?.into()),
            "--seed-pc" => args.seed_pc = Some(value("--seed-pc")?),
            "--shot" => {
                value("--shot")?;
                args.shot = true;
            }
            "--shot-delay" => {
                value("--shot-delay")?;
            }
            // Main.qml scrolls the chat up this far before the picture.
            "--shot-up" => {
                value("--shot-up")?;
            }
            // Main.qml makes the window this wide, or this high, for the picture.
            "--shot-width" | "--shot-height" => {
                value(&arg)?;
            }
            // Main.qml opens the sidebar over the chat (a narrow window).
            "--shot-drawer" => {}
            "--open-file" => args.open_file = Some(value("--open-file")?),
            "--headless" => args.headless = true,
            "--serve" => args.serve = true,
            // Internal: what `--serve` starts on the PC.
            "--remote-service" => args.remote_service = true,
            "--decode" => args.decode = Some(value("--decode")?.into()),
            "--check-machine" => args.check_machine = Some(value("--check-machine")?),
            "--add-project" => args.add_project = Some(add_project::parse(&value("--add-project")?)?),
            "--in" => args.add_project_in = Some(value("--in")?),
            // Internal: what Claude Code starts for the `kapelle` tools of a project on another machine.
            "--mcp-bridge" => {
                let socket = value(&arg)?;
                args.mcp_bridge = Some((socket.into(), value(&arg)?));
            }
            // Internal: the hook Claude Code runs after each tool call, and when a prompt is sent.
            "--usage-hook" => args.usage_hook = true,
            // Internal: the hook Claude Code runs after each tool call of a session with the
            // `kapelle` tools, for the notes waiting for its agent.
            "--note-hook" => {
                let socket = value(&arg)?;
                args.note_hook = Some((socket.into(), value(&arg)?));
            }
            // Internal: the hook Antigravity runs before each tool call in the stand-in of a
            // project on another machine.
            "--agy-hook" => args.agy_hook = true,
            "--remote" => args.remote = Some(value(&arg)?),
            "--pair" => args.pair = Some(value(&arg)?),
            "--name" => args.pair_name = Some(value(&arg)?),
            "--pair-device" => args.pair_device = true,
            // Internal: what a window restarting onto the service starts, to wait for it to end.
            "--after" => args.after = Some(value(&arg)?.parse().map_err(|_| "--after takes a process id".to_string())?),
            // Internal: what the user unit runs `--headless` with.
            "--from-unit" => args.from_unit = true,
            "--open-newest" => args.open_newest = true,
            "--send" => args.send = Some(value("--send")?),
            "--attach" => args.attach.push(value("--attach")?),
            // Main.qml opens the settings page, the machines over it, or the
            // import from T3 Code (for pictures).
            "--settings" | "--machines" | "--import-t3" => {}
            // Main.qml opens adding a project on the machine named (for pictures).
            "--add-on" => {
                value("--add-on")?;
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            other => return Err(format!("unknown option {other}")),
        }
    }
    if args.pair_name.is_some() && args.pair.is_none() {
        return Err("--name goes with --pair".into());
    }
    if args.add_project_in.is_some() && args.add_project.is_none() {
        return Err("--in goes with --add-project".into());
    }
    Ok(args)
}

/// A name for the data folder that is stable across builds (FNV-1a), for
/// the socket a second Kapelle finds the first by.
fn instance_name(data_dir: &std::path::Path) -> String {
    let hash = data_dir.to_string_lossy().bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    format!("{hash:016x}")
}

fn main() {
    zwin::STARTED.get_or_init(std::time::Instant::now);
    let args = match parse_args() {
        Ok(args) => args,
        Err(err) => {
            eprintln!("error: {err}\n\n{USAGE}");
            std::process::exit(2);
        }
    };
    // `--add-project` prints its outcome; the service's news would only bury it.
    let filter = if args.add_project.is_some() { "warn,kapelle::add_project=info" } else { "info" };
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(filter)).init();
    if args.from_unit {
        login_env::take();
    }
    if args.qt || std::env::var_os("KAPELLE_QT").is_some_and(|on| on == "1") {
        ZAX.store(false, std::sync::atomic::Ordering::Relaxed);
    }
    if let Some(pid) = args.after {
        wait_for_exit(pid, std::time::Duration::from_secs(30));
    }
    let paths = Paths::for_data(&args.data);
    // These load no Qt and leave the instance claim alone.
    let remote = if let Some((socket, token)) = &args.mcp_bridge {
        Some(windowless::mcp_bridge_mode(socket, token))
    } else if args.usage_hook {
        Some(windowless::usage_hook_mode(&paths))
    } else if let Some((socket, token)) = &args.note_hook {
        Some(windowless::note_hook_mode(socket, token))
    } else if args.agy_hook {
        Some(windowless::agy_hook_mode())
    } else if args.serve {
        Some(windowless::serve_mode(&paths, &args.data))
    } else if args.remote_service {
        Some(windowless::service_mode(&paths))
    } else if args.pair_device {
        Some(windowless::pair_device_mode(&paths))
    } else if let Some(link) = &args.pair {
        Some(windowless::pair_mode(&paths, link, args.pair_name.as_deref()))
    } else if let Some(file) = &args.decode {
        Some(windowless::decode_mode(file))
    } else if let Some(destination) = &args.check_machine {
        Some(windowless::check_machine_mode(&paths, &args.data, destination))
    } else {
        None
    };
    if let Some(done) = remote {
        use std::io::Write;
        let _ = std::io::stdout().flush();
        match done {
            Ok(()) => std::process::exit(0),
            Err(message) => {
                eprintln!("{message}");
                std::process::exit(1);
            }
        }
    }
    if let Some(dir) = &args.seed_t3 {
        seed_t3(dir);
    }
    if let Some(items) = args.seed_demo {
        seed_demo(&paths, items);
    }
    if let Some(ssh_command) = &args.seed_pc {
        seed_pc(&paths, &args.data, ssh_command);
    }
    let _ = start::DATA_NAME.set(args.data.clone());
    if let Some(name) = &args.remote {
        let config = Config::load(&paths.config_file);
        let Some(host) = config.remote_hosts.iter().find(|host| &host.name == name).cloned() else {
            let known: Vec<&str> = config.remote_hosts.iter().map(|host| host.name.as_str()).collect();
            eprintln!("error: no other Kapelle is named {name}; pair with it first (--pair). Known: {}", if known.is_empty() { "none".to_string() } else { known.join(", ") });
            std::process::exit(1);
        };
        let identity = match kapelle_core::access::Identity::load_or_make(&paths.data_dir.join("remote-access/key")) {
            Ok(identity) => identity,
            Err(err) => {
                eprintln!("error: couldn't read this Kapelle's key: {err}");
                std::process::exit(1);
            }
        };
        let file_name: String = name.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
        *start::START.lock().unwrap() = Some(start::Start {
            ui_file: paths.config_file.with_file_name(format!("ui-remote-{file_name}.json")),
            service: start::Backing::Remote { host, identity, name: kapelle_core::access::pairing::host_name() },
            instance: None,
            open_newest: args.shot || args.open_newest,
            open_file: args.open_file.clone(),
            send: args.send.clone(),
            attach: args.attach.clone(),
            problem: None,
        });
        run_window();
    }
    // A window: onto the service running without one, if there is one or the switch says to
    // start it; else with a service of its own, as before.
    let mut problem = None;
    if args.add_project.is_none() && !args.headless {
        match onto_service(&paths, &args.data) {
            Ok(Some(socket)) => {
                *start::START.lock().unwrap() = Some(start::Start {
                    ui_file: paths.config_file.with_file_name("ui.json"),
                    service: start::Backing::Service { socket },
                    instance: None,
                    open_newest: args.shot || args.open_newest,
                    open_file: args.open_file.clone(),
                    send: args.send.clone(),
                    attach: args.attach.clone(),
                    problem: None,
                });
                run_window();
            }
            Ok(None) => {}
            Err(message) => {
                log::warn!("{message}");
                problem = Some(message);
            }
        }
    }
    let mut profile = None;
    let request = match &args.add_project {
        Some(target) => {
            if let Err(message) = add_project::check_machine(&paths.config_file, target) {
                eprintln!("{message}");
                std::process::exit(1);
            }
            if let Some(name) = &args.add_project_in {
                match add_project::profile_named(&paths.config_file, name) {
                    Ok(id) => profile = Some(id),
                    Err(message) => {
                        eprintln!("{message}");
                        std::process::exit(1);
                    }
                }
            }
            instance::Request::add_project(&target.machine, &target.path, profile)
        }
        None => instance::Request::show(),
    };
    // One Kapelle per data folder: a second one hands its request to the first and exits.
    let listener = match instance::claim(&instance_name(&paths.data_dir), &request) {
        instance::Claim::First(listener) => listener,
        instance::Claim::Running => {
            match &args.add_project {
                Some(target) => println!(
                    "Asked the Kapelle running on this data to add {}:{}; it shows the project, or what went wrong, in its window, or in its log if it has none. (A Kapelle older than 0.5.1 ignores this; restart it.)",
                    target.machine, target.path
                ),
                None => log::info!("Kapelle is already running on this data; showing it"),
            }
            std::process::exit(0);
        }
    };
    let config = Config::load(&paths.config_file);
    let claude = args.claude.or_else(|| config.claude_path.clone()).unwrap_or_else(|| "claude".into());
    let codex = args.codex.or_else(|| config.codex_path.clone()).unwrap_or_else(|| "codex".into());
    let antigravity_bin = args.antigravity.or_else(|| config.antigravity_path.clone()).unwrap_or_else(|| "agy".into());
    // Codex's and Antigravity's shared processes live as long as an idle agent does.
    let idle = std::time::Duration::from_secs(u64::from(config.idle_close_minutes.max(1)) * 60);
    // The model catalog of Codex's process for projects on another machine goes beside the sockets.
    let codex = CodexAdapter::new(codex).idle(idle).catalog(paths.runtime_dir.join("codex-models.json"));
    let antigravity = AntigravityAdapter::new(antigravity_bin.clone()).idle(idle);
    let ui_file = paths.config_file.with_file_name("ui.json");
    // The plan's usage, shared with the Claude Usage widget: none without a runtime folder.
    let usage = kapelle_core::usage::SharedPaths::default_place().zip(std::env::var_os("HOME").map(std::path::PathBuf::from)).map(|(shared, home)| kapelle_core::usage::Fetcher {
        shared,
        credentials: home.join(".claude/.credentials.json"),
        curl: "curl".into(),
        claude: claude.clone(),
    });
    let secrets = kapelle_core::secrets::dir_for(&paths);
    let service = ServiceConfig {
        paths,
        adapters: vec![Arc::new(ClaudeAdapter::new(claude)) as Arc<dyn Adapter>, Arc::new(codex) as Arc<dyn Adapter>, Arc::new(antigravity) as Arc<dyn Adapter>],
        clock: Arc::new(SystemClock),
        timings: Timings::default(),
        t3_home: kapelle_core::t3::default_home(),
        dialer: kapelle_core::service::ssh_dialer(),
        bridge_program: std::env::current_exe().unwrap_or_else(|err| {
            log::warn!("couldn't tell which program this is, for Claude Code to start as the kapelle tools: {err}");
            "kapelle".into()
        }),
        usage,
        secrets,
        waypipe: "waypipe".into(),
        unit: kapelle_core::service::unit::Unit::for_user(std::env::current_exe().unwrap_or_else(|_| "kapelle".into()), &args.data),
        machine_starter: windowless::machine_starter(&args.data).map(Arc::from).map_err(|err| log::warn!("paired computers can't start this computer's service: {err}")).ok(),
        window_socket: None,
    };
    if let Some(target) = args.add_project {
        // Nothing of Qt is touched, and no agent is asked what it offers.
        let service = ServiceConfig { adapters: Vec::new(), usage: None, ..service };
        match add_project::alone(service, listener, target, profile) {
            Ok(added) => {
                println!("{added}");
                std::process::exit(0);
            }
            Err(message) => {
                eprintln!("{message}");
                std::process::exit(1);
            }
        }
    }
    if args.headless {
        // Nothing of Qt is touched from here on; windows open onto it.
        let window_socket = Some(service.paths.window_socket());
        headless(ServiceConfig { window_socket, ..service }, listener);
    }
    *start::START.lock().unwrap() = Some(start::Start {
        ui_file,
        service: start::Backing::Local(service),
        instance: Some(listener),
        open_newest: args.shot || args.open_newest,
        open_file: args.open_file,
        send: args.send,
        attach: args.attach,
        problem,
    });
    run_window();
}

/// The socket of the service this start is to be a window onto: one running, or the user unit's
/// once started, when "Keep running without a window" is on. `Ok(None)`: none, the window runs
/// its own; `Err`: the unit didn't start, and why. A window open onto it already is raised
/// instead, and this start ends.
fn onto_service(paths: &Paths, data: &str) -> Result<Option<PathBuf>, String> {
    use kapelle_core::local::client::{Look, look};
    let socket = paths.window_socket();
    let token = instance::activation_token();
    let mut looked = look(&socket, token.clone());
    if looked == Look::Absent {
        let config = Config::load(&paths.config_file);
        let program = std::env::current_exe().unwrap_or_else(|_| "kapelle".into());
        let Some(unit) = config.keep_running.then(|| kapelle_core::service::unit::Unit::for_user(program, data)).flatten().filter(|unit| unit.file().exists()) else {
            return Ok(None);
        };
        let name = kapelle_core::service::unit::name(data);
        log::info!("starting {name}, for Kapelle to run without its window");
        let started = std::process::Command::new(&unit.systemctl).args(["--user", "start", &name]).output();
        match started {
            Ok(output) if output.status.success() => {}
            Ok(output) => return Err(format!("Kapelle couldn't start {name}, so it runs in this window: {}", String::from_utf8_lossy(&output.stderr).trim())),
            Err(err) => return Err(format!("Kapelle couldn't run systemctl to start {name}, so it runs in this window: {err}")),
        }
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while looked == Look::Absent && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(100));
            looked = look(&socket, token.clone());
        }
    }
    match looked {
        Look::Raised => {
            log::info!("Kapelle runs on this data with a window open; showing it");
            std::process::exit(0);
        }
        Look::There => Ok(Some(socket)),
        Look::Absent => Err("Kapelle's service started but didn't take windows in time, so Kapelle runs in this window.".into()),
    }
}

/// Returns once the process `pid` has ended (an ended one not yet reaped counts), or after `limit`.
fn wait_for_exit(pid: i32, limit: std::time::Duration) {
    let until = std::time::Instant::now() + limit;
    let running = || {
        std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
            // The state follows the command's closing parenthesis.
            stat.rsplit_once(')').is_some_and(|(_, rest)| !rest.trim_start().starts_with(['Z', 'X']))
        })
    };
    while running() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// Runs the window on what `start::START` holds, until it closes; then exits.
fn run_window() -> ! {
    if ZAX.load(std::sync::atomic::Ordering::Relaxed) {
        zwin::run();
    }
    // No Qt Quick Controls style is picked here or in the QML: the
    // platform's wins, which on Plasma is Breeze.
    let mut app = QApp::new();
    // The same files twice: compiled (see `qml_cache` and `build.rs`'s
    // `QML_DIRS`) and as source.
    qml_cache::register();
    qtbridge::include_bytes_qml!("qml", "kapelle");
    qtbridge::include_bytes_qml!("icons/kapelle.svg", "kapelle");
    qtbridge::include_bytes_qml!("icons/claude.svg", "kapelle");
    qtbridge::include_bytes_qml!("icons/codex.svg", "kapelle");
    qtbridge::include_bytes_qml!("icons/antigravity.svg", "kapelle");
    ffi::set_app_icon();
    ffi::take_cursor_blink();
    composer_style::register();
    app.application_name("kapelle").register::<ui::Backend>().load_qml_from_file("qrc:/kapelle/qml/Main.qml");
    let code = app.run();
    // Dropping the app tears down QML and with it the backend, which stops
    // the service and its agents before we exit.
    drop(app);
    std::process::exit(code);
}

/// `--headless`: the service alone, until a signal says to stop, or a window onto it does.
/// Another Kapelle started on the data can ask it to add a project (`--add-project`); windows
/// open onto it at its window socket.
fn headless(config: ServiceConfig, instance: instance::Listener) -> ! {
    // The adds asked for, followed in the service's events: with no window, the log says how they went.
    let wait = add_project::wait(config.timings.ask_wait);
    let watch = Arc::new(Mutex::new(add_project::Watch::new(wait)));
    let wake = prepare_wake();
    let sink = {
        let watch = watch.clone();
        Arc::new(move |event: Event| {
            log::debug!("{event:?}");
            watch.lock().unwrap().event(&event).into_iter().for_each(add_project::log);
            // A window asked it to stop: the service ends by itself after this.
            if let Event::Stopping { restart } = event {
                RESTART.store(restart, std::sync::atomic::Ordering::Relaxed);
                on_signal(0);
            }
        })
    };
    let service = match kapelle_core::service::spawn(config, sink) {
        Ok(service) => Arc::new(Mutex::new(Some(service))),
        Err(err) => {
            eprintln!("error: {err}");
            std::process::exit(1);
        }
    };
    let asked = service.clone();
    instance.serve(move |request| match request {
        // There is no window to show to a Kapelle started again; it still learns that this one runs.
        instance::Request::Show { .. } => log::info!("another Kapelle was started on this data; this one has no window to show"),
        instance::Request::AddProject { machine, path, profile, .. } => {
            log::info!("another Kapelle asks to add {machine}:{path}");
            watch.lock().unwrap().asked(add_project::Target { machine: machine.clone(), path: path.clone() }, SystemClock.now());
            if let Some(service) = &*asked.lock().unwrap() {
                service.send(Command::AddProject { path: path.into(), profile, machine: Some(machine) });
            }
            // One that isn't done in time is given up, not kept for as long as this runs.
            let watch = watch.clone();
            std::thread::spawn(move || {
                std::thread::sleep(wait);
                watch.lock().unwrap().expire(SystemClock.now()).into_iter().for_each(add_project::log);
            });
        }
    });
    log::info!("running without a window; Ctrl+C stops it");
    wait_for_wake(wake);
    // Stops the agents and waits for them; the listener can't send it more meanwhile.
    let service = service.lock().unwrap().take();
    drop(service);
    if RESTART.load(std::sync::atomic::Ordering::Relaxed) {
        restart();
    }
    std::process::exit(0);
}

/// Set when a window asked the service to restart.
static RESTART: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Runs this program again in this process, as it was started: the program now on disk (an
/// update's), with this one's arguments. File descriptors are close-on-exec, the instance's and
/// the window socket's included, so the new one claims them afresh.
fn restart() -> ! {
    use std::os::unix::process::CommandExt;
    let mut args = std::env::args_os();
    let program = args.next().unwrap_or_else(|| "kapelle".into());
    log::info!("restarting as {}", program.to_string_lossy());
    let err = std::process::Command::new(&program).args(args).exec();
    eprintln!("error: couldn't start Kapelle again: {err}");
    std::process::exit(1);
}

/// Where the signal handler writes, to wake `wait_for_signal`.
static WAKE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

extern "C" fn on_signal(_signal: libc::c_int) {
    let pipe = WAKE.load(std::sync::atomic::Ordering::Relaxed);
    // SAFETY: `write` may be called from a signal handler; the pipe stays open.
    unsafe { libc::write(pipe, [1u8].as_ptr().cast(), 1) };
}

/// Makes the pipe that SIGINT, SIGTERM and a window's stop write to, and takes the signals:
/// its reading end, or `None` if it couldn't be made.
fn prepare_wake() -> Option<libc::c_int> {
    let mut pipe = [0 as libc::c_int; 2];
    // SAFETY: plain calls on file descriptors of our own. Close-on-exec, so
    // that the agents don't inherit the pipe; handlers aren't inherited
    // across exec either, so a signal still ends an agent as usual.
    unsafe {
        if libc::pipe2(pipe.as_mut_ptr(), libc::O_CLOEXEC) != 0 {
            log::error!("couldn't wait for a signal; stopping");
            return None;
        }
        WAKE.store(pipe[1], std::sync::atomic::Ordering::Relaxed);
        let handler = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
        libc::signal(libc::SIGINT, handler);
        libc::signal(libc::SIGTERM, handler);
    }
    Some(pipe[0])
}

/// Returns once the pipe of `prepare_wake` was written to.
fn wait_for_wake(pipe: Option<libc::c_int>) {
    let Some(pipe) = pipe else { return };
    let mut byte = [0u8];
    // SAFETY: reading one byte from our own pipe.
    unsafe {
        while libc::read(pipe, byte.as_mut_ptr().cast(), 1) < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {}
    }
}

/// `--seed-demo`: a project "demo" on the current folder, with made-up
/// threads, for pictures and measurements.
fn seed_demo(paths: &Paths, items: usize) -> ! {
    let folder = std::env::current_dir().unwrap_or_else(|_| ".".into());
    let seeded = Store::open(&paths.database())
        .and_then(|store| kapelle_core::demo::seed(&store, SystemClock.now(), items, &folder));
    match seeded {
        Ok(_) => std::process::exit(0),
        Err(err) => {
            eprintln!("error: {err}");
            std::process::exit(1);
        }
    }
}

/// `--seed-pc <ssh command>`: the machine "PC" in the config, reached with
/// `ssh_command`, and a project there with jobs running, for pictures and
/// `tools/qml-smoke.sh`. Only into new data (`data`), never the default: one
/// with a database or a config already is someone's, and its machines are
/// left alone.
fn seed_pc(paths: &Paths, data: &str, ssh_command: &str) -> ! {
    if data == "default" {
        eprintln!("error: --seed-pc puts made-up data in, so never into the default data; give --data a new name.");
        std::process::exit(2);
    }
    if let Some(there) = [paths.database(), paths.config_file.clone()].into_iter().find(|file| file.exists()) {
        eprintln!("error: --seed-pc puts made-up data in, so only into new data; the data \"{data}\" has {} already. Give --data a new name.", there.display());
        std::process::exit(2);
    }
    let machine = kapelle_core::model::Id::new();
    let config = Config {
        ssh_command: ssh_command.into(),
        machines: vec![MachineConfig { name: "PC".into(), ssh: "pc".into(), profile: None, id: Some(machine), paired: None }],
        ..Config::default()
    };
    let seeded = config
        .save(&paths.config_file)
        .map_err(|err| err.to_string())
        .and_then(|()| Store::open(&paths.database()).map_err(|err| err.to_string()))
        .and_then(|store| kapelle_core::demo::seed_pc(&store, SystemClock.now(), machine).map_err(|err| err.to_string()));
    match seeded {
        Ok(_) => std::process::exit(0),
        Err(err) => {
            eprintln!("error: {err}");
            std::process::exit(1);
        }
    }
}

/// `--seed-t3 <dir>`: a T3 Code home with made-up chats, to import from
/// with `T3CODE_HOME=<dir>` (pictures, `tools/qml-smoke.sh`).
fn seed_t3(dir: &std::path::Path) -> ! {
    match kapelle_core::demo::seed_t3(dir) {
        Ok(()) => std::process::exit(0),
        Err(err) => {
            eprintln!("error: {err}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn after_waits_for_a_pid() {
        let mut child = std::process::Command::new("sleep").arg("0.3").spawn().unwrap();
        let pid = child.id() as i32;
        let started = std::time::Instant::now();
        // Not reaped yet when it ends: it counts as ended all the same.
        wait_for_exit(pid, std::time::Duration::from_secs(5));
        assert!(started.elapsed() >= std::time::Duration::from_millis(250), "returned while it ran");
        assert!(started.elapsed() < std::time::Duration::from_secs(4), "waited on an ended one");
        child.wait().unwrap();
        let started = std::time::Instant::now();
        wait_for_exit(pid, std::time::Duration::from_secs(5));
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
    }
}
