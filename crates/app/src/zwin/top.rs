//! The bar over the chat (the thread's title, where it runs, the way back from a subagent to the
//! thread it is a subagent of, and whose it is), the lines that say what is wrong, and the usage
//! meter.

use kapelle_core::protocol::Command;
use zax::reactive::signal;
use zax::{AnyView, Icon, Status, Tone, View, ViewExt, banner, button, column, icon_button, rich, row, space, span, state_mark, text};

use super::parts::{CHAT_INSET, HEADER_HEIGHT, rename_field, typo, when};
use super::state::Shared;

pub fn top(win: Shared) -> impl View + use<> {
    let theme = super::theme_now();
    let thread = win.shown.thread;
    let hidden = win.shown.sidebar_hidden;
    let back = {
        let win = win.clone();
        // Built again for another thread's title.
        zax::switch(move || thread.with(|shown| shown.subagent_of.clone()), move |of| {
            if of.is_empty() {
                return super::parts::nothing();
            }
            let win = win.clone();
            let short: String = if of.chars().count() > 32 { format!("{}…", of.chars().take(31).collect::<String>()) } else { of.clone() };
            zax::AnyView::new(button(short).small().ghost().icon(Icon::CornerDownLeft).on_click(move || win.go_back()).tooltip(format!("Back to {of} (Esc)")))
        })
    };
    // Clicked, the title is a field to rename the thread; an agent's own subagent's title is its
    // call's, and a thread not sent to yet has none to rename.
    let renaming = signal(false);
    let renamable = move || thread.with(|shown| !shown.is_new && shown.id.is_some() && (shown.subagent_of.is_empty() || shown.is_task));
    let title = {
        let win = win.clone();
        zax::switch(move || renaming.get(), move |editing| {
            if editing {
                let win = win.clone();
                let start = thread.with_untracked(|shown| shown.title.clone());
                return AnyView::new(rename_field(start, move |title| {
                    renaming.set(false);
                    if let (Some(title), Some(thread)) = (title.filter(|title| !title.trim().is_empty()), thread.with_untracked(|shown| shown.id)) {
                        win.send(Command::RenameThread { thread, title });
                    }
                }));
            }
            AnyView::new(
                rich(move || vec![span(thread.with(|shown| shown.title.clone())).weight(600)])
                    .size(typo::TITLE)
                    .elide()
                    .cursor(zax::CursorShape::Text)
                    .on_click(move || {
                        if renamable() {
                            renaming.set(true);
                        }
                    }),
            )
        })
    };
    let about = move || {
        thread.with(|shown| {
            let mut parts = Vec::new();
            if !shown.subagent_of.is_empty() {
                parts.push(if shown.subagent_agent.is_empty() { "Subagent".to_string() } else { format!("Subagent · {}", shown.subagent_agent) });
            }
            if !shown.runs_at.is_empty() {
                parts.push(shown.runs_at.clone());
            }
            parts.join(" · ")
        })
    };
    // An empty line would push the title up; the field to rename in needs the bar's whole height.
    let under = when(move || !renaming.get() && !about().is_empty(), move || text(about).dim().size(typo::META.size).elide());
    let status = move || thread.with(|shown| if shown.needs_user { Status::NeedsYou } else if shown.state == "working" { Status::Running } else { Status::Done });
    let warning = theme.warning;
    let [wr, wg, wb, _] = warning;
    let small_r = theme.radii.small;
    let mark = when(move || thread.with(|shown| shown.needs_user || shown.state == "working"), move || {
        zax::switch(move || thread.with(|shown| shown.needs_user), move |needs_user| {
            if needs_user {
                AnyView::new(
                    row((
                        column(()).size(6.0, 6.0).radius(zax::radius::FULL).background(warning),
                        rich(vec![span("WAITING").weight(600)]).size(typo::OVERLINE).color(warning),
                    ))
                    .gap(space::XS)
                    .align_center()
                    .padding_xy(space::S, space::XS)
                    .radius(small_r)
                    .background([wr, wg, wb, 0.12])
                    .border(1.0, [wr, wg, wb, 0.42]),
                )
            } else {
                AnyView::new(state_mark(status))
            }
        })
    });
    // Settle a thread that is done with; un-settle one that is settled. Stop where the composer,
    // which has it beside Send, isn't there: a thread that is read, not written to.
    let actions = {
        let win = win.clone();
        zax::switch(move || thread.with(|shown| (shown.id, shown.state.clone(), !shown.read_only.is_empty())), move |(id, state, read_only)| {
            let Some(id) = id else { return super::parts::nothing() };
            let win = win.clone();
            match state.as_str() {
                "active" => AnyView::new(button("Settle").small().ghost().icon(Icon::Check).on_click(move || win.send(Command::Settle { thread: id })).tooltip("Put it away under its project's settled threads")),
                "settled" => AnyView::new(button("Un-settle").small().ghost().icon(Icon::CornerDownLeft).on_click(move || win.send(Command::Unsettle { thread: id }))),
                "working" if read_only => AnyView::new(button("Stop").small().ghost().icon(Icon::Square).on_click(move || win.stop())),
                _ => super::parts::nothing(),
            }
        })
    };
    // Always there; with the sidebar hidden, a badge says how many chats wait for you.
    let sidebar_button = {
        let win = win.clone();
        let counts = win.shown.counts;
        let (badge_bg, on_badge) = (theme.warning, theme.canvas);
        let badge = when(move || hidden.get() && counts.get().1 > 0, move || {
            column((text(move || counts.get().1.to_string()).size(10.0).color(on_badge),)).padding_xy(4.0, 0.0).height(14.0).radius(7.0).align_center().justify_center().background(badge_bg).layout(|s| {
                use zax::taffy::{LengthPercentageAuto as L, Position};
                s.position = Position::Absolute;
                s.inset = zax::taffy::Rect { left: L::auto(), right: L::length(-4.0), top: L::length(-4.0), bottom: L::auto() };
            })
        });
        column((
            icon_button(Icon::PanelLeft).small().on_click(move || win.set_sidebar_hidden(!hidden.get_untracked())).tooltip(move || if hidden.get() { "Show the sidebar (F9)".to_string() } else { "Hide the sidebar (F9)".to_string() }),
            badge,
        ))
    };
    let bar = row((sidebar_button, back, column((title, under)).grow(1.0).min_width(0.0), mark, actions))
        .gap(space::S)
        .align_center()
        .height(HEADER_HEIGHT)
        .padding_xy(space::M, 0.0);
    column((bar, zax::separator(), banners(win)))
}

/// What is wrong: Kapelle's problem (put away by the user), and how the service is.
fn banners(win: Shared) -> impl View + use<> {
    let problem = win.shown.problem;
    let service = win.shown.service;
    let (note, remote) = (win.shown.service_note, win.shown.remote_state);
    let seen = win.clone();
    column((
        banner(move || problem.get()).tone(Tone::Negative).action("Dismiss", move || problem.set(String::new())).shown(move || !problem.get().is_empty()),
        // Once, in a window onto the service running without one; put away for good.
        banner("Kapelle keeps running here without its window.").tone(Tone::Accent).action("Close", move || seen.service_note_seen()).shown(move || note.get()),
        // A window onto the service that lost it, or that it restarts.
        banner(move || service.get()).tone(Tone::Warning).shown(move || !service.get().is_empty()),
        // A window on another Kapelle that can't reach it.
        banner(move || remote.get()).tone(Tone::Warning).shown(move || !remote.get().is_empty()),
    ))
    .gap(space::XS)
    .padding_xy(CHAT_INSET, 0.0)
}
