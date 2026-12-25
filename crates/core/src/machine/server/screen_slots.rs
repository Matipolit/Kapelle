//! The invisible screen as the service keeps it: started for the first app that needs it, started
//! again after a pause when it ends, the screenshots taken of it, and the clicks and keys it is given.

use super::*;
use crate::machine::output::Block;

impl Server {
    /// The invisible screen of the project in `dir`, made (its sockets bound) if it has none; `None`
    /// if this machine has none, or it couldn't be made.
    pub(super) fn screen(&mut self, dir: &str) -> Option<&Screen> {
        let config = self.config.screens.as_ref()?;
        if !self.screens.contains_key(dir) {
            let screen = Screen::open(config).inspect_err(|err| log::warn!("remote: couldn't make an invisible screen for {dir}: {err}")).ok()?;
            log::info!("remote: the invisible screen of {dir} is {} ({})", screen.name(), screen.display().unwrap_or_else(|| "no X display".into()));
            self.screens.insert(dir.to_owned(), ScreenSlot { waiting: None, running: None, retry: None, started: None, quick_ends: 0, input: Arc::default(), screen });
            self.wait_for_app(dir);
        }
        self.screens.get(dir).map(|slot| &slot.screen)
    }

    /// Watches the screen of `dir` for an app connecting while its KWin isn't running.
    pub(super) fn wait_for_app(&mut self, dir: &str) {
        let events = self.events.clone();
        let Some(slot) = self.screens.get_mut(dir) else { return };
        match slot.screen.wanted() {
            Ok(wanted) => {
                let dir = dir.to_owned();
                slot.waiting = Some(AbortOnDrop(spawn_local(async move {
                    wanted.await;
                    let _ = events.send(Event::ScreenWanted { dir });
                })));
            }
            Err(err) => log::warn!("remote: can't watch the invisible screen of {dir}, so nothing will start it: {err}"),
        }
    }

    /// An app wants the screen of `dir`: its KWin starts and takes the app's connection. If it
    /// can't start, the apps waiting are turned away.
    pub(super) fn start_screen(&mut self, dir: &str) {
        let (Some(config), Some(slot)) = (self.config.screens.as_ref(), self.screens.get_mut(dir)) else { return };
        slot.waiting = None;
        match slot.screen.start(config) {
            Ok(mut child) => {
                slot.started = Some(Instant::now());
                let (events, dir) = (self.events.clone(), dir.to_owned());
                slot.running = Some(AbortOnDrop(spawn_local(async move {
                    let _ = child.wait().await;
                    let _ = events.send(Event::ScreenEnded { dir });
                })));
            }
            Err(err) => {
                log::error!("remote: the invisible screen of {dir} couldn't start: {err}");
                slot.screen.refuse_waiting();
                self.wait_for_app(dir);
            }
        }
    }

    /// The KWin of the screen of `dir` ended: what is left of its session is killed, and the next
    /// app to connect starts it again. One that ended at once didn't take the connection waiting
    /// for it, which would start it again at once, and again: the apps waiting are turned away,
    /// and the next one is waited for after a pause that doubles each time, up to a minute.
    pub(super) fn screen_ended(&mut self, dir: &str) {
        let Some(slot) = self.screens.get_mut(dir) else { return };
        slot.running = None;
        let ran = slot.started.take().map(|started| started.elapsed());
        log::warn!("remote: the invisible screen {} of {dir} ended after {:.1} s; its log ends:\n{}", slot.screen.name(), ran.unwrap_or_default().as_secs_f32(), slot.screen.log_tail());
        if let Some(session) = slot.screen.ended() {
            crate::task::spawn_blocking(move || screen::kill_session(session));
        }
        if ran.is_some_and(|ran| ran >= QUICK_END) {
            slot.quick_ends = 0;
            return self.wait_for_app(dir);
        }
        slot.quick_ends += 1;
        slot.screen.refuse_waiting();
        let pause = Duration::from_secs(1 << (slot.quick_ends - 1).min(6)).min(MAX_SCREEN_PAUSE);
        log::warn!("remote: the invisible screen of {dir} ended at once, so the apps waiting were turned away; the next is waited for in {} s", pause.as_secs());
        let retry = self.after(pause, Event::ScreenRetry { dir: dir.to_owned() });
        if let Some(slot) = self.screens.get_mut(dir) {
            slot.retry = Some(retry);
        }
    }

    /// A Screenshot call: a picture of the invisible screen of the project in `dir`, taken off the
    /// task; with no screen on this machine, of its desktop.
    pub(super) fn screenshot(&mut self, call: CallId, dir: &str, input: &serde_json::Value) {
        use crate::machine::tools::screenshot as answer;
        let done = |out: ToolOutput| Outcome::Done(Reply::Tool(out));
        let shot = match answer::parse(input) {
            Ok(shot) => shot,
            Err(out) => return self.deliver(call, done(out)),
        };
        let camera = self.camera();
        let desktop_home = self.config.paths.runtime_dir.join("screens").join("desktop.home");
        let (env, what) = match self.config.screens.clone() {
            Some(config) => {
                let Some(screen) = self.screen(dir) else {
                    return self.deliver(call, done(ToolOutput::error("Kapelle couldn't make an invisible screen for this project on the PC; its service's log says why.")));
                };
                let (name, display) = (screen.name().to_owned(), screen.display());
                if !screen.is_running() {
                    return self.deliver(call, done(answer::nothing_yet(&name, display.as_deref())));
                }
                (Some(screen.shot_source()), answer::of_screen(&name, display.as_deref(), config.width, config.height))
            }
            None => {
                let missing = self.config.screen_support.missing();
                let desktop = ["WAYLAND_DISPLAY", "DISPLAY"].iter().any(|var| std::env::var_os(var).is_some_and(|value| !value.is_empty()));
                if !desktop {
                    return self.deliver(call, done(answer::no_screen(&missing)));
                }
                (None, answer::of_desktop(&missing))
            }
        };
        self.off_task(call, move || {
            let env = match env {
                // KWin may have only just started.
                Some(source) => match source.env(Duration::from_secs(10)) {
                    Some(env) => env,
                    None => return (done(ToolOutput::error("The invisible screen is still starting; try again in a moment.")), None),
                },
                None => match ShotEnv::desktop(&desktop_home) {
                    Ok(env) => env,
                    Err(err) => return (done(ToolOutput::error(format!("Couldn't make {}: {err}", desktop_home.display()))), None),
                },
            };
            (done(camera.take(&env, shot, what)), None)
        });
    }

