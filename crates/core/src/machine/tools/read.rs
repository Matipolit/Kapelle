//! Read: a text file's numbered lines, or an image.

use std::fs;
use std::io::{BufRead, BufReader, Cursor};
use std::path::Path;

use image::{DynamicImage, ImageFormat};
use minicbor::bytes::ByteVec;
use serde_json::Value;

use super::{Args, ContentHash, FileStamp, ToolContext, fs_error, irregular, missing_file, resolve, tool_use_error};
use crate::machine::output::{Block, ToolOutput};

/// Without `offset` or `limit`, a bigger file is refused.
const MAX_TEXT_BYTES: u64 = 256 * 1024;
/// A read stops at this many (estimated) tokens.
const TOKEN_CAP: usize = 25_000;
/// With `allow_large`, the room the read may fill. Claude Code takes what is left of the context
/// this turn (85 995 tokens when recorded); Kapelle can't know it, so it allows a fixed amount.
const ALLOW_LARGE_ROOM: usize = 85_000;
/// The largest image sent as it is: the API's 5 MB of base64.
const MAX_IMAGE_BYTES: usize = 3_932_160;
/// The API refuses an image longer than this on either side.
const MAX_IMAGE_SIDE: u32 = 8_000;

const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];
/// Files Read refuses by their extension, as Claude Code does (its images are read as images).
const BINARY_EXTENSIONS: &[&str] = &[
    "bmp", "ico", "tif", "tiff", "heic", "heif", "avif", "psd", "ai", "eps", "sketch", "fig", "xd", "blend", "3ds", "max", //
    "mp4", "mov", "avi", "mkv", "webm", "wmv", "flv", "m4v", "mpeg", "mpg", //
    "mp3", "wav", "ogg", "flac", "aac", "m4a", "wma", "aiff", "opus", //
    "zip", "tar", "gz", "bz2", "7z", "rar", "xz", "z", "tgz", "iso", "zst", "lz4", "lzma", //
    "exe", "dll", "so", "dylib", "app", "msi", "deb", "rpm", "bin", "o", "a", "obj", "lib", //
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", //
    "ttf", "otf", "woff", "woff2", "eot", //
    "pyc", "pyo", "class", "jar", "war", "ear", "node", "wasm", "rlib", //
    "sqlite", "sqlite3", "db", "mdb", "idx", "swf", "fla", "lockb", "dat", "data",
];

pub(super) fn read(input: &Value, ctx: &ToolContext) -> Result<ToolOutput, ToolOutput> {
    let args = Args::new("Read", input, &["file_path", "offset", "limit", "allow_large"])?;
    let given = args.string("file_path")?;
    let offset = args.opt_int("offset", 0)?;
    let limit = args.opt_int("limit", 1)?;
    let allow_large = args.opt_bool("allow_large")?.unwrap_or(false);
    let path = resolve(ctx.dir, given);

    let meta = match fs::metadata(&path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(ToolOutput::error(missing_file(ctx))),
        Err(e) => return Err(ToolOutput::error(fs_error(&e, "open", &path))),
    };
    if meta.is_dir() {
        return Err(ToolOutput::error(format!("EISDIR: illegal operation on a directory, read '{}'", path.display())));
    }
    irregular(&path, "read")?;
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if IMAGE_EXTENSIONS.contains(&ext.as_str()) {
        return read_image(&path, ctx);
    }
    if BINARY_EXTENSIONS.contains(&ext.as_str()) {
        return Err(tool_use_error(&format!(
            "This tool cannot read binary files. The file appears to be a binary .{ext} file. Use a skill for this file type if one is available, or a shell command or script that can read the format."
        )));
    }
    if offset.is_none() && limit.is_none() && !allow_large && meta.len() > MAX_TEXT_BYTES {
        return Err(ToolOutput::error(format!(
            "File content ({}) exceeds maximum allowed size ({}). Use offset and limit parameters to read specific portions of the file, or search for specific content instead of reading the whole file. To read it anyway, up to what still fits in your context, call Read again with allow_large: true — only if you genuinely need all of it or the user asked for the whole file.",
            file_size(meta.len()),
            file_size(MAX_TEXT_BYTES)
        )));
    }
    read_text(&path, offset, limit, allow_large, ctx)
}

