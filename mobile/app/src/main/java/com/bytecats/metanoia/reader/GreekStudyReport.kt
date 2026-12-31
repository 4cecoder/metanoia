package com.bytecats.metanoia.reader

import android.content.SharedPreferences
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import java.time.LocalDate
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import kotlinx.coroutines.delay

private fun SharedPreferences.day(day: Long) = StudyDay(day, getStringSet("study:$day", null).orEmpty())

/** Keep a set of IDs per local date so retries and repeated taps never inflate a report. */
internal fun SharedPreferences.recordStudy(kind: StudyKind, id: String) {
    val date = LocalDate.now().toEpochDay()
    val updated = day(date).record(kind, id)
    edit().putStringSet("study:$date", updated.entries).apply()
}

@Composable
private fun rememberStudyDay(): StudyDay {
    val prefs = LocalContext.current.greekPrefs()
    var date by remember { mutableLongStateOf(LocalDate.now().toEpochDay()) }
    var report by remember { mutableStateOf(prefs.day(date)) }
    DisposableEffect(prefs, date) {
        report = prefs.day(date)
        val listener = SharedPreferences.OnSharedPreferenceChangeListener { _, key ->
            if (key == "study:$date") report = prefs.day(date)
        }
        prefs.registerOnSharedPreferenceChangeListener(listener)
        onDispose { prefs.unregisterOnSharedPreferenceChangeListener(listener) }
    }
    LaunchedEffect(Unit) {
        while (true) {
            delay(60_000)
            date = LocalDate.now().toEpochDay()
        }
    }
    return report
}

@Composable
internal fun GreekStatsSummary() {
    val report = rememberStudyDay()
    if (report.entries.isEmpty()) return
    HorizontalDivider(Modifier.padding(vertical = 12.dp))
    Text("Greek today", style = MaterialTheme.typography.labelLarge)
    Text(
        "${report.count(StudyKind.LESSON)} lessons · ${report.count(StudyKind.CARD)} cards · " +
            "${report.count(StudyKind.UNIT)} thought units",
        style = MaterialTheme.typography.bodyMedium,
    )
}

@Composable
internal fun GreekStudyReport(close: () -> Unit) {
    BackHandler { close() }
    val today = rememberStudyDay()
    val prefs = LocalContext.current.greekPrefs()
    var offset by rememberSaveable { mutableIntStateOf(0) }
    val report = if (offset == 0) today else prefs.day(today.day - offset)
    Column(
        Modifier.verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        TextButton(onClick = close) { Text("Back to course") }
        LessonHeading("Daily report")
        val activeDays = remember(today) { (0L..6L).count { prefs.day(today.day - it).entries.isNotEmpty() } }
        Text("Active on $activeDays of the last 7 days", style = MaterialTheme.typography.labelLarge)
        Text(LocalDate.ofEpochDay(report.day).format(DateTimeFormatter.ofLocalizedDate(FormatStyle.LONG)))
        Surface(shape = MaterialTheme.shapes.large, color = MaterialTheme.colorScheme.surfaceContainer) {
            Column(Modifier.fillMaxWidth().padding(18.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
                StudyKind.entries.forEach { kind ->
                    Row {
                        Text(kind.label, Modifier.weight(1f))
                        Text(report.count(kind).toString(), style = MaterialTheme.typography.titleMedium)
                    }
                }
            }
        }
        Text("Each item counts once per day. Correct reviews also count toward thought units.",
            style = MaterialTheme.typography.bodySmall)
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            OutlinedButton(onClick = { offset++ }) { Text("Previous day") }
            OutlinedButton(enabled = offset > 0, onClick = { offset-- }) { Text("Next day") }
        }
    }
}
