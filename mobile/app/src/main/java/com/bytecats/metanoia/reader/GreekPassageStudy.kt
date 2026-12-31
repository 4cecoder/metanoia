package com.bytecats.metanoia.reader

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import kotlin.random.Random

private enum class PassageStep { WHOLE, THOUGHT, TRANSLATION, MORPHOLOGY, PRACTICE, FEEDBACK, SUMMARY }

@Composable
internal fun GreekPassageStudy(close: () -> Unit) {
    val context = LocalContext.current.applicationContext
    val prefs = context.greekPrefs()
    var passages by remember { mutableStateOf<List<GreekPassage>?>(null) }
    var completed by remember { mutableStateOf(prefs.getStringSet("units", null).orEmpty().toSet()) }
    var reviews by remember { mutableStateOf(emptyMap<String, Review>()) }
    var selected by rememberSaveable { mutableStateOf<String?>(null) }
    var position by rememberSaveable { mutableIntStateOf(0) }
    var step by rememberSaveable { mutableStateOf(PassageStep.WHOLE) }
    var reviewing by rememberSaveable { mutableStateOf(false) }
    var answer by rememberSaveable { mutableStateOf("") }
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }

    LaunchedEffect(context) {
        val (content, saved) = withContext(Dispatchers.IO) {
            val content = runCatching {
                context.assets.open("greek_passages.json").bufferedReader().use { GreekPassage.parse(it.readText()) }
            }.getOrDefault(emptyList())
            val saved = content.flatMap { it.units }.mapNotNull {
                val due = prefs.getLong("unitDue:${it.id}", 0)
                if (due == 0L) null else it.id to Review(due, prefs.getInt("unitDays:${it.id}", 0))
            }.toMap()
            content to saved
        }
        reviews = saved
        passages = content
        while (true) {
            delay(60_000)
            now = System.currentTimeMillis()
        }
    }

    val passage = passages?.firstOrNull { it.id == selected }
    val unit = passage?.units?.getOrNull(position)
    val due = reviews.filterValues { it.due <= now }.toList().sortedBy { it.second.due }
    fun reviewNext() {
        val id = due.firstOrNull()?.first ?: return
        val source = passages?.firstOrNull { p -> p.units.any { it.id == id } } ?: return
        selected = source.id
        position = source.units.indexOfFirst { it.id == id }
        reviewing = true
        step = PassageStep.PRACTICE
    }
    fun back() {
        when {
            passage == null -> close()
            step == PassageStep.WHOLE || step == PassageStep.SUMMARY -> selected = null
            reviewing && step == PassageStep.PRACTICE -> selected = null
            else -> step = PassageStep.entries[step.ordinal - 1]
        }
    }
    BackHandler { back() }
    Column(Modifier.fillMaxSize().padding(horizontal = 20.dp)) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            TextButton(onClick = ::back) { Text(if (passage == null) "Back to course" else "Back") }
            if (passage != null) TextButton(onClick = { selected = null }) { Text("All passages") }
        }
        if (passages == null) {
            Centered { CircularProgressIndicator() }
            return@Column
        }
        key(selected, position, step) {
            Column(
                Modifier.verticalScroll(rememberScrollState()).padding(bottom = 24.dp),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                if (passage == null || unit == null) {
                    LessonHeading("Passage study")
                    if (passages.isNullOrEmpty()) Text("Passages could not be loaded.")
                    if (due.isNotEmpty()) {
                        Button(onClick = ::reviewNext, modifier = Modifier.fillMaxWidth()) {
                            Text("Review now · ${due.size} due")
                        }
                    } else if (reviews.isNotEmpty()) {
                        Text("Next review · ${reviewTime(reviews.values.minOf { it.due })}")
                    }
                    passages.orEmpty().forEach { source ->
                        val count = source.units.count { it.id in completed }
                        PathRow("${source.reference} · ${source.title}", count == source.units.size,
                            "$count/${source.units.size}") {
                            selected = source.id
                            position = source.resumeAt(completed)
                            step = PassageStep.WHOLE
                            reviewing = false
                        }
                    }
                } else {
                    if (step !in listOf(PassageStep.WHOLE, PassageStep.SUMMARY)) {
                        Text(if (reviewing) "Review · ${unit.reference}" else
                            "${unit.reference} · Thought ${position + 1} of ${passage.units.size}",
                            style = MaterialTheme.typography.labelLarge)
                    }
                    when (step) {
                        PassageStep.WHOLE -> {
                            LessonHeading(passage.title)
                            PassageLandscape(passage.id)
                            Text(passage.connected, fontFamily = ScriptureFamily, style = MaterialTheme.typography.headlineSmall)
                            Text("Read it as one passage. The suggested breaks between thoughts are one way to interpret the text.",
                                style = MaterialTheme.typography.bodyMedium)
                            Advance(if (position == 0) "Start with the first thought" else "Continue at thought ${position + 1}") {
                                step = PassageStep.THOUGHT
                            }
                            if (position > 0) TextButton(onClick = { position = 0; step = PassageStep.THOUGHT }) {
                                Text("Read from the start")
                            }
                        }
                        PassageStep.THOUGHT -> {
                            LessonHeading("What does this say?")
                            GreekPhrase(unit)
                            Advance("Reveal translation") { step = PassageStep.TRANSLATION }
                        }
                        PassageStep.TRANSLATION -> {
                            GreekPhrase(unit)
                            Text(unit.english, style = MaterialTheme.typography.titleLarge)
                            Text(unit.idea)
                            Advance("Study ${unit.word}") { step = PassageStep.MORPHOLOGY }
                        }
                        PassageStep.MORPHOLOGY -> {
                            LessonHeading(unit.word)
                            Text("Dictionary form · ${unit.lemma} · ${unit.strong}")
                            Text(unit.parse, style = MaterialTheme.typography.titleMedium)
                            Surface(color = MaterialTheme.colorScheme.secondaryContainer, shape = MaterialTheme.shapes.large) {
                                Text(unit.clue, Modifier.fillMaxWidth().padding(18.dp))
                            }
                            Advance("Practice") { step = PassageStep.PRACTICE }
                        }
                        PassageStep.PRACTICE -> {
                            LessonHeading(unit.question)
                            GreekPhrase(unit)
                            val first = rememberSaveable { Random.nextBoolean() }
                            val options = listOf(unit.correct, unit.distractor)
                            (if (first) options else options.reversed()).forEach { option ->
                                OutlinedButton(
                                    modifier = Modifier.fillMaxWidth(),
                                    onClick = {
                                        answer = option
                                        now = System.currentTimeMillis()
                                        val correct = option == unit.correct
                                        val previous = reviews[unit.id] ?: Review(0, 0)
                                        val result = previous.checkAnswer(correct, now)
                                        reviews = reviews + (unit.id to result)
                                        if (correct) {
                                            completed = completed + unit.id
                                            prefs.recordStudy(StudyKind.UNIT, unit.id)
                                            if (reviewing) prefs.recordStudy(StudyKind.REVIEW, unit.id)
                                            if (!reviewing && position == passage.units.lastIndex && passage.units.all { it.id in completed }) {
                                                prefs.recordStudy(StudyKind.PASSAGE, passage.id)
                                            }
                                        }
                                        prefs.edit().putStringSet("units", completed)
                                            .putLong("unitDue:${unit.id}", result.due)
                                            .putInt("unitDays:${unit.id}", result.days).apply()
                                        step = PassageStep.FEEDBACK
                                    },
                                ) { Text(option) }
                            }
                        }
                        PassageStep.FEEDBACK -> {
                            val correct = answer == unit.correct
                            LessonHeading(if (correct) "Correct" else "Not quite")
                            Text(unit.feedback, Modifier.semantics { liveRegion = LiveRegionMode.Polite })
                            reviews[unit.id]?.let { Text("Review · ${reviewTime(it.due)}", style = MaterialTheme.typography.labelMedium) }
                            when {
                                !correct -> Advance("Try again") { step = PassageStep.PRACTICE }
                                reviewing && due.isNotEmpty() -> Advance("Next review") { reviewNext() }
                                reviewing -> Advance("Finish review") { selected = null }
                                position < passage.units.lastIndex -> Advance("Next thought") {
                                    position++
                                    step = PassageStep.THOUGHT
                                }
                                else -> Advance("Put it together") { step = PassageStep.SUMMARY }
                            }
                            if (!correct) TextButton(onClick = { step = PassageStep.MORPHOLOGY }) { Text("Review the clue") }
                        }
                        PassageStep.SUMMARY -> {
                            LessonHeading(passage.title)
                            Text(passage.connected, fontFamily = ScriptureFamily, style = MaterialTheme.typography.titleLarge)
                            Text(passage.summary)
                            Advance("Finish passage") { selected = null }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun GreekPhrase(unit: ThoughtUnit) {
    val phrase = buildAnnotatedString {
        append(unit.greek)
        val start = unit.greek.indexOf(unit.word)
        if (start >= 0) addStyle(SpanStyle(fontWeight = FontWeight.Bold, background = MaterialTheme.colorScheme.secondaryContainer),
            start, start + unit.word.length)
    }
    Text(phrase, fontFamily = ScriptureFamily, style = MaterialTheme.typography.headlineSmall)
}

@Composable
private fun Advance(label: String, click: () -> Unit) {
    Button(onClick = click, modifier = Modifier.fillMaxWidth()) { Text(label) }
}

private fun reviewTime(millis: Long): String =
    Instant.ofEpochMilli(millis).atZone(ZoneId.systemDefault()).format(DateTimeFormatter.ofLocalizedDateTime(FormatStyle.SHORT))
