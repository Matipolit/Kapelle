//! Puts tool calls through the rules and says what went wrong, to check the rules by real ones:
//! reads them as JSON lines, `{"kind", "title", "input", "output"}`, on stdin. It prints no
//! value of theirs, only the names of keys.

use std::collections::BTreeMap;
use std::io::BufRead;
use std::time::Instant;

use kapelle_text::ToolKind;
use kapelle_text::call::{Call, Part, counts, missing, shown};

#[derive(serde::Deserialize)]
struct Stored {
    kind: ToolKind,
    title: String,
    input: String,
    output: String,
}

fn main() {
    let (mut calls, mut panicked, mut slowest, mut raw) = (0, 0, (0.0, 0), 0);
    let mut lost: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut parts: BTreeMap<String, usize> = BTreeMap::new();
    for line in std::io::stdin().lock().lines() {
        let call: Stored = serde_json::from_str(&line.unwrap()).unwrap();
        let call = Call { kind: call.kind, title: &call.title, input: &call.input, output: &call.output };
        calls += 1;
        let began = Instant::now();
        let Ok(shown) = std::panic::catch_unwind(|| (counts(&call), shown(&call)).1) else {
            panicked += 1;
            continue;
        };
        let took = began.elapsed().as_secs_f64() * 1000.0;
        if took > slowest.0 {
            slowest = (took, call.input.len() + call.output.len());
        }
        for key in missing(&call, &shown) {
            // A list's items under one name.
            let key = key.split('.').map(|part| if part.parse::<usize>().is_ok() { "#" } else { part }).collect::<Vec<_>>().join(".");
            *lost.entry((format!("{:?}", call.kind), key)).or_default() += 1;
        }
        raw += usize::from(matches!(&shown.input[..], [Part::Text { title, .. }] if title == "Input"));
        for part in shown.input.iter().chain(&shown.output) {
            let name = serde_json::to_value(part).unwrap()["part"].as_str().unwrap().to_string();
            *parts.entry(name).or_default() += 1;
        }
    }
    println!("{calls} calls, {panicked} panicked, {} lost something, {raw} shown raw; slowest {:.1} ms for {} bytes", lost.values().sum::<usize>(), slowest.0, slowest.1);
    println!("parts: {parts:?}");
    for ((kind, key), count) in lost {
        println!("lost {count}x {kind} {key}");
    }
}
