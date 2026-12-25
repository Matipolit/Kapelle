package org.kapelle.android.ui

import androidx.annotation.DrawableRes
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.kapelle.android.R

/** Canonical Swiss Signal corner radii, matching the desktop 4 / 6 / 8 scale. */
object SwissRadius {
    /** Small controls, buttons, pills, inputs, list rows, badges. */
    val Tight = 4.dp
    /** Hairline panels, cards, popups, code blocks, banners. */
    val Card = 6.dp
    /** Modal dialogs and prominent surfaces. */
    val Modal = 8.dp
}

/** Semantic colours for Kapelle's Swiss Signal palette (and dynamic Material You fallback). */
@Immutable
data class KapelleColors(
    val online: Color,
    val onlineContainer: Color,
    val waiting: Color,
    val waitingContainer: Color,
    val waitingBorder: Color,
    val working: Color,
    val workingContainer: Color,
    val added: Color,
    val addedBg: Color,
    val removed: Color,
    val removedBg: Color,
    val codeBg: Color,
    val codeHeaderBg: Color,
    val codeBorder: Color,
    val cardBorder: Color,
    val subtleSurface: Color,
    val dockSurface: Color,
)

/** Swiss Signal — Dark: 94% matte neutral monochrome + international vermilion signal (#EC5230). */
private val SwissDarkScheme = darkColorScheme(
    primary = Color(0xFFEC5230),
    onPrimary = Color(0xFFFFFFFF),
    primaryContainer = Color(0xFF2B1510),
    onPrimaryContainer = Color(0xFFFFD5CA),
    secondary = Color(0xFFD4D4DC),
    onSecondary = Color(0xFF111113),
    secondaryContainer = Color(0xFF212126),
    onSecondaryContainer = Color(0xFFE6E6EC),
    tertiary = Color(0xFFE5A538),
    onTertiary = Color(0xFF211604),
    tertiaryContainer = Color(0xFF221B0F),
    onTertiaryContainer = Color(0xFFFFE1A6),
    error = Color(0xFFEB5252),
    onError = Color(0xFF330808),
    errorContainer = Color(0xFF2F1416),
    onErrorContainer = Color(0xFFFFD4D4),
    background = Color(0xFF0D0D0E),
    onBackground = Color(0xFFF2F2F3),
    surface = Color(0xFF0D0D0E),
    onSurface = Color(0xFFF2F2F3),
    surfaceVariant = Color(0xFF1C1C20),
    onSurfaceVariant = Color(0xFF8E8E96),
    outline = Color(0xFF474750),
    outlineVariant = Color(0xFF28282E),
    surfaceContainerLowest = Color(0xFF09090A),
    surfaceContainerLow = Color(0xFF141417),
    surfaceContainer = Color(0xFF18181C),
    surfaceContainerHigh = Color(0xFF202025),
    surfaceContainerHighest = Color(0xFF28282E),
)

/** Swiss Signal — Light: Gallery white (#FAFAFA) + vermilion signal (#D94221). */
private val SwissLightScheme = lightColorScheme(
    primary = Color(0xFFD94221),
    onPrimary = Color(0xFFFFFFFF),
    primaryContainer = Color(0xFFFDEAE5),
    onPrimaryContainer = Color(0xFF471206),
    secondary = Color(0xFF36363D),
    onSecondary = Color(0xFFFFFFFF),
    secondaryContainer = Color(0xFFEEEEF2),
    onSecondaryContainer = Color(0xFF18181C),
    tertiary = Color(0xFFB3740D),
    onTertiary = Color(0xFFFFFFFF),
    tertiaryContainer = Color(0xFFFDF3E1),
    onTertiaryContainer = Color(0xFF3B2400),
    error = Color(0xFFC93232),
    onError = Color(0xFFFFFFFF),
    errorContainer = Color(0xFFFDEAEA),
    onErrorContainer = Color(0xFF4D0C0C),
    background = Color(0xFFFAFAFA),
    onBackground = Color(0xFF111113),
    surface = Color(0xFFFAFAFA),
    onSurface = Color(0xFF111113),
    surfaceVariant = Color(0xFFECECF0),
    onSurfaceVariant = Color(0xFF66666E),
    outline = Color(0xFF9A9AA4),
    outlineVariant = Color(0xFFE0E0E6),
    surfaceContainerLowest = Color(0xFFFFFFFF),
    surfaceContainerLow = Color(0xFFFFFFFF),
    surfaceContainer = Color(0xFFF3F3F6),
    surfaceContainerHigh = Color(0xFFEBEBF0),
    surfaceContainerHighest = Color(0xFFE2E2E8),
)

