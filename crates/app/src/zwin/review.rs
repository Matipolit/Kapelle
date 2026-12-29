//! "Review edits": the card of an edit that waits for the user (its diff, or an editor of the whole
//! file with the change in it), and the composer's toggle. What the user types is kept in
//! `Shown::drafts` until the edit is answered: rows and threads come and go without it. What an
//! edit makes of its file, and what the user's text answers, is the service's
//! (`kapelle_core::edits`).

use std::path::Path;
use std::time::Duration;

use kapelle_core::protocol::{Command, EditAnswer, ProposalBody};
use kapelle_core::window::change;
use kapelle_core::window::chat::ChatRow;
use zax::reactive::{effect, signal, timeout, untrack};
use zax::{AnyView, Color, CursorShape, FieldControl, Icon, Key, LineTint, Mods, Signal, Span, Theme, TypeSize, View, ViewExt, button, code_block, code_editor, column, icon, rich, row, space, span, spinner, switch, text, text_input};

use super::parts::{nothing, when};
use super::state::{Shared, Win};
use crate::shared::syntax::Language;
use crate::shared::threads::id;

/// What the window knows of an edit that waits, by its item.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    /// The file as it is and as the agent would make it, once the service said.
    file: Option<File>,
    /// The user's version, once it is another than the agent's.
    typed: Option<String>,
    /// Counts the times the editor's text was set from here, not typed.
    set: u32,
    editing: bool,
    /// Being rejected: why is asked.
    rejecting: bool,
    /// Why, as typed so far.
    why: String,
    /// The field to be shown next takes the keyboard: a button of the card was pressed. Not one
    /// that comes back with its thread.
    grab: bool,
    /// The file changed after the user was shown it: what the edit makes of it as it is now.
    now: Option<File>,
    /// Why its text can't be shown.
    why_not: String,
}

#[derive(Clone, Debug, PartialEq)]
struct File {
    before: String,
    after: String,
    first_line: usize,
}

/// How many lines around a change the diff shows, as the service's.
const AROUND: usize = 2;
/// The editor's lines, and how many of them show at most.
const LINE: f32 = 20.0;
const LINES: usize = 20;
/// The diff, its counts and tints follow the typing this long after it stops.
const REST: Duration = Duration::from_millis(150);

impl Draft {
    /// What was typed can't land as it is.
    fn stuck(&self) -> bool {
        self.typed.is_some() && (self.now.is_some() || !self.why_not.is_empty())
    }
}

impl Win {
    fn change_draft(&self, item: &str, change: impl FnOnce(&mut Draft)) {
        self.shown.drafts.update(|drafts| change(drafts.entry(item.to_string()).or_default()));
    }

    /// Turns the review of the open thread's edits on or off; a new one's before its first message.
    pub fn set_review(&self, on: bool) {
        let Some(thread) = self.open() else { return };
        if !self.exists(thread) {
            self.review_new.borrow_mut().insert(thread, on);
        } else {
            self.send(Command::SetReviewEdits { thread, on });
        }
        self.shown.review.set(Some(on));
    }

    fn answer_edit(&self, item: &str, answer: EditAnswer) {
        if let (Some(thread), Some(item)) = (self.open(), id(item)) {
            self.send(Command::AnswerEdit { thread, item, answer });
        }
    }

    /// Opens the editor of the edit `item`, asking for its file the first time.
    fn edit_edit(&self, item: &str) {
        let known = self.shown.drafts.with_untracked(|drafts| drafts.get(item).is_some_and(|draft| draft.file.is_some()));
        self.change_draft(item, |draft| (draft.editing, draft.grab) = (true, true));
        if !known && let (Some(thread), Some(item)) = (self.open(), id(item)) {
            self.send(Command::ReadProposal { thread, item });
        }
    }

    /// Lets the edit land: the user's version of it, if there is one. Not while that is of a file
    /// that has changed since: it would write over the change.
    fn accept_edit(&self, item: &str) {
        let answer = self.shown.drafts.with_untracked(|drafts| match drafts.get(item) {
            Some(draft) if draft.stuck() => None,
            Some(Draft { typed: Some(text), file: Some(file), .. }) => Some(EditAnswer::Text { text: text.clone(), before: file.before.clone() }),
            _ => Some(EditAnswer::Accept),
        });
        if let Some(answer) = answer {
            self.answer_edit(item, answer);
        }
    }

    /// Lets the edit land, and those after it; those that wait beside it too, but for one the user is
    /// at work on: that goes on waiting for them.
    fn accept_rest(&self, item: &str) {
        let beside: Vec<String> = self.view.borrow().waiting_edits().into_iter().map(|id| id.to_string()).filter(|id| id != item).collect();
        self.answer_edit(item, EditAnswer::AcceptRest);
        for other in beside {
            let touched = self.shown.drafts.with_untracked(|drafts| drafts.get(&other).is_some_and(|draft| draft.typed.is_some() || draft.editing || draft.rejecting));
            if !touched {
                self.answer_edit(&other, EditAnswer::Accept);
            }
        }
    }

    /// What the service says an edit makes of its file.
    pub(super) fn take_proposal(&self, item: &str, stale: bool, body: ProposalBody) {
        // Only what was asked for here: another window's isn't what the user was shown.
        if !self.shown.drafts.with_untracked(|drafts| drafts.get(item).is_some_and(|draft| if stale { draft.typed.is_some() } else { draft.file.is_none() })) {
            return;
        }
        self.change_draft(item, |draft| match body {
            ProposalBody::Text { before, after, first_line } => {
                let file = File { before, after, first_line };
                if stale {
                    draft.now = Some(file);
                } else {
                    draft.file = Some(file);
                    draft.set += 1;
                }
            }
            ProposalBody::None { why } => {
                draft.why_not = why;
                // What was typed stays to be seen.
                draft.editing &= stale;
            }
        });
    }

