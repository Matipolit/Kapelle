//! Importing T3 Code's chats: the list of them, each picked or not, and how the import went.
//!
//! The chats are grouped by T3 project, the group with the newest chat first. Nothing is picked
//! when it opens; chats imported before are greyed and can't be picked. The import runs in the
//! service, a chat at a time; the page says how far it is and, at the end, how it went.

use std::collections::BTreeSet;

use kapelle_core::protocol::Command;
use kapelle_core::t3::ChatInfo;
use zax::reactive::signal;
use zax::{AnyView, Color, Icon, Signal, Theme, View, ViewExt, button, column, icon, rich, row, scroll, space, separator, span, spinner, switch, text, text_input};

use super::parts::{Pad, end, nothing, page_head, tinted, when};
use super::state::{Page, Shared, T3Shown};

pub fn page(win: Shared) -> impl View + use<> {
    let theme = super::theme_now();
    let t3 = win.shown.t3;
    // Asked each time it opens: what was imported since shows so. The last import's result and
    // problem go, and the list says it is loading until the service answers.
    t3.update(|t3| {
        t3.done.clear();
        t3.problem.clear();
        t3.listed = false;
    });
    win.send(Command::ListT3Chats);
    // Esc and the way back are held while an import runs; else back to Settings, where it was
    // opened from.
    {
        let leaver = win.clone();
        *win.page_back.borrow_mut() = Some(std::rc::Rc::new(move || {
            if t3.with_untracked(|t3| t3.importing) {
                return true;
            }
            leaver.show_page(back_to(&leaver));
            true
        }));
    }
    // The chats picked, by id; the groups folded, by title.
    let picked = signal(BTreeSet::<String>::new());
    let folded = signal(BTreeSet::<String>::new());
    let filter = signal(String::new());
    let importing = move || t3.with(|t3| t3.importing);
    let shown = move || t3.with(|t3| filter.with(|filter| matching(&t3.chats, filter)));

    let tools = when(move || t3.with(|t3| t3.problem.is_empty()), move || {
        row((
            text_input().value(filter).placeholder("Filter chats…").max_width(320.0).grow(1.0).min_width(0.0),
            column(()).grow(1.0),
            button("Select all").small().ghost().enabled(move || !importing() && shown().iter().any(|chat| !chat.imported)).on_click(move || tick(picked, &shown(), true)),
            button("Select none").small().ghost().enabled(move || !importing() && picked.with(|picked| !picked.is_empty())).on_click(move || tick(picked, &shown(), false)),
        ))
        .gap(space::S)
        .align_center()
        .padding_xy(space::L, space::S)
    });

    let list = {
        let theme = theme.clone();
        let key = move || (t3.with(|t3| (t3.problem.clone(), t3.listed)), shown(), folded.get(), filter.with(|filter| !filter.trim().is_empty()));
        switch(key, move |((problem, _), chats, folded_now, filtering)| {
            if !problem.is_empty() {
                return says(&theme, "T3 Code's chats can't be read", problem);
            }
            if !t3.with_untracked(|t3| t3.listed) {
                return AnyView::new(column((spinner(), text("Loading T3 Code's chats…").dim())).gap(space::M).align_center().justify_center().padding(space::XXL).grow(1.0));
            }
            if chats.is_empty() {
                return says(&theme, if filtering { "No chats match" } else { "T3 Code has no chats" }, String::new());
            }
            let mut views = Vec::new();
            for group in groups(chats) {
                let open = filtering || !folded_now.contains(&group.title);
                let chats = if open { group.chats.clone() } else { Vec::new() };
                views.push(AnyView::new(group_row(&theme, group, open, picked, folded, t3)));
                for chat in chats {
                    views.push(AnyView::new(chat_row(&theme, chat, picked, t3)));
                }
            }
            AnyView::new(column(views).gap(2.0).padding_xy(space::S, space::S))
        })
    };

    column((page_head(win.clone(), || "Import from T3 Code".to_string()), tools, scroll(list).grow(1.0), footer(win, &theme, picked)))
        .grow(1.0)
        .min_width(0.0)
}

/// The chats whose title or project's title has each word of `filter` in it.
fn matching(chats: &[ChatInfo], filter: &str) -> Vec<ChatInfo> {
    let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
    chats
        .iter()
        .filter(|chat| {
            let text = format!("{} {}", chat.title, chat.project_title).to_lowercase();
            words.iter().all(|word| text.contains(word))
        })
        .cloned()
        .collect()
}

/// A T3 project's chats, in the list's order.
#[derive(Clone)]
struct Group {
    title: String,
    /// Where its chats go: the project's folder, or `→ Scratch`.
    goes: String,
    chats: Vec<ChatInfo>,
}

/// The chats by T3 project, the one with the newest chat first (the chats come newest first).
fn groups(chats: Vec<ChatInfo>) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for chat in chats {
        match groups.iter_mut().find(|group| group.title == chat.project_title) {
            Some(group) => group.chats.push(chat),
            None => {
                let goes = if chat.scratch { "→ Scratch".to_string() } else { chat.project_root.to_string_lossy().into_owned() };
                groups.push(Group { title: chat.project_title.clone(), goes, chats: vec![chat] });
            }
        }
    }
    groups
}

