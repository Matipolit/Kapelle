package org.kapelle.android.ui

import androidx.compose.foundation.Image
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.geometry.center
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.unit.toSize

/** A picture zooms to this many of the screen's pixels to one of its own… */
private const val MOST_PIXEL = 8f

/** …and at least to this many times its fitted size, however small it is. */
private const val LEAST_MOST_ZOOM = 4f

/** A double tap zooms to the picture's own size, and at least this many times its fitted one. */
private const val TAP_ZOOM = 2.5f

/** How a picture is looked at: `zoom` times its fitted size, its middle `offset` from the page's. */
data class Look(val zoom: Float = 1f, val offset: Offset = Offset.Zero) {
    val fitted get() = zoom <= 1f
}

/** A picture's page and the picture's own size, both in pixels. Points are from the page's middle. */
data class Viewport(val page: Size, val picture: Size) {
    private val known get() = !page.isEmpty() && !picture.isEmpty()

    /** The screen's pixels to one of the picture's, fitted. */
    private val fit get() = minOf(page.width / picture.width, page.height / picture.height)
    private val most get() = maxOf(LEAST_MOST_ZOOM, MOST_PIXEL / fit)

    /**
     * `look` after fingers around `at` moved by `pan` and spread by `factor`: what was under them
     * stays under them, as far as the picture's edges let it.
     */
    fun moved(look: Look, at: Offset, pan: Offset, factor: Float): Look {
        if (!known) return look
        val zoom = (look.zoom * factor).coerceIn(1f, most)
        val offset = at + pan - (at - look.offset) * (zoom / look.zoom)
        // Nothing past an edge shows; a side that fits the page is centred.
        val x = maxOf(0f, (picture.width * fit * zoom - page.width) / 2)
        val y = maxOf(0f, (picture.height * fit * zoom - page.height) / 2)
        return Look(zoom, Offset(offset.x.within(x), offset.y.within(y)))
    }

    /** `look` after a double tap at `at`: zoomed there, or fitted again. */
    fun toggled(look: Look, at: Offset): Look = when {
        !known -> look
        look.fitted -> moved(look, at, Offset.Zero, maxOf(TAP_ZOOM, 1 / fit))
        else -> Look()
    }
}

/** Between `-most` and `most`; 0 is never -0, which would be another [Look]. */
private fun Float.within(most: Float) = if (most == 0f) 0f else coerceIn(-most, most)

/** What the reader keeps of the picture it shows: how it is looked at, and on what page. */
class PictureState(private val picture: Size) {
    var look by mutableStateOf(Look())
        private set
    private var page by mutableStateOf(Size.Zero)
    private val viewport get() = Viewport(page, picture)

    /** The page's size, first or anew (the phone turned): the picture's edges stay outside it. */
    fun placed(size: Size) {
        page = size
        look = viewport.moved(look, Offset.Zero, Offset.Zero, 1f)
    }

    fun move(at: Offset, pan: Offset, factor: Float) {
        look = viewport.moved(look, at - page.center, pan, factor)
    }

    fun toggle(at: Offset = page.center) {
        look = viewport.toggled(look, at - page.center)
    }
}

/** A picture fitted to the page: zoomed with two fingers or a double tap, moved with one. */
@Composable
fun ZoomablePicture(bitmap: ImageBitmap, description: String, state: PictureState, modifier: Modifier = Modifier) {
    Image(
        bitmap,
        description,
        contentScale = ContentScale.Fit,
        modifier = modifier
            .fillMaxSize()
            .clipToBounds()
            .onSizeChanged { state.placed(it.toSize()) }
            .pointerInput(state) { detectTapGestures(onDoubleTap = { state.toggle(it) }) }
            .pointerInput(state) { detectTransformGestures { at, pan, factor, _ -> state.move(at, pan, factor) } }
            .graphicsLayer {
                scaleX = state.look.zoom
                scaleY = state.look.zoom
                translationX = state.look.offset.x
                translationY = state.look.offset.y
            },
    )
}
