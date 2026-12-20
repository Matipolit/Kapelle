//! The reader: a file the chat named, shown in place of the chat: a Markdown file as its blocks,
//! other text as code with its lines numbered, the line it was asked at marked, a picture fitted
//! to the page (zoomed with Ctrl and the wheel or Ctrl+= and Ctrl+-, moved by dragging); a file
//! that can't be shown says so, and offers another app. Mention (Ctrl+M) quotes the lines
//! selected into the message being written.

use std::rc::Rc;

use kapelle_core::markdown::code_link;
use kapelle_core::protocol::FileBody;
use kapelle_core::window::chat::RowKind;
use kapelle_core::window::reader::ReaderRow;
use zax::reactive::{effect, signal, untrack};
use zax::taffy::{Dimension, LengthPercentageAuto, Position, Rect};
use zax::{AnyView, Clipboard, Fit, Icon, ImageData, Rows, Signal, Theme, TypeSize, View, ViewExt, button, code_block, column, for_rows, icon, image, item, markdown, rich, row, scroll, separator, space, span, switch, text};

use super::chat::{Palette, code_spans, open_link, xdg_open};
use super::parts::{page_head, when, with_cx};
use super::state::{ReaderShown, Shared};

/// The width a Markdown file's column reads well at.
const COLUMN: f32 = 760.0;
/// A file larger than this is shown plain: colouring it would hold the window up.
const MOST_COLOURED: usize = 512 * 1024;
/// A notch of Ctrl+wheel, Ctrl+= or Ctrl+- zooms by this much; at most this much.
const ZOOM_STEP: f32 = 1.25;
const MOST_ZOOM: f32 = 8.0;

/// How a picture is looked at: fitted to the page, or at a zoom (logical pixels an image pixel)
/// with the image pixel at the page's middle. Kept through a reload of the same file.
#[derive(Clone, Copy, PartialEq)]
struct Look {
    fitted: bool,
    zoom: f32,
    center: (f32, f32),
}

pub fn page(win: Shared) -> impl View + use<> {
    with_cx(move |cx| page_in(cx, win))
}

