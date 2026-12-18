//! Writing to the open thread: the composer on its raised card, the model picker under the text,
//! the send button (a stop button while the agent works and nothing is typed), and above it what
//! the agent runs in the background. Enter sends, Shift+Enter breaks the line, `/` offers
//! commands. What was typed is kept per thread while Kapelle runs.

use std::cell::Cell;
use std::rc::Rc;

use kapelle_core::model::{Id, ModelChoice, PermissionMode, ProviderInfo};
use zax::reactive::{effect, signal, untrack};
use zax::style::StyleRun;
use zax::{AnyView, Color, Icon, Key, MenuItem, Mods, Suggestions, Theme, View, ViewExt, button, column, icon, item, radius, rich, row, space, span, spinner, suggestion, switch, text, text_area};

use super::parts::when;
use super::state::Shared;

pub fn composer(win: Shared) -> impl View + use<> {
    let theme = super::theme_now();
    let thread = win.shown.thread;
    let draft = signal(String::new());
    let message = signal(String::new());

    // Each thread keeps what was typed for it.
    {
        let win = win.clone();
        let last: Rc<Cell<Option<Id>>> = Rc::default();
        effect(move || {
            let now = thread.with(|shown| shown.id);
            untrack(|| {
                if last.get() == now {
                    return;
                }
                if let Some(old) = last.get() {
                    win.keep_draft(old, draft.get_untracked());
                }
                draft.set(now.map(|id| win.draft(id)).unwrap_or_default());
                message.set(String::new());
                last.set(now);
            });
        });
    }
    // A message that wasn't taken comes back.
    {
        let refill = win.shown.refill;
        effect(move || {
            let (n, text, said) = refill.get();
            if n == 0 {
                return;
            }
            untrack(|| {
                if !text.is_empty() {
                    draft.set(text);
                }
                message.set(said);
            });
        });
    }

    let send = {
        let win = win.clone();
        Rc::new(move || {
            let text = draft.get_untracked();
            if text.trim().is_empty() {
                return;
            }
            match win.send_message(text.clone()) {
                Ok(()) => {
                    draft.set(String::new());
                    message.set(String::new());
                    if let Some(thread) = win.open() {
                        win.keep_draft(thread, String::new());
                    }
                }
                Err(said) => message.set(said),
            }
        })
    };

    let placeholder = {
        let win = win.clone();
        move || {
            let picked = win.shown.picked.get();
            let providers = win.shown.providers.get();
            let name = picked.and_then(|(model, _)| providers.iter().find(|p| p.id == model.provider).map(|p| p.name.clone())).unwrap_or_else(|| "the agent".into());
            format!("Message {name}… (/ for commands)")
        }
    };
    let suggest = {
        let commands = win.shown.commands;
        move |text: &str, caret: usize| slash(commands.with_untracked(|commands| commands.iter().map(|c| (c.name.clone(), c.description.clone())).collect()), text, caret)
    };
    let enter = send.clone();
    let field = text_area()
        .value(draft)
        .placeholder(placeholder)
        .max_lines(12)
        .styling(styling)
        .suggest(suggest)
        .on_key(move |ev| {
            if ev.key == Key::Enter && ev.mods == Mods::NONE {
                enter();
                return true;
            }
            false
        })
        .min_width(0.0);

    let working = move || thread.with(|shown| shown.state == "working");
    let send_button = {
        let win = win.clone();
        let send = send.clone();
        let theme = theme.clone();
        let stop = move || working() && draft.with(|text| text.trim().is_empty());
        let hovered = signal(false);
        let (accent, on_accent, faint) = (theme.accent, theme.on_accent, theme.text_faint);
        let empty = move || draft.with(|text| text.trim().is_empty());
        let glyph = switch(stop, move |stop| icon(if stop { Icon::Square } else { Icon::ArrowUp }).size(16.0).color(on_accent));
        column((glyph,))
            .size(32.0, 32.0)
            .radius(radius::FULL)
            .align_center()
            .justify_center()
            .background(move || if !stop() && empty() { faint } else { brighten(accent, hovered.get()) })
            .hovered(hovered)
            .cursor(zax::CursorShape::Pointer)
            .on_click(move || if stop() { win.stop() } else { send() })
            .tooltip(move || if stop() { "Stop (the agent's turn ends)".to_string() } else { "Send (Enter)".to_string() })
    };
    let bar = row((picker(win.clone(), &theme), column(()).grow(1.0), send_button)).gap(space::XS).align_center();
    let card = column((field, bar)).gap(space::XS).padding(space::S).background(theme.raised).radius(radius::LARGE).shadow(theme.shadow_rest).border(1.0, theme.border);

    let read_only = move || thread.with(|shown| shown.read_only.clone());
    let body = switch(move || (thread.with(|shown| shown.id.is_some()), read_only()), move |(open, reason)| {
        if !open {
            return AnyView::new(column(()));
        }
        if !reason.is_empty() {
            return AnyView::new(column((text(reason).dim(),)).padding(space::M).background(super::theme_now().sunken).radius(radius::MEDIUM));
        }
        AnyView::new(column(()))
    });
    let negative = theme.negative;
    let small = theme.type_scale.small.size;
    let said = when(move || !message.get().is_empty(), move || column((text(move || message.get()).color(negative).size(small),)).padding_xy(space::XS, space::XS));
    let shows_card = move || thread.with(|shown| shown.id.is_some() && shown.read_only.is_empty());
    column((super::machines::jobs_strip(win.clone()), background(win.clone(), &theme), said, body, column((card,)).visible(shows_card)))
        .padding_xy(space::XL, space::M)
        .max_width(1100.0 + 2.0 * space::XL)
}

