package com.bytecats.metanoia.reader

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class GreekTransferTest {
    private val index = StudyIndex(setOf("first", "round"), setOf("G3056", "A1"), setOf("race:0", "race:1"))
    private val labels = Aliases.of(" Olive-42 ", "tablet")
    private val fixture = """{"format": "metanoia.greek.v1", "lessons": ["first"], "completedUnits": ["race:0"], "cards": {"G3056": {"due": 1800000000000, "days": 1}}, "units": {"race:0": {"due": 1800000000000, "days": 1}}, "history": {"20800": {"lessons": ["first"], "cards": ["G3056"], "units": ["race:0"]}}, "learner": "olive-42", "device": "phone"}"""
    private val empty = emptyMap<String, Any>()

    @Test
    fun crossClientRoundTripUnionsHistoryAndExcludesUnrelatedPreferences() {
        val imported = mergeProgress(empty, fixture, index, labels)
        assertEquals(setOf("first"), imported["completed"])
        assertEquals(setOf("race:0"), imported["units"])
        assertEquals(1800000000000L, imported["unitDue:race:0"])
        assertEquals(1, imported["days:G3056"])
        assertEquals(setOf("LESSON:first", "CARD:G3056", "UNIT:race:0"), imported["study:20800"])
        val withSettings = imported + mapOf("greek_practice" to true, "other" to "private")
        val exported = exportProgress(withSettings, labels)
        assertFalse(exported.contains("greek_practice"))
        assertFalse(exported.contains("private"))
        assertEquals(imported, mergeProgress(empty, exported, index, labels))
        val local = mapOf("completed" to setOf("round"), "units" to setOf("race:1"),
            "study:20800" to setOf("CARD:A1", "PASSAGE:race"))
        val merged = mergeProgress(local, fixture, index, labels)
        assertEquals(setOf("first", "round"), merged["completed"])
        assertEquals(setOf("race:0", "race:1"), merged["units"])
        assertEquals(setOf("LESSON:first", "CARD:G3056", "UNIT:race:0", "CARD:A1", "PASSAGE:race"),
            merged["study:20800"])
    }

    @Test
    fun mergeChoosesLatestAttemptThenGreaterIntervalRegardlessOfDirection() {
        val first = mergeProgress(empty, fixture, index, labels)
        val laterMiss = mapOf<String, Any>("days:G3056" to 0, "due:G3056" to 1799999999000L)
        val merged = first + mergeProgress(first, exportProgress(laterMiss, labels), index, labels)
        assertEquals(0, merged["days:G3056"])
        assertEquals(merged, laterMiss + mergeProgress(laterMiss, fixture, index, labels))
        val tied = mapOf<String, Any>("days:G3056" to 2, "due:G3056" to 1800086400000L)
        val winner = first + mergeProgress(first, exportProgress(tied, labels), index, labels)
        assertEquals(2, winner["days:G3056"])
        assertEquals(winner, tied + mergeProgress(tied, fixture, index, labels))
    }

    @Test
    fun previewRejectsUnlabelledWrongLearnerCorruptionAndRebinding() {
        val preview = previewProgress(fixture, index, labels)
        assertEquals("phone", preview.sender.device)
        assertEquals("olive-42", preview.sender.learner)
        assertTrue(preview.counts.contains("Cards · 1"))
        val invalid = listOf(
            fixture.replace("olive-42", "somebody"),
            fixture.replace("phone", "x"),
            fixture.replace("phone", "a b"),
            fixture.dropLast(1),
            JSONObject(fixture).apply { remove("learner") }.toString(),
            JSONObject(fixture).apply { remove("device") }.toString(),
        )
        invalid.forEach { assertTrue(runCatching { previewProgress(it, index, labels) }.isFailure) }
        val wrong = mapOf("learner" to "somebody")
        assertTrue(runCatching { exportProgress(wrong, labels) }.isFailure)
        assertTrue(runCatching { mergeProgress(wrong, preview.json, index, labels) }.isFailure)
        val latest = mapOf("completed" to setOf("round"))
        assertEquals(setOf("round", "first"), mergeProgress(latest, preview.json, index, labels)["completed"])
    }

    @Test
    fun invalidDataNeverMutatesExistingProgress() {
        val saved = mergeProgress(empty, fixture, index, labels)
        val invalid = listOf(
            fixture.replace("v1", "v2"),
            fixture.replace("G3056", "G99999"),
            fixture.replace("1800000000000", "1800000000001"),
            fixture.replace("\"days\": 1", "\"days\": 366"),
            fixture.replace("\"days\": 1", "\"days\": \"1\""),
            fixture.replace("20800", "yesterday"),
            fixture + " trailing garbage",
            JSONObject(fixture).apply { remove("history") }.toString(),
            " ".repeat(8 * 1024 * 1024) + fixture,
        )
        invalid.forEach { payload -> assertTrue(runCatching { mergeProgress(saved, payload, index, labels) }.isFailure) }
        assertEquals(mergeProgress(empty, fixture, index, labels), saved)
    }
}
