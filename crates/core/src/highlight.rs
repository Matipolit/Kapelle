//! Code coloured by what each stretch is (a keyword, a string, a comment), for a window that
//! draws code itself: a small lexer per family of languages, by the fence's language. It knows
//! words, strings, comments and numbers, not grammar: fast enough to run again on every streamed
//! piece of a code block, and wrong only in ways that colour a little less.

use std::ops::Range;

/// What a stretch of code is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Keyword,
    /// A type's name: a language's own, or a capitalised word where those are types.
    Type,
    String,
    Comment,
    Number,
    /// `true`, `false`, `null`, `None` and the like.
    Literal,
}

/// How a language is read.
struct Lang {
    line_comments: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    /// Quotes that open and close a string; strings may hold `\`-escapes.
    quotes: &'static [char],
    keywords: &'static [&'static str],
    types: &'static [&'static str],
    literals: &'static [&'static str],
    /// A capitalised word is a type's name.
    capitals_are_types: bool,
    /// `-` belongs to words (shell options, CSS properties).
    dashes_in_words: bool,
}

const C_LIKE_LITERALS: &[&str] = &["true", "false", "null", "nullptr", "NULL", "undefined", "nil", "None", "Some", "Ok", "Err", "self", "Self", "this", "super"];

const RUST: Lang = Lang {
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    quotes: &['"'],
    keywords: &[
        "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "static",
        "struct", "trait", "type", "unsafe", "use", "where", "while", "yield",
    ],
    types: &["bool", "char", "str", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize", "f32", "f64", "String", "Vec", "Option", "Result", "Box", "Rc", "Arc"],
    literals: C_LIKE_LITERALS,
    capitals_are_types: true,
    dashes_in_words: false,
};

const C_FAMILY: Lang = Lang {
    line_comments: &["//"],
    block_comment: Some(("/*", "*/")),
    quotes: &['"', '\'', '`'],
    keywords: &[
        "abstract", "async", "await", "break", "case", "catch", "class", "const", "continue", "default", "defer", "delete", "do", "else", "enum", "export", "extends", "final", "finally", "for", "from", "func", "function",
        "go", "if", "implements", "import", "in", "instanceof", "interface", "let", "namespace", "new", "of", "override", "package", "private", "protected", "public", "return", "static", "struct", "switch",
        "template", "throw", "throws", "try", "typedef", "typeof", "var", "virtual", "void", "while", "yield", "fun", "val", "when", "object", "data", "sealed", "property", "signal", "readonly", "required",
        "alias", "type", "auto", "using", "include", "define", "ifdef", "ifndef", "endif", "pragma",
    ],
    types: &["int", "long", "short", "char", "float", "double", "bool", "boolean", "string", "number", "unsigned", "signed", "size_t", "byte", "any", "unknown", "never", "real", "var", "error", "rune", "uint", "int64", "uint64", "int32", "uint32"],
    literals: C_LIKE_LITERALS,
    capitals_are_types: true,
    dashes_in_words: false,
};

const PYTHON: Lang = Lang {
    line_comments: &["#"],
    block_comment: None,
    quotes: &['"', '\''],
    keywords: &[
        "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is", "lambda", "nonlocal", "not", "or",
        "pass", "raise", "return", "try", "while", "with", "yield", "match", "case",
    ],
    types: &["int", "float", "str", "bytes", "bool", "list", "dict", "set", "tuple", "object"],
    literals: &["True", "False", "None", "self", "cls"],
    capitals_are_types: true,
    dashes_in_words: false,
};

const SHELL: Lang = Lang {
    line_comments: &["#"],
    block_comment: None,
    quotes: &['"', '\''],
    keywords: &["if", "then", "else", "elif", "fi", "for", "in", "do", "done", "while", "until", "case", "esac", "function", "return", "export", "local", "set", "unset", "readonly", "source", "exit", "cd", "echo", "exec", "eval", "trap", "shift"],
    types: &[],
    literals: &["true", "false"],
    capitals_are_types: false,
    dashes_in_words: true,
};

const DATA: Lang = Lang {
    line_comments: &["#", "//"],
    block_comment: None,
    quotes: &['"', '\''],
    keywords: &[],
    types: &[],
    literals: &["true", "false", "null", "yes", "no", "on", "off", "~"],
    capitals_are_types: false,
    dashes_in_words: true,
};

const SQL: Lang = Lang {
    line_comments: &["--"],
    block_comment: Some(("/*", "*/")),
    quotes: &['\'', '"'],
    keywords: &[
        "select", "from", "where", "and", "or", "not", "insert", "into", "values", "update", "set", "delete", "create", "table", "index", "drop", "alter", "add", "join", "left", "right", "inner", "outer", "on", "as",
        "group", "by", "order", "having", "limit", "offset", "union", "distinct", "primary", "key", "foreign", "references", "default", "if", "exists", "begin", "commit", "rollback", "pragma", "with", "case", "when",
        "then", "else", "end", "is", "in", "like",
    ],
    types: &["integer", "int", "text", "real", "blob", "varchar", "boolean", "timestamp", "numeric"],
    literals: &["null", "true", "false"],
    capitals_are_types: false,
    dashes_in_words: false,
};

const CSS: Lang = Lang {
    line_comments: &[],
    block_comment: Some(("/*", "*/")),
    quotes: &['"', '\''],
    keywords: &["important", "media", "import", "keyframes", "from", "to"],
    types: &[],
    literals: &["none", "auto", "inherit", "initial"],
    capitals_are_types: false,
    dashes_in_words: true,
};

const LUA: Lang = Lang {
    line_comments: &["--"],
    block_comment: Some(("--[[", "]]")),
    quotes: &['"', '\''],
    keywords: &["and", "break", "do", "else", "elseif", "end", "for", "function", "goto", "if", "in", "local", "not", "or", "repeat", "return", "then", "until", "while"],
    types: &[],
    literals: &["nil", "true", "false", "self"],
    capitals_are_types: false,
    dashes_in_words: false,
};

const RUBY: Lang = Lang {
    line_comments: &["#"],
    block_comment: Some(("=begin", "=end")),
    quotes: &['"', '\''],
    keywords: &[
        "alias", "and", "begin", "break", "case", "class", "def", "defined?", "do", "else", "elsif", "end", "ensure", "for", "if", "in", "module", "next", "not", "or", "redo", "rescue", "retry", "return", "then",
        "undef", "unless", "until", "when", "while", "yield", "require", "attr_reader", "attr_accessor", "puts",
    ],
    types: &[],
    literals: &["nil", "true", "false", "self", "super"],
    capitals_are_types: true,
    dashes_in_words: false,
};

const PHP: Lang = Lang {
    line_comments: &["//", "#"],
    block_comment: Some(("/*", "*/")),
    quotes: &['"', '\''],
    keywords: &[
        "abstract", "and", "as", "break", "case", "catch", "class", "const", "continue", "default", "do", "echo", "else", "elseif", "extends", "final", "finally", "fn", "for", "foreach", "function", "global", "if",
        "implements", "include", "interface", "match", "namespace", "new", "or", "private", "protected", "public", "require", "return", "static", "switch", "throw", "trait", "try", "use", "var", "while", "yield",
    ],
    types: &["int", "float", "string", "bool", "array", "void", "mixed", "object"],
    literals: &["null", "true", "false", "NULL", "TRUE", "FALSE", "self", "parent", "this"],
    capitals_are_types: true,
    dashes_in_words: false,
};

/// Markup (HTML, XML, SVG): its comments and its attributes' values.
const MARKUP: Lang = Lang {
    line_comments: &[],
    block_comment: Some(("<!--", "-->")),
    quotes: &['"', '\''],
    keywords: &[],
    types: &[],
    literals: &[],
    capitals_are_types: false,
    dashes_in_words: true,
};

/// How a fence's language is read; `None` for one this doesn't know (shown plain).
fn lang(name: &str) -> Option<&'static Lang> {
    Some(match name {
        "rust" | "rs" => &RUST,
        "c" | "h" | "cpp" | "c++" | "cc" | "hpp" | "cxx" | "go" | "golang" | "java" | "kotlin" | "kt" | "kts" | "js" | "javascript" | "jsx" | "mjs" | "ts" | "typescript" | "tsx" | "qml" | "swift" | "cs"
        | "csharp" | "dart" | "scala" | "zig" | "glsl" | "wgsl" | "hlsl" | "proto" => &C_FAMILY,
        "python" | "py" | "python3" => &PYTHON,
        "sh" | "bash" | "zsh" | "shell" | "console" | "fish" | "ps1" | "powershell" => &SHELL,
        "json" | "jsonc" | "json5" | "toml" | "yaml" | "yml" | "ini" | "cfg" | "conf" | "env" | "dockerfile" | "make" | "makefile" | "cmake" | "nix" => &DATA,
        "sql" | "sqlite" | "postgres" | "postgresql" | "mysql" => &SQL,
        "css" | "scss" | "less" => &CSS,
        "lua" => &LUA,
        "ruby" | "rb" | "gemfile" | "rake" => &RUBY,
        "php" => &PHP,
        "html" | "htm" | "xml" | "svg" | "xhtml" | "vue" | "plist" | "ui" | "qrc" | "xsd" | "kcfg" => &MARKUP,
        "perl" | "pl" | "r" | "awk" | "tcl" | "properties" => &SHELL,
        _ => return None,
    })
}

