//! The open thread: its rows (`kapelle_core::window::chat`), one view each, in a list that
//! follows its end while a reply streams in. A row of a message has a stripe down its left side,
//! the user's quiet, the agent's in the accent; a row of the agent's work sits on a sunken panel,
//! a step smaller and dimmer. One selection runs across the rows' texts.

use std::collections::BTreeMap;
use std::rc::Rc;

use kapelle_core::markdown::{FILE_SCHEME, code_link, link_target};
use kapelle_core::window::chat::{ChatRow, Panel, RowKind, Stripe};
use serde_json::Value;
use zax::reactive::signal;
use zax::{AnyView, Color, Icon, LineTint, PanelPart, Signal, Status, Theme, TypeSize, View, ViewExt, button, chip, code_block, column, for_rows, icon, markdown, rich, row, scroll, separator, space, span, spinner, state_mark, switch, text, text_input};

use super::parts::{tinted, when};
use super::state::Shared;

pub fn chat(win: Shared) -> impl View + use<> {
    let theme = super::theme_now();
    let rows = win.shown.chat;
    let list = {
        let win = win.clone();
        let theme = theme.clone();
        for_rows(rows, move |row| chat_row(win.clone(), &theme, row)).padding_xy(0.0, space::L)
    };
    let thread = win.shown.thread;
    let empty = when(move || rows.len() == 0, move || {
        column((text(move || {
            thread.with(|shown| match (shown.id, shown.is_new) {
                (None, _) => "Pick a thread, or start one with Ctrl+N.".to_string(),
                (Some(_), true) => "Write the first message below.".to_string(),
                _ => String::new(),
            })
        })
        .dim(),))
        .align_center()
        .padding(space::XXL)
    });
    let control = zax::ScrollControl::new();
    let near_end = control.near_end();
    let area = scroll(column((list, empty))).follow_end().control(control.clone()).selection_group().grow(1.0).min_width(0.0);
    // Back to the newest message, once the view is half a screen or more above it.
    let (raised, accent) = (theme.raised, theme.text);
    let newest = when(move || !near_end.get(), move || {
        let control = control.clone();
        let hovered = signal(false);
        let border = super::theme_now().border;
        column((icon(Icon::ChevronDown).size(18.0).color(accent),))
            .size(36.0, 36.0)
            .radius(zax::radius::FULL)
            .align_center()
            .justify_center()
            .background(move || if hovered.get() { super::composer_hover(raised) } else { raised })
            .border(1.0, border)
            .shadow(super::theme_now().shadow_float)
            .hovered(hovered)
            .cursor(zax::CursorShape::Pointer)
            .on_click(move || {
                control.to_end();
            })
            .tooltip("Go to the newest message")
    });
    let newest = row((newest,)).justify_center().layout(|s| {
        use zax::taffy::{LengthPercentageAuto as L, Position};
        s.position = Position::Absolute;
        s.inset = zax::taffy::Rect { left: L::length(0.0), right: L::length(0.0), top: L::auto(), bottom: L::length(space::L) };
    });
    column((area, newest)).grow(1.0)
}

/// The key a row's view is made again for: what changes its shape.
#[derive(Clone, Copy, PartialEq)]
struct Shape {
    kind: RowKind,
    stripe: Stripe,
    panel: Panel,
}

fn chat_row(win: Shared, theme: &Theme, chat: Signal<ChatRow>) -> impl View + use<> {
    let theme = theme.clone();
    let shape = move || chat.with(|row| Shape { kind: row.kind, stripe: row.stripe, panel: row.panel });
    switch(shape, move |shape| {
        let content = content(win.clone(), &theme, chat, shape);
        AnyView::new(frame(&theme, shape, content))
    })
}

