package com.bytecats.metanoia.reader

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowLeft
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Bookmark
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Stop
import androidx.compose.material.icons.outlined.Headphones
import androidx.compose.material.icons.outlined.StickyNote2
import androidx.compose.material.icons.outlined.ViewAgenda
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconToggleButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Close
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.style.BaselineShift
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.bytecats.metanoia.core.ChapterAnnotations
import com.bytecats.metanoia.core.ChapterBlock
import com.bytecats.metanoia.core.CoreAction
import com.bytecats.metanoia.core.CoreState
import com.bytecats.metanoia.core.CoreViewModel
import com.bytecats.metanoia.core.Job
import com.bytecats.metanoia.core.Passage
import com.bytecats.metanoia.core.TtsStatus
import com.bytecats.metanoia.core.Verse
import com.bytecats.metanoia.core.Witnesses
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.distinctUntilChanged

/** One row of the continuous reader: a chapter heading, a verse, or a loading/empty marker. */
private sealed interface Row {
    val key: String
    val block: Passage

    data class Heading(val p: Passage) : Row {
        override val key = "h:${p.book}:${p.chapter}"
        override val block = p
    }

    data class VerseRow(val p: Passage, val verse: Verse, val parallel: String?, val current: Boolean) : Row {
        override val key = "v:${p.book}:${p.chapter}:${verse.number}"
        override val block = p
    }

    data class Fallback(val p: Passage) : Row {
        override val key = "f:${p.book}:${p.chapter}"
        override val block = p
    }

    data class Status(val p: Passage, val text: String?) : Row {
        override val key = "s:${p.book}:${p.chapter}"
        override val block = p
    }
}

internal fun samePlace(a: Passage, b: Passage) = a.book == b.book && a.chapter == b.chapter

/** Logos-style multi-session Bible reading tab strip: hop between passages and open new tabs. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun ReadingSessionsBar(
    core: CoreViewModel,
    titles: Map<String, String>,
    onNewSessionPick: () -> Unit,
) {
    val tabs by core.tabs.collectAsState()
    val sessions = tabs.entries
    val activeIdx = tabs.active

    Row(
        modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            modifier = Modifier.weight(1f).horizontalScroll(rememberScrollState()),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            sessions.forEachIndexed { idx, p ->
                val selected = idx == activeIdx
                val label = ref(titles, p.book, p.chapter, p.verse) + " · " + witnessLabel(p.version)
                val requester = remember { BringIntoViewRequester() }
                LaunchedEffect(selected, activeIdx, sessions.size) {
                    if (selected) requester.bringIntoView()
                }
                FilterChip(
                    modifier = Modifier.bringIntoViewRequester(requester),
                    selected = selected,
                    onClick = { core.selectTab(idx) },
                    label = {
                        Text(
                            label,
                            style = MaterialTheme.typography.labelMedium,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    },
                )
            }
        }
        // A nested clickable close icon expands its touch target into the tab
        // label on small screens. Keep destructive actions outside the strip.
        if (sessions.size > 1) {
            val current = tabs.current
            val label = ref(titles, current.book, current.chapter, current.verse)
            IconButton(onClick = { core.closeSelectedTab(tabs) }) {
                Icon(Icons.Filled.Close, contentDescription = "Close $label")
            }
        }
        Surface(
            shape = RoundedCornerShape(8.dp),
            color = MaterialTheme.colorScheme.surfaceVariant,
            modifier = Modifier.height(48.dp).clickable(onClick = onNewSessionPick),
        ) {
            Row(
                modifier = Modifier.padding(horizontal = 8.dp, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(Icons.Filled.Add, contentDescription = "New reading session", modifier = Modifier.size(16.dp))
                Spacer(Modifier.width(2.dp))
                Text("Tab", style = MaterialTheme.typography.labelSmall)
            }
        }
    }
}

internal fun witnessLabel(id: String): String = when (id) {
    Witnesses.GREEK_BIBLE -> "Greek"
    Witnesses.ENGLISH_BIBLE -> "English"
    else -> id
}

internal fun ref(titles: Map<String, String>, book: String, chapter: Int, verse: Int? = null) =
    "${titles[book] ?: book} $chapter" + (verse?.let { ":$it" } ?: "")

/** True when the chapter is in Greek script (the composite falls back to English when a Greek witness is missing). */
internal fun looksGreek(verses: List<Verse>): Boolean {
    val sample = verses.take(3).joinToString(" ") { it.text }
    val greek = sample.count { it in '\u0370'..'\u03FF' || it in '\u1F00'..'\u1FFF' }
    val latin = sample.count { it in 'a'..'z' || it in 'A'..'Z' }
    return greek >= latin
}