/// Lines `{n}\t{text}` from 1 (or `offset`), `\r\n` shown as `\n`; a file ending in a newline has
/// one more, empty, line. The file is streamed: only the lines shown are kept.
///
/// What cuts a read is its size in tokens. Kapelle has no Anthropic tokenizer, so it estimates
/// each numbered line (with its newline) as `ceil(bytes / 4)` tokens and stops before the line that
/// takes the running estimate past the cap. The first line is always shown, cut to `cap * 4` bytes
/// when it alone is over the cap. Claude Code sends the note on a cut beside the result as a
/// reminder; an MCP tool can only answer with the result, so the note ends it, after a blank line.
fn read_text(path: &Path, offset: Option<u64>, limit: Option<u64>, allow_large: bool, ctx: &ToolContext) -> Result<ToolOutput, ToolOutput> {
    let io_error = |e: std::io::Error| ToolOutput::error(fs_error(&e, "read", path));
    let file = fs::File::open(path).map_err(|e| ToolOutput::error(fs_error(&e, "open", path)))?;
    let meta = file.metadata().map_err(io_error)?;
    let mut reader = BufReader::new(file);
    // offset 0 and 1 both start at the first line.
    let start = offset.unwrap_or(0).saturating_sub(1);
    let end = limit.map_or(u64::MAX, |l| start.saturating_add(l));
    let cap = if allow_large { ALLOW_LARGE_ROOM } else { TOKEN_CAP };

    let mut hash = ContentHash::default();
    let mut text = String::new();
    let (mut lines, mut shown, mut kept, mut tokens, mut cut) = (0u64, 0u64, 0usize, 0usize, false);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        reader.read_until(b'\n', &mut buf).map_err(io_error)?;
        hash.write(&buf);
        let ended = buf.last() == Some(&b'\n');
        if ended {
            buf.pop();
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
        }
        if (start..end).contains(&lines) {
            // Lines after a cut only add to the total: their length is counted, the line isn't made.
            let estimate = (numbered_len(lines + 1, &buf) + 1).div_ceil(4);
            tokens += estimate;
            if !cut && shown > 0 && kept + estimate > cap {
                cut = true;
            }
            if !cut {
                let mut line = format!("{}\t{}", lines + 1, String::from_utf8_lossy(&buf));
                if shown > 0 {
                    text.push('\n');
                } else if estimate > cap {
                    // One line over the cap on its own: its start, and the note.
                    line.truncate(line.floor_char_boundary(cap * 4));
                    cut = true;
                }
                text += &line;
                kept += estimate;
                shown += 1;
            }
        }
        lines += 1;
        if !ended {
            break;
        }
    }
    ctx.records.seen(ctx.session, path, FileStamp::from_parts(&meta, hash));

    if meta.len() == 0 {
        return Ok(ToolOutput::text("<system-reminder>Warning: the file exists but the contents are empty.</system-reminder>"));
    }
    if start >= lines {
        return Ok(ToolOutput::text(format!(
            "<system-reminder>Warning: the file exists but is shorter than the provided offset ({}). The file has {lines} lines.</system-reminder>",
            offset.unwrap_or(0)
        )));
    }
    if cut {
        let (first, last) = (start + 1, start + shown);
        let budget = if allow_large { format!("allow_large had room for {cap} tokens this turn") } else { format!("cap {cap}") };
        let advice = if allow_large {
            "Even with allow_large, this is more than fits in the context you have left this turn (other large reads in the same turn share that room)."
        } else {
            "To read it anyway, up to what still fits in your context, call Read again with allow_large: true — only if you genuinely need all of it or the user asked for the whole file."
        };
        text += &format!(
            "\n\n<system-reminder>\n[Truncated: PARTIAL view — {}: showing lines {first}-{last} of {lines} total ({tokens} tokens, {budget}). Call Read with offset={} limit={shown} for the next page, or Grep to find a specific section. {advice} Do NOT answer from this page alone if the answer may be further in the file.]\n</system-reminder>",
            path.display(),
            last + 1
        );
    }
    Ok(ToolOutput::text(text))
}

/// How long `{n}\t{line}` is, with `line` read as `String::from_utf8_lossy` reads it (each run of
/// bytes that aren't UTF-8 becomes one U+FFFD, three bytes), without making it.
fn numbered_len(n: u64, line: &[u8]) -> usize {
    let text: usize = line.utf8_chunks().map(|chunk| chunk.valid().len() + if chunk.invalid().is_empty() { 0 } else { char::REPLACEMENT_CHARACTER.len_utf8() }).sum();
    n.ilog10() as usize + 1 + 1 + text
}

