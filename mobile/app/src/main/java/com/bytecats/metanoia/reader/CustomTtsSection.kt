package com.bytecats.metanoia.reader

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.BitmapFactory
import androidx.compose.ui.graphics.asImageBitmap
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.painterResource
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Add
import androidx.compose.material.icons.outlined.AutoAwesome
import androidx.compose.material.icons.outlined.CheckCircle
import androidx.compose.material.icons.outlined.DeleteOutline
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.ErrorOutline
import androidx.compose.material.icons.outlined.Face
import androidx.compose.material.icons.outlined.FileOpen
import androidx.compose.material.icons.outlined.Memory
import androidx.compose.material.icons.outlined.Mic
import androidx.compose.material.icons.outlined.PlayArrow
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.outlined.Stop
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import com.bytecats.metanoia.core.CoreViewModel
import com.bytecats.metanoia.core.CustomTtsStatus
import com.bytecats.metanoia.core.HardwareInfo
import com.bytecats.metanoia.core.NativeCore
import com.bytecats.metanoia.core.Settings
import com.bytecats.metanoia.core.VoiceTranscript
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

@OptIn(ExperimentalFoundationApi::class, ExperimentalMaterial3Api::class)
@Composable
internal fun CustomTtsControls(
    core: CoreViewModel,
    s: Settings,
    onOpenStudio: () -> Unit,
    set: (Array<Pair<String, Any?>>) -> Unit,
) {
    val context = LocalContext.current
    val haptics = LocalHapticFeedback.current
    val scope = rememberCoroutineScope()
    val modelsDir = remember(s.customModelDir) { resolveModelsDir(context, s.customModelDir) }
    val voicesDir = remember { File(context.filesDir, "voices").apply { mkdirs() } }

    var hw by remember { mutableStateOf<HardwareInfo?>(null) }
    var status by remember { mutableStateOf<CustomTtsStatus?>(null) }
    var lastError by remember { mutableStateOf("") }
    var refreshTick by remember { mutableIntStateOf(0) }
    var showAddDialog by rememberSaveable { mutableStateOf(false) }
    var showEngineDetails by rememberSaveable { mutableStateOf(false) }
    var pendingDeleteVoice by remember { mutableStateOf<String?>(null) }
    var contextMenuVoice by remember { mutableStateOf<com.bytecats.metanoia.core.CustomVoiceEntry?>(null) }
    var editingVoice by remember { mutableStateOf<com.bytecats.metanoia.core.CustomVoiceEntry?>(null) }
    var avatarStudioVoice by remember { mutableStateOf<String?>(null) }
    var avatarStatusMsg by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(Unit) {
        hw = runCatching {
            withContext(Dispatchers.IO) { HardwareInfo.fromJson(NativeCore.hardwareInfoJson()) }
        }.getOrNull()
    }

    LaunchedEffect(modelsDir, voicesDir, refreshTick, s.useNativeTts) {
        status = runCatching {
            withContext(Dispatchers.IO) {
                CustomTtsStatus.fromJson(
                    NativeCore.ttsStatusJson(modelsDir.absolutePath, voicesDir.absolutePath),
                )
            }
        }.getOrNull()
        core.checkTtsError { err -> lastError = err }
    }

    Text("Narration Engine", style = MaterialTheme.typography.bodyMedium)
    SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().padding(top = 6.dp, bottom = 12.dp)) {
        val options = listOf(true to "System TTS", false to "Custom Qwen3")
        options.forEachIndexed { i, (useNative, label) ->
            SegmentedButton(
                selected = s.useNativeTts == useNative,
                onClick = { set(arrayOf("use_native_tts" to useNative)) },
                shape = SegmentedButtonDefaults.itemShape(i, options.size),
            ) { Text(label) }
        }
    }

    if (!s.useNativeTts) {
        // 1. Narrators front & center (single clean Voice Studio CTA, no redundant Quick dialog)
        val voiceList = status?.voices.orEmpty()
        Row(
            Modifier.fillMaxWidth().padding(bottom = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Column {
                Text("Narrators", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                Text(
                    "Tap to select · Hold for options",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            if (voiceList.isNotEmpty()) {
                OutlinedButton(onClick = onOpenStudio) {
                    Icon(Icons.Outlined.Add, contentDescription = null)
                    Spacer(Modifier.width(4.dp))
                    Text("Studio")
                }
            }
        }

        if (lastError.isNotBlank()) {
            Surface(
                shape = RoundedCornerShape(12.dp),
                color = MaterialTheme.colorScheme.errorContainer,
                modifier = Modifier.fillMaxWidth().padding(bottom = 8.dp),
            ) {
                Text(
                    lastError,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onErrorContainer,
                    modifier = Modifier.padding(10.dp),
                )
            }
        }

        if (!avatarStatusMsg.isNullOrBlank()) {
            Surface(
                shape = RoundedCornerShape(12.dp),
                color = MaterialTheme.colorScheme.secondaryContainer,
                modifier = Modifier.fillMaxWidth().padding(bottom = 8.dp),
            ) {
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text(
                        avatarStatusMsg.orEmpty(),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSecondaryContainer,
                        modifier = Modifier.weight(1f),
                    )
                    TextButton(onClick = { avatarStatusMsg = null }) { Text("Dismiss") }
                }
            }
        }

        if (voiceList.isEmpty()) {
            Surface(
                shape = RoundedCornerShape(14.dp),
                color = MaterialTheme.colorScheme.surfaceContainer,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("No cloned narrators yet", style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
                    Text(
                        "Clone a voice from YouTube, your mic, or a WAV clip in Voice Studio.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Button(onClick = onOpenStudio) { Text("Open Voice Studio") }
                }
            }
        } else {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                voiceList.forEach { v ->
                    val chosen = s.selectedVoice.equals(v.name, ignoreCase = true)
                    Surface(
                        shape = RoundedCornerShape(14.dp),
                        color = if (chosen) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surfaceContainer,
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(14.dp))
                            .combinedClickable(
                                onClick = { set(arrayOf("selected_voice" to v.name)) },
                                onLongClick = {
                                    haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                                    contextMenuVoice = v
                                },
                            ),
                    ) {
                        Row(
                            Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            VoiceAvatar(v.name, voicesDir = voicesDir)
                            Column(Modifier.padding(start = 12.dp).weight(1f)) {
                                Text(
                                    friendlyVoiceName(v.name),
                                    style = MaterialTheme.typography.titleSmall,
                                    fontWeight = if (chosen) FontWeight.SemiBold else FontWeight.Medium,
                                    color = if (chosen) MaterialTheme.colorScheme.onPrimaryContainer else MaterialTheme.colorScheme.onSurface,
                                )
                                val meta = buildList {
                                    add(if (v.clone) "Cloned voice" else "Built-in Qwen3")
                                    if (v.clone && v.hasTranscript) add("High-Fidelity ICL")
                                    if (v.clone && v.prepCached) add("Warm")
                                }.joinToString(" · ")
                                Text(
                                    meta,
                                    style = MaterialTheme.typography.labelSmall,
                                    color = if (chosen) MaterialTheme.colorScheme.onPrimaryContainer.copy(alpha = 0.8f) else MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                            IconButton(
                                enabled = status?.ready == true,
                                onClick = {
                                    set(arrayOf("use_native_tts" to false, "selected_voice" to v.name))
                                    core.dispatch(com.bytecats.metanoia.core.CoreAction.ttsTestVoice())
                                },
                            ) {
                                Icon(Icons.Outlined.PlayArrow, contentDescription = "Audition voice")
                            }
                        }
                    }
                }
            }
        }

        val menuTarget = contextMenuVoice
        if (menuTarget != null) {
            val hasAvatar = remember(menuTarget.name, refreshTick) {
                hasChibiAvatar(context, voicesDir, menuTarget.name)
            }
            val customAvatarFile = VoiceAvatarStudio.avatarFile(voicesDir, menuTarget.name)
            ModalBottomSheet(onDismissRequest = { contextMenuVoice = null }) {
                Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp)) {
                    Row(
                        Modifier.fillMaxWidth().padding(bottom = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        VoiceAvatar(menuTarget.name, voicesDir = voicesDir, sizeDp = 52)
                        Column(Modifier.padding(start = 14.dp).weight(1f)) {
                            Text(
                                friendlyVoiceName(menuTarget.name),
                                style = MaterialTheme.typography.titleMedium,
                                fontWeight = FontWeight.SemiBold,
                            )
                            Text(
                                if (hasAvatar) "Chibi avatar active · 256x256 PNG" else "No chibi avatar yet",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                    HorizontalDivider()
                    ListItem(
                        headlineContent = { Text("Audition Narrator") },
                        supportingContent = { Text("Speak a quick sample with this voice") },
                        leadingContent = { Icon(Icons.Outlined.PlayArrow, contentDescription = null) },
                        modifier = Modifier.clickable(enabled = status?.ready == true) {
                            contextMenuVoice = null
                            set(arrayOf("use_native_tts" to false, "selected_voice" to menuTarget.name))
                            core.dispatch(com.bytecats.metanoia.core.CoreAction.ttsTestVoice())
                        },
                    )
                    ListItem(
                        headlineContent = { Text(if (hasAvatar) "Change Chibi Avatar" else "Add Chibi Avatar") },
                        supportingContent = { Text("Load previous photo or pick a new portrait + style reference") },
                        leadingContent = { Icon(Icons.Outlined.Face, contentDescription = null) },
                        modifier = Modifier.clickable {
                            contextMenuVoice = null
                            avatarStudioVoice = menuTarget.name
                        },
                    )
                    ListItem(
                        headlineContent = { Text(if (hasAvatar) "Regenerate Gold Crest Badge" else "Generate Instant Gold Crest") },
                        supportingContent = { Text("Instant 256x256 illuminated-manuscript badge (offline)") },
                        leadingContent = { Icon(Icons.Outlined.AutoAwesome, contentDescription = null) },
                        modifier = Modifier.clickable {
                            val name = menuTarget.name
                            contextMenuVoice = null
                            scope.launch {
                                runCatching {
                                    withContext(Dispatchers.IO) {
                                        VoiceAvatarStudio.saveCrestBadge(voicesDir, name)
                                    }
                                }.onSuccess {
                                    avatarStatusMsg = "Generated gold crest avatar for ${friendlyVoiceName(name)}"
                                    refreshTick++
                                }.onFailure { err ->
                                    avatarStatusMsg = "Avatar error: ${err.message}"
                                }
                            }
                        },
                    )
                    if (customAvatarFile.isFile) {
                        ListItem(
                            headlineContent = { Text("Remove Custom Avatar") },
                            supportingContent = { Text("Revert to packaged chibi or monogram") },
                            leadingContent = { Icon(Icons.Outlined.Refresh, contentDescription = null) },
                            modifier = Modifier.clickable {
                                customAvatarFile.delete()
                                contextMenuVoice = null
                                avatarStatusMsg = "Removed custom avatar for ${friendlyVoiceName(menuTarget.name)}"
                                refreshTick++
                            },
                        )
                    }
                    if (menuTarget.clone) {
                        ListItem(
                            headlineContent = { Text("Edit Voice & Transcript") },
                            supportingContent = { Text("Edit ICL transcript or run Whisper Magic Transcribe") },
                            leadingContent = { Icon(Icons.Outlined.Edit, contentDescription = null) },
                            modifier = Modifier.clickable {
                                contextMenuVoice = null
                                editingVoice = menuTarget
                            },
                        )
                        ListItem(
                            headlineContent = { Text("Delete Voice", color = MaterialTheme.colorScheme.error) },
                            supportingContent = { Text("Remove cloned WAV, cache, and avatar") },
                            leadingContent = {
                                Icon(
                                    Icons.Outlined.DeleteOutline,
                                    contentDescription = null,
                                    tint = MaterialTheme.colorScheme.error,
                                )
                            },
                            modifier = Modifier.clickable {
                                contextMenuVoice = null
                                pendingDeleteVoice = menuTarget.name
                            },
                        )
                    }
                    Spacer(Modifier.height(18.dp))
                }
            }
        }

        val avatarTarget = avatarStudioVoice
        if (avatarTarget != null) {
            ChibiAvatarStudioDialog(
                voiceName = avatarTarget,
                voicesDir = voicesDir,
                modelsDir = modelsDir,
                onOpenModels = {
                    avatarStudioVoice = null
                    onOpenStudio()
                },
                onDismiss = { avatarStudioVoice = null },
                onSaved = { msg ->
                    avatarStudioVoice = null
                    avatarStatusMsg = msg
                    refreshTick++
                },
            )
        }

        val editTarget = editingVoice
        if (editTarget != null) {
            EditVoiceTranscriptDialog(
                voiceName = editTarget.name,
                voicesDir = voicesDir,
                modelsDir = modelsDir,
                onDismiss = { editingVoice = null },
                onSaved = {
                    editingVoice = null
                    avatarStatusMsg = "Updated transcript & cleared cache for ${friendlyVoiceName(editTarget.name)}"
                    refreshTick++
                },
            )
        }

        val toDelete = pendingDeleteVoice
        if (toDelete != null) {
            AlertDialog(
                onDismissRequest = { pendingDeleteVoice = null },
                title = { Text("Delete ${friendlyVoiceName(toDelete)}?") },
                text = { Text("This removes the cloned WAV, cached prep, and avatar from this device.") },
                confirmButton = {
                    Button(onClick = {
                        pendingDeleteVoice = null
                        val wasChosen = s.selectedVoice.equals(toDelete, ignoreCase = true)
                        val fallback = voiceList.firstOrNull { !it.name.equals(toDelete, ignoreCase = true) }?.name
                        scope.launch {
                            runCatching {
                                withContext(Dispatchers.IO) {
                                    NativeCore.deleteVoice(voicesDir.absolutePath, toDelete)
                                }
                            }
                            if (wasChosen) {
                                if (fallback != null) {
                                    set(arrayOf("selected_voice" to fallback))
                                } else {
                                    set(arrayOf("use_native_tts" to true))
                                }
                            }
                            refreshTick++
                        }
                    }) { Text("Delete") }
                },
                dismissButton = {
                    TextButton(onClick = { pendingDeleteVoice = null }) { Text("Cancel") }
                },
            )
        }

        // 2. Compact collapsible Engine & Hardware drawer below Narrators
        Spacer(Modifier.height(14.dp))
        Surface(
            shape = RoundedCornerShape(14.dp),
            color = MaterialTheme.colorScheme.surfaceContainerLow,
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(14.dp))
                .clickable { showEngineDetails = !showEngineDetails },
        ) {
            Row(
                Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Column(Modifier.weight(1f)) {
                    Text(
                        "Engine, Models & Hardware",
                        style = MaterialTheme.typography.labelLarge,
                        fontWeight = FontWeight.SemiBold,
                    )
                    val summary = buildList {
                        add(if (status?.ready == true) "Models ready" else "Models needed")
                        hw?.soc?.let { add(it) }
                    }.joinToString(" · ")
                    Text(summary, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                Text(
                    if (showEngineDetails) "Hide" else "Details",
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.primary,
                )
            }
        }

        if (showEngineDetails) {
            Spacer(Modifier.height(10.dp))
            ModelsStatusCard(
                status = status,
                customModelDir = s.customModelDir,
                lastError = lastError,
                onCustomDirSave = { newDir ->
                    set(arrayOf("custom_model_dir" to newDir))
                    refreshTick++
                },
                onRefresh = { refreshTick++ },
            )
            Spacer(Modifier.height(10.dp))
            hw?.let { HardwareCard(it) }
        }
    }

    Spacer(Modifier.height(14.dp))
    RemoteServerDeepSettingsCard()

    if (showAddDialog) {
        AddVoiceCloneDialog(
            voicesDir = voicesDir,
            onDismiss = { showAddDialog = false },
            onSaved = { savedName ->
                set(arrayOf("selected_voice" to savedName))
                showAddDialog = false
                refreshTick++
            },
        )
    }
}

private fun friendlyVoiceName(raw: String): String = when (raw.lowercase()) {
    "default" -> "Qwen3 Default"
    "scourby" -> "Alexander Scourby"
    "roumie" -> "Jonathan Roumie"
    "lennox" -> "Prof. John Lennox"
    "dawkins" -> "Richard Dawkins"
    "jordan" -> "Jordan Peterson"
    "tovia" -> "Rabbi Tovia Singer"
    "shapiro" -> "Ben Shapiro"
    "mari" -> "Mar Mari Emmanuel"
    "shamoun" -> "Sam Shamoun"
    "tommy" -> "Tommy"
    else -> raw.replace('_', ' ').replaceFirstChar { it.uppercase() }
}

private fun hasChibiAvatar(context: android.content.Context, voicesDir: File, name: String): Boolean {
    if (VoiceAvatarStudio.avatarFile(voicesDir, name).isFile) return true
    val key = "voice_${name.lowercase().replace(Regex("[^a-z0-9_]"), "")}"
    return context.resources.getIdentifier(key, "drawable", context.packageName) != 0
}

@Composable
private fun ChibiAvatarStudioDialog(
    voiceName: String,
    voicesDir: File,
    modelsDir: File,
    onOpenModels: () -> Unit,
    onDismiss: () -> Unit,
    onSaved: (String) -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val savedRefFile = remember(voiceName, voicesDir) {
        VoiceAvatarStudio.referencePhotoFile(voicesDir, voiceName)
    }
    val existingAvatarFile = remember(voiceName, voicesDir) {
        VoiceAvatarStudio.avatarFile(voicesDir, voiceName)
    }
    val neuralModelReady = remember(modelsDir) {
        File(modelsDir, "sdxs-512-0.9-chibi-q4.gguf").let { it.isFile && it.length() > 10_000_000L }
    }
    var refTick by remember { mutableIntStateOf(0) }
    var activeRefFile by remember(voiceName) {
        mutableStateOf<File?>(
            when {
                savedRefFile.isFile -> savedRefFile
                existingAvatarFile.isFile -> existingAvatarFile
                else -> null
            },
        )
    }
    var celShade by remember { mutableStateOf(true) }
    var busy by remember { mutableStateOf(false) }
    var progress by remember { mutableStateOf(0f) }
    var statusText by remember { mutableStateOf<String?>(null) }

    val picker = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.GetContent(),
    ) { uri ->
        if (uri != null) {
            busy = true
            progress = 0.2f
            statusText = "Loading reference photo..."
            scope.launch {
                val res = runCatching {
                    withContext(Dispatchers.IO) {
                        VoiceAvatarStudio.saveReferencePhoto(context, uri, voicesDir, voiceName)
                    }
                }
                busy = false
                progress = 0f
                res.onSuccess { f ->
                    activeRefFile = f
                    refTick++
                    statusText = "Reference photo loaded & saved for future edits."
                }.onFailure { err ->
                    statusText = "Could not load photo: ${err.message}"
                }
            }
        }
    }

    val refBitmap = remember(activeRefFile?.absolutePath, activeRefFile?.lastModified(), refTick) {
        activeRefFile?.takeIf { it.isFile }?.let { f ->
            runCatching { BitmapFactory.decodeFile(f.absolutePath)?.asImageBitmap() }.getOrNull()
        }
    }

    AlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text("Chibi Avatar Studio · ${friendlyVoiceName(voiceName)}") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Surface(
                    shape = RoundedCornerShape(10.dp),
                    color = MaterialTheme.colorScheme.surfaceContainerHigh,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Row(
                        Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween,
                    ) {
                        Column(Modifier.weight(1f)) {
                            Text(
                                if (neuralModelReady) "Neural Chibi Engine Ready" else "On-Device Cel-Shade Stylizer Active",
                                style = MaterialTheme.typography.labelMedium,
                                fontWeight = FontWeight.SemiBold,
                            )
                            Text(
                                if (neuralModelReady) {
                                    "Uses reference photo + style spec"
                                } else {
                                    "Cartoon ink + cel shading runs offline (~100ms). Optional SDXS model in Models."
                                },
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        if (!neuralModelReady) {
                            TextButton(onClick = onOpenModels) { Text("Models") }
                        }
                    }
                }
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.weight(1f)) {
                        if (refBitmap != null) {
                            Image(
                                bitmap = refBitmap,
                                contentDescription = "Selected reference photo",
                                contentScale = ContentScale.Crop,
                                modifier = Modifier.size(80.dp).clip(CircleShape),
                            )
                        } else {
                            VoiceAvatar(voiceName, voicesDir = voicesDir, sizeDp = 80)
                        }
                        Spacer(Modifier.height(4.dp))
                        Text(
                            if (refBitmap != null) "Reference Photo" else "No Photo Loaded",
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.weight(1f)) {
                        VoiceAvatar("lennox", voicesDir = voicesDir, sizeDp = 80)
                        Spacer(Modifier.height(4.dp))
                        Text(
                            "Chibi Style Spec",
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
                SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                    listOf(true to "Cel-Shade Chibi", false to "Clean Photo").forEachIndexed { i, (flag, lbl) ->
                        SegmentedButton(
                            selected = celShade == flag,
                            onClick = { celShade = flag },
                            shape = SegmentedButtonDefaults.itemShape(i, 2),
                        ) { Text(lbl) }
                    }
                }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
                    if (savedRefFile.isFile || existingAvatarFile.isFile) {
                        OutlinedButton(
                            enabled = !busy,
                            onClick = {
                                activeRefFile = if (savedRefFile.isFile) savedRefFile else existingAvatarFile
                                refTick++
                                statusText = "Loaded previous photo as reference."
                            },
                            modifier = Modifier.weight(1f),
                        ) { Text("Load Previous") }
                    }
                    OutlinedButton(
                        enabled = !busy,
                        onClick = { picker.launch("image/*") },
                        modifier = Modifier.weight(1f),
                    ) { Text(if (refBitmap != null) "Pick New Photo" else "Pick Photo") }
                }
                if (busy) {
                    androidx.compose.material3.LinearProgressIndicator(
                        progress = { progress.coerceIn(0.05f, 1f) },
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                statusText?.let {
                    Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.primary)
                }
            }
        },
        confirmButton = {
            Button(
                enabled = !busy && activeRefFile?.isFile == true,
                onClick = {
                    val ref = activeRefFile ?: return@Button
                    busy = true
                    progress = 0.1f
                    statusText = "Starting stylizer pipeline..."
                    scope.launch {
                        val res = runCatching {
                            withContext(Dispatchers.IO) {
                                VoiceAvatarStudio.savePhotoBadgeFromFile(
                                    refFile = ref,
                                    voicesDir = voicesDir,
                                    voiceName = voiceName,
                                    celShadeChibi = celShade,
                                    onProgress = { frac, msg ->
                                        scope.launch(Dispatchers.Main) {
                                            progress = frac
                                            statusText = msg
                                        }
                                    },
                                )
                            }
                        }
                        busy = false
                        res.onSuccess {
                            onSaved(
                                if (celShade) {
                                    "Stylized 256x256 cel-shade chibi badge for ${friendlyVoiceName(voiceName)}"
                                } else {
                                    "Crafted 256x256 portrait badge for ${friendlyVoiceName(voiceName)}"
                                },
                            )
                        }.onFailure { err ->
                            statusText = "Error: ${err.message}"
                        }
                    }
                },
            ) { Text(if (busy) "Crafting..." else if (celShade) "Stylize Chibi" else "Craft Badge") }
        },
        dismissButton = {
            TextButton(enabled = !busy, onClick = onDismiss) { Text("Cancel") }
        },
    )
}

@Composable
private fun EditVoiceTranscriptDialog(
    voiceName: String,
    voicesDir: File,
    modelsDir: File,
    onDismiss: () -> Unit,
    onSaved: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    val wavFile = remember(voiceName, voicesDir) { File(voicesDir, "$voiceName.wav") }
    var saved by remember(voiceName, voicesDir) { mutableStateOf<VoiceTranscript?>(null) }
    var transcript by remember(voiceName, voicesDir) { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var statusText by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(voiceName, voicesDir) {
        runCatching {
            withContext(Dispatchers.IO) {
                VoiceTranscript.fromRegistry(File(voicesDir, "voices.json").readText(), voiceName)
            }
        }.onSuccess {
            saved = it
            transcript = it.original
        }.onFailure {
            statusText = "Unable to read the stored transcript. Reopen the voice and try again."
        }
    }

    AlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text("Edit ${friendlyVoiceName(voiceName)}") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(
                    "Accurate transcripts dramatically improve Qwen3 ICL voice fidelity.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                OutlinedTextField(
                    enabled = !busy && saved != null,
                    value = transcript,
                    onValueChange = { transcript = it },
                    label = { Text("Reference transcript") },
                    minLines = 3,
                    maxLines = 6,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedButton(
                    enabled = !busy && saved != null && wavFile.isFile,
                    onClick = {
                        busy = true
                        statusText = "Running Whisper Magic Transcribe..."
                        scope.launch {
                            val res = runCatching {
                                withContext(Dispatchers.IO) {
                                    NativeCore.transcribeClip(
                                        modelsDir = modelsDir.absolutePath,
                                        wavPath = wavFile.absolutePath,
                                        startSec = 0.0,
                                        endSec = 30.0,
                                    )
                                }
                            }
                            busy = false
                            res.onSuccess { heard ->
                                if (heard.isNotBlank()) {
                                    transcript = heard.trim()
                                    statusText = "Whisper filled transcript (${heard.split(' ').size} words)."
                                } else {
                                    statusText = "Whisper heard silence or model not downloaded."
                                }
                            }.onFailure { err ->
                                statusText = "Whisper error: ${err.message}"
                            }
                        }
                    },
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Icon(Icons.Outlined.AutoAwesome, contentDescription = null)
                    Spacer(Modifier.width(6.dp))
                    Text("Magic Transcribe (Whisper)")
                }
                statusText?.let {
                    Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.primary)
                }
            }
        },
        confirmButton = {
            Button(
                enabled = !busy && saved?.changed(transcript) == true && wavFile.isFile,
                onClick = {
                    busy = true
                    scope.launch {
                        val res = runCatching {
                            withContext(Dispatchers.IO) {
                                NativeCore.registerVoice(
                                    voicesDir = voicesDir.absolutePath,
                                    name = voiceName,
                                    wavPath = wavFile.absolutePath,
                                    transcript = transcript.trim(),
                                )
                            }
                        }
                        busy = false
                        res.onSuccess { onSaved() }.onFailure { err ->
                            statusText = "Save error: ${err.message}"
                        }
                    }
                },
            ) { Text("Save") }
        },
        dismissButton = {
            TextButton(enabled = !busy, onClick = onDismiss) { Text("Cancel") }
        },
    )
}

@Composable
internal fun VoiceAvatar(name: String, voicesDir: File? = null, sizeDp: Int = 44) {
    val ctx = LocalContext.current
    val dir = voicesDir ?: File(ctx.filesDir, "voices")
    val f = VoiceAvatarStudio.avatarFile(dir, name)
    val mtime = if (f.isFile) f.lastModified() else 0L
    val customBitmap = remember(name, dir.absolutePath, mtime) {
        if (mtime > 0L) runCatching { BitmapFactory.decodeFile(f.absolutePath)?.asImageBitmap() }.getOrNull() else null
    }
    val key = "voice_${name.lowercase().replace(Regex("[^a-z0-9_]"), "")}"
    val resId = remember(key) {
        ctx.resources.getIdentifier(key, "drawable", ctx.packageName)
    }
    if (customBitmap != null) {
        Image(
            bitmap = customBitmap,
            contentDescription = "$name avatar",
            contentScale = ContentScale.Crop,
            modifier = Modifier
                .size(sizeDp.dp)
                .clip(CircleShape),
        )
    } else if (resId != 0) {
        Image(
            painter = painterResource(resId),
            contentDescription = "$name avatar",
            contentScale = ContentScale.Crop,
            modifier = Modifier
                .size(sizeDp.dp)
                .clip(CircleShape),
        )
    } else {
        Surface(
            shape = CircleShape,
            color = MaterialTheme.colorScheme.primaryContainer,
            modifier = Modifier.size(sizeDp.dp),
        ) {
            Box(contentAlignment = Alignment.Center) {
                Text(
                    name.take(1).uppercase(),
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.Bold,
                    color = MaterialTheme.colorScheme.onPrimaryContainer,
                )
            }
        }
    }
}

@Composable
private fun HardwareCard(hw: HardwareInfo) {
    Surface(
        shape = RoundedCornerShape(16.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(14.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Outlined.Memory, contentDescription = null, tint = MaterialTheme.colorScheme.primary)
                Spacer(Modifier.width(8.dp))
                Text(hw.soc, style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
            }
            Text(
                hw.backend,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(top = 4.dp),
            )
            val isa = buildList {
                add(hw.arch)
                if (hw.neonDotprod) add("NEON dotprod")
                if (hw.neonI8mm) add("i8mm")
                if (hw.neonFp16) add("fp16")
                if (hw.perfCoreIds.isNotEmpty()) add("CPUs ${hw.perfCoreIds.joinToString(",")}")
            }.joinToString(" · ")
            Text(
                isa,
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.primary,
                modifier = Modifier.padding(top = 4.dp),
            )
            if (hw.tpuNote.isNotBlank()) {
                Text(
                    hw.tpuNote,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(top = 6.dp),
                )
            }
        }
    }
}

@Composable
private fun ModelsStatusCard(
    status: CustomTtsStatus?,
    customModelDir: String,
    lastError: String,
    onCustomDirSave: (String) -> Unit,
    onRefresh: () -> Unit,
) {
    var dirInput by remember(customModelDir) { mutableStateOf(customModelDir) }
    Surface(
        shape = RoundedCornerShape(16.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(14.dp)) {
            Row(
                Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Text(
                    if (status?.ready == true) "Qwen3 Models Ready" else "Qwen3 Models Needed",
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.SemiBold,
                )
                IconButton(onClick = onRefresh) {
                    Icon(Icons.Outlined.Refresh, contentDescription = "Refresh models")
                }
            }
            if (status != null) {
                ModelRow(status.talkerFile, status.talkerPresent, status.talkerBytes)
                ModelRow(status.codecFile, status.codecPresent, status.codecBytes)
                Text(
                    "Folder: ${status.modelsDir}",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(top = 6.dp),
                )
                if (!status.ready) {
                    Text(
                        "Copy both Q8_0 GGUF files into that folder (or set a custom path below) to synthesize custom voices on-device.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(top = 4.dp),
                    )
                }
            }
            if (lastError.isNotBlank()) {
                Text(
                    "Last error: $lastError",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.error,
                    modifier = Modifier.padding(top = 6.dp),
                )
            }
            OutlinedTextField(
                value = dirInput,
                onValueChange = { dirInput = it },
                label = { Text("Custom model folder (optional)") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
            )
            if (dirInput != customModelDir) {
                TextButton(onClick = { onCustomDirSave(dirInput.trim()) }) {
                    Text("Apply folder")
                }
            }
        }
    }
}

@Composable
private fun ModelRow(fileName: String, present: Boolean, bytes: Long) {
    Row(
        Modifier.fillMaxWidth().padding(top = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            if (present) Icons.Outlined.CheckCircle else Icons.Outlined.ErrorOutline,
            contentDescription = null,
            tint = if (present) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.error,
        )
        Spacer(Modifier.width(8.dp))
        val sizeLabel = if (present) "${bytes / (1024 * 1024)} MB" else "missing"
        Text(
            "$fileName ($sizeLabel)",
            style = MaterialTheme.typography.bodySmall,
        )
    }
}

@Composable
private fun AddVoiceCloneDialog(
    voicesDir: File,
    onDismiss: () -> Unit,
    onSaved: (String) -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val recorder = remember { VoiceRecorder() }
    val stagingWav = remember { File(context.cacheDir, "voice_clone_staging.wav") }

    var name by remember { mutableStateOf("") }
    var transcript by remember { mutableStateOf("") }
    var clipReady by remember { mutableStateOf(false) }
    var clipLabel by remember { mutableStateOf("No clip recorded or imported yet") }
    var recording by remember { mutableStateOf(false) }
    var elapsedSecs by remember { mutableIntStateOf(0) }
    var saving by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }

    DisposableEffect(Unit) {
        onDispose { recorder.cancel() }
    }

    LaunchedEffect(recording) {
        if (recording) {
            elapsedSecs = 0
            while (recording) {
                delay(1_000)
                elapsedSecs++
            }
        }
    }

    fun startRecording() {
        error = null
        runCatching {
            recorder.start()
            recording = true
            clipReady = false
            clipLabel = "Recording..."
        }.onFailure { error = it.message ?: "Could not start recording" }
    }

    val permLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { granted ->
        if (granted) startRecording() else error = "Microphone permission is required to record a voice clip"
    }

    val importLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.OpenDocument(),
    ) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        error = null
        scope.launch {
            runCatching {
                withContext(Dispatchers.IO) { VoiceRecorder.copyUriToFile(context, uri, stagingWav) }
            }.onSuccess {
                clipReady = true
                clipLabel = "Imported WAV (${stagingWav.length() / 1024} KB)"
            }.onFailure {
                error = it.message ?: "Could not import WAV"
            }
        }
    }

    AlertDialog(
        onDismissRequest = {
            if (!saving) {
                recorder.cancel()
                onDismiss()
            }
        },
        title = { Text("Add Custom Voice Clone") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text("Voice name") },
                    placeholder = { Text("e.g. reader_baritone") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = transcript,
                    onValueChange = { transcript = it },
                    label = { Text("Transcript (optional, improves clone)") },
                    placeholder = { Text("Exact words spoken in the 10-20s clip") },
                    maxLines = 3,
                    modifier = Modifier.fillMaxWidth(),
                )
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    if (recording) {
                        Button(
                            onClick = {
                                val secs = recorder.stopToWav(stagingWav)
                                recording = false
                                clipReady = secs >= 0.5f
                                clipLabel = "Recorded ${"%.1f".format(secs)}s WAV"
                            },
                            modifier = Modifier.weight(1f),
                        ) {
                            Icon(Icons.Outlined.Stop, contentDescription = null)
                            Spacer(Modifier.width(4.dp))
                            Text("Stop (${elapsedSecs}s)")
                        }
                    } else {
                        OutlinedButton(
                            onClick = {
                                val granted = ContextCompat.checkSelfPermission(
                                    context,
                                    Manifest.permission.RECORD_AUDIO,
                                ) == PackageManager.PERMISSION_GRANTED
                                if (granted) startRecording() else permLauncher.launch(Manifest.permission.RECORD_AUDIO)
                            },
                            modifier = Modifier.weight(1f),
                        ) {
                            Icon(Icons.Outlined.Mic, contentDescription = null)
                            Spacer(Modifier.width(4.dp))
                            Text("Record")
                        }
                    }
                    OutlinedButton(
                        enabled = !recording,
                        onClick = { importLauncher.launch(arrayOf("audio/wav", "audio/x-wav", "audio/*")) },
                        modifier = Modifier.weight(1f),
                    ) {
                        Icon(Icons.Outlined.FileOpen, contentDescription = null)
                        Spacer(Modifier.width(4.dp))
                        Text("Import WAV")
                    }
                }
                Text(
                    clipLabel,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                error?.let {
                    Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error)
                }
            }
        },
        confirmButton = {
            Button(
                enabled = !saving && !recording && clipReady && name.isNotBlank(),
                onClick = {
                    saving = true
                    error = null
                    scope.launch {
                        runCatching {
                            withContext(Dispatchers.IO) {
                                NativeCore.registerVoice(
                                    voicesDir = voicesDir.absolutePath,
                                    name = name.trim(),
                                    wavPath = stagingWav.absolutePath,
                                    transcript = transcript.trim(),
                                )
                            }
                        }.onSuccess { savedName ->
                            saving = false
                            onSaved(savedName)
                        }.onFailure { err ->
                            saving = false
                            error = err.message ?: "Failed to save voice"
                        }
                    }
                },
            ) {
                Text(if (saving) "Saving..." else "Save Voice")
            }
        },
        dismissButton = {
            TextButton(enabled = !saving, onClick = {
                recorder.cancel()
                onDismiss()
            }) { Text("Cancel") }
        },
    )
}

