# Kapelle: profiles

Date: 2026-11-26 · Status: built

## Intent

The user's projects divide into work and personal ones. Profiles split
them: on the Plasma activity "Work" the window shows the work projects and
their chats, on "Personal" the personal ones, without the user switching
anything. The other profile is out of the way, not locked away. It is one
click from the switcher, which also says when a chat there needs the user.

This is a grouping inside one Kapelle: one window, one database, one set
of settings. Claude Code logins and subscriptions are not a profile's
concern.

## Goals

- **Profiles** are made, renamed, removed and tied to an activity in
  Settings (a "Profiles" section). Each has a name and at most one
  activity.
- **The switcher.** With two or more profiles, the top of the sidebar
  shows the current profile as a drop-down. The sidebar (projects, Scratch,
  Working, Settled) shows only that profile's. Beside the drop-down is
  the number of chats in *other* profiles waiting for the user (a question
  or a permission prompt, the rows' `needs_user`). The drop-down lists
  each profile with its own count. With one profile or none, nothing
  changes from today. While the sidebar is hidden, its button in the
  title bar carries the waiting count for every profile
  (`2026-11-26-kapelle-sidebar-hiding-design.md`); the session gives QML
  that count.

  ```
  [ Work ▾ ]   Personal · 1 ●
  + New scratch chat
  🔍 Filter threads…
  ```
- **Following the activity.** When Plasma's current activity changes to
  one tied to a profile, the window switches to that profile. A switch by
  hand holds until the next activity change. An activity tied to no
  profile leaves the profile as it is. At start, the current activity's
  profile if it has one, otherwise the profile last shown.
- **Each profile remembers its open thread.** Switching back opens the
  thread that was open there (or nothing, if none was). Drafts are per
  thread already and are untouched.
- **Moving.** A project's menu has "Move to ▸ <profile>" (with two or more
  profiles). A scratch chat's menu has the same, since scratch chats have
  no project of their own to carry a profile. A move can be made at any
  time, to any profile and back, as often as the user likes. It changes
  only which profile lists the project: its threads, running agents,
  queued messages and drafts carry on untouched. A thread of the moved
  project that is open stays open; it is listed in the profile it went to.
- **Where new things go:** a new project, a new scratch chat and the
  projects and scratch chats the T3 import makes go into the profile
  shown. An import into a project that already exists leaves that
  project's profile as it is.
- **Existing projects** all start in the first profile, untouched until
  moved.

## Non-goals

- Separate settings, Claude Code configuration or accounts per profile.
- Stopping, pausing or hiding the agents of a profile not shown: they run
  on, and their chats wait to be looked at.
- Keeping one profile's chats from being seen (privacy, screen sharing).
  The badge and the switcher show that the others exist.
- Ordering profiles by hand, colours or icons for them.
- Activities on desktops other than Plasma. Without KDE's activity
  manager, profiles work and the activity choice isn't offered.
- Profiles for another machine's projects beyond what the same field on
  a project gives.

## Anti-goals

- **Profiles never lose or delete anything.** Removing a profile moves
  its projects and scratch chats back to the first profile. They are
  never removed with it.
- **One profile changes nothing.** A user who never makes a second
  profile sees today's Kapelle.

## Approaches

Where a profile lives:

1. **A label on projects inside one Kapelle**: chosen by the user. One
   window that switches what it shows; moving a project is one field.
2. **The existing `--profile` data folders, extended**: a Kapelle per
   activity, projects copied between databases, windows pinned to
   activities by KWin rules (Wayland lets no app do it itself), two
   Kapelles in memory. Rejected.

Where the list of profiles is kept:

1. **`config.json`**: chosen by the user. Activities are this computer's
   (ids from its activity manager), as the config is; no database change,
   so a patch version.
2. **A table in the database.** A format change (minor version) for no
   gain. Rejected.

How Kapelle hears of activities: **Qt's D-Bus module from a little C++**
(as `clipboard.cpp` is), against `org.kde.ActivityManager`. No new Rust
dependency, and Qt is linked already. *(My call.)*

## Design

### Renaming the old `--profile` (agreed with the user)

What `--profile` was (a separate data folder, used for test data and for
picking the data on another machine) becomes `--data <name>`, so
"profile" means one thing.

- `--data` replaces `--profile` in the help, README and tests.
  `--profile` stays as a hidden alias. The relay keeps passing
  `--profile` to the other machine's Kapelle, so an older Kapelle there
  still follows: the protocol between two Kapelles doesn't change.
  *(My call.)*
