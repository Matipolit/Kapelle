package org.kapelle.android.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.launch

/** Past any row's height: the list is shown to its very end. */
private const val PAST_THE_END = 10_000_000

/**
 * Where a thread's list is looked at. Its rows run from the top down and the list holds the first
 * one that shows, so what grows below (a reply being written) leaves what is read where it is.
 * At its end it stays at its end ([following]), until the user scrolls up from there.
 */
class Follow(val list: LazyListState, following: MutableState<Boolean>, private val near: Float, private val scope: CoroutineScope) {
    var following by following
        private set
    /** Where the list is on the screen, for what grows in it. */
    var place: LayoutCoordinates? = null

    /** How far below what shows the end is, in pixels; a screen and more when its last row doesn't show. */
    private fun toTheEnd(): Float {
        val shown = list.layoutInfo
        val last = shown.visibleItemsInfo.lastOrNull() ?: return 0f
        if (last.index < shown.totalItemsCount - 1) return Float.MAX_VALUE
        return (last.offset + last.size + shown.afterContentPadding - shown.viewportEndOffset).toFloat()
    }

    /** Half a screen and more above the end. */
    val away by derivedStateOf { list.canScrollForward && toTheEnd() > list.layoutInfo.viewportSize.height / 2 }

    /** The user stopped scrolling: at the end, or let go just before it on the way down, it is followed. */
    fun settled() {
        following = !list.canScrollForward || (list.lastScrolledForward && toTheEnd() < near)
    }

    /** To the end, and on with it. */
    fun toEnd() {
        following = true
        val last = list.layoutInfo.totalItemsCount - 1
        if (last >= 0) list.requestScrollToItem(last, PAST_THE_END)
    }

    /** The list's rows are `count` now: while following, the next layout is at their end. */
    fun rows(count: Int) {
        if (following && count > 0 && !list.isScrollInProgress) list.requestScrollToItem(count - 1, PAST_THE_END)
    }

    /**
     * What is at `where` in a row grew by `by` (a picture came): if it starts above what shows, the
     * list moves along, so that what is read below it stays.
     */
    fun grew(where: LayoutCoordinates, by: Int) {
        val top = place?.takeIf { it.isAttached }?.positionInRoot()?.y ?: return
        if (following || where.positionInRoot().y >= top) return
        scope.launch { list.dispatchRawDelta(by.toFloat()) }
    }
}

/** The open thread's, for what is in its rows. */
val LocalFollow = compositionLocalOf<Follow?> { null }

/** The [Follow] of `thread`'s list, whose rows `rows` are: a thread opens at its end. */
@Composable
fun rememberFollow(thread: String, rows: List<*>): Follow {
    val list = rememberLazyListState()
    val scope = rememberCoroutineScope()
    val following = rememberSaveable(thread) { mutableStateOf(true) }
    val near = with(LocalDensity.current) { 48.dp.toPx() }
    val follow = remember(list, following, near) { Follow(list, following, near, scope) }
    val told = remember(follow) { arrayOfNulls<List<*>>(1) }
    // Before the new rows are laid out, so that the end is where they are first drawn.
    SideEffect {
        if (told[0] !== rows) {
            told[0] = rows
            follow.rows(rows.size)
        }
    }
    LaunchedEffect(follow) {
        snapshotFlow { list.isScrollInProgress }.drop(1).collect { if (!it) follow.settled() }
    }
    // What grows without new rows: a row opened, a picture come, the keyboard over the list.
    LaunchedEffect(follow) {
        snapshotFlow { if (follow.following && !list.isScrollInProgress && list.canScrollForward) list.layoutInfo else null }
            .filterNotNull()
            .collect { follow.rows(it.totalItemsCount) }
    }
    return follow
}

/** Tells the thread's list when this grows, so that what is read below it stays where it is. */
@Composable
fun Modifier.keepsPlace(): Modifier {
    val follow = LocalFollow.current ?: return this
    val height = remember { IntArray(1) }
    return onGloballyPositioned { where ->
        val was = height[0]
        height[0] = where.size.height
        if (was != 0 && was != where.size.height) follow.grew(where, where.size.height - was)
    }
}

/** Back to the newest message, while the list is away from it. */
@Composable
fun ToNewest(follow: Follow, modifier: Modifier = Modifier) {
    AnimatedVisibility(follow.away, enter = fadeIn(), exit = fadeOut(), modifier = modifier) {
        Surface(
            onClick = { follow.toEnd() },
            shape = CircleShape,
            color = MaterialTheme.colorScheme.surfaceContainerHigh,
            border = BorderStroke(1.dp, KapellePalette.colors.cardBorder),
            shadowElevation = 4.dp,
            modifier = Modifier.size(42.dp),
        ) {
            Box(contentAlignment = Alignment.Center) {
                Icon(Icons.Default.KeyboardArrowDown, "Go to the newest message", Modifier.size(22.dp))
            }
        }
    }
}
