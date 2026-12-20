//! A Markdown file in the reader, as rows the chat's delegates draw.

use crate::markdown::{Block, placed_blocks};
use crate::window::chat::RowKind;

/// A block of a Markdown file in the reader, with the lines it is from.
#[derive(Clone, Debug, PartialEq)]
pub struct ReaderRow {
    /// Text, Code or Rule.
    pub kind: RowKind,
    /// Text: HTML. Code: plain text.
    pub text: String,
    /// Text: the block's Markdown, for a window that draws Markdown itself.
    pub source: String,
    pub lang: String,
    pub first_line: u32,
    pub last_line: u32,
}

/// A Markdown file as the reader shows it.
pub fn reader_rows(source: &str) -> Vec<ReaderRow> {
    placed_blocks(source)
        .into_iter()
        .map(|placed| {
            let (kind, text, lang) = match placed.block {
                Block::Text { html } => (RowKind::Text, html, String::new()),
                Block::Code { lang, text } => (RowKind::Code, text, lang),
                Block::Rule => (RowKind::Rule, String::new(), String::new()),
                // Not made by `placed_blocks`.
                Block::Image { src, .. } => (RowKind::Text, src, String::new()),
            };
            let source = if kind == RowKind::Text { placed.source } else { String::new() };
            ReaderRow { kind, text, source, lang, first_line: placed.first_line, last_line: placed.last_line }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reader_rows_know_their_lines() {
        let rows = reader_rows("# T\n\npara\nmore\n\n```rs\nx\n```\n\n---\n");
        assert_eq!(
            rows.iter().map(|r| (r.kind, r.first_line, r.last_line)).collect::<Vec<_>>(),
            [(RowKind::Text, 1, 1), (RowKind::Text, 3, 4), (RowKind::Code, 6, 8), (RowKind::Rule, 10, 10)]
        );
        assert_eq!((rows[2].lang.as_str(), rows[2].text.as_str()), ("rs", "x\n"));
        assert_eq!(rows[0].text, "<h1>T</h1>");
        assert!(reader_rows("").is_empty());
    }
}
