//! How much of a long text is shown before it is asked for whole: so many lines, a line longer
//! than `wide` letters counted as several, as an endless one would take the screen's whole height
//! many times over.

fn breaks(text: &str) -> usize {
    text.bytes().filter(|byte| *byte == b'\n').count()
}

/// Where `text`'s first `most` lines end, no longer than so many lines of `wide` letters, and how
/// many lines are left out, one shown in part among them. Line breaks at its end don't count.
pub fn cut(text: &str, most: usize, wide: usize) -> (usize, usize) {
    let all = text.trim_end_matches('\n');
    let by_lines = all.match_indices('\n').nth(most.max(1) - 1).map_or(all.len(), |(at, _)| at);
    let by_length = all.char_indices().nth(most.max(1) * wide).map_or(all.len(), |(at, _)| at);
    let end = by_lines.min(by_length);
    if end == all.len() {
        return (end, 0);
    }
    let whole = breaks(&all[..end]) + usize::from(all.as_bytes()[end] == b'\n');
    (end, breaks(all) + 1 - whole)
}

/// `cut` over `texts` under each other: where each that is shown ends, the first of them alone,
/// and how many lines are left out of them all.
pub fn cut_all<'a>(texts: impl IntoIterator<Item = &'a str>, most: usize, wide: usize) -> (Vec<usize>, usize) {
    let (mut ends, mut room, mut hidden) = (Vec::new(), most, 0);
    for text in texts {
        if room == 0 {
            hidden += breaks(text.trim_end_matches('\n')) + 1;
            continue;
        }
        let (end, left) = cut(text, room, wide);
        let shown = &text[..end];
        room = room.saturating_sub((breaks(shown) + 1).max(shown.chars().count().div_ceil(wide)));
        hidden += left;
        ends.push(end);
    }
    (ends, hidden)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_cut_by_its_lines_and_by_its_length() {
        assert_eq!(cut("a\nb\n", 40, 100), (3, 0));
        assert_eq!(cut("", 40, 100), (0, 0));
        let fifty = (1..=50).map(|n| n.to_string()).collect::<Vec<_>>().join("\n");
        let forty = (1..=40).map(|n| n.to_string()).collect::<Vec<_>>().join("\n");
        assert_eq!(cut(&fifty, 40, 100), (forty.len(), 10));
        assert_eq!(cut(&fifty, 50, 100), (fifty.len(), 0));
        // One endless line: no more of it than so many lines' worth, and the rest is a line still
        // to show. Never through the middle of a letter.
        assert_eq!(cut(&"ż".repeat(256_000), 40, 100), (2 * 4_000, 1));
        assert_eq!(cut(&"z".repeat(256_000), 10_000, 100), (256_000, 0));
        // Cut by its length right where a line ends, that line is whole.
        let line = "z".repeat(200);
        assert_eq!(cut(&format!("{line}\nb\nc"), 2, 100), (200, 2));
    }

    #[test]
    fn many_texts_are_cut_as_one_would_be() {
        assert_eq!(cut_all(["1"; 50], 40, 100), (vec![1; 40], 10));
        assert_eq!(cut_all(["1"; 50], 500, 100), (vec![1; 50], 0));
        // A long one counts as the lines it takes, and is cut within them.
        let long = "y".repeat(50_000);
        assert_eq!(cut_all(["1", long.as_str(), "", "2\n3\n"], 40, 100), (vec![1, 3_900], 4));
        assert_eq!(cut_all([], 40, 100), (vec![], 0));
    }
}
