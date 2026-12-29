//! Files read for the reader, through the service.

use crate::common;

use common::*;
use kapelle_core::model::{Id, ThreadState};
use kapelle_core::protocol::{Command, Event, FileBody};

fn opened(h: &Harness, request: Id) -> Event {
    h.wait(|e| matches!(e, Event::FileOpened { request: of, .. } if *of == request))
}

#[test]
fn a_file_is_read_through_the_service() {
    let h = Harness::new("turn");
    std::fs::create_dir(h.project_dir().join("docs")).unwrap();
    std::fs::write(h.project_dir().join("docs/a.md"), "# A\n").unwrap();
    let request = Id::new();
    h.send(Command::ReadFile { request, project: h.project(), thread: None, target: "docs/a.md:3".into() });
    let Event::FileOpened { path, display, line, markdown, body, .. } = opened(&h, request) else { unreachable!() };
    assert_eq!(path, h.project_dir().join("docs/a.md"));
    assert_eq!((display.as_str(), line, markdown), ("docs/a.md", Some(3), true));
    assert_eq!(body, FileBody::Text { text: "# A\n".into() });
    // It is read anew each time: an agent may be changing it.
    std::fs::write(h.project_dir().join("docs/a.md"), "# B\n").unwrap();
    let again = Id::new();
    h.send(Command::ReadFile { request: again, project: h.project(), thread: None, target: "docs/a.md".into() });
    assert!(matches!(opened(&h, again), Event::FileOpened { body: FileBody::Text { text }, line: None, .. } if text == "# B\n"));
}

#[test]
fn a_file_that_is_not_there() {
    let h = Harness::new("turn");
    let request = Id::new();
    h.send(Command::ReadFile { request, project: h.project(), thread: None, target: "nope.rs".into() });
    let Event::FileOpened { display, markdown, body, .. } = opened(&h, request) else { unreachable!() };
    assert_eq!((display.as_str(), markdown, body), ("nope.rs", false, FileBody::Missing));
}

#[test]
fn a_file_outside_the_project() {
    let h = Harness::new("turn");
    let outside = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(outside.path(), "fn main() {}\n").unwrap();
    let request = Id::new();
    h.send(Command::ReadFile { request, project: h.project(), thread: None, target: outside.path().display().to_string() });
    let Event::FileOpened { display, body, .. } = opened(&h, request) else { unreachable!() };
    assert_eq!(display, outside.path().display().to_string());
    assert_eq!(body, FileBody::Text { text: "fn main() {}\n".into() });
}

#[test]
fn an_unknown_project() {
    let h = Harness::new("turn");
    let request = Id::new();
    h.send(Command::ReadFile { request, project: Id::new(), thread: None, target: "docs/a.md".into() });
    let Event::FileOpened { path, body, .. } = opened(&h, request) else { unreachable!() };
    assert_eq!((path, body), ("docs/a.md".into(), FileBody::Missing));
}

/// The files in the folder of `project` (or of `thread`'s own) as the window is told them: their
/// paths, or why there are none.
fn files(h: &Harness, project: Id, thread: Option<Id>) -> Result<Vec<String>, String> {
    let request = Id::new();
    h.send(Command::ListFiles { request, project, thread });
    let Event::FilesListed { paths, problem, .. } = h.wait(|e| matches!(e, Event::FilesListed { request: of, .. } if *of == request)) else { unreachable!() };
    problem.map_or(Ok(paths), Err)
}

#[test]
fn a_projects_files_are_listed() {
    let h = Harness::new("turn");
    std::fs::create_dir(h.project_dir().join("docs")).unwrap();
    std::fs::write(h.project_dir().join("docs/a.md"), "").unwrap();
    assert_eq!(files(&h, h.project(), None), Ok(vec!["docs/".into(), "docs/a.md".into()]));
    // Anew each time: an agent may have made one.
    std::fs::write(h.project_dir().join("b.md"), "").unwrap();
    assert_eq!(files(&h, h.project(), None).unwrap().len(), 3);
    // A scratch chat's are those of its own folder.
    let chat = Id::new();
    h.send(send(chat, h.scratch(), "hello"));
    let folder = h.wait_thread(chat, |v| v.state == ThreadState::Active).thread.folder.unwrap();
    std::fs::write(folder.join("mine.txt"), "").unwrap();
    assert_eq!(files(&h, h.scratch(), Some(chat)), Ok(vec!["mine.txt".into()]));
    // What isn't there is said.
    assert!(files(&h, Id::new(), None).is_err());
    std::fs::remove_dir_all(h.project_dir()).unwrap();
    let problem = files(&h, h.project(), None).unwrap_err();
    assert!(problem.starts_with(&format!("Kapelle couldn't read {}", h.project_dir().display())), "{problem}");
}

#[test]
fn an_image_is_read_for_the_reader() {
    let h = Harness::new("turn");
    std::fs::create_dir(h.project_dir().join("render")).unwrap();
    std::fs::write(h.project_dir().join("render/a.png"), b"\x89PNG\r\n\x1a\nrest").unwrap();
    let request = Id::new();
    h.send(Command::ReadFile { request, project: h.project(), thread: None, target: "render/a.png".into() });
    let Event::FileOpened { display, markdown, body, .. } = opened(&h, request) else { unreachable!() };
    assert_eq!((display.as_str(), markdown), ("render/a.png", false));
    assert_eq!(body, FileBody::Image { url: "data:image/png;base64,iVBORw0KGgpyZXN0".into() });
}
