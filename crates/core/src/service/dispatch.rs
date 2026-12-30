//! Where each command and each internal message goes: the service's two tables.

use super::*;

impl Service {
    pub(super) fn command(&mut self, command: Command) {
        match command {
            Command::AddProject { path, profile, machine: Some(machine), .. } => self.add_project_on(path, profile, machine),
            Command::AddProject { path, profile, machine: None, screen } => self.add_project(path, profile, screen),
            Command::SetProjectScreen { project, on } => self.set_project_screen(project, on),
            Command::ProjectMoved { project } => self.project_moved(project),
            Command::ThreadMoved { thread, digest } => self.thread_moved(thread, &digest),
            Command::KeepThread { thread } => self.keep_thread(thread),
            Command::RenameProject { project, .. } | Command::SetProjectColor { project, .. } | Command::RemoveProject { project }
                if self.projects.iter().any(|known| known.id == project && known.scratch) =>
            {
                self.emit(Event::Problem { message: "Scratch can't be renamed, recoloured or removed.".into() })
            }
            Command::RenameProject { project, title } => self.rename_project(project, title),
            Command::SetProjectColor { project, color } => self.set_project_color(project, color),
            Command::RemoveProject { project } => self.remove_project(project),
            Command::MoveProject { project, profile } => self.move_project(project, profile),
            Command::MoveThread { thread, profile } => self.move_thread(thread, profile),
            Command::AddProfile { name } => self.add_profile(name),
            Command::RenameProfile { profile, name } => self.rename_profile(profile, name),
            Command::RemoveProfile { profile } => self.remove_profile(profile),
            Command::SetProfileActivity { profile, activity } => self.set_profile_activity(profile, activity),
            // `command_from` handles them, knowing who sent them.
            Command::OpenThread { .. } | Command::OpenThreadEnd { .. } | Command::ReadItems { .. } | Command::ReadItem { .. } | Command::CloseThread | Command::SearchMessages { .. } => {}
            Command::SetProjectPlace { .. } | Command::ExportThread { .. } | Command::ImportThread { .. } => {}
            Command::Send { thread, project, text, images, files, model, permission_mode, profile } => {
                self.send(thread, project, text, images, files, model, permission_mode, profile)
            }
            Command::Stop { thread } => self.stop(thread),
            Command::AnswerQuestion { thread, item, answers } => self.answer_question(thread, item, answers),
            Command::AnswerApproval { thread, item, allow } => self.answer_approval(thread, item, allow),
            Command::SetReviewEdits { thread, on } => self.set_review_edits(thread, on),
            Command::ReadProposal { thread, item } => self.read_proposal(thread, item),
            Command::AnswerEdit { thread, item, answer } => self.answer_edit(thread, item, answer),
            Command::GiveSecret { thread, ask, value } => self.give_secret(thread, ask, value),
            Command::RefuseSecret { thread, ask } => self.refuse_secret(thread, ask),
            Command::SetThreadOptions { thread, model, permission_mode } => {
                self.set_thread_options(thread, model, permission_mode);
            }
            Command::RenameThread { thread, title } => self.rename_thread(thread, title),
            Command::RegenerateTitle { thread } => self.regenerate_title(thread),
            Command::SetTitleModel { model } => self.set_title_model(model),
            Command::SetDefaultModel { model } => self.set_default_model(model),
            Command::Settle { thread } => self.settle(thread),
            Command::Unsettle { thread } => self.unsettle(thread),
            Command::SendQueuedNow { thread, queued } => self.send_queued_now(thread, queued),
            Command::RemoveQueued { thread, queued } => self.remove_queued(thread, queued),
            Command::DeleteThread { thread } => self.delete_thread(thread),
            Command::ReadFile { request, project, thread, target } => self.read_file(request, project, thread, &target),
            Command::ReadImage { project, thread, target } => self.read_image(project, thread, target),
            Command::ListFiles { request, project, thread } => self.list_files(request, project, thread),
            Command::ListCommands { project, provider } => self.list_commands(project, provider),
            Command::SetTextSize { size } => self.set_text_size(size),
            Command::SetUsageShown { provider, shown } => self.set_usage_shown(&provider, shown),
            Command::ListT3Chats => self.list_t3_chats(),
            Command::ImportT3Chats { chats, profile } => self.import_t3_chats(chats, profile),
            Command::ReconnectMachine { name } => self.reconnect_machine(name),
            Command::AddMachine { name, ssh, data } => self.add_machine(name, ssh, data),
            Command::EditMachine { name, new_name, ssh, data } => self.edit_machine(&name, new_name, ssh, data),
            Command::RemoveMachine { name } => self.remove_machine(&name),
            Command::AcceptMachine { name } => self.accept_machine(&name),
            Command::TestMachine { name } => self.test_machine(name),
            Command::ListFolders { request, machine, path } => self.list_folders(request, machine, path),
            Command::StopJob { thread, job } => self.stop_job(thread, job),
            Command::ShowJob { thread, job } => self.show_job(thread, job),
            Command::WatchJob { thread, job, watch } => self.watch_job(thread, job, watch),
            Command::SetRemoteAccess { enabled, listen, relay } => self.set_remote_access(enabled, listen, relay),
            Command::SetRelayPassword { password } => self.set_relay_password(password.map(|password| password.expose().to_string())),
            Command::PairDevice { may } => self.pair_device(may.unwrap_or(crate::config::Allows::PHONE)),
            Command::SetAllows { key, may } => self.set_allows(&key, may),
            Command::CancelPairing => self.cancel_pairing(),
            Command::RemoveDevice { key } => self.remove_device(&key),
            Command::PairWithHost { link } => self.pair_with_host(link),
            Command::RemoveRemoteHost { name } => self.remove_remote_host(&name),
            Command::StopJobsOf { key } => self.stop_jobs_of(&key),
            Command::CheckComputers => self.check_computers(),
            Command::SetKeepRunning { on } => self.set_keep_running(on),
            Command::EnableLinger => self.enable_linger(),
            // Only a window onto this service may stop it (`command_from`); the window of a
            // service of its own stops it by quitting.
            Command::StopService { .. } => {}
            // The loop itself handles it.
            Command::Shutdown => {}
        }
    }

