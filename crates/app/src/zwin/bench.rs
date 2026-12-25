//! The window's costs, measured without a display: the views are built around a `Win` with no
//! service, and the harness says what the service would (a sidebar of 18 projects and 180
//! threads, a thread of 5,000 items opened, a reply streamed into it). The items are made up,
//! in the proportions of real threads: tool calls the most, then reasoning, few messages.
//!
//! `cargo test --release -p kapelle --bin kapelle zwin::bench -- --ignored --nocapture`
//! (`taskset -c 9` in front for an E-core). Each stage is timed from what changes to what would
//! be drawn (`Driver::update` and `Driver::paint`): p50, p90 and the most, in milliseconds.

use std::rc::Rc;
use std::time::{Duration, Instant};

use kapelle_core::model::{Id, Item, ItemBody, ModelChoice, PermissionMode, Project, Thread, ThreadState, TitleSource, ToolKind, ToolStatus, Ts};
use kapelle_core::protocol::{Command, Event, ThreadView};
use kapelle_core::window::chat::{ChatView, Known};
use zax::{Driver, Theme};

use super::state::{Shared, Win};
use crate::shared::threads::UiEvent;

/// A thread as long as the longest 1% of real ones.
const LONG: usize = 5_000;
/// As long as the longest 10%.
const MEDIUM: usize = 1_260;

/// xorshift: the same made-up data on every run.
pub(super) struct Rng(std::cell::Cell<u64>);

impl Rng {
    pub(super) fn new(seed: u64) -> Rng {
        Rng(std::cell::Cell::new(seed))
    }

    fn next(&self) -> u64 {
        let mut x = self.0.get();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0.set(x);
        x
    }

    fn below(&self, n: u64) -> u64 {
        self.next() % n
    }

    /// A length near `median`, a tenth of the time near `p90` or past it.
    fn length(&self, median: usize, p90: usize) -> usize {
        match self.below(10) {
            0 => p90 + self.below(p90 as u64 + 1) as usize,
            1..=4 => median / 4 + self.below(median as u64) as usize,
            _ => median + self.below((p90 - median).max(1) as u64 / 2) as usize,
        }
    }
}

const WORDS: &[&str] = &[
    "the", "window", "row", "list", "thread", "scroll", "layout", "signal", "a", "of", "to", "it", "when", "is", "and", "agent",
    "service", "text", "paragraph", "test", "keeps", "draws", "reads", "every", "change", "only", "what", "moved", "frame",
    "cache", "node", "build", "returns", "`Id`", "**once**", "in", "view", "that", "for", "with", "on", "would", "zax",
];

fn words(rng: &Rng, chars: usize) -> String {
    let mut text = String::with_capacity(chars + 16);
    while text.len() < chars {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(WORDS[rng.below(WORDS.len() as u64) as usize]);
    }
    text
}

/// Markdown as the agent writes it: paragraphs, now and then a list or a code block.
fn markdown(rng: &Rng, chars: usize) -> String {
    let mut text = String::new();
    while text.len() < chars {
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        match rng.below(8) {
            0 => {
                for _ in 0..3 + rng.below(4) {
                    text.push_str("- ");
                    text.push_str(&words(rng, 40 + rng.below(80) as usize));
                    text.push('\n');
                }
            }
            1 => {
                text.push_str("```rust\n");
                for _ in 0..4 + rng.below(12) {
                    text.push_str("    let shown = rows.with(|rows| rows.len()); // ");
                    text.push_str(&words(rng, 20));
                    text.push('\n');
                }
                text.push_str("```");
            }
            _ => text.push_str(&words(rng, 120 + rng.below(300) as usize)),
        }
    }
    text
}

/// Lines of output, as a command or a file read gives them.
fn output(rng: &Rng, chars: usize) -> String {
    let mut text = String::with_capacity(chars + 80);
    let mut n = 1;
    while text.len() < chars {
        text.push_str(&format!("{n:>5}\tfn step_{n}(&mut self) -> Option<usize> {{ {} }}\n", words(rng, 20 + rng.below(50) as usize)));
        n += 1;
    }
    text
}

