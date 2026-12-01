//! The composer's Markdown drawn as it will look (`composer_highlighter.h`,
//! a `QSyntaxHighlighter` on the text area's document): styled as
//! `kapelle_core::composer_style` reads it, with Markdown's own symbols
//! hidden off the line being edited.

use kapelle_core::composer_style;

// `probe_widths` is there for the tests.
#[cfg_attr(not(test), allow(dead_code))]
#[cxx::bridge(namespace = "kapelle")]
mod ffi {
    /// A styled stretch of the text, in UTF-16 units (`composer_style::Run`).
    struct StyleRun {
        start: u32,
        end: u32,
        flags: u16,
    }

    unsafe extern "C++" {
        include!("kapelle/src/composer_style.h");

        /// Makes `ComposerStyle` known to QML, as `import kapelle.compose`.
        fn register_composer_style();
        /// Each drawn line's width, as a `ComposerStyle` draws `text` at
        /// `point_size` with the cursor at `cursor` (-1: nowhere), after
        /// deleting `remove` characters at `at` and typing `insert` there,
        /// and then (when it is over 0) changing the size to `resize`.
        /// Makes a `QGuiApplication` if there is none.
        fn probe_widths(text: &str, cursor: i32, point_size: f64, at: i32, remove: i32, insert: &str, resize: f64) -> Vec<f64>;
    }

    extern "Rust" {
        fn composer_runs(text: &[u16]) -> Vec<StyleRun>;
    }
}

/// Before the QML that uses it is loaded.
pub fn register() {
    ffi::register_composer_style();
}

/// The text's styled stretches. Qt's text is UTF-16; a lone surrogate
/// becomes one U+FFFD, so positions still line up.
fn composer_runs(text: &[u16]) -> Vec<ffi::StyleRun> {
    composer_style::runs(&String::from_utf16_lossy(text))
        .into_iter()
        .map(|run| ffi::StyleRun { start: run.start, end: run.end, flags: run.flags })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // One test: the QGuiApplication it makes stays on its thread.
    #[test]
    fn composer_styling_in_qt() {
        let widths = |text: &str, cursor: i32| ffi::probe_widths(text, cursor, 11.0, 0, 0, "", 0.0);
        let close = |a: f64, b: f64| (a - b).abs() < 0.5;

        // Hidden symbols take no room.
        let plain = widths("ab cd", -1)[0];
        let hidden = widths("[ab](http://x) ~~cd~~", -1)[0];
        assert!(close(hidden, plain), "{hidden} against {plain}");
        // The cursor's line shows them.
        let shown = widths("[ab](http://x) ~~cd~~", 0)[0];
        assert!(shown > plain + 20.0, "{shown} against {plain}");
        // In a heading they are measured in its font.
        let heading = widths("# ab ~~cd~~", -1)[0];
        let plain_heading = widths("# ab cd", -1)[0];
        assert!(close(heading, plain_heading), "{heading} against {plain_heading}");
        // A new size keeps them hidden.
        let resized = ffi::probe_widths("~~ab~~", -1, 11.0, 0, 0, "", 18.0)[0];
        let plain_resized = ffi::probe_widths("ab", -1, 18.0, 0, 0, "", 0.0)[0];
        assert!(close(resized, plain_resized), "{resized} against {plain_resized}");
        // A fence typed above makes the lines below code…
        let before = widths("a\n~~b~~", -1)[1];
        let fenced = ffi::probe_widths("a\n~~b~~", -1, 11.0, 0, 0, "```\n", 0.0);
        assert!(fenced[2] > before * 3.0, "{} against {before}", fenced[2]);
        // …and deleting it hides their symbols again.
        let unfenced = ffi::probe_widths("```\na\n~~b~~", -1, 11.0, 0, 4, "", 0.0);
        assert!(close(unfenced[1], before), "{} against {before}", unfenced[1]);
        // Shift+Enter puts a line separator in the paragraph, not a new one:
        // with the cursor on the second line, the first hides its symbols.
        let separated = widths("~~ab~~\u{2028}~~cd~~", 7);
        let (ab, cd) = (widths("ab", -1)[0], widths("cd", -1)[0]);
        assert!(close(separated[0], ab), "{} against {ab}", separated[0]);
        assert!(separated[1] > cd + 10.0, "{} against {cd}", separated[1]);
    }
}
