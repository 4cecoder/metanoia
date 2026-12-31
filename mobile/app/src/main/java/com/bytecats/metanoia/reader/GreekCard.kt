package com.bytecats.metanoia.reader

import java.text.Normalizer
import java.time.LocalDateTime
import java.time.LocalTime
import org.json.JSONArray

private val marks = Regex("\\p{M}+")
private fun normalized(value: String) =
    Normalizer.normalize(value.lowercase(), Normalizer.Form.NFD).replace(marks, "").replace('ς', 'σ')

private val letterNames = listOf(
    "άλφα", "βήτα", "γάμα", "δέλτα", "έψιλον", "ζήτα", "ήτα", "θήτα", "γιώτα", "κάπα",
    "λάμδα", "μι", "νι", "ξι", "όμικρον", "πι", "ρο", "σίγμα", "ταυ", "ύψιλον", "φι", "χι", "ψι", "ωμέγα",
)

internal data class GreekCard(
    val id: String, val greek: String, val reading: String, val meaning: String, val hint: String,
) {
    val letter = id.startsWith("A")
    val spoken = if (letter) letterNames[id.drop(1).toInt() - 1] else greek
    private val searchable by lazy { normalized("$id $greek $reading $meaning") }

    companion object {
        fun parse(json: String): List<GreekCard> {
            val entries = JSONArray(json)
            return List(entries.length()) { index ->
                val row = entries.getJSONObject(index)
                GreekCard(
                    row.getString("id"), row.getString("greek"), row.getString("reading"),
                    row.getString("meaning"), row.getString("hint"),
                )
            }
        }

        fun search(cards: List<GreekCard>, query: String): List<GreekCard> {
            val key = normalized(query.trim())
            if (key.isEmpty()) return emptyList()
            return cards.firstOrNull { it.id.equals(key, ignoreCase = true) }?.let { listOf(it) }
                ?: cards.filter { it.searchable.contains(key) }
        }
    }
}

internal enum class Grade(val label: String) { AGAIN("Again"), HARD("Hard"), GOOD("Good"), EASY("Easy") }

internal data class Review(val due: Long, val days: Int) {
    fun grade(rating: Grade, now: Long): Review {
        val interval = when (rating) {
            Grade.AGAIN -> 0
            Grade.HARD -> maxOf(1, days * 12 / 10)
            Grade.GOOD -> maxOf(2, days * 2)
            Grade.EASY -> maxOf(4, days * 3)
        }.coerceAtMost(365)
        return Review(now + if (interval == 0) 600_000L else interval * 86_400_000L, interval)
    }
}

internal fun nextReminder(now: LocalDateTime): LocalDateTime {
    val morning = now.toLocalDate().atTime(LocalTime.of(9, 0))
    return if (morning.isAfter(now)) morning else morning.plusDays(1)
}

internal fun <T> List<T>.daily(epochDay: Long): T = get(Math.floorMod(epochDay, size.toLong()).toInt())

internal data class DailyVerse(val reference: String, val passage: String, val translation: String) {
    companion object {
        fun parse(json: String): List<DailyVerse> {
            val rows = JSONArray(json)
            return List(rows.length()) { i ->
                val row = rows.getJSONObject(i)
                DailyVerse(row.getString("reference"), row.getString("passage"), row.getString("translation"))
            }
        }
    }
}
