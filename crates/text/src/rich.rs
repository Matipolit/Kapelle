//! Markdown as blocks of styled words, for the Android app to draw: read as the desktop reads it
//! (`markdown`), with nothing left for the app to know of Markdown. Places are counted in
//! UTF-16, as Kotlin counts.

use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use serde::Serialize;

use crate::markdown::{is_local, language, leads_to_a_file, looks_like_a_file, options};

/// How a stretch of words is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Style {
    Bold,
    Italic,
    Struck,
    Code,
    /// A link to the web, or to write a mail.
    Web,
    /// A link to a file on the host, as it was written.
    File,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Span {
    pub start: u32,
    pub end: u32,
    pub style: Style,
    /// Where a link goes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

/// Words, and how stretches of them are set: one inside another comes before it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Rich {
    pub text: String,
    pub spans: Vec<Span>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Block {
    /// How many lists it is inside of, an item's own not counted.
    pub depth: u8,
    pub quoted: bool,
    #[serde(flatten)]
    pub shape: Shape,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "is", rename_all = "camelCase")]
pub enum Shape {
    Heading { level: u8, text: Rich },
    Paragraph { text: Rich },
    /// `marker`: `•`, `1.`, or a task's `☑` or `☐`.
    Item { marker: String, text: Rich },
    Code { lang: String, text: String },
    /// The first row is the head.
    Table { rows: Vec<Vec<Rich>> },
    Rule,
    /// An image on the host's disk, as the Markdown addressed it.
    Image { alt: String, target: String },
}

/// The blocks of a reply, or of a Markdown file.
pub fn blocks(source: &str) -> Vec<Block> {
    read(source, " ", " ")
}

/// `around`: what is put on either side of inline code, for its background to have room;
/// `between`: what a break inside a paragraph becomes.
fn read(source: &str, around: &'static str, between: &'static str) -> Vec<Block> {
    let mut writer = Writer { around, between, ..Writer::default() };
    for event in Parser::new_ext(source, options()) {
        writer.event(event);
    }
    writer.out
}

/// The words of a message without what sets them, for a screen too small for more: a line a block,
/// broken where it was.
pub fn plain(source: &str) -> String {
    let lines = read(source, "", "\n").into_iter().filter_map(|block| {
        let line = match block.shape {
            Shape::Heading { text, .. } | Shape::Paragraph { text } => text.text,
            Shape::Item { marker, text } => format!("{marker} {}", text.text),
            Shape::Code { text, .. } => text,
            Shape::Table { rows } => rows.iter().map(|row| row.iter().map(|cell| cell.text.as_str()).collect::<Vec<_>>().join(" | ")).collect::<Vec<_>>().join("\n"),
            Shape::Rule => return None,
            Shape::Image { alt, target } => format!("[image: {}]", if alt.is_empty() { target } else { alt }),
        };
        Some(format!("{}{line}", "  ".repeat(block.depth as usize)))
    });
    lines.collect::<Vec<_>>().join("\n")
}

#[derive(Default)]
struct Writer {
    around: &'static str,
    between: &'static str,
    out: Vec<Block>,
    /// The words being written, and how many units of UTF-16 they are.
    now: Rich,
    units: u32,
    /// The styles that are open: where each began, and a link's target (`None` for one that leads
    /// nowhere).
    open: Vec<(u32, Option<(Style, Option<String>)>)>,
    /// The lists that are open, by the number of their next item.
    lists: Vec<Option<u64>>,
    /// The mark of an item that has no words yet.
    marker: Option<String>,
    quotes: u32,
    heading: Option<u8>,
    code: Option<(String, String)>,
    table: Option<Vec<Vec<Rich>>>,
    /// The image on the host's disk whose description is being read, and those found in the words.
    image: Option<(String, String)>,
    images: Vec<(String, String)>,
    /// An image was taken out from after a space or a start: the space that follows it goes too.
    closing_up: bool,
    /// Where each other image's words begin, and its address.
    others: Vec<(u32, String)>,
}

