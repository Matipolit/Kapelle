//! Markdown, as agents write it, cut into the blocks the window shows: one
//! per top-level element, so that a reply still streaming changes only its
//! last block, and each code block can be highlighted and copied by itself.
//!
//! Text blocks are a small HTML, beside the Markdown they were written as,
//! which is what the window draws. It is written here and not by pulldown's
//! own writer, which would pass raw HTML and images through: an agent
//! quoting a web page must not make Kapelle fetch anything.

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    /// Rich text: `p h1…h6 ul ol li blockquote pre code b i s a br table tr th td`.
    Text { html: String },
    /// `lang` is the fence's language, lower-cased; empty when it has none.
    Code { lang: String, text: String },
    Rule,
    /// An image on this computer's disk, as the Markdown addressed it.
    Image { src: String, alt: String },
}

/// A block and the source lines it came from, counted from 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub block: Block,
    /// The Markdown it was written as, without the blank lines after it.
    pub source: String,
    pub first_line: u32,
    pub last_line: u32,
}

/// What a link to a file starts with; the rest is the target as written,
/// percent-encoded. The reader opens these.
pub const FILE_SCHEME: &str = "kapelle-file:";

/// A bare file name in inline code is a link only with one of these
/// extensions (a path with a `/` in it always is).
pub const TEXT_EXTENSIONS: &[&str] = &[
    "md", "markdown", "txt", "rs", "toml", "json", "yaml", "yml", "qml", "py", "js", "ts", "tsx", "jsx", "c", "h", "cpp",
    "hpp", "go", "java", "kt", "sh", "css", "html", "xml", "sql", "lock", "cfg", "ini", "conf", "log", "diff", "patch",
];

/// A message's blocks. An image whose address is a path on disk is a block
/// of its own, after the text it was in.
pub fn blocks(source: &str) -> Vec<Block> {
    placed(source, true).into_iter().map(|placed| placed.block).collect()
}

/// A message's blocks, each with the Markdown it was written as (for a window that draws
/// Markdown itself).
pub fn source_blocks(source: &str) -> Vec<(Block, String)> {
    placed(source, true).into_iter().map(|placed| (placed.block, placed.source)).collect()
}

/// Where a link in inline code goes: a file's path is opened in the reader (`FILE_SCHEME`);
/// other code is no link.
pub fn code_link(code: &str) -> Option<String> {
    looks_like_a_file(code).then(|| format!("{FILE_SCHEME}{}", percent_encode(code)))
}

/// Where a link to `target`, as the Markdown wrote it, goes: the web and mail as they are, a
/// path (or `file:`) to the reader (`FILE_SCHEME`), anything else nowhere.
pub fn link_target(target: &str) -> Option<String> {
    href_for(target)
}

/// A Markdown file's blocks, for the reader: images stay links.
pub fn placed_blocks(source: &str) -> Vec<Placed> {
    placed(source, false)
}

/// What Markdown is read with, here and by the composer's styling.
pub fn options() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS
}

fn placed(source: &str, local_images: bool) -> Vec<Placed> {
    let options = options();
    let lines = Lines::new(source);
    let mut out = Vec::new();
    let mut writer = Writer { local_images, ..Writer::default() };
    // How many elements are open; 0 between top-level ones.
    let mut depth = 0usize;
    let mut span = 0..0;
    // The language and text of the top-level code block being read.
    let mut code: Option<(String, String)> = None;
    for (event, range) in Parser::new_ext(source, options).into_offset_iter() {
        match event {
            Event::Start(tag) => {
                if depth == 0 {
                    span = range;
                    if let Tag::CodeBlock(kind) = &tag {
                        code = Some((language(kind), String::new()));
                        depth = 1;
                        continue;
                    }
                }
                depth += 1;
                writer.start(tag);
            }
            Event::End(end) => {
                depth = depth.saturating_sub(1);
                if depth > 0 {
                    writer.end(end);
                    continue;
                }
                let block = match code.take() {
                    Some((lang, mut text)) => {
                        if !text.is_empty() && !text.ends_with('\n') {
                            text.push('\n');
                        }
                        Block::Code { lang, text }
                    }
                    None => {
                        writer.end(end);
                        let html = std::mem::take(&mut writer.html);
                        let images = std::mem::take(&mut writer.found);
                        if !images.is_empty() {
                            // What is left of the text, if anything, then the images.
                            if has_text(&html) {
                                out.push(lines.place(Block::Text { html }, span.clone()));
                            }
                            for (src, alt) in images {
                                out.push(lines.place(Block::Image { src, alt }, span.clone()));
                            }
                            continue;
                        }
                        Block::Text { html }
                    }
                };
                out.push(lines.place(block, span.clone()));
            }
            Event::Rule if depth == 0 => out.push(lines.place(Block::Rule, range)),
            Event::Text(text) if code.is_some() => {
                if let Some((_, body)) = &mut code {
                    body.push_str(&text);
                }
            }
            event if depth > 0 => writer.inline(event),
            _ => {}
        }
    }
    out
}

