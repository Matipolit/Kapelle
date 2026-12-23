//! Colours for code and Markdown, a line at a time: a small lexer that knows words, strings,
//! comments and numbers, not grammar (from `kapelle_core::highlight`; this is zeditor's `src/syntax.rs`). What goes on over a line's end
//! (a block comment, some strings, a Markdown fence and the language in it) is the state it leaves
//! to the next.

use std::ops::Range;
use std::path::Path;
use std::rc::Rc;

use zax::{Color, LineStyler, SpanStyle, Theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Keyword,
    Type,
    String,
    Comment,
    Number,
}

/// A kind of string: what opens and closes it, whether `\` escapes in it, and whether it goes on
/// over a line's end (else it ends there: an apostrophe colours a line at most).
struct Quote(&'static str, &'static str, bool, bool);

struct Lang {
    name: &'static str,
    line_comments: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    /// Longer openings before those they start with.
    quotes: &'static [Quote],
    keywords: &'static [&'static str],
    types: &'static [&'static str],
    literals: &'static [&'static str],
    capitals_are_types: bool,
    /// `-` belongs to words (shell options, CSS properties).
    dashes_in_words: bool,
    any_case: bool,
}

const PLAIN: Lang = Lang { name: "Plain text", line_comments: &[], block_comment: None, quotes: &[], keywords: &[], types: &[], literals: &[], capitals_are_types: false, dashes_in_words: false, any_case: false };
const DOUBLE: Quote = Quote("\"", "\"", true, false);
const SINGLE: Quote = Quote("'", "'", true, false);
const C_LITERALS: &[&str] = &["true", "false", "null", "nullptr", "NULL", "undefined", "nil", "this", "super", "self"];
const C_KEYWORDS: &[&str] = &[
    "abstract", "async", "await", "break", "case", "catch", "class", "const", "continue", "default", "defer", "delete", "do", "else", "enum", "export", "extends", "extern", "final", "finally", "for", "from", "func", "function", "go", "goto", "if",
    "implements", "import", "in", "instanceof", "interface", "let", "namespace", "new", "of", "override", "package", "private", "protected", "public", "return", "static", "struct", "switch", "template", "throw", "throws", "try", "typedef", "typeof",
    "union", "var", "virtual", "void", "volatile", "while", "yield", "fun", "val", "when", "object", "data", "sealed", "property", "signal", "readonly", "required", "type", "auto", "using", "include", "define", "ifdef", "ifndef", "endif", "pragma", "fn",
    "range", "select", "chan", "map", "inline", "sizeof",
];
const C_TYPES: &[&str] = &["int", "long", "short", "char", "float", "double", "bool", "boolean", "string", "number", "unsigned", "signed", "size_t", "byte", "any", "unknown", "never", "real", "error", "rune", "uint", "int64", "uint64", "int32", "uint32", "u32", "i32", "f32"];

