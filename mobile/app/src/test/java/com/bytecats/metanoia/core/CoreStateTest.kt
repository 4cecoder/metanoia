package com.bytecats.metanoia.core

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CoreStateTest {

    /** Written by `WRITE_FIXTURES=1 cargo test -p metanoia-jni`; the Rust test checks it is current. */
    private fun defaultSnapshot(): String =
        checkNotNull(javaClass.classLoader)
            .getResourceAsStream("core/state_default.json")
            .use { requireNotNull(it) { "missing core/state_default.json" }.bufferedReader().readText() }

    @Test
    fun defaultSnapshotParsesToKotlinDefaults() {
        // Equality here proves the Kotlin defaults match State::default() on the Rust side.
        assertEquals(CoreState(), CoreState.fromJson(defaultSnapshot()))
    }

    @Test
    fun defaultSnapshotHasGenesisAndIdleJobs() {
        val state = CoreState.fromJson(defaultSnapshot())
        assertEquals(Passage("NKJV", "Genesis", 1, null), state.passage)
        assertEquals(Job.Idle, state.chapter)
        assertEquals(Job.Idle, state.search)
        assertEquals(Tab.READER, state.activeTab)
        assertEquals(TtsStatus.IDLE, state.tts.status)
        assertEquals(GlassQuality.FLUID, state.settings.glassQuality)
    }

    @Test
    fun readyChapterAndFailedSearchParse() {
        val o = JSONObject(defaultSnapshot())
        o.put(
            "chapter",
            JSONObject().put(
                "ready",
                JSONArray()
                    .put(JSONObject().put("number", 1).put("text", "In the beginning"))
                    .put(JSONObject().put("number", 2).put("text", "The earth was without form")),
            ),
        )
        o.put("search", JSONObject().put("failed", "index unavailable"))
        o.put("passage", JSONObject(o.getJSONObject("passage").toString()).put("book", "John").put("chapter", 3).put("verse", JSONObject.NULL))
        val state = CoreState.fromJson(o.toString())

        assertEquals(
            Job.Ready(listOf(Verse(1, "In the beginning"), Verse(2, "The earth was without form"))),
            state.chapter,
        )
        assertEquals(Job.Failed("index unavailable"), state.search)
        assertEquals(Passage("NKJV", "John", 3, null), state.passage)
    }

    @Test
    fun annotationsUseNumericKeysFromJsonObjects() {
        val o = JSONObject(defaultSnapshot())
        o.put(
            "annotations",
            JSONObject()
                .put("highlights", JSONObject().put("16", "#22d3ee"))
                .put("bookmarks", JSONObject().put("16", 7))
                .put(
                    "notes",
                    JSONObject().put(
                        "16",
                        JSONArray().put(
                            JSONObject()
                                .put("id", 9)
                                .put("book", "John")
                                .put("chapter", 3)
                                .put("verse", 16)
                                .put("content", "For God so loved")
                                .put("created_at", "2026-11-26T10:00:00Z"),
                        ),
                    ),
                ),
        )
        val annotations = CoreState.fromJson(o.toString()).annotations

        assertEquals(mapOf(16 to "#22d3ee"), annotations.highlights)
        assertEquals(mapOf(16 to 7L), annotations.bookmarks)
        assertEquals(NoteSummary(9, "John", 3, 16, "For God so loved", "2026-11-26T10:00:00Z"), annotations.notes[16]?.single())
    }

    @Test
    fun selectionAndSettingsOverrides() {
        val o = JSONObject(defaultSnapshot())
        o.put("selection", JSONArray().put(3).put(16))
        o.put("settings", JSONObject(o.getJSONObject("settings").toString()).put("ui_scale", 1.25).put("glass_quality", "static"))
        val state = CoreState.fromJson(o.toString())

        assertEquals(setOf(3, 16), state.selection)
        assertEquals(1.25f, state.settings.uiScale, 0.0001f)
        assertEquals(GlassQuality.STATIC, state.settings.glassQuality)
    }

    @Test
    fun libraryStatsAndStudyParse() {
        val o = JSONObject(defaultSnapshot())
        o.put(
            "library",
            JSONObject().put("ready", JSONObject()
                .put("bookmarks", JSONArray().put(JSONObject().put("id", 1).put("book", "John").put("chapter", 3).put("verse", 16).put("note", JSONObject.NULL).put("created_at", "t")))
                .put("highlights", JSONArray()),
            ),
        )
        o.put(
            "stats",
            JSONObject().put("ready", JSONObject()
                .put("total_reads", 5).put("chapters_read", 3).put("books_read", 1)
                .put("current_streak_days", 2).put("longest_streak_days", 4)
                .put("reads_last_7_days", 5).put("reads_last_30_days", 5)
                .put("most_read_books", JSONArray().put(JSONObject().put("book", "John").put("count", 5)))
                .put("hot_chapters", JSONArray().put(JSONObject().put("book", "John").put("chapter", 3).put("count", 4)))
                .put("first_read_ms", JSONObject.NULL)),
        )
        val state = CoreState.fromJson(o.toString())

        val library = (state.library as Job.Ready).value
        assertNull(library.bookmarks.single().note)
        assertTrue(library.highlights.isEmpty())
        val stats = (state.stats as Job.Ready).value
        assertEquals(5L, stats.totalReads)
        assertEquals(BookCount("John", 5L), stats.mostReadBooks.single())
        assertEquals(ChapterCount("John", 3, 4L), stats.hotChapters.single())
        assertNull(stats.firstReadMs)
    }
}