/// Whether an image's address is a file on this computer: a path, or a
/// `file://` URL. Anything with another scheme (`https:`, `data:`) isn't.
pub(crate) fn is_local(address: &str) -> bool {
    let address = address.trim();
    if let Some(rest) = address.strip_prefix("file://") {
        return !rest.is_empty();
    }
    if address.is_empty() {
        return false;
    }
    match address.split_once(':') {
        Some((scheme, _)) => {
            let is_scheme = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'));
            !is_scheme
        }
        None => true,
    }
}

/// Whether HTML has any words in it once its tags are taken out.
fn has_text(html: &str) -> bool {
    let mut inside = false;
    html.chars().any(|c| match c {
        '<' => {
            inside = true;
            false
        }
        '>' => {
            inside = false;
            false
        }
        c => !inside && !c.is_whitespace(),
    })
}

/// The first word of a fence's info string, lower-cased.
pub(crate) fn language(kind: &CodeBlockKind) -> String {
    match kind {
        CodeBlockKind::Indented => String::new(),
        CodeBlockKind::Fenced(info) => info
            .split(|c: char| c.is_whitespace() || matches!(c, ',' | '{' | ':' | ';'))
            .next()
            .unwrap_or("")
            .to_lowercase(),
    }
}

/// Where each line of the source starts.
struct Lines<'a> {
    source: &'a str,
    starts: Vec<usize>,
}