private fun rows(state: CoreState): List<Row> {
    val current = ChapterBlock(state.passage, state.chapter, state.parallel)
    val blocks = state.reader.before + current + state.reader.after
    val out = ArrayList<Row>()
    for (b in blocks) {
        val isCurrent = samePlace(b.passage, state.passage)
        out += Row.Heading(b.passage)
        when (val v = b.verses) {
            is Job.Ready -> if (v.value.isEmpty()) {
                out += Row.Status(b.passage, "Not in the ${witnessLabel(state.passage.version)} Bible")
            } else {
                if (state.passage.version == Witnesses.GREEK_BIBLE && !looksGreek(v.value)) out += Row.Fallback(b.passage)
                val par = (b.parallel as? Job.Ready)?.value?.associate { it.number to it.text }
                v.value.forEach { out += Row.VerseRow(b.passage, it, par?.get(it.number), isCurrent) }
            }
            is Job.Failed -> out += Row.Status(b.passage, "Could not load: ${v.message}")
            else -> out += Row.Status(b.passage, null)
        }
    }
    return out
}

private enum class PickDestination { CURRENT_TAB, NEW_TAB }

@Composable
fun ReadScreen(core: CoreViewModel, state: CoreState, books: List<BookEntry>, titles: Map<String, String>) {
    var destination by rememberSaveable { mutableStateOf<PickDestination?>(null) }
    var sheetVerse by rememberSaveable { mutableStateOf<Int?>(null) }
    var studying by rememberSaveable { mutableStateOf(false) }
    val list = rememberLazyListState()
    val rows = remember(state.passage, state.chapter, state.parallel, state.reader) { rows(state) }

    BackHandler(enabled = destination != null) { destination = null }
    ReadingClock(core)
    ContinuousScroll(core, state, rows, list)
    // Follow the verse being read when it scrolls out of view.
    LaunchedEffect(state.tts.currentVerse) {
        val v = state.tts.currentVerse ?: return@LaunchedEffect
        val i = rows.indexOfFirst { it.key == "v:${state.passage.book}:${state.passage.chapter}:$v" }
        if (i < 0) return@LaunchedEffect
        val visible = list.layoutInfo.visibleItemsInfo
        if (visible.none { it.index == i } || visible.lastOrNull()?.index == i) list.animateScrollToItem(i, -120)
    }

    Box(Modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize()) {
            TopBar(core, state, titles, onPick = { destination = PickDestination.CURRENT_TAB })
            ReadingSessionsBar(
                core = core,
                titles = titles,
                onNewSessionPick = { destination = PickDestination.NEW_TAB },
            )
            LazyColumn(
                state = list,
                modifier = Modifier.fillMaxSize(),
                contentPadding = androidx.compose.foundation.layout.PaddingValues(start = 20.dp, end = 20.dp, bottom = 96.dp),
            ) {
                items(rows.size, key = { rows[it].key }) { i ->
                    when (val r = rows[i]) {
                        is Row.Heading -> ChapterHeading(r.p, titles)
                        is Row.Status -> StatusRow(r.text)
                        is Row.Fallback -> Text(
                            "No Greek text installed for this book yet · showing Brenton's English Septuagint",
                            style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.tertiary,
                            modifier = Modifier.padding(bottom = 8.dp),
                        )
                        is Row.VerseRow -> VerseItem(
                            row = r,
                            state = state,
                            annotations = if (r.current) state.annotations else null,
                            onTap = {
                                if (!r.current) core.dispatch(CoreAction.focusChapter(r.p))
                                core.dispatch(CoreAction.clearSelection())
                                core.dispatch(CoreAction.selectVerse(r.verse.number))
                                sheetVerse = r.verse.number
                            },
                            onLongPress = {
                                if (!r.current) core.dispatch(CoreAction.focusChapter(r.p))
                                core.dispatch(CoreAction.selectVerse(r.verse.number))
                            },
                        )
                    }
                }
            }
        }
        if (state.tts.status == TtsStatus.IDLE) FirstRunTip()
        NowPlaying(core, state, titles)
        SelectionBar(state, titles, visible = sheetVerse == null && state.selection.size > 1, onActions = {
            sheetVerse = state.selection.min()
        }, onClear = { core.dispatch(CoreAction.clearSelection()) })
        AnimatedVisibility(destination != null, enter = fadeIn(), exit = fadeOut()) {
            BookPicker(books, state.passage, onClose = { destination = null }) { book, chapter ->
                val target = Passage(state.passage.version, book, chapter, null)
                when (destination) {
                    PickDestination.NEW_TAB -> core.openTab(target)
                    PickDestination.CURRENT_TAB -> core.dispatch(CoreAction.navigate(target))
                    null -> Unit // Ignore repeated taps during the exit animation.
                }
                destination = null
            }
        }
    }

    val verse = sheetVerse
    if (verse != null) {
        VerseSheet(
            core = core,
            state = state,
            titles = titles,
            onStudy = { studying = true; sheetVerse = null },
            onDismiss = {
                sheetVerse = null
                core.dispatch(CoreAction.clearSelection())
            },
        )
    }
    if (studying) {
        StudySheet(core, state, titles, onDismiss = {
            studying = false
            core.dispatch(CoreAction.clearSelection())
        })
    }
}

