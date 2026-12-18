//! The reader: a file the chat named, shown in place of the chat: a Markdown file as its blocks,
//! other text as code with its lines numbered, the line it was asked at in view.

use zax::{View, ViewExt, column, space, text};

use super::parts::page_head;
use super::state::Shared;

pub fn page(win: Shared) -> impl View + use<> {
    column((page_head(win, || "Reader".to_string()), text("Not here yet.").dim().padding(space::L))).grow(1.0)
}