/// A row's place: the room left and right, the stripe of its message, the panel of the work.
fn frame(theme: &Theme, shape: Shape, content: AnyView) -> impl View + use<> {
    let stripe: Color = match shape.stripe {
        Stripe::Agent => theme.accent,
        Stripe::User => {
            let [r, g, b, a] = theme.text_faint;
            [r, g, b, a * 0.6]
        }
        Stripe::None => [0.0; 4],
    };
    let part = match shape.panel {
        Panel::None => None,
        Panel::Top => Some(PanelPart::First),
        Panel::Middle => Some(PanelPart::Middle),
        Panel::Bottom => Some(PanelPart::Last),
        Panel::Only => Some(PanelPart::Only),
    };
    let vertical = match shape.kind {
        RowKind::Tool | RowKind::JobNote | RowKind::Thinking => 0.0,
        RowKind::Turn => space::M,
        _ => space::XS,
    };
    let inner: AnyView = match part {
        Some(part) => {
            let top = if matches!(part, PanelPart::First | PanelPart::Only) { space::S } else { 0.0 };
            let bottom = if matches!(part, PanelPart::Last | PanelPart::Only) { space::S } else { 0.0 };
            AnyView::new(column((column((content,)).pad(space::M, space::M, vertical, vertical),)).pad(0.0, 0.0, top, bottom).panel_part(part))
        }
        None => AnyView::new(column((content,)).pad(0.0, 0.0, vertical, vertical)),
    };
    let striped = column((inner,)).pad(3.0 + space::M, 0.0, 0.0, 0.0).stripe(stripe);
    column((striped,)).padding_xy(space::XL, 0.0)
}

/// Padding on each side, for any view.
trait Pad: ViewExt {
    fn pad(self, left: f32, right: f32, top: f32, bottom: f32) -> zax::Styled<Self> {
        let l = |v: f32| zax::taffy::LengthPercentage::length(v);
        self.layout(move |s| s.padding = zax::taffy::Rect { left: l(left), right: l(right), top: l(top), bottom: l(bottom) })
    }
}

impl<V: ViewExt> Pad for V {}

/// The chat's body size: the text-size setting's (points), or the theme's.
pub fn body_size(theme: &Theme, text_size: u32) -> TypeSize {
    if text_size > 0 { TypeSize { size: text_size as f32 * 4.0 / 3.0, line: (text_size as f32 * 4.0 / 3.0 * 1.5 / 4.0).round() * 4.0 } } else { theme.type_scale.body }
}

/// The type size of a row: a step smaller in a panel.
fn row_size(theme: &Theme, shape: Shape, text_size: u32) -> TypeSize {
    let body = body_size(theme, text_size);
    if shape.panel != Panel::None { TypeSize { size: (body.size * 0.9).round(), line: (body.line * 0.9 / 4.0).round() * 4.0 } } else { body }
}