    /// The edit `item`, which waits still, says something else than before: its file changed. What was
    /// made from the file as it was isn't shown for it any more; what was typed is, until it is sent.
    pub(super) fn edit_shown_anew(&self, item: &str) {
        if self.shown.drafts.with_untracked(|drafts| drafts.get(item).is_some_and(|draft| draft.typed.is_none())) {
            self.change_draft(item, |draft| (draft.file, draft.editing, draft.why_not) = (None, false, String::new()));
        }
    }

    /// A thread is opened: its cards show their diffs, with what was typed in them. An editor would
    /// be at the file's start, or take the keyboard to be at the change.
    pub(super) fn close_editors(&self) {
        // Nor is a file read before kept where nothing was typed: it may be another by now.
        let old = |draft: &Draft| draft.editing || draft.typed.is_none() && draft.file.is_some();
        if self.shown.drafts.with_untracked(|drafts| drafts.values().any(old)) {
            self.shown.drafts.update(|drafts| {
                for draft in drafts.values_mut() {
                    draft.editing = false;
                    if draft.typed.is_none() {
                        draft.file = None;
                    }
                }
            });
        }
    }

    /// Lets go of what was kept for edits that don't wait any more.
    pub(super) fn drop_answered(&self) {
        let view = self.view.borrow();
        let gone = |item: &String| id(item).is_some_and(|item| view.knows(item) && !view.edit_waits(item));
        if self.shown.drafts.with_untracked(|drafts| drafts.keys().any(gone)) {
            self.shown.drafts.update(|drafts| drafts.retain(|item, _| !gone(item)));
        }
    }
}

/// The composer's toggle, where the open thread's edits can be reviewed; `tight`: its icon alone.
pub fn toggle<T: Fn() -> bool + Copy + 'static>(win: Shared, theme: &Theme, tight: T) -> impl View + use<T> {
    let review = win.shown.review;
    let theme = theme.clone();
    when(move || review.with(Option::is_some), move || {
        let win = win.clone();
        let on = move || review.get() == Some(true);
        let hovered = signal(false);
        let (accent, soft, hover, dim) = (theme.accent, theme.accent_soft, theme.hover, theme.text);
        let words = when(move || !tight(), move || {
            rich(move || vec![span("Review edits").weight(if on() { 600 } else { 400 })]).size(TypeSize { size: 13.0, line: 20.0 }).color(move || if on() { accent } else { dim })
        });
        row((icon(Icon::Eye).size(14.0).color(move || if on() { accent } else { dim }), words))
            .gap(space::S)
            .align_center()
            .height(28.0)
            .padding_xy(space::S, 0.0)
            .radius(theme.radii.small)
            .background(move || if on() { soft } else if hovered.get() { hover } else { [0.0; 4] })
            .hovered(hovered)
            .cursor(CursorShape::Pointer)
            .on_click(move || win.set_review(!on()))
            .tooltip("Review edits: each one waits for you, and can be changed, before it lands")
            .layout(|s| s.flex_shrink = 0.0)
    })
}

/// What a tool's row says of the review its edit went through.
pub fn tag<F: Fn() -> String + 'static>(theme: &Theme, review: F) -> impl View + use<F> {
    let (accent, positive, negative) = (theme.accent, theme.positive, theme.negative);
    switch(review, move |review| {
        let (words, colour) = match review.as_str() {
            "edited" => ("EDITED", accent),
            "accepted" => ("ACCEPTED", positive),
            "rejected" => ("REJECTED", negative),
            _ => return nothing(),
        };
        AnyView::new(rich(vec![span(words).weight(600)]).size(super::parts::typo::OVERLINE).color(colour).layout(|s| s.flex_shrink = 0.0))
    })
}

fn pill<F: Fn() -> String + 'static>(words: F, colour: Color) -> impl View + use<F> {
    let [r, g, b, _] = colour;
    column((rich(move || vec![span(words()).mono().weight(600)]).size(TypeSize { size: 11.0, line: 14.0 }).color(colour),))
        .padding_xy(space::S, 2.0)
        .radius(4.0)
        .background([r, g, b, 0.14])
        .layout(|s| s.flex_shrink = 0.0)
}

/// What a version of the file changes.
#[derive(Clone, Default, PartialEq)]
struct Worked {
    diff: String,
    added: i32,
    removed: i32,
    /// The lines it puts in, by their place in it.
    put_in: Vec<(usize, usize)>,
}

fn worked(before: &str, text: &str) -> Worked {
    let whole = change::lines(before, text);
    let count = |added: bool| change::runs(&whole).iter().filter(|run| run.added == added).map(|run| run.count as i32).sum();
    Worked { added: count(true), removed: count(false), put_in: change::put_in(&whole), diff: change::near(&whole, AROUND) }
}

fn soft([r, g, b, _]: Color, a: f32) -> Color {
    [r, g, b, a]
}

/// What the card shows under its head.
#[derive(Clone, Copy, PartialEq)]
enum Shows {
    Diff,
    /// The editor's file is asked for.
    Waiting,
    Editor,
}