private val SwissDarkColors = KapelleColors(
    online = Color(0xFF3BB273),
    onlineContainer = Color(0xFF11281C),
    waiting = Color(0xFFE5A538),
    waitingContainer = Color(0xFF1A160E),
    waitingBorder = Color(0xFF523E1B),
    working = Color(0xFFEC5230),
    workingContainer = Color(0xFF2A1510),
    added = Color(0xFF3BB273),
    addedBg = Color(0xFF11291D),
    removed = Color(0xFFEB5252),
    removedBg = Color(0xFF2D1416),
    codeBg = Color(0xFF0A0A0B),
    codeHeaderBg = Color(0xFF141417),
    codeBorder = Color(0xFF26262C),
    cardBorder = Color(0xFF26262C),
    subtleSurface = Color(0xFF141417),
    dockSurface = Color(0xFF101012),
)

private val SwissLightColors = KapelleColors(
    online = Color(0xFF1E8750),
    onlineContainer = Color(0xFFE6F6EC),
    waiting = Color(0xFFB3740D),
    waitingContainer = Color(0xFFFDF5E6),
    waitingBorder = Color(0xFFECCF98),
    working = Color(0xFFD94221),
    workingContainer = Color(0xFFFDEAE5),
    added = Color(0xFF1E8750),
    addedBg = Color(0xFFE6F6EC),
    removed = Color(0xFFC93232),
    removedBg = Color(0xFFFDECEC),
    codeBg = Color(0xFFF2F2F5),
    codeHeaderBg = Color(0xFFE9E9EE),
    codeBorder = Color(0xFFDDDDE4),
    cardBorder = Color(0xFFE2E2E8),
    subtleSurface = Color(0xFFFFFFFF),
    dockSurface = Color(0xFFF5F5F7),
)

private fun dynamicKapelleColors(scheme: ColorScheme, dark: Boolean): KapelleColors = KapelleColors(
    online = if (dark) Color(0xFF3BB273) else Color(0xFF1E8750),
    onlineContainer = if (dark) Color(0xFF11281C) else Color(0xFFE6F6EC),
    waiting = if (dark) Color(0xFFE5A538) else Color(0xFFB3740D),
    waitingContainer = if (dark) Color(0xFF231C10) else Color(0xFFFDF5E6),
    waitingBorder = if (dark) Color(0xFF5A441D) else Color(0xFFECCF98),
    working = scheme.primary,
    workingContainer = scheme.primaryContainer,
    added = if (dark) Color(0xFF3BB273) else Color(0xFF1E8750),
    addedBg = if (dark) Color(0xFF11291D) else Color(0xFFE6F6EC),
    removed = scheme.error,
    removedBg = scheme.errorContainer.copy(alpha = 0.7f),
    codeBg = scheme.surfaceContainerLowest,
    codeHeaderBg = scheme.surfaceContainer,
    codeBorder = scheme.outlineVariant,
    cardBorder = scheme.outlineVariant,
    subtleSurface = scheme.surfaceContainerLow,
    dockSurface = scheme.surfaceContainerLow,
)

val LocalKapelleColors = staticCompositionLocalOf { SwissDarkColors }