/// An image block: the file's own bytes when the API takes them, else re-encoded smaller (as
/// Claude Code does).
fn read_image(path: &Path, ctx: &ToolContext) -> Result<ToolOutput, ToolOutput> {
    let (meta, bytes) = super::read_whole(path).map_err(|e| ToolOutput::error(fs_error(&e, "read", path)))?;
    let not_image = || ToolOutput::error(format!("This tool cannot read '{}': it is not a valid image.", path.display()));
    let format = image::guess_format(&bytes).map_err(|_| not_image())?;
    let mime = match format {
        ImageFormat::Png => "image/png",
        ImageFormat::Jpeg => "image/jpeg",
        ImageFormat::Gif => "image/gif",
        ImageFormat::WebP => "image/webp",
        _ => return Err(not_image()),
    };
    let reader = image::ImageReader::with_format(Cursor::new(&bytes), format);
    let (w, h) = reader.into_dimensions().map_err(|_| not_image())?;
    ctx.records.seen(ctx.session, path, FileStamp::new(&meta, &bytes));
    let (mime, data) = if bytes.len() <= MAX_IMAGE_BYTES && w <= MAX_IMAGE_SIDE && h <= MAX_IMAGE_SIDE {
        (mime.to_owned(), bytes)
    } else {
        let img = image::load_from_memory_with_format(&bytes, format).map_err(|_| not_image())?;
        smaller(img, format == ImageFormat::Jpeg)
            .ok_or_else(|| ToolOutput::error(format!("The image '{}' could not be made small enough to send.", path.display())))?
    };
    Ok(ToolOutput { blocks: vec![Block::Image { mime, data: ByteVec::from(data) }], is_error: false, job: None, job_info: None })
}

/// An image's bytes as a block the API takes: as they are when small enough, else re-encoded
/// smaller, as Read does with a file.
pub(super) fn image_block(bytes: Vec<u8>) -> Result<Block, String> {
    let not_image = || "The screenshot isn't a picture Kapelle can read.".to_owned();
    let format = image::guess_format(&bytes).map_err(|_| not_image())?;
    let mime = match format {
        ImageFormat::Png => "image/png",
        ImageFormat::Jpeg => "image/jpeg",
        _ => return Err(not_image()),
    };
    let (w, h) = image::ImageReader::with_format(Cursor::new(&bytes), format).into_dimensions().map_err(|_| not_image())?;
    let (mime, data) = if bytes.len() <= MAX_IMAGE_BYTES && w <= MAX_IMAGE_SIDE && h <= MAX_IMAGE_SIDE {
        (mime.to_owned(), bytes)
    } else {
        let img = image::load_from_memory_with_format(&bytes, format).map_err(|_| not_image())?;
        smaller(img, format == ImageFormat::Jpeg).ok_or_else(|| "The screenshot could not be made small enough to send.".to_owned())?
    };
    Ok(Block::Image { mime, data: ByteVec::from(data) })
}

