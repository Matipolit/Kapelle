//! The window's paddings, gaps and sizes are on zax's 4 px grid, or 2 px between two lines that
//! belong together.

use kapelle_core::protocol::Event;

use super::bench::{Rng, driver, items, open, sidebar};
use super::state::Page;
use crate::shared::threads::UiEvent;

#[test]
fn the_window_is_on_the_grid() {
    let dir = tempfile::tempdir().unwrap();
    let (mut d, win) = driver(dir.path());
    let rng = Rng::new(1);
    let (projects, threads) = sidebar(&rng);
    let thread = threads[0].thread.id;
    win.handle(UiEvent::Service(Event::Sidebar { projects, threads, scratch: None, here: None }));
    open(&mut d, &win, thread, &items(&rng, thread, 200), &mut Vec::new());
    let mut off = std::collections::BTreeSet::new();
    let project = win.projects()[0].id;
    for page in [Page::Chat, Page::Settings, Page::Computers, Page::Import, Page::AddProject { on: None }, Page::WhereItRuns { project }] {
        win.show_page(page.clone());
        d.update();
        for line in d.design_lint() {
            // `"text" (node): gap 6 is off the 4 px grid`
            let Some((node, what)) = line.strip_suffix(" is off the 4 px grid").and_then(|line| line.rsplit_once(": ")) else { continue };
            // Icons and marks have sizes of their own.
            let mark = node.starts_with("a box") && (what.starts_with("width") || what.starts_with("height"));
            if !mark && !what.ends_with(" 2") {
                off.insert(format!("{page:?}: {} {what}", node.split(" (").next().unwrap()));
            }
        }
    }
    assert!(off.is_empty(), "off the grid:\n{}", off.into_iter().collect::<Vec<_>>().join("\n"));
}