    /// A command from the window or a remote client: which thread each has open is theirs. A
    /// remote client's is done only if its key's switches allow it (`needs`); a window onto this
    /// service, on this computer, may do what the window may.
    pub(super) fn command_from(&mut self, client: crate::access::host::ClientId, command: Command) {
        if client != access::WINDOW_CLIENT && !self.sink.is_window(client) {
            let Some(may) = self.may(client) else { return };
            let host = crate::access::pairing::host_name();
            let refusal = match needs(&command) {
                Needs::Here => Some(format!("{host} doesn't let this device change its settings, pairing or computers; that is done at {host} itself.")),
                Needs::Projects if !may.projects => Some(format!("{host} doesn't let this device add projects or change them; turn that on for it in Settings → Computers there.")),
                Needs::Steer | Needs::Projects if !may.steer => Some(format!("{host} doesn't let this device see its threads.")),
                _ => None,
            };
            if let Some(message) = refusal {
                // Who moves something waits for its answer.
                return self.sink.emit_to(client, match command {
                    Command::SetProjectPlace { project, .. } => Event::ProjectPlaced { project, problem: Some(message) },
                    Command::ExportThread { thread, .. } => Event::ThreadExported { thread, part: None, problem: Some(message) },
                    Command::ImportThread { thread, part, .. } => Event::ThreadImported { thread, part: part.part, done: false, problem: Some(message) },
                    _ => Event::Problem { message },
                });
            }
            if !may.files && !self.may_read(&command) {
                return self.refuse_reading(client, command, &host);
            }
        }
        let Some(command) = self.unless_moving(client, command) else { return };
        self.sink.asked(client, &command);
        match command {
            Command::SetProjectPlace { project, machine, path } => self.set_project_place(client, project, machine, path),
            Command::ExportThread { thread, part } => self.export_thread(client, thread, part),
            Command::ImportThread { project, thread, part } => self.import_part(client, project, thread, *part),
            Command::OpenThread { thread } => self.open_thread(client, thread, None),
            Command::OpenThreadEnd { thread, rows } => self.open_thread(client, thread, Some(rows as usize)),
            Command::ReadItems { thread, before, rows } => self.read_items(client, thread, before, rows as usize),
            Command::ReadItem { thread, item } => self.read_item(client, thread, item),
            Command::CloseThread => self.close_thread_for(client),
            Command::SearchMessages { request, text } => self.search_messages(client, request, &text),
            Command::StopService { restart, when_idle } if self.sink.is_window(client) => self.stop_service(restart, when_idle),
            // A client can't quit the host.
            Command::Shutdown => {}
            command => self.command(command),
        }
    }