/// The card of an edit that waits.
pub fn card(win: Shared, theme: &Theme, chat: Signal<ChatRow>) -> impl View + use<> {
    let theme = theme.clone();
    let item = chat.with_untracked(|row| row.item.clone());
    let drafts = win.shown.drafts;
    let of = {
        let item = item.clone();
        move |read: fn(&Draft) -> bool| drafts.with(|drafts| drafts.get(&item).is_some_and(read))
    };
    let (typed, stale) = {
        let (a, b) = (of.clone(), of.clone());
        (std::rc::Rc::new(move || a(|draft| draft.typed.is_some())), std::rc::Rc::new(move || b(|draft| draft.now.is_some())))
    };
    // What the version shown changes: the agent's as the row says it, else worked out from the
    // user's, a moment after the last key.
    let agents = move || chat.with(|row| Worked { diff: row.text.clone(), added: row.added, removed: row.removed, put_in: Vec::new() });
    let shown = signal(untrack(agents));
    {
        let item = item.clone();
        let mut first = true;
        effect(move || {
            let mine = drafts.with(|drafts| drafts.get(&item).and_then(|draft| draft.file.as_ref().map(|file| (file.before.clone(), draft.typed.clone().unwrap_or_else(|| file.after.clone())))));
            let Some((before, text)) = mine else { return shown.set(agents()) };
            // At once when it is made (a thread opened again).
            if std::mem::take(&mut first) {
                return shown.set(worked(&before, &text));
            }
            timeout(REST, move || shown.set(worked(&before, &text)));
        });
    }

    let agent = win.open_agent();
    let (warning, accent) = (theme.warning, theme.accent);
    let ui = TypeSize { size: 13.0, line: 20.0 };
    let head = {
        let (typed, opener) = (typed.clone(), win.clone());
        row((
            icon(Icon::FilePen).size(16.0).color(warning),
            rich(vec![span(format!("{agent} wants to change")).weight(600)]).size(ui).color(warning).layout(|s| s.flex_shrink = 0.0),
            rich(move || vec![span(chat.with(|row| row.title.clone())).mono()])
                .size(ui)
                .color(theme.link)
                .elide_middle()
                .min_width(0.0)
                .cursor(CursorShape::Pointer)
                .on_click(move || opener.read_file(chat.with_untracked(|row| row.title.clone()))),
            pill(move || format!("+{}", shown.with(|shown| shown.added)), theme.positive),
            pill(move || format!("−{}", shown.with(|shown| shown.removed)), theme.negative),
            column(()).grow(1.0),
            when(move || typed(), move || rich(vec![span("YOUR VERSION").weight(600)]).size(super::parts::typo::OVERLINE).color(accent).layout(|s| s.flex_shrink = 0.0)),
        ))
        .gap(space::S)
        .align_center()
    };

    let shows = {
        let item = item.clone();
        move || {
            drafts.with(|drafts| match drafts.get(&item) {
                Some(draft) if draft.editing && draft.file.is_some() => (Shows::Editor, draft.set),
                Some(draft) if draft.editing => (Shows::Waiting, 0),
                _ => (Shows::Diff, 0),
            })
        }
    };
    let body = {
        let (win, item, theme) = (win.clone(), item.clone(), theme.clone());
        switch(shows.clone(), move |(shows, _)| match shows {
            Shows::Diff => AnyView::new(diff(&theme, chat, shown)),
            Shows::Waiting => AnyView::new(row((spinner().size(16.0, 16.0),)).justify_center().padding(space::L)),
            Shows::Editor => editor(win.clone(), &theme, &item, chat, shown),
        })
    };

    // What stands in the way of an answer.
    let said = {
        let (win, item, stale) = (win.clone(), item.clone(), stale.clone());
        let why = {
            let item = item.clone();
            move || drafts.with(|drafts| drafts.get(&item).map(|draft| draft.why_not.clone()).unwrap_or_default())
        };
        switch(move || (stale(), why()), move |(stale, why)| {
            if stale {
                let (win, item) = (win.clone(), item.clone());
                return AnyView::new(
                    row((
                        icon(Icon::CircleAlert).size(16.0).color(warning),
                        text("The file changed on the disk after you were shown it. What you typed can't land over that: it is still here, for you to copy what you want of it before you take the file as it is now.").size(ui.size).grow(1.0).min_width(0.0),
                        button("Use the file as it is now").small().on_click(move || {
                            win.change_draft(&item, |draft| {
                                draft.file = draft.now.take().or(draft.file.take());
                                draft.typed = None;
                                draft.set += 1;
                                draft.grab = true;
                            });
                        }),
                    ))
                    .gap(space::S)
                    .align_center(),
                );
            }
            if why.is_empty() { nothing() } else { AnyView::new(text(why).dim().size(ui.size)) }
        })
    };

    let foot = {
        let (win, item, typed, stale) = (win.clone(), item.clone(), typed.clone(), stale.clone());
        let (rejecting, stuck) = (of.clone(), of.clone());
        let editable = {
            let of = of.clone();
            move || chat.with(|row| row.data["editable"].as_bool() == Some(true)) && !of(|draft| !draft.why_not.is_empty() && draft.file.is_none())
        };
        let editing = of.clone();
        switch(
            move || (rejecting(|draft| draft.rejecting), editing(|draft| draft.editing), typed(), stale(), stuck(Draft::stuck), editable()),
            move |(rejecting, editing, typed, stale, stuck, editable)| {
                let act = |act: fn(&Win, &str)| {
                    let (win, item) = (win.clone(), item.clone());
                    move || act(&win, &item)
                };
                if rejecting {
                    return AnyView::new(reject(win.clone(), item.clone()));
                }
                let left: AnyView = if editing {
                    AnyView::new(
                        row((
                            button("Back to the diff").small().ghost().icon(Icon::ArrowLeft).on_click(act(|win, item| win.change_draft(item, |draft| draft.editing = false))),
                            button(format!("{agent}'s version")).small().ghost().icon(Icon::Undo).enabled(typed && !stale).on_click(act(|win, item| {
                                win.change_draft(item, |draft| {
                                    draft.typed = None;
                                    draft.set += 1;
                                    draft.grab = true;
                                })
                            })),
                        ))
                        .gap(space::XS),
                    )
                } else if typed {
                    nothing()
                } else {
                    AnyView::new(button("Accept the rest of this turn").small().ghost().on_click(act(Win::accept_rest)).tooltip(format!("This edit and those after it land by themselves until {agent} is done")))
                };
                let edit = if editing || !editable { nothing() } else { AnyView::new(button("Edit").small().icon(Icon::Pencil).on_click(act(|win, item| win.edit_edit(item)))) };
                AnyView::new(
                    row((
                        left,
                        column(()).grow(1.0),
                        button("Reject").small().on_click(act(|win, item| win.change_draft(item, |draft| (draft.rejecting, draft.grab) = (true, true)))),
                        edit,
                        button(if typed { "Accept my version" } else { "Accept" }).small().primary().icon(Icon::Check).enabled(!stuck).on_click(act(|win, item| win.accept_edit(item))),
                    ))
                    .gap(space::S)
                    .align_center(),
                )
            },
        )
    };

    let keys = {
        let (win, item) = (win.clone(), item.clone());
        move |ev: &zax::KeyEvent| {
            let (editing, rejecting) = drafts.with_untracked(|drafts| drafts.get(&item).map_or((false, false), |draft| (draft.editing, draft.rejecting)));
            if ev.is(Key::Escape, Mods::NONE) && (editing || rejecting) {
                win.change_draft(&item, |draft| if draft.rejecting { draft.rejecting = false } else { draft.editing = false });
                return true;
            }
            if ev.is(Key::Enter, Mods::CTRL) && editing && !rejecting {
                win.accept_edit(&item);
                return true;
            }
            false
        }
    };
    column((head, body, said, foot))
        .gap(space::M)
        .padding(space::L)
        .background(zax::theme::over(theme.surface, soft(warning, if theme.dark { 0.06 } else { 0.08 })))
        .border(1.0, soft(warning, 0.45))
        .radius(zax::radius::MEDIUM)
        .on_key(keys)
}

