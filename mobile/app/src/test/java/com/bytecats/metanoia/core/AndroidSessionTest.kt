package com.bytecats.metanoia.core

import android.content.Context
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [28, 31, 35])
class AndroidSessionTest {
    @Test fun persistedTabsRemainSeparateFromStudyData() {
        val context = RuntimeEnvironment.getApplication()
        val reader = context.getSharedPreferences("reading_sessions", Context.MODE_PRIVATE)
        val study = context.getSharedPreferences("greek_school", Context.MODE_PRIVATE)
        val first = Passage(Witnesses.GREEK_BIBLE, "John", 1, 3)
        val second = first.copy(version = Witnesses.ENGLISH_BIBLE, verse = 7)
        val expected = ReadingTabs(listOf(first, second), 1)
        reader.edit().putString("tabs", expected.encode()).apply()
        study.edit().putStringSet("completed", setOf("first")).apply()
        val restored = ReadingTabs.restore(context.getSharedPreferences("reading_sessions", 0)
            .getString("tabs", null), first) { true }
        assertEquals(expected, restored)
        assertFalse(study.contains("tabs"))
        assertFalse(reader.contains("completed"))
        for (asset in listOf("greek_cards", "greek_passages", "greek_school", "greek_daily")) {
            context.assets.open("$asset.json").use { assertEquals('['.code, it.read()) }
        }
    }
}
