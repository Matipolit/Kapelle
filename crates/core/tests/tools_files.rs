//! Read, Edit and Write on the PC against Claude Code 2.1.332's own, as recorded in
//! `tests/corpus/claude-2.1.332/` (its README gives the format).

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use kapelle_core::model::Id;
use kapelle_core::machine::output::{Block, ToolOutput};
use kapelle_core::machine::tools::{ReadRecords, ToolContext, resolve, run_file_tool};
use serde_json::{Value, json};

const CORPUS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/corpus/claude-2.1.332");

#[test]
fn corpus_read_edit_write() {
    let mut cases = 0;
    for file in ["read.json", "edit.json", "write.json"] {
        let text = fs::read_to_string(format!("{CORPUS}/{file}")).unwrap();
        let list: Vec<Value> = serde_json::from_str(&text).unwrap();
        for case in &list {
            replay(case);
            cases += 1;
        }
    }
    assert_eq!(cases, 21 + 14 + 8);
}

fn replay(case: &Value) {
    let name = case["name"].as_str().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let dir = fs::canonicalize(tmp.path()).unwrap();
    let dir_s = dir.to_str().unwrap();
    let setup = files_of(&case["setup"]);
    for (path, bytes) in &setup {
        put(&dir, path, bytes);
    }
    let records = ReadRecords::default();
    let ctx = ToolContext { session: Id::new(), dir: &dir, records: &records };
    for (n, step) in case["steps"].as_array().unwrap().iter().enumerate() {
        let at = format!("{name}, step {n}");
        if let Some(disk) = step.get("disk") {
            for (path, bytes) in files_of(disk) {
                put(&dir, &path, &bytes);
                later(&dir.join(&path));
            }
            for path in disk["touch"].as_array().into_iter().flatten() {
                later(&dir.join(path.as_str().unwrap()));
            }
            continue;
        }
        let tool = step["tool"].as_str().unwrap();
        let input: Value = serde_json::from_str(&step["input"].to_string().replace("$DIR", dir_s)).unwrap();
        let out = run_file_tool(tool, &input, &ctx).unwrap_or_else(|| panic!("{at}: {tool} not a file tool"));
        let text = text_of(&out);
        assert_eq!(out.is_error, step["is_error"].as_bool().unwrap(), "{at}: is_error; text {text:?}");
        let want = step["output"].as_str().unwrap().replace("$DIR", dir_s);
        assert!(matches(&want, &text), "{at}:\nwant {want:?}\n got {text:?}");
        if step["exact"] == json!(false) {
            inexact(&at, step, &input, &text, dir_s, &setup);
        }
        match step.get("content") {
            Some(content) => images(&at, content, &out, &setup),
            None => assert!(out.blocks.iter().all(|b| matches!(b, Block::Text(_))), "{at}: only text"),
        }
    }
    let mut want = files_of(&case["after"]);
    for gone in case["after"]["gone"].as_array().into_iter().flatten() {
        want.remove(gone.as_str().unwrap());
    }
    let have = folder(&dir, &dir);
    assert_eq!(have.keys().collect::<Vec<_>>(), want.keys().collect::<Vec<_>>(), "{name}: the folder's files");
    for (path, bytes) in &want {
        assert!(have[path] == *bytes, "{name}: {path} is {:?}", String::from_utf8_lossy(&have[path]));
    }
}

