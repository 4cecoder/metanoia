package com.bytecats.metanoia.core

import org.junit.Assert.assertEquals
import org.junit.Test

class ReadingTabsTest {
    private val john = Passage(Witnesses.GREEK_BIBLE, "John", 3, 16)
    private val mark = Passage(Witnesses.ENGLISH_BIBLE, "Mark", 2, 4)
    private val other = john.copy(verse = 22)
    private fun restore(saved: String?) = ReadingTabs.restore(saved, john) { it.chapter in 1..21 }

    @Test fun restoresAllTabsAfterProcessDeathIncludingSameChapterAndWitness() {
        val tabs = restore(null).open(mark).open(other).select(1)
        val restored = restore(tabs.encode())
        assertEquals(listOf(john, mark, other), restored.entries)
        assertEquals(mark, restored.current)
        assertEquals(other, restored.select(2).current)
    }

    @Test fun closingBeforeActiveAndClosingSelectedNeverDropsSurvivors() {
        val tabs = restore(null).open(mark).open(other).close(0)
        assertEquals(other, tabs.current)
        assertEquals(mark, tabs.close(1).current)
        assertEquals(listOf(mark), tabs.close(1).close(0).entries)
        assertEquals(other, tabs.select(0).close(0).current)
    }

    @Test fun staleScrollCannotOverwriteNewTabEvenWithinSameChapter() {
        val tabs = restore(null).open(other)
        assertEquals(tabs, tabs.scrolled(0, john.copy(verse = 10)))
        assertEquals(tabs, tabs.scrolled(1, mark))
        assertEquals(11, tabs.scrolled(1, other.copy(verse = 11)).current.verse)
    }

    @Test fun returningFromLibraryUsesScrolledVerseUntilExplicitNavigation() {
        val tabs = restore(null).scrolled(0, other)
        assertEquals(other, tabs.reconcile(john, john, false).current)
        assertEquals(john, tabs.reconcile(john, john, true).current)
        assertEquals(mark, tabs.reconcile(john, mark, false).current)
    }

    @Test fun corruptDataAndUnavailableBooksDoNotEraseValidTabs() {
        assertEquals(john, restore("broken").current)
        val tabs = restore(null).open(mark.copy(chapter = 88)).open(other)
        assertEquals(listOf(john,other), restore(tabs.encode()).entries)
        assertEquals(other, restore(tabs.encode()).current)
    }
}
