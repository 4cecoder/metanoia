package com.bytecats.metanoia.reader

import org.json.JSONObject
import java.text.Normalizer
import kotlin.random.Random

internal val genders = listOf("Masculine", "Feminine", "Neuter")

internal data class ArticleRow(
    val name: String, val hint: String, val singular: List<String>, val plural: List<String>,
    val nounSingular: String, val nounPlural: String, val example: String, val english: String,
) {
    fun forms(many: Boolean) = if (many) plural else singular
    fun noun(many: Boolean) = if (many) nounPlural else nounSingular
}

// Reuse the same scheduling keys as the Strong’s deck for recognition practice.
internal val spatialIds = mapOf(
    "διά" to "G1223", "εἰς" to "G1519", "ἐκ" to "G1537", "ἐν" to "G1722",
    "παρά" to "G3844", "περί" to "G4012", "ὑπέρ" to "G5228", "ὑπό" to "G5259",
)

internal data class SpatialTerm(
    val id: String, val greek: String, val meaning: String, val phrase: String, val english: String, val hint: String,
)

internal data class GrammarPrompt(
    val word: String, val question: String, val choices: List<String>, val correct: Int, val why: String,
    val card: String? = null,
) {
    init {
        require(choices.distinct().size == 3 && correct in choices.indices)
    }
}

/** Match citation accents to running text, preserving original character offsets. */
internal fun focusRanges(text: String, focus: String): List<IntRange> {
    fun base(s: String) = s.map { Normalizer.normalize(it.toString(), Normalizer.Form.NFD).first() }.joinToString("")
    val haystack = base(text)
    var cursor = 0
    return focus.split('…').mapNotNull { part ->
        val needle = base(part.trim())
        val start = haystack.indexOf(needle, cursor, ignoreCase = true)
        if (start < 0 || needle.isEmpty()) return@mapNotNull null
        cursor = start + needle.length
        start until cursor
    }
}

internal data class ParsingExample(
    val title: String, val greek: String, val english: String, val steps: List<GrammarPrompt>,
)

internal data class FrequentWord(
    val id: String, val greek: String, val meaning: String, val count: Int, val forms: List<String>,
)

internal data class FrequencyList(
    val id: String, val title: String, val total: Int, val tagged: Int,
    val note: String, val words: List<FrequentWord>,
) {
    fun coverage(limit: Int) = words.take(limit).sumOf { it.count } * 100.0 / total

    fun practice(limit: Int, due: Map<String, Long>, now: Long, random: Random): List<GrammarPrompt> {
        val pool = words.take(limit)
        val order = pool.shuffled(random).sortedBy { word ->
            val time = due[word.id]
            when {
                time == null -> now + 1
                time > now -> Long.MAX_VALUE
                else -> time
            }
        }
        return order.distinctBy { it.greek }.take(5).map { word ->
            question(word.greek, "Which meaning fits?", word.meaning, pool.map { it.meaning },
                "Forms you may see · ${word.forms.joinToString(" · ")}", random, word.id)
        }
    }
}

private fun question(
    word: String, prompt: String, answer: String, pool: List<String>, why: String,
    random: Random, card: String? = null,
): GrammarPrompt {
    val others = pool.distinct().filter { it != answer }.shuffled(random).take(2)
    val choices = (others + answer).shuffled(random)
    return GrammarPrompt(word, prompt, choices, choices.indexOf(answer), why, card)
}

internal data class GrammarData(
    val articles: List<ArticleRow>, val space: List<SpatialTerm>,
    val parse: List<ParsingExample>, val frequency: List<FrequencyList>,
) {
    fun articlePractice(many: Boolean, random: Random): List<GrammarPrompt> {
        val pool = articles.flatMap { it.forms(many) }
        return articles.flatMap { row ->
            row.forms(many).mapIndexed { i, answer ->
                question(row.name, "${genders[i]} ${if (many) "plural" else "singular"} · Which article?",
                    answer, pool, "${row.name} · ${row.hint}", random)
            }
        }.shuffled(random)
    }

    fun spatialPractice(random: Random) = space.shuffled(random).map {
        question(it.id, "Which word fits the diagram?", it.greek, space.map { term -> term.greek },
            "${it.phrase} · ${it.english}\n${it.hint}", random, spatialIds[it.greek])
    }

    companion object {
        fun parse(json: String): GrammarData {
            val root = JSONObject(json)
            val articles = root.rows("articles") {
                ArticleRow(
                    getString("caseName"), getString("hint"), strings("singular"), strings("plural"),
                    getString("nounSingular"), getString("nounPlural"), getString("example"), getString("english"),
                ).also { require(it.singular.size == 3 && it.plural.size == 3) }
            }
            val space = root.rows("space") {
                SpatialTerm(getString("id"), getString("greek"), getString("meaning"),
                    getString("phrase"), getString("english"), getString("hint"))
            }
            val parse = root.rows("parse") {
                ParsingExample(getString("title"), getString("greek"), getString("english"), rows("steps") {
                    GrammarPrompt(getString("word"), getString("question"), strings("choices"),
                        getInt("correct"), getString("why"))
                })
            }
            val frequency = root.rows("frequency") {
                FrequencyList(getString("id"), getString("title"), getInt("total"), getInt("tagged"),
                    getString("note"), rows("words") {
                        FrequentWord(getString("id"), getString("greek"), getString("meaning"),
                            getInt("count"), strings("forms"))
                    }).also { require(it.total > 0 && it.words.first().count > 0) }
            }
            return GrammarData(articles, space, parse, frequency)
        }
    }
}

private fun JSONObject.strings(key: String): List<String> {
    val array = getJSONArray(key)
    return List(array.length()) { array.getString(it) }
}

private fun <T> JSONObject.rows(key: String, read: JSONObject.() -> T): List<T> {
    val array = getJSONArray(key)
    require(array.length() > 0)
    return List(array.length()) { array.getJSONObject(it).read() }
}
