//! The session object: everything QML reads that isn't a list.

use super::*;

// ---- The session: everything QML reads that isn't a list

#[derive(Default)]
pub struct Session {
    /// The thread the chat shows; empty when none.
    pub(super) thread_id: String,
    pub(super) thread_title: String,
    /// `working`, `active`, `settled`; empty for a thread not sent to yet.
    pub(super) thread_state: String,
    pub(super) thread_project: String,
    pub(super) thread_needs_user: bool,
    /// Opened with "+": it exists once its first message is sent.
    pub(super) thread_is_new: bool,
    /// It has a conversation with its provider, and stays with it.
    pub(super) thread_has_session: bool,
    /// `ProviderInfo[]` as the service sends it.
    pub(super) providers: Value,
    /// The open thread's `ModelChoice`, or what a new one starts with.
    pub(super) model: Value,
    /// `fullAccess`, `acceptEdits`, `ask`.
    pub(super) permission_mode: String,
    /// The `ModelChoice` that writes titles, or null.
    pub(super) title_model: Value,
    /// How many threads are working now.
    pub(super) working_count: i32,
    /// What to ask before quitting (`sidebar::quit_question`); empty when
    /// nothing would be lost.
    pub(super) quit_question: String,
    /// How many threads wait for the user: a question or a permission prompt.
    pub(super) waiting_count: i32,
    /// The sidebar put away by the user.
    pub(super) sidebar_hidden: bool,
    /// Its width as last dragged; 0 for the default.
    pub(super) sidebar_width: i32,
    /// `["codex", …]`: the providers folded to one line in the usage meter.
    pub(super) folded_usage: Value,
    /// `[{id, name, activity, waiting}]`: the profiles, and how many chats
    /// wait for the user in each; empty with none.
    pub(super) profiles: Value,
    /// The profile shown; empty with none.
    pub(super) profile: String,
    /// How many chats wait for the user in the profiles not shown.
    pub(super) elsewhere_waiting: i32,
    /// Plasma's activities, `[{id, name}]`, as last asked for (`loadActivities`).
    pub(super) activities: Value,
    /// `[{id, name, activity}]`: the profiles as the settings have them,
    /// for the settings page; unlike `profiles`, unchanged by a count.
    pub(super) profile_settings: Value,
    /// Why Kapelle can't do its job; empty when it can.
    pub(super) problem: String,
    /// The file in the reader: as it is shown and quoted, and in full.
    pub(super) reader_display: String,
    pub(super) reader_path: String,
    /// The line to open at; 0 for none.
    pub(super) reader_line: i32,
    pub(super) reader_markdown: bool,
    /// `text`, `image`, `notText`, `notImage`, `tooLarge`, `missing`,
    /// `unreadable`; empty before any file was opened.
    pub(super) reader_state: String,
    /// Why it couldn't be read.
    pub(super) reader_message: String,
    pub(super) reader_text: String,
    /// The image, as a `data:` URL, when the state is `image`.
    pub(super) reader_image: String,
    /// The file is on another machine: no app here can open it.
    pub(super) reader_remote: bool,
    /// The chat's text size in points; 0 for the system's.
    pub(super) text_size: i32,
    /// Whether the usage meter shows Claude's, Codex's, and Antigravity's limits.
    pub(super) show_claude_usage: bool,
    pub(super) show_codex_usage: bool,
    pub(super) show_antigravity_usage: bool,
    /// How much of its model's context the open thread fills, in tokens;
    /// 0 and 0 while that isn't known.
    pub(super) context_used: i32,
    pub(super) context_window: i32,
    /// `SlashCommand[]` the agent takes in the open thread's project.
    pub(super) commands: Value,
    /// `BackgroundTask[]` the open thread's agent runs now.
    pub(super) background: Value,
    /// `SecretAsk[]` the open thread's agent waits on: the cards above the composer.
    pub(super) secrets: Value,
    /// The sidebar is narrowed to the threads matching a filter.
    pub(super) filtering: bool,
    /// The open thread's provider isn't one Kapelle has (an imported Codex
    /// chat): it can be read, not sent to.
    pub(super) thread_read_only: bool,
    /// In a subagent's view: the title of the thread it is a subagent of;
    /// empty elsewhere.
    pub(super) subagent_of: String,
    /// The subagent's agent, as the user knows it (`Codex`).
    pub(super) subagent_agent: String,
    /// The subagent is the agent's own (not a Kapelle task): it belongs to
    /// the parent's conversation, and nothing can be sent to it.
    pub(super) subagent_read_only: bool,
    /// Why nothing can be sent, said in the composer's place; empty when
    /// something can.
    pub(super) read_only_reason: String,
    /// T3 Code's chats to import from (`ChatInfo[]`), newest first.
    pub(super) t3_chats: Value,
    /// Why T3 Code's chats can't be read; empty when they can.
    pub(super) t3_problem: String,
    pub(super) t3_importing: bool,
    /// How far the import is, while it runs.
    pub(super) t3_progress: String,
    /// How the last import went: how many came in, then a line for each
    /// chat that didn't.
    pub(super) t3_done: String,
    /// The other machines, for the settings' Machines page: see
    /// `machines_shown`.
    pub(super) machines: Value,
    /// A folder on another machine, for adding a project there: `{request,
    /// machine, path, folders, problem, waiting}` for the last folder asked
    /// for (`listFolders`). `path` is the folder shown, as the machine
    /// answered it; `""` while waiting and when it couldn't be listed.
    pub(super) folders: Value,
    /// The other machine the open thread's project is on; empty for this
    /// computer.
    pub(super) thread_machine: String,
    /// That machine is disconnected (`places::machine_away`): since
    /// `thread_machine_since` (ms since the epoch), or refused with
    /// `thread_machine_problem`.
    pub(super) thread_machine_away: bool,
    pub(super) thread_machine_since: f64,
    pub(super) thread_machine_problem: String,
    /// That machine isn't in the settings (`places::Place::Unknown`): there
    /// is nothing to reconnect.
    pub(super) thread_machine_unknown: bool,
    /// How many of the open thread's jobs run on that machine.
    pub(super) thread_jobs: i32,
    /// Why "Show me" can't start that machine's jobs' apps here
    /// (`MachineView::show_me`); empty when it can.
    pub(super) thread_show_me: String,
    /// The open thread's jobs on that machine that haven't ended:
    /// `[{id, label, command, startedAt}]`, `startedAt` in ms since the
    /// epoch by that machine's clock.
    pub(super) pc_jobs: Value,
    /// The output of those of them shown (`watchJob`), by job id: the last
    /// `SHOWN_OUTPUT` bytes of each, `""` until some comes.
    pub(super) job_outputs: Value,
    /// The plan's usage for the meter (`UsageView`), `null` until the first reading.
    pub(super) usage: Value,
    /// Remote access as the service last said it (`RemoteAccessView`), for the settings.
    pub(super) remote_access: Value,
    /// The other Kapelle this window shows; empty: this computer's.
    pub(super) remote_host: String,
    /// Why this window isn't connected to it; empty while it is.
    pub(super) remote_state: String,
}