fn page_in(cx: &mut zax::Cx, win: Shared) -> impl View + use<> {
    let reader = win.shown.reader;
    let clipboard = cx.clipboard();
    let scale = cx.scale();
    // A Markdown file is shown rendered until its source is asked for; it stays asked for
    // through a reload.
    let source = signal(false);
    // The picture's look, and the page's size (logical) and the picture's (pixels).
    let look = signal(Look { fitted: true, zoom: 1.0, center: (0.0, 0.0) });
    let picture_size = signal((0u32, 0u32));
    let page_size = signal((0.0f32, 0.0f32));
    {
        // Another file: fitted again; the same read again keeps its look.
        let mut seen = None;
        effect(move || {
            let path = reader.with(|shown| shown.as_ref().map(|shown| shown.path.clone()));
            if path != seen {
                seen = path;
                untrack(|| look.set(Look { fitted: true, zoom: 1.0, center: (0.0, 0.0) }));
            }
        });
    }
    let title = move || reader.with(|shown| shown.as_ref().map_or_else(String::new, |shown| shown.display.clone()));
    let is_markdown = move || reader.with(|shown| shown.as_ref().is_some_and(|shown| shown.markdown && matches!(shown.body, FileBody::Text { .. })));
    let is_text = move || reader.with(|shown| shown.as_ref().is_some_and(|shown| matches!(shown.body, FileBody::Text { .. })));
    let is_image = move || reader.with(|shown| shown.as_ref().is_some_and(|shown| matches!(shown.body, FileBody::Image { .. })));
    let local = move || reader.with(|shown| shown.as_ref().is_some_and(|shown| !shown.remote));
    let there = move || reader.with(|shown| shown.as_ref().is_some_and(|shown| shown.body != FileBody::Missing));
    let fit_zoom = move || picture_size.with(|&(w, h)| page_size.with(|&(pw, ph)| if w == 0 || h == 0 { 1.0 } else { 1.0f32.min(pw / w as f32).min(ph / h as f32) }));
    let zoom_now = move || look.with(|look| if look.fitted { fit_zoom() } else { look.zoom });
    // Zooms by `factor` about a point of the page (logical, from its corner): what is under it
    // stays under it.
    let zoom_at = move |factor: f32, at: (f32, f32)| {
        let (pw, ph) = page_size.get_untracked();
        let k = untrack(zoom_now);
        let center = look.with_untracked(|look| if look.fitted { picture_size.with_untracked(|&(w, h)| (w as f32 / 2.0, h as f32 / 2.0)) } else { look.center });
        let pixel = (center.0 + (at.0 - pw / 2.0) / k, center.1 + (at.1 - ph / 2.0) / k);
        let next = (k * factor).clamp(0.1f32.min(untrack(fit_zoom)), MOST_ZOOM);
        let center = (pixel.0 - (at.0 - pw / 2.0) / next, pixel.1 - (at.1 - ph / 2.0) / next);
        look.set(Look { fitted: false, zoom: next, center: clamped(picture_size.get_untracked(), (pw, ph), next, center) });
    };
    let middle = move || page_size.with_untracked(|&(w, h)| (w / 2.0, h / 2.0));
    let actions = {
        let reloader = win.clone();
        let mentioner = win.clone();
        let clipboard = clipboard.clone();
        row((
            when(is_markdown, move || {
                button(move || if source.get() { "Rendered" } else { "Source" }).small().ghost().icon(Icon::Code).on_click(move || source.update(|on| *on = !*on))
            }),
            // Fitted at its own size, there is nothing to toggle.
            when(move || is_image() && !(look.with(|look| look.fitted) && fit_zoom() >= 1.0), move || {
                let fitted = move || look.with(|look| look.fitted);
                button(move || if fitted() { "Actual size" } else { "Fit" })
                    .small()
                    .ghost()
                    .icon(Icon::ZoomIn)
                    .on_click(move || {
                        if fitted() {
                            zoom_at(1.0 / untrack(zoom_now), middle());
                        } else {
                            look.update(|look| look.fitted = true);
                        }
                    })
            }),
            button("Reload").small().ghost().icon(Icon::RefreshCw).on_click(move || reloader.reload_file()).tooltip("Read the file again"),
            when(local, move || button("Open in another app").small().ghost().icon(Icon::ExternalLink).enabled(there).on_click(move || open_elsewhere(reader))),
            when(is_text, move || {
                let (win, clipboard) = (mentioner.clone(), clipboard.clone());
                let draft_quotes = win.shown.quotes;
                button(move || match draft_quotes.get() {
                    0 => "Mention".to_string(),
                    n => format!("Mention ({n} in the draft)"),
                })
                .small()
                .ghost()
                .icon(Icon::Quote)
                .on_click(move || mention(&win, &clipboard, source.get_untracked()))
                .tooltip("Quote the lines selected in the message (Ctrl+M)")
            }),
        ))
        .gap(space::XS)
        .align_center()
        .padding_xy(space::L, 0.0)
        // The title gives way: the buttons keep their words on one line.
        .layout(|s| s.flex_shrink = 0.0)
    };
    let body = {
        let win = win.clone();
        let clipboard = clipboard.clone();
        switch(move || (reader.get(), source.get()), move |(shown, source)| match shown {
            Some(shown) => body(win.clone(), &clipboard, shown, source, Viewer { look, picture_size, page_size, scale, zoom_at: Rc::new(zoom_at) }),
            None => AnyView::new(column(())),
        })
    };
    // Its keys: Ctrl+M mentions; a picture's Ctrl+= (Ctrl++), Ctrl+- and Ctrl+0.
    let keys = {
        let win = win.clone();
        move |ev: &zax::KeyEvent| {
            if !ev.mods.ctrl || ev.mods.alt {
                return false;
            }
            match ev.key {
                zax::Key::Char('m') if is_text() => mention(&win, &clipboard, source.get_untracked()),
                zax::Key::Char('=' | '+') if is_image() => zoom_at(ZOOM_STEP, middle()),
                zax::Key::Char('-') if is_image() => zoom_at(1.0 / ZOOM_STEP, middle()),
                zax::Key::Char('0') if is_image() => look.update(|look| look.fitted = true),
                _ => return false,
            }
            true
        }
    };
    cx.on_key(keys);
    column((row((page_head(win, title).grow(1.0).min_width(0.0), actions)).align_center(), body.grow(1.0).min_height(0.0))).grow(1.0).min_width(0.0).min_height(0.0)
}

