//! The settings, the agents' slash commands and what each agent offers.

use super::*;

impl Service {
    /// The commands `provider`'s agent (`None`: the default one) takes in a project: known ones at
    /// once, else asked for in the background.
    pub(super) fn list_commands(&mut self, project: Id, provider: Option<String>) {
        let wanted = provider.as_deref().unwrap_or(&self.config.default_model.provider);
        let Some(adapter) = self.adapter(wanted).or_else(|| self.adapters.first().filter(|_| provider.is_none()).cloned()) else {
            return;
        };
        let provider = adapter.provider();
        if let Some(commands) = self.commands.get(&project).and_then(|known| known.get(provider)) {
            return self.emit(Event::Commands { project, provider: Some(provider.into()), commands: commands.clone() });
        }
        // A project run through a machine has those its sessions take, in its
        // stand-in folder here: its own `.claude` isn't loaded.
        let (folder, made) = match self.machine_project(project) {
            Some(_) => (self.paths.stand_in(project), true),
            None => match self.folder(project, None) {
                Some(folder) => {
                    let scratch = folder == self.paths.scratch_dir();
                    (folder, scratch)
                }
                None => return,
            },
        };
        if made && let Err(err) = std::fs::create_dir_all(&folder) {
            return self.emit(Event::Problem { message: format!("Kapelle couldn't make {}: {err}", folder.display()) });
        }
        if !self.listing.insert((project, provider)) {
            return;
        }
        let (listing, internal) = (adapter.commands(folder), self.internal.clone());
        crate::task::spawn(async move {
            let _ = internal.send(Internal::Commands { project, provider, result: listing.await });
        });
    }

    pub(crate) fn commands_listed(&mut self, project: Id, provider: &str, commands: Vec<SlashCommand>) {
        let known = self.commands.entry(project).or_default();
        if known.get(provider) == Some(&commands) {
            return;
        }
        known.insert(provider.into(), commands.clone());
        self.emit(Event::Commands { project, provider: Some(provider.into()), commands });
    }

    pub(super) fn set_text_size(&mut self, size: Option<u32>) {
        self.config.text_size = size.map(|size| size.clamp(MIN_TEXT_SIZE, MAX_TEXT_SIZE));
        self.save_config();
    }

    pub(super) fn set_usage_shown(&mut self, provider: &str, shown: bool) {
        match provider {
            "claude" => self.config.show_claude_usage = shown,
            "codex" => self.config.show_codex_usage = shown,
            "antigravity" => self.config.show_antigravity_usage = shown,
            _ => return,
        }
        self.save_config();
    }

    /// What a new thread starts with, unless another is picked for it.
    pub(super) fn set_default_model(&mut self, model: crate::model::ModelChoice) {
        self.config.default_model = model;
        self.save_config();
    }

    /// Writes the config and tells the window.
    pub(super) fn save_config(&mut self) {
        if let Err(err) = self.config.save(&self.paths.config_file) {
            self.emit(Event::Problem { message: format!("Kapelle couldn't save its settings: {err}") });
        }
        self.emit_settings();
    }

    /// Asks every adapter, in the background, what it offers.
    pub(super) fn describe_providers(&self) {
        for adapter in &self.adapters {
            let (provider, describing, internal) = (adapter.provider(), adapter.describe(), self.internal.clone());
            crate::task::spawn(async move {
                let _ = internal.send(Internal::Described { provider, result: describing.await });
            });
        }
    }

    pub(super) fn described(&mut self, provider: &'static str, result: Result<(String, Vec<ModelInfo>), AgentError>) {
        let Some(info) = self.providers.iter_mut().find(|info| info.id == provider) else { return };
        match result {
            Ok((account, models)) => {
                info.account = account;
                info.models = models;
                info.available = true;
                info.problem.clear();
            }
            // What was last known of its models stays.
            Err(err) => {
                info.available = false;
                info.problem = err.0;
            }
        }
        self.sink.check(self.store.set_providers(&self.providers));
        self.emit(Event::Providers { providers: self.providers.clone() });
    }

    pub(crate) fn adapter(&self, provider: &str) -> Option<Arc<dyn Adapter>> {
        self.adapters.iter().find(|adapter| adapter.provider() == provider).cloned()
    }
}
