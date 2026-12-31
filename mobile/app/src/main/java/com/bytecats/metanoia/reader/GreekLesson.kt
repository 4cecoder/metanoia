package com.bytecats.metanoia.reader

import org.json.JSONArray

internal data class GreekLesson(
    val id: String,
    val title: String,
    val reference: String,
    val corpus: String,
    val passage: String,
    val word: String,
    val translation: String,
    val meaning: String,
    val explanation: String,
    val term: String,
    val question: String,
    val correct: String,
    val distractor: String,
    val feedback: String,
) {
    fun options(correctFirst: Boolean) =
        if (correctFirst) listOf(correct, distractor) else listOf(distractor, correct)

    companion object {
        fun parse(json: String): List<GreekLesson> {
            val records = JSONArray(json)
            val seen = mutableSetOf<String>()
            require(records.length() > 0)
            return List(records.length()) { index ->
                val row = records.getJSONObject(index)
                fun field(name: String) = row.getString(name).trim().also { require(it.isNotEmpty()) }
                GreekLesson(
                    field("id"), field("title"), field("reference"), field("corpus"),
                    field("passage"), field("word"), field("translation"), field("meaning"),
                    field("explanation"), field("term"), field("question"), field("correct"),
                    field("distractor"), field("feedback"),
                ).also { require(seen.add(it.id) && it.correct != it.distractor) }
            }
        }
    }
}

internal enum class LessonStep {
    WORD, EXPLANATION, PRACTICE, FEEDBACK;

    fun previous() = entries.getOrNull(ordinal - 1)
}

internal val greekUnits = listOf(
    "First letters", "Read a word", "Sentence roles", "How verbs work",
    "Time and commands", "More verb forms", "Reading practice",
    "Reading the structure", "Particles and connections", "Conjugating verbs", "Translate into English",
)

internal const val LESSONS_PER_UNIT = 4
