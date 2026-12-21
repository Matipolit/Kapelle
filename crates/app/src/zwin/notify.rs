//! Notifications through the desktop's notification service, over D-Bus with zbus (no Qt event
//! loop), as the Qt window's KNotifications show them: one per thread, its title as the service
//! gives it, its body escaped (the server reads markup), Kapelle's desktop entry, and for a chat
//! waiting for an answer the sound `kapelle.notifyrc` gives that event. A thread the user sees
//! (the window in front, no page over the chat, the thread open) gets none; the open thread's
//! closes when the chat comes into view, and one that no longer says anything true (a thread that
//! stopped waiting, or is gone) closes. A click brings Kapelle forward on its thread, in its
//! profile, with the activation token the desktop gave.
//!
//! Plasma tells a click (`ActionInvoked`, after its `ActivationToken`) only to the connection
//! that showed the notification, so one connection, on a thread of its own, both shows them and
//! hears the clicks. `notify-send` did both too, but asked the server's capabilities without
//! waiting for the answer, took actions for unsupported, and showed every notification without
//! one: nothing could be clicked.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::mpsc;

use kapelle_core::model::Id;
use kapelle_core::protocol::NotifyKind;
use zax::{Cx, Sender, Signal};
use zbus::blocking::{Connection, MessageIterator};
use zbus::zvariant::Value;

use super::state::{Page, Shared, Win};

thread_local! {
    /// Whether the window is in front, for `notify` to tell whether the user sees the chat.
    static ACTIVE: RefCell<Option<Signal<bool>>> = const { RefCell::new(None) };
}

/// What the connection's thread is asked to do.
enum Ask {
    /// Show `thread`'s notification, in place of the one with that id if it has one up.
    Show { thread: Id, kind: NotifyKind, title: String, body: String, replace: Option<u32> },
    /// Close the notification with that id.
    Close(u32),
}

/// Where `notify` and `unnotify` send what they ask; `None` until `start`, or if there is no
/// session bus.
static ASKS: Mutex<Option<mpsc::Sender<Ask>>> = Mutex::new(None);

/// The notification each thread has up: the id the notification service gave it, and what it
/// says.
static SHOWN: Mutex<Option<HashMap<Id, (u32, NotifyKind)>>> = Mutex::new(None);

/// The sound of a chat waiting, as `kapelle.notifyrc` gives it.
const WAITING_SOUND: &str = "/usr/share/sounds/Oxygen-Im-Message-In.ogg";

const DEST: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// Starts the connection and listens for clicks; until this runs, nothing is shown.
pub fn start(cx: &mut Cx, win: &Shared) {
    let opener = win.clone();
    let clicked = cx.channel(move |(thread, token): (Id, Option<String>)| opened(&opener, thread, token));
    let active = cx.window_active();
    ACTIVE.with(|shown| *shown.borrow_mut() = Some(active));
    connect(clicked);
    // The chat comes into view (the window in front, no page over it): its thread is seen.
    let (page, thread) = (win.shown.page, win.shown.thread);
    zax::reactive::effect(move || {
        let looking = active.get() && page.with(|page| *page == Page::Chat);
        let open = thread.with(|shown| shown.id);
        if let (true, Some(open)) = (looking, open) {
            zax::reactive::untrack(|| unnotify(open));
        }
    });
}