/// A step cut by Anthropic's tokenizer: Kapelle estimates tokens (`ceil(bytes / 4)` per numbered
/// line, newline included) instead, so where it cuts differs from the recording (462 lines there,
/// about 1 190 here; the counts are `$ANY` in the note). What is asserted: the result is lines 1..k
/// of the file, numbered as Read numbers them; when k is short of the whole file the note follows
/// a blank line and matches the recorded reminder (with k in "showing lines 1-k" and "offset=k+1
/// limit=k"), and when the file came whole there is no note. Without `allow_large` the file (152 KB,
/// about 42 000 estimated tokens) must be cut; with it, it fits Kapelle's room and comes whole.
fn inexact(at: &str, step: &Value, input: &Value, text: &str, dir: &str, setup: &BTreeMap<String, Vec<u8>>) {
    let rel = input["file_path"].as_str().unwrap().strip_prefix(dir).unwrap().trim_start_matches('/');
    let file = String::from_utf8(setup[rel].clone()).unwrap();
    let lines: Vec<&str> = file.split('\n').collect();
    let (body, note) = match text.split_once("\n\n<system-reminder>") {
        Some((body, note)) => (body, Some(format!("<system-reminder>{note}"))),
        None => (text, None),
    };
    let shown: Vec<&str> = body.split('\n').collect();
    for (i, line) in shown.iter().enumerate() {
        assert_eq!(*line, format!("{}\t{}", i + 1, lines[i]), "{at}: line {}", i + 1);
    }
    let k = shown.len();
    let large = input["allow_large"] == json!(true);
    if !large {
        assert!(k < lines.len(), "{at}: not cut");
        let estimate = |l: &&str| (l.len() + 1).div_ceil(4);
        let kept: usize = shown.iter().map(estimate).sum();
        let next = format!("{}\t{}", k + 1, lines[k]);
        assert!(kept <= 25_000 && kept + estimate(&next.as_str()) > 25_000, "{at}: cut at {k} ({kept})");
    }
    match note {
        Some(note) => {
            assert!(k < lines.len(), "{at}: a note on a whole file");
            let want = step["reminder"].as_str().unwrap().replace("$DIR", dir);
            assert!(matches(&want, &note), "{at}: note\nwant {want:?}\n got {note:?}");
            let window = format!("showing lines 1-{k} of {} total", lines.len());
            assert!(note.contains(&window), "{at}: {note}");
            assert!(note.contains(&format!("offset={} limit={k} ", k + 1)), "{at}: {note}");
        }
        None => assert_eq!(k, lines.len(), "{at}: cut without a note"),
    }
}

fn images(at: &str, content: &Value, out: &ToolOutput, setup: &BTreeMap<String, Vec<u8>>) {
    let content = content.as_array().unwrap();
    assert_eq!(out.blocks.len(), content.len(), "{at}: blocks");
    for (want, have) in content.iter().zip(&out.blocks) {
        assert_eq!(want["type"], "image");
        let Block::Image { mime, data } = have else { panic!("{at}: not an image") };
        assert_eq!(mime, want["media_type"].as_str().unwrap(), "{at}");
        let d = want["data"].as_str().unwrap();
        match d.strip_prefix("$FILE_BASE64:") {
            Some(path) => assert!(data.as_slice() == setup[path].as_slice(), "{at}: not the file's own bytes"),
            None => {
                // `$ANY`: a re-encoded image. It decodes, is under the limit and keeps its size.
                assert_eq!(d, "$ANY");
                assert!(!data.is_empty() && data.len() <= 3_932_160, "{at}: {} bytes", data.len());
                image::load_from_memory(data).unwrap_or_else(|e| panic!("{at}: {e}"));
            }
        }
    }
}

#[test]
fn records_are_per_session() {
    // Records decide two things (the corpus): a Write over a file changed since this session's
    // read is refused (write-changed-on-disk), and an Edit says whether the file is current.
    // A session that never read the file writes it (write-overwrite-without-read) and edits it
    // without the "current" remark (edit-not-read).
    let tmp = tempfile::tempdir().unwrap();
    let dir = fs::canonicalize(tmp.path()).unwrap();
    let records = ReadRecords::default();
    let a = ToolContext { session: Id::new(), dir: &dir, records: &records };
    let b = ToolContext { session: Id::new(), dir: &dir, records: &records };
    let f = dir.join("f.txt");
    let p = f.to_str().unwrap();
    fs::write(&f, "one\n").unwrap();
    assert!(!call(&a, "Read", json!({"file_path": p})).is_error);
    fs::write(&f, "one\ntwo\n").unwrap();
    later(&f);

    let refused = call(&a, "Write", json!({"file_path": p, "content": "a\n"}));
    assert!(refused.is_error);
    assert_eq!(text_of(&refused), "<tool_use_error>File has been modified since read, either by the user or by a linter. Read it again before attempting to write it.</tool_use_error>");
    let edit = call(&b, "Edit", json!({"file_path": p, "old_string": "two", "new_string": "TWO"}));
    assert_eq!(text_of(&edit), format!("The file {p} has been updated successfully."));
    let edit = call(&a, "Edit", json!({"file_path": p, "old_string": "one", "new_string": "ONE"}));
    assert!(text_of(&edit).contains("(note: the file had been modified on disk since you last read it"), "{}", text_of(&edit));
    // Both sessions now have records (an Edit records what it wrote); an outside change makes both stale.
    fs::write(&f, "outside\n").unwrap();
    later(&f);
    assert!(call(&a, "Write", json!({"file_path": p, "content": "a\n"})).is_error);
    assert!(call(&b, "Write", json!({"file_path": p, "content": "b\n"})).is_error);
    records.forget_session(a.session);
    let written = call(&a, "Write", json!({"file_path": p, "content": "a\n"}));
    assert!(!written.is_error, "{}", text_of(&written));
    assert_eq!(fs::read_to_string(&f).unwrap(), "a\n");
}

