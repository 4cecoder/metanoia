package com.bytecats.metanoia.reader

import android.speech.tts.TextToSpeech
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.SportsEsports
import androidx.compose.material.icons.automirrored.outlined.VolumeUp
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import java.time.LocalDate
import java.util.Locale
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

private enum class CardPage { HOME, ALPHABET, WORDS, ANIMALS, ANIMAL_MENU, ANIMAL_GAME, DUE, SEARCH, DAILY, GAME }

@Composable
internal fun GreekCards(openDaily: Boolean = false, close: () -> Unit) {
    val context = LocalContext.current.applicationContext
    val prefs = remember { context.greekPrefs() }
    var cards by remember { mutableStateOf<List<GreekCard>?>(null) }
    var daily by remember { mutableStateOf<List<DailyVerse>>(emptyList()) }
    var reviews by remember { mutableStateOf(emptyMap<String, Review>()) }
    var page by rememberSaveable { mutableStateOf(if (openDaily) CardPage.DAILY else CardPage.HOME) }
    var selected by rememberSaveable { mutableStateOf<String?>(null) }
    var query by rememberSaveable { mutableStateOf("") }
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(context) {
        val (deck, verses, saved) = withContext(Dispatchers.IO) {
            val deck = context.assets.open("greek_cards.json").bufferedReader().use { GreekCard.parse(it.readText()) }
            val verses = context.assets.open("greek_daily.json").bufferedReader().use { DailyVerse.parse(it.readText()) }
            val saved = deck.mapNotNull { card ->
                val due = prefs.getLong("due:${card.id}", 0L)
                if (due == 0L) null else card.id to Review(due, prefs.getInt("days:${card.id}", 0))
            }.toMap()
            Triple(deck, verses, saved)
        }
        daily = verses
        reviews = saved
        cards = deck
        while (true) {
            delay(60_000)
            now = System.currentTimeMillis()
        }
    }
    fun back() {
        when {
            selected != null && page == CardPage.SEARCH -> selected = null
            page == CardPage.ANIMAL_GAME || page == CardPage.ANIMALS -> {
                page = CardPage.ANIMAL_MENU
                selected = null
            }
            page != CardPage.HOME -> {
                page = CardPage.HOME
                selected = null
            }
            else -> close()
        }
    }
    BackHandler { back() }
    Column(Modifier.fillMaxSize()) {
        TextButton(onClick = { back() }) {
            Text(when {
                selected != null && page == CardPage.SEARCH -> "Back to search"
                page == CardPage.ANIMAL_GAME || page == CardPage.ANIMALS -> "Animals"
                page != CardPage.HOME -> "All cards"
                openDaily -> "Close"
                else -> "Back to course"
            })
        }
        val deck = cards
        if (deck == null) {
            Centered { CircularProgressIndicator() }
            return@Column
        }
        val alphabet = remember(deck) { deck.filter { it.letter } }
        val words = remember(deck) { deck.filterNot { it.letter } }
        val animals = remember(deck) { GreekAnimal.deck(deck) }
        fun record(card: GreekCard, result: Review) {
            prefs.recordStudy(StudyKind.CARD, card.id)
            prefs.edit().putLong("due:${card.id}", result.due)
                .putInt("days:${card.id}", result.days).apply()
            reviews = reviews + (card.id to result)
            now = System.currentTimeMillis()
        }
        val due = remember(reviews, now) {
            deck.filter { card -> reviews[card.id]?.due?.let { it <= now } == true }.sortedBy { reviews[it.id]?.due }
        }
        if (page == CardPage.SEARCH && selected == null) {
            OutlinedTextField(
                value = query, onValueChange = { query = it }, singleLine = true,
                modifier = Modifier.fillMaxWidth(), label = { Text("Greek, English or Strong’s number") },
            )
            val searchTerm = query
            val results by produceState(emptyList<GreekCard>(), searchTerm) {
                value = withContext(Dispatchers.Default) { GreekCard.search(deck, searchTerm) }
            }
            if (results.isEmpty() && query.isNotBlank()) Text("No matching cards.")
            LazyColumn {
                items(results, key = { it.id }) { card ->
                    TextButton(onClick = { selected = card.id }, modifier = Modifier.fillMaxWidth()) {
                        Text("${card.greek} · ${card.id}", style = MaterialTheme.typography.titleMedium)
                    }
                }
            }
            return@Column
        }
        // Share one engine across a study session. Rebinding the system service for each
        // card would make short pronunciation prompts feel unresponsive.
        val pronunciation = rememberGreekVoice()
        if (page == CardPage.GAME || page == CardPage.ANIMAL_GAME) {
            val pool = if (page == CardPage.ANIMAL_GAME) animals else words
            GreekWordGame(pool, reviews, pronunciation, ::record)
            return@Column
        }
        key(page, selected) {
            Column(
                Modifier.verticalScroll(rememberScrollState()).padding(bottom = 24.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                when (page) {
                    CardPage.HOME -> {
                        LessonHeading("Study cards")
                        Text("${reviews.size} studied · ${due.size} due")
                        Button(onClick = { page = CardPage.GAME }, modifier = Modifier.fillMaxWidth()) {
                            Icon(Icons.Outlined.SportsEsports, null)
                            Spacer(Modifier.width(8.dp))
                            Text("Play 5 words")
                        }
                        OutlinedButton(
                            onClick = { page = CardPage.DUE }, enabled = due.isNotEmpty(),
                            modifier = Modifier.fillMaxWidth(),
                        ) { Text("Review due cards") }
                        PathRow("Word & verse of the day", false) { page = CardPage.DAILY }
                        for ((label, group, mode) in listOf(
                            Triple("Alphabet", alphabet, CardPage.ALPHABET),
                            Triple("Animals", animals, CardPage.ANIMAL_MENU),
                            Triple("Strong’s Greek", words, CardPage.WORDS),
                        )) {
                            val count = group.count { it.id in reviews }
                            PathRow(
                                label, count == group.size, "$count/${group.size}",
                                leading = if (mode == CardPage.ANIMAL_MENU) {
                                    { AnimalPortrait(GreekAnimal.LION, 38.dp, describe = false) }
                                } else null,
                            ) {
                                if (mode != CardPage.ANIMAL_MENU) {
                                    selected = group.firstOrNull { it.id !in reviews }?.id ?: group.first().id
                                }
                                page = mode
                            }
                        }
                        OutlinedButton(onClick = { page = CardPage.SEARCH }, modifier = Modifier.fillMaxWidth()) {
                            Icon(Icons.Outlined.Search, null)
                            Spacer(Modifier.width(8.dp))
                            Text("Search cards")
                        }
                        ReminderSetting()
                    }
                    CardPage.ANIMAL_MENU -> {
                        LessonHeading("Animals")
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceEvenly) {
                            GreekAnimal.entries.forEach { AnimalPortrait(it, 46.dp) }
                        }
                        Text("${animals.count { it.id in reviews }} of ${animals.size} studied")
                        Button(onClick = { page = CardPage.ANIMAL_GAME }, modifier = Modifier.fillMaxWidth()) {
                            Icon(Icons.Outlined.SportsEsports, null)
                            Spacer(Modifier.width(8.dp))
                            Text("Play 5 animals")
                        }
                        OutlinedButton(onClick = {
                            selected = animals.firstOrNull { it.id !in reviews }?.id ?: animals.first().id
                            page = CardPage.ANIMALS
                        }, modifier = Modifier.fillMaxWidth()) { Text("Study animal cards") }
                        Text(CREDIT, style = MaterialTheme.typography.labelSmall)
                    }
                    CardPage.DAILY -> {
                        val day = LocalDate.now().toEpochDay()
                        val word = words.daily(day)
                        val verse = daily.daily(day)
                        Text("Word of the day · ${word.id}", style = MaterialTheme.typography.labelLarge)
                        LessonHeading(word.greek)
                        Text(word.reading)
                        Text(word.meaning)
                        pronunciation(word)
                        HorizontalDivider()
                        Text("Verse of the day · ${verse.reference}", style = MaterialTheme.typography.labelLarge)
                        Text(verse.passage, style = MaterialTheme.typography.titleLarge, fontFamily = ScriptureFamily)
                        Text(verse.translation)
                        Text(CREDIT, style = MaterialTheme.typography.labelSmall)
                    }
                    else -> {
                        val group = when (page) {
                            CardPage.ALPHABET -> alphabet
                            CardPage.WORDS -> words
                            CardPage.ANIMALS -> animals
                            CardPage.DUE -> due
                            else -> deck
                        }
                        val index = group.indexOfFirst { it.id == selected }.coerceAtLeast(0)
                        val card = group.getOrNull(index)
                        if (card == null) {
                            LessonHeading("Review complete")
                            Text("Come back when more cards are due.")
                        } else key(card.id) {
                            StudyCard(card, reviews[card.id] ?: Review(0, 0), pronunciation) { result ->
                                record(card, result)
                                selected = when (page) {
                                    CardPage.DUE, CardPage.SEARCH -> null
                                    else -> group.getOrNull(index + 1)?.id
                                }
                                if (selected == null && page in listOf(CardPage.ALPHABET, CardPage.WORDS, CardPage.ANIMALS)) {
                                    page = if (page == CardPage.ANIMALS) CardPage.ANIMAL_MENU else CardPage.HOME
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

internal const val CREDIT = "Strong’s · Open Scriptures, CC BY-SA 4.0"

@Composable
private fun StudyCard(
    card: GreekCard,
    schedule: Review,
    pronunciation: @Composable (GreekCard) -> Unit,
    grade: (Review) -> Unit,
) {
    var revealed by rememberSaveable(card.id) { mutableStateOf(false) }
    Text(if (card.letter) "Letter ${card.id.drop(1)} of 24" else "Strong’s ${card.id}")
    Surface(shape = MaterialTheme.shapes.large, color = MaterialTheme.colorScheme.secondaryContainer) {
        Column(
            Modifier.fillMaxWidth().padding(20.dp), horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            if (revealed) GreekAnimal.entries.firstOrNull { it.id == card.id }?.let { AnimalPortrait(it) }
            Text(card.greek, style = MaterialTheme.typography.displaySmall, fontFamily = ScriptureFamily)
            pronunciation(card)
        }
    }
    if (!revealed) {
        Button(onClick = { revealed = true }, modifier = Modifier.fillMaxWidth()) { Text("Reveal") }
    } else {
        Text(card.reading, style = MaterialTheme.typography.titleMedium)
        if (card.letter) LetterExample(card) else Text(card.quizMeaning)
        Text(card.hint, style = MaterialTheme.typography.bodyMedium)
        Text("When should this return?", style = MaterialTheme.typography.labelLarge)
        Grade.entries.chunked(2).forEach { pair ->
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                pair.forEach { rating ->
                    val days = schedule.grade(rating, 0).days
                    val interval = if (days == 0) "10 min" else if (days == 1) "1 day" else "$days days"
                    OutlinedButton(
                        onClick = { grade(schedule.grade(rating, System.currentTimeMillis())) },
                        modifier = Modifier.weight(1f),
                    ) { Text("${rating.label} · $interval") }
                }
            }
        }
    }
    if (!card.letter) Text(CREDIT, style = MaterialTheme.typography.labelSmall)
}

@Composable
private fun rememberGreekVoice(): @Composable (GreekCard) -> Unit {
    val context = LocalContext.current.applicationContext
    var engine by remember { mutableStateOf<TextToSpeech?>(null) }
    var status by remember { mutableStateOf<Int?>(null) }
    var ready by remember { mutableStateOf<Boolean?>(null) }
    DisposableEffect(context) {
        val tts = TextToSpeech(context) { status = it }
        engine = tts
        onDispose { tts.stop(); tts.shutdown() }
    }
    LaunchedEffect(engine, status) {
        val tts = engine ?: return@LaunchedEffect
        if (status == null) return@LaunchedEffect
        ready = status == TextToSpeech.SUCCESS && tts.setLanguage(Locale.forLanguageTag("el-GR")) >= 0
    }
    return { card ->
        TextButton(
            enabled = ready == true,
            onClick = {
                if (engine?.speak(card.spoken, TextToSpeech.QUEUE_FLUSH, null, card.id) == TextToSpeech.ERROR) {
                    ready = false
                }
            },
        ) {
            Icon(Icons.AutoMirrored.Outlined.VolumeUp, null)
            Spacer(Modifier.width(8.dp))
            Text(if (ready == false) "Modern Greek voice unavailable" else "Listen · Modern Greek")
        }
    }
}
