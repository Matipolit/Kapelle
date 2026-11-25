//! Where Kapelle keeps things, and the settings that have no screen yet.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::{ModelChoice, PermissionMode};

/// The database is `data_dir/kapelle.sqlite`.
#[derive(Clone, Debug, PartialEq)]
pub struct Paths {
    pub data_dir: PathBuf,
    pub config_file: PathBuf,
}

pub const DATABASE_FILE: &str = "kapelle.sqlite";

impl Paths {
    /// `default` lives in `~/.local/share/kapelle` and `~/.config/kapelle`;
    /// any other profile in `profiles/<name>` under each, side by side.
    pub fn for_profile(profile: &str) -> Paths {
        let place = |base: Option<PathBuf>| {
            let dir = base.unwrap_or_else(|| PathBuf::from(".")).join("kapelle");
            if profile == "default" { dir } else { dir.join("profiles").join(profile) }
        };
        Paths { data_dir: place(dirs::data_dir()), config_file: place(dirs::config_dir()).join("config.json") }
    }

    pub fn database(&self) -> PathBuf {
        self.data_dir.join(DATABASE_FILE)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    /// `None`: `claude` on `PATH`.
    pub claude_path: Option<PathBuf>,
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
}

impl Config {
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
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut text = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        text.push('\n');
        std::fs::write(path, text)
    }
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
            auto_settle_days: 7,
            idle_close_minutes: 10,
            default_model: choice("default", &[("effort", "high")]),
            default_permission_mode: PermissionMode::FullAccess,
            title_model: Some(choice("haiku", &[])),
            text_size: None,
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
            auto_settle_days: 0,
            idle_close_minutes: 1,
            default_model: choice("claude", "opus", &[("effort", "max")]),
            default_permission_mode: PermissionMode::Ask,
            title_model: None,
            text_size: Some(14),
        };
        config.save(&path).unwrap();
        assert_eq!(Config::load(&path), config);
        assert!(std::fs::read_to_string(&path).unwrap().contains("\"idleCloseMinutes\""));
    }

    #[test]
    fn profiles_sit_side_by_side() {
        let default = Paths::for_profile("default");
        assert!(default.data_dir.ends_with("kapelle"));
        assert!(default.config_file.ends_with("kapelle/config.json"));
        assert!(default.database().ends_with("kapelle/kapelle.sqlite"));
        let other = Paths::for_profile("work");
        assert!(other.data_dir.ends_with("kapelle/profiles/work"));
        assert!(other.config_file.ends_with("kapelle/profiles/work/config.json"));
    }
}