#[test]
fn relative_and_absolute_are_one_file() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = fs::canonicalize(tmp.path()).unwrap();
    fs::create_dir(dir.join("sub")).unwrap();
    std::os::unix::fs::symlink(dir.join("sub/f.txt"), dir.join("link.txt")).unwrap();
    let records = ReadRecords::default();
    let ctx = ToolContext { session: Id::new(), dir: &dir, records: &records };
    let f = dir.join("sub/f.txt");
    fs::write(&f, "one\n").unwrap();
    assert_eq!(text_of(&call(&ctx, "Read", json!({"file_path": "sub/../sub/./f.txt"}))), "1\tone\n2\t");
    fs::write(&f, "two\n").unwrap();
    later(&f);
    // Read by a relative path, written by the absolute one and through a symlink: one record.
    assert!(call(&ctx, "Write", json!({"file_path": f.to_str().unwrap(), "content": "x\n"})).is_error);
    assert!(call(&ctx, "Write", json!({"file_path": dir.join("link.txt").to_str().unwrap(), "content": "x\n"})).is_error);
    // Writing through the symlink writes its target and keeps the link.
    assert!(!call(&ctx, "Read", json!({"file_path": "link.txt"})).is_error);
    assert!(!call(&ctx, "Write", json!({"file_path": "link.txt", "content": "via link\n"})).is_error);
    assert!(fs::symlink_metadata(dir.join("link.txt")).unwrap().file_type().is_symlink());
    assert_eq!(fs::read_to_string(&f).unwrap(), "via link\n");

    assert_eq!(resolve(&dir, "a/../b/./c.txt"), dir.join("b/c.txt"));
    assert_eq!(resolve(&dir, "/x/../y"), PathBuf::from("/y"));
    assert_eq!(resolve(&dir, "/.."), PathBuf::from("/"));
    let home = dirs::home_dir().unwrap();
    assert_eq!(resolve(&dir, "~"), home);
    assert_eq!(resolve(&dir, "~/notes.md"), home.join("notes.md"));
    assert_eq!(resolve(&dir, "~x"), dir.join("~x"));
}

#[test]
fn edit_is_atomic() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = fs::canonicalize(tmp.path()).unwrap();
    let records = ReadRecords::default();
    let ctx = ToolContext { session: Id::new(), dir: &dir, records: &records };
    let f = dir.join("run.sh");
    let old = format!("#!/bin/sh\n{}", "echo one\n".repeat(2000));
    fs::write(&f, &old).unwrap();
    fs::set_permissions(&f, fs::Permissions::from_mode(0o751)).unwrap();
    let before = fs::metadata(&f).unwrap().ino();
    let reader = fs::File::open(&f).unwrap();

    let out = call(&ctx, "Edit", json!({"file_path": "run.sh", "old_string": "#!/bin/sh\necho one", "new_string": "#!/bin/sh\necho ONE"}));
    assert!(!out.is_error, "{}", text_of(&out));
    let meta = fs::metadata(&f).unwrap();
    // Replaced by a rename: a new inode, so a reader that had it open still reads the whole old file.
    assert_ne!(meta.ino(), before);
    assert_eq!(std::io::read_to_string(reader).unwrap(), old);
    assert_eq!(meta.permissions().mode() & 0o7777, 0o751);
    assert!(fs::read_to_string(&f).unwrap().starts_with("#!/bin/sh\necho ONE\necho one\n"));

    // Write too: a new inode, the mode kept, nothing left beside the file.
    let before = meta.ino();
    assert!(!call(&ctx, "Write", json!({"file_path": "run.sh", "content": "#!/bin/sh\n"})).is_error);
    let meta = fs::metadata(&f).unwrap();
    assert_ne!(meta.ino(), before);
    assert_eq!(meta.permissions().mode() & 0o7777, 0o751);
    assert_eq!(folder(&dir, &dir).into_keys().collect::<Vec<_>>(), ["run.sh"]);
}

