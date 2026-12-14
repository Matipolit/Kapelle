//! When a thread's change is worth telling the user of, and what the telling says. The service
//! looks at each top-level thread every time it builds the sidebar; the window decides, knowing
//! what the user is looking at, whether the telling is shown.

use crate::model::{ItemBody, Project, Thread};
use crate::protocol::NotifyKind;

/// How many characters of a reply the body of a finished turn takes.
const BODY_CHARS: usize = 200;

/// How many of a reply's lines it takes, at most.
const BODY_LINES: usize = 2;

/// What the sidebar showed of a thread: what its changes are told from.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Seen {
    pub(super) working: bool,
    pub(super) needs_user: bool,
    pub(super) failed: bool,
}

/// What the user is to be told now that `now` is what the sidebar shows of a thread and `before`
/// is what it showed last, `None` the first time: Kapelle that starts with threads waiting or
/// just finished tells of none of them. Settling a thread, or waking it, isn't a turn's end: only
/// a thread that stopped working is.
pub(crate) fn transition(before: Option<&Seen>, now: &Seen) -> Option<NotifyKind> {
    let before = before?;
    if now.needs_user && !before.needs_user {
        Some(NotifyKind::Waiting)
    } else if before.working && !now.working {
        Some(if now.failed { NotifyKind::Failed } else { NotifyKind::Finished })
    } else {
        None
    }
}

/// The notification's title: the thread's, or its project's name while it has none.
pub(super) fn title(thread: &Thread, project: Option<&Project>) -> String {
    match (thread.title.trim(), project) {
        ("", Some(project)) => project.title.clone(),
        (title, _) => title.to_owned(),
    }
}

/// What a thread that needs the user waits on: the secret its agent asks for, the question, the
/// tool to run, or which of its tasks waits, given with the secret that task asks for if it does.
pub(super) fn waiting_body(secret: Option<&str>, pending: Option<&ItemBody>, task: Option<(&str, Option<&str>)>) -> String {
    if let Some(label) = secret {
        return format!("Asks for a secret: {label}");
    }
    match (pending, task) {
        (Some(ItemBody::Question { questions, .. }), _) if !questions.is_empty() => questions[0].question.clone(),
        (Some(ItemBody::Approval { tool, .. }), _) => format!("Asks to run {tool}"),
        (_, Some((task, Some(label)))) => format!("{task} asks for a secret: {label}"),
        (_, Some((task, None))) => format!("{task} waits for you"),
        _ => "Waits for you".to_owned(),
    }
}

/// What a turn that ended says: the start of the reply, that it finished if it said nothing, or
/// that it stopped with an error.
pub(super) fn finished_body(kind: NotifyKind, last_reply: Option<&str>, error: Option<&str>) -> String {
    if kind == NotifyKind::Failed {
        return match error {
            Some(error) => format!("Stopped with an error: {error}"),
            None => "Stopped with an error".to_owned(),
        };
    }
    let text = last_reply.unwrap_or_default();
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|line| !line.is_empty()).take(BODY_LINES).collect();
    if lines.is_empty() {
        return "Finished".to_owned();
    }
    cut(&lines.join("\n"))
}

