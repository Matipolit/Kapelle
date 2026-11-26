# Pasting images into a message: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ctrl+V in the composer adds clipboard images to the message; Claude gets them as image blocks and the thread shows them.

**Architecture:** The window encodes the clipboard image (C++/Qt Gui through cxx) and sends it as base64 in `Command::Send`. The service saves each image under `data_dir/pasted/` and appends a Markdown image link to the message text, so the text alone carries the images through the store, queue and thread view. When a message is delivered, the links that point into the pasted folder are read back and sent as image content blocks.

**Tech Stack:** Rust (core, app), Qt 6 Quick/Kirigami QML, cxx, serde.

**Spec:** `docs/superpowers/specs/2026-11-26-kapelle-paste-images-design.md`

## Global Constraints

- Never run `cargo fmt`; match surrounding style by hand (long lines, comments in plain English, doc comments on everything public).
- No new crate dependencies in core; base64 decoding goes next to the existing `files::base64`.
- Media types taken: `image/png`, `image/jpeg`, `image/gif`, `image/webp`. Max decoded size per image: `MAX_PASTED_BYTES = 3_750_000`.
- Markdown written per image: `![Pasted image](<absolute path>)`, each on its own line, after the text, separated from it by one blank line.
- Window: scale to fit 2000 px long edge; PNG, or JPEG quality 85 when the PNG is over 3.75 MB. Composer holds at most 12 MB of base64 at once.
- No `SCHEMA_VERSION` or `PROTOCOL_VERSION` change.
- Run tests with `cargo test -p kapelle-core` / `cargo test -p kapelle` from this checkout (shared target with other worktrees: touch a changed source before trusting a run).

## Review Focus

- A queued message with images, delivered later: Claude still gets the image blocks (Task 3 test).
- A held message taken back into the composer (`take_queued`) and resent: its links stay in the text and the images go again (Task 3 test covers delivery from text with links and no `images`).
- A hand-written `![x](/tmp/a.png)` in a message is never attached (Task 2 and Task 3 tests).
- A pasted file deleted from disk before delivery: the message still goes, without that image (Task 3 test).
- Pasting text (no image on the clipboard) still pastes text (Task 4 manual check).

---

### Task 1: Images in the command and on the wire

**Files:**
- Modify: `crates/core/src/protocol.rs` (new `PastedImage`, `Command::Send.images`, tests)
- Modify: `crates/core/src/agent/mod.rs` (`SessionCommand::User`)
- Modify: `crates/core/src/agent/claude/wire.rs` (`user_line`, `our_lines` test)
- Modify: `crates/core/src/agent/claude/mod.rs:217` (pass images)
- Modify: every `Command::Send {` and `SessionCommand::User {` site (`grep -rn`), adding `images: vec![]` / `images: Vec::new()` for now; `crates/core/tests/common/mod.rs:154` `send()` too.

**Interfaces:**
- Produces: `protocol::PastedImage { media_type: String, data: String }` (serde camelCase, `Clone, Debug, PartialEq, Serialize, Deserialize`), `data` is standard base64 without line breaks.
- Produces: `Command::Send { …, #[serde(default)] images: Vec<PastedImage> }`.
- Produces: `SessionCommand::User { text: String, images: Vec<PastedImage> }`.
- Produces: `wire::user_line(text: &str, images: &[PastedImage]) -> String`.

- [ ] **Step 1: Write the failing tests**

In `protocol.rs` tests: the `every_command_round_trips` `Send` case gains `images: vec![PastedImage { media_type: "image/png".into(), data: "iVBO".into() }]`; new test `send_without_images_still_reads`: JSON of a `Send` with the `images` key removed (`serde_json::to_value`, `.as_object_mut().remove("images")`) deserializes to the same `Send` with `images` empty.

