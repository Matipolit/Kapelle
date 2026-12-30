use serde_json::json;

use super::*;

fn call<'a>(kind: ToolKind, title: &'a str, input: &'a str, output: &'a str) -> Call<'a> {
    Call { kind, title, input, output }
}

/// The parts of a call's input, which must hold all it was given.
fn input(kind: ToolKind, title: &str, input: &str) -> Vec<Part> {
    let call = call(kind, title, input, "");
    let shown = shown(&call);
    assert_eq!(missing(&call, &shown), Vec::<String>::new(), "{input}");
    shown.input
}

fn output(kind: ToolKind, output: &str) -> Vec<Part> {
    shown(&call(kind, "a title", "", output)).output
}

fn line(said: &str, options: &[&str]) -> Part {
    Part::Line { said: said.into(), options: options.iter().map(|option| option.to_string()).collect() }
}

fn sh(text: &str) -> Part {
    Part::Code { text: text.into(), lang: "sh".into() }
}

fn text(title: &str, text: &str) -> Part {
    Part::Text { title: title.into(), text: text.into() }
}

fn plain(depth: u8, label: &str, value: &str) -> Field {
    Field { depth, label: label.into(), value: Value::Plain(value.into()) }
}

use ToolKind::*;

#[test]
fn a_command_is_its_text_under_what_it_is_for() {
    assert_eq!(
        input(Command, "a", r#"{"command":"a\nb","description":"Do it","timeout":600000,"run_in_background":true}"#),
        [line("Do it", &["timeout 10 min", "in background"]), sh("a\nb")]
    );
    assert_eq!(input(Command, "ls", r#"{"command":"ls"}"#), [sh("ls")]);
    assert_eq!(input(Command, "ls", r#"{"command":"ls","timeout":90000,"run_in_background":false}"#), [line("", &["Timeout 90 s"]), sh("ls")]);
    assert_eq!(
        input(Command, "ls", r#"{"CommandLine":"ls","WaitMsBeforeAsync":5000,"NotificationTimeoutSeconds":600,"toolSummary":"List"}"#),
        [line("List", &["waits 5 s", "notifies after 10 min"]), sh("ls")]
    );
    // Antigravity's summary of what the call says itself.
    assert_eq!(input(Command, "ls", r#"{"command":"ls","description":"List it","toolSummary":"List it"}"#), [line("List it", &[]), sh("ls")]);
    assert_eq!(input(Command, "ls", r#"{"command":"ls","description":"List it","toolSummary":"Why"}"#), [line("List it", &["Why"]), sh("ls")]);
}

#[test]
fn a_jobs_call_is_a_line() {
    assert_eq!(input(Command, "j-7", r#"{"job_id":"j-7","block":true,"timeout_ms":120000}"#), [line("", &["Waits for it", "up to 2 min"])]);
    assert_eq!(input(Command, "j-7", r#"{"job_id":"j-7","block":false}"#), [line("", &["Doesn't wait"])]);
    assert_eq!(input(Command, "j-7", r#"{"job_id":"j-7"}"#), []);
}

#[test]
fn codexs_commands_come_bare() {
    for kind in [Command, FileRead, Search] {
        let call = call(kind, "ls", "/bin/bash -lc 'ls'", "x");
        let shown = shown(&call);
        assert_eq!((shown.input, shown.input_json), (vec![sh("/bin/bash -lc 'ls'")], false));
    }
    // A picture it looked at.
    assert_eq!(input(FileRead, "a/b.png", "/x/a/b.png"), [text("Input", "/x/a/b.png")]);
}

#[test]
fn a_read_says_which_lines() {
    let read = |given: &str| input(FileRead, "/a", given);
    assert_eq!(read(r#"{"file_path":"/a","offset":385,"limit":150}"#), [line("", &["Lines 385–534"])]);
    assert_eq!(read(r#"{"file_path":"/a","offset":40}"#), [line("", &["From line 40"])]);
    assert_eq!(read(r#"{"file_path":"/a","limit":150}"#), [line("", &["First 150 lines"])]);
    assert_eq!(read(r#"{"Path":"/a","StartLine":1,"EndLine":250}"#), [line("", &["Lines 1–250"])]);
    assert_eq!(read(r#"{"file_path":"/a"}"#), []);
    assert_eq!(read(r#"{"file_path":"/a","pages":"1-5","toolSummary":"Look"}"#), [line("Look", &["pages: 1-5"])]);
    assert_eq!(read(r#"{"file_path":"/a","allow_large":true,"new_thing":"x"}"#), [line("", &["Allow large", "new thing: x"])]);
}

#[test]
fn a_search_says_where_and_how() {
    let search = |given: &str| input(Search, "x", given);
    assert_eq!(search(r#"{"pattern":"x","path":"crates","glob":"*.rs","-A":1,"output_mode":"content","-n":true}"#), [line("", &["In crates", "files *.rs", "1 line after"])]);
    assert_eq!(search(r#"{"pattern":"x","-B":2,"-C":3,"-i":true,"output_mode":"files_with_matches","head_limit":50}"#), [line("", &["2 lines before", "3 lines around", "any case", "file names only", "first 50"])]);
    assert_eq!(search(r#"{"pattern":"x","output_mode":"count","type":"rust"}"#), [line("", &["Counts only", "type: rust"])]);
    assert_eq!(search(r#"{"pattern":"x"}"#), []);
}

#[test]
fn an_edit_is_its_diff() {
    let edit = |given: &str| input(FileChange, "/a", given);
    let diff = |title: &str, text: &str| Part::Diff { title: title.into(), text: text.into() };
    assert_eq!(edit(r#"{"file_path":"/a","old_string":"a\nb","new_string":"a\nc","replace_all":false}"#), [diff("Change", " a\n-b\n+c")]);
    assert_eq!(edit(r#"{"file_path":"/a","old_string":"a","new_string":"b","replace_all":true}"#), [diff("Change, every occurrence", "-a\n+b")]);
    assert_eq!(edit(r#"{"Path":"/a","Content":"new","Overwrite":true}"#), [diff("Change", "+new")]);
    let several = r#"{"Path":"/a","Edits":[{"Target":"a","Replacement":"b"},{"Target":"c","Replacement":""}]}"#;
    assert_eq!(edit(several), [diff("Change, 2 places", "@@ 1 of 2\n-a\n+b\n@@ 2 of 2\n-c")]);
    assert_eq!(counts(&call(FileChange, "/a", several, "{}")), Some((1, 2)));
    assert_eq!(counts(&call(FileChange, "/a", r#"{"Path":"/a","Target":"a","Replacement":"b\nc"}"#, "{}")), Some((2, 1)));
    // Not known: how many it replaced, or what the file held before.
    for unknown in [r#"{"file_path":"/a","old_string":"a","new_string":"b","replace_all":true}"#, r#"{"file_path":"/a","content":"x"}"#, "{ cut"] {
        assert_eq!(counts(&call(FileChange, "/a", unknown, "")), None, "{unknown}");
    }
}

#[test]
fn a_page_is_asked_a_question() {
    assert_eq!(input(Web, "https://x", r#"{"url":"https://x","prompt":"What is it?"}"#), [text("Question", "What is it?")]);
    assert_eq!(input(Web, "cats", r#"{"query":"cats"}"#), []);
    // Codex's, bare.
    assert_eq!(input(Web, "cats", "cats"), []);
}

#[test]
fn a_subagents_prompt_is_named() {
    assert_eq!(input(Subagent, "Look", "Look at it.\nSay what it is."), [text("Prompt", "Look at it.\nSay what it is.")]);
    assert_eq!(input(Subagent, "Look", r#"{"description":"Look","prompt":"Look at it.","subagent_type":"Explore"}"#), [line("", &["Subagent type: Explore"]), text("Prompt", "Look at it.")]);
}

#[test]
fn a_plan_is_a_checklist() {
    let steps = |given: &str| input(Other, "update_steps", given);
    let expected = Part::Steps {
        title: "Steps".into(),
        steps: vec![
            Step { title: "A".into(), state: StepState::Done },
            Step { title: "B".into(), state: StepState::Now },
            Step { title: "C".into(), state: StepState::Next },
        ],
    };
    assert_eq!(steps(r#"{"steps":[{"status":"done","title":"A"},{"status":"in_progress","title":"B"},{"status":"pending","title":"C"}]}"#), [expected.clone()]);
    assert_eq!(steps(r#"{"todos":[{"status":"completed","content":"A","activeForm":"Doing A"},{"status":"in_progress","content":"B"},{"status":"pending","content":"C"}]}"#), [expected]);
    // With something else to say of a step, it is a list as any other.
    assert!(matches!(&steps(r#"{"steps":[{"status":"done","title":"A","why":"x"}]}"#)[..], [Part::Fields { .. }]));
}

#[test]
fn any_other_tools_input_is_labelled() {
    let given = r#"{"issueIdOrKey":"A-1","fields":["a","b"],"jql":"x\ny","n":{"status":{"name":"To do"},"who":null},"empty":{},"on":true,"list":[{"k":1},{"k":2,"l":3}]}"#;
    let [Part::Fields { title, fields }] = &input(Other, "mcp__x__y", given)[..] else { panic!() };
    assert_eq!(title, "Input");
    let group = |depth: u8, label: &str| Field { depth, label: label.into(), value: Value::Group };
    let none = |depth: u8, label: &str| Field { depth, label: label.into(), value: Value::None };
    assert_eq!(
        fields[..],
        [
            none(0, "Empty"),
            plain(0, "Fields", "a, b"),
            plain(0, "Issue id or key", "A-1"),
            plain(0, "On", "yes"),
            Field { depth: 0, label: "JQL".into(), value: Value::Block("x\ny".into()) },
            group(0, "List"),
            plain(1, "1 › k", "1"),
            group(1, "2"),
            plain(2, "K", "2"),
            plain(2, "L", "3"),
            group(0, "N"),
            plain(1, "Status › name", "To do"),
            none(1, "Who"),
        ]
    );
    assert_eq!(input(Other, "Skill", "{}"), []);
    assert_eq!(input(Other, "agents", r#"{"toolSummary":"Ask"}"#), [line("Ask", &[])]);
}

#[test]
fn short_values_come_before_what_is_long() {
    let [Part::Fields { fields, .. }] = &output(Other, r#"{"a":{"b":1,"c":2},"d":"x\ny","e":1,"f":[1,2]}"#)[..] else { panic!() };
    let labels: Vec<&str> = fields.iter().filter(|field| field.depth == 0).map(|field| field.label.as_str()).collect();
    assert_eq!(labels, ["E", "F", "D", "A"]);
    // A list keeps its order.
    let [Part::Fields { fields, .. }] = &output(Other, r#"[{"b":1,"c":2},"x"]"#)[..] else { panic!() };
    assert_eq!(fields.iter().filter(|field| field.depth == 0).map(|field| field.label.as_str()).collect::<Vec<_>>(), ["1", "2"]);
}

#[test]
fn a_json_reply_is_labelled_where_it_is_the_tools_own() {
    let fields = vec![plain(0, "Key", "A-1"), plain(0, "Total", "2")];
    for kind in [Other, Web] {
        assert_eq!(output(kind, r#"{"data":{"key":"A-1","total":2}}"#), [Part::Fields { title: "Output".into(), fields: fields.clone() }]);
    }
    assert!(shown(&call(Other, "x", "", r#"{"a":1}"#)).output_json);
    // What a file holds or a command printed is text.
    for kind in [Command, FileRead, Search, FileChange] {
        assert_eq!(output(kind, r#"{"a":1}"#), [text("Output", r#"{"a":1}"#)]);
    }
    assert_eq!(output(FileChange, "{}"), []);
    assert_eq!(output(Other, " {}\n"), []);
    assert_eq!(output(Command, "{}"), [text("Output", "{}")]);
    assert_eq!(output(Other, "[Image: source: x]"), [text("Output", "[Image: source: x]")]);
    assert_eq!(output(Other, " \n"), []);
}

#[test]
fn a_web_searchs_results_are_links() {
    let found = "Web search results for query: \"cats\"\n\nLinks: [{\"title\":\"Cats\",\"url\":\"https://www.example.com/a?b\"},{\"title\":\"A trap\",\"url\":\"javascript:alert(1)\"},{\"title\":\"\",\"url\":\"HTTP://u:p@Cats.org:80\"}]\n\nCats are liked.\nMuch.";
    let link = |title: &str, url: &str, site: &str| Link { title: title.into(), url: url.into(), site: site.into() };
    assert_eq!(
        output(Web, found),
        [
            Part::Links { title: "Results".into(), links: vec![link("Cats", "https://www.example.com/a?b", "example.com"), link("A trap", "", "javascript:alert(1)"), link("HTTP://u:p@Cats.org:80", "HTTP://u:p@Cats.org:80", "cats.org")] },
            text("Output", "Cats are liked.\nMuch."),
        ]
    );
    assert_eq!(output(Web, "Links: [not json"), [text("Output", "Links: [not json")]);
    assert_eq!(output(Web, "file:x\nLinks: [{\"title\":\"F\",\"url\":\"file:///etc/passwd\"}]"), [text("Output", "file:x"), Part::Links { title: "Results".into(), links: vec![link("F", "", "file:///etc/passwd")] }]);
}

#[test]
fn an_imported_change_is_its_unified_diff() {
    let diff = "--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b";
    assert_eq!(output(FileChange, diff), [Part::Diff { title: "Change".into(), text: diff.into() }]);
    // With an input, it is an error that quotes one.
    assert_eq!(shown(&call(FileChange, "x", r#"{"file_path":"x","content":"y"}"#, diff)).output, [text("Output", diff)]);
}

#[test]
fn what_doesnt_parse_stays_as_it_is() {
    for kind in [Command, FileRead, FileChange, Search, Web, Subagent, Other] {
        assert_eq!(shown(&call(kind, "t", "{\n  \"content\": \"cut off\n… (truncated)", "")).input, [text("Input", "{\n  \"content\": \"cut off\n… (truncated)")]);
    }
    let deep = format!("{}1{}", "[".repeat(200), "]".repeat(200));
    assert_eq!(output(Other, &deep), [text("Output", &deep)]);
}

#[test]
fn odd_values_of_known_keys_are_still_shown() {
    assert_eq!(input(Command, "ls", r#"{"command":"ls","description":null,"timeout":"50"}"#), [line("", &["Timeout: 50"]), sh("ls")]);
    assert_eq!(input(FileRead, "/a", r#"{"file_path":"/a","limit":"50","offset":-3}"#), [line("", &["Limit: 50", "offset: -3"])]);
    assert_eq!(input(Search, "x", r#"{"pattern":["x"],"-A":"2"}"#), [line("", &["A: 2", "pattern: x"])]);
    let given = r#"{"Path":"/a","Edits":{},"Why":"because"}"#;
    assert_eq!(input(FileChange, "/a", given), [line("", &["Why: because"])]);
    assert!(matches!(&input(Command, "Bash", r#"{"command":{"a":"b"}}"#)[..], [Part::Fields { .. }]));
}

#[test]
fn a_long_reply_comes_whole_and_deep_ones_flat() {
    let many = serde_json::to_string(&(0..5000).map(|n| json!({"id": n, "name": "x"})).collect::<Vec<_>>()).unwrap();
    let [Part::Fields { fields, .. }] = &output(Other, &many)[..] else { panic!() };
    assert_eq!(fields.len(), 15_000);
    let deep = format!("{}{{\"a\":1,\"b\":2}}{}", "{\"x\":1,\"y\":".repeat(30), "}".repeat(30));
    let [Part::Fields { fields, .. }] = &output(Other, &deep)[..] else { panic!() };
    assert!(fields.iter().all(|field| field.depth <= DEEPEST));
    assert!(matches!(&fields.last().unwrap().value, Value::Plain(json) | Value::Block(json) if json.contains("\"b\":2")));
}

#[test]
fn a_key_that_is_data_stays_as_it_is() {
    let reply = r#"{"src/Foo_Bar-baz.rs":1,"Should we use PostgreSQL?":2,"RUST_LOG":3,"0b1e2f3a-1111-4222-8333-444455556666":4,"serde-json":5,"PostgreSQL":6,"issueIdOrKey":7,"last_used_at":8,"a1b2c3d4e5":9,"x":{"kapelle-core":1}}"#;
    let [Part::Fields { fields, .. }] = &output(Other, reply)[..] else { panic!() };
    let mut labels: Vec<&str> = fields.iter().map(|field| field.label.as_str()).collect();
    labels.sort();
    assert_eq!(labels, ["0b1e2f3a-1111-4222-8333-444455556666", "Issue id or key", "Last used at", "PostgreSQL", "RUST_LOG", "Should we use PostgreSQL?", "X › kapelle-core", "a1b2c3d4e5", "serde-json", "src/Foo_Bar-baz.rs"]);
    // What a tool takes is a name, however it is written.
    let [Part::Fields { fields, .. }] = &input(Other, "x", r#"{"EndLine":1,"dry-run":true,"by":{"EndLine":2,"b":3}}"#)[..] else { panic!() };
    assert_eq!(fields.iter().map(|field| field.label.as_str()).collect::<Vec<_>>(), ["End line", "Dry run", "By", "EndLine", "B"]);
}

#[test]
fn what_an_edit_of_several_says_besides_is_kept() {
    let parts = input(FileChange, "/a", r#"{"Path":"/a","Edits":[{"Target":"a","Replacement":"b","AllowMultiple":true},{"Target":"c","Replacement":"d","Why":"it reads better, and the reader sees at once what it is for","AllowMultiple":false}]}"#);
    let [Part::Diff { .. }, Part::Fields { fields, .. }] = &parts[..] else { panic!("{parts:?}") };
    assert_eq!(fields.iter().map(|field| (field.label.as_str(), &field.value)).collect::<Vec<_>>()[1..], [
        ("1 › AllowMultiple", &Value::Plain("yes".into())),
        ("2 › Why", &Value::Plain("it reads better, and the reader sees at once what it is for".into())),
    ]);
}

#[test]
fn a_loss_is_noticed() {
    let given = call(Other, "x", r#"{"a":"found","b":{"c":"lost","d":7},"e":true}"#, "");
    let shown = Shown { input: vec![text("", "found")], output: vec![], input_json: true, output_json: false };
    assert_eq!(missing(&given, &shown), ["b.c", "b.d", "e"]);
    let edits = call(FileChange, "/a", r#"{"Edits":[{"Target":"","Replacement":"","AllowMultiple":true}]}"#, "");
    assert_eq!(missing(&edits, &Shown { input: vec![], ..shown }), ["Edits.0.AllowMultiple"]);
}
