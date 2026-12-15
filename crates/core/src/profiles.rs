//! Profiles: groups of projects (work, personal) inside one Kapelle, each
//! perhaps tied to one of Plasma's activities. A project says which profile
//! it is in, and a scratch chat says it for itself; one naming no profile
//! that exists is in the first. The list is in the config.

use serde::{Deserialize, Serialize};

use std::collections::BTreeMap;

use crate::model::{Id, Project, Thread};
use crate::protocol::ThreadView;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: Id,
    pub name: String,
    /// The Plasma activity it is shown on (the activity manager's id); at
    /// most one profile has a given activity.
    #[serde(default)]
    pub activity: Option<String>,
}

/// The profile `wanted` names if there is one, else the first; `None` only
/// with no profiles at all. Also the profile shown, from the one last shown.
pub fn resolve(profiles: &[Profile], wanted: Option<Id>) -> Option<Id> {
    wanted.filter(|id| profiles.iter().any(|profile| profile.id == *id)).or_else(|| profiles.first().map(|profile| profile.id))
}

/// The profile a project is in.
pub fn of_project(profiles: &[Profile], project: &Project) -> Option<Id> {
    resolve(profiles, project.profile)
}

/// The profile a thread is listed in: a scratch chat's own, any other its
/// project's.
pub fn of_thread(profiles: &[Profile], thread: &Thread, project: Option<&Project>) -> Option<Id> {
    match project {
        Some(project) if !project.scratch => of_project(profiles, project),
        _ => resolve(profiles, thread.profile),
    }
}

/// The profile tied to `activity`, if one is.
pub fn for_activity(profiles: &[Profile], activity: &str) -> Option<Id> {
    profiles.iter().find(|profile| profile.activity.as_deref() == Some(activity)).map(|profile| profile.id)
}

/// The projects and threads of profile `shown` (`crate::profiles::resolve`
/// gives it): all of them while there are no profiles. Scratch is kept,
/// with only the profile's chats.
pub fn in_profile(projects: &[Project], threads: &[ThreadView], profiles: &[Profile], shown: Option<Id>) -> (Vec<Project>, Vec<ThreadView>) {
    if profiles.is_empty() {
        return (projects.to_vec(), threads.to_vec());
    }
    let projects: Vec<Project> =
        projects.iter().filter(|project| project.scratch || of_project(profiles, project) == shown).cloned().collect();
    let threads = threads
        .iter()
        .filter(|view| {
            let project = projects.iter().find(|project| project.id == view.thread.project);
            project.is_some() && of_thread(profiles, &view.thread, project) == shown
        })
        .cloned()
        .collect();
    (projects, threads)
}

/// How many threads wait for the user (a question, a permission prompt) in
/// each profile that has any. A task is counted through its parent, which
/// waits while it does.
pub fn waiting_by_profile(projects: &[Project], threads: &[ThreadView], profiles: &[Profile]) -> BTreeMap<Id, u32> {
    let mut waiting = BTreeMap::new();
    for view in threads.iter().filter(|view| view.needs_user && !view.is_task()) {
        let project = projects.iter().find(|project| project.id == view.thread.project);
        if let Some(profile) = of_thread(profiles, &view.thread, project) {
            *waiting.entry(profile).or_insert(0) += 1;
        }
    }
    waiting
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::{project, thread_at};

    fn thread(project: &Project) -> Thread {
        Thread { project: project.id, ..thread_at(1) }
    }

    fn profile(name: &str, activity: Option<&str>) -> Profile {
        Profile { id: Id::new(), name: name.into(), activity: activity.map(String::from) }
    }

    #[test]
    fn a_project_naming_no_profile_there_is_in_the_first() {
        let (work, home) = (profile("Work", None), profile("Personal", None));
        let profiles = [work.clone(), home.clone()];
        let mut p = project(None);
        assert_eq!(of_project(&profiles, &p), Some(work.id));
        p.profile = Some(home.id);
        assert_eq!(of_project(&profiles, &p), Some(home.id));
        // Its profile was removed.
        p.profile = Some(Id::new());
        assert_eq!(of_project(&profiles, &p), Some(work.id));
        assert_eq!(of_project(&[], &p), None);
    }

    #[test]
    fn a_scratch_chat_has_its_own_profile() {
        let (work, home) = (profile("Work", None), profile("Personal", None));
        let profiles = [work.clone(), home.clone()];
        let mut scratch = project(None);
        scratch.scratch = true;
        scratch.profile = Some(home.id);
        let mut chat = thread(&scratch);
        assert_eq!(of_thread(&profiles, &chat, Some(&scratch)), Some(work.id));
        chat.profile = Some(home.id);
        assert_eq!(of_thread(&profiles, &chat, Some(&scratch)), Some(home.id));
        // Any other thread goes with its project, whatever it says itself.
        let mut a = project(None);
        a.profile = Some(work.id);
        let in_a = Thread { profile: Some(home.id), ..thread(&a) };
        assert_eq!(of_thread(&profiles, &in_a, Some(&a)), Some(work.id));
    }

    #[test]
    fn an_activity_finds_its_profile() {
        let (work, home) = (profile("Work", Some("w-1")), profile("Personal", None));
        let profiles = [work.clone(), home];
        assert_eq!(for_activity(&profiles, "w-1"), Some(work.id));
        assert_eq!(for_activity(&profiles, "other"), None);
    }
}