impl Writer {
    fn push(&mut self, text: &str) {
        let text = if std::mem::take(&mut self.closing_up) { text.trim_start() } else { text };
        self.now.text.push_str(text);
        self.units += text.encode_utf16().count() as u32;
    }

    fn put(&mut self, shape: Shape) {
        let inside = self.lists.len() - usize::from(matches!(shape, Shape::Item { .. }));
        self.out.push(Block { depth: inside.min(u8::MAX as usize) as u8, quoted: self.quotes > 0, shape });
    }

    fn taken(&mut self) -> Rich {
        self.units = 0;
        self.closing_up = false;
        std::mem::take(&mut self.now)
    }

    /// Ends the words being written as a block, if there are any or an item waits for some.
    fn flush(&mut self) {
        let images = std::mem::take(&mut self.images);
        let mut units = self.units;
        let mut text = self.taken();
        // Around what was taken out, or before a break that nothing follows; what is styled stays.
        let styled = text.spans.iter().map(|span| span.end).max().unwrap_or(0);
        while units > styled && let Some(last) = text.text.chars().next_back().filter(|last| last.is_whitespace()) {
            text.text.pop();
            units -= last.len_utf16() as u32;
        }
        match (self.marker.take(), self.heading.take()) {
            (Some(marker), level) => {
                if level.is_some() && units > 0 {
                    text.spans.push(Span { start: 0, end: units, style: Style::Bold, target: None });
                }
                self.put(Shape::Item { marker, text });
            }
            _ if text.text.trim().is_empty() => {}
            (None, Some(level)) => self.put(Shape::Heading { level, text }),
            (None, None) => self.put(Shape::Paragraph { text }),
        }
        for (target, alt) in images {
            self.put(Shape::Image { alt, target });
        }
    }