fn tool(rng: &Rng) -> ItemBody {
    // As often as in real threads: commands, then file changes and reads, then searches.
    let (tool, title, out, input) = match rng.below(100) {
        0..=66 => (ToolKind::Command, format!("cargo test -p kapelle-core {}", words(rng, 20)), rng.length(900, 6_000), 370),
        67..=76 => (ToolKind::FileChange, "crates/core/src/window/chat.rs".to_string(), 200, rng.length(620, 3_000)),
        77..=86 => (ToolKind::FileRead, "crates/app/src/zwin/state.rs".to_string(), rng.length(4_100, 26_000), 140),
        87..=89 => (ToolKind::Search, format!("rg {}", words(rng, 10)), rng.length(2_900, 10_600), 200),
        90..=91 => (ToolKind::Web, "https://docs.rs/taffy".to_string(), rng.length(1_300, 4_500), 100),
        _ => (ToolKind::Other, "TodoWrite".to_string(), rng.length(180, 1_500), 120),
    };
    let edit = tool == ToolKind::FileChange;
    ItemBody::ToolCall {
        tool,
        title,
        input: output(rng, input),
        output: if edit { "The file has been updated.".into() } else { output(rng, out) },
        status: if rng.below(20) == 0 { ToolStatus::Failed } else { ToolStatus::Done },
        added: edit.then(|| rng.below(40) as u32),
        removed: edit.then(|| rng.below(20) as u32),
    }
}

fn item(thread: Id, parent: Option<Id>, at: Ts, body: ItemBody) -> Item {
    Item { id: Id::new(), thread, parent, created_at: at, updated_at: at, body }
}

/// `n` items in the proportions of the longest real threads: 54% tool calls, 36% reasoning (most
/// of it empty), 8% replies, a user message now and then; a quarter of them a subagent's.
pub(super) fn items(rng: &Rng, thread: Id, n: usize) -> Vec<Item> {
    let mut items = Vec::with_capacity(n);
    let mut subagent: Option<(Id, usize)> = None;
    for i in 0..n {
        let at = 1_790_000_000_000 + i as Ts * 1_000;
        if i % 120 == 0 {
            items.push(item(thread, None, at, ItemBody::UserMessage { text: words(rng, rng.length(90, 290)) }));
            continue;
        }
        // A subagent now and then, with the next 30 items its own.
        let parent = match subagent {
            Some((id, left)) if left > 0 => {
                subagent = Some((id, left - 1));
                Some(id)
            }
            _ => None,
        };
        if parent.is_none() && rng.below(120) == 0 {
            let call = item(thread, None, at, ItemBody::ToolCall {
                tool: ToolKind::Subagent,
                title: "Find where pages are requested".into(),
                input: words(rng, 3_400),
                output: markdown(rng, 1_000),
                status: ToolStatus::Done,
                added: None,
                removed: None,
            });
            subagent = Some((call.id, 30));
            items.push(call);
            continue;
        }
        let body = match rng.below(100) {
            0..=53 => tool(rng),
            54..=89 => {
                let empty = rng.below(3) != 0;
                ItemBody::Reasoning { text: if empty { String::new() } else { words(rng, rng.length(300, 630)) }, streaming: false }
            }
            90..=98 => ItemBody::AssistantMessage { text: markdown(rng, rng.length(140, 1_000)), streaming: false },
            _ => ItemBody::notice("Compacted the conversation."),
        };
        items.push(item(thread, parent, at, body));
    }
    items
}

fn thread(project: Id, title: String, at: Ts) -> Thread {
    Thread {
        id: Id::new(),
        project,
        title,
        title_source: TitleSource::Generated,
        provider: "claude".into(),
        session: None,
        model: ModelChoice { provider: "claude".into(), model: "default".into(), options: [("effort".into(), "high".into())].into() },
        permission_mode: PermissionMode::FullAccess,
        created_at: at,
        last_activity_at: at,
        settled_at: None,
        unsettled_at: None,
        context: None,
        folder: None,
        imported: None,
        fork_session: false,
        profile: None,
        pc_jobs: Vec::new(),
        pc_calls: Vec::new(),
        held: false,
        review_edits: false,
        switched: Vec::new(),
        moved_at: None,
        task: None,
    }
}