/// What the picture's view needs.
#[derive(Clone)]
struct Viewer {
    look: Signal<Look>,
    picture_size: Signal<(u32, u32)>,
    page_size: Signal<(f32, f32)>,
    scale: f32,
    zoom_at: Rc<dyn Fn(f32, (f32, f32))>,
}

/// The image pixel at the page's middle at zoom `k` nearest `center`: a picture larger than the
/// page shows nothing past its edges; a smaller one is centred.
fn clamped(picture: (u32, u32), page: (f32, f32), k: f32, center: (f32, f32)) -> (f32, f32) {
    zax::clamp_center(picture, page, k, center)
}

/// Quotes the lines selected (the source's, or the rendered block's) into the message being
/// written, as "> path, lines a–b", and clears the selection.
fn mention(win: &Shared, clipboard: &Clipboard, source: bool) {
    let Some(selected) = clipboard.selected() else { return };
    let Some(shown) = win.shown.reader.get_untracked() else { return };
    let (first, last) = match (&shown.body, selected.range, &selected.whole) {
        // The source: the lines the selection spans in the file.
        (FileBody::Text { text }, Some(range), Some(whole)) if !shown.markdown || source || whole == text.strip_suffix('\n').unwrap_or(text) => {
            let line_at = |at: usize| whole[..at.min(whole.len())].matches('\n').count() as u32 + 1;
            // A selection that ends at a line's very start ends on the line before.
            let end = if range.end > range.start && whole.as_bytes().get(range.end - 1) == Some(&b'\n') { range.end - 1 } else { range.end };
            (line_at(range.start), line_at(end))
        }
        // A rendered block: its lines in the file.
        _ => {
            let first_part = selected.text.lines().find(|line| !line.trim().is_empty()).unwrap_or_default().trim().to_string();
            match shown.rows.iter().find(|row| row.text.contains(&first_part) || row.source.contains(&first_part)) {
                Some(row) => (row.first_line, row.last_line),
                None => return,
            }
        }
    };
    win.append_quote(kapelle_core::files::mention(&shown.display, first.max(1), last.max(1), &selected.text));
    clipboard.clear_selection();
}

/// The file in the desktop's app for it.
fn open_elsewhere(reader: Signal<Option<ReaderShown>>) {
    if let Some(path) = reader.with_untracked(|shown| shown.as_ref().map(|shown| shown.path.clone())) {
        xdg_open(&path.to_string_lossy());
    }
}

/// What the reader shows of a file: its blocks, its text, its picture, or what's wrong.
fn body(win: Shared, clipboard: &Clipboard, shown: ReaderShown, source: bool, viewer: Viewer) -> AnyView {
    let theme = super::theme_now();
    let size = super::chat::body_size(&theme, win.shown.text_size.get_untracked());
    let path = shown.path.to_string_lossy().into_owned();
    let elsewhere = (!shown.remote).then(|| path.clone());
    match shown.body {
        FileBody::Text { .. } if shown.markdown && !source => blocks(win, clipboard, &theme, shown.rows, shown.line, size),
        FileBody::Text { text } => {
            let lang = kapelle_core::highlight::language_of(&path);
            numbered(clipboard, &theme, &text, &lang, shown.line, size)
        }
        FileBody::Image { url } => match super::state::decode_url(&url) {
            Some(data) => picture(data, viewer),
            None => says(&theme, "This isn't an image Kapelle can show", path, elsewhere),
        },
        FileBody::NotText => says(&theme, "This isn't a text file", path, elsewhere),
        FileBody::NotImage => says(&theme, "This isn't an image Kapelle can show", path, elsewhere),
        FileBody::TooLarge { bytes } => says(&theme, "This file is too large to show here", format!("{path} ({:.1} MB)", bytes as f64 / 1e6), elsewhere),
        FileBody::Missing => says(&theme, "There is no such file", path, None),
        FileBody::Unreadable { message } => says(&theme, "Couldn't read this file", message, elsewhere),
    }
}