@Composable
private fun RemoteServerDeepSettingsCard() {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val prefs = remember(context) {
        context.getSharedPreferences("metanoia_deep_settings", Context.MODE_PRIVATE)
    }

    var expanded by rememberSaveable { mutableStateOf(false) }
    var remoteEnabled by remember {
        mutableStateOf(prefs.getBoolean("remote_server_enabled", false))
    }
    var remoteUrl by remember {
        mutableStateOf(prefs.getString("remote_server_url", "") ?: "")
    }
    var testing by remember { mutableStateOf(false) }
    var testMessage by remember { mutableStateOf<String?>(null) }
    var testOnline by remember { mutableStateOf<Boolean?>(null) }

    LaunchedEffect(Unit) {
        runCatching { NativeCore.setRemoteServer(remoteEnabled, remoteUrl) }
    }

    Surface(
        shape = RoundedCornerShape(14.dp),
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .clickable { expanded = !expanded },
    ) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Column(Modifier.weight(1f)) {
                Text(
                    "Deep Settings: Remote Home GPU / Tailnet Server",
                    style = MaterialTheme.typography.labelLarge,
                    fontWeight = FontWeight.SemiBold,
                )
                val summary = if (remoteEnabled && remoteUrl.isNotBlank()) {
                    "Enabled · ${remoteUrl.trim()}"
                } else {
                    "Off · On-device inference"
                }
                Text(
                    summary,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            Text(
                if (expanded) "Hide" else "Configure",
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.primary,
            )
        }
    }

    if (expanded) {
        Spacer(Modifier.height(10.dp))
        Surface(
            shape = RoundedCornerShape(16.dp),
            color = MaterialTheme.colorScheme.surfaceContainer,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(
                Modifier.padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Text(
                    "Connect to a standalone metanoia-server binary running on a home GPU machine over Tailscale MagicDNS (e.g. http://home-gpu.tailnet.ts.net:8790) or local LAN IP (http://192.168.1.42:8790).",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Row(
                    Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text(
                        "Enable remote server",
                        style = MaterialTheme.typography.bodyMedium,
                        fontWeight = FontWeight.Medium,
                    )
                    Switch(
                        checked = remoteEnabled,
                        onCheckedChange = { checked ->
                            remoteEnabled = checked
                            prefs.edit().putBoolean("remote_server_enabled", checked).apply()
                            runCatching { NativeCore.setRemoteServer(checked, remoteUrl) }
                        },
                    )
                }
                OutlinedTextField(
                    value = remoteUrl,
                    onValueChange = { updated ->
                        remoteUrl = updated
                        prefs.edit().putString("remote_server_url", updated).apply()
                        runCatching { NativeCore.setRemoteServer(remoteEnabled, updated) }
                    },
                    label = { Text("Tailnet MagicDNS / LAN IP URL") },
                    placeholder = { Text("http://home-gpu.tailnet.ts.net:8790") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                Row(
                    Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    OutlinedButton(
                        enabled = !testing && remoteUrl.isNotBlank(),
                        onClick = {
                            val trimmed = remoteUrl.trim().trimEnd('/')
                            if (!trimmed.startsWith("http://") && !trimmed.startsWith("https://")) {
                                testOnline = false
                                testMessage = "URL must start with http:// or https://"
                                return@OutlinedButton
                            }
                            testing = true
                            testOnline = null
                            testMessage = "Checking /health..."
                            scope.launch {
                                val (online, msg) = withContext(Dispatchers.IO) {
                                    var conn: HttpURLConnection? = null
                                    try {
                                        conn = (URL("$trimmed/health").openConnection() as HttpURLConnection).apply {
                                            requestMethod = "GET"
                                            connectTimeout = 5_000
                                            readTimeout = 5_000
                                        }
                                        val code = conn.responseCode
                                        if (code in 200..299) {
                                            true to "Online (HTTP $code)"
                                        } else {
                                            false to "Offline (HTTP $code)"
                                        }
                                    } catch (e: Exception) {
                                        false to "Offline (${e.message ?: e.javaClass.simpleName})"
                                    } finally {
                                        conn?.disconnect()
                                    }
                                }
                                testing = false
                                testOnline = online
                                testMessage = msg
                            }
                        },
                    ) {
                        Text(if (testing) "Testing..." else "Test Server")
                    }
                    testMessage?.let { msg ->
                        Text(
                            msg,
                            style = MaterialTheme.typography.bodySmall,
                            color = when (testOnline) {
                                true -> MaterialTheme.colorScheme.primary
                                false -> MaterialTheme.colorScheme.error
                                null -> MaterialTheme.colorScheme.onSurfaceVariant
                            },
                            modifier = Modifier.weight(1f),
                        )
                    }
                }
            }
        }
    }
}
