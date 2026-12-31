package com.bytecats.metanoia.reader

import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createComposeRule
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class UpdatePanelTest {
    @get:Rule val ui = createComposeRule()

    @Test fun progressIsAccessibleAndInstallOnlyAppearsWhenVerified() {
        val update = mutableStateOf(AppUpdate("v2", UpdatePhase.DOWNLOADING, 50, 200))
        val banner = mutableStateOf(true)
        val clicks = mutableListOf<String>()
        ui.setContent {
            ReaderTheme(if (banner.value) "light" else "dark") {
                UpdatePanel(update.value, banner.value, { clicks += "later" }, { clicks += "retry" }, { clicks += "install" })
            }
        }
        ui.onNodeWithText("25% · 50 B of 200 B").assertIsDisplayed()
        ui.onNode(hasProgressBarRangeInfo(ProgressBarRangeInfo(0.25f, 0f..1f))).assertIsDisplayed()
        ui.onNodeWithText("Install").assertDoesNotExist()
        ui.onNodeWithText("Later").performClick()
        ui.runOnIdle {
            banner.value = false
            update.value = update.value.copy(phase = UpdatePhase.FAILED)
        }
        ui.onNodeWithText("Later").assertDoesNotExist()
        ui.onNodeWithText("Retry").performClick()
        ui.runOnIdle { update.value = update.value.copy(phase = UpdatePhase.VERIFYING) }
        ui.onNodeWithText("Install").assertDoesNotExist()
        ui.runOnIdle { update.value = update.value.copy(phase = UpdatePhase.READY) }
        ui.onNodeWithText("Install").performClick()
        assertEquals(listOf("later", "retry", "install"), clicks)
    }
}
