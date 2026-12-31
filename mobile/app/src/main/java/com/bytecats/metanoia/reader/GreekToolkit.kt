package com.bytecats.metanoia.reader

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.outlined.BarChart
import androidx.compose.material.icons.outlined.Explore
import androidx.compose.material.icons.outlined.Schema
import androidx.compose.material.icons.outlined.TableChart
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlin.random.Random

private enum class GrammarSection(val label: String, val icon: ImageVector) {
    ARTICLES("The article", Icons.Outlined.TableChart),
    SPACE("Prepositions in space", Icons.Outlined.Explore),
    PARSE("Guided parsing · καί and more", Icons.Outlined.Schema),
    WORDS("Common words", Icons.Outlined.BarChart),
}

@Composable
internal fun GreekToolkit(close: () -> Unit) {
    val context = LocalContext.current.applicationContext
    var data by remember { mutableStateOf<GrammarData?>(null) }
    var failed by remember { mutableStateOf(false) }
    var section by rememberSaveable { mutableStateOf<GrammarSection?>(null) }
    var many by rememberSaveable { mutableStateOf(false) }
    var example by rememberSaveable { mutableIntStateOf(0) }
    var corpus by rememberSaveable { mutableIntStateOf(0) }
    var limit by rememberSaveable { mutableIntStateOf(10) }
    var seed by rememberSaveable { mutableStateOf<Int?>(null) }
    LaunchedEffect(context) {
        data = withContext(Dispatchers.IO) {
            runCatching {
                context.assets.open("greek_toolkit.json").bufferedReader().use { GrammarData.parse(it.readText()) }
            }.getOrNull()
        }
        failed = data == null
    }
    fun back() {
        when {
            seed != null -> seed = null
            section != null -> section = null
            else -> close()
        }
    }
    fun practice() { seed = Random.nextInt() }
    BackHandler { back() }
    Column(Modifier.fillMaxSize().padding(horizontal = 20.dp)) {
        TextButton(onClick = ::back) {
            Icon(Icons.AutoMirrored.Filled.ArrowBack, null)
            Text(when {
                seed != null -> "Back"
                section != null -> "Toolkit"
                else -> "Course"
            }, Modifier.padding(start = 8.dp))
        }
        val toolkit = data
        val topic = section
        val round = seed
        if (toolkit == null) {
            Centered {
                if (failed) Text("The grammar toolkit couldn’t be loaded.") else CircularProgressIndicator()
            }
        } else if (round != null && topic != null) {
            val prefs = context.greekPrefs()
            // Retain the original question order when a grade changes the next review time.
            val due = rememberSaveable(round) {
                val words = toolkit.frequency[corpus].words
                HashMap(words.mapNotNull { word ->
                    val time = prefs.getLong("due:${word.id}", 0L)
                    if (time == 0L) null else word.id to time
                }.toMap())
            }
            val started = rememberSaveable(round) { System.currentTimeMillis() }
            val prompts = remember(round) {
                val random = Random(round)
                when (topic) {
                    GrammarSection.ARTICLES -> toolkit.articlePractice(many, random).take(5)
                    GrammarSection.SPACE -> toolkit.spatialPractice(random).take(5)
                    GrammarSection.PARSE -> toolkit.parse[example].steps
                    GrammarSection.WORDS -> toolkit.frequency[corpus].practice(limit, due, started, random)
                }
            }
            GrammarPractice(
                prompts, topic == GrammarSection.SPACE,
                if (topic == GrammarSection.PARSE) toolkit.parse[example] else null,
                finish = { seed = null },
            )
        } else key(topic) {
            Column(
                Modifier.verticalScroll(rememberScrollState()).padding(bottom = 20.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                LessonHeading(topic?.label ?: "Grammar toolkit")
                when (topic) {
                    null -> GrammarSection.entries.forEach { tool ->
                        PathRow(tool.label, false, leading = {
                            Icon(tool.icon, null, tint = MaterialTheme.colorScheme.primary)
                        }) { section = tool }
                    }
                    GrammarSection.ARTICLES -> {
                        ChoiceStrip(listOf("Singular", "Plural"), if (many) 1 else 0) { many = it == 1 }
                        ArticleTable(toolkit.articles, many)
                        PracticeButton(::practice)
                    }
                    GrammarSection.SPACE -> {
                        SpaceExplorer(toolkit.space)
                        PracticeButton(::practice)
                    }
                    GrammarSection.PARSE -> {
                        Text("Follow one sentence a word at a time.")
                        toolkit.parse.forEachIndexed { i, item ->
                            PathRow(item.title, false, "${item.steps.size} steps") {
                                example = i
                                practice()
                            }
                        }
                    }
                    GrammarSection.WORDS -> {
                        ChoiceStrip(toolkit.frequency.map { it.id.uppercase() }, corpus) { corpus = it }
                        val list = toolkit.frequency[corpus]
                        val limits = listOf(10, 25, 50)
                        ChoiceStrip(limits.map { "Top $it" }, limits.indexOf(limit)) { limit = limits[it] }
                        Text(list.title, style = MaterialTheme.typography.titleMedium)
                        Text("%.1f%% of all word occurrences".format(list.coverage(limit)),
                            style = MaterialTheme.typography.titleLarge)
                        Text("Repeated words count each time. This measure describes exposure. Knowing these forms takes practice.",
                            style = MaterialTheme.typography.bodySmall)
                        Text(list.note, style = MaterialTheme.typography.bodySmall)
                        PracticeButton(::practice)
                        FrequencyChart(list, limit)
                    }
                }
            }
        }
    }
}

@Composable
private fun PracticeButton(begin: () -> Unit) {
    Button(onClick = begin, modifier = Modifier.fillMaxWidth()) { Text("Practice 5") }
}

@Composable
private fun ChoiceStrip(labels: List<String>, selected: Int, change: (Int) -> Unit) {
    SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
        labels.forEachIndexed { index, label ->
            SegmentedButton(
                selected = index == selected,
                onClick = { change(index) },
                shape = SegmentedButtonDefaults.itemShape(index, labels.size),
            ) { Text(label) }
        }
    }
}