const LANGS: [Lang; 14] = [
    Lang {
        name: "Rust",
        line_comments: &["//"],
        block_comment: Some(("/*", "*/")),
        quotes: &[Quote("r##\"", "\"##", false, true), Quote("r#\"", "\"#", false, true), Quote("r\"", "\"", false, true), Quote("\"", "\"", true, true)],
        keywords: &[
            "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "static", "struct", "trait", "type",
            "unsafe", "use", "where", "while", "yield",
        ],
        types: &["bool", "char", "str", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize", "f32", "f64"],
        literals: &["true", "false", "None", "Some", "Ok", "Err", "self", "Self", "super"],
        capitals_are_types: true,
        ..PLAIN
    },
    Lang { name: "C-like", line_comments: &["//"], block_comment: Some(("/*", "*/")), quotes: &[DOUBLE, SINGLE], keywords: C_KEYWORDS, types: C_TYPES, literals: C_LITERALS, capitals_are_types: true, ..PLAIN },
    Lang { name: "JavaScript", line_comments: &["//"], block_comment: Some(("/*", "*/")), quotes: &[DOUBLE, SINGLE, Quote("`", "`", true, true)], keywords: C_KEYWORDS, types: C_TYPES, literals: C_LITERALS, capitals_are_types: true, ..PLAIN },
    Lang {
        name: "Python",
        line_comments: &["#"],
        quotes: &[Quote("\"\"\"", "\"\"\"", true, true), Quote("'''", "'''", true, true), DOUBLE, SINGLE],
        keywords: &[
            "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return",
            "try", "while", "with", "yield", "match", "case",
        ],
        types: &["int", "float", "str", "bytes", "bool", "list", "dict", "set", "tuple", "object"],
        literals: &["True", "False", "None", "self", "cls"],
        capitals_are_types: true,
        ..PLAIN
    },
    Lang {
        name: "Shell",
        line_comments: &["#"],
        quotes: &[DOUBLE, Quote("'", "'", false, false)],
        keywords: &[
            "if", "then", "else", "elif", "fi", "for", "in", "do", "done", "while", "until", "case", "esac", "function", "return", "export", "local", "set", "unset", "readonly", "source", "exit", "cd", "echo", "exec", "eval", "trap", "shift",
        ],
        literals: &["true", "false"],
        dashes_in_words: true,
        ..PLAIN
    },
    Lang { name: "TOML", line_comments: &["#"], quotes: &[Quote("\"\"\"", "\"\"\"", true, true), Quote("'''", "'''", false, true), DOUBLE, Quote("'", "'", false, false)], literals: &["true", "false"], dashes_in_words: true, ..PLAIN },
    Lang { name: "Data", line_comments: &["#", "//"], quotes: &[DOUBLE, SINGLE], literals: &["true", "false", "null", "yes", "no", "on", "off"], dashes_in_words: true, ..PLAIN },
    Lang {
        name: "SQL",
        line_comments: &["--"],
        block_comment: Some(("/*", "*/")),
        quotes: &[Quote("'", "'", false, true), DOUBLE],
        keywords: &[
            "select", "from", "where", "and", "or", "not", "insert", "into", "values", "update", "set", "delete", "create", "table", "index", "drop", "alter", "add", "join", "left", "right", "inner", "outer", "on", "as", "group", "by", "order",
            "having", "limit", "offset", "union", "distinct", "primary", "key", "foreign", "references", "default", "if", "exists", "begin", "commit", "rollback", "pragma", "with", "case", "when", "then", "else", "end", "is", "in", "like",
        ],
        types: &["integer", "int", "text", "real", "blob", "varchar", "boolean", "timestamp", "numeric"],
        literals: &["null", "true", "false"],
        any_case: true,
        ..PLAIN
    },
    Lang { name: "CSS", block_comment: Some(("/*", "*/")), quotes: &[DOUBLE, SINGLE], keywords: &["important", "media", "import", "keyframes", "from", "to"], literals: &["none", "auto", "inherit", "initial"], dashes_in_words: true, ..PLAIN },
    Lang {
        name: "Lua",
        line_comments: &["--"],
        block_comment: Some(("--[[", "]]")),
        quotes: &[Quote("[[", "]]", false, true), DOUBLE, SINGLE],
        keywords: &["and", "break", "do", "else", "elseif", "end", "for", "function", "goto", "if", "in", "local", "not", "or", "repeat", "return", "then", "until", "while"],
        literals: &["nil", "true", "false", "self"],
        ..PLAIN
    },
    Lang {
        name: "Ruby",
        line_comments: &["#"],
        quotes: &[DOUBLE, SINGLE],
        keywords: &[
            "alias", "and", "begin", "break", "case", "class", "def", "do", "else", "elsif", "end", "ensure", "for", "if", "in", "module", "next", "not", "or", "redo", "rescue", "retry", "return", "then", "undef", "unless", "until", "when", "while",
            "yield", "require", "puts",
        ],
        literals: &["nil", "true", "false", "self", "super"],
        capitals_are_types: true,
        ..PLAIN
    },
    Lang {
        name: "PHP",
        line_comments: &["//", "#"],
        block_comment: Some(("/*", "*/")),
        quotes: &[DOUBLE, SINGLE],
        keywords: C_KEYWORDS,
        types: C_TYPES,
        literals: C_LITERALS,
        capitals_are_types: true,
        ..PLAIN
    },
    Lang { name: MARKUP, block_comment: Some(("<!--", "-->")), quotes: &[Quote("\"", "\"", false, true), Quote("'", "'", false, true)], dashes_in_words: true, ..PLAIN },
    Lang { name: MARKDOWN, ..PLAIN },
];

const MARKUP: &str = "Markup";
const MARKDOWN: &str = "Markdown";

/// The language a fence's word or a file's extension (small letters) names, by its place in `LANGS`.
fn named(name: &str) -> Option<usize> {
    let lang = match name {
        "rust" | "rs" => "Rust",
        "c" | "h" | "cpp" | "c++" | "cc" | "hpp" | "cxx" | "java" | "kotlin" | "kt" | "kts" | "qml" | "swift" | "cs" | "csharp" | "dart" | "scala" | "zig" | "glsl" | "wgsl" | "hlsl" | "frag" | "vert" | "proto" => "C-like",
        "js" | "javascript" | "jsx" | "mjs" | "cjs" | "ts" | "typescript" | "tsx" | "go" | "golang" => "JavaScript",
        "python" | "py" | "python3" | "pyi" => "Python",
        "sh" | "bash" | "zsh" | "shell" | "console" | "fish" | "perl" | "pl" | "awk" | "make" | "makefile" | "mk" | "dockerfile" => "Shell",
        "toml" => "TOML",
        "json" | "jsonc" | "json5" | "yaml" | "yml" | "ini" | "cfg" | "conf" | "env" | "cmake" | "nix" | "desktop" | "service" | "properties" => "Data",
        "sql" | "sqlite" | "postgres" | "postgresql" | "mysql" => "SQL",
        "css" | "scss" | "less" => "CSS",
        "lua" => "Lua",
        "ruby" | "rb" | "rake" => "Ruby",
        "php" => "PHP",
        "html" | "htm" | "xml" | "svg" | "xhtml" | "vue" | "plist" | "ui" | "qrc" | "xsd" => MARKUP,
        "md" | "markdown" | "mkd" => MARKDOWN,
        _ => return None,
    };
    LANGS.iter().position(|l| l.name == lang)
}

/// What a file is written in, by its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Language(Option<usize>);

impl Language {
    pub fn of(path: &Path) -> Language {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        Language(named(match name.as_str() {
            "Makefile" | "makefile" | "GNUmakefile" | "Dockerfile" | "Containerfile" | ".bashrc" | ".bash_profile" | ".profile" | ".zshrc" | ".zprofile" | "PKGBUILD" | ".envrc" | ".gitignore" => "sh",
            "CMakeLists.txt" | ".gitconfig" | ".editorconfig" => "ini",
            "Gemfile" | "Rakefile" => "rb",
            "Cargo.lock" | "Pipfile" => "toml",
            _ => return Language(name.rsplit_once('.').filter(|(stem, _)| !stem.is_empty()).and_then(|(_, ext)| named(&ext.to_lowercase()))),
        }))
    }

    #[cfg(test)]
    fn name(self) -> &'static str {
        self.0.map_or(PLAIN.name, |i| LANGS[i].name)
    }


    /// What it is colours, if anything.
    pub fn styler(self, theme: &Theme) -> Option<LineStyler> {
        let lang = self.0?;
        let colors = Colors::of(theme);
        Some(Rc::new(move |line: &str, state: u32| {
            if LANGS[lang].name == MARKDOWN {
                return markdown(line, state, &colors);
            }
            let (found, state) = lex(&LANGS[lang], line, state);
            (found.into_iter().map(|(r, c)| (r, colors.span(c))).collect(), state)
        }))
    }
}