/// Asks why the edit is rejected, which may be left out.
fn reject(win: Shared, item: String) -> impl View + use<> {
    let (typed, grab) = win.shown.drafts.with_untracked(|drafts| drafts.get(&item).map(|draft| (draft.why.clone(), draft.grab)).unwrap_or_default());
    let why = signal(typed);
    {
        let (win, item) = (win.clone(), item.clone());
        effect(move || {
            let why = why.get();
            untrack(|| win.change_draft(&item, |draft| (draft.why, draft.grab) = (why, false)));
        });
    }
    let send = {
        let (win, item) = (win.clone(), item.clone());
        std::rc::Rc::new(move || win.answer_edit(&item, EditAnswer::Reject { why: why.get_untracked() }))
    };
    let enter = send.clone();
    row((
        text_input()
            .value(why)
            .placeholder(format!("What should {} do instead? (may be left empty)", win.open_agent()))
            .autofocus(grab)
            .on_key(move |ev| {
                if ev.key == Key::Enter {
                    enter();
                }
                ev.key == Key::Enter
            })
            .grow(1.0)
            .min_width(0.0),
        button("Back").small().ghost().on_click(move || win.change_draft(&item, |draft| draft.rejecting = false)),
        button("Reject").small().danger().on_click(move || send()),
    ))
    .gap(space::S)
    .align_center()
}

/// The change as a diff, its code coloured.
fn diff(theme: &Theme, chat: Signal<ChatRow>, shown: Signal<Worked>) -> impl View + use<> {
    let (positive, negative, faint) = (soft(theme.positive, 0.2), soft(theme.negative, 0.2), theme.text_faint);
    let styler = Language::of(Path::new(&chat.with_untracked(|row| row.title.clone()))).styler(theme);
    // Each line's mark, and the line after a space: `+ x`.
    let lines = move || shown.with(|shown| shown.diff.lines().map(|line| (line.chars().next().unwrap_or(' '), line.get(1..).unwrap_or_default().to_string())).collect::<Vec<_>>());
    let words = move || lines().iter().map(|(mark, line)| format!("{mark} {line}")).collect::<Vec<_>>().join("\n");
    let spans = move || {
        let mut out: Vec<Span> = Vec::new();
        for (n, (mark, line)) in lines().into_iter().enumerate() {
            let start = if n == 0 { "" } else { "\n" };
            out.push(span(format!("{start}{mark} ")).color(faint));
            let mut at = 0;
            for (range, style) in styler.as_ref().map(|styler| styler(&line, 0).0).unwrap_or_default() {
                if range.start > at {
                    out.push(span(&line[at..range.start]));
                }
                at = range.end;
                out.push(Span { text: line[range].to_string(), style });
            }
            out.push(span(&line[at..]));
        }
        out
    };
    let tints = move || {
        shown.with(|shown| change::runs(&shown.diff)).iter().map(|run| LineTint { first: run.first, count: run.count, color: if run.added { positive } else { negative } }).collect::<Vec<_>>()
    };
    column((code_block(words).spans(spans).tints(tints).bare().size(13.0),)).padding(space::S).background(theme.sunken).border(theme.controls.border, theme.border).radius(theme.radii.medium)
}

