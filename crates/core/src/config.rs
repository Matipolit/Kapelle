//! Where Kapelle keeps things, and its settings as the config file holds them.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::{Id, ModelChoice, PermissionMode};
use crate::profiles::Profile;

/// The database is `data_dir/kapelle.sqlite`.
#[derive(Clone, Debug, PartialEq)]
pub struct Paths {
    pub data_dir: PathBuf,
    pub config_file: PathBuf,
    /// Where the service's socket and lock are: private to the user, and gone with the session.
    pub runtime_dir: PathBuf,
}

pub const DATABASE_FILE: &str = "kapelle.sqlite";

impl Paths {
    /// The data named `name` (`--data`): `default` lives in
    /// `~/.local/share/kapelle` and `~/.config/kapelle`; any other in
    /// `profiles/<name>` under each, side by side (the folder kept from when
    /// `--data` was `--profile`). The runtime folder is
    /// `$XDG_RUNTIME_DIR/kapelle/<name>`.
    pub fn for_data(name: &str) -> Paths {
        Paths::for_data_in(name, dirs::runtime_dir())
    }

    /// Like `for_data`, with the base of the runtime folder given; `None`: `data_dir/run`.
    pub fn for_data_in(name: &str, runtime_base: Option<PathBuf>) -> Paths {
        let profile = name;
        let place = |base: Option<PathBuf>| {
            let dir = base.unwrap_or_else(|| PathBuf::from(".")).join("kapelle");
            if profile == "default" { dir } else { dir.join("profiles").join(profile) }
        };
        let data_dir = place(dirs::data_dir());
        let runtime_dir = match runtime_base {
            Some(base) => base.join("kapelle").join(profile),
            None => data_dir.join("run"),
        };
        Paths { data_dir, config_file: place(dirs::config_dir()).join("config.json"), runtime_dir }
    }

    pub fn database(&self) -> PathBuf {
        self.data_dir.join(DATABASE_FILE)
    }

    /// Where scratch chats' folders are made, one each.
    pub fn scratch_dir(&self) -> PathBuf {
        self.data_dir.join("scratch")
    }

    /// Where images pasted into messages are kept.
    pub fn pasted_dir(&self) -> PathBuf {
        self.data_dir.join("pasted")
    }

    /// Where files attached to messages are kept, a folder for each thread.
    pub fn attached_dir(&self) -> PathBuf {
        self.data_dir.join("attached")
    }

    /// The folder Claude Code is started in for a project on another machine: a stand-in, as the
    /// project's folder isn't on this computer. Kept for the project's life.
    pub fn stand_in(&self, project: Id) -> PathBuf {
        self.data_dir.join("remote").join(project.to_string())
    }

    /// Where files attached to imported chats are kept, a folder each.
    pub fn imported_dir(&self) -> PathBuf {
        self.data_dir.join("imported")
    }

    /// The socket the service listens on, for the ssh link to reach.
    pub fn remote_socket(&self) -> PathBuf {
        self.runtime_dir.join("remote.sock")
    }

    /// The socket a service without a window listens on for windows on this computer
    /// (`crate::local`).
    pub fn window_socket(&self) -> PathBuf {
        self.runtime_dir.join("window.sock")
    }

    /// The socket the service listens on for `kapelle --mcp-bridge`, Claude Code's way to the
    /// `kapelle` tools.
    pub fn mcp_socket(&self) -> PathBuf {
        self.runtime_dir.join("mcp.sock")
    }

    /// What `kapelle --usage-hook` told each Claude session of its limits, a file per session.
    pub fn usage_said(&self) -> PathBuf {
        self.runtime_dir.join("usage-said")
    }

    /// Held by the running service, so only one runs per data (`--data`).
    pub fn remote_lock(&self) -> PathBuf {
        self.runtime_dir.join("remote.lock")
    }

    /// The service's own database, apart from the app's.
    pub fn remote_database(&self) -> PathBuf {
        self.data_dir.join("remote.sqlite")
    }

    /// The folder with one log per job.
    pub fn job_logs(&self) -> PathBuf {
        self.data_dir.join("jobs")
    }