    fn event(&mut self, event: Event) {
        if let Some((_, alt)) = &mut self.image {
            match event {
                Event::Text(text) | Event::Code(text) => alt.push_str(&text),
                Event::End(TagEnd::Image) => {
                    let (target, alt) = self.image.take().unwrap_or_default();
                    self.images.push((target, alt.trim().to_string()));
                    self.closing_up = self.now.text.is_empty() || self.now.text.ends_with(char::is_whitespace);
                }
                _ => {}
            }
            return;
        }
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(end) => self.end(end),
            Event::Text(text) => match &mut self.code {
                Some((_, body)) => body.push_str(&text),
                None => self.push(&text),
            },
            Event::Code(code) => {
                let start = self.units;
                self.closing_up = false;
                self.push(&format!("{0}{code}{0}", self.around));
                let mut set = |style, target| self.now.spans.push(Span { start, end: self.units, style, target });
                set(Style::Code, None);
                if looks_like_a_file(&code) {
                    set(Style::File, Some(code.to_string()));
                }
            }
            // Shown as written, never interpreted.
            Event::Html(html) | Event::InlineHtml(html) => self.push(&html),
            Event::SoftBreak => self.push(self.between),
            Event::HardBreak => self.push("\n"),
            Event::Rule => {
                self.flush();
                self.put(Shape::Rule);
            }
            Event::TaskListMarker(done) => {
                let mark = if done { "☑" } else { "☐" };
                match &mut self.marker {
                    Some(marker) => *marker = mark.into(),
                    None => self.push(&format!("{mark} ")),
                }
            }
            Event::FootnoteReference(name) => self.push(&format!("[{name}]")),
            _ => {}
        }
    }

    fn start(&mut self, tag: Tag) {
        let open = |style| Some((style, None));
        match tag {
            Tag::Paragraph | Tag::HtmlBlock => self.flush_words(),
            Tag::Heading { level, .. } => {
                self.flush_words();
                self.heading = Some(level as u8);
            }
            Tag::BlockQuote(_) => {
                self.flush();
                self.quotes += 1;
            }
            Tag::CodeBlock(kind) => {
                self.flush();
                self.code = Some((language(&kind), String::new()));
            }
            Tag::List(first) => {
                self.flush();
                self.lists.push(first);
            }
            Tag::Item => {
                self.marker = Some(match self.lists.last_mut() {
                    Some(Some(number)) => {
                        *number += 1;
                        format!("{}.", *number - 1)
                    }
                    _ => "•".into(),
                });
            }
            Tag::Table(_) => {
                self.flush();
                self.table = Some(Vec::new());
            }
            Tag::TableHead | Tag::TableRow => self.table.iter_mut().for_each(|rows| rows.push(Vec::new())),
            Tag::Emphasis => self.open.push((self.units, open(Style::Italic))),
            Tag::Strong => self.open.push((self.units, open(Style::Bold))),
            Tag::Strikethrough => self.open.push((self.units, open(Style::Struck))),
            Tag::Link { dest_url, .. } => self.open.push((self.units, link(&dest_url))),
            Tag::Image { dest_url, .. } if is_local(&dest_url) => self.image = Some((dest_url.trim().to_string(), String::new())),
            Tag::Image { dest_url, .. } => {
                self.open.push((self.units, link(&dest_url)));
                self.push("[image: ");
                self.others.push((self.units, dest_url.to_string()));
            }
            _ => {}
        }
    }

    /// As `flush`, but an item goes on waiting for its words.
    fn flush_words(&mut self) {
        if !self.now.text.is_empty() {
            self.flush();
        }
    }

    fn end(&mut self, end: TagEnd) {
        match end {
            TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::HtmlBlock => self.flush(),
            TagEnd::BlockQuote(_) => {
                self.flush();
                self.quotes = self.quotes.saturating_sub(1);
            }
            TagEnd::CodeBlock => {
                if let Some((lang, mut text)) = self.code.take() {
                    if text.ends_with('\n') {
                        text.pop();
                    }
                    self.put(Shape::Code { lang, text });
                }
            }
            TagEnd::Item => self.flush(),
            TagEnd::List(_) => {
                self.lists.pop();
            }
            TagEnd::Table => {
                if let Some(rows) = self.table.take() {
                    self.put(Shape::Table { rows });
                }
            }
            TagEnd::TableCell => {
                let mut cell = self.taken();
                // An image of the host's in a cell is only named there, after its words.
                for (target, alt) in std::mem::take(&mut self.images) {
                    if !cell.text.is_empty() && !cell.text.ends_with(' ') {
                        cell.text.push(' ');
                    }
                    cell.text.push_str(&format!("[image: {}]", if alt.is_empty() { target } else { alt }));
                }
                if let Some(row) = self.table.as_mut().and_then(|rows| rows.last_mut()) {
                    row.push(cell);
                }
            }
            TagEnd::Image => {
                if let Some((start, address)) = self.others.pop() {
                    if self.units == start {
                        self.push(&address);
                    }
                    self.push("]");
                }
                self.close();
            }
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link => self.close(),
            _ => {}
        }
    }

    fn close(&mut self) {
        if let Some((start, Some((style, target)))) = self.open.pop()
            && self.units > start
        {
            self.now.spans.push(Span { start, end: self.units, style, target });
        }
    }
}

