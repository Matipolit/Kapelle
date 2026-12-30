package org.kapelle.android.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.Undo
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.TransformedText
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withContext
import org.kapelle.android.model.EDIT_AROUND
import org.kapelle.android.model.EditDraft
import org.kapelle.android.model.diffLines
import org.kapelle.android.model.Native
import org.kapelle.android.model.linesPutIn
import org.kapelle.android.model.nearDiff
import org.kapelle.android.protocol.EditAsked

/** What the card of an edit that waits can ask for. */
interface EditActions {
    fun change(item: String, change: (EditDraft) -> EditDraft)
    fun edit(item: String)
    fun accept(item: String)
    fun acceptRest(item: String)
    fun reject(item: String)
}

/** The open thread's edits that wait: what was done with each here, and what can be. */
class Edits(val drafts: Map<String, EditDraft>, val actions: EditActions)

val LocalEdits = compositionLocalOf<Edits?> { null }

/** The diff, its counts and tints follow the typing this long after it stops. */
private const val REST_MS = 150L

/** What a version of the file changes; `putIn`: its lines that are new. */
private data class Worked(val diff: String, val added: Int, val removed: Int, val putIn: Set<Int> = emptySet())

/** What the version shown changes: the agent's as the host says it, else worked out from the user's. */
@Composable
private fun workedOut(edit: EditAsked, draft: EditDraft): Worked {
    val agents = Worked(edit.diff, edit.added, edit.removed)
    val file = draft.file
    val worked by produceState(agents, edit, file, draft.typed) {
        if (file == null) {
            value = agents
            return@produceState
        }
        delay(REST_MS)
        value = withContext(Dispatchers.Default) {
            val diff = diffLines(file.before, draft.typed ?: file.after)
            val lines = if (diff.isEmpty()) emptyList() else diff.split('\n')
            Worked(nearDiff(diff, EDIT_AROUND), lines.count { it.startsWith("+") }, lines.count { it.startsWith("-") }, linesPutIn(diff))
        }
    }
    return worked
}

/** The card of an edit that waits for the user ("Review edits"): its diff, and what to do with it. */
@Composable
fun EditCard(item: String, edit: EditAsked, modifier: Modifier = Modifier) {
    val edits = LocalEdits.current ?: return
    val actions = edits.actions
    val draft = edits.drafts[item] ?: EditDraft()
    val palette = KapellePalette.colors
    val links = LocalChatLinks.current
    val worked = workedOut(edit, draft)
    Surface(
        color = palette.waitingContainer,
        shape = RoundedCornerShape(SwissRadius.Card),
        border = BorderStroke(1.dp, palette.waitingBorder),
        modifier = modifier.fillMaxWidth().padding(vertical = 8.dp),
    ) {
        Column(Modifier.padding(13.dp), verticalArrangement = Arrangement.spacedBy(9.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    "CLAUDE WANTS TO CHANGE",
                    style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.SemiBold, letterSpacing = 0.8.sp),
                    color = palette.waiting,
                    modifier = Modifier.weight(1f),
                )
                if (draft.typed != null) YourVersion()
            }
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(
                    edit.path,
                    fontFamily = FontFamily.Monospace,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.primary,
                    maxLines = 1,
                    overflow = TextOverflow.StartEllipsis,
                    modifier = Modifier.weight(1f, fill = false).clickable { links?.openFile(edit.path) },
                )
                LineCounts(worked.added, worked.removed)
            }
            if (worked.diff.isNotEmpty()) Clipped(worked.diff, diff = true, lang = remember(edit.path) { Native.language(edit.path) })
            Trouble(draft) { actions.change(item) { it.takeNow() } }
            if (draft.rejecting) Rejecting(item, draft, actions) else Answers(item, edit, draft, actions)
        }
    }
    if (draft.editing) EditorDialog(item, edit, draft, worked, actions)
}

@Composable
private fun YourVersion() = Text(
    "YOUR VERSION",
    style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.SemiBold, letterSpacing = 0.6.sp),
    color = MaterialTheme.colorScheme.primary,
)