    /// Written by the service each time a job of its has started, for the app to look at the jobs.
    pub fn jobs_started(&self) -> PathBuf {
        self.job_logs().with_file_name(crate::machine::server::jobs::STARTED_FILE)
    }

    /// The folder with each tool session's shell folder, a `<session>.cwd` file each.
    pub fn remote_shells(&self) -> PathBuf {
        self.data_dir.join("remote-shells")
    }
}

/// Creates the folder (and its parents) and makes it readable by the user alone, also when it existed.
pub fn ensure_private_dir(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
}

/// A machine with a Kapelle service the user can reach over ssh.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MachineConfig {
    pub name: String,
    /// What ssh is given to reach it: a host from `~/.ssh/config`, or `user@host`.
    pub ssh: String,
    /// The data (`--data`) to use on that machine; `None`: `default`. Named
    /// `profile` from before `--data` was called that, in the file too.
    pub profile: Option<String>,
    /// The service's id, once seen; `None` until the first connection.
    pub id: Option<Id>,
    /// The paired computer with this key is the same: reached the paired way first, and over
    /// ssh (when `ssh` isn't empty) when that can't be had.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paired: Option<crate::access::Key>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    /// `None`: `claude` on `PATH`.
    pub claude_path: Option<PathBuf>,
    /// `None`: `codex` on `PATH`.
    pub codex_path: Option<PathBuf>,
    /// `None`: `agy` on `PATH`.
    pub antigravity_path: Option<PathBuf>,
    /// 0: threads don't settle by themselves.
    pub auto_settle_days: u32,
    /// How long an agent's process is kept with nothing to do.
    pub idle_close_minutes: u32,
    pub default_model: ModelChoice,
    pub default_permission_mode: PermissionMode,
    /// `None`: titles are the first line of the first message.
    pub title_model: Option<ModelChoice>,
    /// The chat's text size in points; `None`: the system's.
    pub text_size: Option<u32>,
    /// Whether the sidebar's usage meter shows Claude's, Codex's, and Antigravity's limits.
    pub show_claude_usage: bool,
    pub show_codex_usage: bool,
    pub show_antigravity_usage: bool,
    pub machines: Vec<MachineConfig>,
    /// The program that runs ssh.
    pub ssh_command: String,
    /// Groups of projects, the first where those in none are
    /// (`crate::profiles`); none: one group, as before profiles.
    pub profiles: Vec<Profile>,
    /// Other Kapelles and the Android app driving this one (`crate::access`).
    pub remote_access: RemoteAccessConfig,
    /// Other Kapelles this one can open as a client.
    pub remote_hosts: Vec<RemoteHost>,
    /// "Keep running without a window": its user unit is enabled (`service::unit`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub keep_running: bool,
}

/// Whether, and where, this Kapelle takes clients, and which.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteAccessConfig {
    pub enabled: bool,
    /// `host:port` to take direct connections on; `None`: none.
    pub listen: Option<String>,
    /// `host:port` of a relay to be reachable through; `None`: none.
    pub relay: Option<String>,
    /// The relay's password, if it wants one of the hosts it registers.
    pub relay_password: Option<String>,
    /// The clients let in.
    pub devices: Vec<Device>,
    /// The computers removed whose jobs still run here (`service::jobs_here`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub departed: Vec<Departed>,
}

/// A computer that is no longer paired, listed until the jobs it started here have ended.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Departed {
    pub name: String,
    pub key: crate::access::Key,
    pub id: Id,
}

impl RemoteAccessConfig {
    /// How another Kapelle can reach this one, as its pairing link would say: `None` when it
    /// takes no clients.
    pub fn reach(&self) -> Option<crate::access::Reach> {
        if !self.enabled {
            return None;
        }
        let link = crate::access::pairing::host_link(crate::access::Key([0; 32]), "", self, "");
        (!link.direct.is_empty() || link.relay.is_some()).then_some(crate::access::Reach { direct: link.direct, relay: link.relay })
    }
}

impl Default for RemoteAccessConfig {
    fn default() -> RemoteAccessConfig {
        RemoteAccessConfig { enabled: false, listen: Some(format!("0.0.0.0:{}", crate::access::DEFAULT_PORT)), relay: None, relay_password: None, devices: Vec::new(), departed: Vec::new() }
    }
}