In `wire.rs` `our_lines`: `user_line("hi", &[png])` where `png = PastedImage { media_type: "image/png".into(), data: "AAAA".into() }` gives `content[0] == {"type":"text","text":"hi"}` and `content[1] == {"type":"image","source":{"type":"base64","media_type":"image/png","data":"AAAA"}}`; `user_line("hi", &[])["message"]["content"]` has length 1.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p kapelle-core --lib protocol wire`
Expected: compile errors (no `PastedImage`, `user_line` takes one argument).

- [ ] **Step 3: Implement** the type, the field, `SessionCommand::User.images`, `user_line` (an image block per image after the text block), the call in `agent/claude/mod.rs` and `images: vec![]` at every other site so the tree builds.

- [ ] **Step 4: Run all core tests**

Run: `cargo test -p kapelle-core`
Expected: all pass. Also `cargo build -p kapelle` builds.

- [ ] **Step 5: Commit**

`git commit -am "Protocol: a message can carry pasted images"`

---

### Task 2: Pasted image files

**Files:**
- Modify: `crates/core/src/files.rs` (helpers + unit tests)
- Modify: `crates/core/src/config.rs` (`Paths::pasted_dir`)
- Modify: `crates/core/src/model.rs:182` (`first_line_title`) and its tests

**Interfaces:**
- Consumes: `PastedImage` (Task 1).
- Produces (all in `files.rs`):
  - `pub const MAX_PASTED_BYTES: usize = 3_750_000;`
  - `pub fn save_pasted(dir: &Path, image: &PastedImage) -> Result<PathBuf, String>`: checks media type (the four), decodes base64, checks size, creates `dir`, writes `<Id::new()>.<png|jpg|gif|webp>`, returns its path. `Err` is words for the user: `"Kapelle can't send an image of type …"`, `"A pasted image is too large (N MB)."`, `"A pasted image isn't valid."`, `"Kapelle couldn't save a pasted image: …"`.
  - `pub fn pasted_markdown(paths: &[PathBuf]) -> String`: `![Pasted image](<path>)` lines joined by `\n`.
  - `pub fn pasted_in(text: &str, dir: &Path) -> Vec<PathBuf>`: the targets of Markdown images in `text` (via `pulldown_cmark`, as `markdown.rs` finds `Block::Image`) whose path, normalized, is directly inside `dir`, in order.
  - `pub fn load_pasted(path: &Path) -> Option<PastedImage>`: via `read_image`; `Image { url }` → split the `data:<type>;base64,` URL; anything else `None`.
  - `fn base64_decode(text: &str) -> Option<Vec<u8>>` next to `base64`.
- Produces: `Paths::pasted_dir(&self) -> PathBuf` = `data_dir.join("pasted")`.
- Produces: `first_line_title` titles a first line that is only a Markdown image by its alt text (`"Pasted image"`).

- [ ] **Step 1: Write the failing tests** (in `files.rs` tests unless noted)

- `base64_decodes`: `base64_decode(&base64(x)) == Some(x)` for `b""`, `b"f"`, `b"fo"`, `b"foobar"`, `[0xff,0xfe,0]`; `base64_decode("not base64!") == None`.
- `pasted_images_save_and_load`: a tiny PNG (`b"\x89PNG\r\n\x1a\n"` + a few bytes) saved to a tempdir gives a `.png` path inside it; `load_pasted(&path) == Some(original)`.
- `pasted_images_are_checked`: `image/svg+xml` → `Err` containing "type"; `MAX_PASTED_BYTES + 1` bytes → `Err` containing "too large"; data `"%%%"` → `Err` containing "isn't valid"; nothing written in any case (dir empty or absent).
- `pasted_found_in_text`: with `dir = /d/pasted`, text `"see\n\n![Pasted image](/d/pasted/a.png)\n![x](/tmp/b.png)\n![Pasted image](/d/pasted/../c.png)\n![Pasted image](/d/pasted/e.jpg)"` gives `[/d/pasted/a.png, /d/pasted/e.jpg]`; `pasted_markdown(&[a, e])` round-trips through `pasted_in` to the same paths.
- In `model.rs` tests: `first_line_title("![Pasted image](/d/pasted/a.png)\n![Pasted image](/d/pasted/b.png)") == "Pasted image"`; `first_line_title("look\n\n![Pasted image](/x.png)") == "look"`.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p kapelle-core --lib files model`
Expected: compile errors for the missing functions.

- [ ] **Step 3: Implement** the helpers, `pasted_dir` and the title rule.