/// A picture to look at: fitted to the page (never enlarged past its own size), or zoomed with
/// Ctrl and the wheel about the pointer; moved by dragging it (an open hand) or by the wheel.
fn picture(data: ImageData, viewer: Viewer) -> AnyView {
    let Viewer { look, picture_size, page_size, scale, zoom_at } = viewer;
    let natural = data.size();
    picture_size.set(natural);
    let fit_zoom = move || page_size.with(|&(pw, ph)| 1.0f32.min(pw / natural.0.max(1) as f32).min(ph / natural.1.max(1) as f32));
    let fit = move || {
        let (k, center) = look.with(|look| if look.fitted { (fit_zoom(), (natural.0 as f32 / 2.0, natural.1 as f32 / 2.0)) } else { (look.zoom, look.center) });
        // zax's zoom is in device pixels an image pixel.
        Fit::Zoom { zoom: k * scale, center }
    };
    let k_now = move || look.with_untracked(|look| if look.fitted { untrack(fit_zoom) } else { look.zoom });
    // Moves what shows by `d` logical pixels.
    let pan = move |d: (f32, f32)| {
        let k = k_now();
        let page = page_size.get_untracked();
        let center = look.with_untracked(|look| if look.fitted { (natural.0 as f32 / 2.0, natural.1 as f32 / 2.0) } else { look.center });
        let moved = clamped(natural, page, k, (center.0 + d.0 / k, center.1 + d.1 / k));
        look.set(Look { fitted: false, zoom: k, center: moved });
    };
    AnyView::new(
        // The picture's box is the page's: its zoom places it in there.
        column((image(data).fit(fit).layout(|s| {
            s.position = Position::Absolute;
            s.inset = Rect { left: LengthPercentageAuto::length(0.0), right: LengthPercentageAuto::length(0.0), top: LengthPercentageAuto::length(0.0), bottom: LengthPercentageAuto::length(0.0) };
            s.size = zax::taffy::Size { width: Dimension::percent(1.0), height: Dimension::percent(1.0) };
        }),))
            .grow(1.0)
            .min_width(0.0)
            .min_height(0.0)
            .clip()
            .measure(page_size)
            .cursor(zax::CursorShape::Grab)
            .on_drag(move |drag: zax::Drag| {
                if drag.phase == zax::DragPhase::Move {
                    pan((-drag.delta.0, -drag.delta.1));
                }
            })
            .on_wheel(move |wheel: zax::Wheel| {
                if wheel.mods.ctrl {
                    let notches = if wheel.notches.1 != 0.0 { -wheel.notches.1 } else { -wheel.dy / 60.0 };
                    zoom_at(ZOOM_STEP.powf(notches), (wheel.x, wheel.y));
                } else {
                    pan((wheel.dx, wheel.dy));
                }
                true
            }),
    )
}

/// A Markdown file's blocks, in a column of a width that reads well; the block the file was
/// asked at tinted and brought to the top.
fn blocks(win: Shared, clipboard: &Clipboard, theme: &Theme, rows: Vec<ReaderRow>, line: Option<u32>, size: TypeSize) -> AnyView {
    // The block the line is in, or the last before it (a blank line between blocks is in none).
    let asked = line.filter(|line| *line > 0).and_then(|line| rows.iter().rposition(|row| row.first_line <= line));
    let rows = Rows::new(rows.into_iter().enumerate());
    let mark = theme.accent_soft;
    let list = for_rows(rows, move |block| {
        let (at, kind) = block.with_untracked(|(at, row)| (*at, row.kind));
        let view = match kind {
            RowKind::Code => {
                let palette = Palette::of(&super::theme_now());
                let spans = move || block.with(|(_, row)| code_spans(&palette, &row.text, &row.lang));
                AnyView::new(code_block(move || block.with(|(_, row)| row.text.clone())).lang(move || block.with(|(_, row)| row.lang.clone())).spans(spans))
            }
            RowKind::Rule => AnyView::new(column((separator(),)).padding_xy(0.0, space::S)),
            _ => {
                let opener = win.clone();
                let palette = Palette::of(&super::theme_now());
                AnyView::new(
                    markdown(move || block.with(|(_, row)| row.source.clone()))
                        .size(size)
                        .link_for_code(code_link)
                        .highlight(move |code, lang| code_spans(&palette, code, lang))
                        .on_link(move |target| open_link(&opener, target)),
                )
            }
        };
        let tint = if Some(at) == asked { mark } else { [0.0; 4] };
        column((view,)).padding_xy(space::M, space::XS).background(tint).radius(zax::radius::SMALL)
    })
    .gap(space::XS)
    .layout(|s| {
        s.size.width = Dimension::percent(1.0);
        s.max_size.width = LengthPercentageAuto::length(COLUMN);
    });
    let control = zax::ScrollControl::new();
    if let Some(at) = asked {
        control.to_row(at, 0.0);
    }
    AnyView::new(copy_menu(clipboard, scroll(column((list,)).align_center().padding_xy(space::L, space::L)).tracked().control(control).selection_group().grow(1.0).min_width(0.0)))
}