/// The accent, lighter under the pointer.
fn brighten(colour: Color, on: bool) -> Color {
    if !on {
        return colour;
    }
    let [r, g, b, a] = colour;
    [r + (1.0 - r) * 0.12, g + (1.0 - g) * 0.12, b + (1.0 - b) * 0.12, a]
}

/// The composer's Markdown, styled as it is typed (`kapelle_core::composer_style`).
fn styling(text: &str) -> Vec<StyleRun> {
    kapelle_core::composer_style::runs(text).into_iter().map(|run| StyleRun { range: run.start as usize..run.end as usize, flags: run.flags }).collect()
}

/// The commands Kapelle carries out itself, beside the agent's.
const OWN: [(&str, &str); 4] = [("model", "pick another model"), ("effort", "set the model's effort"), ("clear", "start a new thread in this project"), ("rename", "rename this thread")];

/// While the caret is in a first word that starts with `/`, the commands that begin with what
/// follows it.
fn slash(commands: Vec<(String, String)>, text: &str, caret: usize) -> Option<Suggestions> {
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    if !text.starts_with('/') || caret < 1 || caret > end {
        return None;
    }
    let query = text[1..end].to_lowercase();
    let own = OWN.iter().map(|(name, said)| (name.to_string(), said.to_string()));
    let mut items: Vec<(String, String)> = own.chain(commands).filter(|(name, _)| name.to_lowercase().starts_with(&query)).collect();
    items.dedup_by(|a, b| a.0 == b.0);
    let items = items.into_iter().map(|(name, said)| suggestion(format!("/{name}")).detail(said).insert(format!("/{name} "))).collect();
    Some(Suggestions { range: 0..end, items })
}

/// What the agent runs in the background: a line each.
fn background(win: Shared, theme: &Theme) -> impl View + use<> {
    let tasks = win.shown.background;
    let theme = theme.clone();
    switch(move || tasks.get(), move |tasks| {
        let lines: Vec<AnyView> = tasks
            .iter()
            .map(|task| {
                let waiting = task.state == "needs the user";
                let mark: AnyView = if waiting { AnyView::new(zax::state_mark(zax::Status::NeedsYou)) } else { AnyView::new(spinner()) };
                let said = if task.last_tool.is_empty() { task.description.clone() } else { format!("{} · {}", task.description, task.last_tool) };
                let win = win.clone();
                let (kind, id, item) = (task.kind.clone(), task.id.clone(), task.item);
                AnyView::new(
                    row((mark, rich(vec![span(task.agent.clone()).weight(600), span(format!("  {said}"))]).size(theme.type_scale.small).elide().grow(1.0).min_width(0.0)))
                        .gap(space::S)
                        .align_center()
                        .padding_xy(space::S, space::XS)
                        .cursor(zax::CursorShape::Pointer)
                        .on_click(move || match (kind.as_str(), item) {
                            ("subagent", Some(item)) => win.open_subagent(&item.to_string()),
                            ("task", _) => {
                                if let Some(task) = crate::ui::id(&id) {
                                    win.pick_thread(task);
                                }
                            }
                            _ => {}
                        }),
                )
            })
            .collect();
        if tasks.is_empty() {
            return AnyView::new(column(()));
        }
        AnyView::new(column((column(lines).gap(2.0).background(theme.sunken).radius(radius::MEDIUM),)).padding_xy(0.0, space::XS))
    })
}