/// The sidebar as the service says it: 18 projects, 10 threads each, a few working.
pub(super) fn sidebar(rng: &Rng) -> (Vec<Project>, Vec<ThreadView>) {
    let machine = Id::new();
    let now = 1_790_000_000_000;
    let mut projects = Vec::new();
    let mut threads = Vec::new();
    for p in 0..18 {
        let project = Project {
            id: Id::new(),
            machine,
            title: format!("project {p}"),
            path: format!("/home/someone/projects/project-{p}").into(),
            created_at: now,
            last_used_at: now - p * 3_600_000,
            color: Some((p % 8) as u8),
            scratch: false,
            profile: None,
            screen: false,
        };
        for t in 0..10 {
            let at = now - (p * 10 + t) as Ts * 600_000;
            let state = match rng.below(10) {
                0 => ThreadState::Working,
                1..=2 => ThreadState::Settled,
                _ => ThreadState::Active,
            };
            let mut title = words(rng, 20 + rng.below(40) as usize);
            title.truncate(60);
            threads.push(ThreadView { thread: thread(project.id, title, at), state, needs_user: rng.below(15) == 0, failed: false, turn_running: state == ThreadState::Working, jobs_running: 0 });
        }
        projects.push(project);
    }
    (projects, threads)
}

/// As `driver`, with what the window sends its service in a channel.
pub(super) fn driver_with_commands(dir: &std::path::Path) -> (Driver, Shared, tokio::sync::mpsc::UnboundedReceiver<Command>) {
    let (d, win) = driver(dir);
    let (sender, commands) = tokio::sync::mpsc::unbounded_channel();
    *win.commands.borrow_mut() = Some(kapelle_core::service::Handle::detached(sender, std::thread::spawn(|| ())));
    (d, win, commands)
}

/// An active thread of `project`'s, for the window's tests.
pub(super) fn thread_in(project: Id, title: &str) -> ThreadView {
    ThreadView { thread: thread(project, title.into(), 1), state: ThreadState::Active, needs_user: false, failed: false, turn_running: false, jobs_running: 0 }
}

struct Timing {
    name: String,
    samples: Vec<Duration>,
}

impl Timing {
    fn print(mut self) {
        self.samples.sort();
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let pick = |q: f64| self.samples[((self.samples.len() - 1) as f64 * q) as usize];
        println!("| {} | {:.3} | {:.3} | {:.3} | {} |", self.name, ms(pick(0.5)), ms(pick(0.9)), ms(pick(1.0)), self.samples.len());
    }
}

/// Times `step` `n` times, each followed by what a frame does before it draws.
fn run(name: &str, d: &mut Driver, n: usize, mut step: impl FnMut(&mut Driver, usize)) {
    let mut samples = Vec::with_capacity(n);
    for i in 0..n {
        let start = Instant::now();
        step(d, i);
        d.update();
        d.paint();
        samples.push(start.elapsed());
        if std::env::var_os("ZWIN_BENCH_SLOW").is_some() && start.elapsed() > Duration::from_millis(10) {
            eprintln!("{name}: step {i} took {:.1} ms", start.elapsed().as_secs_f64() * 1000.0);
        }
    }
    Timing { name: name.into(), samples }.print();
}

fn rss_kb() -> String {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| status.lines().find(|l| l.starts_with("VmRSS")).and_then(|l| l.split_whitespace().nth(1)).map(str::to_owned))
        .unwrap_or_default()
}

/// A window of `size` (logical) at `scale`, with no service.
pub(super) fn driver(dir: &std::path::Path) -> (Driver, Shared) {
    let mut kept = None;
    let ui_file = dir.join("ui.json");
    let d = Driver::new(1.25, (1375, 900), Theme::plasma(), |cx| {
        let shown = super::shown(cx);
        let win: Shared = Rc::new(Win::new(shown, cx.window(), ui_file, false, None));
        *win.this.borrow_mut() = Rc::downgrade(&win);
        kept = Some(win.clone());
        super::views(cx, &win)
    });
    (d, kept.unwrap())
}

/// Opens `thread` as a click in the sidebar does, timed: the window asks, the service's thread
/// builds the rows (with what the window knows, as `shared::threads::opened` does; not timed, it is off the
/// window's thread), and the window takes them in. Each time is pushed to `samples`.
pub(super) fn open(d: &mut Driver, win: &Shared, thread: Id, items: &[Item], samples: &mut Vec<Duration>) {
    let start = Instant::now();
    win.open_thread(thread);
    d.update();
    d.paint();
    let asked = start.elapsed();
    let event = crate::shared::threads::opened(&win.known_open, thread, items.to_vec(), Vec::new(), false);
    let start = Instant::now();
    win.handle(event);
    d.update();
    d.paint();
    samples.push(asked + start.elapsed());
}