#[test]
fn writing_keeps_links() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = fs::canonicalize(tmp.path()).unwrap();
    let records = ReadRecords::default();
    let ctx = ToolContext { session: Id::new(), dir: &dir, records: &records };
    let link = |from: &str, to: &str| std::os::unix::fs::symlink(to, dir.join(from)).unwrap();
    let is_link = |at: &str| fs::symlink_metadata(dir.join(at)).unwrap().file_type().is_symlink();

    // A link to a file not made yet, by a relative target: the target is made, the link stays.
    fs::create_dir(dir.join("links")).unwrap();
    link("links/dangling.txt", "../made/later.txt");
    let out = call(&ctx, "Write", json!({"file_path": "links/dangling.txt", "content": "hi\n"}));
    assert!(!out.is_error, "{}", text_of(&out));
    assert!(is_link("links/dangling.txt"));
    assert_eq!(fs::read_to_string(dir.join("made/later.txt")).unwrap(), "hi\n");

    // A chain of links, each relative to its own folder, edited through its first.
    link("first.txt", "links/second.txt");
    link("links/second.txt", "../made/later.txt");
    let out = call(&ctx, "Edit", json!({"file_path": "first.txt", "old_string": "hi", "new_string": "HI"}));
    assert!(!out.is_error, "{}", text_of(&out));
    assert!(is_link("first.txt") && is_link("links/second.txt"));
    assert_eq!(fs::read_to_string(dir.join("made/later.txt")).unwrap(), "HI\n");

    // A loop of links is an error, and stays a loop.
    link("a.txt", "b.txt");
    link("b.txt", "a.txt");
    let out = call(&ctx, "Write", json!({"file_path": "a.txt", "content": "x\n"}));
    assert!(out.is_error);
    assert!(text_of(&out).starts_with("ELOOP: "), "{}", text_of(&out));
    assert!(is_link("a.txt") && is_link("b.txt"));
}

#[test]
fn writing_keeps_owners_and_protections() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = fs::canonicalize(tmp.path()).unwrap();
    let records = ReadRecords::default();
    let ctx = ToolContext { session: Id::new(), dir: &dir, records: &records };
    let root = unsafe { libc::geteuid() } == 0;

    // A file this user may not write is refused, though its folder would allow a rename.
    let locked = dir.join("locked.txt");
    fs::write(&locked, "keep\n").unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o444)).unwrap();
    if !root {
        for (tool, input) in [("Write", json!({"file_path": "locked.txt", "content": "x\n"})), ("Edit", json!({"file_path": "locked.txt", "old_string": "keep", "new_string": "x"}))] {
            let out = call(&ctx, tool, input);
            assert!(out.is_error);
            assert_eq!(text_of(&out), format!("EACCES: permission denied, open '{}'", locked.display()), "{tool}");
        }
        assert_eq!(fs::read_to_string(&locked).unwrap(), "keep\n");
    }

    // The group is kept (when this user is in a group other than its own to test with).
    let mut groups = vec![0 as libc::gid_t; 256];
    let n = unsafe { libc::getgroups(groups.len() as i32, groups.as_mut_ptr()) };
    let other = groups[..n.max(0) as usize].iter().copied().find(|&g| g != unsafe { libc::getegid() });
    if let Some(gid) = other {
        let f = dir.join("shared.txt");
        fs::write(&f, "one\n").unwrap();
        std::os::unix::fs::chown(&f, None, Some(gid)).unwrap();
        assert!(!call(&ctx, "Edit", json!({"file_path": "shared.txt", "old_string": "one", "new_string": "two"})).is_error);
        let meta = fs::metadata(&f).unwrap();
        assert_eq!((meta.gid(), meta.uid()), (gid, unsafe { libc::geteuid() }));
    }

    // A writable file in a folder this user can't write: written in place.
    if !root {
        let sub = dir.join("closed");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("f.txt"), "one\n").unwrap();
        let inode = fs::metadata(sub.join("f.txt")).unwrap().ino();
        fs::set_permissions(&sub, fs::Permissions::from_mode(0o555)).unwrap();
        let out = call(&ctx, "Write", json!({"file_path": "closed/f.txt", "content": "two\n"}));
        fs::set_permissions(&sub, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!out.is_error, "{}", text_of(&out));
        assert_eq!(fs::read_to_string(sub.join("f.txt")).unwrap(), "two\n");
        assert_eq!(fs::metadata(sub.join("f.txt")).unwrap().ino(), inode);
    }

    // A name too long for the file beside it: written in place too.
    let long = format!("{}.txt", "n".repeat(240));
    fs::write(dir.join(&long), "one\n").unwrap();
    let inode = fs::metadata(dir.join(&long)).unwrap().ino();
    let out = call(&ctx, "Write", json!({"file_path": long, "content": "two\n"}));
    assert!(!out.is_error, "{}", text_of(&out));
    assert_eq!(fs::read_to_string(dir.join(&long)).unwrap(), "two\n");
    assert_eq!(fs::metadata(dir.join(&long)).unwrap().ino(), inode);
}

