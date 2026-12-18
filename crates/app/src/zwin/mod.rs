//! Kapelle's window drawn with zax (`--zax`), without Qt: the same service and the same rules
//! as the Qt window (`ui`), on Wayland and Vulkan, doing nothing at all while nothing changes.
//!
//! `state` is what the window knows and how the service's events change it; the rest are its
//! views: `sidebar`, `chat` (the rows of the open thread), `composer` (with the model picker),
//! and `top` (the bar over the chat, and the lines that say what is wrong).

use std::rc::Rc;
use std::sync::Arc;

use kapelle_core::protocol::{Event, FileBody};
use kapelle_core::service::{self, EventSink};
use kapelle_core::window::reader;
use zax::{Cx, Options, Rows, Theme, View, ViewExt, column, row, switch};

use crate::ui::{self, Backing, UiEvent, opened};

mod chat;
mod composer;
pub(crate) mod notify;
mod parts;
mod sidebar;
mod state;
mod top;

use state::{Shared, Shown, ThreadShown, Win};

thread_local! {
    /// The window's state, for taking down the service once the loop ends.
    static WIN: std::cell::RefCell<Option<Shared>> = const { std::cell::RefCell::new(None) };
    /// The theme the window is drawn with, for views made without a `Cx`.
    static THEME: std::cell::RefCell<Option<Theme>> = const { std::cell::RefCell::new(None) };
}

/// The theme the window is drawn with.
fn theme_now() -> Theme {
    THEME.with(|theme| theme.borrow().clone().unwrap_or_else(Theme::plasma))
}

/// Runs the window on what `ui::START` holds, until it closes; then exits.
pub fn run() -> ! {
    let start = ui::START.lock().unwrap().take().expect("ui::START must be set before the window runs");
    let options = Options { title: "Kapelle".into(), app_id: "kapelle".into(), size: (1180, 760), theme: Theme::plasma() };
    let result = zax::run(options, move |cx| window(cx, start));
    // Dropping the handle stops this window's own service and its agents.
    if let Some(win) = WIN.with(|win| win.borrow_mut().take()) {
        drop(win.commands.borrow_mut().take());
    }
    match result {
        Ok(()) => std::process::exit(0),
        Err(err) => {
            eprintln!("kapelle: the window failed: {err}");
            std::process::exit(1);
        }
    }
}

/// The window: the sidebar beside the open thread.
fn window(cx: &mut Cx, start: ui::Start) -> impl View + use<> {
    THEME.with(|theme| *theme.borrow_mut() = Some(cx.theme().clone()));
    let shown = Shown {
        sidebar: Rows::new([]),
        chat: Rows::new([]),
        thread: cx.signal(ThreadShown::default()),
        providers: cx.signal(Vec::new()),
        picked: cx.signal(None),
        problem: cx.signal(String::new()),
        service: cx.signal(String::new()),
        commands: cx.signal(Vec::new()),
        background: cx.signal(Vec::new()),
        secrets: cx.signal(Vec::new()),
        counts: cx.signal((0, 0)),
        quit_question: cx.signal(String::new()),
        refill: cx.signal((0, String::new(), String::new())),
        profiles: cx.signal(Vec::new()),
        profile: cx.signal(None),
        sidebar_hidden: cx.signal(false),
        filter: cx.signal(String::new()),
        usage: cx.signal(None),
        text_size: cx.signal(0),
        picker_asked: cx.signal(0),
    };
    let win: Shared = Rc::new(Win::new(shown, cx.window(), start.ui_file.clone(), start.open_newest, start.send.clone()));
    WIN.with(|kept| *kept.borrow_mut() = Some(win.clone()));
    notify::start(cx, &win);

    // What the service says reaches `Win::handle` on this thread.
    let handler = win.clone();
    let sender = cx.channel(move |event: UiEvent| handler.handle(event));
    let sink: EventSink = {
        let sender = sender.clone();
        let known_open = win.known_open.clone();
        Arc::new(move |event| {
            let event = match event {
                Event::ThreadOpened { thread, items, queue, .. } => opened(&known_open, thread, items, queue),
                Event::FileOpened { request, path, display, line, markdown, body } => {
                    let rows = match &body {
                        FileBody::Text { text } if markdown => reader::reader_rows(text),
                        _ => Vec::new(),
                    };
                    UiEvent::File { request, path, display, line, markdown, body, rows }
                }
                event => UiEvent::Service(event),
            };
            sender.send(event);
        })
    };
    let started = match start.service {
        Backing::Local(config) => service::spawn(config, sink),
        Backing::Remote { host, identity, name } => {
            win.shown.service.set(format!("Connecting to {}…", host.name));
            kapelle_core::access::client::spawn(host, identity, name, sink)
        }
        Backing::Service { socket } => kapelle_core::local::client::spawn(socket, sink),
    };
    if let Some(problem) = start.problem {
        win.set_problem(problem);
    }
    match started {
        Ok(service) => *win.commands.borrow_mut() = Some(service),
        Err(err) => win.set_problem(format!("Kapelle couldn't start: {err}")),
    }
    if let Some(instance) = start.instance {
        let sender = sender.clone();
        instance.serve(move |request| {
            sender.send(UiEvent::Instance(request));
        });
    }
    keys(cx, &win);

    let theme = cx.theme().clone();
    let hidden = win.shown.sidebar_hidden;
    let side = {
        let win = win.clone();
        switch(move || hidden.get(), move |hidden| {
            let view: zax::AnyView = if hidden { zax::AnyView::new(column(())) } else { zax::AnyView::new(sidebar::sidebar(win.clone())) };
            view
        })
    };
    let main = column((top::top(win.clone()), chat::chat(win.clone()).grow(1.0), composer::composer(win.clone()))).grow(1.0).background(theme.canvas);
    row((side, main)).grow(1.0).background(theme.canvas)
}

/// The window's shortcuts.
fn keys(cx: &mut Cx, win: &Shared) {
    use zax::{Key, Mods};
    let win = win.clone();
    let window = cx.window();
    cx.on_key(move |ev| {
        let ctrl = Mods { ctrl: true, ..Mods::NONE };
        let ctrl_shift = Mods { ctrl: true, shift: true, ..Mods::NONE };
        match (&ev.key, ev.mods) {
            (Key::Char('n'), m) if m == ctrl => {
                match win.open_project() {
                    Some(project) => win.new_thread(project),
                    None => win.new_scratch_chat(),
                }
                true
            }
            (Key::Char('N'), m) | (Key::Char('n'), m) if m == ctrl_shift => {
                win.new_scratch_chat();
                true
            }
            (Key::Char('b'), m) if m == ctrl => {
                let hidden = win.shown.sidebar_hidden.get_untracked();
                win.set_sidebar_hidden(!hidden);
                true
            }
            (Key::Char('q'), m) if m == ctrl => {
                window.quit();
                true
            }
            (Key::Escape, m) if m == Mods::NONE && win.can_go_back() => {
                win.go_back();
                true
            }
            _ => false,
        }
    });
}
