package com.bytecats.metanoia.reader

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class GreekLessonTest {
    private val entry = """
        {
            "id":"word", "title":"Nouns", "reference":"John 1:1", "corpus":"GNT",
            "passage":"Ἐν ἀρχῇ ἦν ὁ λόγος", "word":"λόγος", "translation":"In the beginning was the Word",
            "meaning":"word", "term":"Nominative", "explanation":"The noun is the subject.",
            "question":"What is the subject?", "correct":"λόγος", "distractor":"ἀρχῇ",
            "feedback":"The article ὁ marks the subject here."
        }
    """.trimIndent()

    @Test
    fun preservesGreekAndSupportsBothAnswerOrders() {
        val lesson = GreekLesson.parse("[$entry]").single()
        assertEquals("λόγος", lesson.word)
        assertEquals(listOf("λόγος", "ἀρχῇ"), lesson.options(true))
        assertEquals(listOf("ἀρχῇ", "λόγος"), lesson.options(false))
    }

    @Test
    fun rejectsAmbiguousProgressAndPracticeItems() {
        assertTrue(runCatching { GreekLesson.parse("[$entry,$entry]") }.isFailure)
        val duplicate = entry.replace("ἀρχῇ", "λόγος")
        assertTrue(runCatching { GreekLesson.parse("[$duplicate]") }.isFailure)
        assertTrue(runCatching { GreekLesson.parse("[]") }.isFailure)
    }

    @Test
    fun stepBackSupportsRetryAndReview() {
        assertEquals(LessonStep.PRACTICE, LessonStep.FEEDBACK.previous())
        assertEquals(LessonStep.EXPLANATION, LessonStep.PRACTICE.previous())
        assertEquals(LessonStep.WORD, LessonStep.EXPLANATION.previous())
        assertEquals(null, LessonStep.WORD.previous())
    }

    @Test
    fun bundledCourseIsCompleteAndMatchesSharedSource() {
        val bundled = File("build/generated/greekSchool/greek_school.json").readText()
        assertEquals(File("../../data/greek_school.json").readText(), bundled)
        val lessons = GreekLesson.parse(bundled)
        assertEquals(greekUnits.size * LESSONS_PER_UNIT, lessons.size)
        assertEquals("subject", lessons[8].id)
        assertEquals("purpose", lessons[23].id)
    }
}