/** What stands in the way of an answer. */
@Composable
private fun Trouble(draft: EditDraft, onTakeNow: () -> Unit) {
    if (draft.now != null) {
        Text(
            "The file changed on the disk after you were shown it. What you typed can't land over that: it is still here, for you to copy what you want of it before you take the file as it is now.",
            style = MaterialTheme.typography.bodySmall,
            color = KapellePalette.colors.waiting,
        )
        SmallButton("Use the file as it is now", onTakeNow)
    } else if (draft.whyNot.isNotEmpty()) {
        Text(draft.whyNot, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
private fun SmallButton(words: String, onClick: () -> Unit) = OutlinedButton(
    onClick = onClick,
    shape = RoundedCornerShape(SwissRadius.Tight),
    border = BorderStroke(1.dp, KapellePalette.colors.cardBorder),
    contentPadding = PaddingValues(horizontal = 14.dp, vertical = 6.dp),
) { Text(words, color = MaterialTheme.colorScheme.onSurface) }

@Composable
private fun AcceptButton(item: String, draft: EditDraft, actions: EditActions) = Button(
    enabled = !draft.stuck,
    onClick = { actions.accept(item) },
    shape = RoundedCornerShape(SwissRadius.Tight),
    contentPadding = PaddingValues(horizontal = 14.dp, vertical = 6.dp),
) {
    Icon(Icons.Default.Check, null, Modifier.size(15.dp))
    Spacer(Modifier.width(6.dp))
    Text(if (draft.typed != null) "Accept my version" else "Accept")
}

@Composable
private fun Answers(item: String, edit: EditAsked, draft: EditDraft, actions: EditActions) {
    FlowRow(
        Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End),
        itemVerticalAlignment = Alignment.CenterVertically,
    ) {
        SmallButton("Reject") { actions.change(item) { it.copy(rejecting = true) } }
        if (edit.editable && !(draft.whyNot.isNotEmpty() && draft.file == null)) SmallButton("Edit") { actions.edit(item) }
        AcceptButton(item, draft, actions)
        if (draft.typed == null) {
            TextButton(onClick = { actions.acceptRest(item) }) { Text("Accept the rest of this turn") }
        }
    }
}

/** Asks why the edit is rejected, which may be left out. */
@Composable
private fun Rejecting(item: String, draft: EditDraft, actions: EditActions) {
    OutlinedTextField(
        value = draft.why,
        onValueChange = { why -> actions.change(item) { it.copy(why = why) } },
        shape = RoundedCornerShape(SwissRadius.Tight),
        label = { Text("What should the agent do instead?") },
        supportingText = { Text("May be left empty") },
        keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
        modifier = Modifier.fillMaxWidth(),
    )
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End)) {
        TextButton(onClick = { actions.change(item) { it.copy(rejecting = false) } }) { Text("Back") }
        Button(
            onClick = { actions.reject(item) },
            shape = RoundedCornerShape(SwissRadius.Tight),
            colors = ButtonDefaults.buttonColors(containerColor = MaterialTheme.colorScheme.error, contentColor = MaterialTheme.colorScheme.onError),
        ) { Text("Reject") }
    }
}

/** The whole file with the change in it, over the screen, to be changed further. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun EditorDialog(item: String, edit: EditAsked, draft: EditDraft, worked: Worked, actions: EditActions) {
    val close = { actions.change(item) { it.copy(editing = false) } }
    Dialog(onDismissRequest = close, properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        Scaffold(
            containerColor = MaterialTheme.colorScheme.background,
            modifier = Modifier.imePadding(),
            topBar = {
                Column {
                    TopAppBar(
                        colors = TopAppBarDefaults.topAppBarColors(containerColor = MaterialTheme.colorScheme.background),
                        navigationIcon = { IconButton(onClick = close) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back to the diff") } },
                        title = {
                            Column {
                                Text(edit.path.substringAfterLast('/'), style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                LineCounts(worked.added, worked.removed)
                            }
                        },
                        actions = {
                            IconButton(enabled = draft.typed != null && draft.now == null, onClick = { actions.change(item) { it.copy(typed = null) } }) {
                                Icon(Icons.AutoMirrored.Filled.Undo, "The agent's version")
                            }
                            Box(Modifier.padding(end = 8.dp)) { AcceptButton(item, draft, actions) }
                        },
                    )
                    HorizontalDivider(color = KapellePalette.colors.cardBorder)
                }
            },
        ) { padding ->
            Column(Modifier.fillMaxSize().padding(padding)) {
                if (draft.now != null || draft.whyNot.isNotEmpty()) {
                    Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Trouble(draft) { actions.change(item) { it.takeNow() } }
                    }
                }
                val file = draft.file
                if (file == null) {
                    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
                } else {
                    Editor(
                        text = draft.typed ?: file.after,
                        firstLine = file.firstLine,
                        lang = remember(edit.path) { Native.language(edit.path) },
                        putIn = worked.putIn,
                        onText = { text -> actions.change(item) { it.copy(typed = text.takeIf { text != file.after }) } },
                    )
                }
            }
        }
    }
}

/** Where line `n` (from 0) of `text` starts. */
private fun lineStart(text: String, n: Int): Int {
    var at = 0
    repeat(n) {
        val end = text.indexOf('\n', at)
        if (end < 0) return at
        at = end + 1
    }
    return at
}

