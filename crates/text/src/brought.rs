//! What a message brought with it besides its words, found again in its Markdown, where the service
//! links it: images pasted into it and files attached to it, one line each
//! (`kapelle_core::attachments`).

use std::ops::Range;
use std::path::{Component, Path, PathBuf};

use pulldown_cmark::{Event, Parser, Tag};
use serde::Serialize;

/// The name of the folder attached files are kept in, a folder each thread
/// below it: how a window, which doesn't know where the service keeps them,
/// tells their links.
pub const FOLDER: &str = "attached";

/// The name of the folder pasted images are kept in.
pub const PASTED: &str = "pasted";

/// An attached file a message links to.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Found {
    /// Its name: the last part of its path.
    pub name: String,
    pub path: PathBuf,
    /// Its size as the link says it: `12.3 KB`.
    pub size: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "is", rename_all = "camelCase")]
pub enum Thing {
    Image { path: PathBuf },
    File(Found),
}

/// `.` and `..` taken out without asking the filesystem. A leading `~`,
/// a home left for another machine to find, is as far up as `..` goes.
pub fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if out.as_os_str() != "~" {
                    out.pop();
                }
            }
            part => out.push(part),
        }
    }
    out
}

/// The images in `text`, and the links that have a title, that are a line of
/// their own and go to a file, with where each is in it.
fn things(text: &str) -> Vec<(Range<usize>, Thing)> {
    let alone = |range: &Range<usize>| {
        let start = text[..range.start].rfind('\n').map_or(0, |at| at + 1);
        let end = text[range.end..].find('\n').map_or(text.len(), |at| range.end + at);
        text[start..range.start].trim().is_empty() && text[range.end..end].trim().is_empty()
    };
    let file = |address: &str| Some(normalize(Path::new(address))).filter(|path| path.is_absolute());
    Parser::new(text)
        .into_offset_iter()
        .filter_map(|(event, range)| {
            let thing = match event {
                Event::Start(Tag::Link { dest_url, title, .. }) if !title.is_empty() => {
                    let path = file(&dest_url)?;
                    Thing::File(Found { name: path.file_name()?.to_string_lossy().into_owned(), path, size: title.to_string() })
                }
                Event::Start(Tag::Image { dest_url, .. }) => Thing::Image { path: file(&dest_url)? },
                _ => return None,
            };
            alone(&range).then_some((range, thing))
        })
        .collect()
}

/// `text` without the things `which` picks, and those things: the lines they
/// were left out, and the blank lines at its ends.
fn take_out<T>(text: &str, which: impl Fn(Thing) -> Option<T>) -> (String, Vec<T>) {
    let (mut kept, mut found, mut from) = (String::new(), Vec::new(), 0);
    for (range, thing) in things(text) {
        let Some(thing) = which(thing) else { continue };
        let start = text[..range.start].rfind('\n').map_or(0, |at| at + 1);
        let end = text[range.end..].find('\n').map_or(text.len(), |at| range.end + at + 1);
        kept.push_str(&text[from..start]);
        from = end;
        found.push(thing);
    }
    kept.push_str(&text[from..]);
    let kept = kept.trim_end();
    // Blank lines at the start go, a first line's indent stays.
    let start = kept.char_indices().take_while(|(_, c)| c.is_whitespace()).filter(|(_, c)| *c == '\n').last().map_or(0, |(at, _)| at + 1);
    (kept[start..].to_string(), found)
}

/// `text` without the links to files that `which` picks, and those files.
pub fn take_out_files(text: &str, which: impl Fn(&Found) -> bool) -> (String, Vec<Found>) {
    take_out(text, |thing| match thing {
        Thing::File(found) => which(&found).then_some(found),
        Thing::Image { .. } => None,
    })
}

/// Whether the folder `levels` above the file `path` is named `name`.
fn below(path: &Path, levels: usize, name: &str) -> bool {
    path.ancestors().nth(levels).and_then(Path::file_name).is_some_and(|folder| folder == name)
}

/// Whether a file is an attached one, for who doesn't know where the service
/// keeps them: by the name of its folder's folder.
pub fn is_attached(found: &Found) -> bool {
    below(&found.path, 2, FOLDER)
}

/// `text` without what it brought, and that, in order: the images in a folder
/// named `pasted` and the files in a folder of one named `attached`.
pub fn split(text: &str) -> (String, Vec<Thing>) {
    take_out(text, |thing| {
        let brought = match &thing {
            Thing::Image { path } => below(path, 1, PASTED),
            Thing::File(found) => is_attached(found),
        };
        brought.then_some(thing)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_message_brought_is_taken_out_of_its_words() {
        let text = "Look at these\n\n![Pasted image](</d/pasted/1f.png>)\n[a \\[1\\]\\.pdf](</d/attached/t/a [1].pdf> \"12.3 KB\")";
        let (words, things) = split(text);
        assert_eq!(words, "Look at these");
        assert_eq!(things, [Thing::Image { path: "/d/pasted/1f.png".into() }, Thing::File(Found { name: "a [1].pdf".into(), path: "/d/attached/t/a [1].pdf".into(), size: "12.3 KB".into() })]);
        assert_eq!(
            serde_json::to_string(&things).unwrap(),
            r#"[{"is":"image","path":"/d/pasted/1f.png"},{"is":"file","name":"a [1].pdf","path":"/d/attached/t/a [1].pdf","size":"12.3 KB"}]"#
        );
        // The files alone: the image stays in the words.
        assert_eq!(take_out_files(text, is_attached).0, "Look at these\n\n![Pasted image](</d/pasted/1f.png>)");
    }

    #[test]
    fn the_users_own_links_and_images_stay() {
        for own in [
            "See [docs](<https://example.org/a> \"x\") and ![x](<pics/a.png>)",
            "![x](/home/me/pics/a.png)",
            "so ![x](/d/pasted/a.png) it is",
            "```\n![x](/d/pasted/a.png)\n```",
            "[a](</d/attached/a.txt> \"1 B\")",
            "[a](</d/attached/t/a.txt>)",
        ] {
            assert_eq!(split(own), (own.to_string(), vec![]), "{own}");
        }
    }
}