#[qobject(NoQmlElement, ConvertToCamelCase)]
impl Session {
    qproperty!("threadId", Member = thread_id, Notify = thread_changed);
    qproperty!("threadTitle", Member = thread_title, Notify = thread_changed);
    qproperty!("threadState", Member = thread_state, Notify = thread_changed);
    qproperty!("threadProject", Member = thread_project, Notify = thread_changed);
    qproperty!("threadNeedsUser", Member = thread_needs_user, Notify = thread_changed);
    qproperty!("threadIsNew", Member = thread_is_new, Notify = thread_changed);
    qproperty!("threadHasSession", Member = thread_has_session, Notify = thread_changed);
    qproperty!("providers", Member = providers, Notify = providers_changed);
    qproperty!("model", Member = model, Notify = options_changed);
    qproperty!("permissionMode", Member = permission_mode, Notify = options_changed);
    qproperty!("titleModel", Member = title_model, Notify = settings_changed);
    qproperty!("workingCount", Member = working_count, Notify = counts_changed);
    qproperty!("quitQuestion", Member = quit_question, Notify = counts_changed);
    qproperty!("waitingCount", Member = waiting_count, Notify = counts_changed);
    qproperty!("sidebarHidden", Member = sidebar_hidden, Notify = layout_changed);
    qproperty!("sidebarWidth", Member = sidebar_width, Notify = layout_changed);
    qproperty!("foldedUsage", Member = folded_usage, Notify = layout_changed);
    qproperty!("profiles", Member = profiles, Notify = profiles_changed);
    qproperty!("profile", Member = profile, Notify = profiles_changed);
    qproperty!("elsewhereWaiting", Member = elsewhere_waiting, Notify = profiles_changed);
    qproperty!("activities", Member = activities, Notify = activities_changed);
    qproperty!("profileSettings", Member = profile_settings, Notify = profile_settings_changed);
    qproperty!("problem", Member = problem, Notify = problem_changed);
    qproperty!("readerDisplay", Member = reader_display, Notify = reader_changed);
    qproperty!("readerPath", Member = reader_path, Notify = reader_changed);
    qproperty!("readerLine", Member = reader_line, Notify = reader_changed);
    qproperty!("readerMarkdown", Member = reader_markdown, Notify = reader_changed);
    qproperty!("readerState", Member = reader_state, Notify = reader_changed);
    qproperty!("readerMessage", Member = reader_message, Notify = reader_changed);
    qproperty!("readerText", Member = reader_text, Notify = reader_changed);
    qproperty!("readerImage", Member = reader_image, Notify = reader_changed);
    qproperty!("readerRemote", Member = reader_remote, Notify = reader_changed);
    qproperty!("textSize", Member = text_size, Notify = settings_changed);
    qproperty!("showClaudeUsage", Member = show_claude_usage, Notify = settings_changed);
    qproperty!("showCodexUsage", Member = show_codex_usage, Notify = settings_changed);
    qproperty!("showAntigravityUsage", Member = show_antigravity_usage, Notify = settings_changed);
    qproperty!("contextUsed", Member = context_used, Notify = context_changed);
    qproperty!("contextWindow", Member = context_window, Notify = context_changed);
    qproperty!("commands", Member = commands, Notify = commands_changed);
    qproperty!("background", Member = background, Notify = background_changed);
    qproperty!("secrets", Member = secrets, Notify = secrets_changed);
    qproperty!("filtering", Member = filtering, Notify = filter_changed);
    qproperty!("threadReadOnly", Member = thread_read_only, Notify = thread_changed);
    qproperty!("subagentOf", Member = subagent_of, Notify = thread_changed);
    qproperty!("subagentAgent", Member = subagent_agent, Notify = thread_changed);
    qproperty!("subagentReadOnly", Member = subagent_read_only, Notify = thread_changed);
    qproperty!("readOnlyReason", Member = read_only_reason, Notify = thread_changed);
    qproperty!("t3Chats", Member = t3_chats, Notify = t3_changed);
    qproperty!("t3Problem", Member = t3_problem, Notify = t3_changed);
    qproperty!("t3Importing", Member = t3_importing, Notify = t3_changed);
    qproperty!("t3Progress", Member = t3_progress, Notify = t3_changed);
    qproperty!("t3Done", Member = t3_done, Notify = t3_changed);
    qproperty!("machines", Member = machines, Notify = machines_changed);
    qproperty!("folders", Member = folders, Notify = folders_changed);
    qproperty!("threadMachine", Member = thread_machine, Notify = thread_machine_changed);
    qproperty!("threadMachineAway", Member = thread_machine_away, Notify = thread_machine_changed);
    qproperty!("threadMachineSince", Member = thread_machine_since, Notify = thread_machine_changed);
    qproperty!("threadMachineProblem", Member = thread_machine_problem, Notify = thread_machine_changed);
    qproperty!("threadMachineUnknown", Member = thread_machine_unknown, Notify = thread_machine_changed);
    qproperty!("threadJobs", Member = thread_jobs, Notify = thread_machine_changed);
    qproperty!("threadShowMe", Member = thread_show_me, Notify = thread_machine_changed);
    qproperty!("pcJobs", Member = pc_jobs, Notify = pc_jobs_changed);
    qproperty!("jobOutputs", Member = job_outputs, Notify = job_outputs_changed);
    qproperty!("usage", Member = usage, Notify = usage_changed);
    qproperty!("remoteAccess", Member = remote_access, Notify = remote_access_changed);
    qproperty!("remoteHost", Member = remote_host, Notify = remote_host_changed);
    qproperty!("remoteState", Member = remote_state, Notify = remote_host_changed);

