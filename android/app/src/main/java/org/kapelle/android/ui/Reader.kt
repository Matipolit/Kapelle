package org.kapelle.android.ui

import android.graphics.BitmapFactory
import android.util.Base64
import androidx.compose.foundation.Image
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.BrokenImage
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import org.kapelle.android.model.Reading
import org.kapelle.android.protocol.FileBody

/** The picture in a `data:<type>;base64,…` address, or `null` when it isn't one that decodes. */
fun decodeDataUrl(url: String): ImageBitmap? = runCatching {
    val comma = url.indexOf(',')
    if (!url.startsWith("data:") || comma < 0 || !url.substring(0, comma).endsWith(";base64")) return null
    val bytes = Base64.decode(url.substring(comma + 1), Base64.DEFAULT)
    BitmapFactory.decodeByteArray(bytes, 0, bytes.size)?.asImageBitmap()
}.getOrNull()

/** Why a file or an image couldn't be shown, as the desktop's reader says it. */
fun unreadable(body: FileBody, what: String): String = when (body.kind) {
    "missing" -> "There is no $what there."
    "tooLarge" -> "Too large to show here (${sizeText(body.bytes ?: 0)})."
    "notText" -> "Not a text file."
    "notImage" -> "Not an image that can be shown."
    "unreadable" -> body.message ?: "It couldn't be read."
    else -> "This app can't show it (${body.kind})."
}

/** An image of a reply that is a file on the host: asked for, then shown; a tap opens it in the reader. */
@Composable
fun HostImage(alt: String, target: String, links: ChatLinks?) {
    val body = links?.image(target)
    LaunchedEffect(target, body == null) { if (body == null) links?.loadImage(target) }
    val bitmap = remember(body) { body?.url?.takeIf { body.kind == "image" }?.let(::decodeDataUrl) }
    val shape = RoundedCornerShape(8.dp)
    when {
        bitmap != null -> Image(
            bitmap,
            alt.ifEmpty { target },
            contentScale = ContentScale.Fit,
            modifier = Modifier.fillMaxWidth().heightIn(max = 360.dp).clip(shape).clickable { links?.openFile(target) },
        )
        body == null -> Surface(color = MaterialTheme.colorScheme.surfaceContainerHigh, shape = shape, modifier = Modifier.fillMaxWidth()) {
            Row(Modifier.padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
                CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp)
                Text(alt.ifEmpty { target }, style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.padding(start = 10.dp))
            }
        }
        else -> Surface(color = MaterialTheme.colorScheme.surfaceContainerHigh, shape = shape, modifier = Modifier.fillMaxWidth()) {
            Row(Modifier.padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Default.BrokenImage, null, Modifier.size(18.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
                Column(Modifier.padding(start = 10.dp)) {
                    Text(alt.ifEmpty { target }, style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(unreadable(body, "image"), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
    }
}

/** The reader: a file of the host's, its text with line numbers (the line it was opened at shown), Markdown as such, or an image. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ReaderDialog(reading: Reading, onClose: () -> Unit) {
    Dialog(onDismissRequest = onClose, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        val opened = reading.opened
        Scaffold(
            topBar = {
                TopAppBar(
                    navigationIcon = { IconButton(onClick = onClose) { Icon(Icons.Default.Close, "Close") } },
                    title = {
                        Column {
                            // Its name, and where it is under it: a phone hasn't the width for a whole path.
                            val shown = opened?.display ?: reading.target
                            Text(shown.trimEnd('/').substringAfterLast('/'), maxLines = 1, overflow = TextOverflow.Ellipsis)
                            Text(
                                opened?.path ?: shown,
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 2,
                                overflow = TextOverflow.StartEllipsis,
                            )
                        }
                    },
                )
            },
        ) { padding ->
            Box(Modifier.fillMaxSize().padding(padding)) {
                val body = opened?.body
                when {
                    opened == null -> CircularProgressIndicator(Modifier.align(Alignment.Center))
                    body?.kind == "image" -> {
                        val bitmap = remember(body) { body.url?.let(::decodeDataUrl) }
                        if (bitmap != null) Image(bitmap, opened.display, contentScale = ContentScale.Fit, modifier = Modifier.fillMaxSize().padding(8.dp))
                        else Text("The image couldn't be decoded.", Modifier.align(Alignment.Center).padding(32.dp))
                    }
                    body?.kind == "text" && opened.markdown && opened.line == null -> LazyColumn(Modifier.fillMaxSize().padding(horizontal = 16.dp)) {
                        item { Markdown(body.text ?: "", Modifier.padding(vertical = 12.dp)) }
                    }
                    body?.kind == "text" -> NumberedText(body.text ?: "", opened.line)
                    else -> Text(
                        unreadable(body ?: FileBody("missing"), "file"),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.align(Alignment.Center).padding(32.dp),
                    )
                }
            }
        }
    }
}

/** A file's text, a line number before each line, scrolled to `line` (from 1) and marked. */
@Composable
private fun NumberedText(text: String, line: Int?) {
    val lines = remember(text) { text.trimEnd('\n').split('\n') }
    val list = rememberLazyListState()
    LaunchedEffect(line) { if (line != null && line > 1) list.scrollToItem((line - 4).coerceAtLeast(0)) }
    val width = lines.size.toString().length
    val scroll = rememberScrollState()
    SelectionContainer {
        LazyColumn(state = list, modifier = Modifier.fillMaxSize().horizontalScroll(scroll).padding(vertical = 8.dp)) {
            itemsIndexed(lines) { n, content ->
                val marked = line == n + 1
                Row(
                    Modifier.padding(horizontal = 8.dp).let { if (marked) it.clip(RoundedCornerShape(4.dp)) else it },
                ) {
                    Surface(color = if (marked) MaterialTheme.colorScheme.secondaryContainer else MaterialTheme.colorScheme.surface) {
                        Row {
                            Text(
                                (n + 1).toString().padStart(width),
                                fontFamily = FontFamily.Monospace,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.padding(end = 12.dp),
                            )
                            Text(content, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall, softWrap = false)
                        }
                    }
                }
            }
        }
    }
}
