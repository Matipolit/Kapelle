package org.kapelle.wear

import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.wear.compose.material3.ColorScheme
import androidx.wear.compose.material3.MaterialTheme
import androidx.wear.compose.material3.dynamicColorScheme

/** Semantic OLED colours for Kapelle on Wear OS (Swiss Signal default or watch dynamic colours). */
@Immutable
data class WearColors(
    val background: Color,
    val surface: Color,
    val hairline: Color,
    val borderStrong: Color,
    val signal: Color,
    val onSignal: Color,
    val signalContainer: Color,
    val signalBorder: Color,
    val online: Color,
    val error: Color,
    val textPrimary: Color,
    val textSecondary: Color,
    val textFaint: Color,
)

private val SwissWearColors = WearColors(
    background = Color(0xFF000000),
    surface = Color(0xFF151518),
    hairline = Color(0xFF222228),
    borderStrong = Color(0xFF303038),
    signal = Color(0xFFEC5230),
    onSignal = Color(0xFFFFFFFF),
    signalContainer = Color(0xFF2A1410),
    signalBorder = Color(0xFF5C261C),
    online = Color(0xFF3BB273),
    error = Color(0xFFEB5252),
    textPrimary = Color(0xFFF2F2F3),
    textSecondary = Color(0xFF8E8E96),
    textFaint = Color(0xFF606068),
)

private val SwissWearScheme = ColorScheme(
    primary = SwissWearColors.signal,
    onPrimary = SwissWearColors.onSignal,
    primaryContainer = SwissWearColors.signalContainer,
    onPrimaryContainer = Color(0xFFFFD8CE),
    secondary = SwissWearColors.textPrimary,
    onSecondary = Color(0xFF0D0D0E),
    secondaryContainer = SwissWearColors.surface,
    onSecondaryContainer = SwissWearColors.textPrimary,
    tertiary = SwissWearColors.online,
    onTertiary = Color(0xFF061E12),
    tertiaryContainer = Color(0xFF10261B),
    onTertiaryContainer = Color(0xFFC0F2D8),
    surfaceContainerLow = Color(0xFF101012),
    surfaceContainer = SwissWearColors.surface,
    surfaceContainerHigh = Color(0xFF1E1E24),
    onSurface = SwissWearColors.textPrimary,
    onSurfaceVariant = SwissWearColors.textSecondary,
    outline = SwissWearColors.borderStrong,
    outlineVariant = SwissWearColors.hairline,
    background = SwissWearColors.background,
    onBackground = SwissWearColors.textPrimary,
    error = SwissWearColors.error,
    onError = Color(0xFF300808),
    errorContainer = Color(0xFF2E1315),
    onErrorContainer = Color(0xFFFFD6D6),
)

private fun dynamicWearColors(scheme: ColorScheme): WearColors = WearColors(
    background = Color(0xFF000000),
    surface = scheme.surfaceContainer,
    hairline = scheme.outlineVariant,
    borderStrong = scheme.outline,
    signal = scheme.primary,
    onSignal = scheme.onPrimary,
    signalContainer = scheme.primaryContainer,
    signalBorder = scheme.primary.copy(alpha = 0.45f),
    online = Color(0xFF3BB273),
    error = scheme.error,
    textPrimary = scheme.onSurface,
    textSecondary = scheme.onSurfaceVariant,
    textFaint = scheme.onSurfaceVariant.copy(alpha = 0.65f),
)

private val LocalWearColors = staticCompositionLocalOf { SwissWearColors }

object WearPalette {
    val colors: WearColors
        @Composable
        @ReadOnlyComposable
        get() = LocalWearColors.current
}

@Composable
fun KapelleWearTheme(useSystemColors: Boolean = false, content: @Composable () -> Unit) {
    val context = LocalContext.current
    val dynamic = if (useSystemColors) dynamicColorScheme(context) else null
    val scheme = dynamic?.copy(background = Color(0xFF000000)) ?: SwissWearScheme
    val colors = dynamic?.let(::dynamicWearColors) ?: SwissWearColors
    CompositionLocalProvider(LocalWearColors provides colors) {
        MaterialTheme(colorScheme = scheme, content = content)
    }
}
