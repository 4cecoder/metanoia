package com.bytecats.metanoia.reader

import java.io.File
import java.time.LocalDateTime
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class GreekCardTest {
    @Test
    fun deckIsCompleteAndSearchIgnoresGreekDiacritics() {
        val cards = GreekCard.parse(File("build/generated/greekSchool/greek_cards.json").readText())
        assertEquals(24, cards.count { it.letter })
        assertEquals(5523, cards.count { !it.letter })
        assertEquals(cards.size, cards.map { it.id }.toSet().size)
        assertEquals("άλφα", cards.first().spoken)
        val word = GreekCard.search(cards, "g3056").single()
        assertEquals("λόγος", word.greek)
        assertTrue(word in GreekCard.search(cards, "λογοσ"))
        assertEquals(cards[24], cards.drop(24).daily(5523L))
    }

    @Test
    fun dailyVerseChangesOnLocalDayAndWraps() {
        val verses = DailyVerse.parse(File("build/generated/greekSchool/greek_daily.json").readText())
        assertEquals(28, verses.size)
        assertEquals(verses.last(), verses.daily(-1))
        assertEquals(verses.first(), verses.daily(verses.size.toLong()))
    }

    @Test
    fun nextReminderIsAlwaysAtNextLocalNine() {
        val nine = LocalDateTime.of(2026, 12, 31, 9, 0)
        assertEquals(nine, nextReminder(nine.minusMinutes(1)))
        assertEquals(nine.plusDays(1), nextReminder(nine))
        assertEquals(nine.plusDays(1), nextReminder(nine.plusHours(1)))
    }

    @Test
    fun ratingsRelearnOrIncreaseReviewIntervals() {
        val now = 1000L
        val card = Review(0, 0)
        assertEquals(Review(now + 600_000, 0), card.grade(Grade.AGAIN, now))
        assertEquals(1, card.grade(Grade.HARD, now).days)
        val good = card.grade(Grade.GOOD, now)
        assertEquals(Review(now + 2 * 86_400_000L, 2), good)
        assertEquals(4, card.grade(Grade.EASY, now).days)
        assertEquals(4, good.grade(Grade.GOOD, now).days)
        assertEquals(0, good.grade(Grade.AGAIN, now).days)
        assertEquals(365, Review(0, 365).grade(Grade.EASY, now).days)
    }
}
