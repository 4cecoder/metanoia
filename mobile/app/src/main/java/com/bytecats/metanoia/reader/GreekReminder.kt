package com.bytecats.metanoia.reader

import android.Manifest
import android.app.AlarmManager
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.enableEdgeToEdge
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.ZoneId
import kotlin.concurrent.thread

private const val CHANNEL = "greek_practice"
private const val REMIND = "com.bytecats.metanoia.GREEK_PRACTICE"
private const val NOTICE = 3942

internal fun Context.greekPrefs() = getSharedPreferences("greek_school", Context.MODE_PRIVATE)

private fun schedule(context: Context, enabled: Boolean) {
    val alarm = context.getSystemService(AlarmManager::class.java)
    val intent = Intent(context, GreekReminder::class.java).setAction(REMIND)
    val pending = PendingIntent.getBroadcast(context, 0, intent, PendingIntent.FLAG_IMMUTABLE)
    alarm.cancel(pending)
    if (enabled) {
        val next = nextReminder(LocalDateTime.now()).atZone(ZoneId.systemDefault())
        alarm.set(AlarmManager.RTC_WAKEUP, next.toInstant().toEpochMilli(), pending)
    } else {
        context.getSystemService(NotificationManager::class.java).cancel(NOTICE)
    }
}

class GreekReminder : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (!context.greekPrefs().getBoolean(CHANNEL, false)) return
        schedule(context, true)
        if (intent.action != REMIND) return
        val manager = context.getSystemService(NotificationManager::class.java)
        if (!manager.areNotificationsEnabled()) return
        val token = goAsync()
        thread(name = "Greek daily reminder") {
            try {
                val day = LocalDate.now().toEpochDay()
                val word = context.assets.open("greek_cards.json").bufferedReader().use {
                    GreekCard.parse(it.readText()).filterNot { card -> card.letter }.daily(day)
                }
                val verse = context.assets.open("greek_daily.json").bufferedReader().use {
                    DailyVerse.parse(it.readText()).daily(day)
                }
                val launch = PendingIntent.getActivity(
                    context, 0, Intent(context, GreekReviewActivity::class.java), PendingIntent.FLAG_IMMUTABLE,
                )
                val notification = NotificationCompat.Builder(context, CHANNEL)
                    .setSmallIcon(com.bytecats.metanoia.R.drawable.ic_greek_reminder)
                    .setContentTitle("Daily Greek · ${word.greek}")
                    .setContentText("${verse.reference} · ${word.meaning}")
                    .setStyle(NotificationCompat.BigTextStyle().bigText(
                        "${word.meaning}\n\n${verse.reference} · ${verse.translation}",
                    ))
                    .setContentIntent(launch)
                    .setAutoCancel(true)
                    .build()
                if (context.greekPrefs().getBoolean(CHANNEL, false) && manager.areNotificationsEnabled()) {
                    try {
                        manager.notify(NOTICE, notification)
                    } catch (_: SecurityException) {
                        // Notification permission was revoked while preparing the message.
                    }
                }
            } finally {
                token.finish()
            }
        }
    }
}

class GreekReviewActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            ReaderTheme("system") {
                Surface(Modifier.fillMaxSize()) {
                    androidx.compose.foundation.layout.Box(Modifier.systemBarsPadding().padding(horizontal = 20.dp)) {
                        GreekCards(openDaily = true) { finish() }
                    }
                }
            }
        }
    }
}

@Composable
internal fun ReminderSetting() {
    val context = LocalContext.current
    val prefs = context.greekPrefs()
    var enabled by remember { mutableStateOf(prefs.getBoolean(CHANNEL, false)) }
    var denied by remember { mutableStateOf(false) }
    fun update(request: Boolean) {
        val manager = context.getSystemService(NotificationManager::class.java)
        if (request) {
            manager.createNotificationChannel(
                NotificationChannel(CHANNEL, "Daily Greek", NotificationManager.IMPORTANCE_DEFAULT),
            )
        }
        denied = request && (!manager.areNotificationsEnabled() ||
            manager.getNotificationChannel(CHANNEL)?.importance == NotificationManager.IMPORTANCE_NONE)
        enabled = request && !denied
        prefs.edit().putBoolean(CHANNEL, enabled).apply()
        schedule(context, enabled)
    }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) update(true) else denied = true
    }
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Text("Daily reminder around 9 AM", Modifier.weight(1f))
        Switch(checked = enabled, onCheckedChange = { checked ->
            if (checked && Build.VERSION.SDK_INT >= 33 &&
                ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
            ) permission.launch(Manifest.permission.POST_NOTIFICATIONS)
            else update(checked)
        })
    }
    if (denied) Text("To receive reminders, allow notifications in Android settings.", style = MaterialTheme.typography.bodySmall)
}