/// The chat's colours.
struct Colors {
    keyword: Color,
    kind: Color,
    string: Color,
    comment: Color,
    number: Color,
    heading: Color,
    link: Color,
}

impl Colors {
    fn of(theme: &Theme) -> Colors {
        let (l, c) = if theme.dark { (0.78, 0.11) } else { (0.50, 0.15) };
        Colors {
            keyword: zax::oklch(l, c, 300.0),
            kind: zax::oklch(l, c * 0.9, 200.0),
            string: zax::oklch(l, c, 145.0),
            comment: theme.text_faint,
            number: zax::oklch(l, c, 60.0),
            heading: theme.accent,
            link: theme.link,
        }
    }

    fn span(&self, class: Class) -> SpanStyle {
        colored(match class {
            Class::Keyword => self.keyword,
            Class::Type => self.kind,
            Class::String => self.string,
            Class::Comment => self.comment,
            Class::Number => self.number,
        })
    }
}

fn colored(color: Color) -> SpanStyle {
    SpanStyle { color: Some(color), ..SpanStyle::default() }
}

// States a line may end in.

/// In the block comment.
const COMMENT: u32 = 1;
/// In a tag of markup, outside its strings.
const TAG: u32 = 2;
/// In the string `quotes[state - QUOTE]`; with `TAG_QUOTE`, one of a tag.
const QUOTE: u32 = 3;
/// A state of a language is below this: a Markdown fence keeps its own beside it.
const STATES: u32 = 16;

