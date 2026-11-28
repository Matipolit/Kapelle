# Images in the Reader Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The reader shows an image file as a picture, fitted and zoomable, for projects here and on a PC; a click on an image in the chat opens it there.

**Architecture:** `FileBody` gains `Image { url }` and `NotImage`. One function, `files::file_body`, turns a file's bytes into what the reader shows, for files read here and on a PC alike; the limit a file is read with (`files::read_limit`) depends on whether its name is an image's. The window gets a `readerImage` property and state `image`; a new `ImageView.qml` does fit, zoom and panning, and the reader shows it.

**Tech Stack:** Rust (kapelle-core, kapelle app via qtbridge), QML with Kirigami, QtTest for QML.

**Spec:** `docs/superpowers/specs/2026-11-28-kapelle-reader-images-design.md`

## Global Constraints

- Image names, case-insensitive: `png`, `jpg`, `jpeg`, `gif`, `webp`, `bmp`, `svg`.
- Image limit here: `files::MAX_IMAGE_BYTES` (20 MB); from a PC: `MAX_IMAGE_ASKED` (`remote_files.rs`, ~15 MB); text limit stays `MAX_FILE_BYTES` (2 MB).
- What a PC is asked doesn't change shape (`Request::ReadFile { path, max }`), so an older PC still answers.
- No database change (`SCHEMA_VERSION` stays); the version moves by a patch at merge (CLAUDE.md), not on this branch.
- Never run `cargo fmt`; match the surrounding style by hand (long lines, comments in the project's plain voice).
- Work in a worktree on branch `reader-images`; symlink its `target` to the main checkout's (`~/.claude/CLAUDE.md`), never `cargo clean`.
- QML labels showing outside text say `textFormat:` (`tools/check-qml-text.py` must pass).

## Review Focus

1. A render over 2 MB on a PC (the usual case: 1464×812 PNGs) must show, not "too large" — test in Task 1 (`big_renders_on_the_pc_are_shown`).
2. Reload after the agent rendered over the file shows the new picture and keeps the zoom; another file starts fitted — test in Task 2 (`test_show_keeps_or_fits`).
3. A file named `.png` that isn't one says "This isn't an image Kapelle can show", not "isn't a text file" — test in Task 1 (`file_body_by_name`).
4. A folder named like an image (`render.png/`) still says "It is a folder." — test in Task 1 (`read_for_the_reader`, and on the PC in `big_renders_on_the_pc_are_shown`).
5. An image between `MAX_IMAGE_ASKED` and `MAX_IMAGE_BYTES` on a PC, whose size alone came, says too large rather than "not an image" — test in Task 1 (`big_renders_on_the_pc_are_shown`).

---

### Task 1: The service reads images for the reader

**Files:**
- Modify: `crates/core/src/protocol.rs` (`FileBody`, and its round-trip test list near line 623)
- Modify: `crates/core/src/files.rs` (`read`, `text_body` → `file_body`, new `is_image_name`, `read_limit`; unit tests)
- Modify: `crates/core/src/service/remote_files.rs` (`read_remote_file`, `file_read`)
- Modify: `crates/app/src/ui.rs` only as far as needed to compile: the `match body` in `UiEvent::File` handling (~line 1002) gets `FileBody::Image { .. } | FileBody::NotImage => "notText"` for now; Task 3 replaces it.
- Test: `crates/core/tests/service_files.rs`, `crates/core/tests/service_machines.rs`

**Interfaces:**
- Produces:
  - `FileBody::Image { url: String }` (a `data:<type>;base64,…` URL) and `FileBody::NotImage`; serde kinds `image`, `notImage`.
  - `pub fn files::is_image_name(path: &Path) -> bool`
  - `pub fn files::read_limit(path: &Path) -> u64` — `MAX_IMAGE_BYTES` for an image name, else `MAX_FILE_BYTES`.
  - `pub fn files::file_body(path: &Path, bytes: Vec<u8>, size: u64) -> FileBody` — replaces `text_body` (remove it; update its callers).
  - `files::read(path)` keeps its signature; reads up to `read_limit(path)`.

- [ ] **Step 1: Write the failing unit tests in `files.rs`**

```rust
#[test]
fn image_names() {
    assert!(is_image_name(Path::new("render/a.PNG")) && is_image_name(Path::new("b.jpeg")) && is_image_name(Path::new("c.svg")));
    assert!(!is_image_name(Path::new("a.rs")) && !is_image_name(Path::new("png")) && !is_image_name(Path::new("a.png.txt")));
    assert_eq!(read_limit(Path::new("a.webp")), MAX_IMAGE_BYTES);
    assert_eq!(read_limit(Path::new("a.md")), MAX_FILE_BYTES);
}

#[test]
fn file_body_by_name() {
    let png = b"\x89PNG\r\n\x1a\nrest".to_vec();
    let url = "data:image/png;base64,iVBORw0KGgpyZXN0".to_owned();
    assert_eq!(file_body(Path::new("a.png"), png.clone(), 12), FileBody::Image { url: url.clone() });
    // Not named as one, but its bytes are an image's.
    assert_eq!(file_body(Path::new("render"), png.clone(), 12), FileBody::Image { url });
    assert_eq!(file_body(Path::new("a.png"), b"hello".to_vec(), 5), FileBody::NotImage);
    // An image's name takes the image's limit, anything else the text's.
    assert_eq!(file_body(Path::new("a.png"), Vec::new(), MAX_IMAGE_BYTES + 1), FileBody::TooLarge { bytes: MAX_IMAGE_BYTES + 1 });
    assert!(matches!(file_body(Path::new("a.png"), [png.clone(), vec![0; MAX_FILE_BYTES as usize]].concat(), MAX_FILE_BYTES + 12), FileBody::Image { .. }));
    assert_eq!(file_body(Path::new("render"), Vec::new(), MAX_FILE_BYTES + 1), FileBody::TooLarge { bytes: MAX_FILE_BYTES + 1 });
    assert_eq!(file_body(Path::new("a.txt"), b"hi\n".to_vec(), 3), FileBody::Text { text: "hi\n".into() });
    assert_eq!(file_body(Path::new("a.bin"), vec![0x66, 0x00], 2), FileBody::NotText);
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg'/>".to_vec();
    assert!(matches!(file_body(Path::new("a.svg"), svg.clone(), 41), FileBody::Image { url } if url.starts_with("data:image/svg+xml;base64,")));
    // Without its name an SVG is text.
    assert!(matches!(file_body(Path::new("a.xml"), svg, 41), FileBody::Text { .. }));
}

#[test]
fn read_for_the_reader() {
    let dir = tempfile::tempdir().unwrap();
    let big = [b"\x89PNG\r\n\x1a\n".as_slice(), &vec![0; MAX_FILE_BYTES as usize]].concat();
    std::fs::write(dir.path().join("big.png"), &big).unwrap();
    assert!(matches!(read(&dir.path().join("big.png")), FileBody::Image { .. }));
    std::fs::create_dir(dir.path().join("shots.png")).unwrap();
    assert_eq!(read(&dir.path().join("shots.png")), FileBody::Unreadable { message: IS_A_FOLDER.into() });
    assert_eq!(read(&dir.path().join("gone.png")), FileBody::Missing);
}
```

Also rename the existing `text_body` test cases to `file_body(Path::new("a"), …)` and add `FileBody::Image { url: "data:image/png;base64,AA==".into() }` and `FileBody::NotImage` to the round-trip list in `protocol.rs`.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p kapelle-core --lib files::`
Expected: compile errors: `is_image_name`, `read_limit`, `file_body`, `FileBody::Image` not found.

- [ ] **Step 3: Implement in `protocol.rs` and `files.rs`**

`FileBody` gets `Image { url: String }` (doc: as `ImageBody::Image`) and `NotImage`. `file_body`: an image name → `TooLarge` past `MAX_IMAGE_BYTES`, else `image_type` → `Image`, else `NotImage`; any other name → `TooLarge` past `MAX_FILE_BYTES`, then `image_type` → `Image`, then the old text rules. Build the URL as `image_body` does (share a small helper; `image_body` stays for chat images). `read` reads `read_limit(path) + 1` at most and ends in `file_body`; its folder/not-a-file checks stay first. Update the module's doc comment ("Files an agent points at, for the reader": text or an image).

- [ ] **Step 4: Run them to see them pass**

Run: `cargo test -p kapelle-core --lib files:: protocol::`
Expected: PASS.

- [ ] **Step 5: Write the failing service tests**

In `crates/core/tests/service_files.rs`:

```rust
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
```

In `crates/core/tests/service_machines.rs`, beside `images_on_the_pc_are_shown`:

```rust
#[test]
fn big_renders_on_the_pc_are_shown() {
    let pc = Pc::start(MACHINE);
    let ways = Ways::new(&[("pc", &pc)]);
    let h = Harness::with_config("turn", config_with(json!([{ "name": "PC", "ssh": "pc" }])), ways.dialer());
    let folder = pc.folder("work");
    std::fs::create_dir(folder.join("render")).unwrap();
    let png = b"\x89PNG\r\n\x1a\n".as_slice();
    // Over the text limit, as a render often is.
    std::fs::write(folder.join("render/kz10.png"), [png, &vec![0; MAX_FILE_BYTES as usize]].concat()).unwrap();
    // Over what a PC is asked for, under what is shown here: its size alone comes.
    std::fs::write(folder.join("render/huge.png"), [png, &vec![0; 16 << 20]].concat()).unwrap();
    std::fs::write(folder.join("render/fake.png"), "not a picture").unwrap();
    std::fs::write(folder.join("render/noname"), b"\x89PNG\r\n\x1a\nrest").unwrap();
    std::fs::create_dir(folder.join("render/frames.png")).unwrap();
    let project = project_on(&h, &folder);
    assert!(matches!(opened(&h, project, "render/kz10.png").4, FileBody::Image { url } if url.starts_with("data:image/png;base64,")));
    assert!(matches!(opened(&h, project, "render/huge.png").4, FileBody::TooLarge { bytes } if bytes > MAX_FILE_BYTES));
    assert_eq!(opened(&h, project, "render/fake.png").4, FileBody::NotImage);
    assert_eq!(opened(&h, project, "render/noname").4, FileBody::Image { url: "data:image/png;base64,iVBORw0KGgpyZXN0".into() });
    assert_eq!(opened(&h, project, "render/frames.png").4, FileBody::Unreadable { message: "It is a folder.".into() });
}
```

- [ ] **Step 6: Run them to see the PC one fail**

Run: `cargo test -p kapelle-core --test service_files --test service_machines -- image render`
Expected: `an_image_is_read_for_the_reader` passes already (local `read` was changed); `big_renders_on_the_pc_are_shown` fails on `kz10.png` with `TooLarge`.

- [ ] **Step 7: Implement in `remote_files.rs`**

`read_remote_file` asks with `max: files::read_limit(&found.path).min(MAX_IMAGE_ASKED)`. In `file_read`, a `FileKind::File` whose `size` is over that same limit for `path` (the reply's) and whose bytes didn't come is `FileBody::TooLarge { bytes: size }`; otherwise `files::file_body(Path::new(&path), bytes.into(), size)`.

- [ ] **Step 8: Run the core tests**

Run: `cargo test -p kapelle-core`
Expected: PASS (all; the existing `the_reader_reads_files_on_the_pc` still gives `TooLarge` for `big.log` and `NotText` for `blob`).

- [ ] **Step 9: Make the app compile and commit**

Run: `cargo build -p kapelle` (with the stopgap arm in `ui.rs`). Expected: builds.

```bash
git add crates/core crates/app/src/ui.rs
git commit -m "Service: the reader is given images, here and on a PC"
```

---

### Task 2: An image view that fits and zooms

**Files:**
- Create: `crates/app/src/qml/ImageView.qml`
- Create: `crates/app/tests/qml/tst_image_view.qml`
- Create: `crates/app/tests/qml/data/wide.png` (800×400, any content: `python3 -c` with `zlib`, or `magick -size 800x400 xc:teal`)
- (No registration needed: `build.rs` compiles and embeds everything in `src/qml`.)

**Interfaces:**
- Produces (`ImageView`, an `Item` to be anchored to fill):
  - `function show(url: string, keepView: bool)` — shows `url`; with `keepView`, the zoom and the place stay as they were (Reload), else it starts fitted.
  - `readonly property real zoom` — the picture's scale, 1 = its own size.
  - `readonly property bool fitted` — it follows the window's size.
  - `readonly property size imageSize` — the picture's own size in pixels (0×0 until loaded).
  - `function zoomIn()`, `function zoomOut()` — by 1.25, around the view's centre.
  - `function zoomAt(factor: real, point: point)` — `point` in the view's coordinates stays over the same pixel.
  - `function fit()`, `function actualSize()`.

- [ ] **Step 1: Write the failing QML test**

`tst_image_view.qml` (header `// Run with tools/qml-tests.sh.`, like `tst_wheel_scroller.qml`), a 400×400 `ImageView`, `TestCase { when: windowShown }`, each test calling `view.show(Qt.resolvedUrl("data/wide.png"), false)` and waiting with `tryCompare(view.imageSize, "width", 800)`:

```qml
function test_fits_and_never_enlarges() {
    compare(view.fitted, true)
    fuzzyCompare(view.zoom, 0.5, 0.001)
    view.width = 2000
    fuzzyCompare(view.zoom, 1, 0.001)   // fitted, but never past its own size
    view.width = 400
    fuzzyCompare(view.zoom, 0.5, 0.001)
}
function test_zoom_and_back() {
    view.zoomIn()
    fuzzyCompare(view.zoom, 0.625, 0.001)
    compare(view.fitted, false)
    view.width = 300                      // zoomed: the window's size doesn't change it
    fuzzyCompare(view.zoom, 0.625, 0.001)
    view.width = 400
    view.actualSize()
    fuzzyCompare(view.zoom, 1, 0.001)
    view.fit()
    compare(view.fitted, true)
    fuzzyCompare(view.zoom, 0.5, 0.001)
}
function test_zoom_keeps_the_pixel_under_the_pointer() {
    view.actualSize()
    const before = view.mapToPicture(Qt.point(100, 120))
    view.zoomAt(2, Qt.point(100, 120))
    const after = view.mapToPicture(Qt.point(100, 120))
    fuzzyCompare(after.x, before.x, 1)
    fuzzyCompare(after.y, before.y, 1)
}
function test_show_keeps_or_fits() {
    view.zoomIn()
    view.show(Qt.resolvedUrl("data/wide.png"), true)
    fuzzyCompare(view.zoom, 0.625, 0.001)
    view.show(Qt.resolvedUrl("data/wide.png"), false)
    compare(view.fitted, true)
}
function test_ctrl_wheel_zooms() {
    const was = view.zoom
    mouseWheel(view, 200, 200, 0, 120, Qt.NoButton, Qt.ControlModifier)
    verify(view.zoom > was)
}
```

(`mapToPicture(point) -> point`: a view point in the picture's own pixels; part of `ImageView`'s interface, for this test.)

- [ ] **Step 2: Run it to see it fail**

Run: `QT_QPA_PLATFORM=offscreen tools/qml-tests.sh -- tst_image_view` (or with no filter)
Expected: FAIL, `ImageView` is not a type.

- [ ] **Step 3: Implement `ImageView.qml`**

A `Flickable` (not `QQC2.ScrollView`, see `WheelScroller`'s note) with `VisibleScrollBar`s, holding an `Image` (`asynchronous: true`, `smooth`, `mipmap` when below 1) sized `imageSize × zoom`, centred while smaller than the view. Fitted zoom is `Math.min(1, width / w, height / h)`, kept while `fitted`. Zoom bounds: `Math.min(0.1, fittedZoom)` to 8. Ctrl+wheel calls `zoomAt(1.25 ** (angleDelta.y / 120), point)`; a plain wheel scrolls (`WheelScroller`). Dragging pans. `show(url, false)` sets `fitted = true` once the new picture is `Ready`; `show(url, true)` keeps `zoom` and `contentX/Y`. The background is `Kirigami.Theme.backgroundColor` of the `View` set; no checkerboard.

- [ ] **Step 4: Run it to see it pass**

Run: `QT_QPA_PLATFORM=offscreen tools/qml-tests.sh`
Expected: all QML tests PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/app/src/qml/ImageView.qml crates/app/tests/qml
git commit -m "Window: an image view that fits the window and zooms"
```

---

### Task 3: The reader shows images; chat images open in it

**Files:**
- Modify: `crates/app/src/ui.rs` (session property `readerImage`, the `UiEvent::File` mapping, remove `image_path` slot and `image_file` + its test `…image_file…` near line 3175)
- Modify: `crates/app/src/qml/Reader.qml`
- Modify: `crates/app/src/qml/rows/ImageRow.qml`
- Modify: `README.md` ("The reader" and "Images" bullets)

**Interfaces:**
- Consumes: `FileBody::Image { url }`, `FileBody::NotImage` (Task 1); `ImageView` (Task 2).
- Produces: session `readerImage: string` (`""` unless the state is `image`), `readerState` values `image` and `notImage` besides the old ones.

- [ ] **Step 1: Write the failing Rust test in `ui.rs`'s tests**

```rust
#[test]
fn an_image_reaches_the_reader() {
    let ui = bare_ui();
    let project = project("render", None);
    ui.service_event(Event::Sidebar { projects: vec![project.clone()], threads: Vec::new(), scratch: None });
    let read = |body: FileBody| {
        let request = Id::new();
        *ui.reading.borrow_mut() = Some((request, project.id, "a.png".into()));
        ui.handle(UiEvent::File { request, path: "/w/a.png".into(), display: "a.png".into(), line: None, markdown: false, body, rows: Vec::new() });
        let session = ui.session.borrow();
        (session.reader_state.clone(), session.reader_image.clone())
    };
    assert_eq!(read(FileBody::Image { url: "data:image/png;base64,AA==".into() }), ("image".into(), "data:image/png;base64,AA==".into()));
    assert_eq!(read(FileBody::NotImage), ("notImage".into(), String::new()));
    assert_eq!(read(FileBody::Text { text: "hi".into() }), ("text".into(), String::new()));
}
```

- [ ] **Step 2: Run it to see it fail**

Run: `cargo test -p kapelle --bin kapelle an_image_reaches_the_reader`
Expected: FAIL to compile (`reader_image` unknown).

- [ ] **Step 3: Implement in `ui.rs`**

Add `reader_image: String` beside `reader_text` with `qproperty!("readerImage", Member = reader_image, Notify = reader_changed)`, cleared with the others; replace Task 1's stopgap arm with `Image { url }` → `"image"` (and `reader_image = url`) and `NotImage` → `"notImage"`. Remove the `image_path` slot, `image_file`, and the test lines that use it (keep the rest of that test if it checks other things).

- [ ] **Step 4: Run it to see it pass**

Run: `cargo test -p kapelle`
Expected: PASS.

- [ ] **Step 5: Show images in `Reader.qml`**

- `readonly property bool isImage: session.readerState === "image"`; an `ImageView { id: picture; anchors.fill: parent; visible: page.isImage }`.
- `property string imagePath: ""` — the image shown last. In `Component.onCompleted` and `onReaderChanged`: when `isImage`, `picture.show(session.readerImage, session.readerPath === page.imagePath)` then `page.imagePath = session.readerPath`; otherwise `page.imagePath = ""`.
- Actions: a new one, visible only for images: `text: picture.fitted ? "Actual size" : "Fit"`, icons `zoom-original` / `zoom-fit-best`, toggling `actualSize()` / `fit()`. Mention: `visible: page.isText`. Source: unchanged (`page.markdown` is false for images).
- Shortcuts, enabled only while `isImage`: `StandardKey.ZoomIn` (also `"Ctrl+="`) → `zoomIn()`, `StandardKey.ZoomOut` → `zoomOut()`, `"Ctrl+0"` → `fit()`.
- The placeholder: hidden while `isImage`; add `"notImage": "This isn't an image Kapelle can show"`.

- [ ] **Step 6: Open chat images in the reader, in `ImageRow.qml`**

Drop `path` and the `Backend.imagePath` call; the picture's tap calls `Backend.openFile(row.text)` and the cursor is the pointing hand, here and on a PC. Update the comment at the top.

- [ ] **Step 7: Update `README.md`**

"The reader:" bullet: an image file is shown as a picture, fitted to the window, Ctrl+wheel or Ctrl+/− zoom, Ctrl+0 fits again, Reload shows it as it is now; here and on a PC. "Images" bullet: a click opens one in the reader.

- [ ] **Step 8: Check the QML and the app**

Run: `tools/check-qml-text.py && QT_QPA_PLATFORM=offscreen tools/qml-tests.sh && cargo build -p kapelle && tools/qml-smoke.sh`
Expected: all pass. Then run Kapelle on throwaway data with a project holding a large PNG (`cargo run -p kapelle -- --data imgtest`), ask an agent to Read it (or open it with `--open-file`), and check: the picture fits; Ctrl+wheel zooms at the pointer; Actual size / Fit toggle; Reload keeps the zoom; Esc closes; a `.png` that is text says "This isn't an image Kapelle can show"; an image in the agent's Markdown opens in the reader on click.

- [ ] **Step 9: Commit**

```bash
git add crates/app README.md
git commit -m "Window: the reader shows images, and images in the chat open in it"
```
