package com.bytecats.metanoia.reader

import androidx.activity.ComponentActivity
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.core.view.WindowCompat
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [28, 31, 35])
class ReaderContrastTest {
    @get:Rule val ui = createAndroidComposeRule<ComponentActivity>()

    @Test fun systemIconsFollowReaderWhileChangingThemes() {
        val mode = mutableStateOf("dark")
        ui.setContent { ReaderTheme(mode.value) {} }
        for (theme in listOf("dark", "light", "night", "day", "dark")) {
            ui.runOnIdle { mode.value = theme }
            ui.runOnIdle {
                val window = ui.activity.window
                val bars = WindowCompat.getInsetsController(window, window.decorView)
                val light = theme == "day" || theme == "light"
                assertEquals("Status icons on $theme", light, bars.isAppearanceLightStatusBars)
                assertEquals("Navigation icons on $theme", light, bars.isAppearanceLightNavigationBars)
            }
        }
    }

    @Test fun bannerTextAndActionsHaveStrongContrast() {
        val mode = mutableStateOf("light")
        var pairs = listOf<Pair<Color, Color>>()
        ui.setContent {
            ReaderTheme(mode.value) {
                val c = MaterialTheme.colorScheme
                pairs = listOf(c.onSecondaryContainer to c.secondaryContainer, c.onPrimary to c.primary,
                    c.onBackground to c.background, c.onSurface to c.surface)
            }
        }
        for (theme in listOf("light", "dark")) {
            ui.runOnIdle { mode.value = theme }
            ui.runOnIdle {
                assertEquals(4, pairs.size)
                for ((fg, bg) in pairs) {
                    val a = fg.luminance()
                    val b = bg.luminance()
                    val ratio = (maxOf(a, b) + .05) / (minOf(a, b) + .05)
                    assertTrue("$theme $fg on $bg contrast $ratio", ratio >= 4.5)
                }
            }
        }
    }
}