/// The coloured stretches of a line that starts in `state`, in order and apart; and the state it
/// ends in.
fn lex(lang: &Lang, line: &str, state: u32) -> (Vec<(Range<usize>, Class)>, u32) {
    let markup = lang.name == MARKUP;
    let mut out: Vec<(Range<usize>, Class)> = Vec::new();
    let mut at = 0;
    let mut in_tag = state == TAG;
    // What the line before left open goes on until it closes.
    if state == COMMENT
        && let Some((_, close)) = lang.block_comment
    {
        let Some(n) = line.find(close) else {
            return (whole(line, Class::Comment), COMMENT);
        };
        at = n + close.len();
        out.push((0..at, Class::Comment));
    } else if state >= QUOTE
        && let Some(q) = lang.quotes.get((state - QUOTE) as usize)
    {
        let Some(end) = string_end(line, 0, q) else {
            return (whole(line, Class::String), state);
        };
        at = end;
        out.push((0..at, Class::String));
        in_tag = markup;
    }
    let mut before = line[..at].chars().next_back();
    while let Some(c) = line[at..].chars().next() {
        let rest = &line[at..];
        let start = at;
        let word = |c: char| c.is_alphanumeric() || c == '_' || (c == '-' && lang.dashes_in_words);
        if let Some((open, close)) = lang.block_comment
            && rest.starts_with(open)
        {
            let Some(n) = rest[open.len()..].find(close) else {
                out.push((at..line.len(), Class::Comment));
                return (out, COMMENT);
            };
            at += open.len() + n + close.len();
            out.push((start..at, Class::Comment));
        } else if lang.line_comments.iter().any(|open| rest.starts_with(open)) && !before.is_some_and(|b| if c == '#' { word(b) || b == '$' || b == '{' } else { b == ':' }) {
            // `#` in a word (`a#b`, `$#`) or `//` after `:` (a URL) is no comment.
            out.push((at..line.len(), Class::Comment));
            return (out, 0);
        } else if markup && !in_tag {
            // Outside tags all is words, but for what opens one.
            if c == '<' {
                in_tag = true;
                let name = rest[1..].strip_prefix('/').unwrap_or(&rest[1..]);
                let skip = rest.len() - name.len();
                let len = name.find(|c: char| !word(c) && c != ':' && c != '!' && c != '?').unwrap_or(name.len());
                at += skip + len;
                if len > 0 {
                    out.push((start + skip..at, Class::Keyword));
                }
            } else {
                at += rest.find('<').unwrap_or(rest.len());
            }
        } else if markup && c == '>' {
            in_tag = false;
            at += 1;
        } else if let Some(k) = lang.quotes.iter().position(|q| rest.starts_with(q.0)) {
            let q = &lang.quotes[k];
            match string_end(line, at + q.0.len(), q) {
                Some(end) => at = end,
                None => {
                    out.push((at..line.len(), Class::String));
                    return (out, if q.3 { QUOTE + k as u32 } else { 0 });
                }
            }
            out.push((start..at, Class::String));
        } else if c == '\'' && lang.name == "Rust" {
            // A character, or else a lifetime.
            let mut inside = rest[1..].chars();
            let first = inside.next();
            let len = match first {
                Some('\\') => rest[2..].char_indices().skip(1).find(|(_, c)| *c == '\'').map(|(i, _)| i + 3),
                Some(c) if inside.next() == Some('\'') => Some(2 + c.len_utf8()),
                _ => None,
            };
            at += len.unwrap_or(1);
            if len.is_some() {
                out.push((start..at, Class::String));
            }
        } else if c.is_ascii_digit() {
            at += rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '_')).unwrap_or(rest.len());
            out.push((start..at, Class::Number));
        } else if c.is_alphabetic() || c == '_' {
            at += rest.find(|c| !word(c)).unwrap_or(rest.len());
            if let Some(class) = class_of(lang, &line[start..at]) {
                out.push((start..at, class));
            }
        } else {
            at += c.len_utf8();
        }
        before = line[..at].chars().next_back();
    }
    (out, if in_tag { TAG } else { 0 })
}

