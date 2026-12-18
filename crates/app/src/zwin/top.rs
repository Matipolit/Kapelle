//! The bar over the chat (the thread's title, where it runs, the way back from a subagent to the
//! thread it is a subagent of, and whose it is), the lines that say what is wrong, and the usage
//! meter.

use zax::{Icon, Status, Tone, View, ViewExt, banner, button, column, icon_button, rich, row, space, span, state_mark, text};

use super::parts::when;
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
    let title = rich(move || vec![span(thread.with(|shown| shown.title.clone())).weight(600)]).size(theme.type_scale.title).elide();
    let under = text(move || {
        thread.with(|shown| {
            let mut parts = Vec::new();
            if !shown.subagent_of.is_empty() {
                parts.push(if shown.subagent_agent.is_empty() { "Subagent".to_string() } else { format!("Subagent · {}", shown.subagent_agent) });
            }
            if !shown.machine.is_empty() {
                parts.push(if shown.machine_away { format!("On {}, away", shown.machine) } else { format!("On {}", shown.machine) });
            }
            parts.join(" · ")
        })
    })
    .dim()
    .size(theme.type_scale.small.size)
    .elide();
    let status = move || thread.with(|shown| if shown.needs_user { Status::NeedsYou } else if shown.state == "working" { Status::Running } else { Status::Done });
    let mark = when(move || thread.with(|shown| shown.needs_user || shown.state == "working"), move || state_mark(status));
    let sidebar_button = {
        let win = win.clone();
        when(move || hidden.get(), move || {
            let win = win.clone();
            icon_button(Icon::PanelLeft).small().on_click(move || win.set_sidebar_hidden(false)).tooltip("Show the sidebar (Ctrl+B)")
        })
    };
    let bar = row((sidebar_button, back, column((title, under)).grow(1.0).min_width(0.0), mark))
        .gap(space::S)
        .align_center()
        .padding_xy(space::L, space::S)
        .visible(move || thread.with(|shown| shown.id.is_some()) || hidden.get());
    column((bar, banners(win)))
}

/// What is wrong: Kapelle's problem (put away by the user), and how the service is.
fn banners(win: Shared) -> impl View + use<> {
    let problem = win.shown.problem;
    let service = win.shown.service;
    column((
        banner(move || problem.get()).tone(Tone::Negative).action("Dismiss", move || problem.set(String::new())).shown(move || !problem.get().is_empty()),
        banner(move || service.get()).tone(Tone::Warning).shown(move || !service.get().is_empty()),
    ))
    .gap(space::XS)
    .padding_xy(space::L, 0.0)
}

/// How much of each plan's limits is used: the fullest of each agent's, with every limit in its
/// tooltip.
pub fn usage_meter(win: Shared) -> impl View + use<> {
    let theme = super::theme_now();
    let usage = win.shown.usage;
    let said = move || {
        usage.with(|usage| {
            let Some(usage) = usage else { return String::new() };
            [("Claude", &usage.limits), ("Codex", &usage.codex), ("Antigravity", &usage.antigravity)]
                .into_iter()
                .filter_map(|(name, limits)| limits.iter().map(|limit| limit.percent).fold(None, |most: Option<f64>, p| Some(most.map_or(p, |m| m.max(p)))).map(|most| format!("{name} {most:.0}%")))
                .collect::<Vec<_>>()
                .join(" · ")
        })
    };
    let detail = move || {
        usage.with(|usage| {
            let Some(usage) = usage else { return String::new() };
            let mut lines = Vec::new();
            for (name, limits) in [("Claude", &usage.limits), ("Codex", &usage.codex), ("Antigravity", &usage.antigravity)] {
                for limit in limits {
                    let resets = limit.resets_at.map(|at| format!(", resets {}", super::chat::clock_time(at * 1000))).unwrap_or_default();
                    lines.push(format!("{name} {}: {:.0}%{resets}", limit.label, limit.percent));
                }
            }
            if let Some(error) = &usage.error {
                lines.push(format!("Couldn't read the limits: {error}"));
            }
            lines.join("\n")
        })
    };
    text(said).dim().size(theme.type_scale.caption.size).tooltip(detail)
}