    #[qsignal]
    pub(super) fn remote_access_changed(&mut self);

    #[qsignal]
    pub(super) fn remote_host_changed(&mut self);

    #[qsignal]
    pub(super) fn thread_changed(&mut self);

    #[qsignal]
    pub(super) fn providers_changed(&mut self);

    #[qsignal]
    pub(super) fn options_changed(&mut self);

    #[qsignal]
    pub(super) fn settings_changed(&mut self);

    #[qsignal]
    pub(super) fn counts_changed(&mut self);

    #[qsignal]
    pub(super) fn filter_changed(&mut self);

    #[qsignal]
    pub(super) fn layout_changed(&mut self);

    #[qsignal]
    pub(super) fn profiles_changed(&mut self);

    #[qsignal]
    pub(super) fn activities_changed(&mut self);

    #[qsignal]
    pub(super) fn profile_settings_changed(&mut self);

    #[qsignal]
    pub(super) fn problem_changed(&mut self);

    #[qsignal]
    pub(super) fn t3_changed(&mut self);

    #[qsignal]
    pub(super) fn machines_changed(&mut self);

    #[qsignal]
    pub(super) fn folders_changed(&mut self);

    #[qsignal]
    pub(super) fn thread_machine_changed(&mut self);

    #[qsignal]
    pub(super) fn pc_jobs_changed(&mut self);

