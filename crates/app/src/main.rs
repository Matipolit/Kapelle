mod instance;
mod qml_cache;
mod ui;

use std::path::PathBuf;
use std::sync::Arc;

use kapelle_core::agent::Adapter;
use kapelle_core::agent::claude::ClaudeAdapter;
use kapelle_core::config::{Config, Paths};
use kapelle_core::service::{Clock, ServiceConfig, SystemClock, Timings};
use kapelle_core::store::Store;
use qtbridge::QApp;

const USAGE: &str = "\
kapelle - a desktop app for working with coding agents

Usage: kapelle [options]

Options:
  --profile <name>   Separate projects, threads and settings, side by side
                     (default: \"default\")
  --claude <path>    The Claude Code program to run, for this start only
                     (default: the config's, or `claude` on PATH)
  -h, --help         Show this help

Set RUST_LOG=debug for verbose logs.";

struct Args {
    profile: String,
    claude: Option<PathBuf>,
    /// `--seed-demo [N]`: put a made-up project into the profile and exit.
    seed_demo: Option<usize>,
    /// `--shot <file>`: Main.qml takes the picture; here it only means the
    /// newest thread is opened for it.
    shot: bool,
    /// `--open-file <target>`: with `--shot`, that file in the reader.
    open_file: Option<String>,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args { profile: "default".into(), claude: None, seed_demo: None, shot: false, open_file: None };
    let mut it = std::env::args().skip(1).peekable();
    while let Some(arg) = it.next() {
        let mut value = |flag: &str| it.next().ok_or_else(|| format!("{flag} needs a value"));
        match arg.as_str() {
            "--profile" => {
                args.profile = value("--profile")?;
                let plain = !args.profile.is_empty() && args.profile.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_');
                if !plain {
                    return Err("a profile's name is letters, digits, - and _".into());
                }
            }
            "--claude" => args.claude = Some(value("--claude")?.into()),
            "--seed-demo" => {
                let count = it.next_if(|next| next.parse::<usize>().is_ok()).and_then(|next| next.parse().ok());
                args.seed_demo = Some(count.unwrap_or(40));
            }
            "--shot" => {
                value("--shot")?;
                args.shot = true;
            }
            "--shot-delay" => {
                value("--shot-delay")?;
            }
            "--open-file" => args.open_file = Some(value("--open-file")?),
            // Main.qml opens the settings page (for pictures).
            "--settings" => {}
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            other => return Err(format!("unknown option {other}")),
        }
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
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let args = match parse_args() {
        Ok(args) => args,
        Err(err) => {
            eprintln!("error: {err}\n\n{USAGE}");
            std::process::exit(2);
        }
    };
    let paths = Paths::for_profile(&args.profile);
    if let Some(items) = args.seed_demo {
        seed_demo(&paths, items);
    }
    // One Kapelle per data folder: a second one shows the first and exits.
    let listener = match instance::claim(&instance_name(&paths.data_dir)) {
        instance::Claim::First(listener) => listener,
        instance::Claim::Running => {
            log::info!("Kapelle is already running with this profile; showing it");
            std::process::exit(0);
        }
    };
    let claude = args.claude.or_else(|| Config::load(&paths.config_file).claude_path).unwrap_or_else(|| "claude".into());
    *ui::START.lock().unwrap() = Some(ui::Start {
        ui_file: paths.config_file.with_file_name("ui.json"),
        service: ServiceConfig {
            paths,
            adapters: vec![Arc::new(ClaudeAdapter::new(claude)) as Arc<dyn Adapter>],
            clock: Arc::new(SystemClock),
            timings: Timings::default(),
        },
        instance: listener,
        open_newest: args.shot,
        open_file: args.open_file,
    });

    // No Qt Quick Controls style is picked here or in the QML: the
    // platform's wins, which on Plasma is Breeze.
    let mut app = QApp::new();
    // The same files twice: compiled (see `qml_cache` and `build.rs`'s
    // `QML_DIRS`) and as source.
    qml_cache::register();
    qtbridge::include_bytes_qml!("qml", "kapelle");
    app.application_name("kapelle").register::<ui::Backend>().load_qml_from_file("qrc:/kapelle/qml/Main.qml");
    let code = app.run();
    // Dropping the app tears down QML and with it the backend, which stops
    // the service and its agents before we exit.
    drop(app);
    std::process::exit(code);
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
