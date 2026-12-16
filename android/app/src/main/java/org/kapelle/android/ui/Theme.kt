package org.kapelle.android.ui

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext

@Composable
fun KapelleTheme(content: @Composable () -> Unit) {
    val dark = isSystemInDarkTheme()
    val context = LocalContext.current
    // minSdk 33: the wallpaper's colours are always there.
    val scheme = if (dark) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
    MaterialTheme(colorScheme = scheme, content = content)
}

/** The hues of Kapelle's eight project colours (LetterTile.qml). */
private val HUES = listOf(0f, 25f, 48f, 110f, 172f, 212f, 272f, 328f)

/** How many project colours there are (`model::PROJECT_COLORS`). */
val PROJECT_COLORS = HUES.size

/** A project's tile colour, as the desktop draws it; grey for none. */
@Composable
@ReadOnlyComposable
fun projectColor(index: Int?): Color {
    val dark = isSystemInDarkTheme()
    if (index == null || index !in HUES.indices) return MaterialTheme.colorScheme.outline
    return Color.hsl(HUES[index], if (dark) 0.62f else 0.55f, if (dark) 0.62f else 0.42f)
}

/** The amber of "waiting for you". */
@Composable
@ReadOnlyComposable
fun waitingColor(): Color = if (isSystemInDarkTheme()) Color(0xFFFFC857) else Color(0xFFB7791F)