    /// Whether a steer-only key may read what `command` asks: a file or an image inside the
    /// folder of the project (or thread) it is asked in, or what was sent with a message, which
    /// is the threads' own. Anything else isn't a reading.
    fn may_read(&self, command: &Command) -> bool {
        let (project, thread, target, image) = match command {
            Command::ReadFile { project, thread, target, .. } => (*project, *thread, target, false),
            Command::ReadImage { project, thread, target } => (*project, *thread, target, true),
            _ => return true,
        };
        let Some(folder) = self.folder(project, thread) else { return true };
        let here = self.remote_machine_of(project).is_none();
        let home = if here { dirs::home_dir().unwrap_or_default() } else { PathBuf::from("/~") };
        let path = if image { files::resolve_image(&folder, &home, target) } else { files::resolve_target(&folder, &home, target).path };
        files::is_within(&folder, &path, here) || self.is_attachment(&path)
    }

    /// Answers a reading a key may not do with why, to it alone.
    fn refuse_reading(&self, client: crate::access::host::ClientId, command: Command, host: &str) {
        let message = format!("This needs “Use files and run commands” on {host}.");
        let event = match command {
            Command::ReadFile { request, target, .. } => {
                Event::FileOpened { request, path: target.clone().into(), display: target, line: None, markdown: false, body: FileBody::Unreadable { message } }
            }
            Command::ReadImage { project, thread, target } => Event::ImageRead { project, thread, target, body: ImageBody::Unreadable { message } },
            _ => return,
        };
        self.sink.emit_to(client, event);
    }

    pub(super) fn internal(&mut self, event: Internal) {
        match event {
            Internal::Agent { thread, epoch, event } => {
                self.agent_event(thread, epoch, event);
                if !self.in_turn(thread) {
                    self.end_rest(thread);
                }
            }
            Internal::Described { provider, result } => self.described(provider, result),
            Internal::Commands { project, provider, result } => {
                self.listing.remove(&(project, provider));
                match result {
                    Ok(commands) => self.commands_listed(project, provider, commands),
                    Err(err) => log::warn!("couldn't list the commands: {err}"),
                }
            }
            Internal::FilesListed { request, listed } => self.files_listed(request, listed),
            Internal::Searched { client, search, request, found } => self.searched(client, search, request, found),
            Internal::Titled { thread, replace, result } => {
                match result {
                    Ok(raw) => self.titled(thread, replace, raw),
                    Err(err) => log::warn!("no title was written: {err}"),
                }
                self.title_written(thread);
            }
            Internal::T3Listed { result } => self.t3_listed(result),
            Internal::T3Read { id, result } => self.t3_read(id, result),
            Internal::Link { link, event } => self.link_event(link, event),
            Internal::Answered { call, outcome } => self.answered(call, outcome),
            Internal::ShowMeEnded { key, ok } => self.show_me_ended(key, ok),
            Internal::ShowMeStreamed { key, refused, said } => self.show_me_streamed(key, refused, said),
            Internal::McpHello { token, reply } => {
                let _ = reply.send(self.mcp_tokens.get(&token).map(|thread| self.offer(*thread)));
            }
            Internal::McpRoute { token, reply } => {
                let _ = reply.send(self.tools_route(&token));
            }
            Internal::McpToken { thread, reply } => {
                let _ = reply.send(self.mcp_token_for(thread));
            }
            Internal::McpAway { token, reply } => {
                let _ = reply.send(self.machine_away(&token));
            }
            Internal::McpMayRun { token, name, input, reply } => self.may_run(&token, &name, input, reply),
            Internal::McpReview { token, call, tool, input, reply } => self.review_call(&token, &call, tool, input, reply),
            Internal::McpLetGo => {
                self.let_go_of_held();
                self.let_go_of_secrets();
            }
            // A hook that went away (its time was up) leaves the notes in the queue.
            Internal::McpNotes { token, reply } if !reply.is_closed() => {
                if let Err(Some(_)) = reply.send(self.take_notes(&token)) {
                    log::warn!("mcp: a hook went as its notes were taken; the agent wasn't told them");
                }
            }
            Internal::McpNotes { .. } => {}
            Internal::TaskTool { token, name, input, reply } => self.task_tool(&token, &name, input, reply),
            Internal::ToolCallStarted { thread, call, name } => self.tool_call_started(thread, call, name),
            Internal::ToolCallEnded { thread, call, outcome, delivered } => self.tool_call_ended(thread, call, outcome, delivered),
            Internal::Usage(file) => self.usage_read(file),
            Internal::AgentLimits { provider, limits } => self.agent_limits(provider, limits),
            Internal::Access(message) => self.access_message(message),
            Internal::PairedWithHost(result) => self.paired_with_host(result),
            Internal::ComputerChecked { key, result } => self.computer_checked(key, result),
            Internal::Window(message) => self.window_message(message),
            Internal::JobHereStarted => self.read_jobs_here(),
            Internal::JobHereEnded { job } => self.job_here_ended(job),
            Internal::Unit(done) => self.unit_done(done),
        }
    }
}

