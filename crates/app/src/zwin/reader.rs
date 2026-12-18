//! The reader: a file the chat named, shown in place of the chat: a Markdown file as its blocks,
//! other text as code with its lines numbered, the line it was asked at marked. A picture, which
//! zax can't draw, and a file that can't be shown say so, and offer another app.
//!
//! Other text is brought to the line asked at; in a Markdown file the block is marked only.

use kapelle_core::markdown::code_link;
use kapelle_core::protocol::FileBody;
use kapelle_core::window::chat::RowKind;
use kapelle_core::window::reader::ReaderRow;
use zax::reactive::signal;
use zax::taffy::{Dimension, LengthPercentageAuto, Position, Rect};
use zax::{AnyView, Icon, Rows, Theme, TypeSize, View, ViewExt, button, code_block, column, for_rows, icon, markdown, rich, row, scroll, separator, space, span, switch, text};

use super::chat::{Palette, code_spans, open_link, xdg_open};
use super::parts::{page_head, when};
use super::state::{ReaderShown, Shared};

/// The width a Markdown file's column reads well at.
const COLUMN: f32 = 760.0;

pub fn page(win: Shared) -> impl View + use<> {
    let reader = win.shown.reader;
    // A Markdown file is shown rendered until its source is asked for; it stays asked for
    // through a reload.
    let source = signal(false);
    let title = move || reader.with(|shown| shown.as_ref().map_or_else(String::new, |shown| shown.display.clone()));
    let is_markdown = move || reader.with(|shown| shown.as_ref().is_some_and(|shown| shown.markdown && matches!(shown.body, FileBody::Text { .. })));
    let local = move || reader.with(|shown| shown.as_ref().is_some_and(|shown| !shown.remote));
    let there = move || reader.with(|shown| shown.as_ref().is_some_and(|shown| shown.body != FileBody::Missing));
    let actions = {
        let reloader = win.clone();
        row((
            when(is_markdown, move || {
                button(move || if source.get() { "Rendered" } else { "Source" }).small().ghost().on_click(move || source.update(|on| *on = !*on))
            }),
            button("Reload").small().ghost().on_click(move || reloader.reload_file()).tooltip("Read the file again"),
            when(local, move || {
                button("Open in another app").small().ghost().enabled(there).on_click(move || open_elsewhere(reader))
            }),
        ))
        .gap(space::XS)
        .align_center()
        .padding_xy(space::L, 0.0)
    };
    let body = {
        let win = win.clone();
        switch(move || (reader.get(), source.get()), move |(shown, source)| match shown {
            Some(shown) => body(win.clone(), shown, source),
            None => AnyView::new(column(())),
        })
    };
    column((row((page_head(win, title).grow(1.0).min_width(0.0), actions)).align_center(), body.grow(1.0).min_height0().min_width(0.0))).grow(1.0).min_width(0.0)
}

/// The file in the desktop's app for it.
fn open_elsewhere(reader: zax::Signal<Option<ReaderShown>>) {
    if let Some(path) = reader.with_untracked(|shown| shown.as_ref().map(|shown| shown.path.clone())) {
        xdg_open(&path.to_string_lossy());
    }
}

/// What the reader shows of a file: its blocks, its text, or what's wrong.
fn body(win: Shared, shown: ReaderShown, source: bool) -> AnyView {
    let theme = super::theme_now();
    let size = body_size(&theme, win.shown.text_size.get_untracked());
    let path = shown.path.to_string_lossy().into_owned();
    let elsewhere = (!shown.remote).then(|| path.clone());
    match shown.body {
        FileBody::Text { .. } if shown.markdown && !source => blocks(win, &theme, shown.rows, shown.line, size),
        FileBody::Text { text } => {
            let lang = shown.path.extension().map(|ext| ext.to_string_lossy().to_lowercase()).unwrap_or_default();
            numbered(&theme, &text, &lang, shown.line, size)
        }
        FileBody::Image { .. } => says(&theme, "This window can't show pictures yet", path, elsewhere),
        FileBody::NotText => says(&theme, "This isn't a text file", path, elsewhere),
        FileBody::NotImage => says(&theme, "This isn't an image Kapelle can show", path, elsewhere),
        FileBody::TooLarge { bytes } => says(&theme, "This file is too large to show here", format!("{path} ({:.1} MB)", bytes as f64 / 1e6), elsewhere),
        FileBody::Missing => says(&theme, "There is no such file", path, None),
        FileBody::Unreadable { message } => says(&theme, "Couldn't read this file", message, elsewhere),
    }
}

/// The chat's type size: the theme's, or the one set in points.
fn body_size(theme: &Theme, text_size: u32) -> TypeSize {
    if text_size > 0 {
        let size = text_size as f32 * 4.0 / 3.0;
        TypeSize { size, line: (size * 1.5 / 4.0).round() * 4.0 }
    } else {
        theme.type_scale.body
    }
}

/// A Markdown file's blocks, in a column of a width that reads well; the block the file was
/// asked at tinted.
fn blocks(win: Shared, theme: &Theme, rows: Vec<ReaderRow>, line: Option<u32>, size: TypeSize) -> AnyView {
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
    AnyView::new(scroll(column((list,)).align_center().padding_xy(space::L, space::L)).selection_group().grow(1.0).min_width(0.0))
}

/// Text as code, coloured by its language (`lang`, the file's extension): its lines numbered, the
/// line it was asked at tinted and brought into view, a few lines from the top; scrolling both ways.
fn numbered(theme: &Theme, text: &str, lang: &str, line: Option<u32>, size: TypeSize) -> AnyView {
    let text = text.strip_suffix('\n').unwrap_or(text).to_string();
    let count = text.split('\n').count();
    let digits = count.to_string().len();
    let numbers = (1..=count).map(|n| format!("{n:>digits$}")).collect::<Vec<_>>().join("\n");
    let faint = theme.text_faint;
    let numbers = rich(vec![span(numbers).mono().color(faint)]).size(size).opacity(0.6).padding_xy(space::L, 0.0);
    let spans = code_spans(&Palette::of(theme), &text, lang).into_iter().map(|piece| piece.mono()).collect::<Vec<_>>();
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
    if let Some(top) = marked {
        // A few lines above the line, so it doesn't sit at the very top (once it is laid out).
        control.to_y(top - 4.0 * size.line);
    }
    AnyView::new(scroll(content).both().control(control).grow(1.0).min_width(0.0))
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

trait MinHeight: ViewExt {
    /// Lets it be shorter than its content in a column, for a scroll area inside to scroll.
    fn min_height0(self) -> zax::Styled<Self> {
        self.layout(|s| s.min_size.height = LengthPercentageAuto::length(0.0))
    }
}

impl<V: ViewExt> MinHeight for V {}
