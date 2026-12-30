package org.kapelle.android.model

import androidx.compose.runtime.Immutable
import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonClassDiscriminator

/*
 * Markdown as the desktop's own parser reads it (`crates/text/src/rich.rs`, whose types these are).
 */

/** How a stretch of words is set. */
@Serializable enum class RichStyle {
    @SerialName("bold") Bold,
    @SerialName("italic") Italic,
    @SerialName("struck") Struck,
    @SerialName("code") Code,
    /** A link to the web, or to write a mail. */
    @SerialName("web") Web,
    /** A link to a file on the host, as it was written. */
    @SerialName("file") File,
}

@Serializable data class RichSpan(val start: Int, val end: Int, val style: RichStyle, val target: String? = null)
@Serializable data class Rich(val text: String, val spans: List<RichSpan> = emptyList())

/** A block of Markdown; `depth`: how many lists it is inside of. One equal to the last isn't drawn again. */
@Immutable
@OptIn(ExperimentalSerializationApi::class)
@Serializable
@JsonClassDiscriminator("is")
sealed interface MdBlock {
    val depth: Int
    val quoted: Boolean

    @Serializable @SerialName("heading") data class Heading(val level: Int, val text: Rich, override val depth: Int = 0, override val quoted: Boolean = false) : MdBlock
    @Serializable @SerialName("paragraph") data class Paragraph(val text: Rich, override val depth: Int = 0, override val quoted: Boolean = false) : MdBlock
    /** `marker`: `•`, `1.`, or a task's `☑` or `☐`. */
    @Serializable @SerialName("item") data class Item(val marker: String, val text: Rich, override val depth: Int = 0, override val quoted: Boolean = false) : MdBlock
    @Serializable @SerialName("code") data class Code(val lang: String, val text: String, override val depth: Int = 0, override val quoted: Boolean = false) : MdBlock
    /** The first row is the head. */
    @Serializable @SerialName("table") data class Table(val rows: List<List<Rich>>, override val depth: Int = 0, override val quoted: Boolean = false) : MdBlock
    @Serializable @SerialName("rule") data class Rule(override val depth: Int = 0, override val quoted: Boolean = false) : MdBlock
    /** An image whose address is a file on the host: shown as the host reads it. */
    @Serializable @SerialName("image") data class Image(val alt: String, val target: String, override val depth: Int = 0, override val quoted: Boolean = false) : MdBlock
}

private val blocksJson = Json { ignoreUnknownKeys = true }
private val blocksSerializer = ListSerializer(MdBlock.serializer())

/** The blocks of `source`; as it is written when they can't be had. */
fun markdownBlocks(source: String): List<MdBlock> =
    Native.markdown(source)?.let { blocksJson.decodeFromString(blocksSerializer, it) } ?: listOf(MdBlock.Paragraph(Rich(source)))
