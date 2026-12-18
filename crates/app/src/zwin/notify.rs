//! Notifications through the desktop's notification service, with `notify-send` (no Qt, no
//! D-Bus library): one per thread, replaced as it changes, closed when the thread is opened.
//! Clicking one opens its thread and shows the window.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use kapelle_core::model::Id;
use kapelle_core::protocol::NotifyKind;
use zax::{Cx, Sender, Signal};

use super::state::{Shared, Win};

struct Notifier {
    /// A click on a thread's notification.
    clicked: Sender<Id>,
    active: Signal<bool>,
}

thread_local! {
    static NOTIFIER: RefCell<Option<Notifier>> = const { RefCell::new(None) };
}

/// The notification each thread has up, by the id the notification service gave it.
static SHOWN: Mutex<Option<HashMap<Id, u32>>> = Mutex::new(None);

/// Starts listening for clicks; until this runs, nothing is shown.
pub fn start(cx: &mut Cx, win: &Shared) {
    let opener = win.clone();
    let clicked = cx.channel(move |thread: Id| {
        opener.pick_thread(thread);
        opener.window.show(None);
    });
    let active = cx.window_active();
    NOTIFIER.with(|notifier| *notifier.borrow_mut() = Some(Notifier { clicked, active }));
}

/// Shows `thread`'s notification, or replaces the one it has, unless it is open in the window
/// while the window is in front.
pub fn notify(win: &Win, thread: Id, kind: NotifyKind, title: String, body: String) {
    let Some((clicked, active)) = NOTIFIER.with(|notifier| notifier.borrow().as_ref().map(|n| (n.clicked.clone(), n.active.get_untracked()))) else { return };
    if active && win.open() == Some(thread) && win.window.shown().get_untracked() {
        return;
    }
    let summary = match kind {
        NotifyKind::Waiting => format!("Waiting for you: {title}"),
        NotifyKind::Finished => format!("Turn finished: {title}"),
        NotifyKind::Failed => format!("Turn failed: {title}"),
    };
    let replace = SHOWN.lock().unwrap().as_ref().and_then(|shown| shown.get(&thread).copied());
    let mut command = Command::new("notify-send");
    command.args(["--app-name=Kapelle", "--icon=kapelle", "--print-id", "--action=default=Open"]);
    if let Some(id) = replace {
        command.arg(format!("--replace-id={id}"));
    }
    command.arg(summary).arg(body).stdout(Stdio::piped()).stderr(Stdio::null());
    let Ok(mut child) = command.spawn() else {
        log::warn!("couldn't run notify-send for a notification");
        return;
    };
    let clicked = Arc::new(clicked);
    std::thread::spawn(move || {
        let Some(out) = child.stdout.take() else { return };
        let mut lines = BufReader::new(out).lines();
        if let Some(Ok(first)) = lines.next()
            && let Ok(id) = first.trim().parse::<u32>()
        {
            SHOWN.lock().unwrap().get_or_insert_with(HashMap::new).insert(thread, id);
        }
        for line in lines.map_while(Result::ok) {
            if line.trim() == "default" {
                clicked.send(thread);
            }
        }
        let _ = child.wait();
    });
}

/// Closes `thread`'s notification, if it has one up.
pub fn unnotify(thread: Id) {
    let Some(id) = SHOWN.lock().unwrap().as_mut().and_then(|shown| shown.remove(&thread)) else { return };
    let _ = Command::new("gdbus")
        .args(["call", "--session", "--dest", "org.freedesktop.Notifications", "--object-path", "/org/freedesktop/Notifications", "--method", "org.freedesktop.Notifications.CloseNotification", &id.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|mut child| std::thread::spawn(move || child.wait()));
}