    fn camera(&self) -> Camera {
        Camera {
            spectacle: self.config.spectacle.clone(),
            out: self.config.paths.runtime_dir.join("screens").join(format!("shot-{}.png", Id::new())),
            kept: self.config.paths.data_dir.join("screenshots"),
        }
    }

    /// A ScreenInput call: clicks, keys and text for the invisible screen of the project in `dir`,
    /// then a picture of it, off the task. Never for the desktop.
    pub(super) fn screen_input(&mut self, call: CallId, dir: &str, input: &serde_json::Value) {
        use crate::machine::tools::{screen_input as answer, screenshot};
        let done = |out: ToolOutput| Outcome::Done(Reply::Tool(out));
        let Some(config) = self.config.screens.clone() else {
            return self.deliver(call, done(answer::no_screen(&self.config.screen_support.missing())));
        };
        let parsed = match answer::parse(input, config.width, config.height) {
            Ok(parsed) => parsed,
            Err(out) => return self.deliver(call, done(out)),
        };
        let Some(screen) = self.screen(dir) else {
            return self.deliver(call, done(ToolOutput::error("Kapelle couldn't make an invisible screen for this project on the PC; its service's log says why.")));
        };
        let (name, display) = (screen.name().to_owned(), screen.display());
        if !screen.is_running() {
            return self.deliver(call, done(ToolOutput { is_error: true, ..screenshot::nothing_yet(&name, display.as_deref()) }));
        }
        let (source, socket) = (screen.shot_source(), screen.socket().to_owned());
        let what = screenshot::of_screen(&name, display.as_deref(), config.width, config.height);
        // Noted before it runs: one sent again after a restart isn't done twice.
        if let Err(err) = self.store.note_call(call, self.config.clock.now()) {
            log::error!("remote: couldn't note call {call}: {err}");
        }
        let turn = self.screens.get(dir).map(|slot| slot.input.clone()).unwrap_or_default();
        let stop: Arc<std::sync::atomic::AtomicBool> = Arc::default();
        self.inputs.insert(call, stop.clone());
        let (camera, steps) = (self.camera(), answer::steps(input, true).join("; "));
        self.off_task(call, move || {
            // KWin may have only just started.
            let Some(env) = source.env(Duration::from_secs(10)) else {
                return (done(ToolOutput::error("The invisible screen is still starting; try again in a moment.")), None);
            };
            let _turn = turn.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Err(why) = input::Input::connect(&socket).and_then(|mut input| input.perform(&parsed.actions, &stop)) {
                return (done(ToolOutput::error(why)), None);
            }
            let said = format!("Done: {steps}.{}", answer::strange_text(&parsed.actions).unwrap_or_default());
            let Some(shot) = parsed.shot else { return (done(ToolOutput::text(said)), None) };
            // The app draws what came of it.
            std::thread::sleep(DRAWN);
            let mut out = camera.take(&env, shot, what);
            // On a line of its own.
            out.blocks.insert(0, Block::Text(format!("{said}{}\n", if out.is_error { " But no picture of it could be taken:" } else { "" })));
            out.is_error = false;
            (done(out), None)
        });
    }
}

/// How long the apps have to show what a call's clicks and keys did, before its picture is taken.
const DRAWN: Duration = Duration::from_millis(400);

/// What takes a picture of a screen, and where the picture goes.
struct Camera {
    spectacle: String,
    out: std::path::PathBuf,
    kept: std::path::PathBuf,
}

impl Camera {
    /// Takes `shot` in `env`, of `what`. Blocks.
    fn take(&self, env: &ShotEnv, shot: screen::Shot, what: String) -> ToolOutput {
        use crate::machine::tools::screenshot as answer;
        if let Some(folder) = self.out.parent()
            && let Err(err) = ensure_private_dir(folder)
        {
            return ToolOutput::error(format!("Couldn't make {}: {err}", folder.display()));
        }
        match screen::screenshot(&self.spectacle, env, shot, &self.out) {
            Ok(png) => {
                // Kept, for the user to open from the chat (and the agent to read again).
                let what = match answer::keep(&self.kept, &png) {
                    Ok(path) => format!("{what} {}", answer::kept_as(&path)),
                    Err(err) => {
                        log::warn!("remote: couldn't keep a screenshot in {}: {err}", self.kept.display());
                        what
                    }
                };
                answer::taken(png, shot, &what)
            }
            Err(message) => ToolOutput::error(message),
        }
    }
}
