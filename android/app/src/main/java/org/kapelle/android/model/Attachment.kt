package org.kapelle.android.model

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import org.kapelle.android.protocol.AttachedFile
import org.kapelle.android.protocol.PastedImage
import java.util.UUID

/** Something waiting in the composer to go with the next message: an image or a file, as bytes. */
data class Attachment(
    val name: String,
    /** Its size in bytes, as sent. */
    val size: Long,
    val image: PastedImage? = null,
    val file: AttachedFile? = null,
    val id: String = UUID.randomUUID().toString(),
) {
    /** How much it adds to the message: its base64. */
    val weight get() = (image?.data ?: file?.data ?: "").length
}

/** The most base64 one message's attachments may come to, as the desktop's composer allows. */
const val MAX_ATTACHED_DATA = 14 * 1024 * 1024

/** What waits in each thread's composer to go with its next message. */
class Attachments {
    private val _byThread = MutableStateFlow<Map<String, List<Attachment>>>(emptyMap())
    val byThread: StateFlow<Map<String, List<Attachment>>> = _byThread.asStateFlow()

    fun of(thread: String): List<Attachment> = _byThread.value[thread] ?: emptyList()

    /** Adds `attachment` to what goes with `thread`'s next message; why not, when it doesn't fit. */
    fun add(thread: String, attachment: Attachment): String? {
        if (of(thread).sumOf { it.weight } + attachment.weight > MAX_ATTACHED_DATA) {
            return "${attachment.name} doesn't fit in this message: one message takes about 10 MB in all."
        }
        _byThread.update { it + (thread to ((it[thread] ?: emptyList()) + attachment)) }
        return null
    }

    fun remove(thread: String, id: String) = _byThread.update { all -> all + (thread to (all[thread] ?: emptyList()).filter { it.id != id }) }

    /** The message they went with is on its way: nothing waits in `thread` any more. */
    fun sent(thread: String) = _byThread.update { it - thread }

    /** What went with a message the host didn't take, back in front of what waits in `thread` now. */
    fun handBack(thread: String, images: List<PastedImage>, files: List<AttachedFile>) {
        val back = images.map { Attachment("Image", it.data.length * 3L / 4, image = it) } +
            files.map { Attachment(it.name, it.data.length * 3L / 4, file = it) }
        if (back.isNotEmpty()) _byThread.update { it + (thread to (back + (it[thread] ?: emptyList()))) }
    }
}