#[test]
fn pipes_are_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = fs::canonicalize(tmp.path()).unwrap();
    let records = ReadRecords::default();
    let ctx = ToolContext { session: Id::new(), dir: &dir, records: &records };
    let fifo = dir.join("pipe");
    let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o644) }, 0);
    for (tool, input, verb) in [
        ("Read", json!({"file_path": "pipe"}), "read"),
        ("Edit", json!({"file_path": "pipe", "old_string": "a", "new_string": "b"}), "edit"),
        ("Write", json!({"file_path": "pipe", "content": "x"}), "write"),
    ] {
        let out = call(&ctx, tool, input);
        assert!(out.is_error);
        assert_eq!(text_of(&out), format!("This tool can only {verb} regular files; '{}' is not one.", fifo.display()));
    }
    assert!(std::os::unix::fs::FileTypeExt::is_fifo(&fs::symlink_metadata(&fifo).unwrap().file_type()));
}

#[test]
fn crlf_edit_touches_only_its_region() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = fs::canonicalize(tmp.path()).unwrap();
    let records = ReadRecords::default();
    let ctx = ToolContext { session: Id::new(), dir: &dir, records: &records };
    let f = dir.join("mixed.txt");
    fs::write(&f, "a\r\nb\nc\r\nd\r\ne\r\n").unwrap();
    // The model's `\n` and `\r\n` both become `\r\n` (never `\r\r\n`); the lone `\n` after b stays.
    let out = call(&ctx, "Edit", json!({"file_path": "mixed.txt", "old_string": "c\nd", "new_string": "C\r\nD\nD2"}));
    assert!(!out.is_error, "{}", text_of(&out));
    assert_eq!(fs::read_to_string(&f).unwrap(), "a\r\nb\nC\r\nD\r\nD2\r\ne\r\n");
    // Where only the lone `\n` matches, the strings go in as they are.
    let out = call(&ctx, "Edit", json!({"file_path": "mixed.txt", "old_string": "b\nC", "new_string": "B\nC"}));
    assert!(!out.is_error, "{}", text_of(&out));
    assert_eq!(fs::read_to_string(&f).unwrap(), "a\r\nB\nC\r\nD\r\nD2\r\ne\r\n");
}