/** Reports reading time to the core so streaks and stats are recorded. */
@Composable
private fun ReadingClock(core: CoreViewModel) {
    LaunchedEffect(core) {
        while (true) {
            core.dispatch(CoreAction.tick(System.currentTimeMillis()))
            delay(10_000)
        }
    }
}

/**
 * Scroll glue for the core's reader window: jump to the anchor after navigation, load the
 * neighbouring chapter near either edge, and move the focus as the reader scrolls.
 */
@OptIn(kotlinx.coroutines.FlowPreview::class)
@Composable
private fun ContinuousScroll(core: CoreViewModel, state: CoreState, rows: List<Row>, list: LazyListState) {
    var scrolledSeq by remember { mutableLongStateOf(-1L) }
    val currentRows by rememberUpdatedState(rows)
    val currentState by rememberUpdatedState(state)
    val anchorPending by rememberUpdatedState(scrolledSeq != state.reader.anchorSeq)

    LaunchedEffect(state.reader.anchorSeq, state.chapter is Job.Ready) {
        val saved = core.tabs.value.current
        val anchor = if (scrolledSeq == -1L && samePlace(saved, state.passage) &&
            saved.version == state.passage.version) {
            com.bytecats.metanoia.core.ScrollAnchor(saved.book, saved.chapter, saved.verse)
        } else state.reader.anchor ?: return@LaunchedEffect
        if (state.chapter !is Job.Ready || scrolledSeq == state.reader.anchorSeq) return@LaunchedEffect
        val key = anchor.verse?.let { "v:${anchor.book}:${anchor.chapter}:$it" } ?: "h:${anchor.book}:${anchor.chapter}"
        val index = rows.indexOfFirst { it.key == key }.takeIf { it >= 0 }
            ?: rows.indexOfFirst { it.key == "h:${anchor.book}:${anchor.chapter}" }
        if (index >= 0) list.scrollToItem(index)
        scrolledSeq = state.reader.anchorSeq
    }

    LaunchedEffect(list) {
        snapshotFlow {
            val info = list.layoutInfo
            val last = info.visibleItemsInfo.lastOrNull()?.index ?: 0
            Triple(list.firstVisibleItemIndex, last, info.totalItemsCount)
        }.distinctUntilChanged().collect { (first, last, total) ->
            if (anchorPending || total == 0) return@collect
            if (last >= total - 6) core.dispatch(CoreAction.extendWindow(forward = true))
            if (first <= 2) core.dispatch(CoreAction.extendWindow(forward = false))
        }
    }

    // Persist the first visible verse only after a real user scroll. Programmatic
    // anchor changes must not shift a saved verse when switching back to a tab.
    val tabs by core.tabs.collectAsState()
    LaunchedEffect(list, tabs, state.reader.anchorSeq) {
        var moved = false
        snapshotFlow { list.isScrollInProgress }.collect { moving ->
            if (moving && !anchorPending) moved = true
            if (!moving && moved && !anchorPending) {
                moved = false
                val verse = list.layoutInfo.visibleItemsInfo.firstNotNullOfOrNull {
                    currentRows.getOrNull(it.index) as? Row.VerseRow
                } ?: return@collect
                core.rememberScroll(tabs, verse.p.copy(verse = verse.verse.number))
            }
        }
    }

    LaunchedEffect(list, tabs, state.reader.anchorSeq) {
        snapshotFlow { list.firstVisibleItemIndex + 1 }
            .debounce(450)
            .collect { probe ->
                if (anchorPending) return@collect
                val r = currentRows.getOrNull(probe.coerceAtMost(currentRows.lastIndex)) ?: return@collect
                if (!samePlace(r.block, currentState.passage)) core.focusVisibleChapter(tabs, r.block)
            }
    }
}