/// The image encoded to fit: as a PNG (unless it was a photo), then as a JPEG, each time smaller
/// by a quarter until one fits.
fn smaller(img: DynamicImage, photo: bool) -> Option<(String, Vec<u8>)> {
    use image::codecs::jpeg::JpegEncoder;
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let mut img = if img.width() > MAX_IMAGE_SIDE || img.height() > MAX_IMAGE_SIDE {
        img.resize(MAX_IMAGE_SIDE, MAX_IMAGE_SIDE, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    loop {
        if !photo {
            let mut png = Vec::new();
            img.write_with_encoder(PngEncoder::new_with_quality(&mut png, CompressionType::Default, FilterType::Adaptive)).ok()?;
            if png.len() <= MAX_IMAGE_BYTES {
                return Some(("image/png".into(), png));
            }
        }
        let mut jpeg = Vec::new();
        DynamicImage::ImageRgb8(img.to_rgb8()).write_with_encoder(JpegEncoder::new_with_quality(&mut jpeg, 80)).ok()?;
        if jpeg.len() <= MAX_IMAGE_BYTES {
            return Some(("image/jpeg".into(), jpeg));
        }
        let (w, h) = (img.width(), img.height());
        if w <= 1 && h <= 1 {
            return None;
        }
        img = img.resize((w * 3 / 4).max(1), (h * 3 / 4).max(1), image::imageops::FilterType::Triangle);
    }
}

/// Claude Code's way of writing a size: `293KB`, `1.5MB`, `900 bytes` (one decimal, rounded half
/// up, `.0` left out).
pub(super) fn file_size(bytes: u64) -> String {
    let tenths = |unit: u64| (bytes as u128 * 20 + unit as u128) / (2 * unit as u128);
    let show = |t: u128, suffix: &str| match t % 10 {
        0 => format!("{}{suffix}", t / 10),
        d => format!("{}.{d}{suffix}", t / 10),
    };
    if bytes < 1024 {
        format!("{bytes} bytes")
    } else if bytes < 1024 * 1024 {
        show(tenths(1024), "KB")
    } else if bytes < 1024 * 1024 * 1024 {
        show(tenths(1024 * 1024), "MB")
    } else {
        show(tenths(1024 * 1024 * 1024), "GB")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Id;
    use crate::machine::tools::ReadRecords;

    #[test]
    fn sizes() {
        assert_eq!(file_size(300_000), "293KB");
        assert_eq!(file_size(MAX_TEXT_BYTES), "256KB");
        assert_eq!(file_size(1280), "1.3KB");
        assert_eq!(file_size(900), "900 bytes");
        assert_eq!(file_size(3 * 1024 * 1024 / 2), "1.5MB");
    }

    #[test]
    fn one_line_over_the_cap_is_cut() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("one.txt"), format!("{}\nend\n", "ż".repeat(75_000))).unwrap();
        let records = ReadRecords::default();
        let ctx = ToolContext { session: Id::new(), dir: tmp.path(), records: &records };
        let out = read(&serde_json::json!({"file_path": "one.txt"}), &ctx).unwrap();
        let crate::machine::output::Block::Text(text) = &out.blocks[0] else { panic!() };
        let (body, note) = text.split_once("\n\n<system-reminder>\n").unwrap();
        // "1\t" and 49 999 two-byte letters: the most of it within 100 000 bytes.
        assert_eq!(body.len(), 99_998 + 2);
        assert!(body.starts_with("1\tżż") && !body.contains('\n'));
        assert!(note.contains(": showing lines 1-1 of 3 total (") && note.contains("offset=2 limit=1 "), "{note}");
    }

    #[test]
    fn a_lines_length_is_that_of_its_numbered_text() {
        let lines: [&[u8]; 8] = [b"", b"plain", "żółw".as_bytes(), b"\xff", b"a\xffb", b"\xf0\x9f\x98", b"x\xf0\x9fy\xc3", b"\xed\xa0\x80z"];
        for n in [1, 9, 10, 99, 100, 123_456] {
            for line in lines {
                assert_eq!(numbered_len(n, line), format!("{n}\t{}", String::from_utf8_lossy(line)).len(), "{n} {line:?}");
            }
        }
    }

    #[test]
    fn allow_large_cuts_at_its_room_with_its_note() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("huge.txt");
        let line = "x".repeat(95);
        fs::write(&path, format!("{line}\n").repeat(1000)).unwrap();
        let records = ReadRecords::default();
        let ctx = ToolContext { session: Id::new(), dir: tmp.path(), records: &records };
        let out = read(&serde_json::json!({"file_path": "huge.txt", "allow_large": true}), &ctx).unwrap();
        let crate::machine::output::Block::Text(text) = &out.blocks[0] else { panic!() };
        // "{n}\t" + 95 + "\n" is about 100 bytes, 25 tokens: 1 000 lines are about 25 000, under the room.
        assert!(!text.contains("Truncated"), "the whole file fits");
        fs::write(&path, format!("{line}\n").repeat(4000)).unwrap();
        let out = read(&serde_json::json!({"file_path": "huge.txt", "allow_large": true, "offset": 2}), &ctx).unwrap();
        let crate::machine::output::Block::Text(text) = &out.blocks[0] else { panic!() };
        let (body, note) = text.split_once("\n\n<system-reminder>\n").unwrap();
        let shown = body.lines().count();
        assert!(body.starts_with("2\txxx"));
        assert!(note.contains(&format!(": showing lines 2-{} of 4001 total (", shown + 1)), "{note}");
        assert!(note.contains("tokens, allow_large had room for 85000 tokens this turn). Call Read with offset="), "{note}");
        assert!(note.contains(&format!("offset={} limit={shown} for", shown + 2)), "{note}");
        assert!(note.ends_with("Even with allow_large, this is more than fits in the context you have left this turn (other large reads in the same turn share that room). Do NOT answer from this page alone if the answer may be further in the file.]\n</system-reminder>"));
    }
}
