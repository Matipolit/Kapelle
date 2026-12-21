//! The questions the window asks over everything else (the prompts of `Main.qml`): before
//! quitting would stop work; in a window onto this computer's service, whether Quit stops Kapelle
//! or only closes the window; and, onto a service older than this window, whether to restart it.
//!
//! Each is a card screen (`zax::screens`) over the window dimmed: it has the keyboard while it
//! shows, and a press beside it puts the question away (not the restart's, which waits for an
//! answer), and so does Escape.
//!
//! `modal` is the same card for a page's questions (the Qt window's `ConfirmDialog`): a title,
//! what it means, the action and Cancel.

use std::rc::Rc;

use kapelle_core::protocol::Command;
use kapelle_core::window::sidebar;
use zax::reactive::signal;
use zax::{AnyView, Cx, Icon, Key, Mods, Screen, Signal, View, ViewExt, button, column, radius, rich, row, screen, space, span, switch, text};

use super::parts::nothing;
use super::state::Shared;

/// What the window asks, besides the restart (`Shown::outdated`).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Asking {
    Nothing,
    /// Quitting stops what `Shown::quit_question` says.
    Quit,
    /// Quit, onto the service: stop Kapelle, or only close the window.
    Stop,
}

/// The window's questions, as a screen over it; and what closing the window and Ctrl+Q do.
pub fn dialogs(cx: &mut Cx, win: Shared) -> Screen {
    let asking = signal(Asking::Nothing);
    {
        let win = win.clone();
        // A window onto the service closes alone: the service goes on.
        cx.on_close(move || {
            if win.shown.onto_service.get_untracked() || win.shown.quit_question.with_untracked(String::is_empty) {
                return true;
            }
            asking.set(Asking::Quit);
            false
        });
    }
    {
        let win = win.clone();
        cx.on_key(move |ev| {
            if ev.is(Key::Char('q'), Mods { ctrl: true, ..Mods::NONE }) {
                quit(&win, asking);
                return true;
            }
            false
        });
    }
    let outdated = win.shown.outdated;
    let shows = move || asking.get() != Asking::Nothing || outdated.with(Option::is_some);
    let content = switch(move || (asking.get(), outdated.get()), move |(now, outdated)| match (outdated, now) {
        (Some((kapelle, working)), _) => AnyView::new(card(restart_card(&win, &kapelle, working))),
        (None, Asking::Quit) => AnyView::new(card(quit_card(&win, asking))),
        (None, Asking::Stop) => AnyView::new(card(stop_card(&win, asking))),
        (None, Asking::Nothing) => nothing(),
    });
    // The restart waits for an answer: going back from it does nothing.
    screen(content).card().open(shows).on_back(move || {
        if outdated.with_untracked(Option::is_none) {
            asking.set(Asking::Nothing);
        }
    })
}

/// A question's card: what the screen shows over the window dimmed.
fn card(content: impl View) -> impl View {
    let theme = super::theme_now();
    column((content,)).gap(space::M).padding(space::L).max_width(480.0).background(theme.raised).radius(radius::MEDIUM).shadow(theme.shadow_float).border(1.0, theme.border_strong)
}

/// A question a page asks before doing something (the Qt window's `ConfirmDialog`).
pub struct Ask {
    pub title: String,
    /// What it means, under the title.
    pub subtitle: String,
    /// The button that does it, and its icon.
    pub action: String,
    pub icon: Icon,
    /// It can't be undone: the button says so in red.
    pub danger: bool,
    pub act: Rc<dyn Fn()>,
    /// The button that leaves things as they are.
    pub keep: String,
}

/// The same question, not one that says the same.
impl PartialEq for Ask {
    fn eq(&self, other: &Ask) -> bool {
        std::ptr::eq(self, other)
    }
}

impl Ask {
    /// Asks `title`, `subtitle` under it, before `act`, which `action` runs.
    pub fn new(title: impl Into<String>, subtitle: impl Into<String>, action: impl Into<String>, act: impl Fn() + 'static) -> Ask {
        Ask { title: title.into(), subtitle: subtitle.into(), action: action.into(), icon: Icon::Trash, danger: true, act: Rc::new(act), keep: "Cancel".into() }
    }

    /// The button that leaves things as they are says `keep` ("Keep it running").
    pub fn keeping(mut self, keep: impl Into<String>) -> Ask {
        self.keep = keep.into();
        self
    }

    /// An action that is no harm: its own icon, the button in the usual colours.
    pub fn harmless(mut self, icon: Icon) -> Ask {
        self.icon = icon;
        self.danger = false;
        self
    }
}

