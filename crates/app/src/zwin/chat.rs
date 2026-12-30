//! The open thread: its rows (`kapelle_core::window::chat`), one view each, in a list that
//! follows its end while a reply streams in. A row of a message has a stripe down its left side,
//! the user's quiet, the agent's in the accent; a row of the agent's work sits on a sunken panel,
//! a step smaller and dimmer. One selection runs across the rows' texts.

use std::collections::BTreeMap;
use std::rc::Rc;

use kapelle_core::markdown::{FILE_SCHEME, code_link, link_target};
use kapelle_core::window::chat::{ChatRow, Copy, Panel, RowKind, Stripe};
use serde_json::Value;
use zax::reactive::{effect, signal, untrack};
use zax::{AnyView, Color, Fit, Icon, LineTint, PanelPart, Signal, Status, Theme, TypeSize, View, ViewExt, button, chip, code_block, column, for_rows, icon, image, item, markdown, rich, row, scroll, separator, space, span, spinner, switch, text, text_input};

use super::parts::{CHAT_INSET, Pad, on_first_line, panel_row, tinted, when, with_cx};
use super::state::{Picture, Shared};

pub fn chat(win: Shared) -> impl View + use<> {
    let theme = super::theme_now();
    let rows = win.shown.chat;
    let list = {
        let win = win.clone();
        let theme = theme.clone();
        for_rows(rows, move |row| chat_row(win.clone(), &theme, row)).padding_xy(0.0, space::L)
    };
    let thread = win.shown.thread;
    // No rows: what the chat is.
    let empty = {
        let theme = theme.clone();
        when(move || rows.len() == 0, move || {
            let (heading, explanation, glyph) = thread.with_untracked(|shown| match (shown.id, shown.is_new) {
                (None, _) => ("No thread open".to_string(), "Pick a thread on the left, or start one: a project's + for a thread there, \u{201c}New scratch chat\u{201d} for one in no project.".to_string(), Icon::MessageSquare),
                (Some(_), true) => ("A new thread".to_string(), "It starts with your first message.".to_string(), Icon::Pencil),
                _ => (shown.title.clone(), String::new(), Icon::Pencil),
            });
            column((
                icon(glyph).size(48.0).color(theme.text_faint),
                rich(vec![span(heading).weight(600)]).size(theme.type_scale.title),
                when({
                    let explanation = explanation.clone();
                    move || !explanation.is_empty()
                }, move || text(explanation.clone()).dim().max_width(480.0)),
            ))
            .gap(space::M)
            .align_center()
            .padding(space::XXL)
        })
    };
    let control = zax::ScrollControl::new();
    let near_end = control.near_end();
    // A thread opened starts at its newest row, wherever the one before was scrolled to.
    {
        let control = control.clone();
        let mut was = None;
        effect(move || {
            let now = thread.with(|shown| shown.id);
            if now != was {
                was = now;
                untrack(|| control.to_end());
            }
        });
    }
    // A row asked for (a command's in the strip of running work, a subagent's on the way back).
    {
        let control = control.clone();
        let asked = win.shown.scroll_to;
        effect(move || {
            let (n, at, align) = asked.get();
            if n > 0 {
                untrack(|| control.to_row(at, align));
                // A thread just opened: its rows are in the list, and the view at its end, only
                // after this.
                let control = control.clone();
                let _ = zax::reactive::timeout(std::time::Duration::ZERO, move || {
                    control.to_row(at, align);
                });
            }
        });
    }
    let area = scroll(column((list, empty))).follow_end().tracked().control(control.clone()).selection_group().grow(1.0).min_width(0.0);
    // Back to the newest message, once the view is half a screen or more above it.
    let (raised, accent) = (theme.raised, theme.text);
    let newest = when(move || !near_end.get(), move || {
        let control = control.clone();
        let hovered = signal(false);
        let border = super::theme_now().border;
        column((icon(Icon::ChevronDown).size(16.0).color(accent),))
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
    // Under the button, the rows fade into the page, so that it doesn't sit on text.
    let canvas = theme.canvas;
    let [r, g, b, _] = canvas;
    let fade = when(move || !near_end.get(), move || {
        column(()).height(72.0).background_gradient(([r, g, b, 0.0], canvas)).layout(|s| {
            use zax::taffy::{LengthPercentageAuto as L, Position};
            s.position = Position::Absolute;
            s.inset = zax::taffy::Rect { left: L::length(0.0), right: L::length(12.0), top: L::auto(), bottom: L::length(0.0) };
        })
    });
    column((area, fade, newest)).grow(1.0)
}

/// The key a row's view is made again for: what changes its shape.
#[derive(Clone, Copy, PartialEq)]
struct Shape {
    kind: RowKind,
    stripe: Stripe,
    panel: Panel,
}

fn chat_row(win: Shared, theme: &Theme, chat: Signal<ChatRow>) -> impl View + use<> {
    // A row's view is made as it comes near what shows: the first ones ask for those before them.
    let rows = win.shown.chat;
    if let Some(at) = (0..rows.len_untracked().min(super::state::NEAR_FIRST)).find(|at| rows.row(*at) == chat) {
        win.row_made(at);
    }
    let theme = theme.clone();
    let shape = move || chat.with(|row| Shape { kind: row.kind, stripe: row.stripe, panel: row.panel });
    switch(shape, move |shape| {
        let content = content(win.clone(), &theme, chat, shape);
        AnyView::new(frame(&theme, shape, content))
    })
}

/// A row's place: the room left and right, the user's vermilion signal stripe, and subtle framing for work.
fn frame(theme: &Theme, shape: Shape, content: AnyView) -> impl View + use<> {
    let part = match shape.panel {
        Panel::None => None,
        Panel::Top => Some(PanelPart::First),
        Panel::Middle => Some(PanelPart::Middle),
        Panel::Bottom => Some(PanelPart::Last),
        Panel::Only => Some(PanelPart::Only),
    };
    let vertical = match shape.kind {
        RowKind::Tool | RowKind::JobNote | RowKind::Thinking => 2.0,
        RowKind::Turn => space::M,
        _ => space::XS,
    };
    let inner: AnyView = match part {
        Some(part) => {
            let top = if matches!(part, PanelPart::First | PanelPart::Only) { space::XS } else { 0.0 };
            let bottom = if matches!(part, PanelPart::Last | PanelPart::Only) { space::XS } else { 0.0 };
            AnyView::new(column((column((content,)).pad(space::S, space::S, vertical, vertical),)).pad(0.0, 0.0, top, bottom))
        }
        None => AnyView::new(column((content,)).pad(0.0, 0.0, vertical, vertical)),
    };
    let row_view: AnyView = match shape.stripe {
        Stripe::User => AnyView::new(column((inner,)).pad(space::L, 0.0, 0.0, 0.0).stripe(theme.accent)),
        Stripe::Agent | Stripe::None => inner,
    };
    column((row_view,)).padding_xy(CHAT_INSET, 0.0)
}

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
            // Swiss Signal Editorial: quiet uppercase mono label for YOU; calm dim label for agent.
            if shape.stripe == Stripe::User {
                let overline = TypeSize { size: 10.5, line: 14.0 };
                AnyView::new(
                    rich(move || vec![span(chat.with(|row| row.text.to_uppercase())).weight(600)])
                        .size(overline)
                        .color(theme.text_dim),
                )
            } else {
                let label = TypeSize { size: 11.5, line: 16.0 };
                AnyView::new(
                    rich(move || vec![span(chat.with(|row| row.text.clone())).weight(600)])
                        .size(label)
                        .color(theme.text_faint)
                        .pad(0.0, 0.0, space::XS, 0.0),
                )
            }
        }
        RowKind::Text => {
            let opener = win.clone();
            let streaming = when(move || chat.with(|row| row.streaming && row.source.is_empty()), spinner);
            let palette = Palette::of(theme);
            let md = markdown(field(|row| row.source.clone()))
                .size(size)
                .link_for_code(code_link)
                .highlight(move |code, lang| code_spans(&palette, code, lang))
                .on_link(move |target| open_link(&opener, target))
                // A reply still coming in ends in an accent bar.
                .end_mark(move || chat.with(|row| row.streaming));
            // The agent's work in a panel: italic, dim, a step smaller.
            let md = if shape.panel != Panel::None { md.italic().dim() } else { md };
            AnyView::new(copy_menu(win.clone(), chat, column((md, streaming))))
        }
        RowKind::Code => {
            let palette = Palette::of(theme);
            let spans = move || chat.with(|row| code_spans(&palette, &row.text, &row.lang));
            AnyView::new(code_block(field(|row| row.text.clone())).lang(field(|row| row.lang.clone())).spans(spans).size(code_size(size)))
        }
        RowKind::Rule => AnyView::new(column((separator(),)).padding_xy(0.0, space::S)),
        RowKind::Thinking => {
            let toggler = win.clone();
            let hovered = signal(false);
            let faint = theme.text_faint;
            // Only one that can be opened takes the pointer, and tints under it.
            AnyView::new(switch(move || chat.with(|row| row.openable), move |openable| {
                let chevron = icon(Icon::ChevronRight).size(14.0).color(faint).rotation(move || if chat.with(|row| row.open) { 90.0f32 } else { 0.0f32 }).opacity(if openable { 1.0f32 } else { 0.0f32 });
                let label = text(move || chat.with(|row| if row.streaming { "Thinking…" } else { "Thinking" }.to_string())).dim().size(size.size);
                let inner = row((chevron, label)).gap(space::S).align_center().padding_xy(space::XS, space::XS);
                if !openable {
                    return AnyView::new(inner);
                }
                let toggler = toggler.clone();
                AnyView::new(tinted(&super::theme_now(), inner.on_click(move || toggler.toggle_row(&chat.with_untracked(|row| row.item.clone()))), || false, hovered))
            }))
        }
        RowKind::Tool => AnyView::new(tool_row(win, theme, chat, size)),
        RowKind::JobNote => {
            let toggler = win.clone();
            let hovered = signal(false);
            let chevron = icon(Icon::ChevronRight).size(14.0).color(theme.text_faint).rotation(move || if chat.with(|row| row.open) { 90.0f32 } else { 0.0f32 }).opacity(move || if chat.with(|row| row.openable) { 1.0f32 } else { 0.0f32 });
            // The note wraps over as many lines as it needs, italic and dim.
            let note = rich(move || vec![span(chat.with(|row| row.text.clone())).italic()]).size(size).color(theme.text_dim).grow(1.0).min_width(0.0);
            let inner = row((on_first_line(chevron, size.line), on_first_line(icon(Icon::Terminal).size(16.0).color(theme.text_dim), size.line), note))
                .gap(space::S)
                .align_start()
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
            let palette = Palette::of(theme);
            let spans = move || chat.with(|row| code_spans(&palette, &row.text, &row.lang));
            AnyView::new(call_part(win, theme, chat, code_block(field(|row| row.text.clone())).spans(spans).wrap().bare().size(code_size(size))))
        }
        RowKind::Line => AnyView::new(call_line(win, theme, chat, size)),
        RowKind::Fields => {
            let theme2 = theme.clone();
            let fields = switch(move || chat.with(|row| row.data.clone()), move |data| fields_view(&theme2, data.as_array().map_or(&[][..], Vec::as_slice), 0, size));
            AnyView::new(call_part(win, theme, chat, fields))
        }
        RowKind::Links => {
            let (theme2, opener) = (theme.clone(), win.clone());
            let links = switch(move || chat.with(|row| row.data.clone()), move |data| {
                column(data.as_array().into_iter().flatten().map(|link| AnyView::new(found_link(&opener, &theme2, link, size))).collect::<Vec<_>>()).gap(2.0)
            });
            AnyView::new(call_part(win, theme, chat, links))
        }
        RowKind::Steps => {
            let theme2 = theme.clone();
            let steps = switch(move || chat.with(|row| row.data.clone()), move |data| {
                column(data.as_array().into_iter().flatten().map(|step| AnyView::new(plan_step(&theme2, step, size))).collect::<Vec<_>>()).gap(2.0)
            });
            AnyView::new(call_part(win, theme, chat, steps))
        }
        RowKind::Diff => {
            let (positive, negative, accent, dim) = (theme.positive, theme.negative, theme.accent, theme.text_dim);
            let tints = move || chat.with(|row| diff_tints(&row.data, positive, negative));
            let spans = move || chat.with(|row| diff_spans(&row.text, accent, dim));
            AnyView::new(call_part(win, theme, chat, code_block(field(|row| row.text.clone())).spans(spans).tints(tints).bare().size(code_size(size))))
        }
        RowKind::Question => AnyView::new(question(win, theme, chat)),
        RowKind::Approval => AnyView::new(approval(win, theme, chat)),
        RowKind::Edit => AnyView::new(super::review::card(win, theme, chat)),
        RowKind::Error => AnyView::new(
            row((on_first_line(icon(Icon::CircleAlert).size(16.0).color(theme.negative), theme.type_scale.body.line), text(field(|row| row.text.clone())).color(theme.negative).selectable().grow(1.0).min_width(0.0)))
                .gap(space::S)
                .align_start(),
        ),
        // A notice (compacting): italic and dim, a spinner while it is under way.
        RowKind::Notice => AnyView::new(
            row((
                when(move || chat.with(|row| row.streaming), move || on_first_line(spinner().size(16.0, 16.0), size.line)),
                rich(move || vec![span(chat.with(|row| row.text.clone())).italic()]).size(size).color(theme.text_dim).grow(1.0).min_width(0.0),
            ))
            .gap(space::S)
            .align_start(),
        ),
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
        RowKind::Image => AnyView::new(picture_row(win, theme, chat)),
        RowKind::Attached => {
            let files = move || chat.with(|row| row.data["files"].as_array().map(|files| files.iter().map(|file| (file["name"].as_str().unwrap_or_default().to_string(), file["size"].as_str().unwrap_or_default().to_string(), file["path"].as_str().unwrap_or_default().to_string())).collect::<Vec<_>>()).unwrap_or_default());
            let opener = win.clone();
            AnyView::new(switch(files, move |files| {
                let chips: Vec<AnyView> = files
                    .into_iter()
                    .map(|(name, size, path)| {
                        let opener = opener.clone();
                        let tip = path.clone();
                        AnyView::new(chip(if size.is_empty() { name } else { format!("{name} · {size}") }).icon(Icon::Paperclip).on_click(move || open_path(&opener, &path)).tooltip(tip))
                    })
                    .collect();
                row(chips).gap(space::S).wrap()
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
        _ => Icon::LayoutGrid,
    };
    let chevron = icon(Icon::ChevronRight).size(14.0).color(theme.text_faint).rotation(move || if chat.with(|row| row.open) { 90.0f32 } else { 0.0f32 }).opacity(move || if chat.with(|row| row.openable) && !subagent() { 1.0f32 } else { 0.0f32 });
    let kind = switch(move || chat.with(|row| row.tool.clone()), {
        let colour = theme.text_dim;
        move |tool: String| icon(glyph(&tool)).size(16.0).color(colour)
    });
    let mono = TypeSize { size: (size.size * 0.9).round(), line: size.line };
    let (link, plain) = (theme.link, theme.text);
    let is_file = move || chat.with(|row| row.tool == "fileRead" || row.tool == "fileChange");
    // A file's name opens the file; the rest of the row opens the row.
    let title = {
        let opener = win.clone();
        switch(is_file, move |file| {
            if !file {
                return AnyView::new(row((title_view(chat, mono, link, plain),)).grow(1.0).min_width(0.0));
            }
            let opener = opener.clone();
            AnyView::new(row((title_view(chat, mono, link, plain).cursor(zax::CursorShape::Pointer).on_click(move || opener.read_file(chat.with_untracked(|row| row.title.clone()))),)).grow(1.0).min_width(0.0))
        })
    };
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
    let (positive, negative) = (theme.positive, theme.negative);
    let [pr, pg, pb, _] = positive;
    let [nr, ng, nb, _] = negative;
    let counts = switch(move || chat.with(|row| (row.added, row.removed)), move |(added, removed)| {
        if added < 0 || removed < 0 {
            return super::parts::nothing();
        }
        let pill_size = TypeSize { size: 11.0, line: 14.0 };
        AnyView::new(
            row((
                column((rich(vec![span(format!("+{added}")).mono().weight(600)]).size(pill_size).color(positive),))
                    .padding_xy(space::S, 2.0)
                    .radius(4.0)
                    .background([pr, pg, pb, 0.14]),
                column((rich(vec![span(format!("−{removed}")).mono().weight(600)]).size(pill_size).color(negative),))
                    .padding_xy(space::S, 2.0)
                    .radius(4.0)
                    .background([nr, ng, nb, 0.14]),
            ))
            .gap(space::XS)
            .align_center(),
        )
    });
    let status = move || {
        chat.with(|row| {
            let state = if row.data["subagent"].as_bool() == Some(true) { row.data["state"].as_str().unwrap_or_default().to_string() } else { row.status.clone() };
            status_of(&state)
        })
    };
    let next = icon(Icon::ChevronRight).size(14.0).color(theme.text_faint).visible(subagent);
    let mark = mark(theme, status);
    let review = super::review::tag(theme, move || chat.with(|row| row.data["review"].as_str().unwrap_or_default().to_string()));
    let inner = row((chevron, kind, title, detail, review, counts, mark, next))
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

/// A tool's title: cut in the middle, so a path keeps its file name; at most three quarters of
/// the row. A file's in the link colour.
fn title_view(chat: Signal<ChatRow>, size: TypeSize, link: Color, plain: Color) -> impl View + use<> {
    rich(move || {
        chat.with(|row| {
            let words = span(row.title.clone());
            vec![if row.tool == "command" || row.tool == "search" { words.mono() } else { words }]
        })
    })
    .size(size)
    .color(move || if chat.with(|row| row.tool == "fileRead" || row.tool == "fileChange") { link } else { plain })
    .elide_middle()
    .min_width(0.0)
    .layout(move |s| s.max_size.width = zax::taffy::LengthPercentageAuto::percent(0.75))
}

/// A part of an opened call: its name and what it offers to copy on a line (none without
/// either), then `body`, and "Show all" while it is cut.
fn call_part<V: View + 'static>(win: Shared, theme: &Theme, chat: Signal<ChatRow>, body: V) -> impl View + use<V> {
    let more = show_all(win.clone(), chat);
    let theme = theme.clone();
    let head = when(move || chat.with(|row| !row.title.is_empty() || row.copy != Copy::None), move || {
        let name = text(move || chat.with(|row| row.title.clone())).dim().size(theme.type_scale.caption.size).grow(1.0);
        row((name, copy_json(win.clone(), &theme, chat))).gap(space::M).align_center()
    });
    column((head, body, row((more,)))).gap(space::XS).padding_xy(0.0, space::XS)
}

/// "Copy as JSON", where a row offers it: what the tool was given or answered, as it was.
fn copy_json(win: Shared, theme: &Theme, chat: Signal<ChatRow>) -> impl View + use<> {
    let (faint, lit, size) = (theme.text_faint, theme.text, theme.type_scale.caption.size);
    when(move || chat.with(|row| row.copy != Copy::None), move || {
        let win = win.clone();
        with_cx(move |cx| {
            let clipboard = cx.clipboard();
            let hovered = signal(false);
            let words = move || chat.with(|row| if row.copy == Copy::InputByOutput { "Copy input as JSON" } else { "Copy as JSON" }.to_string());
            text(words).size(size).color(move || if hovered.get() { lit } else { faint }).hovered(hovered).cursor(zax::CursorShape::Pointer).on_click(move || {
                let (item, which) = chat.with_untracked(|row| (row.item.clone(), row.copy));
                if let Some(json) = win.call_json(&item, which) {
                    clipboard.copy(json);
                }
            })
        })
    })
}

/// What a call is for, and its options after it, dim.
fn call_line(win: Shared, theme: &Theme, chat: Signal<ChatRow>, size: TypeSize) -> impl View + use<> {
    let (plain, dim) = (theme.text, theme.text_dim);
    let words = rich(move || {
        chat.with(|row| {
            let between = if row.title.is_empty() || row.text.is_empty() { "" } else { " · " };
            vec![span(row.title.clone()).color(plain), span(format!("{between}{}", row.text)).color(dim)]
        })
    });
    row((words.size(size).selectable().grow(1.0).min_width(0.0), on_first_line(copy_json(win, theme, chat), size.line))).gap(space::L).align_start()
}

/// The fields of one depth, from `fields` on, those under each group beside a hairline; labels of
/// one depth as wide as the widest, up to a third of a narrow window.
fn fields_view(theme: &Theme, fields: &[Value], depth: u64, size: TypeSize) -> AnyView {
    let depth_of = |field: &Value| field["depth"].as_u64().unwrap_or(0);
    let label_of = |field: &Value| field["label"].as_str().unwrap_or_default().to_string();
    let is = |field: &Value| field["value"]["is"].as_str().unwrap_or_default().to_string();
    let widest = fields.iter().filter(|field| depth_of(field) == depth && is(field) != "group" && is(field) != "block").map(|field| label_of(field).chars().count()).max().unwrap_or(0);
    // About as wide as its letters are: a wider one takes the room it needs, up to where it wraps.
    const MOST: f32 = 220.0;
    let width = ((widest + 1) as f32 * size.size * 0.58).ceil().min(MOST);
    let mut views: Vec<AnyView> = Vec::new();
    let mut at = 0;
    while at < fields.len() {
        let field = &fields[at];
        at += 1;
        let label = label_of(field);
        let said = field["value"]["text"].as_str().unwrap_or_default().to_string();
        let name = rich(vec![span(label.clone())]).size(size).color(theme.text_dim).selectable();
        match is(field).as_str() {
            "group" => {
                let end = fields[at..].iter().position(|under| depth_of(under) <= depth).map_or(fields.len(), |n| at + n);
                views.push(AnyView::new(name));
                if end > at {
                    let line = column(()).width(1.0).background(theme.border_strong);
                    views.push(AnyView::new(row((line, column((fields_view(theme, &fields[at..end], depth + 1, size),)).grow(1.0).min_width(0.0))).gap(space::M).pad(space::XS, 0.0, 0.0, 0.0)));
                }
                at = end;
            }
            "block" => {
                if !label.is_empty() {
                    views.push(AnyView::new(name));
                }
                views.push(AnyView::new(code_block(said).wrap().bare().size(code_size(size))));
            }
            kind => {
                let value = if kind == "none" { rich(vec![span("none")]).color(theme.text_faint) } else { rich(vec![span(said)]).color(theme.text) };
                let value = value.size(size).selectable().grow(1.0).min_width(0.0);
                if label.is_empty() {
                    views.push(AnyView::new(value));
                } else {
                    views.push(AnyView::new(row((name.min_width(width).max_width(MOST).layout(|s| s.flex_shrink = 0.0), value)).gap(space::L).align_start()));
                }
            }
        }
    }
    AnyView::new(column(views).gap(2.0))
}

/// One of a search's results: its title, which opens it, and its site. An address that isn't the
/// web's is only text.
fn found_link(win: &Shared, theme: &Theme, link: &Value, size: TypeSize) -> impl View + use<> {
    let said = |key: &str| link[key].as_str().unwrap_or_default().to_string();
    let (title, url) = (said("title"), said("url"));
    let title: AnyView = if url.is_empty() {
        AnyView::new(rich(vec![span(title)]).size(size).selectable().elide().min_width(0.0))
    } else {
        let win = win.clone();
        AnyView::new(rich(vec![span(title).link(url.clone())]).size(size).on_link(move |address| open_link(&win, address)).selectable().elide().min_width(0.0).tooltip(url))
    };
    let site = text(said("site")).size(theme.type_scale.caption.size).color(theme.text_faint).elide().max_width(260.0).layout(|s| s.flex_shrink = 0.0);
    row((title, site)).gap(space::M).align_center()
}

/// A step of an agent's plan: done, the one it is at, or one to come.
fn plan_step(theme: &Theme, step: &Value, size: TypeSize) -> impl View + use<> {
    let state = step["state"].as_str().unwrap_or_default();
    let mark: AnyView = match state {
        "done" => AnyView::new(icon(Icon::Check).size(14.0).color(theme.positive)),
        "now" => AnyView::new(column(()).size(8.0, 8.0).radius(4.0).background(theme.accent)),
        _ => AnyView::new(column(()).size(8.0, 8.0).radius(4.0).border(1.0, theme.text_faint)),
    };
    let mark = column((mark,)).size(14.0, size.line).align_center().justify_center().layout(|s| s.flex_shrink = 0.0);
    let words = rich(vec![span(step["title"].as_str().unwrap_or_default().to_string())]).size(size).color(if state == "next" { theme.text_dim } else { theme.text }).selectable();
    row((mark, words.grow(1.0).min_width(0.0))).gap(space::S).align_start()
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
                        AnyView::new(choice(&theme, label, description, picked, choose))
                    })
                    .collect();
                // Choices with no description side by side; with them, a row each, full width.
                let described = options.iter().any(|option| !option["description"].as_str().unwrap_or_default().is_empty());
                if described {
                    lines.push(AnyView::new(column(choices).gap(space::XS)));
                } else {
                    lines.push(AnyView::new(row(choices).gap(space::XS).wrap()));
                }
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
            parts.push(AnyView::new(row((column(()).grow(1.0), button("Submit").primary().icon(Icon::Check).enabled(complete).on_click(move || send())))));
        }
        let [wr, wg, wb, _] = theme.warning;
        let bg = if pending { zax::theme::over(theme.surface, [wr, wg, wb, if theme.dark { 0.06 } else { 0.08 }]) } else { theme.surface };
        let border: Color = if pending { [wr, wg, wb, 0.45] } else { theme.border };
        column(parts).gap(space::M).padding(space::L).background(bg).border(1.0, border).radius(zax::radius::MEDIUM)
    })
}