/// What a paired key may do on the computer that keeps it: the three switches of Settings →
/// Computers. Off by default.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Allows {
    /// See and steer threads: a phone's, and a project "on PC"'s.
    pub steer: bool,
    /// Use files and run commands, anywhere this user can.
    pub files: bool,
    /// Add projects (this computer's usage): add, rename, colour and remove them.
    pub projects: bool,
}

impl Allows {
    /// What a phone needs, and what a new key is given unless the pairing said otherwise.
    pub const PHONE: Allows = Allows { steer: true, files: false, projects: true };

    /// Whether it may do anything at all.
    pub fn any(&self) -> bool {
        self.steer || self.files || self.projects
    }
}

/// What a device paired before the switches may do: what a phone needs. It could change
/// settings too; that alone it loses.
fn legacy_allows() -> Allows {
    Allows::PHONE
}

/// A client paired with this Kapelle.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub name: String,
    pub key: crate::access::Key,
    /// When it paired, in unix seconds.
    #[serde(default)]
    pub paired: i64,
    /// What it may do here.
    #[serde(default = "legacy_allows")]
    pub may: Allows,
    /// Another computer's Kapelle, not a phone.
    #[serde(default)]
    pub computer: bool,
    /// Its service's id, once it used this computer's files and commands: whose the jobs are that
    /// it started here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Id>,
}

/// Another Kapelle this one can drive.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteHost {
    pub name: String,
    pub key: crate::access::Key,
    /// Addresses to try first, `host:port`.
    #[serde(default)]
    pub direct: Vec<String>,
    /// Its relay, `host:port`.
    #[serde(default)]
    pub relay: Option<String>,
    /// Its service's id (`Store::machine`), as its welcome said: the same as an ssh machine's
    /// when both are one computer.
    #[serde(default)]
    pub id: Option<Id>,
    /// What it lets this computer do there, as it last said.
    #[serde(default)]
    pub allows: Option<Allows>,
}

impl Config {
    /// Keeps `host`, just paired with, in place of one with its key or its name. Its key is
    /// kept as a device too, a computer that may do nothing here until switched on (`now`:
    /// unix seconds).
    pub fn keep_paired_host(&mut self, host: RemoteHost, now: i64) {
        self.remote_hosts.retain(|known| known.key != host.key && known.name != host.name);
        if !self.remote_access.devices.iter().any(|device| device.key == host.key) {
            self.remote_access.devices.push(Device { name: host.name.clone(), key: host.key, paired: now, may: Allows::default(), computer: true, id: None });
        }
        self.remote_hosts.push(host);
    }

    /// A missing file, or one that can't be read as a config, gives the
    /// defaults; the file is left as it is.
    pub fn load(path: &Path) -> Config {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Config::default(),
            Err(err) => {
                log::warn!("couldn't read {}: {err}; using the defaults", path.display());
                return Config::default();
            }
        };
        serde_json::from_str(&text).unwrap_or_else(|err| {
            log::warn!("{} isn't a config Kapelle can read ({err}); using the defaults", path.display());
            Config::default()
        })
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut text = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        text.push('\n');
        write_replacing(path, &text)
    }

    /// Writes the id a machine answered with into the file, beside the rest
    /// of what is there, this Kapelle's or a later one's: the machine named
    /// `name` gets it if it has none. With no file, the whole config is
    /// written; one that can't be read as JSON is left as it is.
    pub fn save_machine_id(&self, path: &Path, name: &str, id: Id) -> io::Result<()> {
        self.write_machine_id(path, name, id, false)
    }

    /// As `save_machine_id`, the machine named `name` getting `id` also in place of the one it
    /// has: it is taken as the computer that answers there now. A file without that machine is
    /// an error (`NotFound`): what follows the new id would go on without it.
    pub fn replace_machine_id(&self, path: &Path, name: &str, id: Id) -> io::Result<()> {
        self.write_machine_id(path, name, id, true)
    }

    fn write_machine_id(&self, path: &Path, name: &str, id: Id, replacing: bool) -> io::Result<()> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return self.save(path),
            Err(err) => return Err(err),
        };
        let mut file: serde_json::Value = serde_json::from_str(&text)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, format!("{} isn't a config Kapelle can read ({err})", path.display())))?;
        let machines = file.get_mut("machines").and_then(serde_json::Value::as_array_mut);
        let machine = machines.and_then(|machines| machines.iter_mut().find(|machine| machine["name"] == name)).and_then(serde_json::Value::as_object_mut);
        let Some(machine) = machine else {
            return if replacing { Err(io::Error::new(io::ErrorKind::NotFound, format!("{} has no machine named {name}", path.display()))) } else { Ok(()) };
        };
        if !replacing && !machine.get("id").is_none_or(serde_json::Value::is_null) {
            return Ok(());
        }
        machine.insert("id".into(), serde_json::to_value(id).map_err(io::Error::other)?);
        let mut text = serde_json::to_string_pretty(&file).map_err(io::Error::other)?;
        text.push('\n');
        write_replacing(path, &text)
    }
}