fn content(win: Shared, theme: &Theme, chat: Signal<ChatRow>, shape: Shape) -> AnyView {
    let size = row_size(theme, shape, win.shown.text_size.get_untracked());
    let field = move |f: fn(&ChatRow) -> String| move || chat.with(f);
    match shape.kind {
        RowKind::Speaker => {
            let colour = if shape.stripe == Stripe::Agent { theme.accent } else { theme.text_dim };
            AnyView::new(rich(move || vec![span(chat.with(|row| row.text.clone())).weight(600)]).size(theme.type_scale.small).color(colour))
        }
        RowKind::Text => {
            let opener = win.clone();
            let streaming = when(move || chat.with(|row| row.streaming && row.source.is_empty()), spinner);
            let palette = Palette::of(theme);
            let md = markdown(field(|row| row.source.clone()))
                .size(size)
                .link_for_code(code_link)
                .highlight(move |code, lang| code_spans(&palette, code, lang))
                .on_link(move |target| open_link(&opener, target));
            if shape.panel != Panel::None { AnyView::new(column((md, streaming)).opacity(0.85)) } else { AnyView::new(column((md, streaming))) }
        }
        RowKind::Code => {
            let palette = Palette::of(theme);
            let spans = move || chat.with(|row| code_spans(&palette, &row.text, &row.lang));
            AnyView::new(code_block(field(|row| row.text.clone())).lang(field(|row| row.lang.clone())).spans(spans))
        }
        RowKind::Rule => AnyView::new(column((separator(),)).padding_xy(0.0, space::S)),
        RowKind::Thinking => {
            let toggler = win.clone();
            let hovered = signal(false);
            let chevron = icon(Icon::ChevronRight).size(14.0).color(theme.text_faint).rotation(move || if chat.with(|row| row.open) { 90.0f32 } else { 0.0f32 }).opacity(move || if chat.with(|row| row.openable) { 1.0f32 } else { 0.0f32 });
            let label = text(move || chat.with(|row| if row.streaming { "Thinking…".to_string() } else if row.title.is_empty() { "Thought".to_string() } else { row.title.clone() })).dim().size(size.size);
            let inner = row((chevron, icon(Icon::Sparkles).size(14.0).color(theme.text_faint), label))
                .gap(space::S)
                .align_center()
                .padding_xy(space::XS, space::XS)
                .on_click(move || {
                    let (item, openable) = chat.with_untracked(|row| (row.item.clone(), row.openable));
                    if openable {
                        toggler.toggle_row(&item);
                    }
                });
            AnyView::new(tinted(theme, inner, || false, hovered))
        }
        RowKind::Tool => AnyView::new(tool_row(win, theme, chat, size)),
        RowKind::JobNote => {
            let toggler = win.clone();
            let hovered = signal(false);
            let chevron = icon(Icon::ChevronRight).size(14.0).color(theme.text_faint).rotation(move || if chat.with(|row| row.open) { 90.0f32 } else { 0.0f32 }).opacity(move || if chat.with(|row| row.openable) { 1.0f32 } else { 0.0f32 });
            let inner = row((chevron, icon(Icon::Terminal).size(16.0).color(theme.text_dim), text(field(|row| row.text.clone())).size(size.size).elide().grow(1.0).min_width(0.0)))
                .gap(space::S)
                .align_center()
                .padding_xy(space::XS, space::XS)
                .on_click(move || {
                    let (item, openable) = chat.with_untracked(|row| (row.item.clone(), row.openable));
                    if openable {
                        toggler.toggle_row(&item);
                    }
                });
            AnyView::new(tinted(theme, inner, || false, hovered))
        }
        RowKind::Detail => {
            let more = show_all(win.clone(), chat);
            AnyView::new(
                column((
                    text(field(|row| row.title.clone())).dim().size(theme.type_scale.caption.size),
                    code_block(field(|row| row.text.clone())).wrap(),
                    more,
                ))
                .gap(space::XS)
                .align_start()
                .padding_xy(0.0, space::XS),
            )
        }
        RowKind::Diff => {
            let (positive, negative) = (theme.positive, theme.negative);
            let tints = move || chat.with(|row| diff_tints(&row.data, positive, negative));
            let spans = move || chat.with(|row| diff_spans(&row.text, positive, negative));
            let more = show_all(win.clone(), chat);
            AnyView::new(
                column((
                    text(field(|row| row.title.clone())).dim().size(theme.type_scale.caption.size),
                    code_block(field(|row| row.text.clone())).spans(spans).tints(tints).lang("diff"),
                    more,
                ))
                .gap(space::XS)
                .align_start()
                .padding_xy(0.0, space::XS),
            )
        }
        RowKind::Question => AnyView::new(question(win, theme, chat)),
        RowKind::Approval => AnyView::new(approval(win, theme, chat)),
        RowKind::Error => AnyView::new(
            row((icon(Icon::CircleAlert).size(16.0).color(theme.negative), text(field(|row| row.text.clone())).color(theme.negative).selectable().grow(1.0).min_width(0.0)))
                .gap(space::S)
                .align_start(),
        ),
        RowKind::Notice => AnyView::new(text(field(|row| row.text.clone())).dim().size(theme.type_scale.small.size).selectable()),
        RowKind::Queued => AnyView::new(queued(win, theme, chat)),
        RowKind::Turn => AnyView::new(
            row((
                column((separator(),)).grow(1.0),
                text(move || chat.with(|row| row.text.parse::<i64>().map(turn_time).unwrap_or_default())).dim().size(theme.type_scale.caption.size),
                column((separator(),)).grow(1.0),
            ))
            .gap(space::M)
            .align_center(),
        ),
        RowKind::Image => {
            let opener = win.clone();
            AnyView::new(
                row((
                    icon(Icon::File).size(16.0).color(theme.text_dim),
                    rich(move || {
                        chat.with(|row| {
                            let name = if row.title.is_empty() { row.text.clone() } else { format!("{} ({})", row.title, row.text) };
                            vec![span(name).link(row.text.clone())]
                        })
                    })
                    .on_link(move |target| open_path(&opener, target)),
                ))
                .gap(space::S)
                .align_center(),
            )
        }
        RowKind::Attached => {
            let files = move || chat.with(|row| row.data["files"].as_array().map(|files| files.iter().map(|file| (file["name"].as_str().unwrap_or_default().to_string(), file["size"].as_str().unwrap_or_default().to_string(), file["path"].as_str().unwrap_or_default().to_string())).collect::<Vec<_>>()).unwrap_or_default());
            let opener = win.clone();
            AnyView::new(switch(files, move |files| {
                let chips: Vec<AnyView> = files
                    .into_iter()
                    .map(|(name, size, path)| {
                        let opener = opener.clone();
                        AnyView::new(chip(if size.is_empty() { name } else { format!("{name} · {size}") }).icon(Icon::Paperclip).on_click(move || open_path(&opener, &path)))
                    })
                    .collect();
                row(chips).gap(space::S)
            }))
        }
    }
}