@Composable
private fun ArticleTable(rows: List<ArticleRow>, many: Boolean) {
    var rowIndex by rememberSaveable { mutableIntStateOf(0) }
    var column by rememberSaveable { mutableIntStateOf(0) }
    val colors = MaterialTheme.colorScheme
    Text("Tap a form of “the” to see its role.")
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            Text("Case", Modifier.weight(1.7f), style = MaterialTheme.typography.labelMedium)
            listOf("Masc.", "Fem.", "Neut.").forEach {
                Text(it, Modifier.weight(1f), textAlign = TextAlign.Center, style = MaterialTheme.typography.labelMedium)
            }
        }
        rows.forEachIndexed { i, row ->
            Row(
                Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(row.name, Modifier.weight(1.7f), style = MaterialTheme.typography.labelMedium)
                row.forms(many).forEachIndexed { j, form ->
                    val active = i == rowIndex && j == column
                    Surface(
                        selected = active,
                        onClick = { rowIndex = i; column = j },
                        modifier = Modifier.weight(1f).heightIn(min = 48.dp).semantics {
                            contentDescription = "${row.name} ${genders[j]} $form"
                        },
                        shape = MaterialTheme.shapes.small,
                        color = if (active) colors.primary else colors.surfaceContainer,
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            Text(form, fontFamily = ScriptureFamily, style = MaterialTheme.typography.titleMedium,
                                fontWeight = if (active) FontWeight.Bold else FontWeight.Normal)
                        }
                    }
                }
            }
        }
    }
    val row = rows[rowIndex]
    Column(Modifier.semantics { liveRegion = LiveRegionMode.Polite }, verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text("${row.forms(many)[column]} · ${row.name} · ${genders[column]}", style = MaterialTheme.typography.titleMedium)
        Text(row.hint)
        Text("Masculine example · ${row.noun(many)}", style = MaterialTheme.typography.bodyMedium)
        Text(row.example, fontFamily = ScriptureFamily)
        Text(row.english, style = MaterialTheme.typography.bodyMedium)
    }
}

@Composable
private fun ColumnScope.SpaceExplorer(terms: List<SpatialTerm>) {
    var index by rememberSaveable { mutableIntStateOf(0) }
    val term = terms[index]
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        terms.chunked(4).forEachIndexed { row, group ->
            Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                group.forEachIndexed { column, item ->
                    val i = row * 4 + column
                    FilterChip(
                        selected = index == i, onClick = { index = i }, modifier = Modifier.weight(1f),
                        label = { Text(item.greek, fontFamily = ScriptureFamily) },
                    )
                }
            }
        }
    }
    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { SpatialDiagram(term.id) }
    Text("${term.greek} · ${term.meaning}", style = MaterialTheme.typography.titleLarge)
    Text(term.phrase, style = MaterialTheme.typography.titleMedium, fontFamily = ScriptureFamily)
    Text(term.english)
    Text(term.hint, style = MaterialTheme.typography.bodyMedium)
}