/** The file's text to type in, coloured, the lines put in on green; opened at the change. */
@Composable
private fun Editor(text: String, firstLine: Int, lang: String, putIn: Set<Int>, onText: (String) -> Unit) {
    var value by remember { mutableStateOf(TextFieldValue(text, TextRange(lineStart(text, firstLine)))) }
    // Set from outside (the agent's version again, the file as it is now).
    if (value.text != text) value = TextFieldValue(text, TextRange(lineStart(text, firstLine)))
    val scroll = rememberScrollState()
    var layout by remember { mutableStateOf<TextLayoutResult?>(null) }
    val colors = codeColors()
    val coloured = remember(value.text, lang, colors) { TransformedText(coloured(value.text, lang, colors), OffsetMapping.Identity) }
    val green = KapellePalette.colors.addedBg
    LaunchedEffect(Unit) {
        // A third of the way down the page, once it is laid out.
        val laid = snapshotFlow { layout }.first { it != null }!!
        val height = snapshotFlow { scroll.viewportSize }.first { it > 0 }
        val top = laid.getLineTop(laid.getLineForOffset(lineStart(text, firstLine).coerceAtMost(laid.layoutInput.text.length)))
        scroll.scrollTo((top - height / 3).toInt().coerceAtLeast(0))
    }
    Box(Modifier.fillMaxSize().background(KapellePalette.colors.codeBg).verticalScroll(scroll)) {
        BasicTextField(
            value = value,
            onValueChange = { next ->
                val typed = next.text != value.text
                value = next
                if (typed) onText(next.text)
            },
            textStyle = MaterialTheme.typography.bodySmall.copy(
                fontFamily = FontFamily.Monospace,
                lineHeight = 19.sp,
                color = MaterialTheme.colorScheme.onSurface,
            ),
            cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
            keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.None, autoCorrectEnabled = false),
            visualTransformation = VisualTransformation { if (it.text == coloured.text.text) coloured else TransformedText(it, OffsetMapping.Identity) },
            onTextLayout = { layout = it },
            modifier = Modifier
                .fillMaxWidth()
                .padding(vertical = 8.dp)
                .drawBehind { layout?.let { putInLines(it, putIn).forEach { (top, bottom) -> drawRect(green, Offset(0f, top), Size(size.width, bottom - top)) } } }
                .padding(horizontal = 12.dp),
        )
    }
}

/** From where to where each of the lines `putIn` is in `laid`, wrapped ones whole. */
private fun putInLines(laid: TextLayoutResult, putIn: Set<Int>): List<Pair<Float, Float>> {
    if (putIn.isEmpty()) return emptyList()
    val text = laid.layoutInput.text.text
    val out = mutableListOf<Pair<Float, Float>>()
    var start = 0
    var n = 0
    while (start <= text.length) {
        val end = text.indexOf('\n', start).let { if (it < 0) text.length else it }
        if (n in putIn) out += laid.getLineTop(laid.getLineForOffset(start)) to laid.getLineBottom(laid.getLineForOffset(end))
        start = end + 1
        n++
    }
    return out
}

/** What a tool's row says of the review its edit went through. */
@Composable
fun ReviewTag(state: String, changed: Boolean) {
    val palette = KapellePalette.colors
    val (words, color) = when {
        state == "allowed" && changed -> "EDITED" to MaterialTheme.colorScheme.primary
        state == "allowed" -> "ACCEPTED" to palette.online
        state == "denied" -> "REJECTED" to MaterialTheme.colorScheme.error
        else -> return
    }
    Text(words, style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.SemiBold, letterSpacing = 0.6.sp), color = color)
}

/** `+3 −1`, on green and red. */
@Composable
fun LineCounts(added: Int?, removed: Int?) {
    val palette = KapellePalette.colors
    @Composable
    fun count(words: String, color: Color, background: Color) = Surface(color = background, shape = RoundedCornerShape(4.dp)) {
        Text(
            words,
            style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace, fontFeatureSettings = "tnum"),
            color = color,
            modifier = Modifier.padding(horizontal = 5.dp, vertical = 1.dp),
        )
    }
    if (added == null && removed == null) return
    Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        if (added != null) count("+$added", palette.added, palette.addedBg)
        if (removed != null) count("−$removed", palette.removed, palette.removedBg)
    }
}
