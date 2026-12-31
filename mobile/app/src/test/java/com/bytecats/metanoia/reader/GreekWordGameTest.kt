package com.bytecats.metanoia.reader

import java.io.File
import kotlin.random.Random
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class GreekWordGameTest {
    private val cards by lazy {
        GreekCard.parse(File("build/generated/greekSchool/greek_cards.json").readText())
    }

    @Test
    fun animalDeckUsesOriginalDictionaryEntriesAndThreeDistinctOptions() {
        val animals = GreekAnimal.deck(cards)
        assertEquals(listOf("ἀμνός", "περιστερά", "λέων", "ἰχθύς", "πρόβατον"), animals.map { it.greek })
        assertEquals(listOf("Lamb", "Dove or pigeon", "Lion", "Fish", "Sheep"), animals.map { it.quizMeaning })
        val prompts = wordRound(animals, emptyMap(), 1000L, Random(11))
        assertEquals(animals.map { it.id }.toSet(), prompts.map { it.target }.toSet())
        verifyRound(animals, prompts)
    }

    @Test
    fun fullVocabularyUsesOverdueThenNewWordsAndNeverLeaksOtherAnswers() {
        val reviews = mapOf("G5624" to Review(1, 1), "G1" to Review(2, 1), "G2" to Review(10000, 2))
        val prompts = wordRound(cards, reviews, 1000L, Random(5))
        assertEquals(listOf("G5624", "G1"), prompts.take(2).map { it.target })
        assertTrue(prompts.drop(2).none { it.target in reviews })
        assertEquals(15, prompts.flatMap { it.choices }.distinct().size)
        verifyRound(cards, prompts)
    }

    @Test
    fun fullyScheduledDeckCanStillPlay() {
        val animals = GreekAnimal.deck(cards)
        val scheduled = animals.associate { it.id to Review(10000L, 2) }
        verifyRound(animals, wordRound(animals, scheduled, 0, Random(2)))
    }

    private fun verifyRound(pool: List<GreekCard>, prompts: List<WordQuestion>) {
        val byId = pool.associateBy { it.id }
        assertEquals(5, prompts.size)
        assertEquals(5, prompts.map { it.target }.distinct().size)
        prompts.forEach { question ->
            assertTrue(question.target.startsWith("G"))
            assertEquals(3, question.choices.size)
            assertEquals(1, question.choices.count { it == question.target })
            assertEquals(3, question.choices.map { byId.getValue(it).quizMeaning }.distinct().size)
        }
    }
}