/** Clean neo-grotesque sans-serif typography — zero serifs, high legibility for technical prose. */
private val KapelleTypography = Typography(
    headlineSmall = TextStyle(
        fontWeight = FontWeight.SemiBold,
        fontSize = 22.sp,
        lineHeight = 28.sp,
        letterSpacing = (-0.3).sp,
    ),
    titleLarge = TextStyle(
        fontWeight = FontWeight.SemiBold,
        fontSize = 19.sp,
        lineHeight = 25.sp,
        letterSpacing = (-0.25).sp,
    ),
    titleMedium = TextStyle(
        fontWeight = FontWeight.SemiBold,
        fontSize = 15.5.sp,
        lineHeight = 21.sp,
        letterSpacing = (-0.15).sp,
    ),
    titleSmall = TextStyle(
        fontWeight = FontWeight.SemiBold,
        fontSize = 14.sp,
        lineHeight = 20.sp,
        letterSpacing = 0.sp,
    ),
    bodyLarge = TextStyle(
        fontWeight = FontWeight.Normal,
        fontSize = 15.sp,
        lineHeight = 23.sp,
        letterSpacing = 0.sp,
    ),
    bodyMedium = TextStyle(
        fontWeight = FontWeight.Normal,
        fontSize = 14.sp,
        lineHeight = 20.sp,
        letterSpacing = 0.sp,
    ),
    bodySmall = TextStyle(
        fontWeight = FontWeight.Normal,
        fontSize = 12.5.sp,
        lineHeight = 18.sp,
        letterSpacing = 0.05.sp,
    ),
    labelLarge = TextStyle(
        fontWeight = FontWeight.SemiBold,
        fontSize = 13.sp,
        lineHeight = 18.sp,
        letterSpacing = 0.1.sp,
    ),
    labelMedium = TextStyle(
        fontWeight = FontWeight.Medium,
        fontSize = 12.sp,
        lineHeight = 16.sp,
        letterSpacing = 0.15.sp,
    ),
    labelSmall = TextStyle(
        fontWeight = FontWeight.Medium,
        fontSize = 11.sp,
        lineHeight = 14.sp,
        letterSpacing = 0.25.sp,
    ),
)

private val KapelleShapes = Shapes(
    extraSmall = RoundedCornerShape(SwissRadius.Tight),
    small = RoundedCornerShape(SwissRadius.Tight),
    medium = RoundedCornerShape(SwissRadius.Card),
    large = RoundedCornerShape(SwissRadius.Card),
    extraLarge = RoundedCornerShape(SwissRadius.Modal),
)

/**
 * Mechanical Swiss switch matching desktop's 4px track + 2px square-ish knob aesthetic,
 * scaled for comfortable mobile touch targets (42×24 dp).
 */
@Composable
fun SwissSwitch(
    checked: Boolean,
    onCheckedChange: ((Boolean) -> Unit)?,
    modifier: Modifier = Modifier,
) {
    val palette = KapellePalette.colors
    val trackColor by animateColorAsState(
        targetValue = if (checked) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.surfaceContainerHigh,
        animationSpec = tween(140),
        label = "switch-track",
    )
    val borderColor by animateColorAsState(
        targetValue = if (checked) MaterialTheme.colorScheme.primary else palette.cardBorder,
        animationSpec = tween(140),
        label = "switch-border",
    )
    val knobColor by animateColorAsState(
        targetValue = if (checked) MaterialTheme.colorScheme.onPrimary else MaterialTheme.colorScheme.onSurfaceVariant,
        animationSpec = tween(140),
        label = "switch-knob",
    )
    val knobOffset by animateDpAsState(
        targetValue = if (checked) 18.dp else 0.dp,
        animationSpec = tween(140),
        label = "switch-offset",
    )
    val trackShape = RoundedCornerShape(SwissRadius.Tight)
    val interactive = if (onCheckedChange != null) {
        modifier.toggleable(value = checked, role = Role.Switch, onValueChange = onCheckedChange)
    } else {
        modifier
    }
    Box(
        modifier = interactive
            .size(width = 42.dp, height = 24.dp)
            .clip(trackShape)
            .background(trackColor)
            .border(1.dp, borderColor, trackShape)
            .padding(3.dp),
        contentAlignment = Alignment.CenterStart,
    ) {
        Box(
            Modifier
                .offset(x = knobOffset)
                .size(18.dp)
                .clip(RoundedCornerShape(2.dp))
                .background(knobColor),
        )
    }
}

/** Architectural Swiss dropdown menu: 6 dp radius, 1 dp hairline border, crisp surface. */
@Composable
fun SwissDropdownMenu(
    expanded: Boolean,
    onDismissRequest: () -> Unit,
    modifier: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
) {
    DropdownMenu(
        expanded = expanded,
        onDismissRequest = onDismissRequest,
        modifier = modifier,
        shape = RoundedCornerShape(SwissRadius.Card),
        containerColor = MaterialTheme.colorScheme.surfaceContainer,
        border = BorderStroke(1.dp, KapellePalette.colors.cardBorder),
        shadowElevation = 6.dp,
        content = content,
    )
}

