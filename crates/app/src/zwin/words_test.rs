//! What the user reads says "computer" for every one of them, never the names the code has for
//! the ways to reach them.

/// The words in `source`: its string literals with a space in them, each with its line. Not what
/// is logged, nor what is in comments.
fn words(source: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    for (n, line) in source.lines().enumerate() {
        if ["log::", "eprintln!", "println!", ".expect(", "assert"].iter().any(|call| line.contains(call)) {
            continue;
        }
        let mut rest = line;
        while let Some(at) = rest.find(['"', '/', '\'']) {
            let (sign, after) = (rest.as_bytes()[at], &rest[at + 1..]);
            match sign {
                b'/' if after.starts_with('/') => break,
                // A quote as a character.
                b'\'' if after.starts_with("\"'") => rest = &after[2..],
                b'"' => {
                    let mut end = 0;
                    while end < after.len() && after.as_bytes()[end] != b'"' {
                        end += if after.as_bytes()[end] == b'\\' { 2 } else { 1 };
                    }
                    let end = end.min(after.len());
                    if after[..end].contains(' ') {
                        found.push((n + 1, after[..end].to_string()));
                    }
                    rest = after.get(end + 1..).unwrap_or("");
                }
                _ => rest = after,
            }
        }
    }
    found
}

/// `said` without what stands in its `{}`: a name in the code, not a word of the window's.
fn said(said: &str) -> String {
    said.split('{').enumerate().map(|(n, part)| if n == 0 { part } else { part.split_once('}').map_or(part, |(_, after)| after) }).collect()
}

#[test]
fn the_window_says_computer() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
    let mut files: Vec<std::path::PathBuf> = vec![format!("{root}/core/src/protocol.rs").into(), format!("{root}/core/src/machine/link.rs").into(), format!("{root}/core/src/machine/show_me.rs").into()];
    // The window; what is worked out for it; and what the service tells it.
    for folder in ["app/src/zwin", "core/src/window", "core/src/service", "core/src/service/turns", "core/src/service/machine_jobs", "core/src/access"] {
        files.extend(std::fs::read_dir(format!("{root}/{folder}")).unwrap().map(|entry| entry.unwrap().path()).filter(|path| path.extension().is_some_and(|ext| ext == "rs")));
    }
    let (mut wrong, mut read) = (Vec::new(), 0);
    for path in files {
        let name = path.file_name().unwrap().to_str().unwrap().to_string();
        if ["words_test.rs", "bench.rs", "tests.rs"].contains(&name.as_str()) {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        for (line, words) in words(source.split("#[cfg(test)]\nmod ").next().unwrap()) {
            read += 1;
            let said = said(&words).to_lowercase();
            if said.contains("machine") || said.contains("remote") {
                wrong.push(format!("{name}:{line}: {words}"));
            }
        }
    }
    assert!(read > 500, "only {read} read");
    assert!(wrong.is_empty(), "the user would read these:\n{}", wrong.join("\n"));
}

#[test]
fn words_are_literals_not_comments_or_names() {
    let source = "text(format!(\"a {machine} \\\"b\\\"\")) // \"a comment\"\nlet c = '\"'; x(\"one\", \"two words\")\nlog::info!(\"not this\")";
    assert_eq!(words(source), [(1, "a {machine} \\\"b\\\"".to_string()), (2, "two words".into())]);
    assert_eq!(said("a {machine} b{}"), "a  b");
}
