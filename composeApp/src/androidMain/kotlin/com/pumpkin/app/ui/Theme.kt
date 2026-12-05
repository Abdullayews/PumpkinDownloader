package com.pumpkin.app.ui

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

/** Pumpkin brand color: a warm pumpkin orange. */
private val Pumpkin = Color(0xFFFF7A00)

private val Dark = darkColorScheme(
    primary = Pumpkin, onPrimary = Color(0xFF2B1600), secondary = Color(0xFFFFB366),
    background = Color(0xFF14100C), surface = Color(0xFF1E1812), surfaceVariant = Color(0xFF2B2219),
    onBackground = Color(0xFFF3EADF), onSurface = Color(0xFFF3EADF),
)

private val Light = lightColorScheme(
    primary = Color(0xFFD96500), onPrimary = Color.White, secondary = Color(0xFF8A4B00),
    background = Color(0xFFFFFAF4), surface = Color(0xFFFFFFFF), surfaceVariant = Color(0xFFFFEBD6),
)

/** Light / dark / system theme selection ("system" follows the OS). */
@Composable
fun PumpkinTheme(mode: String, content: @Composable () -> Unit) {
    val dark = when (mode) { "dark" -> true; "light" -> false; else -> isSystemInDarkTheme() }
    MaterialTheme(colorScheme = if (dark) Dark else Light, content = content)
}