/// The language a file is in, as `highlight` names it, by its name as KSyntaxHighlighting goes by
/// it: a few whole names (`Makefile`, `Dockerfile`, `.bashrc`), else its extension, lower-cased.
pub fn language_of(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    let whole = match name {
        "Makefile" | "makefile" | "GNUmakefile" => Some("make"),
        "Dockerfile" | "Containerfile" => Some("dockerfile"),
        "CMakeLists.txt" => Some("cmake"),
        ".bashrc" | ".bash_profile" | ".profile" | ".zshrc" | ".zprofile" | "PKGBUILD" | ".envrc" => Some("sh"),
        "Gemfile" | "Rakefile" => Some("ruby"),
        "Cargo.lock" | "Pipfile" => Some("toml"),
        ".gitconfig" | ".editorconfig" => Some("ini"),
        _ => None,
    };
    if let Some(lang) = whole {
        return lang.to_string();
    }
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => ext.to_lowercase(),
        _ => String::new(),
    }
}

/// The coloured stretches of `code` in language `name` (a fence's, lower-cased): sorted, apart,
/// byte ranges on character boundaries. Empty for a language this doesn't know.
pub fn highlight(code: &str, name: &str) -> Vec<(Range<usize>, Class)> {
    let Some(lang) = lang(name) else { return Vec::new() };
    let bytes = code.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    // The first word of a shell line is a command, not to be coloured as a keyword unless one.
    while at < bytes.len() {
        let rest = &code[at..];
        if let Some(open) = lang.line_comments.iter().find(|open| rest.starts_with(**open)) {
            // `#` inside a word (`a#b`) or `//` after `:` (a URL) is no comment.
            let after_word = at > 0 && is_word_byte(bytes[at - 1], lang);
            let url = *open == "//" && at > 0 && bytes[at - 1] == b':';
            if !after_word && !url {
                let end = rest.find('\n').map_or(code.len(), |n| at + n);
                out.push((at..end, Class::Comment));
                at = end;
                continue;
            }
        }
        if let Some((open, close)) = lang.block_comment
            && rest.starts_with(open)
        {
            let end = rest[open.len()..].find(close).map_or(code.len(), |n| at + open.len() + n + close.len());
            out.push((at..end, Class::Comment));
            at = end;
            continue;
        }
        let c = rest.chars().next().unwrap_or(' ');
        if lang.quotes.contains(&c) {
            // A Rust lifetime or char: `'a` stays plain unless it closes soon.
            let end = string_end(code, at, c);
            out.push((at..end, Class::String));
            at = end;
            continue;
        }
        if c.is_ascii_digit() {
            let end = at + rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '_')).unwrap_or(rest.len());
            out.push((at..end, Class::Number));
            at = end;
            continue;
        }
        if c.is_alphabetic() || c == '_' || c == '@' || (c == '$' && lang.dashes_in_words) {
            let len = rest.char_indices().skip(1).find(|&(_, c)| !(c.is_alphanumeric() || c == '_' || (c == '-' && lang.dashes_in_words))).map_or(rest.len(), |(n, _)| n);
            let word = &rest[..len];
            let lower = if std::ptr::eq(lang, &SQL) { word.to_ascii_lowercase() } else { word.to_string() };
            let class = if lang.keywords.contains(&lower.as_str()) {
                Some(Class::Keyword)
            } else if lang.literals.contains(&word) {
                Some(Class::Literal)
            } else if lang.types.contains(&lower.as_str()) || (lang.capitals_are_types && word.chars().next().is_some_and(char::is_uppercase) && word.chars().any(char::is_lowercase)) {
                Some(Class::Type)
            } else {
                None
            };
            if let Some(class) = class {
                out.push((at..at + len, class));
            }
            at += len;
            continue;
        }
        at += c.len_utf8();
    }
    out
}