/// One of a question's choices: a button that stays down while chosen.
fn choice<P: Fn() -> bool + Clone + 'static, C: FnMut() + 'static>(theme: &Theme, label: String, description: String, picked: P, choose: C) -> impl View + use<P, C> {
    let (on, off, accent) = (theme.accent_soft, theme.surface, theme.accent);
    let border = theme.border;
    let picked2 = picked.clone();
    let hovered = signal(false);
    // A description under its label, smaller and dim.
    let words: AnyView = if description.is_empty() {
        AnyView::new(text(label))
    } else {
        AnyView::new(column((text(label), text(description).dim().size(theme.type_scale.small.size))).gap(2.0).align_start().grow(1.0).min_width(0.0))
    };
    panel_row((icon(Icon::Check).size(14.0).color(accent).opacity(move || if picked2() { 1.0f32 } else { 0.0f32 }), words))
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
    let (positive, negative, warning, dim) = (theme.positive, theme.negative, theme.warning, theme.text_dim);
    let [wr, wg, wb, _] = warning;
    let outcome = rich(move || {
        vec![span(chat.with(|row| match row.status.as_str() {
            "allowed" => "ALLOWED",
            "denied" => "DENIED",
            "cancelled" => "CANCELLED",
            _ => "",
        }))
        .mono()
        .weight(600)]
    })
    .size(TypeSize { size: 11.0, line: 14.0 })
    .color(move || {
        chat.with(|row| match row.status.as_str() {
            "allowed" => positive,
            "denied" => negative,
            _ => dim,
        })
    });
    let pending_bg = zax::theme::over(theme.surface, [wr, wg, wb, if theme.dark { 0.06 } else { 0.08 }]);
    let rest_bg = theme.surface;
    let pending_border: Color = [wr, wg, wb, 0.45];
    let rest_border = theme.border;
    let overline = TypeSize { size: 10.5, line: 14.0 };
    column((
        row((
            rich(move || vec![span(chat.with(|row| if row.status == "pending" { format!("Allow {}?", row.title) } else { row.title.clone() })).weight(600)])
                .size(overline)
                .color(move || if pending() { warning } else { dim })
                .grow(1.0),
            outcome,
        ))
        .align_center(),
        code_block(move || chat.with(|row| row.text.clone())).wrap(),
        row((column(()).grow(1.0), buttons)).align_center(),
    ))
    .gap(space::M)
    .padding(space::L)
    .background(move || if pending() { pending_bg } else { rest_bg })
    .border(1.0, move || if pending() { pending_border } else { rest_border })
    .radius(zax::radius::MEDIUM)
}

