package com.bytecats.metanoia.reader

import java.io.File
import kotlin.random.Random
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class GreekToolkitTest {
    private val assets = File("build/generated/greekSchool")
    private val data = GrammarData.parse(File(assets, "greek_toolkit.json").readText())
    private val dictionary by lazy {
        GreekCard.parse(File(assets, "greek_cards.json").readText()).associateBy { it.id }
    }

    @Test
    fun articleChartAndQuizAgreeForEveryNumberCaseAndGender() {
        assertEquals(4, data.articles.size)
        for (plural in listOf(false, true)) {
            val questions = data.articlePractice(plural, Random(4))
            assertEquals(12, questions.size)
            data.articles.forEach { row ->
                assertTrue(row.noun(plural).isNotBlank())
                genders.forEachIndexed { i, gender ->
                    val step = questions.single { it.word == row.name && it.question.startsWith(gender) }
                    assertEquals(row.forms(plural)[i], step.choices[step.correct])
                }
            }
        }
    }

    @Test
    fun spatialPromptsUseTheOriginalCardsAndAccessibleDiagrams() {
        assertEquals(diagramDescriptions.keys, data.space.map { it.id }.toSet())
        val practice = data.spatialPractice(Random(9))
        assertEquals(8, practice.size)
        for (prompt in practice) {
            val expected = data.space.single { it.id == prompt.word }.greek
            assertEquals(expected, prompt.choices[prompt.correct])
            assertEquals(expected, dictionary.getValue(requireNotNull(prompt.card)).greek)
        }
    }

    @Test
    fun parsingFocusFollowsAccentsAndSeparatedWords() {
        data.parse.forEach { example ->
            example.steps.forEach { step ->
                val focus = focusRanges(example.greek, step.word)
                assertEquals(step.word, step.word.split('…').size, focus.size)
                assertTrue(step.why.isNotBlank())
            }
        }
        val sentence = "τὸν οὐρανὸν καὶ τὴν γῆν"
        val ranges = focusRanges(sentence, "τὸν … τὴν")
        assertEquals(listOf("τὸν", "τὴν"), ranges.map { sentence.substring(it) })
        assertEquals(0..6, focusRanges("καὶ ἐγὼ ἀκούω", "καὶ ἐγώ").single())
    }

    @Test
    fun coverageUsesAllTokensAndFrequencyPracticeUsesScheduledIds() {
        assertEquals(setOf("gnt", "lxx"), data.frequency.map { it.id }.toSet())
        for (list in data.frequency) {
            assertEquals(50, list.words.size)
            assertTrue(list.words.all { it.id in dictionary && it.forms.isNotEmpty() })
            assertTrue(list.words.zipWithNext().all { (a, b) -> a.count >= b.count })
            for (limit in listOf(10, 25, 50)) {
                val count = list.words.take(limit).sumOf { it.count }
                assertEquals(100.0 * count / list.total, list.coverage(limit), .0001)
                val last = list.words[limit - 1]
                val prompts = list.practice(limit, mapOf(last.id to 100L), 200L, Random(9))
                assertEquals(5, prompts.size)
                assertEquals(last.id, prompts.first().card)
                for (item in prompts) {
                    val source = list.words.take(limit).single { it.id == item.card }
                    assertEquals(source.meaning, item.choices[item.correct])
                }
            }
        }
    }
}
