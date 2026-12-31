package com.bytecats.metanoia.reader

import android.content.Context
import android.content.SharedPreferences
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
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
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.ByteArrayOutputStream
import org.json.JSONArray
import org.json.JSONObject
import org.json.JSONTokener

@Composable
internal fun GreekTransfer(onMerged: () -> Unit, close: () -> Unit) {
    val context = LocalContext.current.applicationContext
    val prefs = context.greekPrefs()
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    var message by remember { mutableStateOf("") }
    var bound by remember { mutableStateOf(prefs.getString("learner", null)) }
    var learner by rememberSaveable { mutableStateOf(bound.orEmpty()) }
    var device by rememberSaveable { mutableStateOf(prefs.getString("device", "").orEmpty()) }
    var preview by remember { mutableStateOf<TransferPreview?>(null) }
    val aliases = runCatching { Aliases.of(learner, device) }.getOrNull()
    fun transfer(operation: suspend (Aliases) -> String) {
        val labels = aliases ?: return
        busy = true
        message = ""
        scope.launch {
            try {
                message = operation(labels)
                bound = prefs.getString("learner", null)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: WrongLearner) {
                message = "This file belongs to another learner. No progress was merged."
            } catch (_: Exception) {
                message = "Transfer failed. Check the learner code, file format and folder permissions."
            } finally {
                busy = false
            }
        }
    }
    val exportFile = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/json")) { uri ->
        if (uri != null) transfer { labels ->
            withContext(Dispatchers.IO) {
                val json = exportProgress(prefs.all, labels)
                requireNotNull(context.contentResolver.openOutputStream(uri, "wt")).bufferedWriter().use { it.write(json) }
                check(prefs.edit().putString("learner", labels.learner).putString("device", labels.device).commit())
            }
            "Progress file saved."
        }
    }
    val importFile = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) transfer { labels ->
            preview = withContext(Dispatchers.IO) {
                val json = readProgress(context, uri)
                previewProgress(json, studyIndex(context), labels)
            }
            ""
        }
    }
    preview?.let { incoming ->
        AlertDialog(
            onDismissRequest = { preview = null },
            title = { Text("Merge from ${incoming.sender.device}?") },
            text = { Text("Learner ${incoming.sender.learner}\n${incoming.counts}\n\nCompleted items are combined. The latest review determines the next due date.") },
            confirmButton = {
                Button(onClick = {
                    preview = null
                    transfer { labels ->
                        withContext(Dispatchers.IO) { importProgress(prefs, incoming, labels) }
                        onMerged()
                        "Study progress merged."
                    }
                }) { Text("Merge progress") }
            },
            dismissButton = { TextButton(onClick = { preview = null }) { Text("Cancel") } },
        )
    }
    BackHandler { if (!busy) close() }
    Column(
        Modifier.verticalScroll(rememberScrollState()).padding(horizontal = 20.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        TextButton(enabled = !busy, onClick = close) { Text("Back to course") }
        LessonHeading("Transfer progress")
        Text("Use the same private learner code on every device and a different device name on each. No real names needed.")
        OutlinedTextField(
            value = learner, onValueChange = { learner = it }, readOnly = bound != null, enabled = !busy,
            label = { Text("Learner code") }, placeholder = { Text("olive-42") }, singleLine = true,
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = device, onValueChange = { device = it }, enabled = !busy, label = { Text("Device name") },
            placeholder = { Text("phone") }, singleLine = true, modifier = Modifier.fillMaxWidth(),
        )
        if (aliases == null) Text("Use 3–40 letters a–z, numbers, underscores or hyphens. Start with a letter or number.")
        if (bound == null) Text("Your first transfer locks this learner code to this profile.")
        Text("Choose a local folder or a private network share in the file picker.")
        Button(
            enabled = !busy && aliases != null, modifier = Modifier.fillMaxWidth(),
            onClick = { exportFile.launch("greek-progress.json") },
        ) { Text("Export progress") }
        OutlinedButton(
            enabled = !busy && aliases != null, modifier = Modifier.fillMaxWidth(),
            onClick = { importFile.launch(arrayOf("application/json", "text/plain", "application/octet-stream")) },
        ) { Text("Preview import") }
        if (busy) LinearProgressIndicator(Modifier.fillMaxWidth())
        if (message.isNotEmpty()) Text(message, Modifier.semantics { liveRegion = LiveRegionMode.Polite })
    }
}

