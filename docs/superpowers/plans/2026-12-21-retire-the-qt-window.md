# Retire the Qt window: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Kapelle has one window, the one drawn with zax; the Qt/QML window (`--qt`), its C++ and its Qt build go, so that computers stage 4 changes one window instead of two.

**Architecture:** The zax window already does everything the Qt one does (README "The window drawn with zax"). What it still takes from `crate::ui` is Qt-free logic, which moves to a new `crate::shared` module. The one real dependency on Qt left is image decoding and encoding (`clipboard.rs` → `clipboard.cpp`, Qt's `QImage`), which becomes pure Rust with the `image` crate. Then `ui/`, `qml/`, the C++ files, `build.rs` and the Qt dependencies are deleted, and the tools, packages and docs follow.

**Tech Stack:** Rust, the `image` crate (png, jpeg, gif, webp, bmp), zax.

**Spec:** the user's decision of 2026-12-21 ("Retire the Qt window", while planning computers stage 4); `CLAUDE.md`'s "until the Qt window goes".

## Global Constraints

- An older Kapelle restarting into this one may pass `--qt` (0.9.x's `start_again` adds it for a Qt window) or set `KAPELLE_QT=1`: both are accepted and ignored, with one `log::info!`, never an error. `--zax` stays a no-op too.
- Images keep today's behaviour exactly: at most `MAX_EDGE = 2000` px on a side; PNG unless it weighs more than `MAX_BYTES = 3_750_000` bytes, then JPEG at quality 85, 70, 50 (the first that fits), transparency flattened onto white; a camera's EXIF orientation applied (Qt's `setAutoTransform`); `decode` gives premultiplied RGBA. Extensions taken as images: `png jpg jpeg gif webp bmp`.
- Nothing the zax window does today may be lost. `--shot-up` (QML-only) and the typing-latency probe (`tools/perf/typing.sh`, C++-only) go, said so in the CHANGELOG.
- The version moves as a patch (`CLAUDE.md`: nothing an older Kapelle can't read).
- Never `cargo fmt`. Integration test files are modules of their folder's `main.rs`.

## Review Focus

1. A JPEG photo from a phone with EXIF orientation 6 (turned) must come out upright, as Qt gave it. (Task 1 tests it.)
2. A transparent PNG too heavy for PNG must go as a JPEG on white, not black. (Task 1 tests it.)
3. An image file that claims a huge size (a decompression bomb) must give `None`, not exhaust memory: `image::Limits` with `max_alloc = 512 MiB`. (Task 1 tests it.)
4. `kapelle --data x --after <pid> --qt`, as a 0.9.5 Qt window restarts, must open the zax window. (Task 3 tests it.)
5. The built binary must not link any Qt library (`ldd target/debug/kapelle | grep -ci qt` is 0), or a package without Qt fails to start. (Task 3 checks it.)

---

### Task 1: Images without Qt

**Files:**
- Create: `crates/app/src/images.rs` (replaces the Qt-free half of `clipboard.rs`)
- Modify: `crates/app/Cargo.toml` (`image = { version = "0.25", default-features = false, features = ["png", "jpeg", "gif", "webp", "bmp"] }`), `crates/app/src/main.rs` (`mod images;`), `crates/app/src/zwin/composer.rs` and `zwin/state.rs` (`crate::clipboard::` → `crate::images::`)
- Test: unit tests in `images.rs`

**Interfaces:**
- Produces: `pub struct Encoded { pub media_type: String, pub bytes: Vec<u8> }`; `pub fn image_file(path: &Path) -> Option<Encoded>`; `pub fn image_bytes(bytes: &[u8]) -> Option<Encoded>`; `pub fn decode(bytes: &[u8], max_edge: u32) -> Option<(u32, u32, Vec<u8>)>` (premultiplied RGBA, `max_edge` 0: not shrunk); `pub const IMAGE_EXTENSIONS`, `MAX_EDGE`, `MAX_BYTES`.

- [ ] **Step 1: Write the failing tests.** Carry over, with the same names and assertions, `image_files_are_encoded_as_pasted_ones`, `pasted_bytes_are_encoded_as_files_are`, `image_bytes_are_decoded_to_pixels_shrunk_to_an_edge`, `a_small_image_stays_as_it_is_in_png`, `a_large_image_is_scaled_to_fit`, `an_image_too_heavy_for_png_goes_as_jpeg` from `clipboard.rs:117-191` (their fixtures built with the `image` crate instead of `encode_rgba`). Add:
  - `a_photo_turned_by_its_camera_is_upright`: a 40×20 JPEG with EXIF orientation 6 → `decode` gives `(20, 40, _)` and `image_bytes` a PNG of 20×40.
  - `decoded_pixels_are_premultiplied`: one pixel RGBA (255, 0, 0, 128) → `(128, 0, 0, 128)`.
  - `a_heavy_transparent_png_goes_as_jpeg_on_white`: a noisy 2000×2000 PNG whose corner pixel is fully transparent → JPEG; decoded, that corner is within 8 of white.
  - `every_image_extension_is_read`: a 4×4 image saved as each of the six extensions → `image_file` is `Some`.
  - `an_image_that_claims_to_be_huge_is_refused`: a PNG header saying 100000×100000 → `decode` and `image_bytes` are `None`, quickly.
- [ ] **Step 2: Run** `cargo test -p kapelle --bin kapelle images::`. Expected: compile error (no `images`).
- [ ] **Step 3: Implement** with `image::ImageReader::with_format(..).with_guessed_format()`, `Limits { max_alloc: Some(512 << 20), .. }`, the decoder's `orientation()` applied to the `DynamicImage`, `resize` with `FilterType::Triangle` when an edge exceeds `MAX_EDGE`.
- [ ] **Step 4: Run** the same command. Expected: 11 passed. Then paste an image and a photo in the running zax window (scratch data): both show and send.
- [ ] **Step 5: Commit** "Images without Qt: the image crate decodes and encodes what is pasted and attached".

### Task 2: What the zax window takes from `ui` moves to `shared`

**Files:**
- Create: `crates/app/src/shared/mod.rs`, `shared/start.rs` (`Start`, `Backing`, `START`, `DATA_NAME`, `start_again`, `program_to_start`, `exe_replaced`, `exe_replaced_at`, `load_state`), `shared/held.rs` (`pasted_images`, `attached_files`, `attach_paths`, `held_file`, `held_image`, `image_problem`), `shared/threads.rs` (`UiEvent`, `opened`, `NewThreads`, `asks`, `id`, `Local`, `local_command`, `keep_tail`)
- Modify: every `crate::ui::` use in `main.rs`, `zwin/*`, `zwin/bench.rs`
- Test: the tests that cover these, moved from `ui/tests.rs` (:8, :23, :38, :48, :99, :1678, :1684) beside their code

- [ ] **Step 1: Move** each item unchanged (bodies and doc comments), but `start_again`, which no longer adds `--qt`. Move their tests with them.
- [ ] **Step 2: Run** `cargo test -p kapelle`. Expected: all pass, the moved tests among them; `grep -rn 'crate::ui' crates/app/src/zwin crates/app/src/main.rs` finds nothing.
- [ ] **Step 3: Commit** "The zax window's own logic in `shared`, out of the Qt window's `ui`".

### Task 3: The Qt window goes

**Files:**
- Delete: `crates/app/src/ui/`, `crates/app/src/qml/`, `crates/app/build.rs`, `crates/app/src/{qml_cache,activities,composer_style,clipboard}.{rs,cpp,h}` and the other `.h` files (`activities_watcher.h`, `composer_highlighter.h`, `app_icon.h`, `cursor_blink.h`), `crates/app/tests/qml/`, `data/kapelle.notifyrc`
- Modify: `crates/app/Cargo.toml` (drop `qtbridge`, `cxx`, `cxx-build`, `qtbridge-build-utils`), `crates/app/src/main.rs` (the `cxx::bridge`, `include_bytes_qml!`, `QApp`, `Args.qt`, `ZAX`; `run_window` becomes `zwin::run()`; `--qt`/`KAPELLE_QT` ignored with `log::info!("the Qt window is gone; this is the window drawn with zax")`), `zwin/machines.rs:660` (a window onto another Kapelle starts without `--qt`)
- Test: a new `crates/app/tests/start.rs` (added to `tests/main.rs`)

- [ ] **Step 1: Write the test** `an_old_restart_with_qt_still_starts`: the built program run as `kapelle --qt --help` and with `KAPELLE_QT=1` and `--help` exits 0 with nothing about an unknown option on stderr. It passes today.
- [ ] **Step 2: Delete and adjust** everything listed, `Args.qt` with it. Run `cargo test -p kapelle --test integration start::`. Expected: FAIL, `--qt` is now unknown.
- [ ] **Step 3: Accept and ignore** `--qt` and `KAPELLE_QT` as in Global Constraints. Run it again. Expected: PASS. Then `cargo build` and `ldd target/debug/kapelle | grep -ci qt` → `0`.
- [ ] **Step 4: Run** `cargo test --workspace`. Expected: all pass (the Qt tests are gone with their code). `tools/zax-shot.sh /tmp/x.png` still takes a picture.
- [ ] **Step 5: Commit** "The Qt window goes: one window, drawn with zax".

### Task 4: Tools and packages

**Files:**
- Delete: `tools/shot.sh`, `tools/qml-smoke.sh`, `tools/qml-tests.sh`, `tools/check-qml-text.py`, `tools/perf/typing.sh`
- Modify: `tools/perf/measure.sh` (drop `QT_QPA_PLATFORM`; drop the grep for `thread opened:`, which nothing logs, or the script if nothing else is left of it), `tools/build-deb.py`, `tools/build-arch.py`

- [ ] **Step 1:** Take the runtime libraries from `ldd target/release/kapelle` (built with `cargo build --release`). The packages depend on those (Vulkan loader, Wayland client, xkbcommon, fontconfig/freetype if linked), plus the programs the window runs: `gdbus` (`libglib2.0-bin` / `glib2`), `waypipe` as today, and recommend `kdialog | zenity`. Drop every Qt, Kirigami and KF6 dependency, the `qt6-declarative-private-abi` and `qt6-declarative=` pins, `KAPELLE_QT_VERSION`, `qt6-wayland`, and the notifyrc install line.
- [ ] **Step 2: Run** `tools/build-deb.py` (on this Debian-based machine) and install the package in a throwaway container or check it with `dpkg-deb -I` and `dpkg-deb -c`: no Qt in `Depends`, no notifyrc in the files. `python3 tools/build-arch.py --help` (or its dry run) runs.
- [ ] **Step 3: Commit** "Tools and packages without Qt".

### Task 5: Docs and release

**Files:** `README.md` (intro, Running, the zax section's "as the Qt window" wording, What works' notification line, What it needs, Where things are, Developing), `CLAUDE.md` (Layout: a new window property is a signal in `zwin/state.rs`'s `Shown`, set only when it changed, and logic in `Win`; drop the QML and `what_qml_uses_exists` lines and the "until the Qt window goes" rule), `CHANGELOG.md`, `Cargo.toml`

- [ ] **Step 1:** Rewrite those sections; the README's "Not yet" loses `--shot-up`; "What it needs" names Wayland and Vulkan.
- [ ] **Step 2:** Version bump per `CLAUDE.md` (patch): CHANGELOG says the Qt window and `--qt` are gone, images are read without Qt, and `--shot-up` and the typing probe went with it. Tag, push when the user says, `tools/sweep-target.py`.
- [ ] **Step 3: Commit** "Docs: one window" and "Version: <x.y.z>".