/// Text as code, coloured by its language (`lang`, from the file's name) unless it is large: its
/// lines numbered, the line it was asked at tinted and put a third of the way down the page;
/// scrolling both ways.
fn numbered(clipboard: &Clipboard, theme: &Theme, text: &str, lang: &str, line: Option<u32>, size: TypeSize) -> AnyView {
    let text = text.strip_suffix('\n').unwrap_or(text).to_string();
    let count = text.split('\n').count();
    let digits = count.to_string().len();
    let numbers = (1..=count).map(|n| format!("{n:>digits$}")).collect::<Vec<_>>().join("\n");
    let faint = theme.text_faint;
    let numbers = rich(vec![span(numbers).mono().color(faint)]).size(size).opacity(0.6).padding_xy(space::L, 0.0);
    let spans = if text.len() > MOST_COLOURED { Vec::new() } else { code_spans(&Palette::of(theme), &text, lang).into_iter().map(|piece| piece.mono()).collect::<Vec<_>>() };
    let spans = if spans.is_empty() { vec![span(text).mono()] } else { spans };
    let code = rich(spans).size(size).selectable().padding_xy(space::S, 0.0);
    let marked = line.filter(|line| *line > 0 && (*line as usize) <= count).map(|line| space::M + (line - 1) as f32 * size.line);
    let mark = theme.accent_soft;
    let strip = when(move || marked.is_some(), move || {
        let top = marked.unwrap_or(0.0);
        column(()).background(mark).layout(move |s| {
            s.position = Position::Absolute;
            s.inset = Rect { left: LengthPercentageAuto::length(0.0), right: LengthPercentageAuto::length(0.0), top: LengthPercentageAuto::length(top), bottom: LengthPercentageAuto::auto() };
            s.size.height = Dimension::length(size.line);
        })
    });
    // Relative: the strip is placed in it.
    let content = row((strip, numbers, code)).padding_xy(0.0, space::M).layout(|s| {
        s.position = Position::Relative;
        s.min_size.width = LengthPercentageAuto::percent(1.0);
    });
    let control = zax::ScrollControl::new();
    let page = signal((0.0f32, 0.0f32));
    if let Some(top) = marked {
        // A third of the way down the page, once it is laid out.
        let control = control.clone();
        let mut done = false;
        effect(move || {
            let height = page.get().1;
            if height > 0.0 && !done {
                done = true;
                control.to_y(top - height / 3.0);
            }
        });
    }
    AnyView::new(copy_menu(clipboard, scroll(content).both().tracked().control(control).measure(page).grow(1.0).min_width(0.0)))
}

/// The reader's menu on a right press: Copy, what is selected.
fn copy_menu<V: View + 'static>(clipboard: &Clipboard, view: V) -> impl View + use<V> {
    let clipboard = clipboard.clone();
    view.context_menu(move || {
        let clipboard = clipboard.clone();
        vec![item("Copy").icon(Icon::Copy).on_select(move || {
            clipboard.copy_selection();
        })]
    })
}

/// A file that can't be shown: what's wrong, where it is, and another app to open it in.
fn says(theme: &Theme, what: &str, explanation: String, elsewhere: Option<String>) -> AnyView {
    let faint = theme.text_faint;
    let what = what.to_string();
    let open = match elsewhere {
        Some(path) => AnyView::new(button("Open in another app").on_click(move || xdg_open(&path))),
        None => AnyView::new(column(())),
    };
    AnyView::new(
        column((
            icon(Icon::File).size(32.0).color(faint),
            rich(vec![span(what).weight(600)]).size(theme.type_scale.title),
            text(explanation).dim().max_width(560.0),
            open,
        ))
        .gap(space::M)
        .align_center()
        .justify_center()
        .padding(space::XXL)
        .grow(1.0),
    )
}