/// A tool's call: its kind's icon, its title, what it changed, how it is; opened, its input and
/// output follow as rows of their own. A subagent's opens its view.
fn tool_row(win: Shared, theme: &Theme, chat: Signal<ChatRow>, size: TypeSize) -> impl View + use<> {
    let hovered = signal(false);
    let subagent = move || chat.with(|row| row.data["subagent"].as_bool().unwrap_or(false));
    let glyph = |tool: &str| match tool {
        "command" => Icon::Terminal,
        "fileRead" => Icon::File,
        "fileChange" => Icon::FilePen,
        "search" => Icon::Search,
        "web" => Icon::Globe,
        "subagent" => Icon::Users,
        _ => Icon::Settings,
    };
    let chevron = icon(Icon::ChevronRight).size(14.0).color(theme.text_faint).rotation(move || if chat.with(|row| row.open) { 90.0f32 } else { 0.0f32 }).opacity(move || if chat.with(|row| row.openable) && !subagent() { 1.0f32 } else { 0.0f32 });
    let kind = switch(move || chat.with(|row| row.tool.clone()), {
        let colour = theme.text_dim;
        move |tool: String| icon(glyph(&tool)).size(16.0).color(colour)
    });
    let mono = TypeSize { size: (size.size * 0.9).round(), line: size.line };
    let (link, plain) = (theme.link, theme.text);
    let title = rich(move || {
        chat.with(|row| {
            let words = span(row.title.clone());
            vec![if row.tool == "command" || row.tool == "search" { words.mono() } else { words }]
        })
    })
    .size(mono)
    .color(move || if chat.with(|row| row.tool == "fileRead" || row.tool == "fileChange") { link } else { plain })
    .elide()
    .min_width(0.0)
    .grow(1.0);
    let detail = text(move || {
        chat.with(|row| {
            if row.data["subagent"].as_bool() != Some(true) {
                return String::new();
            }
            [row.data["agent"].as_str().unwrap_or_default(), row.data["lastTool"].as_str().unwrap_or_default()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
        })
    })
    .dim()
    .size(theme.type_scale.small.size)
    .elide()
    .min_width(0.0);
    let counts = rich(move || {
        chat.with(|row| {
            if row.added < 0 || row.removed < 0 {
                return Vec::new();
            }
            vec![span(format!("+{}", row.added)).mono().color(zax::rgb(0x3fb950)), span(" "), span(format!("−{}", row.removed)).mono()]
        })
    })
    .size(mono)
    .color(theme.negative);
    let status = move || {
        chat.with(|row| {
            let state = if row.data["subagent"].as_bool() == Some(true) { row.data["state"].as_str().unwrap_or_default().to_string() } else { row.status.clone() };
            status_of(&state)
        })
    };
    let next = icon(Icon::ChevronRight).size(14.0).color(theme.text_faint).visible(subagent);
    let inner = row((chevron, kind, title, detail, counts, state_mark(status), next))
        .gap(space::S)
        .align_center()
        .padding_xy(space::XS, space::XS)
        .on_click(move || {
            let (item, openable, subagent) = chat.with_untracked(|row| (row.item.clone(), row.openable, row.data["subagent"].as_bool() == Some(true)));
            if subagent {
                win.open_subagent(&item);
            } else if openable {
                win.toggle_row(&item);
            }
        });
    tinted(theme, inner, || false, hovered).tooltip(move || if subagent() { "Show what the subagent did".to_string() } else { String::new() })
}

/// "Show all (12 more lines)" under a tool's cut output, while it is cut; nothing (no room)
/// once it isn't.
fn show_all(win: Shared, chat: Signal<ChatRow>) -> impl View + use<> {
    when(move || chat.with(|row| row.hidden_lines > 0), move || {
        let win = win.clone();
        button(move || chat.with(|row| format!("Show all ({} more {})", row.hidden_lines, if row.hidden_lines == 1 { "line" } else { "lines" })))
            .small()
            .ghost()
            .on_click(move || win.show_all(&chat.with_untracked(|row| row.item.clone())))
    })
}

/// How a tool, a subagent or a question is, as a state mark shows it.
fn status_of(state: &str) -> Status {
    match state {
        "running" | "pending" => Status::Running,
        "needs the user" => Status::NeedsYou,
        "failed" | "denied" => Status::Failed,
        "stopped" | "cancelled" => Status::Stopped,
        _ => Status::Done,
    }
}

/// Questions the agent asks, each with its choices and a field for another answer; once
/// answered, the answers.
fn question(win: Shared, theme: &Theme, chat: Signal<ChatRow>) -> impl View + use<> {
    let questions = move || chat.with(|row| row.data["questions"].as_array().cloned().unwrap_or_default());
    let theme = theme.clone();
    switch(move || (questions(), chat.with(|row| row.status.clone())), move |(questions, status)| {
        let pending = status == "pending";
        let answers = chat.with_untracked(|row| row.data["answers"].clone());
        let chosen: Signal<Vec<Vec<String>>> = signal(vec![Vec::new(); questions.len()]);
        let typed: Signal<Vec<String>> = signal(vec![String::new(); questions.len()]);
        let answer_to = move |at: usize| {
            let text = typed.with_untracked(|typed| typed[at].trim().to_string());
            if text.is_empty() { chosen.with_untracked(|chosen| chosen[at].clone()) } else { vec![text] }
        };
        let names: Vec<String> = questions.iter().map(|q| q["question"].as_str().unwrap_or_default().to_string()).collect();
        let count = questions.len();
        let complete = move || {
            typed.with(|_| ());
            chosen.with(|_| ());
            count > 0 && (0..count).all(|at| !answer_to(at).is_empty())
        };
        let send = {
            let win = win.clone();
            let names = names.clone();
            Rc::new(move || {
                let all: BTreeMap<String, Vec<String>> = names.iter().enumerate().map(|(at, name)| (name.clone(), answer_to(at))).collect();
                let item = chat.with_untracked(|row| row.item.clone());
                win.answer_question(&item, all);
            })
        };
        let mut parts: Vec<AnyView> = Vec::new();
        for (at, q) in questions.iter().enumerate() {
            let header = q["header"].as_str().unwrap_or_default().to_string();
            let asked = q["question"].as_str().unwrap_or_default().to_string();
            let several = q["multiSelect"].as_bool().unwrap_or(false);
            let mut lines: Vec<AnyView> = Vec::new();
            if !header.is_empty() {
                lines.push(AnyView::new(text(header).dim().size(theme.type_scale.caption.size)));
            }
            lines.push(AnyView::new(rich(vec![span(asked.clone()).weight(600)])));
            if pending {
                let options = q["options"].as_array().cloned().unwrap_or_default();
                let choices: Vec<AnyView> = options
                    .iter()
                    .map(|option| {
                        let label = option["label"].as_str().unwrap_or_default().to_string();
                        let description = option["description"].as_str().unwrap_or_default().to_string();
                        let picked = {
                            let label = label.clone();
                            move || chosen.with(|chosen| chosen[at].contains(&label))
                        };
                        let shown = if description.is_empty() { label.clone() } else { format!("{label} — {description}") };
                        let choose = {
                            let label = label.clone();
                            move || {
                                chosen.update(|chosen| {
                                    let had = chosen[at].contains(&label);
                                    if several {
                                        if had {
                                            chosen[at].retain(|other| *other != label);
                                        } else {
                                            chosen[at].push(label.clone());
                                        }
                                    } else {
                                        chosen[at] = if had { Vec::new() } else { vec![label.clone()] };
                                    }
                                })
                            }
                        };
                        AnyView::new(choice(&theme, shown, picked, choose))
                    })
                    .collect();
                lines.push(AnyView::new(column(choices).gap(space::XS).align_start()));
                let value = signal(String::new());
                zax::reactive::effect(move || {
                    let now = value.get();
                    typed.update(|typed| typed[at] = now);
                });
                let enter = send.clone();
                lines.push(AnyView::new(text_input().value(value).placeholder("Something else…").on_key(move |ev| {
                    if ev.key == zax::Key::Enter && ev.mods == zax::Mods::NONE && complete() {
                        enter();
                        return true;
                    }
                    false
                })));
            } else {
                let said = if status == "cancelled" {
                    "Cancelled".to_string()
                } else {
                    answers[&asked].as_array().map(|given| given.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default()
                };
                lines.push(AnyView::new(text(said).color(if status == "cancelled" { theme.text_dim } else { theme.text })));
            }
            parts.push(AnyView::new(column(lines).gap(space::XS).align_start()));
        }
        if pending {
            let send = send.clone();
            parts.push(AnyView::new(row((column(()).grow(1.0), button("Send").primary().icon(Icon::ArrowUp).enabled(complete).on_click(move || send())))));
        }
        column(parts).gap(space::L).padding(space::L).background(theme.raised).border(1.0, theme.border).radius(zax::radius::MEDIUM)
    })
}

/// One of a question's choices: a button that stays down while chosen.
fn choice<P: Fn() -> bool + Clone + 'static, C: FnMut() + 'static>(theme: &Theme, label: String, picked: P, choose: C) -> impl View + use<P, C> {
    let (on, off, accent) = (theme.accent_soft, theme.surface, theme.accent);
    let border = theme.border;
    let picked2 = picked.clone();
    let hovered = signal(false);
    row((icon(Icon::Check).size(14.0).color(accent).opacity(move || if picked2() { 1.0f32 } else { 0.0f32 }), text(label)))
        .gap(space::S)
        .align_center()
        .padding_xy(space::M, space::S)
        .radius(zax::radius::SMALL)
        .border(1.0, move || if picked() { accent } else { border })
        .background(move || if hovered.get() { on } else { off })
        .hovered(hovered)
        .cursor(zax::CursorShape::Pointer)
        .on_click(choose)
}

/// A tool asking to be let run: what it wants to do, and Deny and Allow; then the outcome.
fn approval(win: Shared, theme: &Theme, chat: Signal<ChatRow>) -> impl View + use<> {
    let pending = move || chat.with(|row| row.status == "pending");
    let (deny, allow) = (win.clone(), win);
    let buttons = when(pending, move || {
        let (deny, allow) = (deny.clone(), allow.clone());
        row((
            button("Deny").on_click(move || deny.answer_approval(&chat.with_untracked(|row| row.item.clone()), false)),
            button("Allow").primary().on_click(move || allow.answer_approval(&chat.with_untracked(|row| row.item.clone()), true)),
        ))
        .gap(space::S)
    });
    let outcome = text(move || {
        chat.with(|row| match row.status.as_str() {
            "allowed" => "Allowed",
            "denied" => "Denied",
            "cancelled" => "Cancelled",
            _ => "",
        })
        .to_string()
    })
    .dim();
    column((
        rich(move || vec![span(chat.with(|row| format!("{} wants to run:", row.title))).weight(600)]),
        code_block(move || chat.with(|row| row.text.clone())).wrap(),
        row((column(()).grow(1.0), buttons, outcome)).align_center(),
    ))
    .gap(space::M)
    .padding(space::L)
    .background(theme.raised)
    .border(1.0, theme.warning)
    .radius(zax::radius::MEDIUM)
}

/// A message waiting its turn: dimmed, with Send now, Edit and Remove.
fn queued(win: Shared, theme: &Theme, chat: Signal<ChatRow>) -> impl View + use<> {
    let (now, edit, remove) = (win.clone(), win.clone(), win);
    let item = move || chat.with_untracked(|row| row.item.clone());
    column((
        row((
            icon(Icon::Clock).size(14.0).color(theme.text_faint),
            text(move || if chat.with(|row| row.status == "held") { "Held" } else { "Queued" }).dim().size(theme.type_scale.small.size).grow(1.0),
            button("Send now").small().ghost().on_click(move || now.send_queued_now(&item())),
            button("Edit").small().ghost().on_click(move || {
                // Its text goes after what the composer holds, to be sent again.
                let text = edit.take_queued(&item());
                edit.append(text);
            }),
            button("Remove").small().ghost().on_click(move || remove.remove_queued(&item())),
        ))
        .gap(space::XS)
        .align_center(),
        text(move || chat.with(|row| row.text.clone())).color(theme.text_dim).selectable(),
    ))
    .gap(space::XS)
    .opacity(0.8)
}

/// The colours of code, by what each stretch is (`kapelle_core::highlight`).
#[derive(Clone, Copy)]
pub(super) struct Palette {
    keyword: Color,
    kind: Color,
    string: Color,
    comment: Color,
    number: Color,
}

impl Palette {
    pub(super) fn of(theme: &Theme) -> Palette {
        let (l, c) = if theme.dark { (0.78, 0.11) } else { (0.50, 0.15) };
        Palette { keyword: zax::oklch(l, c, 300.0), kind: zax::oklch(l, c * 0.9, 200.0), string: zax::oklch(l, c, 145.0), comment: theme.text_faint, number: zax::oklch(l, c, 60.0) }
    }
}

/// `code` in language `lang` as coloured spans, the whole of it; none for a language the
/// highlighter doesn't know (the block shows it plain).
pub(super) fn code_spans(palette: &Palette, code: &str, lang: &str) -> Vec<zax::Span> {
    use kapelle_core::highlight::{Class, highlight};
    let stretches = highlight(code, lang);
    if stretches.is_empty() {
        return Vec::new();
    }
    let mut spans = Vec::with_capacity(stretches.len() * 2 + 1);
    let mut at = 0;
    for (range, class) in stretches {
        if range.start > at {
            spans.push(span(&code[at..range.start]));
        }
        let colour = match class {
            Class::Keyword => palette.keyword,
            Class::Type => palette.kind,
            Class::String => palette.string,
            Class::Comment => palette.comment,
            Class::Number | Class::Literal => palette.number,
        };
        // Not italic: a monospace line keeps one height (a reader's line numbers stay beside it).
        spans.push(span(&code[range.clone()]).color(colour));
        at = range.end;
    }
    if at < code.len() {
        spans.push(span(&code[at..]));
    }
    spans
}

/// A diff's line tints, from the runs its row's data gives.
fn diff_tints(data: &Value, positive: Color, negative: Color) -> Vec<LineTint> {
    let soft = |[r, g, b, _]: Color| [r, g, b, 0.14];
    data.as_array()
        .map(|runs| {
            runs.iter()
                .filter_map(|run| {
                    let first = run["first"].as_u64()? as usize;
                    let count = run["count"].as_u64()? as usize;
                    let color = if run["added"].as_bool()? { soft(positive) } else { soft(negative) };
                    Some(LineTint { first, count, color })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A diff's text coloured by its lines' marks.
fn diff_spans(text: &str, positive: Color, negative: Color) -> Vec<zax::Span> {
    text.split_inclusive('\n')
        .map(|line| match line.as_bytes().first() {
            Some(b'+') => span(line).color(positive),
            Some(b'-') => span(line).color(negative),
            _ => span(line),
        })
        .collect()
}

/// Opens what a link in the chat leads to: the web and mail in the browser, a file with the
/// program the desktop has for it.
pub(super) fn open_link(win: &Shared, target: &str) {
    let Some(target) = link_target(target).or_else(|| target.starts_with(FILE_SCHEME).then(|| target.to_string())) else { return };
    match target.strip_prefix(FILE_SCHEME) {
        Some(path) => win.read_file(percent_decode(path)),
        None => xdg_open(&target),
    }
}

/// Opens a file the chat names, as the agent wrote it: relative to the open thread's project,
/// with any `:line` after it left off.
fn open_path(win: &Shared, written: &str) {
    let written = written.strip_prefix("file://").unwrap_or(written);
    let mut path = written;
    for _ in 0..2 {
        if let Some((before, digits)) = path.rsplit_once(':')
            && !digits.is_empty()
            && digits.bytes().all(|b| b.is_ascii_digit())
        {
            path = before;
        }
    }
    let path = std::path::PathBuf::from(path);
    let full = if path.is_absolute() {
        path
    } else if let Some(rest) = path.to_str().and_then(|p| p.strip_prefix("~/")) {
        std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default().join(rest)
    } else {
        match win.open_project().and_then(|project| win.project(project)) {
            Some(project) => project.path.join(path),
            None => path,
        }
    };
    xdg_open(&full.to_string_lossy());
}

pub(super) fn xdg_open(target: &str) {
    match std::process::Command::new("xdg-open").arg(target).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
        }
        Err(err) => log::warn!("couldn't run xdg-open: {err}"),
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%'
            && let Some(byte) = text.get(at + 1..at + 3).and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            out.push(byte);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A moment, in milliseconds since the epoch, as local time.
pub(super) fn local(ms: i64) -> libc::tm {
    let secs = ms.div_euclid(1000) as libc::time_t;
    // SAFETY: localtime_r writes only into `tm`.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&secs, &mut tm);
        tm
    }
}

/// `14:02`.
pub fn clock_time(ms: i64) -> String {
    let tm = local(ms);
    format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
}

/// When a turn began: `14:02` today, `Mon 14:02` within the week, the date before that.
fn turn_time(ms: i64) -> String {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    let (at, now) = (local(ms), local(now_ms));
    let day = |tm: &libc::tm| {
        let mut tm = *tm;
        tm.tm_hour = 12;
        tm.tm_min = 0;
        tm.tm_sec = 0;
        // SAFETY: mktime reads and normalizes `tm`.
        unsafe { libc::mktime(&mut tm) as i64 / 86400 }
    };
    let days = day(&now) - day(&at);
    let time = format!("{:02}:{:02}", at.tm_hour, at.tm_min);
    match days {
        0 => time,
        1..=6 => format!("{} {time}", DAYS[at.tm_wday.rem_euclid(7) as usize]),
        _ if at.tm_year == now.tm_year => format!("{} {} {time}", at.tm_mday, MONTHS[at.tm_mon.rem_euclid(12) as usize]),
        _ => format!("{} {} {} {time}", at.tm_mday, MONTHS[at.tm_mon.rem_euclid(12) as usize], at.tm_year + 1900),
    }
}