@Composable
private fun FrequencyChart(list: FrequencyList, limit: Int) {
    var expanded by rememberSaveable(list.id) { mutableStateOf<String?>(null) }
    Text("Tap a word for its meaning and forms.", style = MaterialTheme.typography.labelLarge)
    val peak = list.words.first().count.toFloat()
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        list.words.take(limit).forEach { word ->
            val open = expanded == word.id
            Surface(
                onClick = { expanded = if (open) null else word.id },
                color = MaterialTheme.colorScheme.surfaceContainer, shape = MaterialTheme.shapes.medium,
            ) {
                Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                        Text(word.greek, Modifier.weight(1f), fontFamily = ScriptureFamily)
                        Text("%,d".format(word.count), style = MaterialTheme.typography.labelLarge)
                    }
                    Box(Modifier.fillMaxWidth(word.count / peak).height(6.dp)
                        .background(MaterialTheme.colorScheme.primary, MaterialTheme.shapes.small))
                    if (open) {
                        Text("${word.id} · ${word.meaning}")
                        Text(word.forms.joinToString(" · "), fontFamily = ScriptureFamily)
                    }
                }
            }
        }
    }
    Text("%,d tagged of %,d total word occurrences".format(list.tagged, list.total),
        style = MaterialTheme.typography.bodySmall)
}

@Composable
private fun GrammarPractice(
    prompts: List<GrammarPrompt>,
    spatial: Boolean,
    sentence: ParsingExample?,
    finish: () -> Unit,
) {
    val prefs = LocalContext.current.greekPrefs()
    var index by rememberSaveable { mutableIntStateOf(0) }
    var answer by rememberSaveable { mutableIntStateOf(-1) }
    var score by rememberSaveable { mutableIntStateOf(0) }
    key(index, answer) {
        Column(
            Modifier.verticalScroll(rememberScrollState()).padding(bottom = 20.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            val prompt = prompts.getOrNull(index)
            if (prompt == null) {
                LessonHeading(if (sentence == null) "Practice complete" else sentence.title)
                Text("$score of ${prompts.size} correct")
                if (sentence != null) {
                    Text(sentence.greek, fontFamily = ScriptureFamily, style = MaterialTheme.typography.titleLarge)
                    Text(sentence.english)
                }
                Button(onClick = finish, modifier = Modifier.fillMaxWidth()) { Text("Done") }
                return@Column
            }
            Text("Step ${index + 1} of ${prompts.size}", style = MaterialTheme.typography.labelLarge)
            LinearProgressIndicator(progress = { (index + 1f) / prompts.size }, modifier = Modifier.fillMaxWidth())
            when {
                spatial -> Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                    SpatialDiagram(prompt.word)
                }
                sentence != null -> {
                    val ranges = focusRanges(sentence.greek, prompt.word)
                    val highlighted = buildAnnotatedString {
                        append(sentence.greek)
                        for (range in ranges) addStyle(
                            SpanStyle(background = MaterialTheme.colorScheme.secondaryContainer, fontWeight = FontWeight.Bold),
                            range.first, range.last + 1,
                        )
                    }
                    Text(highlighted, fontFamily = ScriptureFamily, style = MaterialTheme.typography.titleLarge)
                    if (ranges.isEmpty()) Text(prompt.word, fontFamily = ScriptureFamily, style = MaterialTheme.typography.titleLarge)
                }
                else -> LessonHeading(prompt.word)
            }
            Text(prompt.question, style = MaterialTheme.typography.titleMedium)
            if (answer < 0) {
                prompt.choices.forEachIndexed { i, choice ->
                    OutlinedButton(
                        modifier = Modifier.fillMaxWidth(),
                        onClick = {
                            if (answer != -1) return@OutlinedButton
                            answer = i
                            val right = i == prompt.correct
                            if (right) score++
                            prompt.card?.let { id ->
                                val review = Review(prefs.getLong("due:$id", 0L), prefs.getInt("days:$id", 0))
                                    .grade(if (right) Grade.GOOD else Grade.AGAIN, System.currentTimeMillis())
                                prefs.recordStudy(StudyKind.CARD, id)
                                prefs.edit().putLong("due:$id", review.due).putInt("days:$id", review.days).apply()
                            }
                        },
                    ) { Text(choice, style = MaterialTheme.typography.titleMedium) }
                }
            } else {
                val right = answer == prompt.correct
                Surface(
                    modifier = Modifier.fillMaxWidth().semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
                    color = MaterialTheme.colorScheme.secondaryContainer, shape = MaterialTheme.shapes.large,
                ) {
                    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        Text(if (right) "Correct" else "Not quite", style = MaterialTheme.typography.titleMedium)
                        Text(prompt.choices[prompt.correct], fontWeight = FontWeight.SemiBold)
                        Text(prompt.why)
                        if (prompt.card != null) Text(
                            if (right) "Saved as Good in your cards." else "Saved as Again · Review in 10 minutes.",
                            style = MaterialTheme.typography.labelMedium,
                        )
                    }
                }
                Button(
                    onClick = { index++; answer = -1 }, modifier = Modifier.fillMaxWidth(),
                ) { Text(if (index == prompts.lastIndex) "Finish" else "Next") }
            }
        }
    }
}
