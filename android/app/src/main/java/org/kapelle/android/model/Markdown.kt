package org.kapelle.android.model

import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.json.Json
import org.kapelle.wearlink.MdBlock
import org.kapelle.wearlink.Rich

private val blocksJson = Json { ignoreUnknownKeys = true }
private val blocksSerializer = ListSerializer(MdBlock.serializer())

/** The blocks of `source`; as it is written when they can't be had. */
fun markdownBlocks(source: String): List<MdBlock> =
    Native.markdown(source)?.let { blocksJson.decodeFromString(blocksSerializer, it) } ?: listOf(MdBlock.Paragraph(Rich(source)))
