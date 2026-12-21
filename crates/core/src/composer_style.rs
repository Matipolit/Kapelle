//! A draft's Markdown as the composer draws it: which stretches are bold,
//! code, a heading, and which characters are Markdown's own symbols, hidden
//! off the line being edited. Read by the same parser and options as the
//! sent message is (`markdown`), so the two agree.

use std::ops::Range;

use pulldown_cmark::{Event, Parser, Tag};

use crate::markdown;

/// Bold.
pub const STRONG: u16 = 1 << 0;
/// Italic.
pub const EMPHASIS: u16 = 1 << 1;
/// Struck through.
pub const STRIKE: u16 = 1 << 2;
/// Inline code.
pub const CODE: u16 = 1 << 3;
/// A link's text, an autolink, an image's alt text.
pub const LINK: u16 = 1 << 4;
/// The body of a fenced or indented code block.
pub const CODE_BLOCK: u16 = 1 << 5;
/// A symbol hidden off the cursor's line: `**`, backticks, `#`s, a link's
/// brackets and target, an escape's backslash.
pub const SYMBOL: u16 = 1 << 6;
/// A symbol always shown, dimmed: list markers, `>`, table pipes, fences.
pub const BLOCK_SYMBOL: u16 = 1 << 7;
/// A heading's level, 1 to 6, in these bits; 0 outside headings.
pub const HEADING_SHIFT: u16 = 8;
pub const HEADING_MASK: u16 = 0b111 << HEADING_SHIFT;

/// A stretch of the text with the same styling, in UTF-16 units (Qt's
/// string positions); `end` is exclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub start: u32,
    pub end: u32,
    pub flags: u16,
}

/// The text's styled stretches in UTF-16 code units (for Qt's `QString`): sorted, apart, none
/// across a line's end, none unstyled, and no two neighbours alike.
pub fn runs(source: &str) -> Vec<Run> {
    collect(source, &compute_flags(source))
}

/// The same styled stretches as UTF-8 byte ranges (for `zax::StyleRun`).
pub fn byte_runs(source: &str) -> Vec<(Range<usize>, u16)> {
    collect_bytes(source, &compute_flags(source))
}

fn compute_flags(source: &str) -> Vec<u16> {
    let mut flags = vec![0u16; source.len()];
    // What a text, code or break event stands for.
    let mut content = vec![false; source.len()];
    // Content, and symbols already claimed by an inner element.
    let mut covered = vec![false; source.len()];
    let mut open: Vec<Open> = Vec::new();
    for (event, range) in Parser::new_ext(source, markdown::options()).into_offset_iter() {
        match event {
            Event::Start(tag) => open.push(Open { adds: adds(&tag), claim: claim_of(&tag), range }),
            Event::End(_) => {
                let element = open.pop().expect("an end has its start");
                let around = inside(&open);
                claim(source, &element, around, &content, &mut covered, &mut flags);
            }
            Event::Text(_) => {
                let style = inside(&open);
                paint(&range, style, &mut flags);
                cover(&range, &mut content, &mut covered);
            }
            Event::Code(_) => {
                let style = inside(&open);
                let bytes = &source.as_bytes()[range.clone()];
                let ticks = bytes.iter().take_while(|&&b| b == b'`').count();
                let mut inner = range.start + ticks..range.end - bytes.iter().rev().take_while(|&&b| b == b'`').count();
                // One space each side is padding when both are there.
                let text = &source.as_bytes()[inner.clone()];
                if text.len() >= 2 && text[0] == b' ' && text[text.len() - 1] == b' ' && text.iter().any(|&b| b != b' ') {
                    inner = inner.start + 1..inner.end - 1;
                }
                paint(&(range.start..inner.start), style | SYMBOL, &mut flags);
                paint(&inner, style | CODE, &mut flags);
                paint(&(inner.end..range.end), style | SYMBOL, &mut flags);
                cover(&range, &mut content, &mut covered);
            }
            Event::TaskListMarker(_) | Event::Rule => {
                let style = inside(&open) | BLOCK_SYMBOL;
                for at in range.clone() {
                    if !source.as_bytes()[at].is_ascii_whitespace() {
                        flags[at] = style;
                    }
                }
                cover(&range, &mut content, &mut covered);
            }
            // HTML, breaks: content, shown as typed.
            _ => cover(&range, &mut content, &mut covered),
        }
    }
    flags
}

/// An element being read.
struct Open {
    /// What it adds to the styling of what is inside it.
    adds: u16,
    claim: Claim,
    range: Range<usize>,
}

