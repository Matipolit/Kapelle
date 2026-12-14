# Kapelle: notifications

Date: 2026-12-14 · Status: approved (proposed in conversation; the user said to move on to it)

## Intent

Kapelle's threads work for minutes at a time while the user is in another
window. Today nothing tells them a thread finished or is waiting for an
answer: they have to come back and look. A notification should bring them
back exactly when they're needed, and not otherwise.

## Goals

- **When.** A notification when a thread starts waiting for the user (a
  question, an approval, and later a secret request: the rows'
  `needs_user`), and when a turn ends (the thread stops working: Working
  → Active). A turn that ends with an error says so.
- **Not when the user is already looking.** No notification for the
  thread shown in the window while the window is active (focused).
- **Only top-level threads.** A subagent's or a task's own changes don't
  notify; their parent thread's do (a parent waiting on its user because
  of a child is the parent waiting).
- **Click opens it.** The notification's default action raises Kapelle's
  window on that thread, switching profile if the thread is in another
  one. The activation token is used, so Plasma lets the window come
  forward.
- **It goes away when answered.** Opening the thread in the window, or
  the thread no longer waiting (answered elsewhere, stopped), closes its
  notification. One notification per thread at a time: a newer one
  replaces the older.
- **Text.** Title: the thread's title (the project's name if it has none
  yet). Body: for waiting, what it waits on (the question's text, or
  "Asks to run <tool>"), for finished, the start of the last reply, cut to
  a couple of lines.
- **Settings are Plasma's.** Two events, "Waiting for you" and "Turn
  finished", in a `kapelle.notifyrc`, so System Settings → Notifications →
  Kapelle can turn either off, change its sound, or keep it out of the
  history.

## Non-goals

- A tray icon or running with the window closed: Kapelle still quits when
  its window closes.
- Replying from the notification (KNotification's reply action).
- A notifications page in Kapelle's own settings.
- Notifications from another Kapelle (stage 6).

## Approaches

1. **KNotification from QML** (`org.kde.notification`'s `Notification`,
   from `qml6-module-org-kde-notifications`): already installed, no C++
   headers or new link dependency; per-event settings in System Settings
   through the notifyrc. Costs a notifyrc that must be installed for the
   events to be configurable. **Chosen** (my call): the core design picked
   KNotification for this, and Kapelle is built from KDE's parts where they
   exist.
2. KNotification from C++: the same result, but needs
   `libkf6notifications-dev` to build and a cxx bridge. Nothing gained
   over 1.
3. `org.freedesktop.Notifications` over D-Bus directly (QtDBus is already
   linked): no notifyrc, but one switch for all of Kapelle instead of per
   event, and Kapelle redoes what KNotification does (actions,
   activation tokens). Rejected.

## How it's built (decided)

- **What notifies is decided in Rust, where it can be tested**: from the
  thread views the window already receives, a transition (started
  waiting; stopped working) on a top-level thread becomes a notification
  request with its thread, event, title and body; the window says which
  thread it shows and whether it's active, and that suppresses it. QML
  only shows and closes notifications and reports clicks.
- **The notifyrc** is `data/kapelle.notifyrc`, installed by
  `tools/build-deb.py` and `tools/build-arch.py` to
  `/usr/share/knotifications6/`, with the QML module added to their
  dependencies (`qml6-module-org-kde-notifications`; on Arch it comes with
  `knotifications`).

## Left to the builder

- How a development build (`cargo run`, not installed) finds the notifyrc,
  if KNotification shows nothing without it: check first, then either
  document a one-line install into `~/.local/share/knotifications6/` or
  have Kapelle place it there.
- The exact wording, how much of a reply the body takes, and the icon
  (Kapelle's own, or the project's).
- Where the transition logic sits (`view.rs` or `ui.rs`) and how the
  window's "shown thread, active" reaches it.