- `MachineConfig.profile` keeps its name, in Rust and in `config.json`
  (only its comment says it is the data's name), so an older Kapelle
  reading the same config still finds it and this stays a patch. *(Built
  so: the remote-projects branch uses the field by that name.)*
- `Paths::for_profile` becomes `Paths::for_data`. The folders on disk
  stay where they are (`…/kapelle/profiles/<name>`), so no existing data
  moves. *(My call: moving folders risks data for a name.)*

### Model

- `Config` gains `profiles: Vec<Profile>` (serde default: empty), with
  `Profile { id: Id, name: String, activity: Option<String> }`. The
  activity is Plasma's activity id (a UUID string).
- `Project` gains `profile: Option<Id>` and `Thread` gains
  `profile: Option<Id>`, both serde default `None`, in the JSON bodies:
  no schema change. Only scratch chats set the thread's.
- **Which profile a project or scratch chat is in:** its `profile` if
  that names a profile in the config, otherwise the first profile. An
  unknown or missing id means the first. Removing a profile is then just
  removing it from the config. The stale ids fall back by themselves and
  are rewritten when next moved. *(My call: no sweep over the database.)*
- One pure function in the core decides it
  (`profiles::of_project(&config.profiles, &project)`,
  `of_thread(…, &thread, &project)`), so the sidebar, the counts and the
  window agree.

### Service

- New commands: `AddProfile { name }`, `RenameProfile { profile, name }`,
  `RemoveProfile { profile }`, `SetProfileActivity { profile, activity:
  Option<String> }` (taking the activity off any other profile that had
  it), `MoveProject { project, profile }` and `MoveThread { thread,
  profile }` (scratch chats only). The config is written as
  `set_text_size` writes it; the store as `RenameProject` writes it.
- `AddProject`, `Send` (for a scratch chat's first message) and the T3
  import's command gain `profile: Option<Id>` (serde default), the
  profile shown. A `Send` to a thread that exists ignores it.
- The sidebar event carries the profiles, so the window has them with
  the projects.

### Window

- `Ui` keeps the profile shown and, per profile, the open thread, in
  `ui.json` (`profile`, `openThreads`). Older Kapelles ignore them.
- `view::sidebar` takes the profile shown and keeps only its projects,
  scratch chats and working threads, before filtering. It also returns the
  per-profile counts of threads needing the user, for the switcher.
- `Sidebar.qml`: the switcher above "New scratch chat", shown with two or
  more profiles. The "Move to" submenus on projects and scratch chats.
- `SettingsPage.qml`: a "Profiles" section listing them: add, rename,
  remove (with "its projects go to <first>" in the confirmation), and per
  profile an activity drop-down (None, then the activities by name).
  The first profile is marked as where unassigned projects go.

### Activities (`activities.cpp`)

- Through `QDBusInterface` on `org.kde.ActivityManager`,
  `/ActivityManager/Activities`, interface
  `org.kde.ActivityManager.Activities`: `CurrentActivity` at start, the
  `CurrentActivityChanged(QString)` signal after, and `ListActivities` +
  `ActivityName` when Settings asks.
- No activity manager on the bus: no current activity, an empty list,
  and Settings hides the activity drop-downs.
- The C++ hands the activity id to Rust; Rust looks up the profile
  (`profiles::for_activity`) and switches, so the rule is tested without
  Plasma.
- `build.rs` links Qt's `DBus` module with the others.

### Versions

All of it is fields older Kapelles ignore and commands they never get:
a patch release (with the sidebar's hiding, which lands first).

## Testing

- Core: `profiles::of_project` / `of_thread` / `for_activity` (unknown
  and missing ids fall to the first; no profiles at all); `view::sidebar`
  with a profile shown, with the filter, and the counts; config
  round-trips with and without `profiles`; `MachineConfig` still reads
  and writes the `profile` key.
- Service: moving a project and a scratch chat; a new scratch chat and
  a new project land in the given profile; removing a profile changes no
  project.
- App: `--profile` still works as `--data`; the relay test still sees
  `--profile` passed on.
- By hand on Plasma: switch activities and watch the window follow; a
  question in the other profile shows on the badge.

## Left to the builder

- The switcher's exact look (a `QQC2.ComboBox` or a tool button with a
  menu), as long as the badge reads at a glance.
- Whether the first profile can be changed by reordering in Settings;
  not needed now.
- What the empty sidebar of a new profile says ("No projects in Work yet").