/// A message waiting its turn: dimmed, with Send now, Edit and Remove.
fn queued(win: Shared, theme: &Theme, chat: Signal<ChatRow>) -> impl View + use<> {
    let (now, edit, remove) = (win.clone(), win.clone(), win);
    let item = move || chat.with_untracked(|row| row.item.clone());
    let held = move || chat.with(|row| row.status == "held");
    let (warning, faint) = (theme.warning, theme.text_dim);
    column((
        row((
            icon(Icon::Clock).size(14.0).color(theme.text_faint),
            text(move || if held() { "Held" } else { "Queued" }).color(move || if held() { warning } else { faint }).size(theme.type_scale.small.size).grow(1.0),
            // Send now, Edit and Remove only on a held message: one simply waiting goes by itself.
            when(held, move || {
                let (now, edit, remove) = (now.clone(), edit.clone(), remove.clone());
                row((
                    button("Send now").small().ghost().icon(Icon::Send).on_click(move || now.send_queued_now(&item())),
                    button("Edit").small().ghost().icon(Icon::Pencil).on_click(move || {
                        // Its text goes after what the composer holds, to be sent again.
                        let text = edit.take_queued(&item());
                        edit.append(text);
                    }),
                    button("Remove").small().ghost().icon(Icon::Trash).on_click(move || remove.remove_queued(&item())),
                ))
                .gap(space::XS)
            }),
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
    // The positive and negative colours, faint: Breeze's backgrounds for them.
    let soft = |[r, g, b, _]: Color| [r, g, b, 0.2];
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

/// A diff's headers coloured as KSyntaxHighlighting's diff does: a hunk's `@@` line, the files'
/// `---`/`+++` and `diff` lines; the lines themselves are tinted, not coloured.
fn diff_spans(text: &str, hunk: Color, file: Color) -> Vec<zax::Span> {
    text.split_inclusive('\n')
        .map(|line| {
            if line.starts_with("@@") {
                span(line).color(hunk)
            } else if line.starts_with("+++") || line.starts_with("---") || line.starts_with("diff ") || line.starts_with("index ") {
                span(line).color(file).bold()
            } else {
                span(line)
            }
        })
        .collect()
}

/// Code's size in a row of `size`: a step smaller, 0.9 of it.
fn code_size(size: TypeSize) -> f32 {
    (size.size * 0.9).round()
}

/// How a tool, a subagent or a question is: a spinner while it
/// runs; else an icon in the text's colour, a question in the neutral colour while it waits.
fn mark<S: Fn() -> Status + 'static>(theme: &Theme, status: S) -> impl View + use<S> {
    let (text_colour, neutral) = (theme.text, theme.warning);
    switch(status, move |status| {
        let glyph = match status {
            Status::Running => return AnyView::new(spinner().size(16.0, 16.0)),
            Status::NeedsYou => return AnyView::new(icon(Icon::CircleHelp).size(16.0).color(neutral).tooltip("Waiting for you")),
            Status::Failed => Icon::CircleAlert,
            Status::Stopped => Icon::Square,
            _ => Icon::Check,
        };
        AnyView::new(icon(glyph).size(16.0).color(text_colour))
    })
}

/// A picture the agent's Markdown shows: read through the service (from the project's machine),
/// at most the row's width and 24 grid units high, never enlarged; a click opens it in the reader.
fn picture_row(win: Shared, theme: &Theme, chat: Signal<ChatRow>) -> impl View + use<> {
    let pictures = win.shown.pictures;
    let target = move || chat.with(|row| row.text.clone());
    let small = theme.type_scale.small.size;
    let reader = win.clone();
    switch(move || (target(), pictures.get()), move |(target, _)| {
        match win.picture(&target) {
            Picture::Ready(data) => {
                let tip = chat.with_untracked(|row| if row.title.is_empty() { row.text.clone() } else { row.title.clone() });
                let reader = reader.clone();
                let path = target.clone();
                AnyView::new(image(data).fit(Fit::Contain).max_height(24.0 * super::parts::GRID).radius(zax::radius::SMALL).cursor(zax::CursorShape::Pointer).on_click(move || reader.read_file(path.clone())).tooltip(tip))
            }
            Picture::Asked => AnyView::new(text(format!("Loading {target}…")).dim().size(small)),
            Picture::Problem(problem) => AnyView::new(text(format!("{target} {problem}.")).dim().size(small)),
        }
    })
}

/// A text row's menu on a right press: Copy (what is selected, across rows) and Copy message (its
/// Markdown).
fn copy_menu(win: Shared, chat: Signal<ChatRow>, content: impl View + 'static) -> impl View {
    with_cx(move |cx| {
        let clipboard = cx.clipboard();
        content.context_menu(move || {
            let (copy, whole) = (clipboard.clone(), clipboard.clone());
            let item_id = chat.with_untracked(|row| row.item.clone());
            let markdown = win.message_markdown(&item_id);
            let mut items = vec![item("Copy").icon(Icon::Copy).on_select(move || {
                copy.copy_selection();
            })];
            if let Some(markdown) = markdown {
                items.push(item("Copy message").icon(Icon::FileText).on_select(move || whole.copy(markdown.clone())));
            }
            items
        })
    })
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
///
/// In a thread on another computer the path is that computer's: it is read from there, never
/// opened here, where something else may be at it.
pub(super) fn open_path(win: &Shared, written: &str) {
    if win.open_elsewhere() {
        return win.read_file(written.to_string());
    }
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

#[cfg(test)]
mod paging {
    use kapelle_core::model::{Id, Item, ItemBody, Project};
    use kapelle_core::protocol::{Command, Event};

    use super::super::bench::{driver_with_commands, thread_in};
    use crate::shared::threads::{UiEvent, opened};

    fn messages(thread: Id, n: usize, from: usize) -> Vec<Item> {
        let body = |i: usize| ItemBody::UserMessage { text: format!("Message {i}, some words long, so that its row is a line or two.") };
        (from..from + n).map(|i| Item { id: Id::new(), thread, parent: None, created_at: i as i64, updated_at: i as i64, body: body(i) }).collect()
    }

    #[test]
    fn a_chat_with_no_room_left_draws() {
        // What stands under the chat (the composer, running work, jobs) keeps its height: in a
        // short window none is left for the chat, down to nothing.
        let dir = tempfile::tempdir().unwrap();
        let (mut d, win, _commands) = driver_with_commands(dir.path());
        let project: Project = serde_json::from_value(serde_json::json!({"id": Id::new(), "machine": Id::new(), "title": "p", "path": "/w", "createdAt": 0, "lastUsedAt": 0})).unwrap();
        let view = thread_in(project.id, "Long");
        let thread = view.thread.id;
        win.handle(UiEvent::Service(Event::Sidebar { projects: vec![project], threads: vec![view], scratch: None, here: None }));
        win.open_thread(thread);
        win.handle(opened(&win.known_open, thread, messages(thread, 50, 0), Vec::new(), false));
        for height in (20..400).rev().step_by(3) {
            d.resize(1.25, (1375, height));
            d.update();
            d.paint();
        }
    }

    #[test]
    fn a_message_gone_to_is_on_the_screen() {
        let dir = tempfile::tempdir().unwrap();
        let (mut d, win, mut commands) = driver_with_commands(dir.path());
        let project: Project = serde_json::from_value(serde_json::json!({"id": Id::new(), "machine": Id::new(), "title": "p", "path": "/w", "createdAt": 0, "lastUsedAt": 0})).unwrap();
        let view = thread_in(project.id, "Long");
        let thread = view.thread.id;
        let frames = |d: &mut zax::Driver| {
            for _ in 0..4 {
                d.update();
                d.run_timers(std::time::Instant::now());
                d.update();
                d.paint();
            }
        };
        // Where `text` begins, down the window (720 high), if it is on it.
        let shows = |d: &zax::Driver, text: &str| {
            let ui = d.ui.borrow();
            ui.find_text(text).map(|id| ui.bounds(id)).filter(|b| b.h > 0.0 && b.y >= 0.0 && b.y < 600.0).map(|b| b.y)
        };
        let words = |n: usize| format!("Message {n}, some words long, so that its row is a line or two.");
        let mut items = messages(thread, 200, 0);
        // One much higher than the window.
        items[190].body = ItemBody::AssistantMessage { text: format!("The long one\n\n{}", "Another line of it.\n\n".repeat(80)), streaming: false };
        win.handle(UiEvent::Service(Event::Sidebar { projects: vec![project], threads: vec![view], scratch: None, here: None }));
        frames(&mut d);
        let found = |at: usize| {
            win.shown.search_messages.set(true);
            win.shown.filter.set("message".into());
            win.search_messages();
            let request = std::iter::from_fn(|| commands.try_recv().ok()).filter_map(|c| if let Command::SearchMessages { request, .. } = c { Some(request) } else { None }).last().unwrap();
            win.handle(UiEvent::Service(Event::MessagesFound { request, found: vec![kapelle_core::protocol::Found { thread, item: items[at].id, line: "…".into() }] }));
            win.pick_row(kapelle_core::window::computers::Origin::Here, thread);
        };
        let mut found = found;
        // Opened there.
        found(120);
        frames(&mut d);
        win.handle(opened(&win.known_open, thread, items[50..].to_vec(), Vec::new(), true));
        frames(&mut d);
        assert!(shows(&d, &words(120)).is_some());
        // Open already, and further back than what was read.
        found(170);
        frames(&mut d);
        assert!(shows(&d, &words(170)).is_some());
        found(10);
        frames(&mut d);
        win.handle(UiEvent::Service(Event::ItemsRead { thread, items: items[..50].to_vec(), earlier: false }));
        frames(&mut d);
        assert!(shows(&d, &words(10)).is_some());
        // A long one from its beginning.
        found(190);
        frames(&mut d);
        assert!(shows(&d, "The long one").is_some_and(|y| y < 300.0), "{:?}", shows(&d, "The long one"));
    }

    #[test]
    fn a_thread_is_read_back_as_its_first_row_comes_near() {
        let dir = tempfile::tempdir().unwrap();
        let (mut d, win, mut commands) = driver_with_commands(dir.path());
        let project: Project = serde_json::from_value(serde_json::json!({"id": Id::new(), "machine": Id::new(), "title": "p", "path": "/w", "createdAt": 0, "lastUsedAt": 0})).unwrap();
        let view = thread_in(project.id, "Long");
        let thread = view.thread.id;
        // Some frames, and the time what waits for a few of them does.
        let frames = |d: &mut zax::Driver| {
            for _ in 0..2 {
                for _ in 0..4 {
                    d.update();
                    d.paint();
                }
                d.run_timers(std::time::Instant::now() + std::time::Duration::from_millis(200));
            }
        };
        let mut asked = || std::iter::from_fn(|| commands.try_recv().ok()).filter(|command| matches!(command, Command::OpenThreadEnd { .. } | Command::ReadItems { .. } | Command::OpenThread { .. })).collect::<Vec<_>>();
        win.handle(UiEvent::Service(Event::Sidebar { projects: vec![project], threads: vec![view], scratch: None, here: None }));
        win.open_thread(thread);
        assert_eq!(asked(), [Command::OpenThreadEnd { thread, rows: 150 }]);
        let items = messages(thread, 450, 0);
        win.handle(opened(&win.known_open, thread, items[300..].to_vec(), Vec::new(), true));
        frames(&mut d);
        assert_eq!(asked(), [], "the first row is far above what shows");

        // Scrolled straight to the start: the rows before are asked for, once.
        let ask = |before: usize| Command::ReadItems { thread, before: Some(items[before].id), rows: 150 };
        d.pointer_move(700.0, 300.0);
        for _ in 0..40 {
            d.scroll_jump(0.0, -2000.0);
            frames(&mut d);
        }
        assert_eq!(asked(), [ask(300)]);
        // They come in above, and the view is brought back to what it showed: the row that was
        // the first, under the line between turns it has now.
        win.handle(UiEvent::Service(Event::ItemsRead { thread, items: items[150..300].to_vec(), earlier: true }));
        frames(&mut d);
        assert_eq!(win.shown.chat.len_untracked(), 300 * 3 - 1, "a header, the text, and a line between turns, each");
        assert_eq!((asked(), win.shown.scroll_to.get_untracked()), (vec![], (1, 150 * 3, 0.0)));
        // An answer to an asking before the thread was opened anew is nothing to it.
        win.handle(UiEvent::Service(Event::ItemsRead { thread, items: messages(thread, 5, 0), earlier: false }));
        assert_eq!(win.shown.chat.len_untracked(), 300 * 3 - 1);
        // Scrolled a little at a time, they are asked for before the start is there, and what
        // shows stays by itself.
        let mut steps = 0;
        let again = loop {
            d.scroll_jump(0.0, -300.0);
            frames(&mut d);
            steps += 1;
            let asked = asked();
            if !asked.is_empty() || steps > 200 {
                break asked;
            }
        };
        assert_eq!(again, [ask(150)]);
        win.handle(UiEvent::Service(Event::ItemsRead { thread, items: items[..150].to_vec(), earlier: false }));
        frames(&mut d);
        assert_eq!(win.shown.scroll_to.get_untracked().0, 1, "not moved");
        for _ in 0..40 {
            d.scroll_jump(0.0, -2000.0);
            frames(&mut d);
        }
        assert_eq!(asked(), [], "there is nothing before them");
        assert_eq!(win.shown.chat.len_untracked(), 450 * 3 - 1);

        // An item further back than what was read: read until it is there.
        win.handle(opened(&win.known_open, thread, items[300..].to_vec(), Vec::new(), true));
        frames(&mut d);
        win.reveal(&items[10].id.to_string());
        assert_eq!(asked(), [ask(300)]);
        win.handle(UiEvent::Service(Event::ItemsRead { thread, items: items[150..300].to_vec(), earlier: true }));
        assert_eq!(asked(), [ask(150)]);
        win.handle(UiEvent::Service(Event::ItemsRead { thread, items: items[..150].to_vec(), earlier: false }));
        assert_eq!((asked(), win.shown.scroll_to.get_untracked().1), (vec![], 10 * 3), "and gone to");
    }
}
