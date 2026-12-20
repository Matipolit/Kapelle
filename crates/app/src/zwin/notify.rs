//! Notifications through the desktop's notification service, with `notify-send` (no Qt event
//! loop, no D-Bus library), as the Qt window's KNotifications show them: one per thread, its title
//! as the service gives it, its body escaped (the server reads markup), Kapelle's desktop entry,
//! and for a chat waiting for an answer the sound `kapelle.notifyrc` gives that event. A thread
//! the user sees (the window in front, no page over the chat, the thread open) gets none; the
//! open thread's closes when the chat comes into view, and one that no longer says anything true
//! (a thread that stopped waiting, or is gone) closes. A click brings Kapelle forward on its
//! thread, in its profile, with the activation token the desktop gave.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use kapelle_core::model::Id;
use kapelle_core::protocol::NotifyKind;
use zax::{Cx, Sender, Signal};

use super::state::{Page, Shared, Win};

struct Notifier {
    /// A click on a thread's notification, with the activation token if the desktop gave one.
    clicked: Sender<(Id, Option<String>)>,
    active: Signal<bool>,
}

thread_local! {
    static NOTIFIER: RefCell<Option<Notifier>> = const { RefCell::new(None) };
}

/// The notification each thread has up: the id the notification service gave it, and what it
/// says.
static SHOWN: Mutex<Option<HashMap<Id, (u32, NotifyKind)>>> = Mutex::new(None);

/// The sound of a chat waiting, as `kapelle.notifyrc` gives it.
const WAITING_SOUND: &str = "/usr/share/sounds/Oxygen-Im-Message-In.ogg";

/// Starts listening for clicks; until this runs, nothing is shown.
pub fn start(cx: &mut Cx, win: &Shared) {
    let opener = win.clone();
    let clicked = cx.channel(move |(thread, token): (Id, Option<String>)| opened(&opener, thread, token));
    let active = cx.window_active();
    NOTIFIER.with(|notifier| *notifier.borrow_mut() = Some(Notifier { clicked, active }));
    // The chat comes into view (the window in front, no page over it): its thread is seen.
    let (seer, page, thread) = (win.clone(), win.shown.page, win.shown.thread);
    zax::reactive::effect(move || {
        let looking = active.get() && page.with(|page| *page == Page::Chat);
        let open = thread.with(|shown| shown.id);
        if let (true, Some(open)) = (looking, open) {
            zax::reactive::untrack(|| {
                let _ = &seer;
                unnotify(open);
            });
        }
    });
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
    let Some((clicked, active)) = NOTIFIER.with(|notifier| notifier.borrow().as_ref().map(|n| (n.clicked.clone(), n.active.get_untracked()))) else { return };
    if looking(win, active) && win.open() == Some(thread) {
        return;
    }
    let replace = SHOWN.lock().unwrap().as_ref().and_then(|shown| shown.get(&thread).map(|(id, _)| *id));
    let mut command = Command::new("notify-send");
    command.args(["--app-name=Kapelle", "--icon=kapelle", "--hint=string:desktop-entry:kapelle", "--print-id", "--action=default=Open"]);
    if kind == NotifyKind::Waiting && std::path::Path::new(WAITING_SOUND).exists() {
        command.arg(format!("--hint=string:sound-file:{WAITING_SOUND}"));
    }
    if let Some(id) = replace {
        command.arg(format!("--replace-id={id}"));
    }
    // The activation token comes through a pipe of its own, on the child's fd 3.
    let token_pipe = pipe();
    if let Some((_, write)) = &token_pipe {
        let fd = std::os::fd::AsRawFd::as_raw_fd(write);
        command.arg("--activation-token-fd=3");
        // SAFETY: between fork and exec, only dup2, which is async-signal-safe.
        unsafe {
            command.pre_exec(move || if libc::dup2(fd, 3) < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) });
        }
    }
    command.arg(title).arg(escaped(&body)).stdout(Stdio::piped()).stderr(Stdio::null());
    let Ok(mut child) = command.spawn() else {
        log::warn!("couldn't run notify-send for a notification");
        return;
    };
    // Our copy of the write end goes, so the read end ends when notify-send exits.
    let token_read = token_pipe.map(|(read, write)| {
        drop(write);
        read
    });
    let clicked = Arc::new(clicked);
    std::thread::spawn(move || {
        let Some(out) = child.stdout.take() else { return };
        let mut lines = BufReader::new(out).lines();
        if let Some(Ok(first)) = lines.next()
            && let Ok(id) = first.trim().parse::<u32>()
        {
            SHOWN.lock().unwrap().get_or_insert_with(HashMap::new).insert(thread, (id, kind));
        }
        for line in lines.map_while(Result::ok) {
            if line.trim() == "default" {
                let token = token_read.as_ref().and_then(|read| {
                    let mut text = String::new();
                    let mut file = std::fs::File::from(read.try_clone().ok()?);
                    file.read_to_string(&mut text).ok()?;
                    let text = text.trim().to_string();
                    (!text.is_empty()).then_some(text)
                });
                clicked.send((thread, token));
            }
        }
        let _ = child.wait();
    });
}

/// A pipe, both ends closed on exec (the child gets the write end as fd 3 by `dup2`).
fn pipe() -> Option<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    // SAFETY: pipe2 writes two descriptors into `fds`, which are then owned here.
    unsafe {
        if libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) != 0 {
            return None;
        }
        Some((OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])))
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
    let _ = Command::new("gdbus")
        .args(["call", "--session", "--dest", "org.freedesktop.Notifications", "--object-path", "/org/freedesktop/Notifications", "--method", "org.freedesktop.Notifications.CloseNotification", &id.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|mut child| std::thread::spawn(move || child.wait()));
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
    #[test]
    fn a_body_is_escaped_for_markup() {
        assert_eq!(super::escaped("Vec<String> & a > b"), "Vec&lt;String&gt; &amp; a &gt; b");
    }
}