/// The whole file with the change in it, to be changed further.
fn editor(win: Shared, theme: &Theme, item: &str, chat: Signal<ChatRow>, shown: Signal<Worked>) -> AnyView {
    let drafts = win.shown.drafts;
    let Some((file, typed, grab)) = drafts.with_untracked(|drafts| drafts.get(item).and_then(|draft| Some((draft.file.clone()?, draft.typed.clone(), draft.grab)))) else { return nothing() };
    let value = signal(typed.unwrap_or_else(|| file.after.clone()));
    {
        let (win, item, after) = (win.clone(), item.to_string(), file.after.clone());
        effect(move || {
            let typed = value.with(|text| (*text != after).then(|| text.clone()));
            untrack(|| {
                if drafts.with_untracked(|drafts| drafts.get(&item).is_some_and(|draft| draft.typed != typed)) {
                    win.change_draft(&item, |draft| draft.typed = typed);
                }
            });
        });
    }
    let control = FieldControl::new();
    {
        // Once it is laid out: at the change, with the keyboard, which a selection takes too; not
        // unless a button opened it.
        let (control, first, win, item) = (control.clone(), file.first_line, win.clone(), item.to_string());
        timeout(Duration::ZERO, move || {
            if !grab {
                return;
            }
            let at = value.with_untracked(|text| text.split_inclusive('\n').take(first).map(str::len).sum::<usize>());
            control.focus();
            control.select(at..at);
            win.change_draft(&item, |draft| draft.grab = false);
        });
    }
    let green = soft(theme.positive, 0.16);
    let tints = move || shown.with(|shown| shown.put_in.iter().map(|&(first, count)| LineTint { first, count, color: green }).collect::<Vec<_>>());
    let language = Language::of(Path::new(&chat.with_untracked(|row| row.title.clone())));
    let styler = language.styler(theme);
    let lines = value.with_untracked(|text| text.lines().count() + 2).clamp(4, LINES);
    let indent = if value.with_untracked(|text| text.lines().filter(|line| line.starts_with('\t')).count() > text.lines().filter(|line| line.starts_with("  ")).count()) { "\t" } else { "    " };
    AnyView::new(
        column((code_editor(value).control(control).tints(tints).indent(indent).lines(move || styler.clone()).size(TypeSize { size: 13.0, line: LINE }).grow(1.0),))
            .height(lines as f32 * LINE)
            .background(theme.sunken)
            .border(theme.controls.border, theme.border_strong)
            .radius(theme.radii.medium)
            .clip(),
    )
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use kapelle_core::model::{ApprovalState, EditAsked, Id, Item, ItemBody, ModelChoice, Project, ProviderInfo, ToolKind, ToolStatus};
    use kapelle_core::protocol::{Command, EditAnswer, Event, ProposalBody, ThreadView};
    use zax::{Driver, Key, KeyEvent, Mods};

    use super::super::bench::{driver_with_commands, thread_in};
    use super::super::state::Shared;
    use crate::shared::threads::{UiEvent, opened};

    const BEFORE: &str = "one\ntwo\nthree\n";
    const AFTER: &str = "one\n2\nthree\n";

    struct Window {
        d: Driver,
        win: Shared,
        commands: tokio::sync::mpsc::UnboundedReceiver<Command>,
        project: Project,
        threads: Vec<ThreadView>,
        call: Item,
        ask: Item,
        _dir: tempfile::TempDir,
    }

    fn provider(id: &str, reviews_edits: bool) -> ProviderInfo {
        // As they are called: Claude, Codex.
        let name = id[..1].to_uppercase() + &id[1..];
        ProviderInfo { id: id.into(), name, account: String::new(), available: true, problem: String::new(), models: Vec::new(), permission_modes: vec![kapelle_core::model::PermissionMode::FullAccess], reviews_edits, reviews_everywhere: false }
    }

    fn item(thread: Id, body: ItemBody) -> Item {
        Item { id: Id::new(), thread, parent: None, created_at: 1, updated_at: 1, body }
    }

    impl Window {
        /// Two threads of Claude's in a project here, the first open with an edit that waits.
        fn new() -> Window {
            let dir = tempfile::tempdir().unwrap();
            let (d, win, commands) = driver_with_commands(dir.path());
            let project: Project = serde_json::from_value(serde_json::json!({"id": Id::new(), "machine": Id::new(), "title": "Kapelle", "path": "/w", "createdAt": 0, "lastUsedAt": 0})).unwrap();
            let threads: Vec<ThreadView> = ["Fix", "Other"].map(|title| thread_in(project.id, title)).into_iter().collect();
            let thread = threads[0].thread.id;
            let call = item(thread, ItemBody::ToolCall { tool: ToolKind::FileChange, title: "/w/src/a.rs".into(), input: "{}".into(), output: String::new(), status: ToolStatus::Running, added: None, removed: None });
            let edit = EditAsked { call: Some(call.id), path: "src/a.rs".into(), diff: " one\n-two\n+2\n three".into(), added: 1, removed: 1, editable: true, changed: false };
            let ask = item(thread, ItemBody::Approval { request: "r".into(), tool: "Edit".into(), summary: "{}".into(), state: ApprovalState::Pending, edit: Some(edit) });
            let mut w = Window { d, win, commands, project, threads, call, ask, _dir: dir };
            // Wide enough for the toggle's words.
            w.d.resize(1.0, (1600, 800));
            w.says(Event::Providers { providers: vec![provider("claude", true), provider("codex", false)] });
            w.sidebar();
            w.open(0);
            w
        }

        fn says(&mut self, event: Event) {
            self.win.handle(UiEvent::Service(event));
            self.update();
        }

        fn sidebar(&mut self) {
            let event = Event::Sidebar { projects: vec![self.project.clone()], threads: self.threads.clone(), scratch: None, here: Some(self.project.machine) };
            self.says(event);
        }

        /// Opens the `n`th thread; the first has the edit.
        fn open(&mut self, n: usize) {
            let thread = self.threads[n].thread.id;
            self.win.open_thread(thread);
            self.update();
            let said = item(thread, ItemBody::UserMessage { text: "go".into() });
            let items = if n == 0 { vec![said, self.call.clone(), self.ask.clone()] } else { vec![said] };
            self.win.handle(opened(&self.win.known_open, thread, items, Vec::new(), false));
            self.update();
            self.sent();
        }

        fn update(&mut self) {
            self.d.update();
            self.d.run_timers(Instant::now() + std::time::Duration::from_secs(1));
            self.d.update();
            self.d.paint();
        }

        fn sent(&mut self) -> Vec<Command> {
            std::iter::from_fn(|| self.commands.try_recv().ok())
                .filter(|c| matches!(c, Command::SetReviewEdits { .. } | Command::ReadProposal { .. } | Command::AnswerEdit { .. } | Command::AnswerApproval { .. } | Command::Send { .. } | Command::Stop { .. }))
                .collect()
        }

        fn shows(&self, words: &str) -> bool {
            let ui = self.d.ui.borrow();
            ui.find_text(words).is_some_and(|id| ui.bounds(id).h > 0.0)
        }

        fn click(&mut self, words: &str) {
            let b = {
                let ui = self.d.ui.borrow();
                ui.bounds(ui.find_text(words).unwrap_or_else(|| panic!("no {words:?} is shown")))
            };
            self.d.pointer_move(b.x + b.w / 2.0, b.y + b.h / 2.0);
            self.d.press();
            self.d.release();
            self.update();
        }

        fn key(&mut self, key: Key, mods: Mods) {
            self.d.key(&KeyEvent { key, mods, text: None, repeat: false });
            self.update();
        }

        fn types(&mut self, words: &str) {
            for c in words.chars() {
                self.d.key(&KeyEvent::typed(&c.to_string()));
            }
            self.update();
        }

        fn answer(&self, answer: EditAnswer) -> Command {
            Command::AnswerEdit { thread: self.ask.thread, item: self.ask.id, answer }
        }

        fn proposal(&mut self, stale: bool, before: &str, after: &str, first_line: usize) {
            let body = ProposalBody::Text { before: before.into(), after: after.into(), first_line };
            self.says(Event::Proposal { thread: self.ask.thread, item: self.ask.id, stale, body });
        }

        /// The card's editor open, the caret at the start of the first line that changed.
        fn editing(&mut self) {
            self.click("Edit");
            assert_eq!(self.sent(), [Command::ReadProposal { thread: self.ask.thread, item: self.ask.id }]);
            self.proposal(false, BEFORE, AFTER, 1);
            assert!(self.shows(AFTER));
        }

        fn composer_is_empty(&self) -> bool {
            self.shows("Write in Markdown (/ for commands, @ for files)")
        }
    }

    #[test]
    fn the_card_answers_as_its_buttons_say() {
        for (button, answer) in [("Accept", EditAnswer::Accept), ("Accept the rest of this turn", EditAnswer::AcceptRest)] {
            let mut w = Window::new();
            assert!(w.shows("src/a.rs") && w.shows("+1") && w.shows("−1"));
            w.click(button);
            assert_eq!(w.sent(), [w.answer(answer)]);
        }
    }

    #[test]
    fn the_toggle_is_offered_where_it_works() {
        let mut w = Window::new();
        w.click("Review edits");
        assert_eq!(w.sent(), [Command::SetReviewEdits { thread: w.ask.thread, on: true }]);
        w.threads[0].thread.review_edits = true;
        w.sidebar();
        assert_eq!(w.win.shown.review.get_untracked(), Some(true));
        w.click("Review edits");
        assert_eq!(w.sent(), [Command::SetReviewEdits { thread: w.ask.thread, on: false }]);
        // One whose agent says it can't has none; nor, from an older Kapelle, does a project whose
        // agent works through Kapelle's tools.
        w.threads[0].thread.provider = "codex".into();
        w.threads[0].thread.model = ModelChoice { provider: "codex".into(), model: "m".into(), options: Default::default() };
        w.sidebar();
        assert!(!w.shows("Review edits"));
        w.threads[0].thread.provider = "claude".into();
        w.threads[0].thread.model.provider = "claude".into();
        w.sidebar();
        assert!(w.shows("Review edits"));
        w.project.screen = true;
        w.sidebar();
        assert!(!w.shows("Review edits"));
        w.says(Event::Providers { providers: vec![ProviderInfo { reviews_everywhere: true, ..provider("claude", true) }] });
        assert!(w.shows("Review edits"));
        w.project.screen = false;
        // A service that doesn't say so can't.
        w.says(Event::Providers { providers: vec![provider("claude", false)] });
        assert!(!w.shows("Review edits"));
    }

    #[test]
    fn the_rest_leaves_what_the_user_is_changing() {
        let mut w = Window::new();
        let thread = w.ask.thread;
        let beside: Vec<Item> = (0..2).map(|_| Item { id: Id::new(), ..w.ask.clone() }).collect();
        for item in &beside {
            w.says(Event::ItemAdded { item: item.clone() });
        }
        w.win.change_draft(&beside[1].id.to_string(), |draft| draft.typed = Some("mine".into()));
        w.win.accept_rest(&w.ask.id.to_string());
        let answered = |item: &Item, answer| Command::AnswerEdit { thread, item: item.id, answer };
        assert_eq!(w.sent(), [answered(&w.ask, EditAnswer::AcceptRest), answered(&beside[0], EditAnswer::Accept)]);
    }

    #[test]
    fn a_card_asked_about_anew_shows_the_file_as_it_is_now() {
        let mut w = Window::new();
        let item = w.ask.id.to_string();
        w.win.edit_edit(&item);
        w.win.take_proposal(&item, false, ProposalBody::Text { before: "one\ntwo\nthree\n".into(), after: "one\n2\nthree\n".into(), first_line: 1 });
        w.win.change_draft(&item, |draft| draft.editing = false);
        let mut anew = w.ask.clone();
        let ItemBody::Approval { edit: Some(edit), .. } = &mut anew.body else { unreachable!() };
        (edit.diff, edit.removed) = ("-theirs\n+2".into(), 1);
        w.says(Event::ItemChanged { item: anew });
        assert!(w.win.shown.drafts.with_untracked(|drafts| drafts[&item].file.is_none()));
        // Nor is it kept through another thread; what was typed is.
        let read = ProposalBody::Text { before: "theirs\n".into(), after: "2\n".into(), first_line: 0 };
        for typed in [None, Some("mine".to_string())] {
            w.win.take_proposal(&item, false, read.clone());
            w.win.change_draft(&item, |draft| draft.typed = typed.clone());
            w.open(1);
            w.open(0);
            assert_eq!(w.win.shown.drafts.with_untracked(|drafts| drafts[&item].file.is_some()), typed.is_some());
        }
    }

    #[test]
    fn the_card_is_its_agents() {
        let mut w = Window::new();
        assert!(w.shows("Claude wants to change"));
        w.threads[0].thread.provider = "codex".into();
        w.sidebar();
        w.open(1);
        w.open(0);
        assert!(w.shows("Codex wants to change"));
    }

    #[test]
    fn short_of_room_the_toggle_is_its_icon() {
        let mut w = Window::new();
        assert!(w.shows("Review edits"));
        w.d.resize(1.0, (1100, 800));
        w.update();
        w.update();
        assert!(!w.shows("Review edits"));
        assert_eq!(w.win.shown.review.get_untracked(), Some(false), "still offered");
        w.d.resize(1.0, (1600, 800));
        w.update();
        w.update();
        assert!(w.shows("Review edits"));
    }

    #[test]
    fn a_new_chats_toggle_goes_before_its_first_message() {
        let mut w = Window::new();
        w.win.new_thread(w.project.id);
        w.update();
        w.sent();
        let picked = ModelChoice { provider: "claude".into(), model: "m".into(), options: Default::default() };
        w.win.pick(picked, kapelle_core::model::PermissionMode::FullAccess);
        w.win.refresh_thread();
        w.update();
        w.click("Review edits");
        assert_eq!(w.win.shown.review.get_untracked(), Some(true));
        let thread = w.win.open().unwrap();
        w.win.send_message("hi".into(), Vec::new(), Vec::new()).unwrap();
        let sent = w.sent();
        assert!(matches!(&sent[..], [Command::SetReviewEdits { thread: a, on: true }, Command::Send { thread: b, .. }] if (*a, *b) == (thread, thread)), "{sent:?}");
        // Another new chat starts without it.
        w.win.new_thread(w.project.id);
        w.update();
        if w.win.open() != Some(thread) {
            assert_eq!(w.win.shown.review.get_untracked(), Some(false));
        }
    }

    #[test]
    fn each_new_chat_has_its_own_toggle() {
        let mut w = Window::new();
        w.win.new_thread(w.project.id);
        w.update();
        w.win.pick(ModelChoice { provider: "claude".into(), model: "m".into(), options: Default::default() }, kapelle_core::model::PermissionMode::FullAccess);
        w.update();
        let first = w.win.open().unwrap();
        w.click("Review edits");
        // One that the service was never asked about is told with its message all the same: the
        // service may have been started again since.
        w.sent();
        w.win.review_new.borrow_mut().insert(Id::new(), false);
        assert_eq!(w.win.shown.review.get_untracked(), Some(true));
        w.win.refresh_thread();
        assert_eq!(w.win.shown.review.get_untracked(), Some(true), "whatever another one's is");
        w.win.send_message("hi".into(), Vec::new(), Vec::new()).unwrap();
        assert!(matches!(&w.sent()[..], [Command::SetReviewEdits { thread, on: true }, Command::Send { .. }] if *thread == first));
    }

    #[test]
    fn once_typed_accept_lands_the_typed_text() {
        let mut w = Window::new();
        w.editing();
        w.types("mine ");
        let mine = "one\nmine 2\nthree\n";
        assert!(w.shows(mine) && w.shows("YOUR VERSION") && w.composer_is_empty());
        // From the diff too, which shows it.
        w.click("Back to the diff");
        assert!(!w.shows(mine) && w.shows("  one\n- two\n+ mine 2\n  three"));
        w.click("Edit");
        assert!(w.shows(mine), "kept");
        assert!(w.sent().is_empty(), "nothing is asked again");
        w.click("Back to the diff");
        w.click("Accept my version");
        assert_eq!(w.sent(), [w.answer(EditAnswer::Text { text: mine.into(), before: BEFORE.into() })]);
    }

    #[test]
    fn claudes_version_drops_what_was_typed() {
        let mut w = Window::new();
        w.editing();
        w.types("mine");
        w.click("Claude's version");
        assert!(w.shows(AFTER) && !w.shows("YOUR VERSION"));
        w.click("Accept");
        assert_eq!(w.sent(), [w.answer(EditAnswer::Accept)]);
    }

    #[test]
    fn typed_text_outlives_another_thread_and_goes_with_its_answer() {
        let mut w = Window::new();
        w.editing();
        w.types("mine ");
        w.open(1);
        assert!(!w.shows("src/a.rs"));
        w.open(0);
        assert!(w.shows("YOUR VERSION") && w.shows("  one\n- two\n+ mine 2\n  three"));
        w.click("Edit");
        assert!(w.shows("one\nmine 2\nthree\n"));
        let ItemBody::Approval { edit: Some(edit), .. } = &w.ask.body else { unreachable!() };
        let answered = Item { body: ItemBody::Approval { request: "r".into(), tool: "Edit".into(), summary: "{}".into(), state: ApprovalState::Allowed, edit: Some(EditAsked { changed: true, ..edit.clone() }) }, ..w.ask.clone() };
        w.says(Event::ItemChanged { item: answered });
        assert!(w.shows("EDITED") && !w.shows("Reject"));
        assert!(w.win.shown.drafts.with_untracked(|drafts| drafts.is_empty()));
    }

    #[test]
    fn a_file_changed_meanwhile_keeps_what_was_typed() {
        let mut w = Window::new();
        w.editing();
        w.types("mine ");
        w.click("Accept my version");
        w.sent();
        w.proposal(true, "zero\none\ntwo\nthree\n", "zero\none\n2\nthree\n", 2);
        assert!(w.shows("one\nmine 2\nthree\n"), "still there");
        // It would write over theirs: it can't be accepted.
        w.click("Accept my version");
        assert_eq!(w.sent(), []);
        w.click("Use the file as it is now");
        assert!(w.shows("zero\none\n2\nthree\n"));
        w.types("x");
        w.click("Accept my version");
        assert_eq!(w.sent(), [w.answer(EditAnswer::Text { text: "zero\none\nx2\nthree\n".into(), before: "zero\none\ntwo\nthree\n".into() })]);
    }

    #[test]
    fn typed_text_that_can_never_land_is_still_there() {
        let mut w = Window::new();
        w.editing();
        w.types("mine ");
        w.click("Accept my version");
        w.sent();
        let mine = "one\nmine 2\nthree\n";
        let why = "The text it replaces isn't in the file.";
        w.says(Event::Proposal { thread: w.ask.thread, item: w.ask.id, stale: true, body: ProposalBody::None { why: why.into() } });
        assert!(w.shows(mine) && w.shows(why), "to be read and copied");
        w.click("Accept my version");
        w.key(Key::Enter, Mods::CTRL);
        assert_eq!(w.sent(), [], "it can't land");
        w.click("Back to the diff");
        w.click("Edit");
        assert!(w.shows(mine), "found again");
        // Claude's is there to be let go to it, which will say what is wrong; and so is rejecting.
        w.click("Claude's version");
        w.click("Accept");
        assert_eq!(w.sent(), [w.answer(EditAnswer::Accept)]);
    }

    #[test]
    fn a_card_opened_again_leaves_the_keyboard_alone() {
        for reject in [false, true] {
            let mut w = Window::new();
            if reject { w.click("Reject") } else { w.editing() }
            w.types("mine ");
            w.open(1);
            w.open(0);
            w.types("for the agent");
            w.win.shown.drafts.with_untracked(|drafts| {
                let draft = drafts.values().next().unwrap();
                let kept = if reject { &draft.why } else { draft.typed.as_ref().unwrap() };
                assert!(kept.contains("mine") && !kept.contains("for the agent"), "{kept:?}");
            });
        }
    }

    #[test]
    fn why_it_is_rejected_outlives_another_thread() {
        let mut w = Window::new();
        w.click("Reject");
        w.types("use a constant");
        w.open(1);
        w.open(0);
        assert!(w.shows("use a constant"));
        w.click("Reject");
        assert_eq!(w.sent(), [w.answer(EditAnswer::Reject { why: "use a constant".into() })]);
    }

    #[test]
    fn what_cant_be_shown_says_why() {
        let mut w = Window::new();
        w.click("Edit");
        w.sent();
        w.says(Event::Proposal { thread: w.ask.thread, item: w.ask.id, stale: false, body: ProposalBody::None { why: "The file isn't UTF-8 text.".into() } });
        assert!(w.shows("The file isn't UTF-8 text.") && !w.shows("Edit") && w.shows("Accept"));
    }

    #[test]
    fn keys_typed_in_the_card_stay_in_it() {
        let mut w = Window::new();
        w.editing();
        w.types("abc");
        w.key(Key::Enter, Mods::NONE);
        assert!(w.composer_is_empty());
        w.key(Key::Escape, Mods::NONE);
        assert!(w.shows("Edit"), "back to the diff");
        assert_eq!(w.sent(), [], "neither sent nor stopped");
        w.click("Edit");
        w.key(Key::Enter, Mods::CTRL);
        assert_eq!(w.sent(), [w.answer(EditAnswer::Text { text: "one\nabc\n2\nthree\n".into(), before: BEFORE.into() })]);
    }

    #[test]
    fn rejecting_asks_why_and_takes_no_answer_too() {
        let mut w = Window::new();
        w.click("Reject");
        assert_eq!(w.sent(), [], "asked first");
        w.types("use a constant");
        w.key(Key::Enter, Mods::NONE);
        assert_eq!(w.sent(), [w.answer(EditAnswer::Reject { why: "use a constant".into() })]);
        assert!(w.composer_is_empty());
        let mut w = Window::new();
        w.click("Reject");
        w.key(Key::Escape, Mods::NONE);
        assert!(w.shows("Accept"));
        w.click("Reject");
        w.click("Reject");
        assert_eq!(w.sent(), [w.answer(EditAnswer::Reject { why: String::new() })]);
    }
}