impl<'a> Lines<'a> {
    fn new(source: &'a str) -> Lines<'a> {
        let starts = std::iter::once(0).chain(source.match_indices('\n').map(|(at, _)| at + 1)).collect();
        Lines { source, starts }
    }

    /// The line `offset` is on, counted from 1.
    fn line(&self, offset: usize) -> u32 {
        self.starts.partition_point(|start| *start <= offset) as u32
    }

    fn place(&self, block: Block, span: std::ops::Range<usize>) -> Placed {
        // A span runs on over the blank lines after its element.
        let length = self.source.get(span.clone()).map_or(0, |text| text.trim_end().len());
        Placed {
            block,
            source: self.source.get(span.start..span.start + length).unwrap_or_default().to_string(),
            first_line: self.line(span.start),
            last_line: self.line(span.start + length.saturating_sub(1)),
        }
    }
}

/// Writes one text block's HTML.
#[derive(Default)]
struct Writer {
    html: String,
    /// Inside a table's first row.
    in_head: bool,
    /// For each link that is open: whether it got an `<a>`.
    links: Vec<bool>,
    /// For each image that is open: where its description starts, its
    /// address, and whether it got an `<a>`.
    images: Vec<(usize, String, bool)>,
    /// Images on disk are blocks of their own.
    local_images: bool,
    /// The image on disk being read: its address and description so far.
    local: Option<(String, String)>,
    /// The images on disk the block had, in order.
    found: Vec<(String, String)>,
}

impl Writer {
    fn start(&mut self, tag: Tag) {
        if self.local.is_some() {
            // Inside an image's description: only its words count.
            return;
        }
        match tag {
            Tag::Paragraph | Tag::HtmlBlock => self.html.push_str("<p>"),
            Tag::Heading { level, .. } => self.html.push_str(&format!("<h{}>", level as usize)),
            Tag::BlockQuote(_) => self.html.push_str("<blockquote>"),
            Tag::CodeBlock(_) => self.html.push_str("<pre>"),
            Tag::List(None) => self.html.push_str("<ul>"),
            Tag::List(Some(_)) => self.html.push_str("<ol>"),
            Tag::Item => self.html.push_str("<li>"),
            // Collapsed, or every cell's border is drawn beside its neighbour's.
            Tag::Table(_) => {
                self.html.push_str("<table border=\"1\" cellspacing=\"0\" cellpadding=\"4\" style=\"border-collapse: collapse\">");
            }
            Tag::TableHead => {
                self.in_head = true;
                self.html.push_str("<tr>");
            }
            Tag::TableRow => self.html.push_str("<tr>"),
            Tag::TableCell => self.html.push_str(if self.in_head { "<th>" } else { "<td>" }),
            Tag::Emphasis => self.html.push_str("<i>"),
            Tag::Strong => self.html.push_str("<b>"),
            Tag::Strikethrough => self.html.push_str("<s>"),
            Tag::Link { dest_url, .. } => {
                let opened = self.open_link(&dest_url);
                self.links.push(opened);
            }
            Tag::Image { dest_url, .. } if self.local_images && is_local(&dest_url) => {
                self.local = Some((dest_url.trim().to_string(), String::new()));
            }
            // Never an <img>: what draws the HTML could fetch it.
            Tag::Image { dest_url, .. } => {
                let opened = self.open_link(&dest_url);
                self.images.push((self.html.len(), dest_url.to_string(), opened));
            }
            _ => {}
        }
    }

    fn end(&mut self, end: TagEnd) {
        if let Some((src, alt)) = self.local.take() {
            if end == TagEnd::Image {
                self.found.push((src, alt.trim().to_string()));
            } else {
                self.local = Some((src, alt));
            }
            return;
        }
        match end {
            TagEnd::Paragraph => self.html.push_str("</p>"),
            TagEnd::HtmlBlock => {
                while let Some(rest) = self.html.strip_suffix("<br>") {
                    self.html.truncate(rest.len());
                }
                self.html.push_str("</p>");
            }
            TagEnd::Heading(level) => self.html.push_str(&format!("</h{}>", level as usize)),
            TagEnd::BlockQuote(_) => self.html.push_str("</blockquote>"),
            TagEnd::CodeBlock => self.html.push_str("</pre>"),
            TagEnd::List(ordered) => self.html.push_str(if ordered { "</ol>" } else { "</ul>" }),
            TagEnd::Item => self.html.push_str("</li>"),
            TagEnd::Table => self.html.push_str("</table>"),
            TagEnd::TableHead => {
                self.in_head = false;
                self.html.push_str("</tr>");
            }
            TagEnd::TableRow => self.html.push_str("</tr>"),
            TagEnd::TableCell => self.html.push_str(if self.in_head { "</th>" } else { "</td>" }),
            TagEnd::Emphasis => self.html.push_str("</i>"),
            TagEnd::Strong => self.html.push_str("</b>"),
            TagEnd::Strikethrough => self.html.push_str("</s>"),
            TagEnd::Link => {
                if self.links.pop() == Some(true) {
                    self.html.push_str("</a>");
                }
            }
            TagEnd::Image => {
                if let Some((start, address, opened)) = self.images.pop() {
                    if self.html.len() == start {
                        escape(&address, &mut self.html);
                    }
                    if opened {
                        self.html.push_str("</a>");
                    }
                }
            }
            _ => {}
        }
    }