/// Replaces the file at `path` (through a symlink, which stays) with `text` by a rename, so a crash
/// part way leaves the old file or the new one, never one cut short that would load as the
/// defaults. The file keeps its mode; missing folders are made.
fn write_replacing(path: &Path, text: &str) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let parent = target.parent().unwrap_or(Path::new("/"));
    std::fs::create_dir_all(parent)?;
    let mode = std::fs::metadata(&target).ok().map(|meta| meta.permissions().mode() & 0o7777);
    let name = target.file_name().map(|name| name.to_string_lossy()).unwrap_or_default();
    let temp = parent.join(format!(".{name}.{}.kapelle", &Id::new().0.simple().to_string()[..8]));
    let mut file = std::fs::File::options().write(true).create_new(true).mode(mode.unwrap_or(0o666)).open(&temp)?;
    let written = (|| {
        file.write_all(text.as_bytes())?;
        if let Some(mode) = mode {
            // Past the umask, as the file had it.
            file.set_permissions(std::fs::Permissions::from_mode(mode))?;
        }
        file.sync_all()?;
        std::fs::rename(&temp, &target)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

impl Default for Config {
    fn default() -> Config {
        let choice = |model: &str, options: &[(&str, &str)]| ModelChoice {
            provider: "claude".into(),
            model: model.into(),
            options: options.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        };
        Config {
            claude_path: None,
            codex_path: None,
            antigravity_path: None,
            auto_settle_days: 7,
            idle_close_minutes: 10,
            default_model: choice("default", &[("effort", "high")]),
            default_permission_mode: PermissionMode::FullAccess,
            title_model: Some(choice("haiku", &[])),
            text_size: None,
            show_claude_usage: true,
            show_codex_usage: true,
            show_antigravity_usage: true,
            machines: Vec::new(),
            ssh_command: "ssh".into(),
            profiles: Vec::new(),
            remote_access: RemoteAccessConfig::default(),
            remote_hosts: Vec::new(),
            keep_running: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::choice;

    #[test]
    fn defaults_and_partial_files() {
        let c = Config::load(Path::new("/nonexistent/config.json"));
        assert_eq!((c.auto_settle_days, c.idle_close_minutes), (7, 10));
        assert_eq!(c.claude_path, None);
        assert_eq!(c.codex_path, None);
        assert_eq!(c.default_model, choice("claude", "default", &[("effort", "high")]));
        assert_eq!(c.default_permission_mode, PermissionMode::FullAccess);
        assert_eq!(c.title_model, Some(choice("claude", "haiku", &[])));

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        std::fs::write(&path, r#"{"titleModel": null, "autoSettleDays": 3}"#).unwrap();
        let c = Config::load(&path);
        assert_eq!(c.title_model, None);
        assert_eq!((c.auto_settle_days, c.idle_close_minutes), (3, 10));
        assert_eq!(c.default_permission_mode, PermissionMode::FullAccess);

        std::fs::write(&path, "not json {").unwrap();
        let c = Config::load(&path);
        assert_eq!(c.auto_settle_days, 7);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "not json {");
    }

    #[test]
    fn save_then_load_is_identity() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deep/er/config.json");
        let config = Config {
            claude_path: Some("/opt/claude".into()),
            codex_path: Some("/opt/codex".into()),
            antigravity_path: Some("/opt/agy".into()),
            auto_settle_days: 0,
            idle_close_minutes: 1,
            default_model: choice("claude", "opus", &[("effort", "max")]),
            default_permission_mode: PermissionMode::Ask,
            title_model: None,
            text_size: Some(14),
            show_claude_usage: false,
            show_codex_usage: true,
            show_antigravity_usage: false,
            machines: vec![MachineConfig { name: "PC".into(), ssh: "rtx".into(), profile: Some("dev".into()), id: None, paired: None }],
            ssh_command: "/usr/bin/ssh".into(),
            profiles: vec![Profile { id: Id::new(), name: "Work".into(), activity: Some("31a990ed".into()) }],
            remote_access: RemoteAccessConfig {
                enabled: true,
                listen: None,
                relay: Some("relay.example.org:47101".into()),
                relay_password: Some("hunter2".into()),
                devices: vec![Device { name: "Pixel".into(), key: crate::access::Identity::generate().key(), paired: 1_765_756_800, may: Allows { steer: true, files: true, projects: false }, computer: true, id: None }], departed: Vec::new(),
            },
            remote_hosts: vec![RemoteHost {
                name: "laptop".into(),
                key: crate::access::Identity::generate().key(),
                direct: vec!["192.168.1.20:47100".into()],
                relay: None,
                id: Some(Id::new()),
                allows: Some(Allows { steer: true, files: false, projects: false }),
            }],
            keep_running: true,
        };
        config.save(&path).unwrap();
        assert_eq!(Config::load(&path), config);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"idleCloseMinutes\""));
        // What an older Kapelle reads a machine's data by.
        assert!(text.contains("\"profile\": \"dev\""), "{text}");
    }

    #[test]
    fn a_device_of_today_keeps_what_it_could_do() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let key = crate::access::Identity::generate().key();
        std::fs::write(&path, format!(r#"{{"remoteAccess":{{"devices":[{{"name":"Pixel","key":"{key}"}}]}},"remoteHosts":[{{"name":"PC","key":"{key}"}}]}}"#)).unwrap();
        let config = Config::load(&path);
        let device = &config.remote_access.devices[0];
        assert_eq!(device.may, Allows { steer: true, files: false, projects: true });
        assert!(!device.computer);
        assert_eq!((config.remote_hosts[0].id, config.remote_hosts[0].allows), (None, None));
        config.save(&path).unwrap();
        assert_eq!(Config::load(&path), config);
        // What a new key is given unless told otherwise, and what nothing is.
        assert_eq!(Allows::PHONE, Allows { steer: true, files: false, projects: true });
        assert!(!Allows::default().any());
    }

    #[test]
    fn data_sits_side_by_side() {
        let default = Paths::for_data("default");
        assert!(default.data_dir.ends_with("kapelle"));
        assert!(default.config_file.ends_with("kapelle/config.json"));
        assert!(default.database().ends_with("kapelle/kapelle.sqlite"));
        let other = Paths::for_data("work");
        assert!(other.data_dir.ends_with("kapelle/profiles/work"));
        assert!(other.config_file.ends_with("kapelle/profiles/work/config.json"));
    }

    #[test]
    fn runtime_paths_per_data() {
        let run = PathBuf::from("/run/user/1000");
        let default = Paths::for_data_in("default", Some(run.clone()));
        assert_eq!(default.runtime_dir, run.join("kapelle/default"));
        assert_eq!(default.remote_socket(), run.join("kapelle/default/remote.sock"));
        assert_eq!(default.remote_lock(), run.join("kapelle/default/remote.lock"));
        assert_eq!(default.mcp_socket(), run.join("kapelle/default/mcp.sock"));
        let other = Paths::for_data_in("t", Some(run.clone()));
        assert_eq!(other.remote_socket(), run.join("kapelle/t/remote.sock"));
        assert!(other.remote_database().ends_with("kapelle/profiles/t/remote.sqlite"));
        assert!(other.job_logs().ends_with("kapelle/profiles/t/jobs"));
        let without = Paths::for_data_in("t", None);
        assert_eq!(without.runtime_dir, without.data_dir.join("run"));
    }

    #[test]
    fn private_dirs_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let fresh = dir.path().join("a/b");
        ensure_private_dir(&fresh).unwrap();
        assert_eq!(mode(&fresh), 0o700);
        let old = dir.path().join("old");
        std::fs::create_dir(&old).unwrap();
        std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o755)).unwrap();
        ensure_private_dir(&old).unwrap();
        assert_eq!(mode(&old), 0o700);
    }

    #[test]
    fn a_machine_id_is_saved_beside_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let (id, other) = (Id::new(), Id::new());
        let before = serde_json::json!({
            "textSize": 13,
            "later": [1, 2],
            "machines": [{"name": "PC", "ssh": "rtx", "extra": true}, {"name": "Lab", "ssh": "lab", "id": other}],
        });
        std::fs::write(&path, before.to_string()).unwrap();
        let config = Config::load(&path);
        config.save_machine_id(&path, "PC", id).unwrap();
        // A machine that has one keeps it; one not in the file is no change.
        config.save_machine_id(&path, "Lab", id).unwrap();
        config.save_machine_id(&path, "Gone", id).unwrap();
        let after: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let mut expected = before.clone();
        expected["machines"][0]["id"] = serde_json::to_value(id).unwrap();
        assert_eq!(after, expected);
        // Unreadable: left alone.
        std::fs::write(&path, "not json {").unwrap();
        assert!(config.save_machine_id(&path, "PC", id).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "not json {");
        // None yet: the whole config, as it is in memory.
        let fresh = dir.path().join("fresh/config.json");
        let mut config = Config::default();
        config.machines.push(MachineConfig { name: "PC".into(), ssh: "rtx".into(), profile: None, id: Some(id), paired: None });
        config.save_machine_id(&fresh, "PC", id).unwrap();
        assert_eq!(Config::load(&fresh), config);
    }

    #[test]
    fn a_machine_id_is_replaced_beside_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let (before, after) = (Id::new(), Id::new());
        let file = serde_json::json!({ "later": true, "machines": [{"name": "PC", "ssh": "rtx", "id": before, "extra": 1}, {"name": "Lab", "ssh": "lab"}] });
        std::fs::write(&path, file.to_string()).unwrap();
        let config = Config::load(&path);
        config.replace_machine_id(&path, "PC", after).unwrap();
        // One not in the file can't take it: the caller would think it written.
        assert_eq!(config.replace_machine_id(&path, "Gone", after).unwrap_err().kind(), io::ErrorKind::NotFound);
        let mut expected = file.clone();
        expected["machines"][0]["id"] = serde_json::to_value(after).unwrap();
        let read: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(read, expected);
    }

    #[test]
    fn saving_replaces_the_file_whole() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let names = |dir: &Path| {
            let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect();
            names.sort();
            names
        };
        let path = dir.path().join("config.json");
        std::fs::write(&path, "old, and longer than what replaces it").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        write_replacing(&path, "new").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(names(dir.path()), ["config.json"]);
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        // Through a link, the file it points at is replaced and the link stays.
        let real = dir.path().join("dotfiles");
        std::fs::create_dir(&real).unwrap();
        std::fs::write(real.join("config.json"), "old").unwrap();
        let link = dir.path().join("linked.json");
        std::os::unix::fs::symlink(real.join("config.json"), &link).unwrap();
        Config::default().save(&link).unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(Config::load(&real.join("config.json")), Config::default());
        assert_eq!(names(&real), ["config.json"]);
    }

    #[test]
    fn machines_load_and_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        std::fs::write(&path, r#"{"autoSettleDays": 3}"#).unwrap();
        let c = Config::load(&path);
        assert!(c.machines.is_empty());
        assert_eq!(c.ssh_command, "ssh");

        std::fs::write(&path, r#"{"machines":[{"name":"PC","ssh":"rtx"}]}"#).unwrap();
        let mut c = Config::load(&path);
        assert_eq!(c.machines, vec![MachineConfig { name: "PC".into(), ssh: "rtx".into(), profile: None, id: None, paired: None }]);
        c.machines.push(MachineConfig { name: "Lab".into(), ssh: "lab".into(), profile: Some("work".into()), id: Some(Id::new()), paired: None });
        c.save(&path).unwrap();
        assert_eq!(Config::load(&path), c);
    }
}
