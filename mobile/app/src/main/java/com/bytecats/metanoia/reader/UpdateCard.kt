package com.bytecats.metanoia.reader

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.core.content.FileProvider
import com.bytecats.metanoia.core.CoreAction
import com.bytecats.metanoia.core.CoreState
import com.bytecats.metanoia.core.CoreViewModel
import com.bytecats.metanoia.core.NativeCore
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay

private val updates = UpdateCoordinator(CoroutineScope(SupervisorJob() + Dispatchers.IO), NativeCore::downloadUpdate)

private val Context.updateDir get() = File(cacheDir, "apk-updates")

private fun Context.canInstall(): Boolean = runCatching {
    packageManager.canRequestPackageInstalls()
}.getOrDefault(false)

/**
 * Keep one owner for Activity results in the scaffold, even when the Settings card is visible.
 * The download itself lives outside the Activity, so rotating never discards progress.
 */
@Composable
@Suppress("UNUSED_PARAMETER")
fun AutoUpdateBanner(core: CoreViewModel, state: CoreState, visible: Boolean = true) {
    val context = LocalContext.current
    val update by updates.state.collectAsState()
    val tag = state.updateNotice?.tag
    LaunchedEffect(tag) {
        if (tag != null) updates.ensure(context.updateDir, tag)
    }
    var permissionTag by rememberSaveable { mutableStateOf<String?>(null) }
    var installerTag by rememberSaveable { mutableStateOf<String?>(null) }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        // Unknown-source settings do not reliably report a result code. Query the actual grant.
        updates.permissionReturned(permissionTag, context.canInstall())
        permissionTag = null
    }
    val installer = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        updates.installerReturned(installerTag)
        installerTag = null
    }
    val current = update ?: return
    if (tag != null && tag != current.tag) return
    LaunchedEffect(current.tag, current.phase) {
        val file = updates.claim(current.tag, current.phase) ?: return@LaunchedEffect
        when (current.phase) {
            UpdatePhase.REQUEST_PERMISSION -> {
                permissionTag = current.tag
                try {
                    permission.launch(
                        Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.fromParts("package", context.packageName, null)),
                    )
                } catch (_: RuntimeException) {
                    updates.permissionReturned(permissionTag, false)
                    permissionTag = null
                }
            }
            UpdatePhase.OPEN_INSTALLER -> {
                installerTag = current.tag
                try {
                    val uri = FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", file)
                    installer.launch(
                        Intent(Intent.ACTION_VIEW)
                            .setDataAndType(uri, "application/vnd.android.package-archive")
                            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION),
                    )
                } catch (_: RuntimeException) {
                    updates.installerReturned(installerTag, failed = true)
                    installerTag = null
                }
            }
            else -> Unit
        }
    }
    if (visible && !current.collapsed) SharedUpdatePanel(current, banner = true)
}

@Composable
fun UpdateCard(core: CoreViewModel, state: CoreState) {
    val update by updates.state.collectAsState()
    val current = update
    if (current != null) {
        if (state.updateNotice == null || state.updateNotice.tag == current.tag) {
            SharedUpdatePanel(current, banner = false)
        }
        return
    }
    if (state.updateNotice != null) return
    // Let users recover a release permanently dismissed by an older version. Rust owns checks.
    var checking by rememberSaveable { mutableStateOf(false) }
    LaunchedEffect(checking, state.settings.lastUpdateCheckMillis) {
        if (checking) {
            delay(if (state.settings.lastUpdateCheckMillis > 0) 1_000L else 30_000L)
            checking = false
        }
    }
    TextButton(
        enabled = !checking, modifier = Modifier.padding(horizontal = 16.dp),
        onClick = {
            checking = true
            core.dispatch(CoreAction.updateSettings("dismissed_update_sha" to "", "last_update_check_millis" to 0L))
            core.dispatch(CoreAction.checkForUpdate(System.currentTimeMillis(), com.bytecats.metanoia.BuildConfig.VERSION_NAME))
        },
    ) { Text(if (checking) "Checking for updates…" else "Check for updates") }
}

