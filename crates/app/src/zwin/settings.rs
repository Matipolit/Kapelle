//! Settings: the general ones (the model that writes titles, the default model and mode, the
//! usage meter), the chat's text size, and profiles (each tied to a Plasma activity or none).

use zax::{View, ViewExt, column, space, text};

use super::parts::page_head;
use super::state::Shared;

pub fn page(win: Shared) -> impl View + use<> {
    column((page_head(win, || "Settings".to_string()), text("Not here yet.").dim().padding(space::L))).grow(1.0)
}