/// What a command from a paired key needs of its switches.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Needs {
    /// See and steer threads.
    Steer,
    /// Add projects (this computer's usage).
    Projects,
    /// Nothing a paired key may do: only at the computer itself.
    Here,
}

/// What `command` needs, as Settings → Computers says: reading a file anywhere needs "Use files
/// and run commands" on top of steering (`Service::may_read`).
pub(super) fn needs(command: &Command) -> Needs {
    match command {
        Command::AddProject { .. }
        | Command::RenameProject { .. }
        | Command::SetProjectColor { .. }
        | Command::RemoveProject { .. }
        | Command::SetProjectScreen { .. }
        | Command::SetProjectPlace { .. }
        | Command::ProjectMoved { .. }
        | Command::ExportThread { .. }
        | Command::ImportThread { .. }
        | Command::ThreadMoved { .. }
        | Command::KeepThread { .. }
        | Command::MoveProject { .. }
        | Command::ListFolders { .. }
        | Command::AddProfile { .. }
        | Command::RenameProfile { .. }
        | Command::RemoveProfile { .. }
        | Command::SetProfileActivity { .. } => Needs::Projects,
        Command::SetTitleModel { .. }
        | Command::SetDefaultModel { .. }
        | Command::SetTextSize { .. }
        | Command::SetUsageShown { .. }
        | Command::ListT3Chats
        | Command::ImportT3Chats { .. }
        | Command::AddMachine { .. }
        | Command::EditMachine { .. }
        | Command::RemoveMachine { .. }
        | Command::AcceptMachine { .. }
        | Command::TestMachine { .. }
        | Command::SetRemoteAccess { .. }
        | Command::SetRelayPassword { .. }
        | Command::PairDevice { .. }
        | Command::CancelPairing
        | Command::RemoveDevice { .. }
        | Command::PairWithHost { .. }
        | Command::RemoveRemoteHost { .. }
        | Command::StopJobsOf { .. }
        | Command::CheckComputers
        | Command::SetAllows { .. }
        | Command::StopService { .. }
        | Command::SetKeepRunning { .. }
        | Command::EnableLinger
        | Command::Shutdown => Needs::Here,
        _ => Needs::Steer,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopping_the_service_is_done_here_only() {
        assert_eq!(needs(&Command::StopService { restart: false, when_idle: false }), Needs::Here);
        assert_eq!(needs(&Command::SetKeepRunning { on: true }), Needs::Here);
        assert_eq!(needs(&Command::EnableLinger), Needs::Here);
    }

    #[test]
    fn the_default_model_is_set_here_only() {
        assert_eq!(needs(&Command::SetDefaultModel { model: crate::config::Config::default().default_model }), Needs::Here);
    }
}
