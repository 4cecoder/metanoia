package com.bytecats.metanoia.reader

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.automirrored.outlined.MenuBook
import androidx.compose.material.icons.outlined.CloudDownload
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material.icons.outlined.Palette
import androidx.compose.material.icons.outlined.RecordVoiceOver
import androidx.compose.material.icons.filled.Bookmark
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material.icons.outlined.StickyNote2
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.bytecats.metanoia.core.CoreAction
import com.bytecats.metanoia.core.CoreState
import com.bytecats.metanoia.core.CoreViewModel
import com.bytecats.metanoia.core.Job
import com.bytecats.metanoia.core.Passage
import com.bytecats.metanoia.core.Witnesses

// ---- Book → chapter picker -------------------------------------------------

/** Two steps: filterable books grouped by section, then a chapter grid. */
@Composable
fun BookPicker(books: List<BookEntry>, current: Passage, onClose: () -> Unit, onPick: (String, Int) -> Unit) {
    var chosen by rememberSaveable { mutableStateOf<String?>(null) }
    var filter by rememberSaveable { mutableStateOf("") }
    val book = books.firstOrNull { it.id == chosen }
    BackHandler(enabled = book != null) { chosen = null }

    Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
        Column(Modifier.fillMaxSize()) {
            Row(Modifier.fillMaxWidth().padding(4.dp), verticalAlignment = Alignment.CenterVertically) {
                IconButton(onClick = { if (book != null) chosen = null else onClose() }) {
                    Icon(if (book != null) Icons.AutoMirrored.Filled.ArrowBack else Icons.Outlined.Close, contentDescription = "Back")
                }
                Text(book?.title ?: "Books", style = MaterialTheme.typography.titleLarge, fontFamily = ScriptureFamily, fontWeight = FontWeight.SemiBold)
            }
            if (book == null) {
                OutlinedTextField(
                    value = filter,
                    onValueChange = { filter = it },
                    leadingIcon = { Icon(Icons.Outlined.Search, null) },
                    placeholder = { Text("Find a book") },
                    singleLine = true,
                    shape = RoundedCornerShape(16.dp),
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
                )
                val shown = books.filter { filter.isBlank() || it.title.contains(filter.trim(), ignoreCase = true) }
                LazyVerticalGrid(
                    columns = GridCells.Adaptive(150.dp),
                    contentPadding = PaddingValues(16.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    var section: String? = null
                    for (b in shown) {
                        if (b.section != section) {
                            section = b.section
                            item(key = "s-${b.section}", span = { GridItemSpan(maxLineSpan) }) {
                                Text(
                                    b.section.uppercase(),
                                    style = MaterialTheme.typography.labelMedium,
                                    color = MaterialTheme.colorScheme.primary,
                                    letterSpacing = 1.5.sp,
                                    modifier = Modifier.padding(top = 12.dp, bottom = 2.dp),
                                )
                            }
                        }
                        item(key = b.id) {
                            val here = b.id == current.book
                            Surface(
                                shape = RoundedCornerShape(14.dp),
                                color = if (here) MaterialTheme.colorScheme.secondaryContainer else MaterialTheme.colorScheme.surfaceContainer,
                                modifier = Modifier.clip(RoundedCornerShape(14.dp)).clickable {
                                    if (b.chapters == 1) onPick(b.id, 1) else chosen = b.id
                                },
                            ) {
                                Column(Modifier.padding(horizontal = 14.dp, vertical = 12.dp)) {
                                    Text(b.title, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                    Text("${b.chapters} ch", style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                }
                            }
                        }
                    }
                }
            } else {
                LazyVerticalGrid(
                    columns = GridCells.Adaptive(60.dp),
                    contentPadding = PaddingValues(16.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    items((1..book.chapters).toList(), key = { it }) { ch ->
                        val here = book.id == current.book && ch == current.chapter
                        Surface(
                            shape = RoundedCornerShape(14.dp),
                            color = if (here) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.surfaceContainer,
                            modifier = Modifier.aspectRatio(1f).clip(RoundedCornerShape(14.dp)).clickable { onPick(book.id, ch) },
                        ) {
                            Box(contentAlignment = Alignment.Center) {
                                Text(
                                    "$ch",
                                    fontSize = 18.sp,
                                    fontWeight = FontWeight.Medium,
                                    color = if (here) MaterialTheme.colorScheme.onPrimary else MaterialTheme.colorScheme.onSurface,
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

// ---- Search ----------------------------------------------------------------

@Composable
fun SearchScreen(core: CoreViewModel, state: CoreState, titles: Map<String, String>, open: (String) -> Unit) {
    var query by rememberSaveable { mutableStateOf(state.searchQuery) }
    // 0 = Smart (ref + FTS + auto-fuzzy), 1 = Fuzzy (~), 2 = Regex (/.../)
    var mode by rememberSaveable { mutableStateOf(0) }

    fun wireQuery(raw: String, m: Int): String {
        val t = raw.trim()
        if (t.isEmpty()) return ""
        return when (m) {
            1 -> if (t.startsWith("~")) t else "~$t"
            2 -> if (t.startsWith("/") || t.startsWith("re:")) t else "/$t/"
            else -> t
        }
    }

    fun dispatchSearch(raw: String, m: Int, submit: Boolean = false) {
        val w = wireQuery(raw, m)
        core.dispatch(CoreAction.setSearchQuery(w))
        if (submit && w.isNotEmpty()) core.dispatch(CoreAction.submitSearch())
    }

    Column(Modifier.fillMaxSize()) {
        PageTitle("Search")
        OutlinedTextField(
            value = query,
            onValueChange = { query = it; dispatchSearch(it, mode) },
            leadingIcon = { Icon(Icons.Outlined.Search, null) },
            trailingIcon = {
                if (query.isNotEmpty()) IconButton(onClick = { query = ""; core.dispatch(CoreAction.clearSearch()) }) {
                    Icon(Icons.Outlined.Close, "Clear")
                }
            },
            placeholder = {
                Text(
                    when (mode) {
                        1 -> "Fuzzy: logos, beggining, θεοσ…"
                        2 -> "Regex: λογ.*θεο, word|light…"
                        else -> "John 3:16, λόγος, logos, /regex/…"
                    },
                )
            },
            singleLine = true,
            shape = RoundedCornerShape(16.dp),
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
            keyboardActions = KeyboardActions(onSearch = { dispatchSearch(query, mode, submit = true) }),
            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
        )
        SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp)) {
            listOf("Smart", "Fuzzy ~", "Regex /…/").forEachIndexed { i, label ->
                SegmentedButton(
                    selected = mode == i,
                    onClick = {
                        mode = i
                        if (query.isNotBlank()) dispatchSearch(query, i, submit = true)
                    },
                    shape = SegmentedButtonDefaults.itemShape(i, 3),
                ) { Text(label) }
            }
        }
        when (val job = state.search) {
            is Job.Ready -> {
                Text(
                    "${job.value.size} results",
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(horizontal = 20.dp, vertical = 4.dp),
                )
                LazyColumn(contentPadding = PaddingValues(horizontal = 16.dp, vertical = 4.dp)) {
                    itemsIndexed(job.value) { i, hit ->
                        ListCard(
                            title = ref(titles, hit.passage.book, hit.passage.chapter, hit.passage.verse),
                            body = hit.text,
                            onClick = { open(CoreAction.openSearchHit(i)) },
                        )
                    }
                }
            }
            is Job.Loading -> Centered { CircularProgressIndicator() }
            is Job.Failed -> Centered { Text("Search failed: ${job.message}") }
            else -> Column(
                Modifier.fillMaxSize().padding(horizontal = 20.dp, vertical = 20.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Text(
                    "Search Greek & English by reference, fuzzy typo, quoted phrase, exclusion (-word), or regex.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
                ) {
                    listOf("John 3:16", "~logos", "/λογ.*θεο/").forEach { ex ->
                        androidx.compose.material3.AssistChip(
                            onClick = {
                                query = ex
                                mode = when {
                                    ex.startsWith("~") -> 1
                                    ex.startsWith("/") -> 2
                                    else -> 0
                                }
                                dispatchSearch(ex, mode, submit = true)
                            },
                            label = { Text(ex) },
                        )
                    }
                }
            }
        }
    }
}

// ---- Library ---------------------------------------------------------------

@Composable
fun LibraryScreen(state: CoreState, titles: Map<String, String>, open: (String) -> Unit) {
    var tab by rememberSaveable { mutableStateOf(0) }
    var grammar by rememberSaveable { mutableStateOf(false) }
    if (grammar) {
        GreekSchool { grammar = false }
        return
    }
    val version = state.passage.version
    fun goto(book: String, chapter: Int, verse: Int) =
        open(CoreAction.openVerse(Passage(version, book, chapter, verse), verse))

    Column(Modifier.fillMaxSize()) {
        PageTitle("Library")
        HubRow(Icons.AutoMirrored.Outlined.MenuBook, "Greek Grammar", "Lessons and practice from Scripture", last = true) {
            grammar = true
        }
        SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().padding(horizontal = 16.dp)) {
            listOf("Bookmarks", "Highlights", "Notes").forEachIndexed { i, label ->
                SegmentedButton(selected = tab == i, onClick = { tab = i }, shape = SegmentedButtonDefaults.itemShape(i, 3)) { Text(label) }
            }
        }
        Spacer(Modifier.size(8.dp))
        val lib = state.library
        when (tab) {
            0, 1 -> when (lib) {
                is Job.Ready -> if (tab == 0) {
                    val items = lib.value.bookmarks
                    if (items.isEmpty()) Empty("No bookmarks yet. Tap a verse, then Bookmark.") else
                        LazyColumn(contentPadding = PaddingValues(horizontal = 16.dp)) {
                            items(items, key = { it.id }) { b ->
                                ListCard(ref(titles, b.book, b.chapter, b.verse), b.note, leading = { Icon(Icons.Filled.Bookmark, null, tint = MaterialTheme.colorScheme.tertiary) }) {
                                    goto(b.book, b.chapter, b.verse)
                                }
                            }
                        }
                } else {
                    val items = lib.value.highlights
                    if (items.isEmpty()) Empty("No highlights yet. Tap a verse and pick a colour.") else
                        LazyColumn(contentPadding = PaddingValues(horizontal = 16.dp)) {
                            items(items, key = { "${it.book}:${it.chapter}:${it.verse}" }) { h ->
                                ListCard(ref(titles, h.book, h.chapter, h.verse), null, leading = {
                                    Box(Modifier.size(14.dp).clip(RoundedCornerShape(7.dp)).background(highlightColor(h.color) ?: Color.Gray))
                                }) { goto(h.book, h.chapter, h.verse) }
                            }
                        }
                }
                is Job.Failed -> Empty("Could not load: ${lib.message}")
                else -> Centered { CircularProgressIndicator() }
            }
            else -> when (val notes = state.notesList) {
                is Job.Ready -> if (notes.value.isEmpty()) Empty("No notes yet. Tap a verse, then Note.") else
                    LazyColumn(contentPadding = PaddingValues(horizontal = 16.dp)) {
                        items(notes.value, key = { it.id }) { n ->
                            ListCard(ref(titles, n.book, n.chapter, n.verse), n.content, leading = {
                                Icon(Icons.Outlined.StickyNote2, null, tint = MaterialTheme.colorScheme.secondary)
                            }) { open(CoreAction.openNote(n.id)) }
                        }
                    }
                is Job.Failed -> Empty("Could not load: ${notes.message}")
                else -> Centered { CircularProgressIndicator() }
            }
        }
    }
}

// ---- Settings --------------------------------------------------------------

@Composable
fun SettingsScreen(core: CoreViewModel, state: CoreState, titles: Map<String, String>, speaker: PlatformSpeaker?) {
    val s = state.settings
    fun set(vararg f: Pair<String, Any?>) = core.dispatch(CoreAction.updateSettings(*f))
    var page by rememberSaveable { mutableStateOf<String?>(null) }
    BackHandler(enabled = page != null) { page = null }

    androidx.compose.animation.AnimatedContent(targetState = page, label = "settings") { current ->
        when (current) {
            null -> Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(bottom = 24.dp)) {
                PageTitle("Settings")
                UpdateCard(core, state)
                StatsCard(state, titles)
                Surface(
                    shape = RoundedCornerShape(20.dp),
                    color = MaterialTheme.colorScheme.surfaceContainer,
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                ) {
                    Column {
                        val themeLabel = when (s.themeMode) { "dark" -> "Night"; "light" -> "Day"; else -> "Auto" }
                        HubRow(Icons.Outlined.Palette, "Appearance", "$themeLabel · Greek ${s.ancientFontSize} · English ${s.englishFontSize}") { page = "appearance" }
                        val narrationMode = if (s.useNativeTts) "System" else "Qwen3 (${s.selectedVoice})"
                        HubRow(Icons.Outlined.RecordVoiceOver, "Narration & Voices", "$narrationMode · ${"%.2f".format(s.speechSpeed)}× · Voice Studio & Models") { page = "narration" }
                        HubRow(Icons.AutoMirrored.Outlined.MenuBook, "Text", "${witnessLabel(state.passage.version)}" + if (s.parallel) " · parallel" else "") { page = "text" }
                        HubRow(Icons.Outlined.Info, "About", "Metanoia ${com.bytecats.metanoia.BuildConfig.VERSION_NAME.substringBefore("-g")}", last = true) { page = "about" }
                    }
                }
            }
            else -> Column(Modifier.fillMaxSize()) {
                Row(Modifier.fillMaxWidth().padding(4.dp), verticalAlignment = Alignment.CenterVertically) {
                    IconButton(onClick = { page = null }) { Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = "Back") }
                    val pageTitle = when (current) {
                        "narration" -> "Narration & Voices"
                        "downloads" -> "Voice Studio & Models"
                        else -> current.replaceFirstChar { it.uppercase() }
                    }
                    Text(
                        pageTitle,
                        fontFamily = ScriptureFamily, fontSize = 22.sp, fontWeight = FontWeight.SemiBold,
                    )
                }
                Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp).padding(bottom = 24.dp)) {
                    when (current) {
                        "appearance" -> {
                            Text("Theme", style = MaterialTheme.typography.bodyMedium)
                            SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().padding(top = 6.dp)) {
                                val modes = listOf("system" to "Auto", "dark" to "Night", "light" to "Day")
                                modes.forEachIndexed { i, (id, label) ->
                                    val selected = s.themeMode == id || (i == 0 && s.themeMode !in modes.map { it.first })
                                    SegmentedButton(selected = selected, onClick = { set("theme_mode" to id) }, shape = SegmentedButtonDefaults.itemShape(i, modes.size)) { Text(label) }
                                }
                            }
                            FontSlider("Greek text size", s.ancientFontSize) { set("ancient_font_size" to it) }
                            FontSlider("English text size", s.englishFontSize) { set("english_font_size" to it) }
                            Toggle("Verse numbers", s.showVerseNumbers) { set("show_verse_numbers" to it) }
                        }
                        "narration" -> NarrationSettings(core, s, speaker, onOpenStudio = { page = "downloads" }) { f -> set(*f) }
                        "downloads" -> DownloadManagerPage(core, s) { f -> set(*f) }
                        "text" -> {
                            Text("Primary text", style = MaterialTheme.typography.bodyMedium)
                            SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().padding(top = 6.dp)) {
                                val ws = listOf(Witnesses.GREEK_BIBLE, Witnesses.ENGLISH_BIBLE)
                                ws.forEachIndexed { i, w ->
                                    SegmentedButton(
                                        selected = state.passage.version == w,
                                        onClick = {
                                            set("primary_witness" to w)
                                            val p = state.passage
                                            core.dispatch(CoreAction.navigate(Passage(w, p.book, p.chapter, null)))
                                        },
                                        shape = SegmentedButtonDefaults.itemShape(i, ws.size),
                                    ) { Text(witnessLabel(w)) }
                                }
                            }
                            Toggle("Parallel text under each verse", s.parallel) { on ->
                                val other = if (state.passage.version == Witnesses.GREEK_BIBLE) Witnesses.ENGLISH_BIBLE else Witnesses.GREEK_BIBLE
                                set("parallel" to on, "parallel_witness" to other)
                            }
                            Text(
                                "Greek Bible: Swete's Septuagint where installed, otherwise Brenton's English for the Old Testament; the Byzantine text (RP2018) for the New Testament.",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.padding(top = 12.dp),
                            )
                        }
                        else -> {
                            Text("Metanoia ${com.bytecats.metanoia.BuildConfig.VERSION_NAME}", style = MaterialTheme.typography.bodyLarge)
                            Text(
                                "A Septuagint-first Greek Bible. Texts: Robinson-Pierpont Byzantine (CC0), World English Bible and Brenton's Septuagint (public domain), Strong's Greek dictionary (CC BY-SA).",
                                style = MaterialTheme.typography.bodyMedium,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.padding(top = 8.dp),
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun HubRow(icon: androidx.compose.ui.graphics.vector.ImageVector, title: String, summary: String, last: Boolean = false, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 16.dp, vertical = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, contentDescription = null, tint = MaterialTheme.colorScheme.primary)
        Column(Modifier.weight(1f).padding(start = 16.dp)) {
            Text(title, style = MaterialTheme.typography.bodyLarge, fontWeight = FontWeight.Medium)
            Text(summary, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, contentDescription = null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
    }
    if (!last) androidx.compose.material3.HorizontalDivider(Modifier.padding(start = 56.dp), color = MaterialTheme.colorScheme.outlineVariant)
}

@Composable
private fun NarrationSettings(
    core: CoreViewModel,
    s: com.bytecats.metanoia.core.Settings,
    speaker: PlatformSpeaker?,
    onOpenStudio: () -> Unit,
    set: (Array<Pair<String, Any?>>) -> Unit,
) {
    CustomTtsControls(core, s, onOpenStudio, set)
    if (!s.useNativeTts) {
        return
    }
    var voices by remember { mutableStateOf<List<PlatformSpeaker.VoiceChoice>>(emptyList()) }
    androidx.compose.runtime.LaunchedEffect(speaker) {
        // The engine binds asynchronously; poll briefly until it lists its voices.
        repeat(20) {
            voices = speaker?.voices().orEmpty()
            if (voices.isNotEmpty()) return@LaunchedEffect
            kotlinx.coroutines.delay(500)
        }
    }
    var showAll by rememberSaveable { mutableStateOf(false) }
    SliderRow("Speed", s.speechSpeed, 0.5f..2f, "%.2f×") { set(arrayOf("speech_speed" to it)) }
    SliderRow("Pitch", s.speechPitch, 0.5f..1.5f, "%.2f") { set(arrayOf("speech_pitch" to it)) }
    Text("System Voices", style = MaterialTheme.typography.bodyMedium, modifier = Modifier.padding(top = 12.dp, bottom = 4.dp))
    if (voices.isEmpty()) {
        Text("Loading voices…", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
    val shown = if (showAll) voices else voices.filter { it.name == s.selectedVoice }.ifEmpty { voices.take(1) } + voices.filter { it.name != s.selectedVoice }.take(4)
    shown.distinct().forEach { v ->
        val chosen = v.name == s.selectedVoice
        Row(
            Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp))
                .clickable { set(arrayOf("selected_voice" to v.name)); speaker?.preview(v.name, v.greek) }
                .padding(vertical = 10.dp, horizontal = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            androidx.compose.material3.RadioButton(selected = chosen, onClick = null)
            Text(v.label, Modifier.padding(start = 8.dp).weight(1f))
            androidx.compose.material3.TextButton(onClick = { speaker?.preview(v.name, v.greek) }) { Text("Play") }
        }
    }
    if (voices.size > 5) {
        androidx.compose.material3.TextButton(onClick = { showAll = !showAll }) { Text(if (showAll) "Fewer voices" else "All ${voices.size} voices") }
    }
}

@Composable
private fun SliderRow(label: String, value: Float, range: ClosedFloatingPointRange<Float>, format: String, onChange: (Float) -> Unit) {
    var v by remember(value) { mutableFloatStateOf(value) }
    Row(Modifier.fillMaxWidth().padding(top = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(label, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
        Text(format.format(v), style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
    Slider(value = v, onValueChange = { v = it }, onValueChangeFinished = { onChange((v * 20).toInt() / 20f) }, valueRange = range)
}

@Composable
private fun StatsCard(state: CoreState, titles: Map<String, String>) {
    val stats = (state.stats as? Job.Ready)?.value ?: return
    Surface(
        shape = RoundedCornerShape(20.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
    ) {
        Column(Modifier.padding(16.dp)) {
            Text("Your reading", style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.primary)
            Row(Modifier.fillMaxWidth().padding(top = 12.dp), horizontalArrangement = Arrangement.SpaceBetween) {
                Stat("${stats.currentStreakDays}", "day streak")
                Stat("${stats.chaptersRead}", "chapters")
                Stat("${stats.booksRead}", "books")
                Stat("${stats.readsLast7Days}", "this week")
            }
            GreekStatsSummary()
            stats.mostReadBooks.firstOrNull()?.let {
                Text(
                    "Most read: ${titles[it.book] ?: it.book}",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(top = 12.dp),
                )
            }
        }
    }
}

@Composable
private fun Stat(value: String, label: String) {
    Column(horizontalAlignment = Alignment.CenterHorizontally) {
        Text(value, fontSize = 24.sp, fontWeight = FontWeight.SemiBold, fontFamily = ScriptureFamily)
        Text(label, style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
private fun FontSlider(label: String, value: Int, onChange: (Int) -> Unit) {
    var v by remember(value) { mutableFloatStateOf(value.toFloat()) }
    Row(Modifier.fillMaxWidth().padding(top = 12.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(label, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
        Text("${v.toInt()}", fontFamily = ScriptureFamily, fontSize = v.coerceAtMost(28f).sp)
    }
    Slider(value = v, onValueChange = { v = it }, onValueChangeFinished = { onChange(v.toInt()) }, valueRange = 14f..36f, steps = 21)
}

@Composable
private fun Toggle(label: String, value: Boolean, onChange: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).clickable { onChange(!value) }.padding(vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(label, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
        Switch(checked = value, onCheckedChange = onChange)
    }
}

@Composable
private fun Section(title: String, content: @Composable () -> Unit) {
    Surface(
        shape = RoundedCornerShape(20.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
    ) {
        Column(Modifier.padding(16.dp)) {
            Text(title, style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.primary, modifier = Modifier.padding(bottom = 8.dp))
            content()
        }
    }
}

// ---- Shared ----------------------------------------------------------------

@Composable
fun PageTitle(text: String) {
    Text(
        text,
        fontFamily = ScriptureFamily,
        fontSize = 28.sp,
        fontWeight = FontWeight.SemiBold,
        modifier = Modifier.padding(start = 20.dp, end = 20.dp, top = 16.dp, bottom = 12.dp),
    )
}

@Composable
private fun Empty(text: String) = Centered {
    Text(text, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(32.dp))
}

@Composable
private fun ListCard(title: String, body: String?, leading: (@Composable () -> Unit)? = null, onClick: () -> Unit) {
    Surface(
        shape = RoundedCornerShape(16.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        modifier = Modifier.fillMaxWidth().padding(vertical = 4.dp).clip(RoundedCornerShape(16.dp)).clickable(onClick = onClick),
    ) {
        Row(Modifier.padding(14.dp), verticalAlignment = Alignment.Top) {
            if (leading != null) {
                Box(Modifier.padding(end = 12.dp, top = 2.dp)) { leading() }
            }
            Column(Modifier.weight(1f)) {
                Text(title, fontWeight = FontWeight.SemiBold)
                if (!body.isNullOrBlank()) {
                    Text(body, fontFamily = ScriptureFamily, maxLines = 3, overflow = TextOverflow.Ellipsis, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(top = 2.dp))
                }
            }
        }
    }
}
