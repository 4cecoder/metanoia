package com.bytecats.metanoia.reader

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.core.content.FileProvider
import com.bytecats.metanoia.BuildConfig
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File
import java.net.HttpURLConnection
import java.net.URL

/** The latest GitHub release of Metanoia that carries an APK asset. */
data class ReleaseInfo(val tag: String, val apkUrl: String, val notes: String)

private const val LATEST_RELEASE_URL = "https://api.github.com/repos/4cecoder/metanoia/releases/latest"
private const val USER_AGENT = "Metanoia-Android"
private const val TIMEOUT_MS = 10_000

// Date tags look like "2026.11.30"; a build suffix such as "-g3a38858" is allowed.
private val DATE_VERSION = Regex("""^(\d{4})\.(\d{1,2})\.(\d{1,2})(?:[-+].*)?$""")

/** Maps "2026.11.30[-anything]" to 20261130, or null when malformed. */
private fun dateKey(version: String): Int? {
    val m = DATE_VERSION.find(version.trim()) ?: return null
    val y = m.groupValues[1].toInt()
    val mo = m.groupValues[2].toInt()
    val d = m.groupValues[3].toInt()
    if (mo !in 1..12 || d !in 1..31) return null
    return y * 10000 + mo * 100 + d
}

/**
 * True when [latestTag] names a strictly later release date than
 * [currentVersionName]. Either side malformed -> false.
 */
fun newerRelease(currentVersionName: String, latestTag: String): Boolean {
    val current = dateKey(currentVersionName) ?: return false
    val latest = dateKey(latestTag) ?: return false
    return latest > current
}

/**
 * Parses a GitHub `releases/latest` JSON body. Returns null when the tag is
 * missing or there is no `.apk` asset to install.
 */
fun parseLatestRelease(json: String): ReleaseInfo? {
    return try {
        val obj = JSONObject(json)
        val tag = obj.optString("tag_name", "").trim()
        if (tag.isBlank()) return null
        val assets = obj.optJSONArray("assets") ?: return null
        var apkUrl: String? = null
        for (i in 0 until assets.length()) {
            val asset = assets.optJSONObject(i) ?: continue
            val name = asset.optString("name", "")
            val url = asset.optString("browser_download_url", "")
            if (name.lowercase().endsWith(".apk") && url.isNotBlank()) {
                apkUrl = url
                break
            }
        }
        apkUrl ?: return null
        ReleaseInfo(tag = tag, apkUrl = apkUrl, notes = obj.optString("body", ""))
    } catch (e: Exception) {
        null
    }
}

private fun openConnection(url: String): HttpURLConnection =
    (URL(url).openConnection() as HttpURLConnection).apply {
        connectTimeout = TIMEOUT_MS
        readTimeout = TIMEOUT_MS
        instanceFollowRedirects = true
        setRequestProperty("User-Agent", USER_AGENT)
    }

/** Fetches the latest release, or null when it is unavailable or not newer. Never throws. */
private suspend fun fetchNewerRelease(currentVersionName: String): ReleaseInfo? =
    withContext(Dispatchers.IO) {
        try {
            val conn = openConnection(LATEST_RELEASE_URL)
            try {
                conn.setRequestProperty("Accept", "application/vnd.github+json")
                if (conn.responseCode !in 200..299) return@withContext null
                val body = conn.inputStream.bufferedReader().use { it.readText() }
                parseLatestRelease(body)?.takeIf { newerRelease(currentVersionName, it.tag) }
            } finally {
                conn.disconnect()
            }
        } catch (e: Exception) {
            null
        }
    }

/** Streams [url] into [dest], reporting 0..1 progress when the length is known. False on any failure. */
private suspend fun downloadApk(url: String, dest: File, onProgress: (Float) -> Unit): Boolean =
    withContext(Dispatchers.IO) {
        try {
            val conn = openConnection(url)
            try {
                if (conn.responseCode !in 200..299) return@withContext false
                val total = conn.contentLengthLong
                var done = 0L
                conn.inputStream.use { input ->
                    dest.outputStream().use { out ->
                        val buf = ByteArray(64 * 1024)
                        while (true) {
                            val n = input.read(buf)
                            if (n < 0) break
                            out.write(buf, 0, n)
                            done += n
                            if (total > 0) onProgress(done.toFloat() / total)
                        }
                    }
                }
                true
            } finally {
                conn.disconnect()
            }
        } catch (e: Exception) {
            false
        }
    }

private fun launchInstaller(context: Context, apk: File) {
    val uri = FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", apk)
    val intent = Intent(Intent.ACTION_VIEW).apply {
        setDataAndType(uri, "application/vnd.android.package-archive")
        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
    }
    context.startActivity(intent)
}

/**
 * Settings card that checks GitHub for a newer date-tagged release on first
 * composition. Shows nothing when up to date or when the check fails.
 */
@Composable
fun UpdateCard() {
    val context = LocalContext.current
    val currentVersion = BuildConfig.VERSION_NAME
    val scope = rememberCoroutineScope()

    var release by remember { mutableStateOf<ReleaseInfo?>(null) }
    var downloading by remember { mutableStateOf(false) }
    var progress by remember { mutableFloatStateOf(0f) }
    var failed by remember { mutableStateOf(false) }

    LaunchedEffect(Unit) {
        release = fetchNewerRelease(currentVersion)
    }

    val info = release ?: return

    Surface(
        shape = RoundedCornerShape(20.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
    ) {
        Column(Modifier.padding(16.dp)) {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    "Update available · ${info.tag}",
                    style = MaterialTheme.typography.bodyLarge,
                    color = MaterialTheme.colorScheme.onSurface,
                    modifier = Modifier.weight(1f).padding(end = 12.dp),
                )
                if (!downloading) {
                    Button(onClick = {
                        if (!context.packageManager.canRequestPackageInstalls()) {
                            // Send the user to grant this app install rights, then they tap Update again.
                            context.startActivity(
                                Intent(
                                    Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                                    Uri.parse("package:${context.packageName}"),
                                ).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                            )
                            return@Button
                        }
                        failed = false
                        downloading = true
                        progress = 0f
                        scope.launch {
                            val dir = File(context.cacheDir, "apk-updates").apply { mkdirs() }
                            val apk = File(dir, "metanoia-update.apk")
                            val ok = downloadApk(info.apkUrl, apk) { progress = it }
                            downloading = false
                            if (ok) {
                                launchInstaller(context, apk)
                            } else {
                                failed = true
                            }
                        }
                    }) {
                        Text("Update")
                    }
                }
            }
            if (downloading) {
                LinearProgressIndicator(
                    progress = { progress },
                    modifier = Modifier.fillMaxWidth().padding(top = 12.dp),
                )
            }
            if (failed) {
                Text(
                    "Download failed. Check your connection and try again.",
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.error,
                    modifier = Modifier.padding(top = 8.dp),
                )
            }
        }
    }
}