/// Connects to the session bus off the window's thread: one thread shows and closes
/// notifications as asked, another hears their clicks and sends them to `clicked`.
fn connect(clicked: Sender<(Id, Option<String>)>) {
    let (asks, asked) = mpsc::channel();
    *ASKS.lock().unwrap() = Some(asks);
    let started = std::thread::Builder::new().name("kapelle-notify".into()).spawn(move || {
        let connection = match Connection::session() {
            Ok(connection) => connection,
            Err(err) => {
                log::warn!("no notifications: couldn't reach the session bus: {err}");
                *ASKS.lock().unwrap() = None;
                return;
            }
        };
        let listening = connection.clone();
        let heard = move |thread, token| {
            clicked.send((thread, token));
        };
        if let Err(err) = std::thread::Builder::new().name("kapelle-notify-clicks".into()).spawn(move || hear_clicks(&listening, heard)) {
            log::warn!("notifications can't be clicked: couldn't start their thread: {err}");
        }
        for ask in asked {
            match ask {
                Ask::Show { thread, kind, title, body, replace } => match show(&connection, kind, &title, &body, replace) {
                    Ok(id) => {
                        SHOWN.lock().unwrap().get_or_insert_with(HashMap::new).insert(thread, (id, kind));
                    }
                    Err(err) => log::warn!("couldn't show a notification: {err}"),
                },
                Ask::Close(id) => {
                    if let Err(err) = connection.call_method(Some(DEST), PATH, Some(DEST), "CloseNotification", &(id,)) {
                        log::debug!("couldn't close notification {id}: {err}");
                    }
                }
            }
        }
    });
    if let Err(err) = started {
        log::warn!("no notifications: couldn't start their thread: {err}");
        *ASKS.lock().unwrap() = None;
    }
}

/// Shows a notification, in place of `replace` if given: its id.
fn show(connection: &Connection, kind: NotifyKind, title: &str, body: &str, replace: Option<u32>) -> zbus::Result<u32> {
    let mut hints: HashMap<&str, Value> = HashMap::new();
    hints.insert("desktop-entry", Value::from("kapelle"));
    if kind == NotifyKind::Waiting && std::path::Path::new(WAITING_SOUND).exists() {
        hints.insert("sound-file", Value::from(WAITING_SOUND));
    }
    let actions = ["default", "Open"];
    let reply = connection.call_method(Some(DEST), PATH, Some(DEST), "Notify", &("Kapelle", replace.unwrap_or(0), "kapelle", title, escaped(body), &actions[..], hints, -1i32))?;
    reply.body().deserialize::<u32>()
}

/// Hears the notification service's signals to this connection: a click on one of Kapelle's
/// notifications goes to `clicked`, with the activation token that came before it.
fn hear_clicks(connection: &Connection, clicked: impl Fn(Id, Option<String>)) {
    let rule = zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal).interface(DEST).and_then(|rule| rule.path(PATH)).map(|rule| rule.build());
    let messages = match rule.and_then(|rule| MessageIterator::for_match_rule(rule, connection, None)) {
        Ok(messages) => messages,
        Err(err) => {
            log::warn!("notifications can't be clicked: couldn't listen for it: {err}");
            return;
        }
    };
    // Each notification's token, from its `ActivationToken` until its `ActionInvoked`.
    let mut tokens: HashMap<u32, String> = HashMap::new();
    for message in messages.flatten() {
        let header = message.header();
        let Some(member) = header.member() else { continue };
        let body = message.body();
        match member.as_str() {
            "ActivationToken" => {
                if let Ok((id, token)) = body.deserialize::<(u32, String)>() {
                    tokens.insert(id, token);
                }
            }
            "ActionInvoked" => {
                let Ok((id, action)) = body.deserialize::<(u32, String)>() else { continue };
                let token = tokens.remove(&id).filter(|token| !token.is_empty());
                if action == "default"
                    && let Some(thread) = thread_shown_as(id)
                {
                    clicked(thread, token);
                }
            }
            "NotificationClosed" => {
                if let Ok((id, _)) = body.deserialize::<(u32, u32)>() {
                    tokens.remove(&id);
                }
            }
            _ => {}
        }
    }
}

/// The thread whose notification has the id `id`.
fn thread_shown_as(id: u32) -> Option<Id> {
    SHOWN.lock().unwrap().as_ref()?.iter().find(|(_, (shown, _))| *shown == id).map(|(thread, _)| *thread)
}

/// Whether the user sees the chat: the window in front, with no page over it.
fn looking(win: &Win, active: bool) -> bool {
    active && win.window.shown().get_untracked() && win.shown.page.with_untracked(|page| *page == Page::Chat)
}