fn is_word_byte(b: u8, lang: &Lang) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || (b == b'-' && lang.dashes_in_words)
}

/// Where a string opened by `quote` at `start` ends: after its closing quote, or at the end of its
/// line when it has none (a Rust lifetime, a lone apostrophe, a string still streaming in).
fn string_end(code: &str, start: usize, quote: char) -> usize {
    let mut escaped = false;
    for (n, c) in code[start + quote.len_utf8()..].char_indices() {
        let at = start + quote.len_utf8() + n;
        match c {
            '\\' if !escaped => escaped = true,
            c if c == quote && !escaped => return at + c.len_utf8(),
            // Only backticks and triple quotes span lines; this is near enough.
            '\n' if quote != '`' => return at,
            _ => escaped = false,
        }
    }
    code.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn classes<'a>(code: &'a str, lang: &str) -> Vec<(&'a str, Class)> {
        highlight(code, lang).into_iter().map(|(range, class)| (&code[range], class)).collect()
    }

    #[test]
    fn rust_words_strings_comments_and_numbers() {
        let code = "fn main() { let x: u32 = 42; // the answer\n    println!(\"hi {x}\"); Some(Vec::new()) }";
        assert_eq!(
            classes(code, "rust"),
            [
                ("fn", Class::Keyword),
                ("let", Class::Keyword),
                ("u32", Class::Type),
                ("42", Class::Number),
                ("// the answer", Class::Comment),
                ("\"hi {x}\"", Class::String),
                ("Some", Class::Literal),
                ("Vec", Class::Type),
            ]
        );
    }

    #[test]
    fn shell_comments_need_a_space_before_them() {
        assert_eq!(classes("echo a#b # done\n", "sh"), [("echo", Class::Keyword), ("# done", Class::Comment)]);
        assert_eq!(classes("cargo test --release", "sh"), []);
    }

    #[test]
    fn a_string_still_streaming_runs_to_its_line_end() {
        assert_eq!(classes("x = \"unfinished\ny = 1", "python"), [("\"unfinished", Class::String), ("1", Class::Number)]);
        assert_eq!(classes("'a b' \"c\\\"d\"", "python"), [("'a b'", Class::String), ("\"c\\\"d\"", Class::String)]);
    }

    #[test]
    fn urls_are_no_comments_and_unknown_languages_are_plain() {
        assert_eq!(classes("let u = \"x\"; // ok\nhttps://example.com", "ts"), [("let", Class::Keyword), ("\"x\"", Class::String), ("// ok", Class::Comment)]);
        assert!(highlight("anything at all", "brainfuck").is_empty());
        assert_eq!(classes("SELECT id FROM t", "sql"), [("SELECT", Class::Keyword), ("FROM", Class::Keyword)]);
    }

    #[test]
    fn ranges_are_on_character_boundaries() {
        let code = "let é = \"ü\"; /* ß */ 'ç";
        for (range, _) in highlight(code, "rust") {
            assert!(code.is_char_boundary(range.start) && code.is_char_boundary(range.end));
        }
    }

    #[test]
    fn a_file_name_says_its_language() {
        assert_eq!(language_of("/src/Makefile"), "make");
        assert_eq!(language_of("~/.bashrc"), "sh");
        assert_eq!(language_of("a/b/page.HTML"), "html");
        assert_eq!(language_of("README"), "");
        assert!(!highlight("<!-- note --><a href=\"x\">", "html").is_empty());
        assert!(!highlight("local x = nil -- a comment", "lua").is_empty());
    }
}
