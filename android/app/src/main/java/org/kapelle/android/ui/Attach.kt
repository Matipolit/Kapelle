package org.kapelle.android.ui

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Matrix
import android.media.ExifInterface
import android.net.Uri
import android.provider.OpenableColumns
import android.util.Base64
import org.kapelle.android.model.Attachment
import org.kapelle.android.protocol.AttachedFile
import org.kapelle.android.protocol.PastedImage
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream

/** The most one file may be, as the host takes it. */
const val MAX_FILE_BYTES = 10 * 1024 * 1024
/** An image is made this small on its longest side before it goes, as the desktop makes pasted ones. */
private const val MAX_EDGE = 2000
/** The images agents take as they are. */
private val SENT_AS_IS = setOf("image/png", "image/jpeg", "image/gif", "image/webp")

/** `bytes` as people read a size: `12.3 KB`. */
fun sizeText(bytes: Long): String = when {
    bytes < 1000 -> "$bytes B"
    bytes < 1_000_000 -> "%.1f KB".format(bytes / 1000.0)
    else -> "%.1f MB".format(bytes / 1_000_000.0)
}

private fun base64(bytes: ByteArray) = Base64.encodeToString(bytes, Base64.NO_WRAP)

/**
 * The file at `uri` read to go with a message: an image as one (made smaller, or into a JPEG
 * when agents can't take its kind, such as a phone's HEIC photo), anything else as a file. Reads
 * the disk: not on the main thread.
 */
fun readAttachment(context: Context, uri: Uri): Result<Attachment> = runCatching {
    val resolver = context.contentResolver
    var name = uri.lastPathSegment?.substringAfterLast('/') ?: "file"
    var size = -1L
    resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use { cursor ->
        if (cursor.moveToFirst()) {
            cursor.getString(0)?.let { name = it }
            if (!cursor.isNull(1)) size = cursor.getLong(1)
        }
    }
    if (size > MAX_FILE_BYTES) throw IllegalArgumentException("$name is too large to attach (${sizeText(size)}; ${sizeText(MAX_FILE_BYTES.toLong())} at most).")
    val bytes = resolver.openInputStream(uri)?.use { input ->
        val out = ByteArrayOutputStream()
        val buffer = ByteArray(64 * 1024)
        while (true) {
            val n = input.read(buffer)
            if (n < 0) break
            out.write(buffer, 0, n)
            if (out.size() > MAX_FILE_BYTES) throw IllegalArgumentException("$name is too large to attach (${sizeText(MAX_FILE_BYTES.toLong())} at most).")
        }
        out.toByteArray()
    } ?: throw IllegalArgumentException("$name can't be read.")
    val type = resolver.getType(uri) ?: ""
    if (type.startsWith("image/")) image(name, type, bytes)?.let { return@runCatching it }
    Attachment(name, bytes.size.toLong(), file = AttachedFile(name, base64(bytes)))
}

/** `bytes` as an image to send, or null when it can't be read as one (it goes as a file). */
internal fun image(name: String, type: String, bytes: ByteArray): Attachment? {
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
    if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
    // A camera keeps the sensor's way up and says in EXIF how to turn it; decoding ignores that,
    // so a photo that needs turning is turned here (and goes re-encoded).
    val turn = orientation(bytes)
    if (type in SENT_AS_IS && turn.isIdentity && maxOf(bounds.outWidth, bounds.outHeight) <= MAX_EDGE) {
        return Attachment(name, bytes.size.toLong(), image = PastedImage(type, base64(bytes)))
    }
    // Decoded about twice the size wanted at most, then scaled to it.
    var sample = 1
    while (maxOf(bounds.outWidth, bounds.outHeight) / (sample * 2) >= MAX_EDGE) sample *= 2
    val decoded = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample }) ?: return null
    val scale = MAX_EDGE.toFloat() / maxOf(decoded.width, decoded.height)
    val scaled = if (scale < 1f) Bitmap.createScaledBitmap(decoded, (decoded.width * scale).toInt().coerceAtLeast(1), (decoded.height * scale).toInt().coerceAtLeast(1), true) else decoded
    val sized = if (turn.isIdentity) scaled else Bitmap.createBitmap(scaled, 0, 0, scaled.width, scaled.height, turn, true)
    // A PNG keeps its transparency; anything else becomes a JPEG.
    val png = type == "image/png"
    val out = ByteArrayOutputStream()
    sized.compress(if (png) Bitmap.CompressFormat.PNG else Bitmap.CompressFormat.JPEG, 90, out)
    val encoded = out.toByteArray()
    return Attachment(name, encoded.size.toLong(), image = PastedImage(if (png) "image/png" else "image/jpeg", base64(encoded)))
}

/** How the EXIF of `bytes` says to turn the picture to be the right way up; none when it says nothing. */
private fun orientation(bytes: ByteArray): Matrix {
    val matrix = Matrix()
    val tag = runCatching { ExifInterface(ByteArrayInputStream(bytes)).getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL) }
        .getOrDefault(ExifInterface.ORIENTATION_NORMAL)
    when (tag) {
        ExifInterface.ORIENTATION_ROTATE_90 -> matrix.postRotate(90f)
        ExifInterface.ORIENTATION_ROTATE_180 -> matrix.postRotate(180f)
        ExifInterface.ORIENTATION_ROTATE_270 -> matrix.postRotate(270f)
        ExifInterface.ORIENTATION_FLIP_HORIZONTAL -> matrix.postScale(-1f, 1f)
        ExifInterface.ORIENTATION_FLIP_VERTICAL -> matrix.postScale(1f, -1f)
        ExifInterface.ORIENTATION_TRANSPOSE -> { matrix.postRotate(90f); matrix.postScale(-1f, 1f) }
        ExifInterface.ORIENTATION_TRANSVERSE -> { matrix.postRotate(270f); matrix.postScale(-1f, 1f) }
    }
    return matrix
}