/** One slim row: chapter jump, book/chapter picker, listen, Greek/English, parallel. */
@Composable
private fun TopBar(core: CoreViewModel, state: CoreState, titles: Map<String, String>, onPick: () -> Unit) {
    val p = state.passage
    val muted = MaterialTheme.colorScheme.onSurfaceVariant
    Surface(color = MaterialTheme.colorScheme.background) {
        Row(
            Modifier.fillMaxWidth().height(48.dp).padding(horizontal = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconButton(onClick = { core.dispatch(CoreAction.prevChapter()) }, modifier = Modifier.size(40.dp)) {
                Icon(Icons.AutoMirrored.Filled.KeyboardArrowLeft, contentDescription = "Previous chapter", tint = muted)
            }
            Row(
                Modifier.weight(1f).clip(RoundedCornerShape(10.dp)).clickable(onClick = onPick)
                    .padding(horizontal = 6.dp, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    ref(titles, p.book, p.chapter),
                    fontFamily = ScriptureFamily,
                    fontSize = 18.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f, fill = false),
                )
                Icon(Icons.Filled.KeyboardArrowDown, contentDescription = "Choose book and chapter", Modifier.size(18.dp), tint = muted)
            }
            IconButton(onClick = { core.dispatch(CoreAction.nextChapter()) }, modifier = Modifier.size(40.dp)) {
                Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, contentDescription = "Next chapter", tint = muted)
            }
            val playing = state.tts.status == TtsStatus.PLAYING || state.tts.status == TtsStatus.SYNTHESIZING
            IconButton(
                onClick = { core.dispatch(if (playing) CoreAction.ttsPause() else CoreAction.ttsPlay()) },
                modifier = Modifier.size(40.dp),
            ) {
                Icon(
                    if (playing) Icons.Filled.Pause else Icons.Outlined.Headphones,
                    contentDescription = if (playing) "Pause narration" else "Listen",
                    tint = if (state.tts.status != TtsStatus.IDLE) MaterialTheme.colorScheme.primary else muted,
                )
            }
            val greek = p.version == Witnesses.GREEK_BIBLE
            TextButton(
                onClick = {
                    val w = if (greek) Witnesses.ENGLISH_BIBLE else Witnesses.GREEK_BIBLE
                    core.dispatch(CoreAction.updateSettings("primary_witness" to w))
                    core.dispatch(CoreAction.navigate(Passage(w, p.book, p.chapter, null)))
                },
                contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = 8.dp),
                modifier = Modifier.height(40.dp),
            ) {
                Text(if (greek) "ΕΛ" else "EN", fontWeight = FontWeight.SemiBold, color = MaterialTheme.colorScheme.primary)
            }
            IconButton(
                onClick = {
                    val other = if (greek) Witnesses.ENGLISH_BIBLE else Witnesses.GREEK_BIBLE
                    core.dispatch(CoreAction.updateSettings("parallel" to !state.settings.parallel, "parallel_witness" to other))
                },
                modifier = Modifier.size(40.dp),
            ) {
                Icon(
                    Icons.Outlined.ViewAgenda,
                    contentDescription = "Parallel text",
                    tint = if (state.settings.parallel) MaterialTheme.colorScheme.primary else muted,
                )
            }
        }
    }
}

