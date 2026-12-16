//! Edit and Write.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use serde_json::Value;

use super::{Args, FileStamp, Freshness, ToolContext, fs_error, irregular, missing_file, read_whole, resolve, tool_use_error, write_file};
use crate::machine::output::ToolOutput;

/// Ends a result when the session's context has the file as it now is.
const CURRENT: &str = " (file state is current in your context — no need to Read it back)";
/// Ends an Edit's result when the file had changed since the session saw it.
const CHANGED: &str = " (note: the file had been modified on disk since you last read it — the edit applied cleanly, but the file contains other changes not in your context. Read it before edits that depend on surrounding content.)";

pub(super) fn edit(input: &Value, ctx: &ToolContext) -> Result<ToolOutput, ToolOutput> {
    let args = Args::new("Edit", input, &["file_path", "old_string", "new_string", "replace_all"])?;
    let given = args.string("file_path")?;
    let old = args.string("old_string")?;
    let new = args.string("new_string")?;
    let replace_all = args.opt_bool("replace_all")?.unwrap_or(false);
    if old == new {
        return Err(tool_use_error("No changes to make: old_string and new_string are exactly the same."));
    }
    let path = resolve(ctx.dir, given);
    irregular(&path, "edit")?;
    let existing = match read_whole(&path) {
        Ok(found) => Some(found),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(ToolOutput::error(fs_error(&e, "read", &path))),
    };

    let (content, freshness) = match &existing {
        None if old.is_empty() => (new.to_owned(), None),
        None => return Err(tool_use_error(&missing_file(ctx))),
        Some((meta, bytes)) => {
            let Ok(text) = std::str::from_utf8(bytes) else {
                return Err(tool_use_error("This tool can only edit UTF-8 text files."));
            };
            if old.is_empty() && !text.trim().is_empty() {
                return Err(tool_use_error("Cannot create new file - file already exists."));
            }
            // In a file mostly of `\r\n` lines, the model's `\n` stand for `\r\n`: the strings are
            // matched and put in with `\r\n` (as they were, where only that matches); the rest of
            // the file is left as it is.
            let crlf = text.matches("\r\n").count();
            let crlf = crlf > 0 && crlf * 2 > text.matches('\n').count();
            let to_crlf = |s: &str| s.replace("\r\n", "\n").replace('\n', "\r\n");
            let edited = if old.is_empty() {
                if crlf { to_crlf(new) } else { new.to_owned() }
            } else {
                let (old_crlf, new_crlf) = (to_crlf(old), to_crlf(new));
                let (find, put) = if crlf && text.contains(&old_crlf) { (old_crlf.as_str(), new_crlf.as_str()) } else { (old, new) };
                match text.matches(find).count() {
                    0 => return Err(tool_use_error(&format!("String to replace not found in file.\nString: {old}"))),
                    n if n > 1 && !replace_all => {
                        return Err(tool_use_error(&format!(
                            "Found {n} matches of the string to replace, but replace_all is false. To replace all occurrences, set replace_all to true. To replace only one occurrence, please provide more context to uniquely identify the instance.\nString: {old}"
                        )));
                    }
                    _ => text.replace(find, put),
                }
            };
            (edited, Some(ctx.records.check(ctx.session, &path, &FileStamp::new(meta, bytes))))
        }
    };
    save(&path, content.as_bytes(), ctx)?;
    let done = if replace_all { "has been updated. All occurrences were successfully replaced." } else { "has been updated successfully." };
    let note = match freshness {
        None | Some(Freshness::Current) => CURRENT,
        Some(Freshness::NotRead) => "",
        Some(Freshness::Changed) => CHANGED,
    };
    Ok(ToolOutput::text(format!("The file {given} {done}{note}")))
}

pub(super) fn write(input: &Value, ctx: &ToolContext) -> Result<ToolOutput, ToolOutput> {
    let args = Args::new("Write", input, &["file_path", "content"])?;
    let given = args.string("file_path")?;
    let content = args.string("content")?;
    let path = resolve(ctx.dir, given);
    irregular(&path, "write")?;
    let existed = match read_whole(&path) {
        Ok((meta, bytes)) => {
            if ctx.records.check(ctx.session, &path, &FileStamp::new(&meta, &bytes)) == Freshness::Changed {
                return Err(tool_use_error(
                    "File has been modified since read, either by the user or by a linter. Read it again before attempting to write it.",
                ));
            }
            true
        }
        Err(e) if e.kind() == ErrorKind::NotFound => false,
        Err(e) => return Err(ToolOutput::error(fs_error(&e, "open", &path))),
    };
    save(&path, content.as_bytes(), ctx)?;
    Ok(ToolOutput::text(if existed {
        format!("The file {given} has been updated successfully.{CURRENT}")
    } else {
        format!("File created successfully at: {given}{CURRENT}")
    }))
}

/// Writes the file and records it as the session now knows it.
fn save(path: &Path, bytes: &[u8], ctx: &ToolContext) -> Result<(), ToolOutput> {
    write_file(path, bytes).map_err(|e| ToolOutput::error(fs_error(&e, "open", path)))?;
    if let Ok(meta) = fs::metadata(path) {
        ctx.records.seen(ctx.session, path, FileStamp::new(&meta, bytes));
    }
    Ok(())
}
