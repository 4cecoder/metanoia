package com.bytecats.metanoia.reader

import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.SideEffect
import androidx.core.view.WindowCompat
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import com.bytecats.metanoia.R

/** Verse text face shared with desktop: Literata (Latin, polytonic Greek). */
val ScriptureFamily = FontFamily(
    Font(R.font.literata),
    Font(R.font.literata_italic, style = FontStyle.Italic),
)

/** Highlight names stored by the core, in picker order (same palette as desktop tokens). */
val HighlightColors: List<Pair<String, Color>> = listOf(
    "gold" to Color(0xFFE0AF68),
    "teal" to Color(0xFF4FD6BE),
    "blue" to Color(0xFF82AAFF),
    "rose" to Color(0xFFFF9E9E),
    "sage" to Color(0xFFA9DC76),
)

/** Colour for a stored highlight: a palette name or `#RRGGBB`. */
fun highlightColor(stored: String?): Color? {
    if (stored == null) return null
    HighlightColors.firstOrNull { it.first == stored }?.let { return it.second }
    return runCatching { Color(android.graphics.Color.parseColor(stored)) }.getOrNull()
}

private val Night = darkColorScheme(
    primary = Color(0xFF7DCFFF),
    onPrimary = Color(0xFF0B0D1A),
    secondary = Color(0xFF4FD6BE),
    tertiary = Color(0xFFE0AF68),
    background = Color(0xFF0B0D1A),
    surface = Color(0xFF11131F),
    surfaceContainer = Color(0xFF161929),
    surfaceContainerHigh = Color(0xFF1D2237),
    surfaceContainerLow = Color(0xFF11131F),
    surfaceVariant = Color(0xFF1D2237),
    onSurface = Color(0xFFE4E8FF),
    onBackground = Color(0xFFE4E8FF),
    onSurfaceVariant = Color(0xFF7A83B0),
    secondaryContainer = Color(0xFF233150),
    onSecondaryContainer = Color(0xFFC8D3F5),
    outline = Color(0xFF3B4261),
    outlineVariant = Color(0xFF262B44),
    error = Color(0xFFFF757F),
)

private val Day = lightColorScheme(
    primary = Color(0xFF155E91),
    onPrimary = Color.White,
    secondary = Color(0xFF118C7E),
    tertiary = Color(0xFFA8741A),
    background = Color(0xFFF4F6FB),
    surface = Color(0xFFF4F6FB),
    surfaceContainer = Color(0xFFE9ECF5),
    surfaceContainerHigh = Color(0xFFFFFFFF),
    surfaceContainerLow = Color(0xFFF4F6FB),
    surfaceVariant = Color(0xFFE9ECF5),
    onSurface = Color(0xFF14182A),
    onBackground = Color(0xFF14182A),
    onSurfaceVariant = Color(0xFF5A6283),
    secondaryContainer = Color(0xFFD6E4F7),
    onSecondaryContainer = Color(0xFF142B48),
    outline = Color(0xFFB4BCD6),
    outlineVariant = Color(0xFFD8DDEB),
    error = Color(0xFFC53B49),
)

/** Night/Day palette from the core's `theme_mode` (`system`, `dark`, `light`). */
@Composable
fun ReaderTheme(themeMode: String, content: @Composable () -> Unit) {
    val dark = when (themeMode) {
        "dark", "night" -> true
        "light", "day" -> false
        else -> isSystemInDarkTheme()
    }
    // Edge-to-edge normally picks icons from Android's night mode. The reader
    // can override that setting, including after its saved preferences load.
    val window = LocalActivity.current?.window
    if (window != null) {
        SideEffect {
            val bars = WindowCompat.getInsetsController(window, window.decorView)
            bars.isAppearanceLightStatusBars = !dark
            bars.isAppearanceLightNavigationBars = !dark
        }
    }
    MaterialTheme(colorScheme = if (dark) Night else Day, content = content)
}