- [ ] **Step 4: Run**

Run: `cargo test -p kapelle-core --lib`
Expected: all pass.

- [ ] **Step 5: Commit**

`git commit -am "Files: pasted images saved, found in a message and read back"`

---

### Task 3: The service saves pasted images and sends them to Claude

**Files:**
- Modify: `crates/core/src/service/mod.rs:275` (`Command::Send` arm passes `images`)
- Modify: `crates/core/src/service/turns.rs:147` (`send` saves images, appends Markdown) and `:324` (`deliver` attaches)
- Modify: `crates/core/src/service/lifetime.rs:137` (resend after a lost conversation attaches)
- Test: `crates/core/tests/service_turns.rs`, `crates/core/tests/service_queue.rs`; helper in `crates/core/tests/common/mod.rs`

**Interfaces:**
- Consumes: Task 1 types; Task 2 `save_pasted`, `pasted_markdown`, `pasted_in`, `load_pasted`, `Paths::pasted_dir`.
- Produces: `Service::send(&mut self, thread, project, text, images: Vec<PastedImage>, model, permission_mode)`; a private `fn attachments(&self, text: &str) -> Vec<PastedImage>` (`pasted_in` + `load_pasted`, missing files skipped) used by both `deliver` and the lifetime resend.
- Produces (test helper): `common::user_images(log: &Path) -> Vec<Vec<Value>>`: per user stdin line, its `content` items after the first.