/// A notification was clicked: Kapelle comes forward on its thread, in its profile; a thread
/// deleted since only brings the window forward. The pages over the chat go, unless one asks
/// something or an import runs; the keyboard goes to the secret the agent asks for, if any.
fn opened(win: &Shared, thread: Id, token: Option<String>) {
    if win.exists(thread) {
        if let Some(profile) = win.profile_of_thread(thread) {
            win.show_profile(profile);
        }
        win.pick_thread(thread);
        if win.shown.page.with_untracked(|page| *page != Page::Chat) {
            win.leave_page();
        }
        win.answer_notified(thread);
    }
    win.window.show(token);
}

/// Shows `thread`'s notification, or replaces the one it has, unless the user sees it.
pub fn notify(win: &Win, thread: Id, kind: NotifyKind, title: String, body: String) {
    let Some(active) = ACTIVE.with(|active| active.borrow().map(|active| active.get_untracked())) else { return };
    if looking(win, active) && win.open() == Some(thread) {
        return;
    }
    let replace = SHOWN.lock().unwrap().as_ref().and_then(|shown| shown.get(&thread).map(|(id, _)| *id));
    ask(Ask::Show { thread, kind, title, body, replace });
}

/// Hands `what` to the connection's thread, if there is one.
fn ask(what: Ask) {
    if let Some(asks) = ASKS.lock().unwrap().as_ref() {
        let _ = asks.send(what);
    }
}

/// `text` as a notification server shows it: it reads the body as markup, so a reply's
/// `Vec<String>` or `a < b` would lose what looks like a tag.
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Closes `thread`'s notification, if it has one up.
pub fn unnotify(thread: Id) {
    let Some((id, _)) = SHOWN.lock().unwrap().as_mut().and_then(|shown| shown.remove(&thread)) else { return };
    ask(Ask::Close(id));
}

/// Closes the notifications that no longer say anything true: a thread that stopped waiting, or
/// is gone. `waiting(thread)` is `None` for a thread gone, else whether it waits for the user.
pub fn close_stale(waiting: impl Fn(Id) -> Option<bool>) {
    let stale: Vec<Id> = SHOWN.lock().unwrap().as_ref().map_or_else(Vec::new, |shown| {
        shown
            .iter()
            .filter(|(thread, (_, kind))| match waiting(**thread) {
                Some(waits) => *kind == NotifyKind::Waiting && !waits,
                None => true,
            })
            .map(|(thread, _)| *thread)
            .collect()
    });
    for thread in stale {
        unnotify(thread);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_body_is_escaped_for_markup() {
        assert_eq!(super::escaped("Vec<String> & a > b"), "Vec&lt;String&gt; &amp; a &gt; b");
    }

    /// Against the desktop's own notification service (Plasma's, which can invoke an action as a
    /// click does): a notification shown is clicked, and the click names its thread. It shows a
    /// notification for a moment, so it runs only when asked:
    /// `cargo test -p kapelle --bin kapelle -- --ignored a_click_on_a_notification`.
    #[test]
    #[ignore]
    fn a_click_on_a_notification_names_its_thread() {
        let connection = Connection::session().expect("a session bus");
        let listening = connection.clone();
        let (heard, clicks) = mpsc::channel();
        std::thread::spawn(move || hear_clicks(&listening, move |thread, token| heard.send((thread, token)).unwrap()));
        // The listener's match rule is in place before the click.
        std::thread::sleep(std::time::Duration::from_millis(300));
        let thread = Id::new();
        let id = show(&connection, NotifyKind::Finished, "Kapelle's test", "A click on this is a test's.", None).expect("shown");
        SHOWN.lock().unwrap().get_or_insert_with(HashMap::new).insert(thread, (id, NotifyKind::Finished));
        // Clicked as the user would, from another connection.
        let clicker = Connection::session().unwrap();
        clicker.call_method(Some(DEST), PATH, Some("org.kde.NotificationManager"), "InvokeAction", &(id, "default")).expect("Plasma's InvokeAction");
        let (clicked, _token) = clicks.recv_timeout(std::time::Duration::from_secs(5)).expect("the click was heard");
        assert_eq!(clicked, thread);
        let _ = connection.call_method(Some(DEST), PATH, Some(DEST), "CloseNotification", &(id,));
    }
}
