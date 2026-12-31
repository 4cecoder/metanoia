package com.bytecats.metanoia.reader

import org.json.JSONArray

internal data class ThoughtUnit(
    val id: String,
    val reference: String,
    val greek: String,
    val english: String,
    val idea: String,
    val word: String,
    val lemma: String,
    val strong: String,
    val parse: String,
    val clue: String,
    val question: String,
    val correct: String,
    val distractor: String,
    val feedback: String,
)

internal data class GreekPassage(
    val id: String,
    val title: String,
    val reference: String,
    val summary: String,
    val units: List<ThoughtUnit>,
) {
    val connected = units.joinToString(" ") { it.greek }

    fun resumeAt(completed: Set<String>) = units.indexOfFirst { it.id !in completed }.coerceAtLeast(0)

    companion object {
        fun parse(json: String): List<GreekPassage> {
            val records = JSONArray(json)
            val seen = mutableSetOf<String>()
            require(records.length() > 0)
            return List(records.length()) { i ->
                val row = records.getJSONObject(i)
                val id = row.getString("id")
                val parts = row.getJSONArray("units")
                require(id.isNotBlank() && seen.add(id) && parts.length() > 0)
                val units = List(parts.length()) { index ->
                    val part = parts.getJSONObject(index)
                    fun field(key: String) = part.getString(key).trim().also { require(it.isNotEmpty()) }
                    ThoughtUnit(
                        "$id:$index", field("reference"), field("greek"), field("english"), field("idea"),
                        field("word"), field("lemma"), field("strong"), field("parse"), field("clue"),
                        field("question"), field("correct"), field("distractor"), field("feedback"),
                    ).also { require(it.correct != it.distractor) }
                }
                GreekPassage(id, row.getString("title"), row.getString("reference"), row.getString("summary"), units)
            }
        }
    }
}

internal enum class StudyKind(val label: String) {
    LESSON("Lessons"), CARD("Cards"), UNIT("Thought units"), PASSAGE("Passages"), REVIEW("Passage reviews"),
}

internal data class StudyDay(val day: Long, val entries: Set<String>) {
    fun record(kind: StudyKind, id: String) = copy(entries = entries + "${kind.name}:$id")
    fun count(kind: StudyKind) = entries.count { it.startsWith("${kind.name}:") }
}

internal fun Review.checkAnswer(correct: Boolean, now: Long): Review {
    if (!correct) return grade(Grade.AGAIN, now)
    // Immediate retries and early rereads leave the scheduled retrieval check in place.
    if (due > now) return this
    return grade(if (days == 0) Grade.HARD else Grade.GOOD, now)
}