    fn inline(&mut self, event: Event) {
        if let Some((_, alt)) = &mut self.local {
            if let Event::Text(text) | Event::Code(text) = event {
                alt.push_str(&text);
            }
            return;
        }
        match event {
            Event::Text(text) => escape(&text, &mut self.html),
            Event::Code(code) => {
                let link = looks_like_a_file(&code);
                if link {
                    self.html.push_str(&format!("<a href=\"{FILE_SCHEME}{}\">", percent_encode(&code)));
                }
                self.html.push_str("<code>");
                escape(&code, &mut self.html);
                self.html.push_str("</code>");
                if link {
                    self.html.push_str("</a>");
                }
            }
            // Shown as written, never interpreted.
            Event::InlineHtml(html) => escape(&html, &mut self.html),
            Event::Html(html) => {
                let mut escaped = String::new();
                escape(&html, &mut escaped);
                self.html.push_str(&escaped.replace('\n', "<br>"));
            }
            Event::SoftBreak => self.html.push('\n'),
            Event::HardBreak => self.html.push_str("<br>"),
            Event::Rule => self.html.push_str("<hr>"),
            // The box takes the bullet's place, by the item's class. A box
            // written after the bullet would be a second mark.
            Event::TaskListMarker(done) => match self.html.rfind("<li>") {
                Some(at) => self.html.replace_range(at..at + 4, if done { "<li class=\"checked\">" } else { "<li class=\"unchecked\">" }),
                None => self.html.push_str(if done { "☑ " } else { "☐ " }),
            },
            Event::FootnoteReference(name) => {
                self.html.push('[');
                escape(&name, &mut self.html);
                self.html.push(']');
            }
            _ => {}
        }
    }

    /// Writes the `<a>` for a link to `target`, if it leads anywhere.
    fn open_link(&mut self, target: &str) -> bool {
        let Some(href) = href_for(target) else { return false };
        self.html.push_str("<a href=\"");
        escape(&href, &mut self.html);
        self.html.push_str("\">");
        true
    }
}

/// Where a link to `target` goes: the web and mail as they are, a path (or
/// `file:`) to the reader, anything else nowhere.
fn href_for(target: &str) -> Option<String> {
    let target = target.trim();
    Some(if leads_to_a_file(target)? { format!("{FILE_SCHEME}{}", percent_encode(target)) } else { target.to_string() })
}

/// Whether a link to `target` goes to a file (a path, or `file:`) and not to the web or a mail;
/// `None` when it leads nowhere.
pub(crate) fn leads_to_a_file(target: &str) -> Option<bool> {
    let target = target.trim();
    if target.is_empty() || target.starts_with('#') {
        return None;
    }
    match scheme(target).map(str::to_ascii_lowercase).as_deref() {
        Some("http" | "https" | "mailto") => Some(false),
        Some("file") | None => Some(true),
        Some(_) => None,
    }
}

/// `https` of `https://…`. A name with a dot before the colon is a file
/// with a line (`Cargo.toml:5`), not a scheme.
fn scheme(target: &str) -> Option<&str> {
    let (name, _) = target.split_once(':')?;
    let mut chars = name.chars();
    let valid = chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-'));
    valid.then_some(name)
}

/// Whether inline code is a file's path, perhaps with `:line` or
/// `:line:column` after it: `src/ui.rs:42`, `Cargo.toml`.
pub(crate) fn looks_like_a_file(code: &str) -> bool {
    let mut path = code;
    for _ in 0..2 {
        match path.rsplit_once(':') {
            Some((before, digits)) if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) => path = before,
            _ => break,
        }
    }
    if path.is_empty() || !path.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '/' | '~' | '+' | '-')) {
        return false;
    }
    let Some((stem, extension)) = path.rsplit_once('.') else { return false };
    if stem.is_empty() || stem.ends_with('/') || extension.is_empty() || extension.len() > 8 {
        return false;
    }
    if !extension.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return false;
    }
    path.contains('/') || TEXT_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str())
}