#[test]
#[ignore]
fn bench() {
    let dir = tempfile::tempdir().unwrap();
    let rng = Rng::new(0x9e37_79b9_7f4a_7c15);
    let (projects, threads) = sidebar(&rng);
    let long = threads[0].thread.id;
    let medium = threads[1].thread.id;
    let long_items = items(&rng, long, LONG);
    let medium_items = items(&rng, medium, MEDIUM);
    let side = Event::Sidebar { projects: projects.clone(), threads: threads.clone(), scratch: None, here: None };

    // `ZWIN_BENCH_ONLY=<stage>`: that stage alone, many times over, for a profiler.
    if let Ok(only) = std::env::var("ZWIN_BENCH_ONLY") {
        let (mut d, win) = driver(dir.path());
        d.update();
        d.paint();
        match only.as_str() {
            "start" => run("start", &mut d, 40, |_, _| drop(driver(dir.path()))),
            "sidebar" => {
                let mut changed = threads.clone();
                run("sidebar", &mut d, 400, |_, i| {
                    changed[5].thread.last_activity_at += 1 + i as Ts;
                    changed[5].state = if i % 2 == 0 { ThreadState::Working } else { ThreadState::Active };
                    win.handle(UiEvent::Service(Event::Sidebar { projects: projects.clone(), threads: changed.clone(), scratch: None, here: None }));
                });
            }
            "switch" => {
                win.handle(UiEvent::Service(side.clone()));
                let mut samples = Vec::new();
                for i in 0..60 {
                    if i % 2 == 0 { open(&mut d, &win, medium, &medium_items, &mut samples) } else { open(&mut d, &win, long, &long_items, &mut samples) }
                }
                Timing { name: "switch".into(), samples }.print();
            }
            // A reply's first word, the reply added just before (a new one each time).
            "first-word" => {
                win.handle(UiEvent::Service(side.clone()));
                open(&mut d, &win, long, &long_items, &mut Vec::new());
                // `ZWIN_BENCH_WARM=1`: as the run loop does once the window shows.
                if std::env::var_os("ZWIN_BENCH_WARM").is_some() {
                    let theme = super::theme_now();
                    d.warm_fallbacks(vec![theme.ui_font.clone(), theme.mono_font.clone()]);
                    std::thread::sleep(Duration::from_secs(2));
                }
                let mut handle = Vec::new();
                let mut whole = Vec::new();
                for i in 0..40 {
                    let reply = item(long, None, 1_800_000_000_000 + i, ItemBody::AssistantMessage { text: String::new(), streaming: true });
                    win.handle(UiEvent::Service(Event::ItemAdded { item: reply.clone() }));
                    d.update();
                    d.paint();
                    let start = Instant::now();
                    win.handle(UiEvent::Service(Event::TextAppended { thread: long, item: reply.id, delta: "The ".into() }));
                    handle.push(start.elapsed());
                    d.update();
                    d.paint();
                    whole.push(start.elapsed());
                }
                Timing { name: "first word: the window's logic".into(), samples: handle }.print();
                Timing { name: "first word: all of it".into(), samples: whole }.print();
            }
            _ => panic!("ZWIN_BENCH_ONLY: start, sidebar, switch or first-word"),
        }
        return;
    }

    println!("\n| stage | p50 ms | p90 ms | max ms | n |");
    println!("|---|---|---|---|---|");

    // Start: the window built and drawn, then the sidebar, then the newest thread open.
    let mut samples = Vec::new();
    for _ in 0..5 {
        let start = Instant::now();
        let (mut d, _win) = driver(dir.path());
        d.update();
        d.paint();
        samples.push(start.elapsed());
    }
    Timing { name: "start: build an empty window".into(), samples }.print();

    let (mut d, win) = driver(dir.path());
    d.update();
    d.paint();
    run("start: the sidebar arrives (180 threads)", &mut d, 1, |_, _| win.handle(UiEvent::Service(side.clone())));
    run("sidebar again, nothing changed", &mut d, 50, |_, _| win.handle(UiEvent::Service(side.clone())));
    let mut changed = threads.clone();
    run("sidebar again, one thread's activity", &mut d, 50, |_, i| {
        changed[5].thread.last_activity_at += 1 + i as Ts;
        changed[5].state = if i % 2 == 0 { ThreadState::Working } else { ThreadState::Active };
        win.handle(UiEvent::Service(Event::Sidebar { projects: projects.clone(), threads: changed.clone(), scratch: None, here: None }));
    });

    // The service's part of opening: the rows built from the items, off the window's thread.
    let mut samples = Vec::new();
    for _ in 0..5 {
        let start = Instant::now();
        let view = ChatView::open_with(Known::default(), long_items.clone(), Vec::new());
        samples.push(start.elapsed());
        drop(view);
    }
    Timing { name: format!("service: rows of {LONG} items (off the window)"), samples }.print();
    let rows = ChatView::open_with(Known::default(), long_items.clone(), Vec::new()).rows().len();

    let mut samples = Vec::new();
    open(&mut d, &win, long, &long_items, &mut samples);
    Timing { name: format!("open a thread of {LONG} items ({rows} rows)"), samples }.print();
    let nodes = d.ui.borrow().node_count();
    println!("\n{nodes} nodes; resident memory {} kB\n", rss_kb());
    println!("| stage | p50 ms | p90 ms | max ms | n |");
    println!("|---|---|---|---|---|");
    let mut samples = Vec::new();
    for i in 0..10 {
        if i % 2 == 0 { open(&mut d, &win, medium, &medium_items, &mut samples) } else { open(&mut d, &win, long, &long_items, &mut samples) }
    }
    Timing { name: format!("switch threads ({MEDIUM} and {LONG} items)"), samples }.print();
    run("idle iteration", &mut d, 200, |_, _| {});

    // A reply streams in at the end, followed.
    let reply = Item { id: Id::new(), thread: long, parent: None, created_at: 1_800_000_000_000, updated_at: 1_800_000_000_000, body: ItemBody::AssistantMessage { text: String::new(), streaming: true } };
    win.handle(UiEvent::Service(Event::ItemAdded { item: reply.clone() }));
    d.update();
    d.paint();
    let said = Rng::new(7);
    let word = |i: usize| {
        let mut delta = format!("{} ", WORDS[said.below(WORDS.len() as u64) as usize]);
        if i % 60 == 59 {
            delta.push_str("\n\n");
        }
        delta
    };
    run("stream a word, following the end", &mut d, 300, |_, i| {
        win.handle(UiEvent::Service(Event::TextAppended { thread: long, item: reply.id, delta: word(i) }));
    });

    // A tool call runs, then ends with its output.
    run("a tool call starts and ends", &mut d, 50, |_, i| {
        let mut call = item(long, None, 1_800_000_000_000 + i as Ts, ItemBody::ToolCall {
            tool: ToolKind::Command,
            title: "cargo test".into(),
            input: "{\"command\": \"cargo test\"}".into(),
            output: String::new(),
            status: ToolStatus::Running,
            added: None,
            removed: None,
        });
        win.handle(UiEvent::Service(Event::ItemAdded { item: call.clone() }));
        if let ItemBody::ToolCall { output: out, status, .. } = &mut call.body {
            *out = output(&Rng::new(i as u64 + 1), 900);
            *status = ToolStatus::Done;
        }
        win.handle(UiEvent::Service(Event::ItemChanged { item: call }));
    });

    d.pointer_move(800.0, 400.0);
    d.update();
    d.paint();
    run("scroll 3 px", &mut d, 200, |d, i| {
        d.scroll(if i < 100 { -3.0 } else { 3.0 });
    });
    run("pointer move over the chat", &mut d, 300, |d, i| d.pointer_move(400.0 + (i % 50) as f32 * 12.0, 80.0 + (i % 40) as f32 * 14.0));

    // Scrolled far up: the stream grows out of view.
    d.scroll(-1e7);
    d.update();
    d.paint();
    let reply2 = Item { id: Id::new(), body: ItemBody::AssistantMessage { text: String::new(), streaming: true }, ..reply.clone() };
    win.handle(UiEvent::Service(Event::ItemAdded { item: reply2.clone() }));
    d.update();
    d.paint();
    run("stream a word, end out of view", &mut d, 300, |_, i| {
        win.handle(UiEvent::Service(Event::TextAppended { thread: long, item: reply2.id, delta: word(i) }));
    });
    println!("\nresident memory at the end {} kB", rss_kb());
}
