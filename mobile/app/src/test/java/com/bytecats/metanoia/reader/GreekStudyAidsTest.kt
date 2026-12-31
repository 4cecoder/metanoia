package com.bytecats.metanoia.reader

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class GreekStudyAidsTest {
    private val source = File("build/generated/greekSchool")

    @Test
    fun allPassagesHaveAnIllustrationAndEveryLetterHasAnExampleFromThem() {
        val passages = GreekPassage.parse(File(source, "greek_passages.json").readText())
        assertEquals(passages.map { it.id }.toSet(), passageImages.keys)
        assertTrue(passageImages.values.all { it.isNotBlank() })
        val letters = GreekCard.parse(File(source, "greek_cards.json").readText()).filter { it.letter }
        assertEquals(letters.size, letterExamples.size)
        for (card in letters) {
            val example = letterExamples[card.id.drop(1).toInt() - 1]
            assertTrue(example, passages.any { example in it.connected })
            assertTrue(example, letterMatches(example, card.greek.first()).isNotEmpty())
        }
        assertEquals(listOf(0, 5), letterMatches("σκότος", 'Σ'))
        assertEquals(listOf(1), letterMatches("ἀρχῇ", 'Ρ'))
    }

    @Test
    fun roleDiagramPreservesTextAndHighlightsJustOnePhrase() {
        val lessons = GreekLesson.parse(File(source, "greek_school.json").readText())
        val matches = lessons.filter { it.passage == clauseRoles.joinToString(" ") { role -> role.first } }
        assertTrue(matches.isNotEmpty())
        matches.forEach { lesson -> assertEquals(1, clauseRoles.count { lesson.word in it.first }) }
    }
}
