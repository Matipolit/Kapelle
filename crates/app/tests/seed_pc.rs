//! `kapelle --seed-pc <ssh command>`: made-up data for pictures and the smoke run, put only into
//! data that is new, so a real config and its machines are never rewritten.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use kapelle_core::store::Store;

struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    fn new() -> Env {
        Env { dir: tempfile::tempdir().unwrap() }
    }

    fn config_file(&self) -> PathBuf {
        self.dir.path().join("config/kapelle/profiles/t/config.json")
    }

    fn database(&self) -> PathBuf {
        self.dir.path().join("data/kapelle/profiles/t/kapelle.sqlite")
    }

    fn seed(&self, ssh_command: &str) -> Output {
        self.seed_with(&["--data", "t", "--seed-pc", ssh_command])
    }

    fn seed_with(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_kapelle"))
            .args(args)
            .env("XDG_DATA_HOME", self.dir.path().join("data"))
            .env("XDG_CONFIG_HOME", self.dir.path().join("config"))
            .env("XDG_RUNTIME_DIR", self.dir.path())
            .env_remove("RUST_LOG")
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn render_projects(database: &Path) -> usize {
    Store::open(database).unwrap().projects().unwrap().iter().filter(|project| project.title == "render").count()
}

#[test]
fn new_data_is_seeded_with_its_pc() {
    let env = Env::new();
    let output = env.seed("false");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let config: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(env.config_file()).unwrap()).unwrap();
    assert_eq!(config["sshCommand"], "false");
    assert_eq!((config["machines"][0]["name"].as_str(), config["machines"][0]["ssh"].as_str()), (Some("PC"), Some("pc")));
    assert!(config["machines"][0]["id"].is_string());
    assert_eq!(render_projects(&env.database()), 1);
}

#[test]
fn data_in_use_is_left_alone() {
    // Seeded once: its database is there now.
    let env = Env::new();
    assert_eq!(env.seed("false").status.code(), Some(0));
    let config = std::fs::read(env.config_file()).unwrap();
    let output = env.seed("other-ssh");
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("\"t\""), "{}", stderr(&output));
    assert_eq!(std::fs::read(env.config_file()).unwrap(), config);
    assert_eq!(render_projects(&env.database()), 1);

    // A config of its own, with a real machine, and no database yet.
    let env = Env::new();
    std::fs::create_dir_all(env.config_file().parent().unwrap()).unwrap();
    let config = br#"{"sshCommand": "ssh", "machines": [{"name": "PC", "ssh": "me@pc", "id": "6f1c0f3e-0000-4000-8000-000000000001"}]}"#;
    std::fs::write(env.config_file(), config).unwrap();
    let output = env.seed("false");
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert_eq!(std::fs::read(env.config_file()).unwrap(), config);
    assert!(!env.database().exists());
}

#[test]
fn the_default_data_is_never_seeded() {
    for args in [&["--seed-pc", "false"][..], &["--data", "default", "--seed-pc", "false"], &["--seed-pc", "false", "--data", "default"]] {
        let env = Env::new();
        let output = env.seed_with(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {}", stderr(&output));
        assert_eq!(stderr(&output), "error: --seed-pc puts made-up data in, so never into the default data; give --data a new name.\n", "{args:?}");
        // Nothing was written.
        assert!(!env.dir.path().join("config").exists() && !env.dir.path().join("data").exists(), "{args:?}");
    }
}