Saving happens first in `send`, before the scratch project or thread is made: any `Err` refuses with the original `text` and nothing saved (delete what this call already wrote). Then `text` becomes `text` + (`"\n\n"` if `text` isn't blank) + `pasted_markdown(..)`, and the rest of `send` runs on that text as today. A refusal later in `send` hands back that text with its links (the files stay; resending works from the links).

- [ ] **Step 1: Write the failing tests**

A shared `fn png() -> PastedImage` in `common` (the tiny PNG from Task 2, base64'd with a hand-written constant).

- `service_turns.rs::pasted_images_go_to_claude_and_stay_in_the_thread` (scenario `turn`): send `"look"` with `[png()]`; the `UserMessage` item's text starts with `"look\n\n![Pasted image]("` and its one path is inside `h.data_dir().join("pasted")` and exists (add `Harness::data_dir()` if missing); `user_texts(&h.log())[0]` equals that text; `user_images(&h.log())[0] == [json!({"type":"image","source":{"type":"base64","media_type":"image/png","data": png().data})]`.
- `service_turns.rs::a_message_of_images_alone`: text `""` with `[png()]`; thread title is `"Pasted image"`; the item text is just the link line.
- `service_turns.rs::an_image_kapelle_cant_send_is_refused`: `media_type: "image/svg+xml"` → `Event::SendFailed { text: "look", .. }` with message containing "type"; no thread in the sidebar; pasted dir empty or absent.
- `service_turns.rs::only_pasted_images_are_attached`: text `"![x](/tmp/a.png)"`, no images → `user_images` for it is empty.
- `service_turns.rs::a_pasted_image_gone_from_disk_is_left_out`: send text containing `![Pasted image](<pasted dir>/missing.png)`, no images → delivered, `user_images` empty.
- `service_queue.rs::a_queued_message_keeps_its_images`: follow the file's existing pattern for a message queued while a turn runs; the queued one is sent with `[png()]`; when it is delivered, its `user_images` entry has the image block.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p kapelle-core --test service_turns --test service_queue`
Expected: the new tests fail (no image block, no link in the text).

- [ ] **Step 3: Implement** as described above.

- [ ] **Step 4: Run**

Run: `cargo test -p kapelle-core`
Expected: all pass.

- [ ] **Step 5: Commit**

`git commit -am "Service: pasted images are saved with the message and sent to Claude"`

---

### Task 4: Pasting in the composer

**Files:**
- Create: `crates/app/src/clipboard.h`, `crates/app/src/clipboard.cpp`, `crates/app/src/clipboard.rs` (cxx bridge, as `qml_cache.rs` is)
- Modify: `crates/app/build.rs` (add the bridge and the `.cpp`, rerun-if-changed lines)
- Modify: `crates/app/src/main.rs` (`mod clipboard;`)
- Modify: `crates/app/src/ui.rs` (`paste_image` slot; `send(text, images)`; `send_failed` unchanged)
- Modify: `crates/app/src/qml/Composer.qml`, `crates/app/src/qml/Main.qml` (pending images per thread)
- Modify: `README.md` ("What works": a line on pasting images)

**Interfaces:**
- Consumes: `PastedImage`, `Command::Send.images` (Task 1).
- Produces: C++ `rust::Vec<uint8_t> kapelle::clipboard_image(rust::String &media_type)`: empty when the clipboard has no image; else encoded bytes per the Global Constraints, `media_type` set to `image/png` or `image/jpeg`. Uses `QGuiApplication::clipboard()->mimeData()->hasImage()`, `QImage::scaled(…, Qt::KeepAspectRatio, Qt::SmoothTransformation)`, `QBuffer` + `QImage::save`.
- Produces: `#[qslot] fn paste_image(&self) -> Value`: `null` when no image, else `{"mediaType": …, "data": <base64>, "url": "data:<type>;base64,<data>"}` (base64 via a small encoder in the app or a `pub` re-export of `files::base64` from core: make `files::base64` `pub` and use it).
- Produces: `#[qslot] fn send(&self, text: String, images: Value)`: `images` is the array of `{mediaType, data}`; deserialized into `Vec<PastedImage>`. A local command (`/model` …) with images is refused with `send_failed(text, "Images can't go with /<command>.")`.
- QML: `Composer.images` (array of `{mediaType, data, url}`), kept per thread in `Main.qml` alongside `drafts` (`imageDrafts`), saved/restored in `onThreadIdChanged` exactly as the text draft is.

- [ ] **Step 1: Clipboard bridge.** Write `clipboard.{h,cpp,rs}` and wire `build.rs` (modules list already includes `Gui`). Build: `cargo build -p kapelle` succeeds.

- [ ] **Step 2: Slots.** `paste_image` and the two-argument `send`; Composer's `send()` calls `Backend.send(text, images.map(i => ({mediaType: i.mediaType, data: i.data})))`, returns early only if text is blank **and** there are no images, then clears both. Run `cargo test -p kapelle` — passes (fix any test calling `send`).

- [ ] **Step 3: Composer UI.**
  - In `area`'s `Keys.onPressed`, before the Enter handling: on `event.matches(StandardKey.Paste)` or Shift+Insert, `const image = Backend.pasteImage()`; if not null, and the pending base64 total plus `image.data.length` is at most `12 * 1024 * 1024`, push it, `event.accepted = true`; over the limit, show `failure` with "That's as many images as one message can take."; null → leave the event alone (text pastes).
  - A `Flow` (or `RowLayout` in a horizontal `ScrollView`) above `field`, visible when `images.length > 0`: per image a thumbnail (`Image`, `source: modelData.url`, about `Kirigami.Units.gridUnit * 4` high, `PreserveAspectFit`) with a small `QQC2.ToolButton` (`icon.name: "edit-delete-remove"`, tooltip "Remove") over its corner that removes it.
  - Send button: `enabled: area.text.trim() !== "" || root.images.length > 0`.
  - Placeholder text unchanged.
  - `README.md`: under "What works", "**Pasting images:** Ctrl+V with an image on the clipboard adds it to the message, shown above the text until sent; Claude sees it, and the thread keeps it."

- [ ] **Step 4: Check it in the app** (use the `run` skill).
  - Copy an image (`wl-copy < some.png` or `xclip -selection clipboard -t image/png -i some.png`), Ctrl+V in the composer: a thumbnail appears; the × removes it.
  - Paste again, type "what is this?", Send: the thread shows the text and the image; Claude's reply describes the image.
  - Copy text, Ctrl+V: text pastes as before.
  - Switch thread with an image pending and back: it's still there.
  - Restart Kapelle: the sent image is still in the thread.

- [ ] **Step 5: Run everything**

Run: `cargo test` (workspace)
Expected: all pass.

- [ ] **Step 6: Commit**

`git commit -am "Composer: Ctrl+V pastes images into the message"`
