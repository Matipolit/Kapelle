//! The user's answers to an agent's questions and permission prompts.

use super::*;

impl Service {
    /// The user's answer to a question the agent asked.
    pub(in crate::service) fn answer_question(&mut self, thread: Id, item: Id, answers: BTreeMap<String, Vec<String>>) {
        self.answer(thread, item, |body| match body {
            ItemBody::Question { request, state, answers: given, .. } if *state == RequestState::Pending => {
                *state = RequestState::Answered;
                *given = answers.clone();
                Some((request.clone(), Answer::Questions(answers)))
            }
            _ => None,
        });
    }

    /// The user's yes or no to a tool the agent wants to run.
    pub(in crate::service) fn answer_approval(&mut self, thread: Id, item: Id, allow: bool) {
        // From a client that shows no edits: it is accepted as one is.
        if allow && self.waiting_edit(thread, item).is_some() {
            return self.answer_edit(thread, item, crate::protocol::EditAnswer::Accept);
        }
        self.answer(thread, item, |body| match body {
            ItemBody::Approval { request, state, .. } if *state == ApprovalState::Pending => {
                *state = if allow { ApprovalState::Allowed } else { ApprovalState::Denied };
                let answer = if allow { Answer::Allow } else { Answer::Deny { message: "The user said no.".into() } };
                Some((request.clone(), answer))
            }
            _ => None,
        });
    }

    /// Answers a waiting item: `resolve` marks it answered and says what
    /// to tell the agent, or `None` if the item isn't waiting for this.
    pub(in crate::service) fn answer(&mut self, thread: Id, item: Id, resolve: impl FnOnce(&mut ItemBody) -> Option<(String, Answer)>) {
        let is_open = self.sink.is_open(thread);
        let now = self.clock.now();
        let Some(session) = self.live.get_mut(&thread).and_then(|live| live.session.as_mut()) else { return };
        let Some(waiting) = session.active.get_mut(&item) else { return };
        let Some((request, answer)) = resolve(&mut waiting.body) else { return };
        waiting.updated_at = now;
        let answered = waiting.clone();
        session.active.remove(&item);
        session.last_active = Instant::now();
        // A call Kapelle held for the user's answer goes, or is refused; the agent wasn't asked. A
        // patch is answered once all its files are.
        match self.held.remove(&request) {
            Some(held) => held.answer(answer),
            None if super::super::review::patch_of(&request).is_some() => self.patch_answered(thread, &request, &answer),
            None => session.handle.send(SessionCommand::Answer { request, answer }),
        }
        let stored = self.store.update_item(&answered);
        if is_open {
            self.sink.emit(Event::ItemChanged { item: answered });
        }
        self.sink.check(stored);
        self.sidebar_dirty = true;
    }
}
