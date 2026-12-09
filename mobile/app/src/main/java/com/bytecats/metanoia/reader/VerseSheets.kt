package com.bytecats.metanoia.reader

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Bookmark
import androidx.compose.material.icons.outlined.AutoStories
import androidx.compose.material.icons.outlined.BookmarkBorder
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.outlined.EditNote
import androidx.compose.material.icons.outlined.Headphones
import androidx.compose.material.icons.outlined.Share
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.bytecats.metanoia.core.CoreAction
import com.bytecats.metanoia.core.CoreState
import com.bytecats.metanoia.core.CoreViewModel
import com.bytecats.metanoia.core.Job
import com.bytecats.metanoia.core.Passage

/** Actions for the selected verse(s): highlight, bookmark, note, copy, share, study. */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun VerseSheet(core: CoreViewModel, state: CoreState, titles: Map<String, String>, onStudy: () -> Unit, onDismiss: () -> Unit) {
    val context = rememberContext()
    val sheet = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    var writing by remember { mutableStateOf(false) }
    val first = state.selection.minOrNull()
    val p = state.passage
    val text = selectedText(state, titles)
    val currentColor = first?.let { state.annotations.highlights[it] }
    val bookmarked = first?.let { state.annotations.bookmarks.containsKey(it) } == true
    val notes = first?.let { state.annotations.notes[it] }.orEmpty()

    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = sheet, containerColor = MaterialTheme.colorScheme.surfaceContainer) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp).navigationBarsPadding().padding(bottom = 16.dp)) {
            val title = when {
                first == null -> ref(titles, p.book, p.chapter)
                state.selection.size == 1 -> ref(titles, p.book, p.chapter, first)
                else -> "${ref(titles, p.book, p.chapter, first)}–${state.selection.max()}"
            }
            Text(title, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
            Text(
                text.lines().joinToString(" ") { it.substringAfter("  ") },
                fontFamily = ScriptureFamily,
                fontSize = 16.sp,
                maxLines = 3,
                overflow = TextOverflow.Ellipsis,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(top = 4.dp, bottom = 16.dp),
            )

            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                HighlightColors.forEach { (name, color) ->
                    val chosen = currentColor == name
                    Box(
                        Modifier.size(36.dp).clip(CircleShape).background(color)
                            .border(if (chosen) BorderStroke(3.dp, MaterialTheme.colorScheme.onSurface) else BorderStroke(0.dp, color), CircleShape)
                            .clickable { core.dispatch(CoreAction.highlightVerse(if (chosen) null else name)) },
                    )
                }
                if (currentColor != null) {
                    IconButton(onClick = { core.dispatch(CoreAction.highlightVerse(null)) }) {
                        Icon(Icons.Outlined.Close, contentDescription = "Remove highlight")
                    }
                }
            }

            FlowRow(
                Modifier.fillMaxWidth().padding(top = 20.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                SheetAction(if (bookmarked) Icons.Filled.Bookmark else Icons.Outlined.BookmarkBorder, if (bookmarked) "Saved" else "Bookmark") {
                    core.dispatch(CoreAction.toggleBookmark())
                }
                SheetAction(
                    Icons.Outlined.Headphones,
                    if (state.selection.size == 1) "Listen" else "Listen from here",
                ) {
                    first?.let { verse ->
                        if (state.selection.size == 1) {
                            core.dispatch(CoreAction.ttsSpeakVerse(verse))
                        } else {
                            core.dispatch(CoreAction.ttsPlayFrom(verse))
                        }
                    }
                    onDismiss()
                }
                SheetAction(Icons.Outlined.EditNote, "Note") { writing = true }
                SheetAction(Icons.Outlined.ContentCopy, "Copy") { copyToClipboard(context, text); onDismiss() }
                SheetAction(Icons.Outlined.Share, "Share") { shareText(context, text) }
                SheetAction(Icons.Outlined.AutoStories, "Study") {
                    onStudy()
                }
            }

            if (notes.isNotEmpty()) {
                HorizontalDivider(Modifier.padding(vertical = 16.dp))
                Text("Notes", style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.primary)
                notes.forEach { n ->
                    Row(Modifier.fillMaxWidth().padding(top = 8.dp), verticalAlignment = Alignment.Top) {
                        Text(n.content, Modifier.weight(1f))
                        IconButton(onClick = { core.dispatch(CoreAction.deleteNote(n.id)) }) {
                            Icon(Icons.Outlined.Delete, contentDescription = "Delete note")
                        }
                    }
                }
            }
        }
    }

    if (writing) NoteDialog(onDismiss = { writing = false }) {
        core.dispatch(CoreAction.saveNote(it))
        writing = false
    }
}

