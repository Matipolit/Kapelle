//! The plan's usage, for the window: a task keeps the shared reading fresh (see `crate::usage`) and
//! tells the service each time it has read it; the service sends the window what changed.

use std::time::Duration;

use super::{Internal, Service};
use crate::protocol::{Event, UsageView};
use crate::agent::UsageForAgents;
use crate::usage::{FIRST, INTERVAL, Limit, NEAR_INTERVAL, SharedPaths, UsageFile, hook, limits_from_response, refresh_shared};

/// What the service knows of the usage.
#[derive(Default)]
pub(super) struct Usage {
    /// The shared reading, as last read; `None` until one is.
    file: Option<UsageFile>,
    /// Codex's limits, as its app-server last said them.
    codex: Vec<Limit>,
    /// What the window was sent last.
    sent: Option<UsageView>,
    /// Where the reading is shared; `None` when the usage isn't fetched.
    shared: Option<SharedPaths>,
}

impl Usage {
    pub(super) fn new(shared: Option<SharedPaths>) -> Usage {
        Usage { shared, ..Default::default() }
    }
}

/// How long until the next reading is wanted, in seconds: sooner once a limit is near.
pub(super) fn next_interval(limits: &[Limit]) -> i64 {
    if limits.iter().any(|limit| limit.percent >= FIRST) { NEAR_INTERVAL } else { INTERVAL }
}

/// How old a reading may be before the next is fetched, and how long the task waits between
/// reads: `next_interval` of what it holds; `INTERVAL` without one.
pub(super) fn poll_interval(file: Option<&UsageFile>) -> i64 {
    file.and_then(|file| file.response.as_ref()).map_or(INTERVAL, |response| next_interval(&limits_from_response(response)))
}

/// What the meter shows of a reading, with Codex's limits.
pub(super) fn view(file: &UsageFile, codex: &[Limit]) -> UsageView {
    UsageView {
        limits: file.response.as_ref().map(limits_from_response).unwrap_or_default(),
        codex: codex.to_vec(),
        fetched_at: file.fetched_at,
        error: file.error.clone(),
    }
}

impl Service {
    /// Starts the task that keeps the shared reading fresh, if the usage is fetched at all. It
    /// reads the shared file each time a reading is wanted, which fetches only if it is due, and
    /// tells the service what it holds.
    pub(super) fn watch_usage(&mut self) {
        // The agents that say their own limits: each change is passed on as it comes.
        for adapter in &self.adapters {
            let Some(mut limits) = adapter.limits() else { continue };
            let internal = self.internal.clone();
            tokio::spawn(async move {
                while limits.changed().await.is_ok() {
                    let said = limits.borrow_and_update().clone();
                    if internal.send(Internal::AgentLimits(said)).is_err() {
                        return;
                    }
                }
            });
        }
        let Some(fetcher) = self.usage_fetcher.take() else { return };
        let internal = self.internal.clone();
        let clock = self.clock.clone();
        tokio::spawn(async move {
            // Near a limit a reading a minute old is due, not only one three minutes old.
            let mut interval = INTERVAL;
            loop {
                let now = || clock.now().div_euclid(1000);
                let file = refresh_shared(&fetcher, now, interval).await;
                interval = poll_interval(file.as_ref());
                if internal.send(Internal::Usage(file)).is_err() {
                    return;
                }
                tokio::time::sleep(Duration::from_secs(interval as u64)).await;
            }
        });
    }

    /// How a session's agent learns of the usage; `None` when Kapelle doesn't keep it.
    pub(super) fn usage_for_agents(&self) -> Option<UsageForAgents> {
        let shared = self.usage.shared.as_ref()?;
        Some(UsageForAgents { hook: hook::command(&self.bridge_program), file: shared.file() })
    }

    pub(super) fn agent_limits(&mut self, limits: Vec<Limit>) {
        self.usage.codex = limits;
        self.send_usage();
    }

    pub(super) fn usage_read(&mut self, file: Option<UsageFile>) {
        self.usage.file = file;
        self.send_usage();
    }

    /// Sends the window the usage if it changed. Nothing while there is no reading of Claude's.
    fn send_usage(&mut self) {
        let Some(file) = &self.usage.file else { return };
        let shown = view(file, &self.usage.codex);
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
    fn near_a_limit_the_poll_is_faster() {
        assert_eq!(next_interval(&[limit(89.9)]), 180);
        assert_eq!(next_interval(&[limit(30.0), limit(90.0)]), 60);
        assert_eq!(next_interval(&[]), 180);
    }

    #[test]
    fn a_near_limit_reading_a_minute_old_is_due() {
        let reading = |percent: f64| UsageFile {
            version: 1,
            fetched_at: Some(1000),
            response: Some(json!({"limits": [{"kind": "session", "percent": percent}]})),
            error: None,
            retry_after: None,
        };
        let near = reading(92.0);
        assert!(crate::usage::due(Some(&near), 1061, poll_interval(Some(&near))));
        let calm = reading(40.0);
        assert!(!crate::usage::due(Some(&calm), 1061, poll_interval(Some(&calm))));
        assert_eq!(poll_interval(None), 180);
    }

    #[test]
    fn the_view_is_made_from_the_file() {
        let file = UsageFile {
            version: 1,
            fetched_at: Some(1000),
            response: Some(json!({"limits": [{"kind": "session", "percent": 31}]})),
            error: Some("rate_limited".into()),
            retry_after: Some(1600),
        };
        let codex = vec![Limit { kind: "codex".into(), label: "Codex · 5-hour".into(), percent: 4.0, resets_at: None }];
        assert_eq!(view(&file, &codex), UsageView { limits: vec![limit(31.0)], codex: codex.clone(), fetched_at: Some(1000), error: Some("rate_limited".into()) });
        assert_eq!(view(&UsageFile::default(), &[]), UsageView { limits: Vec::new(), codex: Vec::new(), fetched_at: None, error: None });
    }
}
