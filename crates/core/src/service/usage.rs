//! The plan's usage, for the window: a task keeps the shared Claude reading fresh (see
//! `crate::usage`), another polls agents that report limits on demand (Antigravity) while their
//! meter can be seen, and agents that push limits during sessions (Codex) feed in too. Codex's and
//! Antigravity's limits are cached on disk so the sidebar shows them immediately on startup.

use std::path::PathBuf;
use std::time::Duration;

use tokio::sync::watch;

use super::{Internal, Service};
use crate::agent::UsageForAgents;
use crate::protocol::{Event, UsageView};
use crate::usage::{AgentUsageCache, INTERVAL, Limit, SharedPaths, UsageFile, hook, limits_from_response, refresh_shared};

/// What the service knows of the usage.
#[derive(Default)]
pub(super) struct Usage {
    /// The shared Claude reading, as last read; `None` until one is.
    file: Option<UsageFile>,
    /// Codex's and Antigravity's limits, cached on disk.
    cache: AgentUsageCache,
    /// Where `cache` is kept on disk.
    cache_path: PathBuf,
    /// What the window was sent last.
    sent: Option<UsageView>,
    /// Where Claude's reading is shared; `None` when Claude's usage isn't fetched.
    shared: Option<SharedPaths>,
    /// Whether the limits of each agent that has them fetched on demand are wanted now
    /// (`want_limits`): its task fetches them only while they are.
    wanted: Vec<(&'static str, watch::Sender<bool>)>,
}

impl Usage {
    pub(super) fn new(shared: Option<SharedPaths>, cache_path: PathBuf) -> Usage {
        Usage { shared, cache_path, ..Default::default() }
    }
}

/// What the meter shows of a reading, with Codex's and Antigravity's limits.
pub(super) fn view(file: Option<&UsageFile>, cache: &AgentUsageCache) -> UsageView {
    let fetched_at = [file.and_then(|f| f.fetched_at), cache.antigravity_fetched_at, cache.codex_fetched_at].into_iter().flatten().max();
    UsageView {
        limits: file.and_then(|f| f.response.as_ref()).map(limits_from_response).unwrap_or_default(),
        codex: cache.codex.clone(),
        antigravity: cache.antigravity.clone(),
        fetched_at,
        error: file.and_then(|f| f.error.clone()),
    }
}

impl Service {
    /// Loads cached agent limits and starts the tasks that keep Claude's and other agents'
    /// readings fresh.
    pub(super) fn watch_usage(&mut self) {
        self.usage.cache = AgentUsageCache::read(&self.usage.cache_path);
        self.send_usage();

        // Agents that push their own limits during sessions (Codex).
        for adapter in &self.adapters {
            let Some(mut limits) = adapter.limits() else { continue };
            let provider = adapter.provider();
            let internal = self.internal.clone();
            crate::task::spawn(async move {
                while limits.changed().await.is_ok() {
                    let said = limits.borrow_and_update().clone();
                    if internal.send(Internal::AgentLimits { provider, limits: said }).is_err() {
                        return;
                    }
                }
            });
        }

        // Agents whose limits are fetched on demand (Antigravity): each fetch runs a process, so
        // only while they are wanted.
        for adapter in &self.adapters {
            if adapter.fetch_limits().is_none() {
                continue;
            }
            let adapter = adapter.clone();
            let provider = adapter.provider();
            let internal = self.internal.clone();
            let clock = self.clock.clone();
            let mut last_fetched = match provider {
                "antigravity" => self.usage.cache.antigravity_fetched_at,
                _ => None,
            };
            let (wanted, mut wants) = watch::channel(false);
            self.usage.wanted.push((provider, wanted));
            crate::task::spawn(async move {
                loop {
                    // The service is gone when nothing can say any more.
                    if wants.wait_for(|wanted| *wanted).await.is_err() {
                        return;
                    }
                    let now = clock.now().div_euclid(1000);
                    let wait = match last_fetched {
                        // What is left of the interval since the last fetch.
                        Some(fetched) if now - fetched < INTERVAL => (INTERVAL - (now - fetched)).min(INTERVAL),
                        _ => {
                            if let Some(fut) = adapter.fetch_limits() {
                                match fut.await {
                                    Ok(limits) if !limits.is_empty() => {
                                        last_fetched = Some(clock.now().div_euclid(1000));
                                        if internal.send(Internal::AgentLimits { provider, limits }).is_err() {
                                            return;
                                        }
                                    }
                                    Ok(_) => {}
                                    Err(err) => log::debug!("usage ({provider}): {err}"),
                                }
                            }
                            INTERVAL
                        }
                    };
                    tokio::time::sleep(Duration::from_secs(wait as u64)).await;
                }
            });
        }

        let Some(fetcher) = self.usage_fetcher.take() else { return };
        let internal = self.internal.clone();
        let clock = self.clock.clone();
        crate::task::spawn(async move {
            loop {
                let now = || clock.now().div_euclid(1000);
                let file = refresh_shared(&fetcher, now, INTERVAL).await;
                if internal.send(Internal::Usage(file)).is_err() {
                    return;
                }
                tokio::time::sleep(Duration::from_secs(INTERVAL as u64)).await;
            }
        });
    }

