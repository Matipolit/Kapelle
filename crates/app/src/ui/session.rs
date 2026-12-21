//! The session object: everything QML reads that isn't a list.

use super::*;

/// The session object, its properties grouped by the signal that says they changed: each
/// property is a field, named for QML as given.
macro_rules! session {
    (
        signals { $( $(#[$sdoc:meta])* fn $signal:ident( $( $arg:ident : $aty:ident ),* ); )* }
        $( $notify:ident { $( $(#[$doc:meta])* $field:ident $qml:tt : $ty:ty ),* $(,)? } )*
    ) => {
        #[derive(Default)]
        pub struct Session {
            $( $( $(#[$doc])* pub(super) $field: $ty, )* )*
        }

        #[qobject(NoQmlElement, ConvertToCamelCase)]
        impl Session {
            $( $( qproperty!($qml, Member = $field, Notify = $notify); )* )*

            $(
                #[qsignal]
                pub(super) fn $notify(&mut self);
            )*

            $(
                $(#[$sdoc])*
                #[qsignal]
                pub(super) fn $signal(&mut self $(, $arg: $aty)*);
            )*
        }
    };
}

session! {
    signals {
        /// A message wasn't taken: `text` goes back into the composer, and the
        /// `images` pasted into it (`[{mediaType, data, url}]`) and the `files`
        /// attached to it (`[{name, size, data}]`).
        fn send_failed(text: String, message: String, images: Value, files: Value);
        /// The service stopped, as a window asked: this one closes.
        fn service_stopped();
        /// An image of the open thread's project was read: `url` to show it,
        /// or `problem` saying why it can't be.
        fn image_ready(target: String, url: String, problem: String);
        /// Something typed as a command wants the model picker opened.
        fn picker_requested();
        /// A file was read for the reader: show it.
        fn file_opened();
        /// Kapelle was started again: show the window and bring it forward.
        fn show_requested();
        /// Show `thread`'s notification, or replace the one it has: `event` is
        /// "waiting" or "finished".
        fn notify(thread: String, event: String, title: String, text: String);
        /// Close `thread`'s notification.
        fn unnotify(thread: String);
    }
    thread_changed {
        /// The thread the chat shows; empty when none.
        thread_id "threadId": String,
        thread_title "threadTitle": String,
        /// `working`, `active`, `settled`; empty for a thread not sent to yet.
        thread_state "threadState": String,
        thread_project "threadProject": String,
        thread_needs_user "threadNeedsUser": bool,
        /// Opened with "+": it exists once its first message is sent.
        thread_is_new "threadIsNew": bool,
        /// The open thread's provider isn't one Kapelle has (an imported Codex
        /// chat): it can be read, not sent to.
        thread_read_only "threadReadOnly": bool,
        /// In a subagent's view: the title of the thread it is a subagent of;
        /// empty elsewhere.
        subagent_of "subagentOf": String,
        /// The subagent's agent, as the user knows it (`Codex`).
        subagent_agent "subagentAgent": String,
        /// The subagent is the agent's own (not a Kapelle task): it belongs to
        /// the parent's conversation, and nothing can be sent to it.
        subagent_read_only "subagentReadOnly": bool,
        /// Why nothing can be sent, said in the composer's place; empty when
        /// something can.
        read_only_reason "readOnlyReason": String,
    }
    providers_changed {
        /// `ProviderInfo[]` as the service sends it.
        providers "providers": Value,
    }
    options_changed {
        /// The open thread's `ModelChoice`, or what a new one starts with.
        model "model": Value,
        /// `fullAccess`, `acceptEdits`, `ask`.
        permission_mode "permissionMode": String,
    }
    settings_changed {
        /// The `ModelChoice` that writes titles, or null.
        title_model "titleModel": Value,
        /// The chat's text size in points; 0 for the system's.
        text_size "textSize": i32,
        /// Whether the usage meter shows Claude's, Codex's, and Antigravity's limits.
        show_claude_usage "showClaudeUsage": bool,
        show_codex_usage "showCodexUsage": bool,
        show_antigravity_usage "showAntigravityUsage": bool,
    }
    counts_changed {
        /// How many threads are working now.
        working_count "workingCount": i32,
        /// What to ask before quitting (`sidebar::quit_question`); empty when
        /// nothing would be lost.
        quit_question "quitQuestion": String,
        /// How many threads wait for the user: a question or a permission prompt.
        waiting_count "waitingCount": i32,
    }
    layout_changed {
        /// The sidebar put away by the user.
        sidebar_hidden "sidebarHidden": bool,
        /// Its width as last dragged; 0 for the default.
        sidebar_width "sidebarWidth": i32,
        /// `["codex", …]`: the providers folded to one line in the usage meter.
        folded_usage "foldedUsage": Value,
        /// Use KDE Plasma's colour palette instead of Kapelle's Swiss Signal theme.
        use_plasma_colors "usePlasmaColors": bool,
    }
    profiles_changed {
        /// `[{id, name, activity, waiting}]`: the profiles, and how many chats
        /// wait for the user in each; empty with none.
        profiles "profiles": Value,
        /// The profile shown; empty with none.
        profile "profile": String,
        /// How many chats wait for the user in the profiles not shown.
        elsewhere_waiting "elsewhereWaiting": i32,
    }
    activities_changed {
        /// Plasma's activities, `[{id, name}]`, as last asked for (`loadActivities`).
        activities "activities": Value,
    }
    profile_settings_changed {
        /// `[{id, name, activity}]`: the profiles as the settings have them,
        /// for the settings page; unlike `profiles`, unchanged by a count.
        profile_settings "profileSettings": Value,
    }
    problem_changed {
        /// Why Kapelle can't do its job; empty when it can.
        problem "problem": String,
    }
    reader_changed {
        /// The file in the reader: as it is shown and quoted, and in full.
        reader_display "readerDisplay": String,
        reader_path "readerPath": String,
        /// The line to open at; 0 for none.
        reader_line "readerLine": i32,
        reader_markdown "readerMarkdown": bool,
        /// `text`, `image`, `notText`, `notImage`, `tooLarge`, `missing`,
        /// `unreadable`; empty before any file was opened.
        reader_state "readerState": String,
        /// Why it couldn't be read.
        reader_message "readerMessage": String,
        reader_text "readerText": String,
        /// The image, as a `data:` URL, when the state is `image`.
        reader_image "readerImage": String,
        /// The file is on another machine: no app here can open it.
        reader_remote "readerRemote": bool,
    }
    context_changed {
        /// How much of its model's context the open thread fills, in tokens;
        /// 0 and 0 while that isn't known.
        context_used "contextUsed": i32,
        context_window "contextWindow": i32,
    }
    commands_changed {
        /// `SlashCommand[]` the agent takes in the open thread's project.
        commands "commands": Value,
    }
    background_changed {
        /// `BackgroundTask[]` the open thread's agent runs now.
        background "background": Value,
    }
    secrets_changed {
        /// `SecretAsk[]` the open thread's agent waits on: the cards above the composer.
        secrets "secrets": Value,
    }
    filter_changed {
        /// The sidebar is narrowed to the threads matching a filter.
        filtering "filtering": bool,
    }
    t3_changed {
        /// T3 Code's chats to import from (`ChatInfo[]`), newest first.
        t3_chats "t3Chats": Value,
        /// Why T3 Code's chats can't be read; empty when they can.
        t3_problem "t3Problem": String,
        t3_importing "t3Importing": bool,
        /// How far the import is, while it runs.
        t3_progress "t3Progress": String,
        /// How the last import went: how many came in, then a line for each
        /// chat that didn't.
        t3_done "t3Done": String,
    }
    machines_changed {
        /// The other machines, for the settings' Machines page: see
        /// `machines_shown`.
        machines "machines": Value,
    }
    folders_changed {
        /// A folder on another machine, for adding a project there: `{request,
        /// machine, path, folders, problem, waiting}` for the last folder asked
        /// for (`listFolders`). `path` is the folder shown, as the machine
        /// answered it; `""` while waiting and when it couldn't be listed.
        folders "folders": Value,
    }
    thread_machine_changed {
        /// The other machine the open thread's project is on; empty for this
        /// computer.
        thread_machine "threadMachine": String,
        /// That machine is disconnected (`places::machine_away`): since
        /// `thread_machine_since` (ms since the epoch), or refused with
        /// `thread_machine_problem`.
        thread_machine_away "threadMachineAway": bool,
        thread_machine_since "threadMachineSince": f64,
        thread_machine_problem "threadMachineProblem": String,
        /// That machine isn't in the settings (`places::Place::Unknown`): there
        /// is nothing to reconnect.
        thread_machine_unknown "threadMachineUnknown": bool,
        /// How many of the open thread's jobs run on that machine.
        thread_jobs "threadJobs": i32,
        /// Why "Show me" can't start that machine's jobs' apps here
        /// (`MachineView::show_me`); empty when it can.
        thread_show_me "threadShowMe": String,
    }
    pc_jobs_changed {
        /// The open thread's jobs on that machine that haven't ended:
        /// `[{id, label, command, startedAt}]`, `startedAt` in ms since the
        /// epoch by that machine's clock.
        pc_jobs "pcJobs": Value,
    }
    job_outputs_changed {
        /// The output of those of them shown (`watchJob`), by job id: the last
        /// `SHOWN_OUTPUT` bytes of each, `""` until some comes.
        job_outputs "jobOutputs": Value,
    }
    usage_changed {
        /// The plan's usage for the meter (`UsageView`), `null` until the first reading.
        usage "usage": Value,
    }
    remote_access_changed {
        /// Remote access as the service last said it (`RemoteAccessView`), for the settings.
        remote_access "remoteAccess": Value,
    }
    service_changed {
        /// This window is onto this computer's service, which runs without a window: closing it
        /// leaves the service running.
        onto_service "ontoService": bool,
        /// Why this window isn't connected to the service, or that it restarts; empty while it is.
        service_state "serviceState": String,
        /// The version of the service this window found, when it is another: it asks to restart
        /// it, and shows nothing else of it. Empty otherwise.
        service_outdated "serviceOutdated": String,
        /// This window's program was replaced by an update, and the service already runs the new
        /// one: the window opens again as the new version.
        window_outdated "windowOutdated": bool,
        /// How many threads restarting it would stop.
        service_working "serviceWorking": i32,
        /// What stopping Kapelle on this computer stops (`sidebar::stop_question`).
        stop_question "stopQuestion": String,
        /// Show, once, that Kapelle keeps running here without its window.
        service_note "serviceNote": bool,
    }
    remote_host_changed {
        /// The other Kapelle this window shows; empty: this computer's.
        remote_host "remoteHost": String,
        /// Why this window isn't connected to it; empty while it is.
        remote_state "remoteState": String,
    }
}

pub(super) fn permission_name(mode: PermissionMode) -> String {
    serde_json::to_value(mode).ok().and_then(|value| value.as_str().map(String::from)).unwrap_or_default()
}
