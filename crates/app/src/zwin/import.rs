//! Importing T3 Code's chats: the list of them, each picked or not, and how the import went.

use zax::{View, ViewExt, column, space, text};

use super::parts::page_head;
use super::state::Shared;

pub fn page(win: Shared) -> impl View + use<> {
    column((page_head(win, || "Import from T3 Code".to_string()), text("Not here yet.").dim().padding(space::L))).grow(1.0)
}
