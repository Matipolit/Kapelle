//! Plasma's activities, for profiles that follow them: which one is
//! current, the change to another as it happens, and their names for the
//! settings (`activities.cpp`, through Qt's D-Bus on Plasma's activity
//! manager). Without one (another desktop, no session bus) there is no
//! current activity and none to list.

use std::cell::RefCell;

#[cxx::bridge(namespace = "kapelle")]
mod ffi {
    unsafe extern "C++" {
        include!("kapelle/src/activities.h");

        /// From here on, `activity_changed` hears of each change.
        fn watch_activities();
        /// Empty when there is no activity manager.
        fn current_activity() -> String;
        /// Each activity's id, then its name.
        fn list_activities() -> Vec<String>;
    }

    extern "Rust" {
        fn activity_changed(activity: &str);
    }
}

/// An activity, for picking in the settings.
pub struct Activity {
    pub id: String,
    pub name: String,
}

thread_local! {
    /// Told of each change; on the window's thread, as the D-Bus signal comes there.
    static LISTENER: RefCell<Option<Box<dyn Fn(String)>>> = const { RefCell::new(None) };
}

fn activity_changed(activity: &str) {
    if activity.is_empty() {
        return;
    }
    LISTENER.with(|listener| {
        if let Some(listener) = listener.borrow().as_ref() {
            listener(activity.to_owned());
        }
    });
}

/// Calls `listener` with the new activity's id whenever it changes. Needs
/// the Qt application; once.
pub fn watch(listener: impl Fn(String) + 'static) {
    LISTENER.with(|slot| *slot.borrow_mut() = Some(Box::new(listener)));
    ffi::watch_activities();
}

/// The current activity's id, if there is an activity manager.
pub fn current() -> Option<String> {
    Some(ffi::current_activity()).filter(|activity| !activity.is_empty())
}

pub fn list() -> Vec<Activity> {
    ffi::list_activities().chunks_exact(2).map(|pair| Activity { id: pair[0].clone(), name: pair[1].clone() }).collect()
}
