package com.bytecats.metanoia.reader

import android.content.Context
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.outlined.CheckCircle
import androidx.compose.material.icons.outlined.Style
import androidx.compose.material.icons.outlined.TableChart
import androidx.compose.material.icons.automirrored.outlined.MenuBook
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlin.random.Random

@Composable
internal fun GreekSchool(close: () -> Unit) {
    val context = LocalContext.current.applicationContext
    val prefs = remember(context) { context.getSharedPreferences("greek_school", Context.MODE_PRIVATE) }
    var lessons by remember { mutableStateOf<List<GreekLesson>?>(null) }
    var completed by remember { mutableStateOf(emptySet<String>()) }
    var selected by rememberSaveable { mutableStateOf<String?>(null) }

    LaunchedEffect(context) {
        val (course, saved) = withContext(Dispatchers.IO) {
            val course = runCatching {
                context.assets.open("greek_school.json").bufferedReader().use { GreekLesson.parse(it.readText()) }
            }.getOrDefault(emptyList())
            course to prefs.getStringSet("completed", emptySet()).orEmpty().toSet()
        }
        completed = saved.intersect(course.map { it.id }.toSet())
        lessons = course
    }

    val outlineScroll = rememberScrollState()
    var cards by rememberSaveable { mutableStateOf(false) }
    if (cards) {
        GreekCards { cards = false }
        return
    }
    var toolkit by rememberSaveable { mutableStateOf(false) }
    if (toolkit) {
        GreekToolkit { toolkit = false }
        return
    }
    var passages by rememberSaveable { mutableStateOf(false) }
    var report by rememberSaveable { mutableStateOf(false) }
    if (passages) {
        GreekPassageStudy { passages = false }
        return
    }
    if (report) {
        GreekStudyReport { report = false }
        return
    }
    var transfer by rememberSaveable { mutableStateOf(false) }
    if (transfer) {
        GreekTransfer(onMerged = {
            completed = prefs.getStringSet("completed", null).orEmpty().toSet()
        }) { transfer = false }
        return
    }
    val course = lessons
    val index = course?.indexOfFirst { it.id == selected } ?: -1
    var unit by rememberSaveable { mutableStateOf<Int?>(null) }
    var step by rememberSaveable { mutableStateOf(LessonStep.WORD) }
    fun open(i: Int) {
        selected = course?.getOrNull(i)?.id
        unit = if (selected == null) null else i / LESSONS_PER_UNIT
        step = LessonStep.WORD
    }
    fun back() {
        when {
            index >= 0 -> {
                val previous = step.previous()
                if (previous == null) selected = null else step = previous
            }
            unit != null -> unit = null
            else -> close()
        }
    }
    BackHandler { back() }
    Column(Modifier.fillMaxSize().padding(horizontal = 20.dp)) {
        val label = when {
            index >= 0 && step != LessonStep.WORD -> "Back"
            index >= 0 -> "Lessons"
            unit != null -> "Course"
            else -> "Library"
        }
        TextButton(onClick = { back() }) {
            Icon(Icons.AutoMirrored.Filled.ArrowBack, null)
            Text(label, Modifier.padding(start = 8.dp))
        }
        when {
            course == null -> Centered { CircularProgressIndicator() }
            course.isEmpty() -> Centered { Text("We couldn’t load the Greek lessons on this device.") }
            index >= 0 -> key(course[index].id) {
                LessonScreen(
                    lesson = course[index],
                    position = "${greekUnits[index / LESSONS_PER_UNIT]} · ${index % LESSONS_PER_UNIT + 1} of $LESSONS_PER_UNIT",
                    last = index == course.lastIndex,
                    step = step,
                    advance = { step = it },
                    onCorrect = {
                        prefs.recordStudy(StudyKind.LESSON, course[index].id)
                        completed = completed + course[index].id
                        prefs.edit().putStringSet("completed", completed).apply()
                    },
                    next = { open(index + 1) },
                )
            }
            unit != null -> {
                val group = unit ?: return@Column
                val start = group * LESSONS_PER_UNIT
                Column(
                    Modifier.verticalScroll(rememberScrollState()).padding(bottom = 24.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    LessonHeading(greekUnits[group])
                    course.drop(start).take(LESSONS_PER_UNIT).forEachIndexed { offset, lesson ->
                        PathRow("${offset + 1} · ${lesson.title}", lesson.id in completed) { open(start + offset) }
                    }
                }
            }
            else -> Column(
                Modifier.verticalScroll(outlineScroll).padding(bottom = 24.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                LessonHeading("Greek Grammar")
                LinearProgressIndicator(
                    progress = { completed.size.toFloat() / course.size },
                    modifier = Modifier.fillMaxWidth(),
                )
                val next = course.indexOfFirst { it.id !in completed }
                Text(
                    if (next < 0) "Course complete · Review any lesson"
                    else "${completed.size} of ${course.size} lessons complete",
                    style = MaterialTheme.typography.labelLarge,
                )
                if (next >= 0) {
                    Button(onClick = { open(next) }, modifier = Modifier.fillMaxWidth()) {
                        Text(if (completed.isEmpty()) "Start with the alphabet" else "Continue · ${course[next].title}")
                    }
                }
                OutlinedButton(onClick = { cards = true }, modifier = Modifier.fillMaxWidth()) {
                    Icon(Icons.Outlined.Style, null)
                    Text("Alphabet & vocabulary cards", Modifier.padding(start = 8.dp))
                }
                OutlinedButton(onClick = { toolkit = true }, modifier = Modifier.fillMaxWidth()) {
                    Icon(Icons.Outlined.TableChart, null)
                    Text("Grammar toolkit", Modifier.padding(start = 8.dp))
                }
                OutlinedButton(onClick = { passages = true }, modifier = Modifier.fillMaxWidth()) {
                    Icon(Icons.AutoMirrored.Outlined.MenuBook, null)
                    Text("Study a passage", Modifier.padding(start = 8.dp))
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceEvenly) {
                    TextButton(onClick = { report = true }, modifier = Modifier.weight(1f)) { Text("Daily report") }
                    TextButton(onClick = { transfer = true }, modifier = Modifier.weight(1f)) { Text("Transfer progress") }
                }
                course.chunked(LESSONS_PER_UNIT).forEachIndexed { i, group ->
                    val count = group.count { it.id in completed }
                    PathRow("${i + 1} · ${greekUnits[i]}", count == group.size, "$count/${group.size}") { unit = i }
                }
            }
        }
    }
}

@Composable
internal fun PathRow(
    title: String,
    done: Boolean,
    progress: String? = null,
    leading: (@Composable () -> Unit)? = null,
    open: () -> Unit,
) {
    Surface(
        onClick = open,
        shape = MaterialTheme.shapes.medium,
        color = MaterialTheme.colorScheme.surfaceContainer,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(
            Modifier.padding(horizontal = 16.dp, vertical = 14.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            leading?.invoke()
            Text(title, Modifier.weight(1f), style = MaterialTheme.typography.titleMedium)
            if (progress != null) Text(progress, style = MaterialTheme.typography.labelLarge)
            Icon(
                if (done) Icons.Outlined.CheckCircle else Icons.AutoMirrored.Filled.KeyboardArrowRight,
                contentDescription = if (done) "Completed" else null,
                tint = MaterialTheme.colorScheme.primary,
            )
        }
    }
}

@Composable
internal fun LessonHeading(text: String) {
    Text(
        text, Modifier.semantics { heading() }, style = MaterialTheme.typography.headlineMedium,
        fontFamily = ScriptureFamily, fontWeight = FontWeight.SemiBold,
    )
}

@Composable
private fun LessonScreen(
    lesson: GreekLesson,
    position: String,
    last: Boolean,
    step: LessonStep,
    advance: (LessonStep) -> Unit,
    onCorrect: () -> Unit,
    next: () -> Unit,
) {
    var answer by rememberSaveable(lesson.id) { mutableStateOf("") }
    val first = rememberSaveable(lesson.id) { Random.nextBoolean() }
    val colors = MaterialTheme.colorScheme
    val type = MaterialTheme.typography
    key(step) {
        Column(
            Modifier.verticalScroll(rememberScrollState()).padding(bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Text(position, style = type.labelLarge)
            LinearProgressIndicator(
                progress = { (step.ordinal + 1f) / LessonStep.entries.size },
                modifier = Modifier.fillMaxWidth(),
            )
            when (step) {
                LessonStep.WORD -> {
                    LessonHeading(lesson.title)
                    Surface(shape = MaterialTheme.shapes.large, color = colors.secondaryContainer) {
                        Column(
                            Modifier.fillMaxWidth().padding(24.dp),
                            horizontalAlignment = Alignment.CenterHorizontally,
                            verticalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            Text(lesson.word, style = type.displaySmall, fontFamily = ScriptureFamily)
                            Text(lesson.meaning, style = type.titleMedium)
                        }
                    }
                    Button(onClick = { advance(LessonStep.EXPLANATION) }, modifier = Modifier.fillMaxWidth()) {
                        Text("See it in context")
                    }
                }
                LessonStep.EXPLANATION -> {
                    LessonHeading(lesson.term)
                    Text("${lesson.corpus} · ${lesson.reference}", style = type.labelLarge)
                    val passage = buildAnnotatedString {
                        append(lesson.passage)
                        val start = lesson.passage.indexOf(lesson.word)
                        if (start >= 0) {
                            addStyle(
                                SpanStyle(fontWeight = FontWeight.Bold, background = colors.secondaryContainer),
                                start, start + lesson.word.length,
                            )
                        }
                    }
                    if (lesson.passage == clauseRoles.joinToString(" ") { it.first }) {
                        ClauseDiagram(lesson.word)
                    } else {
                        Text(passage, style = type.headlineSmall, fontFamily = ScriptureFamily)
                    }
                    Text(lesson.translation, style = type.bodyMedium)
                    Text(lesson.explanation, style = type.bodyLarge)
                    Button(onClick = { advance(LessonStep.PRACTICE) }, modifier = Modifier.fillMaxWidth()) {
                        Text("Practice")
                    }
                }
                LessonStep.PRACTICE -> {
                    LessonHeading(lesson.question)
                    Text(lesson.passage, style = type.headlineSmall, fontFamily = ScriptureFamily)
                    lesson.options(first).forEach { option ->
                        OutlinedButton(
                            modifier = Modifier.fillMaxWidth(),
                            onClick = {
                                answer = option
                                if (option == lesson.correct) onCorrect()
                                advance(LessonStep.FEEDBACK)
                            },
                        ) { Text(option, style = type.titleMedium) }
                    }
                }
                LessonStep.FEEDBACK -> {
                    val correct = answer == lesson.correct
                    Column(
                        Modifier.semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        LessonHeading(if (correct) "Correct" else "Not quite")
                        Text("Your answer · $answer", style = type.titleMedium)
                        Text(lesson.feedback, style = type.bodyLarge)
                    }
                    if (correct) {
                        Button(onClick = next, modifier = Modifier.fillMaxWidth()) {
                            Text(if (last) "Return to course" else "Next lesson")
                        }
                    } else {
                        Button(onClick = { advance(LessonStep.PRACTICE) }, modifier = Modifier.fillMaxWidth()) {
                            Text("Try again")
                        }
                    }
                }
            }
        }
    }
}