#[test]
fn image_read_is_an_image_block() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = fs::canonicalize(tmp.path()).unwrap();
    let records = ReadRecords::default();
    let ctx = ToolContext { session: Id::new(), dir: &dir, records: &records };

    // Small: the file's own bytes.
    let dot = b64_decode("iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAEElEQVR42mP4z8AARAwQCgAf7gP9Y167WwAAAABJRU5ErkJggg==");
    fs::write(dir.join("dot.png"), &dot).unwrap();
    let out = call(&ctx, "Read", json!({"file_path": "dot.png"}));
    assert_eq!(out.blocks, vec![Block::Image { mime: "image/png".into(), data: dot.into() }]);
    assert!(!out.is_error);

    // Over 3.75 MB and compressible (the corpus's read-big-png): re-encoded as a PNG of the same size.
    let big = png(1200, 1100, [0, 0, 0]);
    assert_eq!(big.len(), 3_961_468);
    fs::write(dir.join("big.png"), &big).unwrap();
    let out = call(&ctx, "Read", json!({"file_path": "big.png"}));
    let Block::Image { mime, data } = &out.blocks[0] else { panic!("{out:?}") };
    assert_eq!(mime, "image/png");
    assert!(data.len() <= 3_932_160);
    let img = image::load_from_memory(data).unwrap();
    assert_eq!((img.width(), img.height()), (1200, 1100));

    // Over the limit and not compressible (noise): still sent, smaller, as one image.
    let mut noise = image::RgbImage::new(1300, 1100);
    let mut seed = 0x2545_f491_u32;
    for px in noise.pixels_mut() {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        *px = image::Rgb([seed as u8, (seed >> 8) as u8, (seed >> 16) as u8]);
    }
    let mut bytes = Vec::new();
    noise.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
    assert!(bytes.len() > 3_932_160, "{}", bytes.len());
    fs::write(dir.join("noise.png"), &bytes).unwrap();
    let out = call(&ctx, "Read", json!({"file_path": "noise.png"}));
    assert!(!out.is_error);
    let [Block::Image { mime, data }] = out.blocks.as_slice() else { panic!("{out:?}") };
    assert!(mime == "image/png" || mime == "image/jpeg", "{mime}");
    assert!(data.len() <= 3_932_160, "{}", data.len());
    let img = image::load_from_memory(data).unwrap();
    assert_eq!(img.width() * 11, img.height() * 13, "the shape is kept");

    // A JPEG keeps its type.
    let mut jpeg = Vec::new();
    image::RgbImage::new(4, 4).write_to(&mut std::io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg).unwrap();
    fs::write(dir.join("photo.JPG"), &jpeg).unwrap();
    let out = call(&ctx, "Read", json!({"file_path": "photo.JPG"}));
    assert_eq!(out.blocks, vec![Block::Image { mime: "image/jpeg".into(), data: jpeg.into() }]);
}

#[test]
fn not_file_tools() {
    let tmp = tempfile::tempdir().unwrap();
    let records = ReadRecords::default();
    let ctx = ToolContext { session: Id::new(), dir: tmp.path(), records: &records };
    for name in ["Bash", "JobOutput", "read"] {
        assert!(run_file_tool(name, &json!({}), &ctx).is_none(), "{name}");
    }
    let out = run_file_tool("Read", &json!({}), &ctx).unwrap();
    assert!(out.is_error);
    assert_eq!(text_of(&out), "<tool_use_error>InputValidationError: Read failed due to the following issue:\nThe required parameter `file_path` is missing</tool_use_error>");
    let out = run_file_tool("Edit", &json!({"file_path": "x", "old_string": 1, "new_string": ""}), &ctx).unwrap();
    assert_eq!(text_of(&out), "<tool_use_error>InputValidationError: Edit failed due to the following issue:\nThe parameter `old_string` type is expected as `string` but provided as `number`</tool_use_error>");
}

// ---- helpers ----

fn call(ctx: &ToolContext, tool: &str, input: Value) -> ToolOutput {
    run_file_tool(tool, &input, ctx).unwrap()
}

fn text_of(out: &ToolOutput) -> String {
    out.blocks.iter().filter_map(|b| if let Block::Text(t) = b { Some(t.as_str()) } else { None }).collect()
}

/// Moves a file's mtime 1.1 s past what it was, as the recording's waits did.
fn later(path: &Path) {
    let file = fs::File::options().write(true).open(path).unwrap();
    let mtime = file.metadata().unwrap().modified().unwrap();
    file.set_modified(mtime + Duration::from_millis(1100)).unwrap();
}

fn put(dir: &Path, rel: &str, bytes: &[u8]) {
    let path = dir.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

/// Every regular file under `at`, by its path relative to `dir`.
fn folder(dir: &Path, at: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(at).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(folder(dir, &path));
        } else {
            let rel = path.strip_prefix(dir).unwrap().to_str().unwrap().to_owned();
            files.insert(rel, fs::read(&path).unwrap());
        }
    }
    files
}

