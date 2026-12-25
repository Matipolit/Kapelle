package org.kapelle.android

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.kapelle.android.ui.Look
import org.kapelle.android.ui.Viewport

class ZoomTest {
    /** A 2000×1000 picture on a 1000×2000 page: half its size when fitted, 1000×500. */
    private val wide = Viewport(page = Size(1000f, 2000f), picture = Size(2000f, 1000f))

    /** The point of the fitted picture under `at` (both from the page's middle). */
    private fun under(look: Look, at: Offset) = (at - look.offset) / look.zoom

    private fun assertNear(expected: Offset, actual: Offset) =
        assertTrue("$actual isn't $expected", (expected - actual).getDistance() < 0.01f)

    @Test
    fun what_is_under_the_fingers_stays_under_them() {
        val at = Offset(200f, 50f)
        val once = wide.moved(Look(), at, Offset.Zero, 5f)
        assertEquals(5f, once.zoom, 0f)
        assertNear(under(Look(), at), under(once, at))
        val twice = wide.moved(once, Offset(-100f, 50f), Offset.Zero, 1.5f)
        assertNear(under(once, Offset(-100f, 50f)), under(twice, Offset(-100f, 50f)))
    }

    @Test
    fun a_picture_moves_with_the_fingers_up_to_its_edges() {
        // 5000×2500 on 1000×2000: 2000 to each side, 250 up and down.
        val zoomed = Look(5f)
        assertNear(Offset(300f, -200f), wide.moved(zoomed, Offset.Zero, Offset(300f, -200f), 1f).offset)
        assertNear(Offset(2000f, -250f), wide.moved(zoomed, Offset.Zero, Offset(9000f, -9000f), 1f).offset)
    }

    @Test
    fun a_side_that_fits_the_page_stays_in_its_middle() {
        // 2000×1000 on 1000×2000: only sideways.
        assertNear(Offset(500f, 0f), wide.moved(Look(2f), Offset.Zero, Offset(700f, 700f), 1f).offset)
    }

    @Test
    fun it_goes_no_smaller_than_fitted_and_no_larger_than_its_most() {
        assertEquals(Look(), wide.moved(Look(3f, Offset(400f, 0f)), Offset.Zero, Offset.Zero, 0.01f))
        // Eight of the screen's pixels to one of the picture's.
        assertEquals(16f, wide.moved(Look(), Offset.Zero, Offset.Zero, 1000f).zoom, 0f)
        // A small picture, already enlarged to fit, still zooms.
        val icon = Viewport(Size(1000f, 2000f), Size(16f, 16f))
        assertEquals(4f, icon.moved(Look(), Offset.Zero, Offset.Zero, 1000f).zoom, 0f)
    }

    @Test
    fun a_double_tap_zooms_where_it_was_and_back() {
        val at = Offset(100f, 0f)
        val zoomed = wide.toggled(Look(), at)
        assertEquals(2.5f, zoomed.zoom, 0f)
        assertNear(under(Look(), at), under(zoomed, at))
        assertEquals(Look(), wide.toggled(zoomed, at))
        // A picture with more detail than that goes to its own size.
        assertEquals(8f, Viewport(Size(1000f, 1000f), Size(8000f, 8000f)).toggled(Look(), Offset.Zero).zoom, 0f)
    }

    @Test
    fun nothing_happens_before_the_page_is_laid_out() {
        val unknown = Viewport(Size.Zero, Size(2000f, 1000f))
        assertEquals(Look(), unknown.moved(Look(), Offset.Zero, Offset(5f, 5f), 2f))
        assertEquals(Look(), unknown.toggled(Look(), Offset.Zero))
    }
}
