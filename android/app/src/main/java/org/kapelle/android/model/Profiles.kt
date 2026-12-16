package org.kapelle.android.model

import org.kapelle.android.protocol.Profile
import org.kapelle.android.protocol.Project
import org.kapelle.android.protocol.ThreadView

/*
 * Profiles, as crates/core/src/profiles.rs and view::in_profile have them: a project says which
 * profile it is in, a scratch chat says it for itself, and one naming no profile there is in the
 * first.
 */

/** The profile `wanted` names if there is one, else the first; `null` only with no profiles. */
fun resolveProfile(profiles: List<Profile>, wanted: String?): String? =
    wanted?.takeIf { id -> profiles.any { it.id == id } } ?: profiles.firstOrNull()?.id

fun profileOf(profiles: List<Profile>, project: Project): String? = resolveProfile(profiles, project.profile)

/** A scratch chat's own profile, any other thread's its project's. */
fun profileOf(profiles: List<Profile>, thread: ThreadView, project: Project?): String? =
    if (project != null && !project.scratch) profileOf(profiles, project) else resolveProfile(profiles, thread.profile)

/** The projects and threads of profile `shown`: all of them with no profiles. Scratch is kept, with only the profile's chats. */
fun inProfile(projects: List<Project>, threads: List<ThreadView>, profiles: List<Profile>, shown: String?): Pair<List<Project>, List<ThreadView>> {
    if (profiles.isEmpty()) return projects to threads
    val kept = projects.filter { it.scratch || profileOf(profiles, it) == shown }
    val byId = kept.associateBy { it.id }
    return kept to threads.filter { t -> byId[t.project]?.let { profileOf(profiles, t, it) == shown } == true }
}

/** By profile: how many threads wait for the user there (tasks are counted through their parents). */
fun waitingByProfile(projects: List<Project>, threads: List<ThreadView>, profiles: List<Profile>): Map<String, Int> {
    val byId = projects.associateBy { it.id }
    return threads.filter { it.needsUser && it.task == null }
        .mapNotNull { profileOf(profiles, it, byId[it.project]) }
        .groupingBy { it }.eachCount()
}
