//! Profiles: groups of projects (work, personal) inside one Kapelle, each
//! perhaps tied to one of Plasma's activities. A project says which profile
//! it is in, and a scratch chat says it for itself; one naming no profile
//! that exists is in the first. The list is in the config.

use serde::{Deserialize, Serialize};

use crate::model::{Id, Project, Thread};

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
