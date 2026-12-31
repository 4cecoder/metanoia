package com.bytecats.metanoia.reader

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.CheckCircle
import androidx.compose.material.icons.outlined.Lightbulb
import androidx.compose.material.icons.outlined.Replay
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import java.io.Serializable
import kotlin.random.Random

internal data class WordQuestion(val target: String, val choices: List<String>) : Serializable

private val punctuation = Regex("[^\\p{L}\\p{N}]+")
internal val GreekCard.quizMeaning: String
    get() = GreekAnimal.entries.firstOrNull { it.id == id }?.label ?: meaning

private fun GreekCard.answerKey() = quizMeaning.lowercase().replace(punctuation, " ").trim()

/** Prioritize scheduled retrieval, then new words. Early practice is a last resort. */
internal fun wordRound(
    cards: List<GreekCard>,
    reviews: Map<String, Review>,
    now: Long,
    random: Random = Random.Default,
): List<WordQuestion> {
    val words = cards.filterNot { it.letter }.shuffled(random)
    val scheduled = words.filter { it.id in reviews }.sortedBy { reviews.getValue(it.id).due }
    val (due, early) = scheduled.partition { reviews.getValue(it.id).due <= now }
    val prompts = (due + words.filterNot { it.id in reviews } + early)
        .asSequence().distinctBy { it.greek.lowercase() }.take(5).toList()
    // Keep each prompt's definition out of the other questions in this round.
    val used = prompts.mapTo(mutableSetOf()) { it.answerKey() }
    val spellings = prompts.mapTo(mutableSetOf()) { it.greek.lowercase() }
    return prompts.map { target ->
        val choices = mutableListOf(target.id)
        for (candidate in words) {
            if (candidate.greek.lowercase() in spellings || !used.add(candidate.answerKey())) continue
            spellings.add(candidate.greek.lowercase())
            choices += candidate.id
            if (choices.size == 3) break
        }
        // A five-item theme must reuse words as alternatives. Never repeat a meaning within one question.
        if (choices.size < 3) {
            val ids = choices.toSet()
            val taken = words.filter { it.id in ids }.mapTo(mutableSetOf()) { it.answerKey() }
            for (candidate in words.shuffled(random)) {
                if (candidate.greek.equals(target.greek, true) || !taken.add(candidate.answerKey())) continue
                choices += candidate.id
                if (choices.size == 3) break
            }
        }
        WordQuestion(target.id, choices.shuffled(random))
    }
}

@Composable
internal fun GreekWordGame(
    words: List<GreekCard>,
    reviews: Map<String, Review>,
    pronounce: @Composable (GreekCard) -> Unit,
    record: (GreekCard, Review) -> Unit,
) {
    val byId = remember(words) { words.associateBy { it.id } }
    var round by rememberSaveable { mutableStateOf(wordRound(words, reviews, System.currentTimeMillis())) }
    var index by rememberSaveable { mutableIntStateOf(0) }
    var score by rememberSaveable { mutableIntStateOf(0) }
    var picked by rememberSaveable { mutableStateOf<String?>(null) }
    key(index, picked) {
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(bottom = 20.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            val question = round.getOrNull(index)
            if (question == null) {
                LessonHeading("Round complete")
                Text("$score of ${round.size} correct", style = MaterialTheme.typography.headlineSmall)
                if (score < round.size) Text("Missed words return for review in 10 minutes.")
                Button(
                    onClick = {
                        round = wordRound(words, reviews, System.currentTimeMillis())
                        index = 0
                        score = 0
                    },
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Icon(Icons.Outlined.Replay, null)
                    Spacer(Modifier.width(8.dp))
                    Text("Play again")
                }
                return@Column
            }

            val target = byId.getValue(question.target)
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                Text("Word ${index + 1} of ${round.size}")
                Text("$score correct")
            }
            LinearProgressIndicator(
                progress = { (index + if (picked == null) 0f else 1f) / round.size },
                modifier = Modifier.fillMaxWidth(),
            )
            LessonHeading(target.greek)
            pronounce(target)
            if (picked == null) {
                Text("Choose the meaning", style = MaterialTheme.typography.titleMedium)
                question.choices.forEach { id ->
                    OutlinedButton(
                        onClick = {
                            if (picked != null) return@OutlinedButton
                            picked = id
                            val correct = id == target.id
                            if (correct) score++
                            val previous = reviews[target.id] ?: Review(0, 0)
                            val now = System.currentTimeMillis()
                            record(target, previous.grade(if (correct) Grade.GOOD else Grade.AGAIN, now))
                        },
                        shape = MaterialTheme.shapes.medium,
                        modifier = Modifier.fillMaxWidth(),
                    ) { Text(byId.getValue(id).quizMeaning) }
                }
            } else {
                val correct = picked == target.id
                Surface(
                    shape = MaterialTheme.shapes.large,
                    color = MaterialTheme.colorScheme.secondaryContainer,
                    modifier = Modifier.fillMaxWidth().semantics(mergeDescendants = true) {
                        liveRegion = LiveRegionMode.Polite
                    },
                ) {
                    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Icon(if (correct) Icons.Outlined.CheckCircle else Icons.Outlined.Lightbulb, null)
                            Spacer(Modifier.width(8.dp))
                            Text(if (correct) "Correct" else "Remember this meaning", style = MaterialTheme.typography.titleMedium)
                        }
                        Text("${target.reading} · ${target.id}")
                        GreekAnimal.entries.firstOrNull { it.id == target.id }?.let { AnimalPortrait(it, 78.dp) }
                        Text(target.quizMeaning, style = MaterialTheme.typography.bodyLarge)
                        if (!correct) Text(target.hint)
                    }
                }
                Button(onClick = { index++; picked = null }, modifier = Modifier.fillMaxWidth()) {
                    Text(if (index == round.lastIndex) "See score" else "Next word")
                }
            }
            Text(CREDIT, style = MaterialTheme.typography.labelSmall)
        }
    }
}
