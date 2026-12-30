package org.kapelle.wear

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import androidx.wear.compose.foundation.lazy.ScalingLazyColumn
import androidx.wear.compose.foundation.lazy.ScalingLazyColumnDefaults
import androidx.wear.compose.foundation.lazy.itemsIndexed
import androidx.wear.compose.foundation.lazy.rememberScalingLazyListState
import androidx.wear.compose.material3.CircularProgressIndicator
import androidx.wear.compose.material3.MaterialTheme
import androidx.wear.compose.material3.ScreenScaffold
import androidx.wear.compose.material3.Text
import kotlinx.coroutines.delay
import org.kapelle.wearlink.WatchLook
import org.kapelle.wearlink.WholePage

/** A message, a tool call or a request, all of it: its first page at once, the next ones as they are scrolled to. */
@Composable
fun WholeScreen(link: WatchLink, thread: String, item: String) {
    val palette = WearPalette.colors
    var pages by remember { mutableStateOf<List<WholePage>>(emptyList()) }
    var problem by remember { mutableStateOf<String?>(null) }
    /** Counts what is asked for: the next page as the end is reached, and again when a problem is tapped. */
    var asked by remember { mutableIntStateOf(0) }
    val lifecycle = LocalLifecycleOwner.current.lifecycle

    suspend fun read(n: Int) {
        val page = link.whole(WatchLook(thread, item, n))
        problem = page.problem
        if (page.problem == null) pages = pages.take(n) + page
    }

    LaunchedEffect(asked) {
        lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            if (pages.isEmpty() || pages.last().more) read(pages.size)
            // What isn't finished is followed at its end.
            while (problem == null && pages.last().run { going && !more }) {
                delay(FOLLOW_MS)
                read(pages.lastIndex)
            }
        }
    }

    val list = rememberScalingLazyListState(initialCenterItemIndex = 0)
    ScreenScaffold(scrollState = list) { padding ->
        ScalingLazyColumn(
            state = list,
            contentPadding = padding,
            verticalArrangement = Arrangement.spacedBy(0.dp),
            // Text to be read: it begins at the top, and what is at the edges stays as large as the rest.
            autoCentering = null,
            scalingParams = ScalingLazyColumnDefaults.scalingParams(edgeScale = 1f, edgeAlpha = 1f),
            modifier = Modifier.fillMaxSize().background(palette.background),
        ) {
            val first = pages.firstOrNull()
            val pieces = pages.flatMap { it.pieces }
            item {
                Column(
                    Modifier.fillMaxWidth().padding(horizontal = TEXT_INSET).padding(top = 10.dp, bottom = 8.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(3.dp),
                ) {
                    val now = pages.lastOrNull()
                    val state = if (now?.going == true) "running" else if (now?.failed == true && now.label != "Error") "failed" else null
                    Overline(listOfNotNull(first?.label, state).joinToString(" · "), if (now?.failed == true) palette.error else palette.signal)
                    if (!first?.title.isNullOrEmpty()) {
                        Text(first!!.title, style = MaterialTheme.typography.titleSmall, color = palette.textPrimary, textAlign = TextAlign.Center)
                    }
                }
            }
            itemsIndexed(pieces) { n, piece ->
                PieceRow(piece, pieces.getOrNull(n - 1), pieces.getOrNull(n + 1), MaterialTheme.typography.bodyMedium, Modifier.padding(horizontal = 10.dp))
            }
            val trouble = problem
            when {
                trouble != null -> item { Box(Modifier.clickable { problem = null; asked++ }) { Note("$trouble Tap to try again.") } }
                first == null || pages.last().more -> item(key = pages.size) {
                    if (first != null) LaunchedEffect(Unit) { asked++ }
                    Box(Modifier.fillMaxWidth().padding(vertical = 10.dp), contentAlignment = Alignment.Center) { CircularProgressIndicator(Modifier.size(24.dp)) }
                }
                pieces.isEmpty() -> item { Note(if (pages.last().going) "Nothing yet." else "Nothing more to show.") }
            }
        }
    }
}
