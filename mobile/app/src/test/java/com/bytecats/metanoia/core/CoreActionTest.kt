package com.bytecats.metanoia.core

import org.junit.Assert.assertEquals
import org.junit.Test

class CoreActionTest {

    private val john3 = Passage(version = Witnesses.GREEK_BIBLE, book = "John", chapter = 3, verse = null)

    @Test
    fun navigateCarriesPassageWithNullVerse() {
        assertEquals(
            """{"type":"navigate","passage":{"version":"greek-bible","book":"John","chapter":3,"verse":null}}""",
            CoreAction.navigate(john3),
        )
    }

    @Test
    fun navigateWithVerseKeepsIt() {
        assertEquals(
            """{"type":"navigate","passage":{"version":"greek-bible","book":"John","chapter":3,"verse":16}}""",
            CoreAction.navigate(john3.copy(verse = 16)),
        )
    }

    @Test
    fun chapterNavigationAndTtsHaveNoFields() {
        assertEquals("""{"type":"next_chapter"}""", CoreAction.nextChapter())
        assertEquals("""{"type":"prev_chapter"}""", CoreAction.prevChapter())
        assertEquals("""{"type":"prefetch_neighbours"}""", CoreAction.prefetchNeighbours())
        assertEquals("""{"type":"tts_play"}""", CoreAction.ttsPlay())
        assertEquals("""{"type":"tts_pause"}""", CoreAction.ttsPause())
        assertEquals("""{"type":"tts_stop"}""", CoreAction.ttsStop())
        assertEquals("""{"type":"clear_selection"}""", CoreAction.clearSelection())
    }

    @Test
    fun readerWindowAndVerseMoveActions() {
        assertEquals("""{"type":"extend_window","forward":true}""", CoreAction.extendWindow(true))
        assertEquals(
            """{"type":"focus_chapter","passage":{"version":"greek-bible","book":"John","chapter":3,"verse":null}}""",
            CoreAction.focusChapter(john3),
        )
        assertEquals("""{"type":"move_verse","delta":1}""", CoreAction.moveVerse(1))
    }

    @Test
    fun selectVerseUsesNumberField() {
        assertEquals("""{"type":"select_verse","number":16}""", CoreAction.selectVerse(16))
    }

    @Test
    fun highlightNullRemovesColour() {
        assertEquals("""{"type":"highlight_verse","color":null}""", CoreAction.highlightVerse(null))
        assertEquals("""{"type":"highlight_verse","color":"#22d3ee"}""", CoreAction.highlightVerse("#22d3ee"))
    }

    @Test
    fun updateSettingsEncodesOnlyGivenKeys() {
        assertEquals(
            """{"type":"update_settings","patch":{"ui_scale":1.25,"reduce_motion":true,"theme_mode":"dark"}}""",
            CoreAction.updateSettings("ui_scale" to 1.25f, "reduce_motion" to true, "theme_mode" to "dark"),
        )
    }

    @Test
    fun updateSettingsNullIsJsonNull() {
        assertEquals(
            """{"type":"update_settings","patch":{"dismissed_update_sha":null}}""",
            CoreAction.updateSettings("dismissed_update_sha" to null),
        )
    }

    @Test
    fun togglePanelAndSwitchTabUseWireNames() {
        assertEquals("""{"type":"toggle_panel","panel":"cross_refs"}""", CoreAction.togglePanel(Panel.CROSS_REFS))
        assertEquals("""{"type":"switch_tab","tab":"notes"}""", CoreAction.switchTab(Tab.NOTES))
    }

    @Test
    fun openVerseCarriesPassageAndVerse() {
        assertEquals(
            """{"type":"open_verse","passage":{"version":"greek-bible","book":"John","chapter":3,"verse":null},"verse":16}""",
            CoreAction.openVerse(john3, 16),
        )
    }

    @Test
    fun saveNoteEscapesQuotesNewlinesAndBackslashes() {
        val text = "say \"hi\"\n\\"
        assertEquals(
            """{"type":"save_note","text":"say \"hi\"\n\\"}""",
            CoreAction.saveNote(text),
        )
    }

    @Test
    fun controlCharactersBecomeUnicodeEscapes() {
        assertEquals("\"\\u0001\\t\"", jsonString("\u0001\t"))
    }

    @Test
    fun idsAndTimestampsAreNumbers() {
        assertEquals("""{"type":"delete_note","id":42}""", CoreAction.deleteNote(42L))
        assertEquals("""{"type":"tick","now_ms":1700000000000}""", CoreAction.tick(1_700_000_000_000L))
        assertEquals("""{"type":"select_word","index":3}""", CoreAction.selectWord(3))
        assertEquals("""{"type":"open_search_hit","index":0}""", CoreAction.openSearchHit(0))
    }

    @Test
    fun simpleSearchActions() {
        assertEquals("""{"type":"set_search_query","query":"grace"}""", CoreAction.setSearchQuery("grace"))
        assertEquals("""{"type":"submit_search"}""", CoreAction.submitSearch())
        assertEquals("""{"type":"open_search"}""", CoreAction.openSearch())
        assertEquals("""{"type":"close_search"}""", CoreAction.closeSearch())
        assertEquals("""{"type":"clear_search"}""", CoreAction.clearSearch())
    }
}