    /// Tells each agent's task whether its limits are wanted now: the agent is there to ask, its
    /// meter is shown, and someone sees it (a window of its own, or a window or a client onto
    /// it). Cheap, so done after each thing the service handles.
    pub(super) fn want_limits(&self) {
        let seen = self.window_socket.is_none() || self.sink.anyone();
        for (provider, wanted) in &self.usage.wanted {
            let shown = match *provider {
                "antigravity" => self.config.show_antigravity_usage,
                _ => true,
            };
            let there = self.providers.iter().any(|info| info.id == *provider && info.available);
            let now = seen && shown && there;
            wanted.send_if_modified(|was| std::mem::replace(was, now) != now);
        }
    }

    /// How a session's agent learns of the usage; `None` when Kapelle doesn't keep it.
    pub(super) fn usage_for_agents(&self) -> Option<UsageForAgents> {
        let shared = self.usage.shared.as_ref()?;
        Some(UsageForAgents { hook: hook::command(&self.bridge_program), file: shared.file() })
    }

    pub(super) fn agent_limits(&mut self, provider: &'static str, limits: Vec<Limit>) {
        if limits.is_empty() {
            return;
        }
        let now = self.clock.now().div_euclid(1000);
        match provider {
            "codex" => {
                self.usage.cache.codex = limits;
                self.usage.cache.codex_fetched_at = Some(now);
            }
            "antigravity" => {
                self.usage.cache.antigravity = limits;
                self.usage.cache.antigravity_fetched_at = Some(now);
            }
            _ => return,
        }
        if let Err(err) = self.usage.cache.write(&self.usage.cache_path) {
            log::warn!("usage: couldn't write {}: {err}", self.usage.cache_path.display());
        }
        self.send_usage();
    }

    pub(super) fn usage_read(&mut self, file: Option<UsageFile>) {
        self.usage.file = file;
        self.send_usage();
    }

    /// Sends the usage last sent again: to a client just let in.
    pub(super) fn emit_usage_now(&self) {
        if let Some(sent) = &self.usage.sent {
            self.emit(Event::Usage { usage: sent.clone() });
        }
    }

    /// Sends the window the usage if it changed. Nothing while there is no reading for any
    /// provider.
    fn send_usage(&mut self) {
        if self.usage.file.is_none() && self.usage.cache.codex.is_empty() && self.usage.cache.antigravity.is_empty() {
            return;
        }
        let shown = view(self.usage.file.as_ref(), &self.usage.cache);
        if self.usage.sent.as_ref() != Some(&shown) {
            self.usage.sent = Some(shown.clone());
            self.emit(Event::Usage { usage: shown });
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn limit(percent: f64) -> Limit {
        Limit { kind: "session".into(), label: "Session".into(), percent, resets_at: None }
    }

    #[test]
    fn the_view_is_made_from_the_file_and_cache() {
        let file = UsageFile {
            version: 1,
            fetched_at: Some(1000),
            response: Some(json!({"limits": [{"kind": "session", "percent": 31}]})),
            error: Some("rate_limited".into()),
            retry_after: Some(1600),
        };
        let codex = vec![Limit { kind: "codex".into(), label: "Codex · 5-hour".into(), percent: 4.0, resets_at: None }];
        let antigravity = vec![Limit { kind: "antigravity".into(), label: "Antigravity · Gemini 5-hour".into(), percent: 2.0, resets_at: None }];
        let cache = AgentUsageCache {
            codex: codex.clone(),
            codex_fetched_at: Some(900),
            antigravity: antigravity.clone(),
            antigravity_fetched_at: Some(1100),
        };
        assert_eq!(
            view(Some(&file), &cache),
            UsageView { limits: vec![limit(31.0)], codex, antigravity, fetched_at: Some(1100), error: Some("rate_limited".into()) }
        );
        assert_eq!(
            view(Some(&UsageFile::default()), &AgentUsageCache::default()),
            UsageView { limits: Vec::new(), codex: Vec::new(), antigravity: Vec::new(), fetched_at: None, error: None }
        );
    }
}
