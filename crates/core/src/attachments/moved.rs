//! What a thread's messages link to, as the thread goes to another computer: which files go with
//! it, and its messages' links, which name them by their path, made to name them where they are
//! kept there.

use std::path::{Component, Path, PathBuf};

use pulldown_cmark::{Event, Parser, Tag};

use crate::config::Paths;
use crate::files;
use crate::model::Id;
use crate::protocol::{MovedFolders, MovedKind};

/// A file a message links to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Source {
    pub kind: MovedKind,
    pub folder: String,
    pub name: String,
    pub path: PathBuf,
}

/// Where this computer keeps them.
pub fn folders(paths: &Paths) -> MovedFolders {
    let said = |path: PathBuf| path.display().to_string();
    MovedFolders { pasted: said(paths.pasted_dir()), attached: said(paths.attached_dir()), imported: said(paths.imported_dir()) }
}

/// The files in `paths`' folders a message links to, in order.
pub fn files_of(text: &str, paths: &Paths) -> Vec<Source> {
    let roots = [(MovedKind::Pasted, paths.pasted_dir()), (MovedKind::Attached, paths.attached_dir()), (MovedKind::Imported, paths.imported_dir())];
    Parser::new(text)
        .filter_map(|event| match event {
            Event::Start(Tag::Image { dest_url, .. } | Tag::Link { dest_url, .. }) => Some(files::normalize(Path::new(dest_url.as_ref()))),
            _ => None,
        })
        .filter_map(|path| {
            let (kind, inside) = roots.iter().find_map(|(kind, root)| Some((*kind, path.strip_prefix(root).ok()?.to_path_buf())))?;
            let parts: Vec<String> = inside.components().map(|part| part.as_os_str().to_string_lossy().into_owned()).collect();
            let (folder, name) = match (kind, parts.as_slice()) {
                (MovedKind::Pasted, [name]) => (String::new(), name.clone()),
                (MovedKind::Attached | MovedKind::Imported, [folder, name]) => (folder.clone(), name.clone()),
                _ => return None,
            };
            Some(Source { kind, folder, name, path })
        })
        .collect()
}

/// Where a file said to be `folder` and `name` of its kind goes in `root`; `None` when they name
/// anything but a file where files of that kind are kept.
pub fn place_in(root: &Path, kind: MovedKind, folder: &str, name: &str) -> Option<PathBuf> {
    let mut parts = Path::new(name).components();
    let plain = matches!((parts.next(), parts.next()), (Some(Component::Normal(part)), None) if part == name);
    if !plain {
        return None;
    }
    match kind {
        MovedKind::Pasted => folder.is_empty().then(|| root.join(name)),
        // Each in a folder named by an id: its thread's, or its own.
        MovedKind::Attached | MovedKind::Imported => folder.parse::<Id>().ok().map(|id| root.join(id.to_string()).join(name)),
    }
}

/// `text` with its links to files in `from`'s folders leading to the same ones in `to`'s.
pub fn rewritten(text: &str, from: &MovedFolders, to: &MovedFolders) -> String {
    // `attached::markdown` escapes what Markdown would read otherwise in a path; the links to the
    // others have it as it is.
    let escaped = |path: &str| path.replace('\\', "\\\\").replace('&', "\\&");
    let roots = [(from.pasted.clone(), to.pasted.clone()), (escaped(&from.attached), escaped(&to.attached)), (from.imported.clone(), to.imported.clone())];
    let mut text = text.to_string();
    for (from, to) in roots.iter().filter(|(from, to)| !from.is_empty() && from != to) {
        text = text.replace(&format!("](<{from}/"), &format!("](<{to}/"));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attachments::{attached, pasted};

    fn paths(data: &str) -> Paths {
        Paths { data_dir: data.into(), config_file: "/c".into(), runtime_dir: "/r".into() }
    }

    #[test]
    fn a_messages_files_are_found_and_its_links_follow_them() {
        // A folder whose name Markdown would read otherwise, on one side or the other.
        for (here, there) in [("/home/me/.local/share/kapelle", "/data/k"), ("/data/R&amp;D \\x", "/data/k"), ("/data/k", "/data/R&amp;D \\x")] {
            let (here, there) = (paths(here), paths(there));
            let (thread, own) = (Id::new().to_string(), Id::new().to_string());
            let text = |paths: &Paths| {
                let file = attached::markdown(&[attached::Saved { path: paths.attached_dir().join(&thread).join("a & b.txt"), size: 5 }]);
                let image = pasted::markdown(&[paths.pasted_dir().join("p.png")]);
                let text = format!("look at `](</x/`\n\n{file}\n{image}");
                format!("{text}\n[sim.py](<{}>)", paths.imported_dir().join(&own).join("sim.py").display())
            };
            let found = files_of(&text(&here), &here);
            if here.data_dir.to_str() == Some("/home/me/.local/share/kapelle") {
                let said: Vec<_> = found.iter().map(|file| (file.kind, file.folder.as_str(), file.name.as_str())).collect();
                assert_eq!(said, [(MovedKind::Attached, thread.as_str(), "a & b.txt"), (MovedKind::Pasted, "", "p.png"), (MovedKind::Imported, own.as_str(), "sim.py")]);
            }
            assert_eq!(rewritten(&text(&here), &folders(&here), &folders(&there)), text(&there));
        }
        // A link elsewhere stays the user's own, and gives nothing.
        let own = "[x](</etc/passwd>) ![y](</home/me/.local/share/kapelle/pasted/../key>)";
        assert_eq!(files_of(own, &paths("/home/me/.local/share/kapelle")), []);
        assert_eq!(rewritten(own, &folders(&paths("/a")), &folders(&paths("/b"))), own);
    }

    #[test]
    fn a_file_goes_only_where_its_kind_is_kept() {
        let (root, id) = (Path::new("/d/x"), Id::new().to_string());
        assert_eq!(place_in(root, MovedKind::Pasted, "", "a.png"), Some("/d/x/a.png".into()));
        assert_eq!(place_in(root, MovedKind::Attached, &id, "a b.txt"), Some(root.join(&id).join("a b.txt")));
        for (kind, folder, name) in [
            (MovedKind::Pasted, "", "../a.png"),
            (MovedKind::Pasted, "", "/etc/passwd"),
            (MovedKind::Pasted, "", ".."),
            (MovedKind::Pasted, "", ""),
            (MovedKind::Pasted, "", "a/"),
            (MovedKind::Pasted, "sub", "a.png"),
            (MovedKind::Attached, "..", "a.txt"),
            (MovedKind::Attached, "", "a.txt"),
            (MovedKind::Imported, "/etc", "a.txt"),
        ] {
            assert_eq!(place_in(root, kind, folder, name), None, "{folder} {name}");
        }
    }
}
