package com.bytecats.metanoia.reader

import android.content.Context
import androidx.compose.runtime.collectAsState
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createComposeRule
import com.bytecats.metanoia.core.*
import org.junit.Assert.assertEquals
import org.junit.Assume.assumeNotNull
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.rules.TemporaryFolder
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ReadingTabUiTest {
    @get:Rule val compose = createComposeRule()
    @get:Rule val profile = TemporaryFolder()

    @Test fun plusOpensSeparatePassagesAndRestoresSelection() {
        val content = System.getProperty("metanoia.fixture")
        assumeNotNull(content)
        val books = listOf(BookEntry("John", "John", "NT", 21), BookEntry("Mark", "Mark", "NT", 16))
        val titles = books.associate { it.id to it.title }
        val first = Passage(Witnesses.GREEK_BIBLE, "John", 1, 3)
        val second = first.copy(book = "Mark", chapter = 2, verse = null)
        val prefs = RuntimeEnvironment.getApplication().getSharedPreferences("reading_sessions", Context.MODE_PRIVATE)
        prefs.edit().putString("tabs", ReadingTabs(listOf(first), 0).encode()).commit()
        fun open(): CoreViewModel {
            val handle = NativeCore.open(checkNotNull(content), profile.root.resolve("user.db").path,
                profile.root.resolve("settings.json").path)
            return readingSession(RuntimeEnvironment.getApplication(), handle,
                CoreState.fromJson(handle.snapshotJson()), books)
        }
        fun pick(button: String, book: String, chapter: Int) {
            compose.onNodeWithContentDescription(button).performClick()
            compose.onNodeWithText(book).performClick()
            compose.onNodeWithText(chapter.toString()).performClick()
            compose.waitForIdle()
        }
        val saved = open().use { core ->
            compose.setContent { ReadScreen(core, core.state.collectAsState().value, books, titles) }
            compose.waitUntil(10000) { core.state.value.passage == first }
            val oldTab = core.tabs.value
            pick("New reading session", "Mark", 2)
            compose.waitUntil(10000) { core.state.value.passage.book == "Mark" }
            assertEquals(ReadingTabs(listOf(first, second), 1), core.tabs.value)
            // A delayed chapter update must not hijack the newly selected tab.
            core.focusVisibleChapter(oldTab, first.copy(chapter = 2))
            core.closeSelectedTab(oldTab)
            pick("New reading session", "John", 4)
            compose.waitUntil(10000) { core.state.value.passage.chapter == 4 }
            assertEquals(listOf(first, second, first.copy(chapter = 4, verse = null)), core.tabs.value.entries)
            compose.onNodeWithContentDescription("Close John 4").performClick()
            compose.waitUntil(10000) { core.state.value.passage == second }
            assertEquals(ReadingTabs(listOf(first, second), 1), core.tabs.value)
            compose.onNodeWithText("John 1:3 · Greek").performScrollTo().performClick()
            compose.waitForIdle()
            compose.waitUntil(10000) { core.state.value.passage == first }
            pick("Choose book and chapter", "John", 3)
            compose.waitUntil(10000) { core.state.value.passage.chapter == 3 }
            ReadingTabs(listOf(first.copy(chapter = 3, verse = null), second), 0).also {
                assertEquals(it, core.tabs.value)
            }
        }
        open().use { reopened ->
            assertEquals(saved, reopened.tabs.value)
            compose.waitUntil(10000) { reopened.state.value.passage == saved.current }
            reopened.selectTab(1)
            compose.waitUntil(10000) { reopened.state.value.passage == second }
        }
    }
}
