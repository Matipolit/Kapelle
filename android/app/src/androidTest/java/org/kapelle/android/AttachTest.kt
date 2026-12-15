package org.kapelle.android

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color
import android.media.ExifInterface
import android.util.Base64
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.kapelle.android.ui.image
import java.io.File

/** On a device: a photo the camera marked as turned goes the right way up. */
@RunWith(AndroidJUnit4::class)
class AttachTest {
    private fun photo(orientation: Int): ByteArray {
        // 300×200, the left half red: turned a quarter clockwise it is 200×300, red on top.
        val bitmap = Bitmap.createBitmap(300, 200, Bitmap.Config.ARGB_8888)
        for (x in 0 until 300) for (y in 0 until 200) bitmap.setPixel(x, y, if (x < 150) Color.RED else Color.BLUE)
        val file = File(InstrumentationRegistry.getInstrumentation().targetContext.cacheDir, "turned.jpg")
        file.outputStream().use { bitmap.compress(Bitmap.CompressFormat.JPEG, 95, it) }
        ExifInterface(file.path).apply {
            setAttribute(ExifInterface.TAG_ORIENTATION, orientation.toString())
            saveAttributes()
        }
        return file.readBytes()
    }

    @Test
    fun a_photo_marked_as_turned_is_turned() {
        val sent = image("turned.jpg", "image/jpeg", photo(ExifInterface.ORIENTATION_ROTATE_90))!!.image!!
        val bytes = Base64.decode(sent.data, Base64.DEFAULT)
        val decoded = BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
        assertEquals(200, decoded.width)
        assertEquals(300, decoded.height)
        val top = decoded.getPixel(100, 20)
        assertTrue("the top is ${Integer.toHexString(top)}", Color.red(top) > 200 && Color.blue(top) < 60)
    }

    @Test
    fun a_photo_the_right_way_up_goes_as_it_is() {
        val bytes = photo(ExifInterface.ORIENTATION_NORMAL)
        val sent = image("upright.jpg", "image/jpeg", bytes)!!.image!!
        assertEquals(Base64.encodeToString(bytes, Base64.NO_WRAP), sent.data)
    }
}