/// How a link to `target` is set: the web and mail, a file on the host (a path, or `file:`), or
/// nothing for what leads nowhere.
fn link(target: &str) -> Option<(Style, Option<String>)> {
    let style = if leads_to_a_file(target)? { Style::File } else { Style::Web };
    Some((style, Some(target.trim().to_string())))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The blocks as `depth quoted kind: text`, short to compare.
    fn shapes(source: &str) -> Vec<String> {
        blocks(source)
            .into_iter()
            .map(|block| {
                let place = format!("{}{}", if block.quoted { ">" } else { "" }, "  ".repeat(block.depth as usize));
                match block.shape {
                    Shape::Heading { level, text } => format!("{place}h{level} {}", text.text),
                    Shape::Paragraph { text } => format!("{place}{}", text.text),
                    Shape::Item { marker, text } => format!("{place}{marker} {}", text.text),
                    Shape::Code { lang, text } => format!("{place}```{lang} {text}"),
                    Shape::Table { rows } => format!("{place}| {}", rows.iter().map(|row| row.iter().map(|cell| cell.text.as_str()).collect::<Vec<_>>().join(",")).collect::<Vec<_>>().join(";")),
                    Shape::Rule => format!("{place}---"),
                    Shape::Image { alt, target } => format!("{place}![{alt}]({target})"),
                }
            })
            .collect()
    }

    /// The styled stretches of the only block of `source`, cut from its text as Kotlin would.
    fn styled(source: &str) -> Vec<(String, Style, Option<String>)> {
        let [Block { shape: Shape::Paragraph { text }, .. }] = &blocks(source)[..] else { panic!("{source}") };
        let units: Vec<u16> = text.text.encode_utf16().collect();
        text.spans.iter().map(|span| (String::from_utf16(&units[span.start as usize..span.end as usize]).unwrap(), span.style, span.target.clone())).collect()
    }

    #[test]
    fn the_blocks_of_a_reply() {
        let source = "# Plan\nSome **bold** text\nthat goes on.\n\n- one\n  more of one\n- two\n  1. nested\n\n```rust\nfn main() {}\n```\n> quoted\n\n---\n| a | b |\n|---|---|\n| 1 | 22 |\n";
        assert_eq!(shapes(source), ["h1 Plan", "Some bold text that goes on.", "• one more of one", "• two", "  1. nested", "```rust fn main() {}", ">quoted", "---", "| a,b;1,22"]);
        assert_eq!(shapes("a  \nb\\\nc"), ["a\nb\nc"]);
        assert_eq!(shapes("3. three\n4. four"), ["3. three", "4. four"]);
        assert_eq!(shapes("- [x] done\n- [ ] open"), ["☑ done", "☐ open"]);
        assert!(blocks("").is_empty());
    }

    #[test]
    fn what_is_nested_keeps_its_place() {
        assert_eq!(shapes("- one\n\n  more\n\n  ```sh\n  ls\n  ```\n- two"), ["• one", "  more", "  ```sh ls", "• two"]);
        assert_eq!(shapes("> - a\n>   - b\n>\n> c"), [">• a", ">  • b", ">c"]);
        assert_eq!(shapes("-\n  - x"), ["• ", "  • x"]);
        assert_eq!(shapes("1. # Title\n   text"), ["1. Title", "  text"]);
    }

    #[test]
    fn a_reply_half_written_is_shown_as_far_as_it_is() {
        assert_eq!(shapes("Look:\n```\npartial"), ["Look:", "``` partial"]);
        assert_eq!(shapes("so **bo"), ["so **bo"]);
        assert_eq!(shapes("| a | b |"), ["| a | b |"]);
        assert_eq!(shapes("see [the pl"), ["see [the pl"]);
        assert_eq!(shapes("- "), ["• "]);
    }

    #[test]
    fn words_are_styled_where_they_stand() {
        assert_eq!(
            styled("żółw 🐢 **bold *both*** and ~~gone~~ `code`"),
            [("both".into(), Style::Italic, None), ("bold both".into(), Style::Bold, None), ("gone".into(), Style::Struck, None), (" code ".into(), Style::Code, None)]
        );
    }

    #[test]
    fn links_say_where_they_go() {
        let web = |url: &str| Some(url.to_string());
        assert_eq!(styled("🐢 [Zażółć](https://a.org) <https://b.org>"), [("Zażółć".into(), Style::Web, web("https://a.org")), ("https://b.org".into(), Style::Web, web("https://b.org"))]);
        assert_eq!(styled("[plan](docs/a%20b.md) `src/ui.rs:42` `cargo test`"), [
            ("plan".into(), Style::File, web("docs/a%20b.md")),
            (" src/ui.rs:42 ".into(), Style::Code, None),
            (" src/ui.rs:42 ".into(), Style::File, web("src/ui.rs:42")),
            (" cargo test ".into(), Style::Code, None),
        ]);
        // What leads nowhere is only words.
        assert_eq!(styled("[x](javascript:alert) [y](#top)"), []);
    }

    #[test]
    fn images_on_the_hosts_disk_are_blocks_and_others_links() {
        assert_eq!(shapes("Before ![The plan](/d/a.png) after"), ["Before after", "![The plan](/d/a.png)"]);
        assert_eq!(shapes("Here:\n![a](a.png)\n![b](b.png)\ndone"), ["Here: done", "![a](a.png)", "![b](b.png)"]);
        assert_eq!(shapes("![a](a.png) first"), ["first", "![a](a.png)"]);
        assert_eq!(shapes("![](</d/a b.png>)"), ["![](/d/a b.png)"]);
        assert_eq!(styled("![A cat](https://a.org/c.png)"), [("[image: A cat]".into(), Style::Web, Some("https://a.org/c.png".into()))]);
        // Never fetched, and HTML is shown as written.
        assert_eq!(shapes("<img src=\"https://a.org/x\">"), ["<img src=\"https://a.org/x\">"]);
        assert_eq!(shapes("a <b>c</b>"), ["a <b>c</b>"]);
    }

    /// Compose ends the app over a span beyond its text. Each text is tried as it streams in.
    #[test]
    fn no_span_goes_beyond_its_words() {
        let sources = [
            "Saved to `shot.png` ![shot](shot.png)",
            "Saved to `shot.png`\n![shot](shot.png)\n![b](b.png)",
            "- `code` ![a](a.png)\n- **bold `x`** ![a](a.png) \n- ![a](a.png)`x`![b](b.png) y",
            "**🐢 `a` ![x](/y.png)** ~~z ![x](y.png) ~~ [l ![x](y.png)](z.md) ",
            "1. # `T` ![a](a.png)\n> _q `c` ![a](a.png)_  \n> `e`\\\n\n| `a` ![b](b.png) | ![c](c.png) `d` |\n|---|---|\n| [x](y) ![b](b.png) | ![b](https://a.org/b.png) `z` |\n",
        ];
        let within = |text: &Rich, source: &str| {
            let units = text.text.encode_utf16().count() as u32;
            assert!(text.spans.iter().all(|span| span.start < span.end && span.end <= units), "{source:?}: {text:?}");
        };
        for source in sources {
            for end in (0..=source.len()).filter(|end| source.is_char_boundary(*end)) {
                for around in [" ", ""] {
                    for block in read(&source[..end], around, " ") {
                        match block.shape {
                            Shape::Heading { text, .. } | Shape::Paragraph { text } | Shape::Item { text, .. } => within(&text, &source[..end]),
                            Shape::Table { rows } => rows.iter().flatten().for_each(|cell| within(cell, &source[..end])),
                            _ => {}
                        }
                    }
                }
            }
        }
        // The room code has around it stays.
        assert_eq!(shapes("`code` ![a](a.png)"), [" code ", "![a](a.png)"]);
        // In a table an image is named beside the words.
        assert_eq!(shapes("| see ![plan](a.png) | ![](b.png) |\n|---|---|"), ["| see [image: plan],[image: b.png]"]);
    }

    #[test]
    fn plain_words_for_a_small_screen() {
        assert_eq!(plain("run `cargo test`\nthen **stop**\n\n![Pasted image](</d/pasted/a.png>)\n[notes\\.txt](</d/attached/t/notes.txt> \"1 B\")"), "run cargo test\nthen stop\nnotes.txt\n[image: Pasted image]");
        assert_eq!(plain("## Done\n\nAll **three** `tests` pass:\n\n- one\n  - two\n\n```sh\ncargo test\n```\n| a | b |\n|---|---|\n| 1 | 2 |"), "Done\nAll three tests pass:\n• one\n  • two\ncargo test\na | b\n1 | 2");
    }
}
