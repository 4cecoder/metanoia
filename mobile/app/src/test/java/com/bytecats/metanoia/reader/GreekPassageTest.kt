package com.bytecats.metanoia.reader

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class GreekPassageTest {
    @Test
    fun dailyReportCountsUniqueItemsByTypeAndDay() {
        val today = StudyDay(200L, emptySet())
            .record(StudyKind.CARD, "G3056")
            .record(StudyKind.LESSON, "first")
            .record(StudyKind.UNIT, "john:1")
            .record(StudyKind.CARD, "G3056")
            .record(StudyKind.REVIEW, "john:1")
        assertEquals(4, today.entries.size)
        assertEquals(1, today.count(StudyKind.LESSON))
        assertEquals(1, today.count(StudyKind.CARD))
        assertEquals(1, today.count(StudyKind.UNIT))
        assertEquals(1, today.count(StudyKind.REVIEW))
        assertEquals(0, today.count(StudyKind.PASSAGE))
        assertEquals(0, StudyDay(201L, emptySet()).count(StudyKind.LESSON))
    }

    @Test
    fun passageReviewDoublesOnlyAfterDueAndPreservesTenMinuteRetry() {
        val first = Review(0, 0).checkAnswer(true, 0)
        assertEquals(Review(86_400_000L, 1), first)
        assertEquals(first, first.checkAnswer(true, 1000L))
        val second = first.checkAnswer(true, first.due)
        assertEquals(2, second.days)
        assertEquals(4, second.checkAnswer(true, second.due).days)
        val missed = second.checkAnswer(false, second.due)
        assertEquals(Review(second.due + 600_000L, 0), missed)
        assertEquals(missed, missed.checkAnswer(true, second.due + 3000L))
        assertEquals(1, missed.checkAnswer(true, missed.due).days)
    }

    @Test
    fun connectedGreekOmitsReferencesAndResumesAtFirstUnfinishedThought() {
        val unit = """{"reference":"John 1:1","greek":"ἐν ἀρχῇ","english":"In the beginning","idea":"Opening",
            "word":"ἀρχῇ","lemma":"ἀρχή","strong":"G746","parse":"Dative","clue":"origin",
            "question":"Which case?","correct":"Dative","distractor":"Accusative","feedback":"ἐν takes the dative."}"""
        val json = """[{"id":"john","title":"The Word","reference":"John 1:1","summary":"Opening","units":[$unit,$unit]}]"""
        val passage = GreekPassage.parse(json).single()
        assertEquals("ἐν ἀρχῇ ἐν ἀρχῇ", passage.connected)
        assertEquals(0, passage.resumeAt(emptySet()))
        assertEquals(1, passage.resumeAt(setOf("john:0")))
        assertEquals(0, passage.resumeAt(setOf("john:0", "john:1")))
        assertTrue(runCatching { GreekPassage.parse(json.replace("Accusative", "Dative")) }.isFailure)
    }

    @Test
    fun passagesAreBundledFromSharedSource() {
        val bundled = File("build/generated/greekSchool/greek_passages.json").readText()
        assertEquals(File("../../data/greek_passages.json").readText(), bundled)
        val units = GreekPassage.parse(bundled).flatMap { it.units }
        assertEquals(units.size, units.map { it.id }.toSet().size)
        assertTrue(units.isNotEmpty())
    }
}