    #[qsignal]
    pub(super) fn job_outputs_changed(&mut self);

    #[qsignal]
    pub(super) fn usage_changed(&mut self);

    /// A message wasn't taken: `text` goes back into the composer, and the
    /// `images` pasted into it (`[{mediaType, data, url}]`) and the `files`
    /// attached to it (`[{name, size, data}]`).
    #[qsignal]
    pub(super) fn send_failed(&mut self, text: String, message: String, images: Value, files: Value);

    #[qsignal]
    pub(super) fn reader_changed(&mut self);

    #[qsignal]
    pub(super) fn context_changed(&mut self);

    #[qsignal]
    pub(super) fn commands_changed(&mut self);

    #[qsignal]
    pub(super) fn background_changed(&mut self);

    #[qsignal]
    pub(super) fn secrets_changed(&mut self);

    /// An image of the open thread's project was read: `url` to show it,
    /// or `problem` saying why it can't be.
    #[qsignal]
    pub(super) fn image_ready(&mut self, target: String, url: String, problem: String);

    /// Something typed as a command wants a picker opened: `model`.
    #[qsignal]
    pub(super) fn picker_requested(&mut self, which: String);

    /// A file was read for the reader: show it.
    #[qsignal]
    pub(super) fn file_opened(&mut self);

    /// Kapelle was started again: show the window and bring it forward.
    #[qsignal]
    pub(super) fn show_requested(&mut self);

    /// Show `thread`'s notification, or replace the one it has: `event` is
    /// "waiting" or "finished".
    #[qsignal]
    pub(super) fn notify(&mut self, thread: String, event: String, title: String, text: String);

    /// Close `thread`'s notification.
    #[qsignal]
    pub(super) fn unnotify(&mut self, thread: String);
}

pub(super) fn permission_name(mode: PermissionMode) -> String {
    serde_json::to_value(mode).ok().and_then(|value| value.as_str().map(String::from)).unwrap_or_default()
}