/// A page's questions, as a screen over the page (which covers the window): the one `asking`
/// holds, until it is answered, put away (Escape, a press beside it) or another takes its place.
pub fn modal(asking: Signal<Option<Rc<Ask>>>) -> Screen {
    let key = move || asking.with(|ask| ask.as_ref().map(|ask| Rc::as_ptr(ask) as *const () as usize));
    let content = switch(key, move |shown| {
        let Some(ask) = shown.and_then(|_| asking.get_untracked()) else { return nothing() };
        let put_away = move || asking.set(None);
        let act = ask.act.clone();
        let action = button(ask.action.clone()).icon(ask.icon);
        let action = if ask.danger { action.danger() } else { action.primary() }.on_click(move || {
            asking.set(None);
            act();
        });
        let body = column((head(&ask.title, ask.subtitle.clone()), buttons(vec![AnyView::new(action), AnyView::new(button(ask.keep.clone()).ghost().on_click(put_away))]))).gap(space::L);
        AnyView::new(card(body))
    });
    screen(content).card().open(move || asking.with(Option::is_some)).on_back(move || asking.set(None))
}

/// Quit, as Ctrl+Q asks it: onto the service, whether to stop it; else, if quitting would stop
/// work, whether to; else at once.
fn quit(win: &Shared, asking: Signal<Asking>) {
    if win.shown.onto_service.get_untracked() {
        asking.set(Asking::Stop);
    } else if win.shown.quit_question.with_untracked(|question| !question.is_empty()) {
        asking.set(Asking::Quit);
    } else {
        win.window.quit();
    }
}

/// A card's title and what it says under it.
fn head(title: &str, said: String) -> impl View + use<> {
    let theme = super::theme_now();
    let said: AnyView = if said.is_empty() { nothing() } else { AnyView::new(text(said).dim()) };
    column((rich(vec![span(title.to_string()).weight(600)]).size(theme.type_scale.title), said)).gap(space::S)
}

/// Its buttons, at its end.
fn buttons(buttons: Vec<AnyView>) -> impl View {
    row((column(()).grow(1.0), row(buttons).gap(space::S))).align_center()
}

fn quit_card(win: &Shared, asking: Signal<Asking>) -> impl View + use<> {
    let question = win.shown.quit_question.get_untracked();
    let window = win.window.clone();
    column((
        head("Quit Kapelle?", question),
        buttons(vec![
            AnyView::new(button("Keep running").ghost().on_click(move || asking.set(Asking::Nothing))),
            AnyView::new(button("Quit").danger().on_click(move || window.quit())),
        ]),
    ))
    .gap(space::L)
}

fn stop_card(win: &Shared, asking: Signal<Asking>) -> impl View + use<> {
    let paired = win.shown.remote_access.with_untracked(|access| access.as_ref().map(|access| access.paired.clone()).unwrap_or_default());
    let question = sidebar::stop_question(&win.threads(), &paired);
    let (close, stop) = (win.window.clone(), win.clone());
    column((
        head("Stop Kapelle on this computer?", question),
        buttons(vec![
            AnyView::new(button("Cancel").ghost().on_click(move || asking.set(Asking::Nothing))),
            AnyView::new(button("Close the window").on_click(move || close.quit())),
            AnyView::new(button("Stop Kapelle").danger().on_click(move || {
                stop.send(Command::StopService { restart: false, when_idle: false });
                stop.window.quit();
            })),
        ]),
    ))
    .gap(space::L)
}

/// A newer window found an older service: it doesn't open onto it until it is restarted.
fn restart_card(win: &Shared, kapelle: &str, working: u32) -> impl View + use<> {
    let stopped = match working {
        0 => String::new(),
        1 => " 1 thread is working and will be stopped.".into(),
        n => format!(" {n} threads are working and will be stopped."),
    };
    let said = format!("Kapelle {kapelle} runs on this computer. Restart it to use the new version?{stopped}");
    let mut choices = vec![AnyView::new(button("Not now").ghost().on_click({
        let window = win.window.clone();
        move || window.quit()
    }))];
    if working > 0 {
        let win = win.clone();
        choices.push(AnyView::new(button("When nothing is working").on_click(move || {
            win.restart_service(true);
            win.window.quit();
        })));
    }
    let now = win.clone();
    choices.push(AnyView::new(button("Restart now").primary().on_click(move || now.restart_service(false))));
    column((head("Kapelle was updated", said), buttons(choices))).gap(space::L)
}

