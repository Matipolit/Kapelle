//! The bridge between the service and QML.
//!
//! QML talks to the `Backend` singleton. Its slots only send commands to
//! the service's thread; what comes back are events, which `Pump` applies
//! on the Qt thread to the session object and the list models.
//!
//! Borrow discipline (qtcord's): qtbridge objects live in `Rc<RefCell<_>>`,
//! and a model change synchronously re-enters QML, which may read any other
//! object. So nothing here holds a borrow of one object while it changes
//! another.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use std::collections::{HashMap, VecDeque};

use kapelle_core::model::{AttachedFile, BackgroundTask, Id, ItemBody, ModelChoice, TaskEnd, PastedImage, PermissionMode, Project, ProviderInfo, SlashCommand, ThreadState};
use kapelle_core::attachments::attached;
use kapelle_core::files;
use kapelle_core::profiles::{self, Profile};
use kapelle_core::protocol::{Command, Event, FileBody, ImageBody, ImportFailure, MachineCheck, MachineView, NotifyKind, SecretAsk, SettingsView, ThreadView};
use kapelle_core::secrets::Secret;
use kapelle_core::service::{self, EventSink, Handle, ServiceConfig};
use kapelle_core::t3::ChatInfo;
use kapelle_core::protocol as places;
use kapelle_core::window::chat::{ChatRow, ChatView, Known, RowKind, RowOp, Speakers, SubagentState};
use kapelle_core::window::reader::{self, ReaderRow};
use kapelle_core::window::sidebar::{self, SideRow};
use kapelle_core::window::UiState;
use qtbridge::{QListModel, QListModelBase, QModelItem, QmlObject, qobject};
use serde_json::{Value, json};

use crate::instance;

/// Set by `main` before QML makes the `Backend` singleton.
pub static START: Mutex<Option<Start>> = Mutex::new(None);

/// The data this Kapelle runs on (`--data`), for the windows it opens on other Kapelles.
pub static DATA_NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// What the window shows: this computer's service, or another Kapelle's.
pub enum Backing {
    Local(ServiceConfig),
    /// Another Kapelle, reached as `name` with `identity`.
    Remote { host: kapelle_core::config::RemoteHost, identity: kapelle_core::access::Identity, name: String },
    /// This computer's service, running without a window, at its window socket.
    Service { socket: PathBuf },
}

pub struct Start {
    pub service: Backing,
    /// Where what is folded in the sidebar is kept.
    pub ui_file: PathBuf,
    /// Hears from later Kapelles asking for the window; none for another Kapelle's.
    pub instance: Option<instance::Listener>,
    /// Open the thread last active once the threads are known (`--shot`).
    pub open_newest: bool,
    /// Then open this file in the reader (`--open-file`).
    pub open_file: Option<String>,
    /// Then send this message to it (`--send`, for measuring).
    pub send: Option<String>,
    /// Files the first composer shown holds, as if picked (`--attach`).
    pub attach: Vec<String>,
    /// What went wrong as the window started, to show at once.
    pub problem: Option<String>,
}

/// Sets the session's `field` to `value`, and says so with `signal` only if it changed.
macro_rules! show {
    ($ui:expr, $field:ident = $value:expr, $signal:ident) => {{
        let value = $value;
        let mut session = $ui.session.borrow_mut();
        if session.$field != value {
            session.$field = value;
            session.$signal();
        }
    }};
}

mod backend;
mod bridge;
mod machines;
mod models;
mod notifications;
mod profile_shown;
mod session;
mod state;
mod tasks;
#[cfg(test)]
mod tests;

pub use backend::Backend;
// What the window drawn with zax (`crate::zwin`) shares with this one.
pub(crate) use bridge::{UiEvent, opened};
pub(crate) use state::{Local, NewThreads, asks, attach_paths, attached_files, exe_replaced, id, image_problem, keep_tail, load_state, local_command, pasted_images, path_from_url, start_again};
use bridge::*;
use models::*;
use session::*;
use state::*;
