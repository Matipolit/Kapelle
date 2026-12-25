package org.kapelle.android.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.unit.dp
import org.kapelle.android.model.HostState
import org.kapelle.android.model.HostStop
import org.kapelle.android.model.Link
import org.kapelle.android.model.RESTART_SHOWN_MS
import org.kapelle.android.model.Reach
import org.kapelle.android.model.reach

/** How a computer is reached now, in the words of its section and its row. */
fun reachText(state: HostState, now: Long = System.currentTimeMillis()): String = when (state.reach) {
    Reach.Connected -> "connected"
    Reach.Connecting -> if (state.pairing) "pairing…" else "connecting…"
    Reach.Away -> {
        val gone = state.link.gone
        when {
            state.link is Link.Refused -> "refused"
            gone == null -> "not connected"
            gone.stopped == HostStop.Restarting && now - gone.since < RESTART_SHOWN_MS -> "restarting…"
            gone.stopped == HostStop.Stopped -> "stopped"
            else -> "not reachable"
        }
    }
}

/** Why a computer can't be reached, as its last try said. */
fun whyAway(state: HostState): String? =
    (state.link as? Link.Refused)?.reason ?: state.link.gone?.takeIf { it.stopped == null }?.problem

/** What a computer lets this phone do: the three switches it keeps with the phone's key. */
fun allowsText(state: HostState): String {
    val allows = state.allows ?: return state.kapelle?.let { "It runs Kapelle $it, which doesn't say what it lets this phone do." }
        ?: "What it lets this phone do is known once it is reached."
    val may = listOfNotNull(
        "see and steer threads".takeIf { allows.steer },
        "use its files and commands".takeIf { allows.files },
        "add projects there".takeIf { allows.projects },
    )
    return if (may.isEmpty()) "It lets this phone do nothing yet; turn it on there." else "It lets this phone: ${may.joinToString(" · ")}"
}

/** Beside a computer that can't be reached: tries it now. Faint while a try is under way. */
@Composable
fun RetryLink(state: HostState, onRetry: () -> Unit) {
    val trying = state.link is Link.Connecting
    Text(
        if (state.link is Link.Refused) "Try again" else "Retry",
        style = MaterialTheme.typography.labelMedium,
        color = MaterialTheme.colorScheme.primary,
        modifier = Modifier.clip(RoundedCornerShape(SwissRadius.Tight)).clickable(enabled = !trying, onClick = onRetry).padding(horizontal = 6.dp, vertical = 4.dp).alpha(if (trying) 0.4f else 1f),
    )
}