private const val MAX_BYTES = 8 * 1024 * 1024
private const val FORMAT = "metanoia.greek.v1"
private val historyKinds = mapOf("lessons" to StudyKind.LESSON, "cards" to StudyKind.CARD, "units" to StudyKind.UNIT)

internal data class StudyIndex(val lessons: Set<String>, val cards: Set<String>, val units: Set<String>)

private class WrongLearner : IllegalArgumentException()

internal class Aliases private constructor(val learner: String, val device: String) {
    companion object {
        private val pattern = Regex("[a-z0-9][a-z0-9_-]{2,39}")
        fun of(learner: String, device: String): Aliases {
            fun clean(raw: String) = raw.trim().lowercase().also { require(pattern.matches(it)) }
            return Aliases(clean(learner), clean(device))
        }
    }
}

private fun readProgress(context: Context, uri: android.net.Uri): String =
    requireNotNull(context.contentResolver.openInputStream(uri)).use { input ->
        val block = ByteArray(8192)
        val output = ByteArrayOutputStream()
        while (true) {
            val count = input.read(block)
            if (count < 0) break
            require(output.size() + count <= MAX_BYTES)
            output.write(block, 0, count)
        }
        output.toByteArray().decodeToString(throwOnInvalidSequence = true)
    }

internal data class TransferPreview(val json: String, val index: StudyIndex, val sender: Aliases, val counts: String)

internal fun previewProgress(json: String, index: StudyIndex, labels: Aliases): TransferPreview {
    mergeProgress(emptyMap<String, Any>(), json, index, labels)
    val doc = JSONObject(json)
    val sender = Aliases.of(doc.get("learner") as String, doc.get("device") as String)
    val counts = listOf(
        "Lessons · ${doc.getJSONArray("lessons").length()}",
        "Cards · ${doc.getJSONObject("cards").length()}",
        "Thought units · ${doc.getJSONArray("completedUnits").length()}",
        "Scheduled units · ${doc.getJSONObject("units").length()}",
        "Days of history · ${doc.getJSONObject("history").length()}",
    ).joinToString("\n")
    return TransferPreview(json, index, sender, counts)
}

private fun studyIndex(context: Context): StudyIndex {
    fun read(name: String) = context.assets.open("greek_$name.json").bufferedReader().use { it.readText() }
    return StudyIndex(
        GreekLesson.parse(read("school")).map { it.id }.toSet(),
        GreekCard.parse(read("cards")).map { it.id }.toSet(),
        GreekPassage.parse(read("passages")).flatMap { p -> p.units.map { it.id } }.toSet(),
    )
}

private fun importProgress(prefs: SharedPreferences, incoming: TransferPreview, labels: Aliases) {
    val updates = mergeProgress(prefs.all, incoming.json, incoming.index, labels)
    val editor = prefs.edit().putString("learner", labels.learner).putString("device", labels.device)
    updates.forEach { (key, value) ->
        when (value) {
            is Int -> editor.putInt(key, value)
            is Long -> editor.putLong(key, value)
            is Set<*> -> editor.putStringSet(key, value.filterIsInstance<String>().toSet())
        }
    }
    check(editor.commit())
}

private fun Map<String, *>.ids(key: String) = (get(key) as? Set<*>)?.filterIsInstance<String>()?.toSet().orEmpty()