/** The colours of code, by what each stretch is: the desktop's (`zwin/chat.rs`'s `Palette`). */
data class CodeColors(val keyword: Color, val type: Color, val string: Color, val comment: Color, val number: Color)

@Composable
@ReadOnlyComposable
fun codeColors(): CodeColors {
    val comment = MaterialTheme.colorScheme.onSurfaceVariant
    return if (isSystemInDarkTheme()) CodeColors(Color(0xFFC2A7F4), Color(0xFF5FCBD0), Color(0xFF8ACA8B), comment, Color(0xFFEBA66D))
    else CodeColors(Color(0xFF724AAB), Color(0xFF007881), Color(0xFF107823), comment, Color(0xFF9E4700))
}

object KapellePalette {
    val colors: KapelleColors
        @Composable
        @ReadOnlyComposable
        get() = LocalKapelleColors.current
}

@Composable
fun KapelleTheme(useSystemColors: Boolean = false, content: @Composable () -> Unit) {
    val dark = isSystemInDarkTheme()
    val context = LocalContext.current
    val scheme = when {
        useSystemColors && dark -> dynamicDarkColorScheme(context)
        useSystemColors -> dynamicLightColorScheme(context)
        dark -> SwissDarkScheme
        else -> SwissLightScheme
    }
    val extras = when {
        useSystemColors -> dynamicKapelleColors(scheme, dark)
        dark -> SwissDarkColors
        else -> SwissLightColors
    }
    CompositionLocalProvider(LocalKapelleColors provides extras) {
        MaterialTheme(
            colorScheme = scheme,
            typography = KapelleTypography,
            shapes = KapelleShapes,
            content = content,
        )
    }
}

/** The hues of Kapelle's eight project colours (`zwin/parts.rs`'s). */
private val HUES = listOf(0f, 25f, 48f, 110f, 172f, 212f, 272f, 328f)

/** How many project colours there are (`model::PROJECT_COLORS`). */
val PROJECT_COLORS = HUES.size

/** A project's tile colour, as the desktop draws it; neutral graphite for none. */
@Composable
@ReadOnlyComposable
fun projectColor(index: Int?): Color {
    val dark = isSystemInDarkTheme()
    if (index == null || index !in HUES.indices) return if (dark) Color(0xFF3E3E46) else Color(0xFF6E6E78)
    return Color.hsl(HUES[index], if (dark) 0.58f else 0.54f, if (dark) 0.52f else 0.43f)
}

/** Subtle matte sheen for project letter tiles. */
@Composable
@ReadOnlyComposable
fun projectBrush(index: Int?): Brush {
    val dark = isSystemInDarkTheme()
    if (index == null || index !in HUES.indices) {
        return Brush.linearGradient(
            if (dark) listOf(Color(0xFF474750), Color(0xFF2E2E35))
            else listOf(Color(0xFF7A7A84), Color(0xFF595962)),
        )
    }
    val hue = HUES[index]
    val top = Color.hsl(hue, if (dark) 0.62f else 0.58f, if (dark) 0.56f else 0.48f)
    val bottom = Color.hsl((hue + 8f) % 360f, if (dark) 0.56f else 0.54f, if (dark) 0.42f else 0.36f)
    return Brush.linearGradient(listOf(top, bottom))
}

/** The amber of "waiting for you". */
@Composable
@ReadOnlyComposable
fun waitingColor(): Color = LocalKapelleColors.current.waiting

/** The brand icon drawable for a provider id or title, or null if unknown. */
@DrawableRes
fun providerIconRes(provider: String?): Int? {
    val id = provider?.lowercase() ?: return null
    return when {
        "claude" in id -> R.drawable.ic_provider_claude
        "codex" in id || "openai" in id -> R.drawable.ic_provider_codex
        "antigravity" in id || "gemini" in id -> R.drawable.ic_provider_antigravity
        else -> null
    }
}
