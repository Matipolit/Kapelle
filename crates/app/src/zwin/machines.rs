//! Settings → Computers: this computer's service (keep running without a window, lingering),
//! the other machines (add, edit, test, remove, reconnect), remote access and pairing; and adding
//! a project on another machine by walking its folders.

use zax::{View, ViewExt, column, space, text};

use super::parts::page_head;
use super::state::Shared;

pub fn page(win: Shared) -> impl View + use<> {
    column((page_head(win, || "Computers".to_string()), text("Not here yet.").dim().padding(space::L))).grow(1.0)
}

/// Adding a project on `machine`: its folders from home on, one picked.
pub fn remote_folder(win: Shared, machine: String) -> impl View + use<> {
    column((page_head(win, move || format!("Add a project on {machine}")), text("Not here yet.").dim().padding(space::L))).grow(1.0)
}
