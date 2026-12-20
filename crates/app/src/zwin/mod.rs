//! Kapelle's window drawn with zax (`--zax`), without Qt: the same service and the same rules
//! as the Qt window (`ui`), on Wayland and Vulkan, doing nothing at all while nothing changes.
//!
//! `state` is what the window knows and how the service's events change it; the rest are its
//! views: `sidebar`, `chat` (the rows of the open thread), `composer` (with the model picker),
//! `top` (the bar over the chat, and the lines that say what is wrong), and `dialogs` (the
//! questions asked over the whole window: before quitting, restarting an older service).

use std::rc::Rc;
use std::sync::Arc;

use kapelle_core::protocol::{Event, FileBody};
use kapelle_core::service::{self, EventSink};
use kapelle_core::window::reader::reader_rows;
use zax::{Cx, Options, Rows, Theme, View, ViewExt, column, rich, row, span, switch};

use parts::when;

use crate::ui::{self, Backing, UiEvent, opened};

#[cfg(test)]
mod bench;
mod activities;
mod chat;
mod composer;
mod dialogs;
mod import;
mod logos;
mod machines;
pub(crate) mod notify;
mod parts;
mod reader;
mod settings;
mod sidebar;
mod state;
mod top;
mod usage;

use state::{Page, Shared, Shown, ThreadShown, Win};

/// When Kapelle started: `KAPELLE_ZAX_TIMING=1` says how long after it the steps of starting came.
pub static STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// With `KAPELLE_ZAX_TIMING=1`: how long after starting `what` happened.
pub fn timing(what: &str) {
    if std::env::var_os("KAPELLE_ZAX_TIMING").is_some()
        && let Some(started) = STARTED.get()
    {
        eprintln!("kapelle: {what} {:.1} ms after starting", started.elapsed().as_secs_f64() * 1000.0);
    }
}

thread_local! {
    /// The window's state, for taking down the service once the loop ends.
    static WIN: std::cell::RefCell<Option<Shared>> = const { std::cell::RefCell::new(None) };
    /// The theme the window is drawn with, for views made without a `Cx`.
    static THEME: std::cell::RefCell<Option<Theme>> = const { std::cell::RefCell::new(None) };
}

/// A colour a step lighter (darker in light mode), for something under the pointer.
fn composer_hover(colour: zax::Color) -> zax::Color {
    zax::theme::over(colour, theme_now().hover)
}

/// The theme the window is drawn with.
fn theme_now() -> Theme {
    THEME.with(|theme| theme.borrow().clone().unwrap_or_else(Theme::plasma))
}

/// The value after `name` on the command line, if any.
fn argument(name: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter().position(|arg| arg == name).and_then(|at| args.get(at + 1)).cloned()
}