@Composable
private fun SheetAction(icon: ImageVector, label: String, onClick: () -> Unit) {
    Column(
        Modifier.clip(RoundedCornerShape(14.dp)).clickable(onClick = onClick).padding(horizontal = 10.dp, vertical = 8.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Surface(shape = CircleShape, color = MaterialTheme.colorScheme.secondaryContainer) {
            Icon(icon, contentDescription = null, Modifier.padding(12.dp))
        }
        Text(label, style = MaterialTheme.typography.labelMedium, modifier = Modifier.padding(top = 6.dp))
    }
}

@Composable
private fun NoteDialog(onDismiss: () -> Unit, onSave: (String) -> Unit) {
    var text by remember { mutableStateOf("") }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Add note") },
        text = {
            OutlinedTextField(
                value = text,
                onValueChange = { text = it },
                modifier = Modifier.fillMaxWidth().heightIn(min = 120.dp),
                placeholder = { Text("What stands out here?") },
            )
        },
        confirmButton = { TextButton(onClick = { onSave(text) }, enabled = text.isNotBlank()) { Text("Save") } },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

/** Original-language words, the lexicon entry for the tapped word, and cross references. */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun StudySheet(core: CoreViewModel, state: CoreState, titles: Map<String, String>, onDismiss: () -> Unit) {
    val sheet = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    LaunchedEffect(Unit) {
        // Make sure the core loads study data for the selection (desktop's inspector).
        if (!state.inspectorOpen) core.dispatch(CoreAction.toggleInspector())
    }
    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = sheet, containerColor = MaterialTheme.colorScheme.surfaceContainer) {
        Column(
            Modifier.fillMaxWidth().padding(horizontal = 20.dp).navigationBarsPadding()
                .verticalScroll(rememberScrollState()).padding(bottom = 24.dp),
        ) {
            val p = state.passage
            when (val job = state.study) {
                is Job.Ready -> {
                    val data = job.value
                    Text("Study · ${ref(titles, p.book, p.chapter, data.verse)}", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                    if (data.words.isEmpty()) {
                        Text("No word-by-word data for this verse yet.", color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(top = 12.dp))
                    }
                    FlowRow(
                        Modifier.fillMaxWidth().padding(top = 12.dp),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        data.words.forEachIndexed { i, w ->
                            val chosen = data.selectedWord == i
                            Surface(
                                shape = RoundedCornerShape(12.dp),
                                color = if (chosen) MaterialTheme.colorScheme.secondaryContainer else MaterialTheme.colorScheme.surfaceContainerHigh,
                                modifier = Modifier.clip(RoundedCornerShape(12.dp)).clickable { core.dispatch(CoreAction.selectWord(i)) },
                            ) {
                                Column(Modifier.padding(horizontal = 10.dp, vertical = 6.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                                    Text(w.originalText, fontFamily = ScriptureFamily, fontSize = 20.sp)
                                    Text(w.translation, style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                    if (w.strongs.isNotEmpty()) Text(w.strongs, style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.primary)
                                }
                            }
                        }
                    }
                    data.lexicon?.let { lex ->
                        Surface(shape = RoundedCornerShape(16.dp), color = MaterialTheme.colorScheme.surfaceContainerHigh, modifier = Modifier.fillMaxWidth().padding(top = 16.dp)) {
                            Column(Modifier.padding(16.dp)) {
                                Row(verticalAlignment = Alignment.Bottom) {
                                    Text(lex.lemma, fontFamily = ScriptureFamily, fontSize = 24.sp, fontWeight = FontWeight.SemiBold)
                                    Text("  ${lex.transliteration}", fontStyle = FontStyle.Italic, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                }
                                Text("${lex.strongs} · ${lex.language}", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.primary)
                                Text(lex.definition, modifier = Modifier.padding(top = 8.dp))
                                if (lex.usage.isNotBlank()) Text(lex.usage, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(top = 6.dp))
                                if (lex.attribution.isNotBlank()) Text(lex.attribution, style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(top = 8.dp))
                            }
                        }
                    }
                    if (data.crossRefs.isNotEmpty()) {
                        Text("Cross references", style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.primary, modifier = Modifier.padding(top = 20.dp, bottom = 4.dp))
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            data.crossRefs.take(40).forEach { x ->
                                Surface(
                                    shape = RoundedCornerShape(20.dp),
                                    color = MaterialTheme.colorScheme.surfaceContainerHigh,
                                    modifier = Modifier.clip(RoundedCornerShape(20.dp)).clickable {
                                        core.dispatch(CoreAction.openVerse(Passage(p.version, x.toBook, x.toChapter, x.toVerse), x.toVerse))
                                        onDismiss()
                                    },
                                ) {
                                    Text(ref(titles, x.toBook, x.toChapter, x.toVerse), Modifier.padding(horizontal = 12.dp, vertical = 6.dp))
                                }
                            }
                        }
                    }
                }
                is Job.Failed -> Text("Study data unavailable: ${job.message}", color = MaterialTheme.colorScheme.onSurfaceVariant)
                else -> Box(Modifier.fillMaxWidth().padding(32.dp), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
            }
        }
    }
}
