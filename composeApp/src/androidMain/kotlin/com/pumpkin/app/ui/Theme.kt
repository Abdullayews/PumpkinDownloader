package com.pumpkin.app.ui

import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalContext

/**
 * Theme system: Material You dynamic color (Android 12+) or a selectable
 * fixed accent; light / dark / AMOLED-black / system variants; live switch
 * with no app restart required.
 */
enum class ThemeMode { SYSTEM, LIGHT, DARK, AMOLED }

/** Fixed accent palette: every swatch pairs with its dark-theme tone. */
enum class Accent(
    val light: Color,
    val dark: Color,
    val label: String,
) {
    PUMPKIN(Color(0xFFB25E00), Color(0xFFFFB366), "Pumpkin"),
    CORAL(Color(0xFFC0463C), Color(0xFFFFB4A4), "Coral"),
    OCEAN(Color(0xFF0058B0), Color(0xFF9FC5F8), "Ocean"),
    FOREST(Color(0xFF2E6B34), Color(0xFF9CD67A), "Forest"),
    LAVENDER(Color(0xFF6D4FA1), Color(0xFFCFBCFF), "Lavender"),
    SUNSET(Color(0xFF8E4E00), Color(0xFFFFB864), "Sunset"),
    ROSE(Color(0xFF9C4059), Color(0xFFFFB1C2), "Rose"),
    SLATE(Color(0xFF56606E), Color(0xFFBFC7D5), "Slate"),
}

/** Settings keys honored by [PumpkinTheme]. */
object ThemePrefs {
    const val MODE = "themeMode"       // system|light|dark|amoled
    const val ACCENT = "themeAccent"   // Accent name or "dynamic"
    const val DYNAMIC = "themeDynamic" // Material You toggle

    fun accentOf(name: String?): Accent = Accent.entries.firstOrNull { it.name.equals(name, true) } ?: Accent.PUMPKIN
}

/** Readable on-color for a container, based on its luminance. */
private fun Color.readableOn(): Color = if (luminance() > 0.55f) Color(0xFF1A1000) else Color.White

private fun schemeFor(
    mode: ThemeMode,
    accent: Accent,
    useDynamic: Boolean,
    dark: Boolean,
    ctx: android.content.Context,
): ColorScheme {
    // Material You wallpaper palette (Android 12+); falls back to the accent.
    if (useDynamic && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
        return if (dark) dynamicDarkColorScheme(ctx) else dynamicLightColorScheme(ctx)
    }
    val primary = if (dark) accent.dark else accent.light
    val onPrimary = primary.readableOn()
    return if (dark) {
        darkColorScheme(
            primary = primary,
            onPrimary = onPrimary,
            primaryContainer = primary.copy(alpha = 0.28f),
            onPrimaryContainer = Color.White,
            secondary = primary.copy(alpha = 0.7f),
            surface = if (mode == ThemeMode.AMOLED) Color.Black else Color(0xFF131313),
            onSurface = Color(0xFFEDEDED),
            background = if (mode == ThemeMode.AMOLED) Color.Black else Color(0xFF0E0E0E),
            onBackground = Color(0xFFEDEDED),
            surfaceVariant = if (mode == ThemeMode.AMOLED) Color(0xFF161616) else Color(0xFF1C1C1C),
            onSurfaceVariant = Color(0xFFCACACA),
            outline = Color(0xFF595959),
        )
    } else {
        lightColorScheme(
            primary = primary,
            onPrimary = onPrimary,
            primaryContainer = primary.copy(alpha = 0.16f),
            onPrimaryContainer = Color(0xFF231205),
            secondary = primary.copy(alpha = 0.8f),
            surface = Color(0xFFFDFDFD),
            onSurface = Color(0xFF1B1B1B),
            background = Color(0xFFF7F7F7),
            onBackground = Color(0xFF1B1B1B),
            surfaceVariant = Color(0xFFEDEDED),
            onSurfaceVariant = Color(0xFF454545),
            outline = Color(0xFF757575),
        )
    }
}

/**
 * Root theme: resolves system dark/light, applies AMOLED (pure black) when
 * asked, and derives the whole palette from the chosen accent or the
 * wallpaper (Material You). Changes apply instantly - no restart.
 */
@Composable
fun PumpkinTheme(
    modeName: String,
    accentName: String,
    useDynamic: Boolean,
    content: @Composable () -> Unit,
) {
    val mode = when (modeName.lowercase()) {
        "light" -> ThemeMode.LIGHT
        "dark" -> ThemeMode.DARK
        "amoled" -> ThemeMode.AMOLED
        else -> ThemeMode.SYSTEM
    }
    val accent = ThemePrefs.accentOf(accentName)
    val systemDark = isSystemInDarkTheme()
    val dark = when (mode) {
        ThemeMode.SYSTEM -> systemDark
        ThemeMode.LIGHT -> false
        ThemeMode.DARK, ThemeMode.AMOLED -> true
    }
    val ctx = LocalContext.current
    val scheme = remember(mode, accentName, useDynamic, dark) {
        schemeFor(mode, accent, useDynamic, dark, ctx)
    }
    MaterialTheme(colorScheme = scheme, content = content)
}