/// What an element's own uncovered characters are.
#[derive(Clone, Copy, PartialEq)]
enum Claim {
    /// Hidden, spaces included: emphasis, links, headings.
    Inline,
    /// Hidden past the line's start (an escape's backslash); whitespace and
    /// what leads the line (a quote's `>` on its later lines) are left to
    /// the elements around.
    Paragraph,
    /// Leading the line, shown dimmed (a list's marker, a quote's `>`);
    /// further in, hidden (an escape in a tight list's item).
    Container,
    /// Shown dimmed wherever they are: fences, table pipes.
    Block,
}

fn adds(tag: &Tag) -> u16 {
    match tag {
        Tag::Strong => STRONG,
        Tag::Emphasis => EMPHASIS,
        Tag::Strikethrough => STRIKE,
        Tag::Link { .. } | Tag::Image { .. } => LINK,
        Tag::CodeBlock(_) => CODE_BLOCK,
        Tag::Heading { level, .. } => (*level as u16) << HEADING_SHIFT,
        _ => 0,
    }
}

fn claim_of(tag: &Tag) -> Claim {
    match tag {
        Tag::Strong | Tag::Emphasis | Tag::Strikethrough | Tag::Link { .. } | Tag::Image { .. } | Tag::Heading { .. } => {
            Claim::Inline
        }
        Tag::Paragraph => Claim::Paragraph,
        Tag::Item | Tag::List(_) | Tag::BlockQuote(_) => Claim::Container,
        _ => Claim::Block,
    }
}

/// The styling the open elements give what is inside them.
fn inside(open: &[Open]) -> u16 {
    open.iter().fold(0, |flags, element| flags | element.adds)
}

fn paint(range: &Range<usize>, style: u16, flags: &mut [u16]) {
    flags[range.clone()].fill(style);
}

/// `range` is content: what the text says, not how it is marked up.
fn cover(range: &Range<usize>, content: &mut [bool], covered: &mut [bool]) {
    content[range.clone()].fill(true);
    covered[range.clone()].fill(true);
}

/// An element's uncovered characters become its symbols, styled as what
/// is around it.
fn claim(source: &str, element: &Open, around: u16, content: &[bool], covered: &mut [bool], flags: &mut [u16]) {
    let bytes = source.as_bytes();
    let range = element.range.clone();
    let line_start = bytes[..range.start].iter().rposition(|&b| b == b'\n').map_or(0, |at| at + 1);
    // Nothing yet on this line but Markdown's own symbols. A paragraph's
    // first line starts past what leads it (a list's marker, a quote's `>`).
    let mut leading = element.claim != Claim::Paragraph && !content[line_start..range.start].iter().any(|&c| c);
    for at in range {
        let byte = bytes[at];
        if byte == b'\n' {
            leading = true;
            continue;
        }
        if content[at] {
            leading = false;
        }
        if covered[at] {
            continue;
        }
        let space = byte.is_ascii_whitespace();
        // An escape's backslash, whatever it is in.
        let escape = byte == b'\\' && content.get(at + 1) == Some(&true) && bytes[at + 1].is_ascii_punctuation();
        let style = match element.claim {
            _ if escape => SYMBOL,
            Claim::Inline => SYMBOL,
            Claim::Paragraph if space || leading => continue,
            Claim::Paragraph => SYMBOL,
            _ if space => continue,
            Claim::Container if leading => BLOCK_SYMBOL,
            Claim::Container => SYMBOL,
            Claim::Block => BLOCK_SYMBOL,
        };
        flags[at] = around | style;
        covered[at] = true;
    }
}

/// The byte flags as runs, in UTF-8 byte ranges.
fn collect_bytes(source: &str, flags: &[u16]) -> Vec<(Range<usize>, u16)> {
    let mut runs: Vec<(Range<usize>, u16)> = Vec::new();
    for (at, c) in source.char_indices() {
        let end = at + c.len_utf8();
        let style = if c == '\n' { 0 } else { flags[at] };
        if style != 0 {
            match runs.last_mut() {
                Some((last, f)) if last.end == at && *f == style => last.end = end,
                _ => runs.push((at..end, style)),
            }
        }
    }
    runs
}

