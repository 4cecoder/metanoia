package com.bytecats.metanoia.reader

import android.Manifest
import android.content.pm.PackageManager
import android.graphics.BitmapFactory
import androidx.compose.ui.graphics.asImageBitmap
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.clickable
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
import androidx.compose.material.icons.outlined.CheckCircle
import androidx.compose.material.icons.outlined.DeleteOutline
import androidx.compose.material.icons.outlined.ErrorOutline
import androidx.compose.material.icons.outlined.FileOpen
import androidx.compose.material.icons.outlined.Memory
import androidx.compose.material.icons.outlined.Mic
import androidx.compose.material.icons.outlined.PlayArrow
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.outlined.Stop
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Surface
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import com.bytecats.metanoia.core.CoreViewModel
import com.bytecats.metanoia.core.CustomTtsStatus
import com.bytecats.metanoia.core.HardwareInfo
import com.bytecats.metanoia.core.NativeCore
import com.bytecats.metanoia.core.Settings
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

@Composable
internal fun CustomTtsControls(
    core: CoreViewModel,
    s: Settings,
    onOpenStudio: () -> Unit,
    set: (Array<Pair<String, Any?>>) -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val modelsDir = remember(s.customModelDir) { resolveModelsDir(context, s.customModelDir) }
    val voicesDir = remember { File(context.filesDir, "voices").apply { mkdirs() } }

    var hw by remember { mutableStateOf<HardwareInfo?>(null) }
    var status by remember { mutableStateOf<CustomTtsStatus?>(null) }
    var lastError by remember { mutableStateOf("") }
    var refreshTick by remember { mutableIntStateOf(0) }
    var showAddDialog by rememberSaveable { mutableStateOf(false) }
    var showEngineDetails by rememberSaveable { mutableStateOf(false) }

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
        // 1. Narrators front & center
        Row(
            Modifier.fillMaxWidth().padding(bottom = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Text("Narrators", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                OutlinedButton(onClick = { showAddDialog = true }) {
                    Icon(Icons.Outlined.Add, contentDescription = null)
                    Spacer(Modifier.width(4.dp))
                    Text("Quick")
                }
                Button(onClick = onOpenStudio) {
                    Text("Voice Studio")
                }
            }
        }

        val voiceList = status?.voices.orEmpty()
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            voiceList.forEach { v ->
                val chosen = s.selectedVoice.equals(v.name, ignoreCase = true)
                Surface(
                    shape = RoundedCornerShape(14.dp),
                    color = if (chosen) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surfaceContainer,
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(14.dp))
                        .clickable { set(arrayOf("selected_voice" to v.name)) },
                ) {
                    Row(
                        Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        VoiceAvatar(v.name)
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
                        IconButton(onClick = {
                            set(arrayOf("use_native_tts" to false, "selected_voice" to v.name))
                            core.dispatch(com.bytecats.metanoia.core.CoreAction.ttsTestVoice())
                        }) {
                            Icon(Icons.Outlined.PlayArrow, contentDescription = "Audition voice")
                        }
                        if (v.clone) {
                            IconButton(onClick = {
                                scope.launch {
                                    runCatching {
                                        withContext(Dispatchers.IO) {
                                            NativeCore.deleteVoice(voicesDir.absolutePath, v.name)
                                        }
                                    }
                                    if (chosen) set(arrayOf("selected_voice" to "default"))
                                    refreshTick++
                                }
                            }) {
                                Icon(Icons.Outlined.DeleteOutline, contentDescription = "Delete voice")
                            }
                        }
                    }
                }
            }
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
    } else {
        hw?.let { HardwareCard(it) }
    }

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

@Composable
internal fun VoiceAvatar(name: String, voicesDir: File? = null, sizeDp: Int = 44) {
    val ctx = LocalContext.current
    val customBitmap = remember(name, voicesDir) {
        val dir = voicesDir ?: File(ctx.filesDir, "voices")
        val f = VoiceAvatarStudio.avatarFile(dir, name)
        if (f.isFile) runCatching { BitmapFactory.decodeFile(f.absolutePath)?.asImageBitmap() }.getOrNull() else null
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