@Composable
private fun SharedUpdatePanel(update: AppUpdate, banner: Boolean) {
    val context = LocalContext.current
    UpdatePanel(
        update, banner,
        onLater = { updates.later(update.tag) },
        onRetry = { updates.ensure(context.updateDir, update.tag, retry = true) },
        onInstall = { updates.requestInstall(update.tag, context.canInstall()) },
    )
}

@Composable
internal fun UpdatePanel(
    update: AppUpdate,
    banner: Boolean,
    onLater: () -> Unit,
    onRetry: () -> Unit,
    onInstall: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val status = update.message ?: when (update.phase) {
        UpdatePhase.CONNECTING -> "Connecting…"
        UpdatePhase.DOWNLOADING -> update.progressText
        UpdatePhase.VERIFYING -> "Verifying SHA-256…"
        UpdatePhase.FAILED -> "Download failed."
        UpdatePhase.READY -> "Verified · ${update.sizeText}"
        UpdatePhase.REQUEST_PERMISSION, UpdatePhase.WAIT_PERMISSION -> "Waiting for install permission…"
        UpdatePhase.OPEN_INSTALLER, UpdatePhase.WAIT_INSTALLER -> "Opening installer…"
    }
    val active = update.phase in listOf(UpdatePhase.CONNECTING, UpdatePhase.DOWNLOADING, UpdatePhase.VERIFYING)
    val action = update.phase == UpdatePhase.READY || update.phase == UpdatePhase.FAILED
    val padding = if (banner) Modifier.statusBarsPadding() else Modifier.padding(horizontal = 16.dp, vertical = 8.dp)
    Surface(
        modifier = padding.fillMaxWidth(),
        shape = RoundedCornerShape(if (banner) 0.dp else 18.dp),
        color = colors.secondaryContainer,
        contentColor = colors.onSecondaryContainer,
    ) {
        Column(Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) {
            val stack = action && (LocalConfiguration.current.screenWidthDp < 380 || LocalDensity.current.fontScale > 1.2f)
            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                    Text(
                        if (update.phase == UpdatePhase.DOWNLOADING) "Downloading ${update.tag}" else "Metanoia ${update.tag}",
                        style = MaterialTheme.typography.titleSmall,
                        fontWeight = FontWeight.SemiBold,
                    )
                    Text(
                        status,
                        modifier = if (active) Modifier else Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                        style = MaterialTheme.typography.bodyMedium,
                    )
                }
                if (banner) {
                    TextButton(
                        onClick = onLater,
                        colors = ButtonDefaults.textButtonColors(contentColor = colors.onSecondaryContainer),
                    ) { Text("Later") }
                }
                if (action && !stack) UpdateAction(update.phase, onRetry, onInstall)
            }
            if (active) {
                val modifier = Modifier.fillMaxWidth().padding(top = 6.dp).height(6.dp)
                val track = colors.onSecondaryContainer.copy(alpha = .17f)
                val fraction = update.fraction
                if (fraction != null && update.phase == UpdatePhase.DOWNLOADING) {
                    LinearProgressIndicator(
                        progress = { fraction }, modifier = modifier,
                        color = colors.onSecondaryContainer, trackColor = track,
                    )
                } else {
                    LinearProgressIndicator(modifier = modifier, color = colors.onSecondaryContainer, trackColor = track)
                }
            }
            if (stack) UpdateAction(update.phase, onRetry, onInstall)
        }
    }
}

@Composable
private fun UpdateAction(phase: UpdatePhase, retry: () -> Unit, install: () -> Unit) {
    if (phase == UpdatePhase.READY) {
        Button(onClick = install) { Text("Install") }
    } else {
        Button(onClick = retry) { Text("Retry") }
    }
}