fn whole(line: &str, class: Class) -> Vec<(Range<usize>, Class)> {
    if line.is_empty() { Vec::new() } else { vec![(0..line.len(), class)] }
}

fn class_of(lang: &Lang, word: &str) -> Option<Class> {
    let small = word.to_ascii_lowercase();
    let has = |list: &[&str]| list.contains(&if lang.any_case { small.as_str() } else { word });
    if has(lang.keywords) {
        Some(Class::Keyword)
    } else if has(lang.literals) {
        Some(Class::Number)
    } else if has(lang.types) || (lang.capitals_are_types && word.starts_with(char::is_uppercase) && word.contains(char::is_lowercase)) {
        Some(Class::Type)
    } else {
        None
    }
}

/// Where string `q`, open at byte `from` of `line`, ends: past what closes it.
fn string_end(line: &str, from: usize, q: &Quote) -> Option<usize> {
    let mut escaped = false;
    for (i, c) in line[from..].char_indices() {
        if escaped {
            escaped = false;
        } else if q.2 && c == '\\' {
            escaped = true;
        } else if line[from + i..].starts_with(q.1) {
            return Some(from + i + q.1.len());
        }
    }
    None
}

/// Markdown: headings, fences (coloured as what they say they hold), quotes, lists, and in a line
/// its code, bold, italic and links. A fence's state is its language and that one's own state.
fn markdown(line: &str, state: u32, colors: &Colors) -> (Vec<(Range<usize>, SpanStyle)>, u32) {
    let body = line.trim_start();
    let indent = line.len() - body.len();
    if state >= STATES {
        if body.starts_with("```") {
            return (vec![(0..line.len(), colored(colors.comment))], 0);
        }
        let lang = LANGS.get((state / STATES) as usize - 1).filter(|l| l.name != MARKDOWN);
        let Some(lang) = lang else { return (whole_span(line, colored(colors.string)), state) };
        let (found, inner) = lex(lang, line, state % STATES);
        return (found.into_iter().map(|(r, c)| (r, colors.span(c))).collect(), state / STATES * STATES + inner);
    }
    if let Some(word) = body.strip_prefix("```") {
        // One closed on its line (```a```) is code in a line.
        if !word.contains('`') {
            let lang = named(&word.split_whitespace().next().unwrap_or("").to_lowercase()).unwrap_or(LANGS.len());
            return (vec![(0..line.len(), colored(colors.comment))], (lang as u32 + 1) * STATES);
        }
    }
    let level = body.len() - body.trim_start_matches('#').len();
    if (1..=6).contains(&level) && body[level..].starts_with([' ', '\t']) {
        return (vec![(0..line.len(), SpanStyle { weight: Some(700), ..colored(colors.heading) })], 0);
    }
    if body.starts_with('>') {
        return (vec![(0..line.len(), colored(colors.comment))], 0);
    }
    let mut out = Vec::new();
    let digits = body.len() - body.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let mark = if body.starts_with(['-', '*', '+']) { 1 } else if digits > 0 && body[digits..].starts_with(['.', ')']) { digits + 1 } else { 0 };
    let mut at = indent;
    if mark > 0 && body[mark..].starts_with(' ') {
        out.push((indent..indent + mark, colored(colors.keyword)));
        at += mark;
    }
    while let Some(c) = line[at..].chars().next() {
        let rest = &line[at..];
        // `mark` around something that starts and ends with no space, all of it.
        let around = |mark: &str| {
            let inside = rest.strip_prefix(mark)?;
            let n = inside.find(mark).filter(|&n| n > 0)?;
            (!inside.starts_with(' ') && !inside[..n].ends_with(' ')).then_some(n + 2 * mark.len())
        };
        let in_word = line[..at].ends_with(char::is_alphanumeric);
        let (len, style) = if c == '\\' {
            (1 + rest[1..].chars().next().map_or(0, char::len_utf8), None)
        } else if let Some(n) = around("`") {
            (n, Some(colored(colors.string)))
        } else if let Some(n) = around("**") {
            (n, Some(SpanStyle { weight: Some(700), ..SpanStyle::default() }))
        } else if let Some(n) = around("*").or_else(|| around("_").filter(|_| !in_word)) {
            (n, Some(SpanStyle { italic: true, ..SpanStyle::default() }))
        } else if let Some(n) = link(rest).or_else(|| address(rest).filter(|_| !in_word)) {
            (n, Some(colored(colors.link)))
        } else {
            (c.len_utf8(), None)
        };
        if let Some(style) = style {
            out.push((at..at + len, style));
        }
        at += len;
    }
    (out, 0)
}

