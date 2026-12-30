package org.kapelle.android.ui

import android.graphics.BitmapFactory
import android.util.Base64
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.BrokenImage
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.FitScreen
import androidx.compose.material.icons.filled.ZoomIn
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import org.kapelle.android.model.Reading
import org.kapelle.android.model.Native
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
fun HostImage(alt: String, target: String, links: ChatLinks?, tallest: Dp = 360.dp) = Box(Modifier.keepsPlace()) {
    val body = links?.image(target)
    val palette = KapellePalette.colors
    LaunchedEffect(target, body == null) { if (body == null) links?.loadImage(target) }
    val bitmap = remember(body) { body?.url?.takeIf { body.kind == "image" }?.let(::decodeDataUrl) }
    val shape = RoundedCornerShape(SwissRadius.Card)
    when {
        bitmap != null -> Surface(
            color = palette.codeBg,
            shape = shape,
            border = BorderStroke(1.dp, palette.cardBorder),
            modifier = Modifier.fillMaxWidth().clip(shape).clickable { links?.openFile(target) },
        ) {
            Image(
                bitmap,
                alt.ifEmpty { target },
                contentScale = ContentScale.Fit,
                modifier = Modifier.fillMaxWidth().heightIn(max = tallest),
            )
        }
        body == null -> Surface(
            color = MaterialTheme.colorScheme.surfaceContainerLow,
            shape = shape,
            border = BorderStroke(1.dp, palette.cardBorder),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Row(Modifier.padding(14.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp)
                Text(alt.ifEmpty { target }, style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
        else -> Surface(
            color = MaterialTheme.colorScheme.surfaceContainerLow,
            shape = shape,
            border = BorderStroke(1.dp, palette.cardBorder),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Row(Modifier.padding(14.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Icon(Icons.Default.BrokenImage, null, Modifier.size(18.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
                Column {
                    Text(alt.ifEmpty { target }, style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(unreadable(body, "image"), style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
    }
}

/** The reader: a file of the host's, its text with line numbers (the line it was opened at shown), Markdown as such, or an image to zoom and move. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ReaderDialog(reading: Reading, onClose: () -> Unit) {
    val palette = KapellePalette.colors
    Dialog(onDismissRequest = onClose, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        val opened = reading.opened
        val body = opened?.body
        val bitmap = remember(body) { body?.url?.takeIf { body.kind == "image" }?.let(::decodeDataUrl) }
        val picture = remember(bitmap) { bitmap?.let { PictureState(Size(it.width.toFloat(), it.height.toFloat())) } }
        Scaffold(
            containerColor = MaterialTheme.colorScheme.background,
            topBar = {
                Column {
                    TopAppBar(
                        colors = TopAppBarDefaults.topAppBarColors(containerColor = MaterialTheme.colorScheme.background),
                        navigationIcon = { IconButton(onClick = onClose) { Icon(Icons.Default.Close, "Close") } },
                        title = {
                            Column {
                                val shown = opened?.display ?: reading.target
                                Text(
                                    shown.trimEnd('/').substringAfterLast('/'),
                                    style = MaterialTheme.typography.titleMedium,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Text(
                                    opened?.path ?: shown,
                                    style = MaterialTheme.typography.labelSmall,
                                    fontFamily = FontFamily.Monospace,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    maxLines = 1,
                                    overflow = TextOverflow.StartEllipsis,
                                )
                            }
                        },
                        actions = {
                            val fileText = body?.takeIf { it.kind == "text" }?.text
                            if (!fileText.isNullOrEmpty()) {
                                CopyPill(fileText, "Copy file", Modifier.padding(end = 8.dp))
                            }
                            if (picture != null) {
                                IconButton(onClick = { picture.toggle() }) {
                                    if (picture.look.fitted) Icon(Icons.Default.ZoomIn, "Zoom in") else Icon(Icons.Default.FitScreen, "Fit to the screen")
                                }
                            }
                        },
                    )
                    HorizontalDivider(color = palette.cardBorder)
                }
            },
        ) { padding ->
            Box(Modifier.fillMaxSize().padding(padding)) {
                when {
                    opened == null -> CircularProgressIndicator(Modifier.align(Alignment.Center))
                    body?.kind == "image" -> {
                        if (bitmap != null && picture != null) {
                            ZoomablePicture(bitmap, opened.display, picture)
                        } else {
                            Text("The image couldn't be decoded.", Modifier.align(Alignment.Center).padding(32.dp))
                        }
                    }
                    body?.kind == "text" && opened.markdown && opened.line == null -> LazyColumn(Modifier.fillMaxSize().padding(horizontal = 16.dp)) {
                        item { Markdown(body.text ?: "", Modifier.padding(vertical = 14.dp)) }
                    }
                    body?.kind == "text" -> NumberedText(body.text ?: "", opened.line, remember(opened.path) { Native.language(opened.path) })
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

/** A file's text, coloured as `lang`, a styled line-number gutter before each line, scrolled to `line` (from 1) and highlighted. */
@Composable
private fun NumberedText(text: String, line: Int?, lang: String) {
    val colors = codeColors()
    // Coloured as a whole (a comment may span lines), then cut into them.
    val lines = remember(text, lang, colors) {
        val code = text.trimEnd('\n')
        val whole = coloured(code, lang, colors)
        var start = 0
        code.split('\n').map { whole.subSequence(start, start + it.length).also { line -> start += line.length + 1 } }
    }
    val palette = KapellePalette.colors
    val list = rememberLazyListState()
    LaunchedEffect(line) { if (line != null && line > 1) list.scrollToItem((line - 4).coerceAtLeast(0)) }
    val width = lines.size.toString().length.coerceAtLeast(2)
    val scroll = rememberScrollState()
    val codeStyle = MaterialTheme.typography.bodySmall.copy(
        fontFamily = FontFamily.Monospace,
        lineHeight = 19.sp,
        fontFeatureSettings = "tnum",
    )

    SelectionContainer {
        LazyColumn(
            state = list,
            modifier = Modifier
                .fillMaxSize()
                .background(palette.codeBg)
                .horizontalScroll(scroll)
                .padding(vertical = 8.dp),
        ) {
            itemsIndexed(lines) { n, content ->
                val marked = line == n + 1
                Row(
                    Modifier
                        .height(IntrinsicSize.Min)
                        .background(if (marked) MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.35f) else Color.Transparent),
                ) {
                    Box(
                        Modifier
                            .width(3.dp)
                            .fillMaxHeight()
                            .background(if (marked) MaterialTheme.colorScheme.primary else Color.Transparent),
                    )
                    Text(
                        (n + 1).toString().padStart(width),
                        style = codeStyle.copy(fontWeight = if (marked) FontWeight.Bold else FontWeight.Normal),
                        color = if (marked) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.65f),
                        modifier = Modifier
                            .background(if (marked) Color.Transparent else palette.codeHeaderBg.copy(alpha = 0.45f))
                            .padding(start = 10.dp, end = 10.dp, top = 1.dp, bottom = 1.dp),
                    )
                    Box(Modifier.width(1.dp).fillMaxHeight().background(palette.codeBorder))
                    Text(
                        content,
                        style = codeStyle,
                        color = MaterialTheme.colorScheme.onSurface,
                        softWrap = false,
                        modifier = Modifier.padding(start = 12.dp, end = 16.dp, top = 1.dp, bottom = 1.dp),
                    )
                }
            }
        }
    }
}