/// Everything but letters, digits and `-._~` as `%XX`.
fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// For text and for attribute values alike.
fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The HTML of every text block, joined.
    fn text_of(blocks: &[Block]) -> String {
        blocks
            .iter()
            .filter_map(|block| match block {
                Block::Text { html } => Some(html.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn each_block_keeps_the_markdown_it_was_written_as() {
        let source = "A **bold** start.\n\n- one\n- two\n\n\n```rs\nfn f() {}\n```\n";
        let sources: Vec<String> = source_blocks(source).into_iter().map(|(_, source)| source).collect();
        assert_eq!(sources, ["A **bold** start.", "- one\n- two", "```rs\nfn f() {}\n```"]);
        assert_eq!(code_link("src/ui.rs:42").as_deref(), Some("kapelle-file:src%2Fui.rs%3A42"));
        assert_eq!(code_link("let x = 1"), None);
        assert_eq!(link_target("https://example.com").as_deref(), Some("https://example.com"));
        assert_eq!(link_target("javascript:alert(1)"), None);
    }

    #[test]
    fn one_block_per_top_level_element() {
        let b = blocks("# Title\n\npara **bold** `code`\n\n- a\n- b\n\n```rust\nfn x() {}\n```\n\n---\ntail");
        assert_eq!(b.len(), 6, "{b:?}");
        assert_eq!(b[0], Block::Text { html: "<h1>Title</h1>".into() });
        assert_eq!(b[1], Block::Text { html: "<p>para <b>bold</b> <code>code</code></p>".into() });
        assert!(matches!(&b[2], Block::Text { html } if html.starts_with("<ul>") && html.matches("<li>").count() == 2));
        assert_eq!(b[3], Block::Code { lang: "rust".into(), text: "fn x() {}\n".into() });
        assert_eq!(b[4], Block::Rule);
        assert_eq!(b[5], Block::Text { html: "<p>tail</p>".into() });
    }

    #[test]
    fn fence_info_is_reduced_to_a_language() {
        assert!(matches!(&blocks("```Rust,ignore title=x\n```")[0], Block::Code { lang, .. } if lang == "rust"));
        assert!(matches!(&blocks("```c++ {1,3}\n```")[0], Block::Code { lang, .. } if lang == "c++"));
        assert!(matches!(&blocks("```\nplain\n```")[0], Block::Code { lang, .. } if lang.is_empty()));
        assert!(matches!(&blocks("    indented\n")[0], Block::Code { lang, text } if lang.is_empty() && text == "indented\n"));
    }

    #[test]
    fn an_open_fence_is_already_code() {
        // A reply still streaming.
        assert_eq!(
            blocks("text\n\n```py\nprint(1"),
            vec![Block::Text { html: "<p>text</p>".into() }, Block::Code { lang: "py".into(), text: "print(1\n".into() }]
        );
    }

    #[test]
    fn tables_strikethrough_and_tasks() {
        let html = text_of(&blocks("| a | b |\n|---|---|\n| 1 | ~~2~~ |\n\n- [x] done\n- [ ] open"));
        assert!(html.contains("<table") && html.contains("<th>a</th>") && html.contains("<s>2</s>"), "{html}");
        assert!(html.contains("<td>1</td>"), "{html}");
        assert!(html.contains("<li class=\"checked\">done</li><li class=\"unchecked\">open</li>"), "{html}");
    }

    #[test]
    fn html_is_text_and_images_are_links() {
        let html = text_of(&blocks(
            "<img src=\"http://x/a.png\"> <b>hi</b> <script>alert(1)</script>\n\n![alt](http://x/b.png)\n\n<div>\nblock\n</div>\n\n![](http://x/c.png)",
        ));
        assert!(!html.contains("<img") && !html.contains("<script") && !html.contains("<div"), "{html}");
        assert!(html.contains("&lt;img") && html.contains("&lt;script&gt;") && html.contains("&lt;div&gt;"), "{html}");
        assert!(html.contains("<a href=\"http://x/b.png\">alt</a>"), "{html}");
        // An image with no description shows its address.
        assert!(html.contains("<a href=\"http://x/c.png\">http://x/c.png</a>"), "{html}");
    }

    #[test]
    fn images_on_disk_are_blocks_of_their_own() {
        let image = |src: &str, alt: &str| Block::Image { src: src.into(), alt: alt.into() };
        assert_eq!(blocks("![the *list*](/tmp/shot.png)"), [image("/tmp/shot.png", "the list")]);
        assert_eq!(
            blocks("Here it is: ![a](shots/a.png) and ![b](file:///tmp/b.png)\n\nAfter."),
            [
                Block::Text { html: "<p>Here it is:  and </p>".into() },
                image("shots/a.png", "a"),
                image("file:///tmp/b.png", "b"),
                Block::Text { html: "<p>After.</p>".into() },
            ]
        );
        // On the web or inline: still a link, never fetched.
        for address in ["https://x/a.png", "data:image/png;base64,AA==", "ftp://x/a.png"] {
            assert!(matches!(&blocks(&format!("![a]({address})"))[..], [Block::Text { .. }]), "{address}");
        }
        // The reader keeps them as links.
        assert!(matches!(&placed_blocks("![a](/tmp/a.png)")[..], [Placed { block: Block::Text { .. }, .. }]));
        assert!(is_local("/tmp/at 12:30.png") && is_local("a.png") && is_local("~/a.png"));
        assert!(!is_local("") && !is_local("mailto:a@b") && !is_local("file://"));
    }

    #[test]
    fn links_are_classified() {
        let html = text_of(&blocks("[a](https://a.b) [b](file:///etc/hosts) [c](javascript:alert(1)) [d](docs/plan.md)"));
        assert!(html.contains("<a href=\"https://a.b\">a</a>"), "{html}");
        assert!(html.contains("<a href=\"kapelle-file:file%3A%2F%2F%2Fetc%2Fhosts\">b</a>"), "{html}");
        assert!(html.contains("<a href=\"kapelle-file:docs%2Fplan.md\">d</a>"), "{html}");
        assert!(!html.contains("javascript:") && html.contains(" c "), "{html}");
        // A page's own anchor leads nowhere here.
        assert_eq!(text_of(&blocks("[top](#top) [m](mailto:a@b.c)")), "<p>top <a href=\"mailto:a@b.c\">m</a></p>");
        // A quote in an address can't end the attribute.
        assert!(text_of(&blocks("[q](<https://a.b/\"x>)")).contains("href=\"https://a.b/&quot;x\""));
    }

    #[test]
    fn inline_code_paths_are_file_links() {
        let html = text_of(&blocks("see `src/ui.rs:42` and `Cargo.toml`, not `self.items.len`, `foo.bar()` or `a b.rs`"));
        assert!(html.contains("<a href=\"kapelle-file:src%2Fui.rs%3A42\"><code>src/ui.rs:42</code></a>"), "{html}");
        assert!(html.contains("<a href=\"kapelle-file:Cargo.toml\"><code>Cargo.toml</code></a>"), "{html}");
        assert_eq!(html.matches("kapelle-file:").count(), 2, "{html}");
        let html = text_of(&blocks("`a/b.rs:3:14` `1.2.3` `.gitignore` `x.` `README.MD`"));
        assert!(html.contains("kapelle-file:a%2Fb.rs%3A3%3A14") && html.contains("kapelle-file:README.MD"), "{html}");
        assert_eq!(html.matches("kapelle-file:").count(), 2, "{html}");
    }

    #[test]
    fn text_is_escaped() {
        assert_eq!(blocks("a < b & c"), vec![Block::Text { html: "<p>a &lt; b &amp; c</p>".into() }]);
    }

    #[test]
    fn nested_code_stays_in_its_list() {
        let b = blocks("- item\n\n  ```sh\n  ls <x>\n  ```");
        assert_eq!(b.len(), 1, "{b:?}");
        assert!(text_of(&b).contains("<pre>ls &lt;x&gt;\n</pre>"), "{b:?}");
    }

    #[test]
    fn line_breaks_and_quotes() {
        assert_eq!(text_of(&blocks("a  \nb\nc")), "<p>a<br>b\nc</p>");
        assert_eq!(text_of(&blocks("> *q*")), "<blockquote><p><i>q</i></p></blockquote>");
        assert_eq!(text_of(&blocks("1. a\n2. b")), "<ol><li>a</li><li>b</li></ol>");
    }

    #[test]
    fn empty_and_whitespace_sources() {
        assert!(blocks("").is_empty());
        assert!(blocks(" \n\n").is_empty());
    }
}