/// Picks or unpicks each of `chats` that can be imported.
fn tick(picked: Signal<BTreeSet<String>>, chats: &[ChatInfo], on: bool) {
    picked.update(|picked| {
        for chat in chats.iter().filter(|chat| !chat.imported) {
            if on {
                picked.insert(chat.id.clone());
            } else {
                picked.remove(&chat.id);
            }
        }
    });
}

/// A T3 project: folds and unfolds; its box picks all its chats that can be imported, and shows
/// mixed when some are.
fn group_row(theme: &Theme, group: Group, open: bool, picked: Signal<BTreeSet<String>>, folded: Signal<BTreeSet<String>>, t3: Signal<T3Shown>) -> impl View + use<> {
    let importing = move || t3.with(|t3| t3.importing);
    let choosable: Vec<String> = group.chats.iter().filter(|chat| !chat.imported).map(|chat| chat.id.clone()).collect();
    let total = choosable.len();
    let here = {
        let choosable = choosable.clone();
        move || picked.with(|picked| choosable.iter().filter(|id| picked.contains(*id)).count())
    };
    let state = {
        let here = here.clone();
        move || match here() {
            0 => Tick::Off,
            n if n == total => Tick::On,
            _ => Tick::Mixed,
        }
    };
    let chats = group.chats.clone();
    let check = check_box(theme, state, move || !importing() && total > 0)
        .on_click(move || {
            if !importing() && total > 0 {
                let on = here_count(picked, &chats) < total;
                tick(picked, &chats, on);
            }
        })
        .tooltip("Pick this project's chats, or none of them");
    let chevron = icon(Icon::ChevronRight).size(12.0).color(theme.text_faint).rotation(if open { 90.0f32 } else { 0.0f32 });
    let title = group.title.clone();
    let count = {
        let here = here.clone();
        text(move || format!("{}/{total}", here())).dim().size(theme.type_scale.small.size)
    };
    let inner = row((
        chevron,
        check,
        rich(vec![span(group.title).weight(600)]).elide().max_width(320.0).min_width(0.0),
        text(group.goes).dim().size(theme.type_scale.small.size).elide().grow(1.0).min_width(0.0),
        count,
    ))
    .gap(space::S)
    .align_center()
    .padding_xy(space::S, space::XS)
    .cursor(zax::CursorShape::Pointer)
    .on_click(move || {
        folded.update(|folded| {
            if !folded.remove(&title) {
                folded.insert(title.clone());
            }
        })
    });
    tinted(theme, inner, || false, signal(false))
}

/// How many of `chats` are picked.
fn here_count(picked: Signal<BTreeSet<String>>, chats: &[ChatInfo]) -> usize {
    picked.with_untracked(|picked| chats.iter().filter(|chat| !chat.imported && picked.contains(&chat.id)).count())
}

/// A chat: picked or not; greyed when imported before.
fn chat_row(theme: &Theme, chat: ChatInfo, picked: Signal<BTreeSet<String>>, t3: Signal<T3Shown>) -> impl View + use<> {
    let importing = move || t3.with(|t3| t3.importing);
    let imported = chat.imported;
    let id = chat.id.clone();
    let is_picked = move || !imported && picked.with(|picked| picked.contains(&id));
    let state = {
        let is_picked = is_picked.clone();
        move || if is_picked() { Tick::On } else { Tick::Off }
    };
    let small = theme.type_scale.small.size;
    let provider = if chat.provider == "codex" { "Codex · read only for now" } else { "Claude" };
    let items = if chat.items == 1 { "1 item".to_string() } else { format!("{} items", chat.items) };
    let inner = row((
        check_box(theme, state, move || !imported && !importing()),
        text(chat.title.clone()).elide().grow(1.0).min_width(0.0),
        if imported { AnyView::new(rich(vec![span("imported").italic()]).size(theme.type_scale.small).color(theme.text_faint)) } else { nothing() },
        text(provider).dim().size(small),
        end(text(day(chat.last_activity_at)).dim().size(small), 80.0),
        end(text(items).dim().size(small), 64.0),
    ))
    .gap(space::S)
    .align_center()
    // Its box under its project's, past the arrow.
    .pad(space::S + 12.0 + space::S, space::S, space::XS, space::XS)
    .opacity(move || if imported || importing() { 0.5f32 } else { 1.0f32 })
    .on_click(move || {
        if !imported && !importing() {
            let on = !is_picked();
            tick(picked, std::slice::from_ref(&chat), on);
        }
    });
    tinted(theme, inner, || false, signal(false))
}