/// `text` as it is, or its first words that fit in `BODY_CHARS` with an ellipsis.
fn cut(text: &str) -> String {
    let Some((end, _)) = text.char_indices().nth(BODY_CHARS) else { return text.to_owned() };
    let head = &text[..end];
    // Up to the last whole word, if the cut fell inside one.
    let whole = if text[end..].starts_with(char::is_whitespace) { head } else { head.rsplit_once(char::is_whitespace).map_or(head, |(words, _)| words) };
    format!("{}…", whole.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::{project, thread_at};
    use crate::model::{ApprovalState, Question, RequestState};

    fn seen(working: bool, needs_user: bool, failed: bool) -> Seen {
        Seen { working, needs_user, failed }
    }

    #[test]
    fn starting_to_wait_notifies() {
        assert_eq!(transition(Some(&seen(true, false, false)), &seen(true, true, false)), Some(NotifyKind::Waiting));
    }

    #[test]
    fn a_turn_ending_notifies_and_says_if_it_failed() {
        assert_eq!(transition(Some(&seen(true, false, false)), &seen(false, false, false)), Some(NotifyKind::Finished));
        assert_eq!(transition(Some(&seen(true, false, false)), &seen(false, false, true)), Some(NotifyKind::Failed));
    }

    #[test]
    fn nothing_new_or_nothing_before_is_no_notification() {
        assert_eq!(transition(None, &seen(true, true, false)), None);
        assert_eq!(transition(Some(&seen(true, true, false)), &seen(true, true, false)), None);
        assert_eq!(transition(Some(&seen(false, false, false)), &seen(false, false, false)), None);
        // Answered.
        assert_eq!(transition(Some(&seen(true, true, false)), &seen(true, false, false)), None);
    }

    #[test]
    fn waiting_wins_over_finishing() {
        assert_eq!(transition(Some(&seen(false, false, false)), &seen(true, true, false)), Some(NotifyKind::Waiting));
    }

    #[test]
    fn the_title_is_the_threads_or_else_the_projects() {
        let mut thread = thread_at(1);
        let mut project = project(None);
        project.title = "Kapelle".into();
        thread.title = "Fix the sidebar".into();
        assert_eq!(title(&thread, Some(&project)), "Fix the sidebar");
        thread.title = "  ".into();
        assert_eq!(title(&thread, Some(&project)), "Kapelle");
        assert_eq!(title(&thread, None), "");
    }

    fn question(text: &str) -> ItemBody {
        let asked = Question { question: text.into(), header: "Drink".into(), options: Vec::new(), multi_select: false };
        ItemBody::Question { request: "r".into(), questions: vec![asked], state: RequestState::Pending, answers: Default::default() }
    }

    #[test]
    fn a_waiting_body_says_what_it_waits_on() {
        assert_eq!(waiting_body(None, Some(&question("Tea or water?")), None), "Tea or water?");
        let approval = ItemBody::Approval { request: "r".into(), tool: "Bash".into(), summary: "ls".into(), state: ApprovalState::Pending };
        assert_eq!(waiting_body(None, Some(&approval), None), "Asks to run Bash");
        assert_eq!(waiting_body(None, None, Some(("Count files", None))), "Count files waits for you");
        assert_eq!(waiting_body(None, None, None), "Waits for you");
        // A secret asked for comes first.
        assert_eq!(waiting_body(Some("sudo password"), Some(&approval), Some(("Count files", None))), "Asks for a secret: sudo password");
        // A task's, by the task: the user knows to open it.
        assert_eq!(waiting_body(None, None, Some(("Count files", Some("router login")))), "Count files asks for a secret: router login");
    }

    #[test]
    fn a_finished_body_is_the_start_of_the_reply() {
        let finished = |reply: &str| finished_body(NotifyKind::Finished, Some(reply), None);
        assert_eq!(finished("Done.\n\n  \nAll tests pass.\nNothing else."), "Done.\nAll tests pass.");
        assert_eq!(finished("**Done** with `x`"), "**Done** with `x`");
        assert_eq!(finished_body(NotifyKind::Finished, None, None), "Finished");
        assert_eq!(finished(" \n "), "Finished");
        let long = "word ".repeat(60);
        let cut = finished(&long);
        assert_eq!(cut, format!("{}…", "word ".repeat(40).trim_end()));
        assert!(cut.chars().count() <= BODY_CHARS + 1);
        // A word that crosses the limit goes whole.
        let crossing = format!("{} {}", "a".repeat(195), "b".repeat(20));
        assert_eq!(finished(&crossing), format!("{}…", "a".repeat(195)));
    }

    #[test]
    fn a_failed_body_says_the_error() {
        assert_eq!(finished_body(NotifyKind::Failed, Some("Partial."), Some("rate limited")), "Stopped with an error: rate limited");
        assert_eq!(finished_body(NotifyKind::Failed, None, None), "Stopped with an error");
    }
}