internal fun exportProgress(saved: Map<String, *>, labels: Aliases): String {
    if (saved["learner"] != null && saved["learner"] != labels.learner) throw WrongLearner()
    val cards = JSONObject()
    val units = JSONObject()
    val history = JSONObject()
    saved.forEach { (key, value) ->
        val id = key.substringAfter(':')
        when (key.substringBefore(':')) {
            "due", "unitDue" -> {
                val isUnit = key.startsWith("unitDue:")
                val intervalKey = if (isUnit) "unitDays:$id" else "days:$id"
                val due = (value as Long) / 1000 * 1000
                val entry = JSONObject().put("due", due).put("days", saved[intervalKey] as? Int ?: 0)
                (if (isUnit) units else cards).put(id, entry)
            }
            "study" -> {
                val entries = saved.ids(key)
                val day = JSONObject()
                for ((name, kind) in historyKinds) {
                    val values = entries.filter { it.startsWith("${kind.name}:") }.map { it.substringAfter(':') }
                    day.put(name, JSONArray(values.sorted()))
                }
                history.put(id, day)
            }
        }
    }
    return JSONObject().put("format", FORMAT).put("learner", labels.learner).put("device", labels.device)
        .put("lessons", JSONArray(saved.ids("completed").sorted()))
        .put("completedUnits", JSONArray(saved.ids("units").sorted()))
        .put("cards", cards).put("units", units).put("history", history)
        .toString().also { require(it.toByteArray().size <= MAX_BYTES) }
}

private fun JSONObject.validIds(name: String, allowed: Set<String>): Set<String> {
    val items = getJSONArray(name)
    return buildSet {
        for (i in 0 until items.length()) {
            val id = items.get(i)
            require(id is String && id in allowed)
            add(id)
        }
    }
}

private fun JSONObject.integer(key: String): Long {
    val value = get(key)
    require(value is Int || value is Long)
    return (value as Number).toLong()
}

private val Review.reviewedAt: Long
    get() = due / 1000 * 1000 - if (days == 0) 600_000L else days * 86_400_000L

/** Build the entire patch before touching device state. Never import arbitrary preference keys. */
internal fun mergeProgress(local: Map<String, *>, json: String, index: StudyIndex, labels: Aliases): Map<String, Any> {
    require(json.toByteArray().size <= MAX_BYTES)
    val parser = JSONTokener(json)
    val document = parser.nextValue()
    require(document is JSONObject && parser.nextClean() == '\u0000' && document.get("format") == FORMAT)
    val sender = Aliases.of(document.get("learner") as String, document.get("device") as String)
    if (sender.learner != labels.learner || (local["learner"] != null && local["learner"] != labels.learner)) {
        throw WrongLearner()
    }
    val patch = mutableMapOf<String, Any>()
    patch["completed"] = local.ids("completed") + document.validIds("lessons", index.lessons)
    patch["units"] = local.ids("units") + document.validIds("completedUnits", index.units)
    for (isUnit in listOf(false, true)) {
        val reviews = document.getJSONObject(if (isUnit) "units" else "cards")
        val allowed = if (isUnit) index.units else index.cards
        for (id in reviews.keys()) {
            require(id in allowed)
            val entry = reviews.getJSONObject(id)
            val days = entry.integer("days")
            val due = entry.integer("due")
            require(days in 0L..365L && due in 0L..253402300799000L && due % 1000 == 0L)
            if (due == 0L) continue // Ungraded cards have no review to merge.
            val incoming = Review(due, days.toInt())
            val dueKey = if (isUnit) "unitDue:$id" else "due:$id"
            val daysKey = if (isUnit) "unitDays:$id" else "days:$id"
            val saved = (local[dueKey] as? Long)?.let { Review(it, local[daysKey] as? Int ?: 0) }
            if (saved == null || incoming.reviewedAt > saved.reviewedAt ||
                (incoming.reviewedAt == saved.reviewedAt && incoming.days > saved.days)
            ) {
                patch[dueKey] = due
                patch[daysKey] = days.toInt()
            }
        }
    }
    val history = document.getJSONObject("history")
    for (day in history.keys()) {
        val epoch = day.toLongOrNull()
        require(epoch != null && epoch.toString() == day && epoch in -719162L..2932896L)
        val row = history.getJSONObject(day)
        val key = "study:$day"
        val entries = local.ids(key).toMutableSet()
        for ((name, kind) in historyKinds) {
            val allowed = when (kind) {
                StudyKind.LESSON -> index.lessons
                StudyKind.CARD -> index.cards
                else -> index.units
            }
            row.validIds(name, allowed).forEach { entries.add("${kind.name}:$it") }
        }
        patch[key] = entries
    }
    return patch
}