/// A chat's last activity: the day, and the year when it isn't this one.
fn day(ms: i64) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    let (at, now) = (super::chat::local(ms), super::chat::local(now));
    let month = MONTHS[at.tm_mon.rem_euclid(12) as usize];
    if at.tm_year == now.tm_year { format!("{} {month}", at.tm_mday) } else { format!("{} {month} {}", at.tm_mday, at.tm_year + 1900) }
}

/// A box's state.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Tick {
    Off,
    On,
    Mixed,
}

/// A box ticked, unticked or mixed, as `state` says; dimmed while not `enabled`.
pub(super) fn check_box<S: Fn() -> Tick + Clone + 'static, E: Fn() -> bool + 'static>(theme: &Theme, state: S, enabled: E) -> impl View + use<S, E> {
    let (accent, on_accent, off, edge) = (theme.accent, theme.on_accent, theme.surface, theme.border_strong);
    let glyph = switch(state.clone(), move |tick| match tick {
        Tick::On => AnyView::new(icon(Icon::Check).size(12.0).color(on_accent)),
        Tick::Mixed => AnyView::new(column(()).size(8.0, 2.0).background(on_accent)),
        Tick::Off => nothing(),
    });
    let filled = move |state: &S, on: Color, otherwise: Color| if state() == Tick::Off { otherwise } else { on };
    let (fill, border) = (state.clone(), state);
    column((glyph,))
        .size(16.0, 16.0)
        .radius(4.0)
        .border(1.0, move || filled(&border, accent, edge))
        .background(move || filled(&fill, accent, off))
        .align_center()
        .justify_center()
        .opacity(move || if enabled() { 1.0f32 } else { 0.5f32 })
}

/// The foot: how the import went, how far it is, and Cancel and Import.
fn footer(win: Shared, theme: &Theme, picked: Signal<BTreeSet<String>>) -> impl View + use<> {
    let t3 = win.shown.t3;
    let importing = move || t3.with(|t3| t3.importing);
    // The ids picked, newest first, of chats there are to import.
    let ticked = move || t3.with(|t3| picked.with(|picked| t3.chats.iter().filter(|chat| !chat.imported && picked.contains(&chat.id)).map(|chat| chat.id.clone()).collect::<Vec<_>>()));
    let failures = move || t3.with(|t3| t3.done.split_once('\n').map_or_else(String::new, |(_, rest)| rest.to_string()));
    let done = {
        let win = win.clone();
        let theme = theme.clone();
        when(move || t3.with(|t3| !t3.done.is_empty()), move || {
            let win = win.clone();
            let failed = !failures().is_empty();
            let colour = if failed { theme.warning } else { theme.positive };
            let first = move || t3.with(|t3| t3.done.lines().next().unwrap_or_default().to_string());
            column((
                row((
                    icon(if failed { Icon::CircleAlert } else { Icon::CircleCheck }).size(16.0).color(colour),
                    text(first).grow(1.0).min_width(0.0),
                    button("OK").small().on_click(move || {
                        t3.update(|t3| t3.done.clear());
                        win.show_page(back_to(&win));
                    }),
                ))
                .gap(space::S)
                .align_center(),
                when(move || !failures().is_empty(), move || text(failures).dim()),
            ))
            .gap(space::S)
        })
    };
    let count = move || match ticked().len() {
        1 => "1 chat".to_string(),
        n => format!("{n} chats"),
    };
    let said = move || if importing() { t3.with(|t3| t3.progress.clone()) } else { count() };
    let cancel = win.clone();
    let start = win.clone();
    let foot = row((
        when(importing, spinner),
        column(()).grow(1.0),
        text(said).dim(),
        button("Cancel").enabled(move || !importing()).on_click(move || {
            if !importing() {
                cancel.show_page(back_to(&cancel));
            }
        }),
        button("Import").primary().enabled(move || !importing() && !ticked().is_empty()).on_click(move || {
            let chats = ticked();
            if chats.is_empty() || importing() {
                return;
            }
            let total = chats.len();
            t3.update(|t3| {
                t3.importing = true;
                t3.progress = format!("Importing 0 of {total}…");
                t3.done.clear();
            });
            start.send(Command::ImportT3Chats { chats, profile: start.shown_profile() });
        }),
    ))
    .gap(space::S)
    .align_center();
    let visible = move || t3.with(|t3| t3.problem.is_empty() || !t3.done.is_empty());
    column((separator(), column((done, foot)).gap(space::M).padding_xy(space::L, space::M))).background(theme.surface).visible(visible)
}

/// Something in place of the list: what's wrong, and why.
fn says(theme: &Theme, what: &str, why: String) -> AnyView {
    let what = what.to_string();
    AnyView::new(
        column((rich(vec![span(what).weight(600)]).size(theme.type_scale.title), text(why).dim().max_width(560.0)))
            .gap(space::S)
            .align_center()
            .padding(space::XXL),
    )
}

/// Where the page leads back to: Settings, where it is opened from, or the chat (opened from the
/// sidebar's empty list).
fn back_to(win: &Shared) -> Page {
    if win.came_from() == Page::Settings { Page::Settings } else { Page::Chat }
}