/** Shown while narrating: rich live generation stage, voice, RTF/buffer telemetry, pause/resume, stop. */
@Composable
private fun NowPlaying(core: CoreViewModel, state: CoreState, titles: Map<String, String>) {
    val tts = state.tts
    val customMode = !state.settings.useNativeTts
    var prog by remember { mutableStateOf(com.bytecats.metanoia.core.TtsProgress()) }

    LaunchedEffect(tts.status, customMode) {
        if (tts.status == TtsStatus.IDLE || !customMode) {
            prog = com.bytecats.metanoia.core.TtsProgress()
            return@LaunchedEffect
        }
        while (true) {
            core.pollTtsProgress { json ->
                runCatching { com.bytecats.metanoia.core.TtsProgress.fromJson(json) }
                    .onSuccess { prog = it }
            }
            kotlinx.coroutines.delay(200)
        }
    }

    val isActivelySpeaking = when {
        tts.status == TtsStatus.PAUSED || tts.status == TtsStatus.IDLE -> false
        !customMode -> tts.status == TtsStatus.PLAYING
        else -> prog.stage == "Streaming voice" ||
            prog.stage == "Playing (cached)" ||
            prog.stage == "Finishing audio"
    }
    val activeVoiceName = (prog.voice.ifBlank { state.settings.selectedVoice }).ifBlank { "scourby" }

    Box(Modifier.fillMaxSize().padding(16.dp), contentAlignment = Alignment.BottomCenter) {
        AnimatedVisibility(tts.status != TtsStatus.IDLE, enter = fadeIn(), exit = fadeOut()) {
            Box(Modifier.fillMaxWidth()) {
                Surface(
                    shape = RoundedCornerShape(24.dp),
                    color = MaterialTheme.colorScheme.surfaceContainerHigh,
                    shadowElevation = 8.dp,
                    modifier = Modifier.fillMaxWidth().padding(top = 24.dp),
                ) {
                    Column(Modifier.fillMaxWidth()) {
                        Row(
                            Modifier.padding(
                                start = if (customMode) 88.dp else 18.dp,
                                end = 6.dp,
                                top = 8.dp,
                                bottom = 6.dp,
                            ),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Column(Modifier.weight(1f)) {
                                val stageLabel = when {
                                    tts.status == TtsStatus.PAUSED -> "Paused"
                                    customMode && prog.stage.isNotBlank() && prog.stage != "Idle" -> {
                                        val voiceTag = prog.voice.ifBlank { state.settings.selectedVoice }
                                        val countTag = if (prog.verseTotal > 1) " · ${prog.verseIndex}/${prog.verseTotal}" else ""
                                        "${prog.stage} · $voiceTag$countTag"
                                    }
                                    tts.status == TtsStatus.SYNTHESIZING -> "Starting…"
                                    else -> "Reading"
                                }
                                Text(
                                    stageLabel,
                                    style = MaterialTheme.typography.labelSmall,
                                    color = MaterialTheme.colorScheme.primary,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Text(
                                    ref(titles, state.passage.book, state.passage.chapter, tts.currentVerse),
                                    style = MaterialTheme.typography.bodyMedium,
                                    fontWeight = FontWeight.SemiBold,
                                )
                                if (customMode && prog.detail.isNotBlank()) {
                                    Text(
                                        prog.detail,
                                        style = MaterialTheme.typography.labelSmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                            }
                            IconButton(onClick = {
                                core.dispatch(if (tts.status == TtsStatus.PAUSED) CoreAction.ttsPlay() else CoreAction.ttsPause())
                            }) {
                                Icon(
                                    if (tts.status == TtsStatus.PAUSED) Icons.Filled.PlayArrow else Icons.Filled.Pause,
                                    contentDescription = if (tts.status == TtsStatus.PAUSED) "Resume" else "Pause",
                                )
                            }
                            IconButton(onClick = { core.dispatch(CoreAction.ttsStop()) }) {
                                Icon(Icons.Filled.Stop, contentDescription = "Stop narration")
                            }
                        }
                        if (customMode && tts.status != TtsStatus.PAUSED) {
                            when {
                                prog.stage == "Buffering audio" -> {
                                    androidx.compose.material3.LinearProgressIndicator(
                                        progress = { (prog.audioSecs / 2.0f).coerceIn(0.05f, 1f) },
                                        modifier = Modifier.fillMaxWidth().height(3.dp),
                                    )
                                }
                                prog.stage == "Loading Qwen3 models" || prog.stage == "Generating voice" || prog.stage == "Starting" || prog.stage == "Finishing audio" -> {
                                    androidx.compose.material3.LinearProgressIndicator(
                                        modifier = Modifier.fillMaxWidth().height(3.dp),
                                    )
                                }
                                prog.verseTotal > 1 -> {
                                    androidx.compose.material3.LinearProgressIndicator(
                                        progress = { (prog.verseIndex.toFloat() / prog.verseTotal.toFloat()).coerceIn(0f, 1f) },
                                        modifier = Modifier.fillMaxWidth().height(3.dp),
                                    )
                                }
                            }
                        }
                    }
                }

                // Floating Chibi Narrator Pet popping up over the narration bar with a Discord-style
                // pulsing speaking glow when actively talking and calm/dimmed while loading.
                if (customMode) {
                    FloatingChibiNarratorPet(
                        voiceName = activeVoiceName,
                        speaking = isActivelySpeaking,
                        modifier = Modifier
                            .align(Alignment.TopStart)
                            .padding(start = 12.dp),
                    )
                }
            }
        }
    }
}

@Composable
private fun FloatingChibiNarratorPet(
    voiceName: String,
    speaking: Boolean,
    modifier: Modifier = Modifier,
) {
    val infinite = androidx.compose.animation.core.rememberInfiniteTransition(label = "chibi_glow")
    val pulse by infinite.animateFloat(
        initialValue = 0f,
        targetValue = 1f,
        animationSpec = androidx.compose.animation.core.infiniteRepeatable(
            animation = androidx.compose.animation.core.tween(durationMillis = 850),
            repeatMode = androidx.compose.animation.core.RepeatMode.Reverse,
        ),
        label = "chibi_pulse",
    )
    val discordGreen = Color(0xFF23A55A)
    val glowAlpha = if (speaking) 0.28f + 0.42f * pulse else 0f
    val ringColor = if (speaking) discordGreen else MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.45f)
    val bobDp = if (speaking) (-3f * pulse).dp else 0.dp

    Box(
        modifier = modifier
            .size(72.dp)
            .padding(top = (3.dp + bobDp).coerceAtLeast(0.dp)),
        contentAlignment = Alignment.Center,
    ) {
        if (speaking) {
            androidx.compose.foundation.Canvas(Modifier.fillMaxSize()) {
                val baseRadius = size.minDimension * 0.43f
                drawCircle(
                    color = discordGreen.copy(alpha = glowAlpha),
                    radius = baseRadius + (6.dp.toPx() * (0.4f + 0.6f * pulse)),
                )
            }
        }
        Surface(
            shape = androidx.compose.foundation.shape.CircleShape,
            color = Color(0xFF181A24),
            shadowElevation = if (speaking) 10.dp else 4.dp,
            border = androidx.compose.foundation.BorderStroke(
                width = if (speaking) 3.dp else 1.5.dp,
                color = ringColor,
            ),
            modifier = Modifier.size(62.dp),
        ) {
            Box(contentAlignment = Alignment.Center) {
                VoiceAvatar(name = voiceName, sizeDp = 58)
            }
        }
    }
}

@Composable
private fun ChapterHeading(p: Passage, titles: Map<String, String>) {
    Column(Modifier.fillMaxWidth().padding(top = 28.dp, bottom = 12.dp)) {
        Text(
            (titles[p.book] ?: p.book).uppercase(),
            style = MaterialTheme.typography.labelMedium,
            color = MaterialTheme.colorScheme.primary,
            letterSpacing = 2.sp,
        )
        Text(
            "Chapter ${p.chapter}",
            fontFamily = ScriptureFamily,
            fontSize = 26.sp,
            fontWeight = FontWeight.SemiBold,
        )
    }
}

@Composable
private fun StatusRow(text: String?) {
    Box(Modifier.fillMaxWidth().height(120.dp), contentAlignment = Alignment.Center) {
        if (text == null) CircularProgressIndicator(Modifier.size(28.dp)) else
            Text(text, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun VerseItem(
    row: Row.VerseRow,
    state: CoreState,
    annotations: ChapterAnnotations?,
    onTap: () -> Unit,
    onLongPress: () -> Unit,
) {
    val n = row.verse.number
    val greek = state.passage.version == Witnesses.GREEK_BIBLE
    val size = (if (greek) state.settings.ancientFontSize else state.settings.englishFontSize).sp
    val selected = row.current && n in state.selection
    val highlight = highlightColor(annotations?.highlights?.get(n))
    val bookmarked = annotations?.bookmarks?.containsKey(n) == true
    val noted = annotations?.notes?.get(n)?.isNotEmpty() == true
    val reading = row.current && state.tts.currentVerse == n && state.tts.status != TtsStatus.IDLE
    val bg = when {
        selected -> MaterialTheme.colorScheme.secondaryContainer
        reading -> MaterialTheme.colorScheme.primary.copy(alpha = 0.14f)
        highlight != null -> highlight.copy(alpha = 0.22f)
        else -> Color.Transparent
    }
    val accent = MaterialTheme.colorScheme.primary
    Column(
        Modifier.fillMaxWidth()
            .clip(RoundedCornerShape(10.dp))
            .background(bg)
            .combinedClickable(onClick = onTap, onLongClick = onLongPress)
            .padding(horizontal = 8.dp, vertical = 6.dp),
    ) {
        Row(verticalAlignment = Alignment.Top) {
            Text(
                buildAnnotatedString {
                    if (state.settings.showVerseNumbers) {
                        withStyle(SpanStyle(color = accent, fontSize = size * 0.6f, baselineShift = BaselineShift(0.35f), fontWeight = FontWeight.SemiBold)) {
                            append("$n ")
                        }
                    }
                    append(row.verse.text)
                },
                fontFamily = ScriptureFamily,
                fontSize = size,
                lineHeight = size * 1.55f,
                color = MaterialTheme.colorScheme.onSurface,
                modifier = Modifier.weight(1f),
            )
            if (bookmarked || noted) {
                Column(Modifier.padding(start = 6.dp, top = 4.dp)) {
                    if (bookmarked) Icon(Icons.Filled.Bookmark, "Bookmarked", Modifier.size(16.dp), tint = MaterialTheme.colorScheme.tertiary)
                    if (noted) Icon(Icons.Outlined.StickyNote2, "Has note", Modifier.size(16.dp), tint = MaterialTheme.colorScheme.secondary)
                }
            }
        }
        row.parallel?.let {
            Text(
                it,
                fontFamily = ScriptureFamily,
                fontSize = size * 0.8f,
                lineHeight = size * 1.25f,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(top = 4.dp, start = 4.dp),
            )
        }
    }
}

@Composable
private fun SelectionBar(state: CoreState, titles: Map<String, String>, visible: Boolean, onActions: () -> Unit, onClear: () -> Unit) {
    Box(Modifier.fillMaxSize().padding(16.dp), contentAlignment = Alignment.BottomCenter) {
        AnimatedVisibility(visible, enter = fadeIn(), exit = fadeOut()) {
            Surface(shape = RoundedCornerShape(24.dp), color = MaterialTheme.colorScheme.surfaceContainerHigh, tonalElevation = 6.dp, shadowElevation = 6.dp) {
                Row(Modifier.padding(horizontal = 16.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text("${state.selection.size} verses")
                    Spacer(Modifier.width(12.dp))
                    TextButton(onClick = onActions) { Text("Actions") }
                    TextButton(onClick = onClear) { Text("Clear") }
                }
            }
        }
    }
}

/** Selected verses of the current chapter as "Book c:v text" lines. */
internal fun selectedText(state: CoreState, titles: Map<String, String>): String {
    val verses = (state.chapter as? Job.Ready)?.value ?: return ""
    val p = state.passage
    return verses.filter { it.number in state.selection }
        .joinToString("\n") { "${ref(titles, p.book, p.chapter, it.number)}  ${it.text}" }
}

internal fun copyToClipboard(context: Context, text: String) {
    val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
    cm.setPrimaryClip(ClipData.newPlainText("Metanoia", text))
    Toast.makeText(context, "Copied", Toast.LENGTH_SHORT).show()
}

internal fun shareText(context: Context, text: String) {
    val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, text)
    context.startActivity(Intent.createChooser(send, null))
}

@Composable
internal fun rememberContext(): Context = LocalContext.current

/** Shown once: verse actions are behind a tap, which nothing else on screen hints at. */
@Composable
private fun FirstRunTip() {
    val context = LocalContext.current
    val prefs = remember { context.getSharedPreferences("reader", Context.MODE_PRIVATE) }
    var show by remember { mutableStateOf(!prefs.getBoolean("tip_verse_actions", false)) }
    Box(Modifier.fillMaxSize().padding(16.dp), contentAlignment = Alignment.BottomCenter) {
        AnimatedVisibility(show, enter = fadeIn(), exit = fadeOut()) {
            Surface(shape = RoundedCornerShape(20.dp), color = MaterialTheme.colorScheme.surfaceContainerHigh, shadowElevation = 8.dp) {
                Row(Modifier.padding(start = 16.dp, end = 8.dp, top = 8.dp, bottom = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        "Tap a verse to highlight, bookmark, add a note or study the Greek. Hold to select several.",
                        style = MaterialTheme.typography.bodyMedium,
                        modifier = Modifier.weight(1f),
                    )
                    TextButton(onClick = {
                        show = false
                        prefs.edit().putBoolean("tip_verse_actions", true).apply()
                    }) { Text("Got it") }
                }
            }
        }
    }
}
