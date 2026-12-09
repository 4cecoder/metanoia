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
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.core.content.FileProvider
import com.bytecats.metanoia.core.CoreAction
import com.bytecats.metanoia.core.CoreState
import com.bytecats.metanoia.core.CoreViewModel
import com.bytecats.metanoia.core.NativeCore
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * Aggressive background auto-updater banner shown at the top of the app whenever a newer
 * release is detected. Automatically downloads and SHA-256-verifies the APK in the background
 * so tapping "Install" launches the Android installer with zero wait.
 */
@Composable
fun AutoUpdateBanner(core: CoreViewModel, state: CoreState) {
    val notice = state.updateNotice ?: return
    val context = LocalContext.current
    var downloading by remember(notice.tag) { mutableStateOf(false) }
    var stagedApk by remember(notice.tag) { mutableStateOf<File?>(null) }
    var error by remember(notice.tag) { mutableStateOf<String?>(null) }

    androidx.compose.runtime.LaunchedEffect(notice.tag) {
        downloading = true
        error = null
        val res = withContext(Dispatchers.IO) {
            runCatching {
                File(NativeCore.downloadUpdate(File(context.cacheDir, "apk-updates").absolutePath))
            }
        }
        downloading = false
        res.fold(
            onSuccess = { stagedApk = it },
            onFailure = { error = it.message ?: "download failed" },
        )
    }

    Surface(
        color = MaterialTheme.colorScheme.secondaryContainer,
        modifier = Modifier.fillMaxWidth().statusBarsPadding(),
    ) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Column(Modifier.weight(1f)) {
                val msg = when {
                    stagedApk != null -> "Metanoia ${notice.tag} ready to install"
                    downloading -> "Downloading Metanoia ${notice.tag}…"
                    error != null -> "Update ${notice.tag} failed: $error"
                    else -> "Metanoia ${notice.tag} available"
                }
                Text(msg, style = MaterialTheme.typography.labelLarge)
                if (downloading) {
                    LinearProgressIndicator(Modifier.fillMaxWidth().padding(top = 6.dp))
                }
            }
            if (stagedApk != null) {
                Button(onClick = {
                    val apk = stagedApk ?: return@Button
                    if (!context.packageManager.canRequestPackageInstalls()) {
                        context.startActivity(
                            Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${context.packageName}"))
                                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                        )
                        return@Button
                    }
                    install(context, apk)
                }) { Text("Install") }
            }
            TextButton(onClick = { core.dispatch(CoreAction.dismissUpdate()) }) { Text("Later") }
        }
    }
}

/**
 * Shows the core's update notice. The check, version comparison, download and SHA-256
 * verification all run in Rust (`metanoia-update`); this only hands the verified APK to
 * the system installer, which always asks the user to confirm.
 */
@Composable
fun UpdateCard(core: CoreViewModel, state: CoreState) {
    val notice = state.updateNotice ?: return
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }

    Surface(
        shape = RoundedCornerShape(20.dp),
        color = MaterialTheme.colorScheme.secondaryContainer,
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
    ) {
        Column(Modifier.padding(16.dp)) {
            Text("Metanoia ${notice.tag} is available", style = MaterialTheme.typography.titleSmall)
            if (busy) LinearProgressIndicator(Modifier.fillMaxWidth().padding(top = 12.dp))
            error?.let {
                Text(it, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.error, modifier = Modifier.padding(top = 8.dp))
            }
            Row(Modifier.fillMaxWidth().padding(top = 8.dp), horizontalArrangement = Arrangement.End, verticalAlignment = Alignment.CenterVertically) {
                TextButton(onClick = { core.dispatch(CoreAction.dismissUpdate()) }, enabled = !busy) { Text("Later") }
                Button(enabled = !busy, onClick = {
                    if (!context.packageManager.canRequestPackageInstalls()) {
                        context.startActivity(
                            Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${context.packageName}"))
                                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                        )
                        return@Button
                    }
                    busy = true
                    error = null
                    scope.launch {
                        val result = withContext(Dispatchers.IO) {
                            runCatching { NativeCore.downloadUpdate(File(context.cacheDir, "apk-updates").absolutePath) }
                        }
                        busy = false
                        result.fold(
                            onSuccess = { install(context, File(it)) },
                            onFailure = { error = "Update failed: ${it.message ?: "unknown error"}" },
                        )
                    }
                }) { Text("Update") }
            }
        }
    }
}

private fun install(context: Context, apk: File) {
    if (!apk.isFile) return
    runCatching {
        val uri = FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", apk)
        context.startActivity(
            Intent(Intent.ACTION_VIEW)
                .setDataAndType(uri, "application/vnd.android.package-archive")
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK),
        )
    }
}
