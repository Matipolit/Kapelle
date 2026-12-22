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
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use std::collections::{HashMap, VecDeque};

use kapelle_core::model::{AttachedFile, BackgroundTask, Id, ItemBody, ModelChoice, TaskEnd, PastedImage, PermissionMode, Project, ProviderInfo, SlashCommand, ThreadState};
use kapelle_core::files;
use kapelle_core::profiles::{self, Profile};
use kapelle_core::protocol::{Command, Event, FileBody, ImageBody, ImportFailure, MachineCheck, MachineView, NotifyKind, SecretAsk, SettingsView, ThreadView};
use kapelle_core::secrets::Secret;
use kapelle_core::service::{self, EventSink, Handle};
use kapelle_core::t3::ChatInfo;
use kapelle_core::protocol as places;
use kapelle_core::window::chat::{ChatRow, ChatView, Known, RowKind, RowOp, Speakers, SubagentState};
use kapelle_core::window::reader::{self, ReaderRow};
use kapelle_core::window::sidebar::{self, SideRow};
use kapelle_core::window::UiState;
use qtbridge::{QListModel, QListModelBase, QModelItem, QmlObject, qobject};
use serde_json::{Value, json};

use crate::instance;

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
pub(crate) use crate::shared::held::*;
pub(crate) use crate::shared::start::*;
pub(crate) use crate::shared::threads::*;
use bridge::*;
use models::*;
use session::*;
use state::*;