fn whole_span(line: &str, style: SpanStyle) -> Vec<(Range<usize>, SpanStyle)> {
    if line.is_empty() { Vec::new() } else { vec![(0..line.len(), style)] }
}

/// How long the `[words](where)` that `s` starts with is.
fn link(s: &str) -> Option<usize> {
    let words = s.strip_prefix('[')?.find("](")?;
    let to = s[words + 3..].find(')')?;
    Some(words + 3 + to + 1)
}

/// How long the web address that `s` starts with is.
fn address(s: &str) -> Option<usize> {
    if !s.starts_with("https://") && !s.starts_with("http://") {
        return None;
    }
    let end = s.find(|c: char| c.is_whitespace() || "<>\"`".contains(c)).unwrap_or(s.len());
    Some(s[..end].trim_end_matches(['.', ',', ')', ';', ':']).len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The coloured stretches of `code`, line by line, each line from the state the one before left.
    fn found<'a>(name: &str, code: &'a str) -> Vec<(&'a str, Class)> {
        let lang = &LANGS[named(name).unwrap()];
        let (mut state, mut out) = (0, Vec::new());
        for line in code.split('\n') {
            let (spans, next) = lex(lang, line, state);
            let mut at = 0;
            for (r, _) in &spans {
                assert!(r.start >= at && r.end > r.start && r.end <= line.len(), "{spans:?} in {line:?}");
                at = r.end;
            }
            out.extend(spans.into_iter().map(|(r, c)| (&line[r], c)));
            assert!(next < STATES);
            state = next;
        }
        out
    }

    use Class::*;

    #[test]
    fn rust() {
        let code = "fn a<'b>(c: &'b str) { let x: u32 = 42; // note\n\"one\ntwo\\\"\"; '\"'; '\\n'; Vec::new() }";
        assert_eq!(
            found("rs", code),
            [("fn", Keyword), ("str", Type), ("let", Keyword), ("u32", Type), ("42", Number), ("// note", Comment), ("\"one", String), ("two\\\"\"", String), ("'\"'", String), ("'\\n'", String), ("Vec", Type)]
        );
        assert_eq!(found("rs", "r#\"a \" b\nc\"# 1"), [("r#\"a \" b", String), ("c\"#", String), ("1", Number)]);
        assert_eq!(found("rs", "/* a\nb */ 1 /* c */"), [("/* a", Comment), ("b */", Comment), ("1", Number), ("/* c */", Comment)]);
    }

    #[test]
    fn strings_that_dont_close_colour_their_line_alone() {
        assert_eq!(found("sh", "echo don't\necho 1"), [("echo", Keyword), ("'t", String), ("echo", Keyword), ("1", Number)]);
        assert_eq!(found("py", "x = '''a\n\nb''' + 'c"), [("'''a", String), ("b'''", String), ("'c", String)]);
        assert_eq!(found("js", "`a\nb` null"), [("`a", String), ("b`", String), ("null", Number)]);
    }

    #[test]
    fn comments_need_their_place() {
        assert_eq!(found("sh", "a#b $# # yes"), [("# yes", Comment)]);
        assert_eq!(found("js", "https://a.b // yes"), [("// yes", Comment)]);
        assert_eq!(found("sql", "SELECT a -- b"), [("SELECT", Keyword), ("-- b", Comment)]);
    }

    #[test]
    fn markup_colours_tags_not_words() {
        assert_eq!(found("html", "<a href=\"x\">don't</a> \"b\"\n<!-- c\n-->"), [("a", Keyword), ("\"x\"", String), ("a", Keyword), ("<!-- c", Comment), ("-->", Comment)]);
        assert_eq!(found("html", "<a\n  b='c\nd' e>f"), [("a", Keyword), ("'c", String), ("d'", String)]);
    }

    #[test]
    fn markdown_and_what_its_fences_hold() {
        let theme = Theme::default();
        let colors = Colors::of(&theme);
        let styler = Language::of(Path::new("a.md")).styler(&theme).unwrap();
        let (mut state, mut out) = (0, Vec::new());
        for line in "# Title\n- a `b` **c** [d](e)\n```rust\nlet x; /*\n*/ 1\n```\n1. snake_case_word\nplain 2 * 3 * 4".split('\n') {
            let (spans, next) = styler(line, state);
            out.extend(spans.into_iter().map(|(r, s)| (line[r].to_owned(), s.color, s.weight)));
            state = next;
        }
        let of = |s: &str| out.iter().find(|(t, ..)| t == s).unwrap_or_else(|| panic!("{s} in {out:?}"));
        assert_eq!((of("# Title").1, of("# Title").2), (Some(colors.heading), Some(700)));
        assert_eq!(of("`b`").1, Some(colors.string));
        assert_eq!(of("**c**").2, Some(700));
        assert_eq!(of("[d](e)").1, Some(colors.link));
        assert_eq!(of("let").1, Some(colors.keyword));
        assert_eq!(of("*/").1, Some(colors.comment));
        assert_eq!(of("1").1, Some(colors.number));
        assert_eq!(state, 0);
        assert_eq!(out.last().unwrap().0, "1.", "nothing in the last lines");
    }

    #[test]
    fn anything_at_all_is_coloured_within_its_lines() {
        let bits = ["\"", "'", "`", "r#\"", "\"#", "/*", "*/", "<", ">", "é", "\\", "1", "a", " ", "#", "**", "_", "[", "](", ")", "```", "--", "[[", "]]", "<!--", "-->"];
        let mut n = 1u64;
        let theme = Theme::default();
        for (lang, Lang { name, .. }) in LANGS.iter().enumerate() {
            let styler = Language(Some(lang)).styler(&theme).unwrap();
            let mut state = 0;
            for _ in 0..400 {
                let line: std::string::String = (0..8).map(|_| {
                    n = n.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
                    bits[(n >> 33) as usize % bits.len()]
                }).collect();
                let (spans, next) = styler(&line, state);
                assert!(spans.iter().all(|(r, _)| line.get(r.clone()).is_some_and(|s| !s.is_empty())), "{name}: {spans:?} in {line:?}");
                state = next;
            }
        }
    }

    #[test]
    fn a_name_says_its_language() {
        for (name, lang) in [("a/Makefile", "Shell"), ("b.RS", "Rust"), (".bashrc", "Shell"), ("README", "Plain text"), ("notes.txt", "Plain text"), ("x.md", "Markdown"), (".rs", "Plain text")] {
            assert_eq!(Language::of(Path::new(name)).name(), lang, "{name}");
        }
    }
}
