//! The questions the window asks over everything else (the prompts of `Main.qml`): before
//! quitting would stop work; in a window onto this computer's service, whether Quit stops Kapelle
//! or only closes the window; and, onto a service older than this window, whether to restart it.
//!
//! Each is a card on a dimmed backdrop over the whole window. A press on the backdrop puts the
//! question away (not the restart's, which waits for an answer), and so does Escape.
//!
//! `modal` is the same card for a page's questions (the Qt window's `ConfirmDialog`): a title,
//! what it means, the action and Cancel.

use std::rc::Rc;

use kapelle_core::protocol::Command;
use kapelle_core::window::sidebar;
use zax::reactive::signal;
use zax::{AnyView, Cx, Icon, Key, Mods, Signal, View, ViewExt, button, column, radius, rich, row, space, span, switch, text, text_input};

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

/// The layer of questions, laid over the window; and what closing the window and Ctrl+Q do. Made
/// before the window's other keys: while a question shows, its keys come first.
pub fn dialogs(cx: &mut Cx, win: Shared) -> impl View + use<> {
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
            let shows = asking.get_untracked() != Asking::Nothing || win.shown.outdated.with_untracked(Option::is_some);
            match (&ev.key, ev.mods) {
                (Key::Char('q'), m) if m == (Mods { ctrl: true, ..Mods::NONE }) => {
                    if !shows {
                        quit(&win, asking);
                    }
                    true
                }
                (Key::Escape, m) if m == Mods::NONE && shows => {
                    asking.set(Asking::Nothing);
                    true
                }
                // Nothing under the question hears a key while it shows.
                _ => shows,
            }
        });
    }
    let outdated = win.shown.outdated;
    let layer = switch(move || (asking.get(), outdated.get()), move |(now, outdated)| {
        let (card, dismiss): (AnyView, bool) = match (outdated, now) {
            (Some((kapelle, working)), _) => (AnyView::new(restart_card(&win, &kapelle, working)), false),
            (None, Asking::Quit) => (AnyView::new(quit_card(&win, asking)), true),
            (None, Asking::Stop) => (AnyView::new(stop_card(&win, asking)), true),
            (None, Asking::Nothing) => return nothing(),
        };
        let put_away = move || {
            if dismiss {
                asking.set(Asking::Nothing);
            }
        };
        AnyView::new(backdrop(card, put_away))
    });
    over_all(layer)
}

/// `card` on a dimmed backdrop filling its place; a press on the backdrop, and Escape, run
/// `put_away`. The card takes the keyboard from the field that had it while it shows.
fn backdrop(card: AnyView, put_away: impl Fn() + Clone + 'static) -> impl View {
    let theme = super::theme_now();
    let dim: zax::Color = if theme.dark { [0.0, 0.0, 0.0, 0.55] } else { [0.0, 0.0, 0.0, 0.32] };
    let card = column((card, key_sink(put_away.clone())))
        .gap(space::M)
        .padding(space::L)
        .max_width(480.0)
        .background(theme.raised)
        .radius(radius::LARGE)
        .shadow(theme.shadow_float)
        .border(1.0, theme.border)
        // A press on the card is the card's, not the backdrop's.
        .on_click(|| {});
    column((card,)).grow(1.0).align_center().justify_center().background(dim).on_click(move || put_away())
}

/// `view` laid over the whole of its parent.
fn over_all(view: impl View) -> impl View {
    view.layout(|s| {
        use zax::taffy::{LengthPercentageAuto, Position, Rect};
        s.position = Position::Absolute;
        s.inset = Rect { left: LengthPercentageAuto::length(0.0), right: LengthPercentageAuto::length(0.0), top: LengthPercentageAuto::length(0.0), bottom: LengthPercentageAuto::length(0.0) };
    })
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

/// A page's questions, laid over the page (which covers the window): the one `asking` holds,
/// until it is answered, put away (Escape, a press beside it) or another takes its place. While
/// it shows, nothing under it hears a key.
pub fn modal(asking: Signal<Option<Rc<Ask>>>) -> impl View {
    let key = move || asking.with(|ask| ask.as_ref().map(|ask| Rc::as_ptr(ask) as *const () as usize));
    over_all(switch(key, move |shown| {
        let Some(ask) = shown.and_then(|_| asking.get_untracked()) else { return nothing() };
        let put_away = move || asking.set(None);
        let act = ask.act.clone();
        let action = button(ask.action.clone()).icon(ask.icon);
        let action = if ask.danger { action.danger() } else { action.primary() }.on_click(move || {
            asking.set(None);
            act();
        });
        let card = column((head(&ask.title, ask.subtitle.clone()), buttons(vec![AnyView::new(action), AnyView::new(button(ask.keep.clone()).ghost().on_click(put_away))]))).gap(space::L);
        AnyView::new(backdrop(AnyView::new(card), put_away))
    }))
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

/// Takes the keyboard from the field that had it (the composer, where Enter would send) while
/// the card shows: zax gives the focus to fields only. Escape runs `put_away`; no other key does
/// anything.
fn key_sink(put_away: impl Fn() + 'static) -> impl View {
    text_input()
        .autofocus(true)
        .on_key(move |ev| {
            if ev.key == Key::Escape && ev.mods == Mods::NONE {
                put_away();
            }
            true
        })
        .opacity(0.0)
        .layout(|s| {
            s.position = zax::taffy::Position::Absolute;
            s.size = zax::taffy::Size { width: zax::taffy::Dimension::length(0.0), height: zax::taffy::Dimension::length(0.0) };
        })
}