/// The model picker: the agent and its model, each of the model's options, and how much it may
/// do without asking, each a button opening a menu.
fn picker(win: Shared, theme: &Theme) -> impl View + use<> {
    let picked = win.shown.picked;
    let providers = win.shown.providers;
    let theme = theme.clone();
    let shape = move || {
        let choice = picked.get();
        let providers = providers.get();
        (choice, providers)
    };
    switch(shape, move |(choice, providers)| {
        let Some((choice, mode)) = choice else { return AnyView::new(column(())) };
        let mut parts: Vec<AnyView> = Vec::new();
        let provider = providers.iter().find(|p| p.id == choice.provider).cloned();
        let model = provider.as_ref().and_then(|p| p.models.iter().find(|m| m.id == choice.model).cloned());
        let label = match (&provider, &model) {
            (Some(p), Some(m)) => format!("{} · {}", p.name, m.name),
            (Some(p), None) => format!("{} · {}", p.name, choice.model),
            _ => choice.model.clone(),
        };
        let model_items = {
            let win = win.clone();
            let (choice, providers) = (choice.clone(), providers.clone());
            move || model_menu(&win, &providers, &choice, mode)
        };
        parts.push(AnyView::new(menu_button(&theme, label, model_items)));
        if let Some(model) = &model {
            for option in &model.options {
                let now = choice.options.get(&option.id).cloned().or_else(|| option.default.clone()).unwrap_or_default();
                let win = win.clone();
                let (choice, option) = (choice.clone(), option.clone());
                let label = format!("{} {}", option.name, now);
                parts.push(AnyView::new(menu_button(&theme, label, move || {
                    option
                        .values
                        .iter()
                        .map(|value| {
                            let win = win.clone();
                            let mut next = choice.clone();
                            next.options.insert(option.id.clone(), value.clone());
                            item(value.clone()).checked(*value == now).on_select(move || win.pick(next.clone(), mode))
                        })
                        .collect()
                })));
            }
        }
        let modes = provider.as_ref().map(|p| p.permission_modes.clone()).unwrap_or_default();
        if !modes.is_empty() {
            let win = win.clone();
            let choice = choice.clone();
            parts.push(AnyView::new(menu_button(&theme, mode_name(mode).to_string(), move || {
                modes
                    .iter()
                    .map(|&each| {
                        let win = win.clone();
                        let choice = choice.clone();
                        item(mode_name(each)).icon(Icon::Shield).checked(each == mode).on_select(move || win.pick(choice.clone(), each))
                    })
                    .collect()
            })));
        }
        AnyView::new(row(parts).gap(space::XS).align_center())
    })
}

/// The menu of every agent's models, the one picked checked.
fn model_menu(win: &Shared, providers: &[ProviderInfo], choice: &ModelChoice, mode: PermissionMode) -> Vec<MenuItem> {
    let mut items = Vec::new();
    for provider in providers {
        if !items.is_empty() {
            items.push(MenuItem::separator());
        }
        if !provider.available {
            items.push(item(format!("{} — {}", provider.name, provider.problem)).enabled(false));
            continue;
        }
        items.push(item(provider.name.clone()).enabled(false));
        for model in &provider.models {
            let win = win.clone();
            let options = model
                .options
                .iter()
                .filter_map(|option| {
                    let now = choice.options.get(&option.id).filter(|value| option.values.contains(value));
                    now.or(option.default.as_ref()).or(option.values.first()).map(|value| (option.id.clone(), value.clone()))
                })
                .collect();
            let next = ModelChoice { provider: provider.id.clone(), model: model.id.clone(), options };
            let mode = if provider.permission_modes.contains(&mode) { mode } else { provider.permission_modes.first().copied().unwrap_or(mode) };
            let checked = provider.id == choice.provider && model.id == choice.model;
            items.push(item(model.name.clone()).checked(checked).on_select(move || win.pick(next.clone(), mode)));
        }
    }
    items
}

fn mode_name(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::FullAccess => "Full access",
        PermissionMode::AcceptEdits => "Accept edits",
        PermissionMode::Ask => "Ask",
    }
}

/// A quiet button that opens a menu of what `items` makes.
fn menu_button<I: Fn() -> Vec<MenuItem> + 'static>(theme: &Theme, label: String, items: I) -> impl View + use<I> {
    let open = signal(false);
    let _ = theme;
    button(label).small().ghost().icon_end(Icon::ChevronDown).on_click(move || open.set(true)).menu(open, items)
}
