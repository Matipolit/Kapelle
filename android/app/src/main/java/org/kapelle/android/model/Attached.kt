package org.kapelle.android.model

import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonClassDiscriminator

/** What a sent message brought with it, shown apart from its words (`crates/text/src/brought.rs`); `path` is where the host keeps it. */
@OptIn(ExperimentalSerializationApi::class)
@Serializable
@JsonClassDiscriminator("is")
sealed interface Attached {
    val path: String

    @Serializable @SerialName("image") data class Image(override val path: String) : Attached
    @Serializable @SerialName("file") data class File(val name: String, val size: String, override val path: String) : Attached
}

@Serializable data class Brought(val text: String, val things: List<Attached> = emptyList())

/** `text` without the lines that name what went with it, and those things, in order. */
fun splitAttached(text: String): Brought = Native.brought(text)?.let { Json.decodeFromString(Brought.serializer(), it) } ?: Brought(text)