/// Runs the window on what `ui::START` holds, until it closes; then exits.
pub fn run() -> ! {
    let start = ui::START.lock().unwrap().take().expect("ui::START must be set before the window runs");
    timing("the window starts");
    // `KAPELLE_ZAX_SIZE=WxH`, or `--shot-width` and `--shot-height` as the Qt window takes them:
    // another size to open at (a narrow window, for pictures).
    let size = std::env::var("KAPELLE_ZAX_SIZE").ok().and_then(|size| {
        let (w, h) = size.split_once('x')?;
        Some((w.parse().ok()?, h.parse().ok()?))
    });
    let shot_size = |name: &str, default: u32| argument(name).and_then(|value| value.parse().ok()).unwrap_or(default);
    let size = size.unwrap_or((shot_size("--shot-width", 1100), shot_size("--shot-height", 720)));
    let options = Options { title: "Kapelle".into(), app_id: "kapelle".into(), size, theme: Theme::plasma() };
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

/// The signals the views read, all empty.
fn shown(cx: &mut Cx) -> Shown {
    THEME.with(|theme| *theme.borrow_mut() = Some(cx.theme().clone()));
    Shown {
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
        profiles: cx.signal(Vec::new()),
        profile: cx.signal(None),
        sidebar_hidden: cx.signal(false),
        filter: cx.signal(String::new()),
        filter_asked: cx.signal(0),
        usage: cx.signal(None),
        text_size: cx.signal(0),
        picker_asked: cx.signal(0),
        page: cx.signal(Page::Chat),
        settings: cx.signal(None),
        machines: cx.signal(Vec::new()),
        tests: cx.signal(Default::default()),
        folders: cx.signal(Default::default()),
        t3: cx.signal(Default::default()),
        remote_access: cx.signal(None),
        reader: cx.signal(None),
        job_outputs: cx.signal(Default::default()),
        onto_service: cx.signal(false),
        folded_usage: cx.signal(Default::default()),
        pictures: cx.signal(0),
        scroll_to: cx.signal((0, 0, 0.0)),
        adding_project: cx.signal(false),
        remote_host: cx.signal(String::new()),
        remote_state: cx.signal(String::new()),
        service_note: cx.signal(false),
        sidebar_width: cx.signal(sidebar::WIDTH),
        drawer_open: cx.signal(false),
        window_size: cx.signal((0.0, 0.0)),
        quotes: cx.signal(0),
        ask: cx.signal(None),
        attached: cx.signal(Default::default()),
        outdated: cx.signal(None),
    }
}

/// The window: the sidebar beside the open thread.
fn window(cx: &mut Cx, start: ui::Start) -> impl View + use<> {
    let shown = shown(cx);
    let win: Shared = Rc::new(Win::new(shown, cx.window(), start.ui_file.clone(), start.open_newest, start.send.clone()));
    *win.open_file.borrow_mut() = start.open_file.clone();
    *win.attach_first.borrow_mut() = start.attach.clone();
    // For pictures: KAPELLE_ZAX_PAGE=settings, computers, import, or remote:<machine>; and the
    // Qt window's flags: `--settings`, `--machines`, `--import-t3`, `--add-on <machine>`.
    let flag = |name: &str| std::env::args().any(|arg| arg == name);
    match std::env::var("KAPELLE_ZAX_PAGE").unwrap_or_default().as_str() {
        "settings" => win.show_page(Page::Settings),
        "computers" => win.show_page(Page::Computers),
        "import" => win.show_page(Page::Import),
        other if other.starts_with("remote:") => win.show_page(Page::RemoteFolder { machine: other["remote:".len()..].to_string() }),
        _ if flag("--settings") => win.show_page(Page::Settings),
        _ if flag("--machines") => win.show_page(Page::Computers),
        _ if flag("--import-t3") => win.show_page(Page::Import),
        _ => {
            if let Some(machine) = argument("--add-on") {
                win.show_page(Page::RemoteFolder { machine });
            }
        }
    }
    if flag("--shot-drawer") {
        win.shown.drawer_open.set(true);
    }
    // `--shot <file.png>`: a picture of the window after `--shot-delay <ms>` (3 s unless given),
    // then Kapelle quits (tools/shot.sh).
    if let Some(path) = argument("--shot") {
        let delay = argument("--shot-delay").and_then(|ms| ms.parse().ok()).unwrap_or(3000);
        let window = cx.window();
        let timer = zax::reactive::timeout(std::time::Duration::from_millis(delay), move || {
            window.screenshot(path.clone(), |done| {
                if let Err(err) = done {
                    eprintln!("kapelle: couldn't save the picture: {err}");
                }
                std::process::exit(0);
            });
        });
        let _ = timer;
    }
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
                        FileBody::Text { text } if markdown => reader_rows(text),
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
        Backing::Service { socket } => {
            win.shown.onto_service.set(true);
            // Said once, then never again.
            if !win.state.borrow().service_note_seen {
                win.shown.service_note.set(true);
            }
            kapelle_core::local::client::spawn(socket, sink)
        }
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
    {
        let adder = win.clone();
        *win.folder_picked.borrow_mut() = Some(cx.channel(move |path: std::path::PathBuf| adder.add_local_project(path)));
        let attacher = win.clone();
        *win.files_picked.borrow_mut() = Some(cx.channel(move |(images, files, problem)| attacher.attach(images, files, problem)));
    }
    activities::follow(cx, &win);
    views(cx, &win)
}

/// What the window shows of `win`, and its shortcuts.
fn views(cx: &mut Cx, win: &Shared) -> impl View + use<> {
    let win = win.clone();
    // Before `keys`: while a dialog asks, its keys come first.
    let asking = dialogs::dialogs(cx, win.clone());
    keys(cx, &win);

    let theme = cx.theme().clone();
    let hidden = win.shown.sidebar_hidden;
    let width = win.shown.sidebar_width;
    let drawer = win.shown.drawer_open;
    // The window's size: below 40 grid units the sidebar is a drawer over the chat, as the Qt
    // window's is.
    let window_size = win.shown.window_size;
    let narrow = move || window_size.with(|size| size.0 > 0.0 && size.0 < 40.0 * parts::GRID);
    *win.narrow.borrow_mut() = Some(Rc::new(narrow));
    {
        // Going narrow or wide puts the drawer away; so does opening a thread or a page.
        let mut was = (false, None, Page::Chat);
        let (thread, page) = (win.shown.thread, win.shown.page);
        zax::reactive::effect(move || {
            let now = (narrow(), thread.with(|shown| shown.id), page.get());
            if now != was {
                was = now;
                zax::reactive::untrack(|| drawer.set(false));
            }
        });
    }
    // The window's title: the thread's, then Kapelle (on its host, for a window on another one).
    {
        let window = cx.window();
        let (thread, host) = (win.shown.thread, win.shown.remote_host);
        zax::reactive::effect(move || {
            let title = thread.with(|shown| if shown.id.is_some() && !shown.title.is_empty() { format!("{} — ", shown.title) } else { String::new() });
            let kapelle = host.with(|host| if host.is_empty() { "Kapelle".to_string() } else { format!("Kapelle on {host}") });
            window.set_title(format!("{title}{kapelle}"));
        });
    }
    // How wide the sidebar is now: dragged in a wide window (none while hidden); in a narrow one,
    // the drawer's, out of the flow, at most 85% of the window.
    let in_flow = move || if narrow() || hidden.get() { 0.0 } else { width.get() };
    let shown_width = move || {
        if narrow() {
            if drawer.get() { width.get().min(window_size.with(|size| size.0) * 0.85) } else { 0.0 }
        } else {
            in_flow()
        }
    };
    // Built once and kept: its filter and where its list is scrolled to stay, hidden or not.
    let side = column((sidebar::sidebar(win.clone()).width(move || width.get().max(sidebar::NARROWEST)),))
        .width(shown_width)
        .clip()
        .border(1.0, theme.border)
        .layout(|s| {
            use zax::taffy::{LengthPercentageAuto as L, Position, Rect};
            s.position = Position::Absolute;
            s.inset = Rect { left: L::length(0.0), right: L::auto(), top: L::length(0.0), bottom: L::length(0.0) };
        });
    let spacer = column(()).width(in_flow).layout(|s| s.flex_shrink = 0.0);
    // The splitter: dragged, the sidebar follows; let go, its width is kept for next time.
    let splitter = {
        let win = win.clone();
        let mut from = 0.0f32;
        when(move || !narrow() && !hidden.get(), move || {
            let win = win.clone();
            column(())
                .width(6.0)
                .cursor(zax::CursorShape::ColResize)
                .on_drag(move |drag: zax::Drag| {
                    let most = (window_size.with(|size| size.0) * 0.6).max(sidebar::NARROWEST);
                    match drag.phase {
                        zax::DragPhase::Start => from = width.get_untracked(),
                        zax::DragPhase::Move => width.set((from + drag.total().0).clamp(sidebar::NARROWEST, most)),
                        zax::DragPhase::End => win.set_sidebar_width(width.get_untracked()),
                    }
                })
                .layout(move |s| {
                    use zax::taffy::{LengthPercentageAuto as L, Position, Rect};
                    s.position = Position::Absolute;
                    s.inset = Rect { left: L::auto(), right: L::auto(), top: L::length(0.0), bottom: L::length(0.0) };
                })
                .offset(move || (width.get() - 3.0, 0.0))
        })
    };
    // Narrow: a dimmed chat under the open drawer (a press puts it away), and an edge to swipe
    // it out from.
    let backdrop = when(move || narrow() && drawer.get(), move || {
        column(()).background([0.0, 0.0, 0.0, 0.4]).on_click(move || drawer.set(false)).layout(|s| {
            use zax::taffy::{LengthPercentageAuto as L, Position, Rect};
            s.position = Position::Absolute;
            s.inset = Rect { left: L::length(0.0), right: L::length(0.0), top: L::length(0.0), bottom: L::length(0.0) };
        })
    });
    let edge = when(move || narrow() && !drawer.get(), move || {
        column(())
            .width(12.0)
            .on_drag(move |drag: zax::Drag| {
                if drag.total().0 > 40.0 {
                    drawer.set(true);
                }
            })
            .layout(|s| {
                use zax::taffy::{LengthPercentageAuto as L, Position, Rect};
                s.position = Position::Absolute;
                s.inset = Rect { left: L::length(0.0), right: L::auto(), top: L::length(0.0), bottom: L::length(0.0) };
            })
    });
    let page = win.shown.page;
    // Files dropped on the chat or the composer join the message.
    let dropping = cx.signal(false);
    let thread_shown = win.shown.thread;
    let attachable = move || thread_shown.with(|shown| shown.id.is_some() && shown.read_only.is_empty());
    let drop_note = {
        let theme = theme.clone();
        when(move || dropping.get() && attachable(), move || {
            let [r, g, b, _] = theme.accent;
            column((rich(vec![span("Drop to attach").weight(600)]).size(theme.type_scale.title).color(theme.accent),))
                .align_center()
                .justify_center()
                .background([r, g, b, 0.12])
                .border(2.0, theme.accent)
                .radius(zax::radius::LARGE)
                .layout(|s| {
                    use zax::taffy::{LengthPercentageAuto as L, Position, Rect};
                    s.position = Position::Absolute;
                    s.inset = Rect { left: L::length(8.0), right: L::length(8.0), top: L::length(8.0), bottom: L::length(8.0) };
                })
        })
    };
    // The chat stays built while a page shows over the window: its rows and scroll are kept.
    let main = {
        let win = win.clone();
        column((top::top(win.clone()), machines::away(win.clone()), chat::chat(win.clone()).grow(1.0), composer::composer(win.clone(), cx.text_focus()), drop_note))
            .grow(1.0)
            .min_width(0.0)
            .background(theme.canvas)
            .drop_hover(dropping)
            .on_drop(move |dropped: zax::Dropped| {
                if !attachable() || dropped.paths.is_empty() {
                    return;
                }
                let Some(sender) = win.files_picked.borrow().clone() else { return };
                let paths = dropped.paths;
                std::thread::spawn(move || sender.send(composer::read_paths(paths)));
            })
    };
    // A page (settings, the reader, …) is a layer over the whole window, the sidebar too, as the
    // Qt window's are; its head leads back to the chat.
    let pages = {
        let win = win.clone();
        switch(move || page.get(), move |shown| match shown {
            Page::Chat => zax::AnyView::new(column(())),
            Page::Settings => zax::AnyView::new(settings::page(win.clone()).grow(1.0)),
            Page::Computers => zax::AnyView::new(machines::page(win.clone()).grow(1.0)),
            Page::Reader => zax::AnyView::new(reader::page(win.clone()).grow(1.0)),
            Page::Import => zax::AnyView::new(import::page(win.clone()).grow(1.0)),
            Page::RemoteFolder { machine } => zax::AnyView::new(machines::remote_folder(win.clone(), machine).grow(1.0)),
        })
        .background(move || if page.with(|page| *page == Page::Chat) { [0.0; 4] } else { theme.canvas })
        .visible(move || page.with(|page| *page != Page::Chat))
        .layout(|s| {
            use zax::taffy::{LengthPercentageAuto as L, Position, Rect};
            s.position = Position::Absolute;
            s.inset = Rect { left: L::length(0.0), right: L::length(0.0), top: L::length(0.0), bottom: L::length(0.0) };
        })
    };
    let questions = dialogs::modal(win.shown.ask);
    row((spacer, main, backdrop, edge, side, splitter, pages, asking, questions)).grow(1.0).background(theme.canvas).measure(window_size)
}

/// The window's shortcuts.
fn keys(cx: &mut Cx, win: &Shared) {
    use zax::{Key, Mods};
    let win = win.clone();
    cx.on_key(move |ev| {
        let ctrl = Mods { ctrl: true, ..Mods::NONE };
        let ctrl_shift = Mods { ctrl: true, shift: true, ..Mods::NONE };
        match (&ev.key, ev.mods) {
            // A new thread in the open thread's project, when it has one.
            (Key::Char('n'), m) if m == ctrl => match win.open_project() {
                Some(project) => {
                    win.new_thread(project);
                    true
                }
                None => false,
            },
            (Key::Char('N'), m) | (Key::Char('n'), m) if m == ctrl_shift => {
                win.new_scratch_chat();
                true
            }
            // F9 (as Dolphin and the Qt window toggle their sidebars), and Ctrl+B: the drawer in a
            // narrow window.
            (Key::Other(0xffc6), m) | (Key::Char('b'), m) if m == Mods::NONE && ev.key == Key::Other(0xffc6) || m == ctrl && ev.key == Key::Char('b') => {
                if win.is_narrow() {
                    win.shown.drawer_open.update(|open| *open = !*open);
                } else {
                    let hidden = win.shown.sidebar_hidden.get_untracked();
                    win.set_sidebar_hidden(!hidden);
                }
                true
            }
            // F11 (and the system's full-screen key): full screen, or back.
            (Key::Other(0xffc8), m) if m == Mods::NONE => {
                win.window.toggle_fullscreen();
                true
            }
            // The sidebar brought out, for filtering its threads.
            (Key::Char('k'), m) if m == ctrl => {
                if win.is_narrow() {
                    win.shown.drawer_open.set(true);
                } else if win.shown.sidebar_hidden.get_untracked() {
                    win.set_sidebar_hidden(false);
                }
                win.shown.filter_asked.update(|n| *n += 1);
                true
            }
            // Back from a page, unless it says otherwise (a running import).
            (Key::Escape, m) if m == Mods::NONE && win.shown.page.with_untracked(|page| *page != Page::Chat) => {
                win.leave_page();
                true
            }
            (Key::Escape, m) if m == Mods::NONE && win.can_go_back() => {
                win.go_back();
                true
            }
            (Key::Char(','), m) if m == ctrl => {
                win.show_page(Page::Settings);
                true
            }
            _ => false,
        }
    });
}