/// The byte flags as runs, in UTF-16 units.
fn collect(source: &str, flags: &[u16]) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    let mut unit = 0u32;
    for (at, c) in source.char_indices() {
        let width = c.len_utf16() as u32;
        let style = if c == '\n' { 0 } else { flags[at] };
        if style != 0 {
            match runs.last_mut() {
                Some(last) if last.end == unit && last.flags == style => last.end += width,
                _ => runs.push(Run { start: unit, end: unit + width, flags: style }),
            }
        }
        unit += width;
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One mark per UTF-16 unit, by the first of its flags in this order.
    fn marks(source: &str) -> String {
        let units: Vec<u16> = source.encode_utf16().collect();
        let mut flags = vec![0u16; units.len()];
        for run in runs(source) {
            for unit in run.start..run.end {
                flags[unit as usize] = run.flags;
            }
        }
        units
            .iter()
            .zip(flags)
            .map(|(&unit, flags)| match () {
                _ if unit == u16::from(b'\n') => '\n',
                _ if flags & SYMBOL != 0 => 'h',
                _ if flags & BLOCK_SYMBOL != 0 => 'd',
                _ if flags & CODE_BLOCK != 0 => 'K',
                _ if flags & CODE != 0 => 'C',
                _ if flags & LINK != 0 => 'L',
                _ if flags & HEADING_MASK != 0 => char::from(b'0' + (flags >> HEADING_SHIFT) as u8),
                _ if flags & STRONG != 0 && flags & EMPHASIS != 0 => 'X',
                _ if flags & STRONG != 0 => 'B',
                _ if flags & EMPHASIS != 0 => 'I',
                _ if flags & STRIKE != 0 => 'S',
                _ => '.',
            })
            .collect()
    }

    /// The flags of one UTF-16 unit.
    fn flags_at(source: &str, unit: u32) -> u16 {
        runs(source).iter().find(|run| run.start <= unit && unit < run.end).map_or(0, |run| run.flags)
    }

    #[test]
    fn emphasis_strong_and_strike() {
        assert_eq!(marks("a **b** c"), "..hhBhh..");
        assert_eq!(marks("*i*"), "hIh");
        assert_eq!(marks("~~s~~"), "hhShh");
        assert_eq!(marks("***x***"), "hhhXhhh");
    }

    #[test]
    fn byte_runs_stay_aligned_across_multibyte_utf8() {
        let src = "1. nadużywasz być używana sens\n2. druga";
        let got: Vec<(&str, u16)> = byte_runs(src).into_iter().map(|(r, f)| (&src[r], f)).collect();
        assert_eq!(got, vec![("1.", BLOCK_SYMBOL), ("2.", BLOCK_SYMBOL)]);
    }

    #[test]
    fn inline_code_hides_its_backticks() {
        assert_eq!(marks("`x`"), "hCh");
        assert_eq!(marks("`` a`b ``"), "hhhCCChhh");
    }

    #[test]
    fn headings_hide_their_hashes_and_carry_their_level() {
        assert_eq!(marks("# T"), "hh1");
        assert_eq!(marks("### abc"), "hhhh333");
        // In a heading, emphasis and its symbols keep the level, for their size.
        assert_eq!(flags_at("# a *b*", 5), EMPHASIS | 1 << HEADING_SHIFT);
        assert_eq!(flags_at("# a *b*", 4), SYMBOL | 1 << HEADING_SHIFT);
    }

    #[test]
    fn links_show_their_text() {
        assert_eq!(marks("[t](u)"), "hLhhhh");
        assert_eq!(marks("<http://x>"), "hLLLLLLLLh");
        assert_eq!(marks("![a](p)"), "hhLhhhh");
    }

    #[test]
    fn escapes_hide_the_backslash() {
        assert_eq!(marks(r"\*x\*"), "h..h.");
    }

    #[test]
    fn block_symbols_are_dimmed() {
        assert_eq!(marks("- a"), "d..");
        assert_eq!(marks("1. a"), "dd..");
        assert_eq!(marks("> q"), "d..");
        assert_eq!(marks("- [ ] t"), "d.d.d..");
        assert_eq!(marks("---"), "ddd");
        assert_eq!(marks("|a|\n|-|"), "d.d\nddd");
        // A list item's continuation keeps its indentation unstyled.
        assert_eq!(marks("- a\n  b"), "d..\n...");
        // A quote's `>` on its paragraph's later lines is the quote's, not hidden.
        assert_eq!(marks("> a\n> b"), "d..\nd..");
        // Past the marker, an escape in a tight list's item is hidden.
        assert_eq!(marks(r"- \*a"), "d.h..");
    }

    #[test]
    fn code_blocks() {
        assert_eq!(marks("```rs\nlet x\n```"), "ddddd\nKKKKK\nddd");
        // Open while it is being typed: already code, as the chat shows it.
        assert_eq!(marks("```\nx"), "ddd\nK");
        assert_eq!(marks("    x"), "....K");
    }

    #[test]
    fn offsets_are_utf16_units() {
        assert_eq!(marks("ż **ł** 😀 *e*"), "..hhBhh....hIh");
    }

    #[test]
    fn runs_are_merged_and_never_cross_lines() {
        assert_eq!(
            runs("**ab**"),
            vec![
                Run { start: 0, end: 2, flags: SYMBOL },
                Run { start: 2, end: 4, flags: STRONG },
                Run { start: 4, end: 6, flags: SYMBOL },
            ]
        );
        let newline = 3;
        assert!(runs("**a\nb**").iter().all(|run| run.end <= newline || run.start > newline));
    }

    #[test]
    fn what_the_old_highlighting_misread_is_plain() {
        assert_eq!(marks("Question: a::b <T> x_y_z"), ".".repeat(24));
    }
}