fn files_of(v: &Value) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    for (path, content) in v["files"].as_object().into_iter().flatten() {
        let bytes = match content {
            Value::String(s) => s.as_bytes().to_vec(),
            Value::Object(o) if o.contains_key("base64") => b64_decode(o["base64"].as_str().unwrap()),
            Value::Object(o) => generated(&o["generated"]),
            other => panic!("{other}"),
        };
        files.insert(path.clone(), bytes);
    }
    files
}

fn generated(g: &Value) -> Vec<u8> {
    if let Some(size) = g.get("png") {
        let rgb = &g["rgb"];
        assert_eq!(g["zlib_level"], 0);
        let c = |i: usize| rgb[i].as_u64().unwrap() as u8;
        return png(size[0].as_u64().unwrap() as u32, size[1].as_u64().unwrap() as u32, [c(0), c(1), c(2)]);
    }
    let (n, prefix, width, suffix) = (g["lines"].as_u64().unwrap(), g["prefix"].as_str().unwrap(), g["width"].as_u64().unwrap() as usize, g["suffix"].as_str().unwrap());
    let mut out = String::new();
    for i in 1..=n {
        out += &format!("{prefix}{i:0width$}{suffix}\n");
    }
    out.into_bytes()
}

/// A PNG of one colour, 8-bit RGB, one IDAT of the rows stored without compression (zlib level 0).
fn png(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let mut row = vec![0u8]; // filter: none
    row.extend(rgb.repeat(w as usize));
    let raw = row.repeat(h as usize);
    let mut z = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65_535).collect();
    for (i, block) in blocks.iter().enumerate() {
        z.push((i + 1 == blocks.len()) as u8);
        let len = block.len() as u16;
        z.extend(len.to_le_bytes());
        z.extend((!len).to_le_bytes());
        z.extend(*block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + x as u32) % 65_521;
        b = (b + a) % 65_521;
    }
    z.extend(((b << 16) | a).to_be_bytes());
    let mut ihdr = Vec::new();
    ihdr.extend(w.to_be_bytes());
    ihdr.extend(h.to_be_bytes());
    ihdr.extend([8, 2, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    for (kind, data) in [(b"IHDR", ihdr), (b"IDAT", z), (b"IEND", vec![])] {
        out.extend((data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend(&data);
        out.extend(&body);
        out.extend(crc32(&body).to_be_bytes());
    }
    out
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

fn b64_decode(s: &str) -> Vec<u8> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes().filter(|&c| c != b'=') {
        acc = (acc << 6) | ALPHABET.iter().position(|&a| a == c).unwrap() as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

/// Whether `text` matches a recording: `$ANY` is a lazy `[^\n]+?`, `$REST` is `[\s\S]*`, the rest
/// is literal.
fn matches(pattern: &str, text: &str) -> bool {
    enum Tok<'a> {
        Lit(&'a str),
        Any,
        Rest,
    }
    let mut toks = Vec::new();
    let mut rest = pattern;
    while let Some(i) = rest.find('$') {
        let (lit, after) = rest.split_at(i);
        if let Some(r) = after.strip_prefix("$ANY") {
            toks.extend([Tok::Lit(lit), Tok::Any]);
            rest = r;
        } else if let Some(r) = after.strip_prefix("$REST") {
            toks.extend([Tok::Lit(lit), Tok::Rest]);
            rest = r;
        } else {
            toks.push(Tok::Lit(&rest[..i + 1]));
            rest = &rest[i + 1..];
        }
    }
    toks.push(Tok::Lit(rest));
    fn go(toks: &[Tok], text: &str) -> bool {
        match toks.split_first() {
            None => text.is_empty(),
            Some((Tok::Lit(l), more)) => text.strip_prefix(l).is_some_and(|t| go(more, t)),
            Some((Tok::Any, more)) => text
                .char_indices()
                .skip(1)
                .map(|(i, _)| i)
                .chain([text.len()])
                .filter(|&i| i > 0)
                .take_while(|&i| !text[..i].contains('\n'))
                .any(|i| go(more, &text[i..])),
            Some((Tok::Rest, more)) => (0..=text.len()).filter(|&i| text.is_char_boundary(i)).any(|i| go(more, &text[i..])),
        }
    }
    go(&toks, text)
}
