package com.bytecats.metanoia.reader

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.CheckCircle
import androidx.compose.material.icons.outlined.CloudDownload
import androidx.compose.material.icons.outlined.ContentCut
import androidx.compose.material.icons.outlined.FileOpen
import androidx.compose.material.icons.outlined.GraphicEq
import androidx.compose.material.icons.outlined.Link
import androidx.compose.material.icons.outlined.Mic
import androidx.compose.material.icons.outlined.PlayArrow
import androidx.compose.material.icons.outlined.Stop
import androidx.compose.material3.Button
import androidx.compose.material3.FilterChip
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RangeSlider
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
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import com.bytecats.metanoia.core.CoreAction
import com.bytecats.metanoia.core.CoreViewModel
import com.bytecats.metanoia.core.DownloadJob
import com.bytecats.metanoia.core.ModelPreset
import com.bytecats.metanoia.core.NativeCore
import com.bytecats.metanoia.core.Settings
import com.bytecats.metanoia.core.WavAnalysis
import java.io.File
import kotlinx.coroutines.Dispatchers
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.ui.input.pointer.pointerInput
import java.io.RandomAccessFile
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * Multipage, multistep, multimodal Voice Clone Studio & Download Manager.
 *
 * Pages:
 *  0 - Studio: 3-step guided wizard (Source [YouTube/URL yt-dlp port | Mic 24kHz | WAV file]
 *              -> Waveform & Auto-Suggested Cleanest Clip Trim -> Name, Transcript & Test/Save)
 *  1 - Models: Resumable GGUF model downloads (built-in presets + custom HuggingFace/direct URL)
 *  2 - Queue:  Live progress & history for all GGUF and mediagrab jobs
 */
@Composable
fun DownloadManagerPage(
    core: CoreViewModel,
    s: Settings,
    set: (Array<Pair<String, Any?>>) -> Unit,
) {
    val context = LocalContext.current
    val modelsDir = remember(s.customModelDir) { resolveModelsDir(context, s.customModelDir) }
    val voicesDir = remember { File(context.filesDir, "voices").apply { mkdirs() } }
    val mediaCacheDir = remember { File(context.cacheDir, "mediagrab").apply { mkdirs() } }

    var page by rememberSaveable { mutableIntStateOf(0) }
    var jobs by remember { mutableStateOf<List<DownloadJob>>(emptyList()) }
    var presets by remember { mutableStateOf<List<ModelPreset>>(emptyList()) }
    var studioAnalysis by remember { mutableStateOf<WavAnalysis?>(null) }
    var studioStep by rememberSaveable { mutableIntStateOf(0) }
    var activeGrabJobId by rememberSaveable { mutableStateOf<String?>(null) }

    // Poll Rust download manager live while this screen is visible.
    LaunchedEffect(modelsDir) {
        while (true) {
            val snap = runCatching {
                withContext(Dispatchers.IO) { DownloadJob.listFromJson(NativeCore.downloadsSnapshotJson()) }
            }.getOrDefault(emptyList())
            jobs = snap.sortedByDescending { it.id.removePrefix("dl-").toLongOrNull() ?: 0L }
            presets = runCatching {
                withContext(Dispatchers.IO) { ModelPreset.listFromJson(NativeCore.downloadCatalogJson(modelsDir.absolutePath)) }
            }.getOrDefault(emptyList())

            // Auto-advance Studio from Step 1 -> Step 2 when the active mediagrab job finishes.
            val grabId = activeGrabJobId
            if (grabId != null) {
                val doneJob = snap.firstOrNull { it.id == grabId && it.status == "completed" && it.analysis != null }
                if (doneJob?.analysis != null) {
                    studioAnalysis = doneJob.analysis
                    studioStep = 1
                    activeGrabJobId = null
                }
            }
            delay(600)
        }
    }

    val activeCount = jobs.count { it.isActive }
    SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().padding(bottom = 14.dp)) {
        val tabs = listOf(
            "Studio",
            "Share",
            "Models",
            if (activeCount > 0) "Queue ($activeCount)" else "Queue",
        )
        tabs.forEachIndexed { idx, label ->
            SegmentedButton(
                selected = page == idx,
                onClick = { page = idx },
                shape = SegmentedButtonDefaults.itemShape(idx, tabs.size),
            ) { Text(label) }
        }
    }

    when (page) {
        0 -> VoiceCloneStudioWizard(
            core = core,
            modelsDir = modelsDir,
            voicesDir = voicesDir,
            mediaCacheDir = mediaCacheDir,
            chibiModelReady = presets.any { it.id == "chibi_avatar_sdxs" && it.installed },
            onOpenModels = { page = 2 },
            step = studioStep,
            onStepChange = { studioStep = it },
            analysis = studioAnalysis,
            onAnalysisReady = { a ->
                studioAnalysis = a
                studioStep = 1
            },
            activeGrabJob = jobs.firstOrNull { it.id == activeGrabJobId },
            onGrabStarted = { id -> activeGrabJobId = id },
            onVoiceSaved = { savedName ->
                set(arrayOf("use_native_tts" to false, "selected_voice" to savedName))
            },
        )
        1 -> VoiceShareLanPage(
            modelsDir = modelsDir,
            voicesDir = voicesDir,
            selectedVoice = s.selectedVoice,
            onVoiceInstalled = { savedName ->
                set(arrayOf("use_native_tts" to false, "selected_voice" to savedName))
            },
        )
        2 -> GgufModelsPage(
            modelsDir = modelsDir,
            presets = presets,
            jobs = jobs,
            onJumpToQueue = { page = 3 },
        )
        else -> DownloadQueuePage(
            presets = presets,
            modelsDir = modelsDir,
            jobs = jobs,
            onOpenInStudio = { analysis ->
                studioAnalysis = analysis
                studioStep = 1
                page = 0
            },
        )
    }
}

@Composable
private fun VoiceCloneStudioWizard(
    core: CoreViewModel,
    modelsDir: File,
    voicesDir: File,
    mediaCacheDir: File,
    chibiModelReady: Boolean,
    onOpenModels: () -> Unit,
    step: Int,
    onStepChange: (Int) -> Unit,
    analysis: WavAnalysis?,
    onAnalysisReady: (WavAnalysis) -> Unit,
    activeGrabJob: DownloadJob?,
    onGrabStarted: (String) -> Unit,
    onVoiceSaved: (String) -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val recorder = remember { VoiceRecorder() }
    val stagingWav = remember { File(context.cacheDir, "studio_capture.wav") }

    var sourceMode by rememberSaveable { mutableIntStateOf(0) } // 0 = YouTube/URL, 1 = Mic, 2 = File
    var urlInput by rememberSaveable { mutableStateOf("") }
    // Pre-selected 10-second clip window (-1f = auto-pick cleanest 10s after extract).
    var preClipStart by rememberSaveable { mutableStateOf(-1f) }
    var recording by remember { mutableStateOf(false) }
    var elapsedSecs by remember { mutableIntStateOf(0) }
    var error by remember { mutableStateOf<String?>(null) }
    var showCustomUrl by rememberSaveable { mutableStateOf(false) }
    var pendingDeleteModel by remember { mutableStateOf<String?>(null) }

    var rangeStart by remember(analysis, preClipStart) {
        val dur = analysis?.durationSecs ?: 15f
        val s = if (preClipStart >= 0f && preClipStart + 2f < dur) preClipStart else (analysis?.suggestedStart ?: 0f)
        mutableStateOf(s.coerceIn(0f, (dur - 1f).coerceAtLeast(0f)))
    }
    var rangeEnd by remember(analysis, preClipStart) {
        val dur = analysis?.durationSecs ?: 15f
        val e = if (preClipStart >= 0f && preClipStart + 2f < dur) {
            (preClipStart + 10f).coerceAtMost(dur)
        } else {
            (analysis?.suggestedEnd ?: 10f).coerceAtMost(dur)
        }
        mutableStateOf(e)
    }
    var voiceName by rememberSaveable { mutableStateOf("") }
    var transcript by rememberSaveable { mutableStateOf("") }
    var transcribing by remember { mutableStateOf(false) }
    var avatarTick by remember { mutableIntStateOf(0) }
    var saving by remember { mutableStateOf(false) }
    // Re-running Whisper on the same clip is expensive. Keep only this selection's result.
    var recognizedText by remember(analysis, rangeStart, rangeEnd, modelsDir) { mutableStateOf<String?>(null) }
    // Registering an unchanged clip would clear its prepared clone and synthesized audio.
    var savedBanner by remember(analysis, rangeStart, rangeEnd, voiceName.trim(), transcript.trim()) {
        mutableStateOf<String?>(null)
    }

    val photoLauncher = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri == null || voiceName.isBlank()) return@rememberLauncherForActivityResult
        scope.launch {
            runCatching {
                withContext(Dispatchers.IO) {
                    VoiceAvatarStudio.savePhotoBadge(context, uri, voicesDir, voiceName)
                }
            }.onSuccess { avatarTick++ }
                .onFailure { error = it.message ?: "Could not save avatar photo" }
        }
    }
    var previewJob by remember { mutableStateOf<Job?>(null) }
    var previewPlayhead by remember { mutableStateOf<Float?>(null) }
    var loopPreview by rememberSaveable { mutableStateOf(true) }
    var zoomLevel by rememberSaveable { mutableStateOf(1f) }

    fun stopPreview() {
        previewJob?.cancel()
        previewJob = null
        previewPlayhead = null
    }

    fun togglePreview(wavPath: String, startSec: Float, endSec: Float) {
        if (previewJob != null) {
            stopPreview()
            return
        }
        previewJob = scope.launch(Dispatchers.IO) {
            var track: AudioTrack? = null
            try {
                RandomAccessFile(wavPath, "r").use { raf ->
                    if (raf.length() <= 44L) return@use
                    val sr = 24000
                    val bytesPerSec = sr * 2
                    val startByte = 44L + ((startSec * bytesPerSec).toLong() and -2L)
                    val endByte = (44L + ((endSec * bytesPerSec).toLong() and -2L)).coerceAtMost(raf.length())
                    if (endByte <= startByte) return@use
                    val minBuf = AudioTrack.getMinBufferSize(
                        sr,
                        AudioFormat.CHANNEL_OUT_MONO,
                        AudioFormat.ENCODING_PCM_16BIT,
                    ).coerceAtLeast(4096)
                    val at = AudioTrack.Builder()
                        .setAudioAttributes(
                            AudioAttributes.Builder()
                                .setUsage(AudioAttributes.USAGE_MEDIA)
                                .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                                .build(),
                        )
                        .setAudioFormat(
                            AudioFormat.Builder()
                                .setSampleRate(sr)
                                .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                                .setChannelMask(AudioFormat.CHANNEL_OUT_MONO)
                                .build(),
                        )
                        .setBufferSizeInBytes(minBuf * 2)
                        .setTransferMode(AudioTrack.MODE_STREAM)
                        .build()
                    track = at
                    at.play()
                    val buf = ByteArray(4096)
                    do {
                        raf.seek(startByte)
                        var pos = startByte
                        while (isActive && pos < endByte) {
                            val toRead = minOf(buf.size.toLong(), endByte - pos).toInt()
                            val n = raf.read(buf, 0, toRead)
                            if (n <= 0) break
                            at.write(buf, 0, n)
                            pos += n
                            val sec = (pos - 44L).toFloat() / bytesPerSec.toFloat()
                            withContext(Dispatchers.Main) { previewPlayhead = sec }
                        }
                    } while (isActive && loopPreview)
                }
            } finally {
                runCatching { track?.stop(); track?.release() }
                withContext(Dispatchers.Main) {
                    previewJob = null
                    previewPlayhead = null
                }
            }
        }
    }

    DisposableEffect(Unit) {
        onDispose {
            recorder.cancel()
            stopPreview()
        }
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

    fun analyzeAndAdvance(wav: File) {
        error = null
        scope.launch {
            runCatching {
                withContext(Dispatchers.IO) { WavAnalysis.fromJson(NativeCore.analyzeWavJson(wav.absolutePath)) }
            }.onSuccess { onAnalysisReady(it) }
                .onFailure { error = it.message ?: "Could not analyze audio" }
        }
    }

    fun startMic() {
        error = null
        runCatching {
            recorder.start()
            recording = true
        }.onFailure { error = it.message ?: "Microphone unavailable" }
    }

    val permLauncher = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { ok ->
        if (ok) startMic() else error = "Microphone permission required to record"
    }

    val fileLauncher = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        scope.launch {
            runCatching {
                withContext(Dispatchers.IO) { VoiceRecorder.copyUriToFile(context, uri, stagingWav) }
            }.onSuccess { analyzeAndAdvance(it) }
                .onFailure { error = it.message ?: "Could not import audio" }
        }
    }

    // Compact 3-step progress caption (avoids stacking 3 heavy segmented bars)
    val stepTitle = when (step) {
        0 -> "Step 1 of 3 · Choose Source"
        1 -> "Step 2 of 3 · Trim Clip"
        else -> "Step 3 of 3 · Verify & Save"
    }
    Column(Modifier.fillMaxWidth().padding(bottom = 10.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(
            stepTitle,
            style = MaterialTheme.typography.labelMedium,
            fontWeight = FontWeight.SemiBold,
            color = MaterialTheme.colorScheme.primary,
        )
        LinearProgressIndicator(
            progress = { (step + 1) / 3f },
            modifier = Modifier.fillMaxWidth(),
        )
    }

    when (step) {
        0 -> {
            Surface(
                shape = RoundedCornerShape(16.dp),
                color = MaterialTheme.colorScheme.surfaceContainer,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text("Choose Voice Source", style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
                    SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                        listOf("YouTube / URL", "Mic", "WAV File").forEachIndexed { idx, label ->
                            SegmentedButton(
                                selected = sourceMode == idx,
                                onClick = { sourceMode = idx; error = null },
                                shape = SegmentedButtonDefaults.itemShape(idx, 3),
                            ) { Text(label) }
                        }
                    }

                    when (sourceMode) {
                        0 -> {
                            Text(
                                "Paste a YouTube link or direct audio URL to extract a clean 24 kHz voice clip.",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                            OutlinedTextField(
                                value = urlInput,
                                onValueChange = { urlInput = it },
                                label = { Text("YouTube or Audio URL") },
                                placeholder = { Text("https://youtu.be/... or https://.../clip.mp3") },
                                leadingIcon = { Icon(Icons.Outlined.Link, null) },
                                singleLine = true,
                                modifier = Modifier.fillMaxWidth(),
                            )
                            val busy = activeGrabJob?.isActive == true
                            if (busy) {
                                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                                    CircularProgressIndicator(Modifier.height(20.dp).width(20.dp), strokeWidth = 2.dp)
                                    Text(activeGrabJob?.stage ?: "Fetching...", style = MaterialTheme.typography.bodySmall)
                                }
                            } else {
                                Button(
                                    enabled = urlInput.isNotBlank(),
                                    onClick = {
                                        error = null
                                        scope.launch {
                                            runCatching {
                                                withContext(Dispatchers.IO) {
                                                    NativeCore.startMediaGrab(urlInput.trim(), mediaCacheDir.absolutePath)
                                                }
                                            }.onSuccess { onGrabStarted(it) }
                                                .onFailure { error = it.message ?: "Failed to start fetch" }
                                        }
                                    },
                                    modifier = Modifier.fillMaxWidth(),
                                ) {
                                    Icon(Icons.Outlined.CloudDownload, null)
                                    Spacer(Modifier.width(6.dp))
                                    Text("Fetch & Analyze Audio")
                                }
                            }
                            if (activeGrabJob?.status == "failed" && activeGrabJob.error != null) {
                                Text(activeGrabJob.error, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error)
                            }
                        }

                        1 -> {
                            Text(
                                "Record 10-20 seconds of clear speech in a quiet room (24 kHz mono WAV).",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                            if (recording) {
                                Button(
                                    onClick = {
                                        recorder.stopToWav(stagingWav)
                                        recording = false
                                        analyzeAndAdvance(stagingWav)
                                    },
                                    modifier = Modifier.fillMaxWidth(),
                                ) {
                                    Icon(Icons.Outlined.Stop, null)
                                    Spacer(Modifier.width(6.dp))
                                    Text("Stop Recording (${elapsedSecs}s) & Analyze")
                                }
                            } else {
                                Button(
                                    onClick = {
                                        val ok = ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
                                        if (ok) startMic() else permLauncher.launch(Manifest.permission.RECORD_AUDIO)
                                    },
                                    modifier = Modifier.fillMaxWidth(),
                                ) {
                                    Icon(Icons.Outlined.Mic, null)
                                    Spacer(Modifier.width(6.dp))
                                    Text("Start 24 kHz Recording")
                                }
                            }
                        }

                        else -> {
                            Text(
                                "Pick any local WAV recording from your phone to trim and clone.",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                            Button(
                                onClick = { fileLauncher.launch(arrayOf("audio/wav", "audio/x-wav", "audio/*")) },
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Icon(Icons.Outlined.FileOpen, null)
                                Spacer(Modifier.width(6.dp))
                                Text("Import WAV File")
                            }
                        }
                    }
                    error?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error) }
                }
            }
        }

        1 -> {
            val a = analysis
            if (a == null) {
                LaunchedEffect(Unit) { onStepChange(0) }
            } else {
                Surface(
                    shape = RoundedCornerShape(16.dp),
                    color = MaterialTheme.colorScheme.surfaceContainer,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Icon(Icons.Outlined.GraphicEq, null, tint = MaterialTheme.colorScheme.primary)
                            Spacer(Modifier.width(8.dp))
                            Text(a.title ?: "Trim Reference Clip", style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
                        }
                        val maxDur = a.durationSecs.coerceAtLeast(1f)
                        Row(
                            Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                "${formatTimecode(rangeStart)}  ->  ${formatTimecode(rangeEnd)}",
                                fontFamily = FontFamily.Monospace,
                                style = MaterialTheme.typography.titleSmall,
                                fontWeight = FontWeight.SemiBold,
                                color = MaterialTheme.colorScheme.primary,
                            )
                            Text(
                                "${"%.1f".format(rangeEnd - rangeStart)}s clip",
                                fontFamily = FontFamily.Monospace,
                                style = MaterialTheme.typography.labelMedium,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        ProAudioTrimmer(
                            peaks = a.peaks,
                            durationSecs = maxDur,
                            startSec = rangeStart,
                            endSec = rangeEnd,
                            playheadSec = previewPlayhead,
                            zoom = zoomLevel,
                            onChangeRange = { newStart, newEnd ->
                                stopPreview()
                                rangeStart = newStart.coerceIn(0f, (maxDur - 1f).coerceAtLeast(0f))
                                rangeEnd = newEnd.coerceIn((rangeStart + 1f).coerceAtMost(maxDur), maxDur)
                            },
                        )
                        // Zoom + Loop + Presets studio toolbar
                        Row(
                            Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            listOf(1f to "1x", 2f to "2x", 4f to "4x").forEach { (z, lbl) ->
                                FilterChip(
                                    selected = zoomLevel == z,
                                    onClick = { zoomLevel = z },
                                    label = { Text(lbl, style = MaterialTheme.typography.labelSmall) },
                                )
                            }
                            FilterChip(
                                selected = loopPreview,
                                onClick = { loopPreview = !loopPreview },
                                label = { Text("Loop", style = MaterialTheme.typography.labelSmall) },
                            )
                            Spacer(Modifier.weight(1f))
                            FilterChip(
                                selected = false,
                                onClick = {
                                    stopPreview()
                                    rangeStart = a.suggestedStart
                                    rangeEnd = a.suggestedEnd
                                },
                                label = { Text("Auto", style = MaterialTheme.typography.labelSmall) },
                            )
                        }
                        // Precision nudge + duration chips
                        Row(
                            Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            FilterChip(
                                selected = false,
                                onClick = {
                                    stopPreview()
                                    val span = (rangeEnd - rangeStart).coerceIn(1f, maxDur)
                                    rangeStart = (rangeStart - 0.5f).coerceAtLeast(0f)
                                    rangeEnd = (rangeStart + span).coerceAtMost(maxDur)
                                },
                                label = { Text("-0.5s", style = MaterialTheme.typography.labelSmall) },
                            )
                            FilterChip(
                                selected = false,
                                onClick = {
                                    stopPreview()
                                    val span = (rangeEnd - rangeStart).coerceIn(1f, maxDur)
                                    rangeStart = (rangeStart + 0.5f).coerceAtMost((maxDur - span).coerceAtLeast(0f))
                                    rangeEnd = (rangeStart + span).coerceAtMost(maxDur)
                                },
                                label = { Text("+0.5s", style = MaterialTheme.typography.labelSmall) },
                            )
                            FilterChip(
                                selected = kotlin.math.abs((rangeEnd - rangeStart) - 10f) < 0.25f,
                                onClick = {
                                    stopPreview()
                                    rangeEnd = (rangeStart + 10f).coerceAtMost(maxDur)
                                },
                                label = { Text("10s", style = MaterialTheme.typography.labelSmall) },
                            )
                            FilterChip(
                                selected = kotlin.math.abs((rangeEnd - rangeStart) - 15f) < 0.25f,
                                onClick = {
                                    stopPreview()
                                    rangeEnd = (rangeStart + 15f).coerceAtMost(maxDur)
                                },
                                label = { Text("15s", style = MaterialTheme.typography.labelSmall) },
                            )
                        }
                        Button(
                            onClick = { togglePreview(a.wavPath, rangeStart, rangeEnd) },
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Icon(
                                if (previewJob != null) Icons.Outlined.Stop else Icons.Outlined.PlayArrow,
                                null,
                            )
                            Spacer(Modifier.width(6.dp))
                            Text(
                                if (previewJob != null) {
                                    "Stop (${formatTimecode(previewPlayhead ?: rangeStart)})"
                                } else {
                                    "Preview Clip (${"%.1f".format(rangeEnd - rangeStart)}s)"
                                },
                            )
                        }
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            OutlinedButton(onClick = { stopPreview(); onStepChange(0) }, modifier = Modifier.weight(1f)) {
                                Text("Back")
                            }
                            Button(onClick = { stopPreview(); onStepChange(2) }, modifier = Modifier.weight(1f)) {
                                Icon(Icons.Outlined.ContentCut, null)
                                Spacer(Modifier.width(4.dp))
                                Text("Next: Save")
                            }
                        }
                    }
                }
            }
        }

        else -> {
            val a = analysis
            Surface(
                shape = RoundedCornerShape(16.dp),
                color = MaterialTheme.colorScheme.surfaceContainer,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text("Name & Register Voice", style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
                    OutlinedTextField(
                        enabled = !saving,
                        value = voiceName,
                        onValueChange = { voiceName = it },
                        label = { Text("Voice name") },
                        placeholder = { Text("e.g. scourby_clean") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    // 256x256 Narrator Avatar Studio bar (Photo crop / Gold Crest / AI Chibi Gen -> Model Manager)
                    Row(
                        Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        androidx.compose.runtime.key(avatarTick, voiceName) {
                            VoiceAvatar(voiceName.ifBlank { "M" }, voicesDir = voicesDir, sizeDp = 52)
                        }
                        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            Text("Narrator Avatar (256x256 PNG)", style = MaterialTheme.typography.labelMedium, fontWeight = FontWeight.SemiBold)
                            Row(
                                modifier = Modifier.horizontalScroll(rememberScrollState()),
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                FilterChip(
                                    selected = false,
                                    enabled = voiceName.isNotBlank(),
                                    onClick = { photoLauncher.launch(arrayOf("image/*")) },
                                    label = { Text("Photo", style = MaterialTheme.typography.labelSmall) },
                                )
                                FilterChip(
                                    selected = false,
                                    enabled = voiceName.isNotBlank(),
                                    onClick = {
                                        scope.launch {
                                            runCatching {
                                                withContext(Dispatchers.IO) {
                                                    VoiceAvatarStudio.saveCrestBadge(voicesDir, voiceName)
                                                }
                                            }.onSuccess { avatarTick++ }
                                        }
                                    },
                                    label = { Text("Crest", style = MaterialTheme.typography.labelSmall) },
                                )
                                FilterChip(
                                    selected = chibiModelReady,
                                    onClick = {
                                        if (!chibiModelReady) {
                                            onOpenModels()
                                        } else if (voiceName.isNotBlank()) {
                                            scope.launch {
                                                runCatching {
                                                    withContext(Dispatchers.IO) {
                                                        VoiceAvatarStudio.saveCrestBadge(voicesDir, voiceName)
                                                    }
                                                }.onSuccess { avatarTick++ }
                                            }
                                        }
                                    },
                                    label = {
                                        Text(
                                            if (chibiModelReady) "AI Chibi" else "Get AI Chibi",
                                            style = MaterialTheme.typography.labelSmall,
                                        )
                                    },
                                )
                            }
                        }
                    }
                    Button(
                        enabled = !transcribing && !saving && a != null,
                        onClick = {
                            val src = a ?: return@Button
                            recognizedText?.let {
                                transcript = it
                                return@Button
                            }
                            transcribing = true
                            error = null
                            scope.launch {
                                runCatching {
                                    withContext(Dispatchers.IO) {
                                        NativeCore.transcribeClip(
                                            modelsDir = modelsDir.absolutePath,
                                            wavPath = src.wavPath,
                                            startSec = rangeStart.toDouble(),
                                            endSec = rangeEnd.toDouble(),
                                        )
                                    }
                                }.onSuccess { text ->
                                    transcribing = false
                                    if (text.isNotBlank()) {
                                        recognizedText = text
                                        transcript = text
                                    } else {
                                        error = "Whisper heard no speech in that span. Try sliding the clip."
                                    }
                                }.onFailure { err ->
                                    transcribing = false
                                    error = err.message ?: "Magic Transcribe failed"
                                }
                            }
                        },
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        if (transcribing) {
                            CircularProgressIndicator(Modifier.height(18.dp).width(18.dp), strokeWidth = 2.dp)
                            Spacer(Modifier.width(8.dp))
                            Text("Magic Transcribing (Whisper)...")
                        } else {
                            Icon(Icons.Outlined.GraphicEq, null)
                            Spacer(Modifier.width(6.dp))
                            Text("Magic Transcribe (Auto-Fill with Whisper)")
                        }
                    }
                    OutlinedTextField(
                        enabled = !transcribing && !saving,
                        value = transcript,
                        onValueChange = { transcript = it },
                        label = { Text("Transcript (enables high-fidelity ICL cloning)") },
                        placeholder = { Text("Tap Magic Transcribe above or type the spoken words") },
                        maxLines = 4,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    error?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error) }
                    savedBanner?.let {
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Icon(Icons.Outlined.CheckCircle, null, tint = MaterialTheme.colorScheme.primary)
                            Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.primary)
                        }
                    }
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        OutlinedButton(enabled = !saving && !transcribing, onClick = { onStepChange(1) }, modifier = Modifier.weight(1f)) {
                            Text("Back")
                        }
                        Button(
                            enabled = !saving && !transcribing && savedBanner == null && a != null && voiceName.isNotBlank(),
                            onClick = {
                                val src = a ?: return@Button
                                saving = true
                                error = null
                                scope.launch {
                                    runCatching {
                                        withContext(Dispatchers.IO) {
                                            NativeCore.trimAndRegisterVoice(
                                                sourceWav = src.wavPath,
                                                voicesDir = voicesDir.absolutePath,
                                                name = voiceName.trim(),
                                                startSec = rangeStart.toDouble(),
                                                endSec = rangeEnd.toDouble(),
                                                transcript = transcript.trim(),
                                            )
                                        }
                                    }.onSuccess { saved ->
                                        saving = false
                                        savedBanner = "Saved '$saved' and selected for Qwen3 narration!"
                                        onVoiceSaved(saved)
                                    }.onFailure { err ->
                                        saving = false
                                        error = err.message ?: "Failed to save voice"
                                    }
                                }
                            },
                            modifier = Modifier.weight(1f),
                        ) {
                            Text(if (saving) "Saving..." else "Save Voice")
                        }
                    }
                    if (savedBanner != null) {
                        OutlinedButton(
                            onClick = { core.dispatch(CoreAction.ttsTestVoice()) },
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Icon(Icons.Outlined.PlayArrow, null)
                            Spacer(Modifier.width(6.dp))
                            Text("Test Voice Now")
                        }
                    }
                }
            }
        }
    }
}

private fun formatTimecode(secs: Float): String {
    val clamped = secs.coerceAtLeast(0f)
    val mins = (clamped / 60f).toInt()
    val rem = clamped - mins * 60f
    return "%d:%04.1f".format(mins, rem)
}

private enum class DragTarget { NONE, LEFT_HANDLE, RIGHT_HANDLE, WINDOW }

/**
 * Studio-grade direct-manipulation audio trimmer:
 * - Dark track bed + time ruler ticks
 * - Independent draggable left/right pill handles with grip bars (48dp touch hit zones)
 * - Drag middle highlighted region to slide the clip window smoothly
 * - 1x / 2x / 4x zoom centered around the active clip
 * - Dimmed inactive regions + glowing live playhead
 */
@Composable
private fun ProAudioTrimmer(
    peaks: List<Float>,
    durationSecs: Float,
    startSec: Float,
    endSec: Float,
    playheadSec: Float? = null,
    zoom: Float = 1f,
    onChangeRange: (Float, Float) -> Unit,
) {
    val activeColor = Color(0xFFD4AF37) // Metanoia warm gold
    val handleBg = Color(0xFFD4AF37)
    val handleGrip = Color(0xFF14161F)
    val trackBg = Color(0xFF12141C)
    val inactiveBar = Color(0xFF474C61)
    val dimMask = Color(0x99080A10)
    val playheadColor = Color(0xFF5CE1E6)

    val dur = durationSecs.coerceAtLeast(0.5f)
    val visibleDur = (dur / zoom.coerceAtLeast(1f)).coerceAtMost(dur)
    val bars = if (peaks.isEmpty()) List(64) { 0.25f } else peaks

    var dragMode by remember { mutableStateOf(DragTarget.NONE) }
    var lockedViewStart by remember { mutableStateOf<Float?>(null) }
    val computedCenter = ((startSec + endSec) * 0.5f).coerceIn(
        visibleDur * 0.5f,
        (dur - visibleDur * 0.5f).coerceAtLeast(visibleDur * 0.5f),
    )
    val computedViewStart = (computedCenter - visibleDur * 0.5f).coerceIn(0f, (dur - visibleDur).coerceAtLeast(0f))
    val viewStart = lockedViewStart ?: computedViewStart
    val viewEnd = (viewStart + visibleDur).coerceAtMost(dur)

    val latestStart = rememberUpdatedState(startSec)
    val latestEnd = rememberUpdatedState(endSec)
    val latestViewStart = rememberUpdatedState(viewStart)
    val latestVisibleDur = rememberUpdatedState(visibleDur)
    val latestOnChange = rememberUpdatedState(onChangeRange)

    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        // Time ruler
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 4.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            for (i in 0..4) {
                val t = viewStart + (visibleDur * i / 4f)
                Text(
                    formatTimecode(t),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        Surface(
            shape = RoundedCornerShape(14.dp),
            color = trackBg,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Canvas(
                Modifier
                    .fillMaxWidth()
                    .height(112.dp)
                    .pointerInput(dur) {
                        detectTapGestures { offset ->
                            val w = size.width.coerceAtLeast(1).toFloat()
                            val vs = latestViewStart.value
                            val vd = latestVisibleDur.value
                            val tapped = vs + (offset.x / w).coerceIn(0f, 1f) * vd
                            val span = (latestEnd.value - latestStart.value).coerceIn(1f, dur)
                            val ns = (tapped - span * 0.5f).coerceIn(0f, (dur - span).coerceAtLeast(0f))
                            latestOnChange.value(ns, (ns + span).coerceAtMost(dur))
                        }
                    }
                    .pointerInput(dur) {
                        detectHorizontalDragGestures(
                            onDragStart = { offset ->
                                val w = size.width.coerceAtLeast(1).toFloat()
                                val vs = latestViewStart.value
                                val vd = latestVisibleDur.value
                                lockedViewStart = vs
                                val x0 = ((latestStart.value - vs) / vd) * w
                                val x1 = ((latestEnd.value - vs) / vd) * w
                                val hitPx = 44.dp.toPx()
                                val dLeft = kotlin.math.abs(offset.x - x0)
                                val dRight = kotlin.math.abs(offset.x - x1)
                                dragMode = when {
                                    dLeft <= hitPx && dRight <= hitPx ->
                                        if (dLeft <= dRight) DragTarget.LEFT_HANDLE else DragTarget.RIGHT_HANDLE
                                    dLeft <= hitPx -> DragTarget.LEFT_HANDLE
                                    dRight <= hitPx -> DragTarget.RIGHT_HANDLE
                                    else -> DragTarget.WINDOW
                                }
                            },
                            onDragEnd = {
                                dragMode = DragTarget.NONE
                                lockedViewStart = null
                            },
                            onDragCancel = {
                                dragMode = DragTarget.NONE
                                lockedViewStart = null
                            },
                        ) { change, dragAmount ->
                            change.consume()
                            val w = size.width.coerceAtLeast(1).toFloat()
                            val dt = (dragAmount / w) * latestVisibleDur.value
                            var ns = latestStart.value
                            var ne = latestEnd.value
                            when (dragMode) {
                                DragTarget.LEFT_HANDLE -> {
                                    ns = (ns + dt).coerceIn(0f, (ne - 1f).coerceAtLeast(0f))
                                }
                                DragTarget.RIGHT_HANDLE -> {
                                    ne = (ne + dt).coerceIn((ns + 1f).coerceAtMost(dur), dur)
                                }
                                DragTarget.WINDOW -> {
                                    val span = (ne - ns).coerceIn(1f, dur)
                                    ns = (ns + dt).coerceIn(0f, (dur - span).coerceAtLeast(0f))
                                    ne = (ns + span).coerceAtMost(dur)
                                }
                                DragTarget.NONE -> Unit
                            }
                            latestOnChange.value(ns, ne)
                        }
                    },
            ) {
                val w = size.width
                val h = size.height
                val midY = h * 0.5f
                // Subtle center zero-line
                drawLine(
                    color = Color.White.copy(alpha = 0.08f),
                    start = Offset(0f, midY),
                    end = Offset(w, midY),
                    strokeWidth = 1f,
                )
                // Draw mirrored waveform bars within [viewStart, viewEnd]
                val totalBars = bars.size
                val startBar = ((viewStart / dur) * totalBars).toInt().coerceIn(0, totalBars - 1)
                val endBar = ((viewEnd / dur) * totalBars).toInt().coerceIn(startBar + 1, totalBars)
                val count = (endBar - startBar).coerceAtLeast(1)
                val step = w / count
                val barW = (step * 0.62f).coerceIn(2f, 8f)
                for (idx in 0 until count) {
                    val bIdx = (startBar + idx).coerceIn(0, totalBars - 1)
                    val t = (bIdx.toFloat() / totalBars) * dur
                    val inRange = t in startSec..endSec
                    val amp = bars[bIdx].coerceIn(0.06f, 1f)
                    val barH = amp * (h * 0.78f)
                    val top = midY - barH * 0.5f
                    drawRoundRect(
                        color = if (inRange) activeColor else inactiveBar,
                        topLeft = Offset(idx * step + (step - barW) * 0.5f, top),
                        size = Size(barW, barH),
                        cornerRadius = CornerRadius(barW * 0.5f, barW * 0.5f),
                    )
                }

                val x0 = (((startSec - viewStart) / visibleDur).coerceIn(0f, 1f)) * w
                val x1 = (((endSec - viewStart) / visibleDur).coerceIn(0f, 1f)) * w

                // Dimmed overlays outside active clip
                if (x0 > 0f) {
                    drawRect(color = dimMask, topLeft = Offset.Zero, size = Size(x0, h))
                }
                if (x1 < w) {
                    drawRect(color = dimMask, topLeft = Offset(x1, 0f), size = Size(w - x1, h))
                }

                // Active selection border (top + bottom rails)
                val railH = 3.dp.toPx()
                drawRect(color = handleBg, topLeft = Offset(x0, 0f), size = Size((x1 - x0).coerceAtLeast(2f), railH))
                drawRect(color = handleBg, topLeft = Offset(x0, h - railH), size = Size((x1 - x0).coerceAtLeast(2f), railH))

                // Left & right draggable pill handles with vertical grip lines
                val handleW = 14.dp.toPx()
                val drawHandle = { cx: Float ->
                    val hx = (cx - handleW * 0.5f).coerceIn(0f, (w - handleW).coerceAtLeast(0f))
                    drawRoundRect(
                        color = handleBg,
                        topLeft = Offset(hx, 0f),
                        size = Size(handleW, h),
                        cornerRadius = CornerRadius(6.dp.toPx(), 6.dp.toPx()),
                    )
                    // 2 crisp vertical grip bars inside handle
                    val gripH = h * 0.32f
                    val gy = midY - gripH * 0.5f
                    drawLine(handleGrip, Offset(hx + handleW * 0.38f, gy), Offset(hx + handleW * 0.38f, gy + gripH), strokeWidth = 2f)
                    drawLine(handleGrip, Offset(hx + handleW * 0.62f, gy), Offset(hx + handleW * 0.62f, gy + gripH), strokeWidth = 2f)
                }
                drawHandle(x0)
                drawHandle(x1)

                // Live glowing playhead
                playheadSec?.let { p ->
                    if (p in viewStart..viewEnd) {
                        val xp = ((p - viewStart) / visibleDur) * w
                        drawLine(playheadColor.copy(alpha = 0.3f), Offset(xp, 0f), Offset(xp, h), strokeWidth = 8f)
                        drawLine(playheadColor, Offset(xp, 0f), Offset(xp, h), strokeWidth = 2.5f)
                    }
                }
            }
        }
    }
}

internal fun packBytes(bytes: Long): String {
    val count = bytes.coerceAtLeast(0)
    if (count < 1024) return "$count B"
    val (scale, unit) = when {
        count >= (1L shl 30) -> (1L shl 30) to "GiB"
        count >= (1L shl 20) -> (1L shl 20) to "MiB"
        else -> 1024L to "KiB"
    }
    return "%.2f %s".format(count.toDouble() / scale, unit)
}

// The native range downloader reports total = done when no length was supplied.
// Wait for verification or completion instead of showing a premature 100%.
internal fun DownloadJob.transferFraction(): Float? = when {
    bytesTotal <= 0 -> null
    bytesDone >= bytesTotal && isActive && !stage.contains("Verifying") -> null
    else -> (bytesDone.toDouble() / bytesTotal).coerceIn(0.0, 1.0).toFloat()
}

internal fun DownloadJob.retryPreset(presets: List<ModelPreset>, jobs: List<DownloadJob>): ModelPreset? {
    if (kind != "gguf" || (status != "failed" && status != "cancelled")) return null
    if (jobs.firstOrNull { it.kind == kind && it.title == title }?.id != id) return null
    if (jobs.any { it.kind == kind && it.title == title && it.isActive }) return null
    return presets.firstOrNull {
        !it.installed && it.fileName == title && it.url.isNotBlank() && it.url == url
    }
}

@Composable
private fun TransferProgress(job: DownloadJob) {
    val fraction = job.transferFraction()
    val received = packBytes(job.bytesDone)
    val label = when {
        fraction != null -> "${(fraction * 100).toInt()}% · $received of ${packBytes(job.bytesTotal)}"
        job.bytesDone > 0 -> "$received transferred"
        else -> null
    }
    val colors = MaterialTheme.colorScheme
    val bar = Modifier.fillMaxWidth().height(8.dp).semantics {
        contentDescription = "${job.title} · ${job.stage}"
    }
    if (fraction == null) {
        LinearProgressIndicator(modifier = bar, color = colors.onSurface, trackColor = colors.surfaceVariant)
    } else {
        LinearProgressIndicator(progress = { fraction }, modifier = bar, color = colors.onSurface, trackColor = colors.surfaceVariant)
    }
    if (label != null) Text(label, color = colors.onSurface, style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.SemiBold)
}

@Composable
private fun StartPack(preset: ModelPreset, modelsDir: File, retry: Boolean, onStarted: () -> Unit) {
    val scope = rememberCoroutineScope()
    var pending by remember(preset.fileName) { mutableStateOf(false) }
    var failure by remember(preset.fileName) { mutableStateOf<String?>(null) }
    val action = when {
        pending -> "Starting…"
        preset.partialBytes > 0 -> "Resume"
        retry || failure != null -> "Retry"
        else -> "Download"
    }
    Button(
        enabled = !pending,
        modifier = Modifier.semantics { contentDescription = "$action ${preset.label}" },
        onClick = {
            pending = true
            failure = null
            scope.launch {
                runCatching {
                    withContext(Dispatchers.IO) {
                        NativeCore.startGgufDownload(preset.url, modelsDir.absolutePath, preset.fileName, preset.sha256)
                    }
                }.onSuccess {
                    onStarted()
                    // Allow the next snapshot to replace this control.
                    delay(750)
                }.onFailure { failure = it.message ?: "Download failed to start" }
                pending = false
            }
        },
    ) { Text(action) }
    failure?.let { Text(it, color = MaterialTheme.colorScheme.onSurface) }
}

@Composable
private fun GgufModelsPage(
    modelsDir: File,
    presets: List<ModelPreset>,
    jobs: List<DownloadJob>,
    onJumpToQueue: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    var customUrl by rememberSaveable { mutableStateOf("") }
    var customName by rememberSaveable { mutableStateOf("") }
    var customSha by rememberSaveable { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    var showCustomUrl by rememberSaveable { mutableStateOf(false) }
    var pendingDeleteModel by remember { mutableStateOf<String?>(null) }

    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        presets.forEach { p ->
            val latest = jobs.firstOrNull { it.kind == "gguf" && it.title == p.fileName }
            val running = latest?.takeIf { it.isActive }
            val failed = latest?.takeIf { it.status == "failed" && it.url == p.url }
            Surface(
                shape = RoundedCornerShape(16.dp),
                color = MaterialTheme.colorScheme.surfaceContainer,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text(p.label, style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
                    val stateText = when {
                        running != null -> running.stage
                        p.installed -> "Installed · ${packBytes(p.installedBytes)}"
                        p.partialBytes > 0 -> "Paused · ${packBytes(p.partialBytes)} saved"
                        failed != null -> "Download failed"
                        p.sizeBytes > 0 -> "Download size · about ${packBytes(p.sizeBytes)}"
                        else -> "Not installed"
                    }
                    Text(stateText, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurface)
                    when {
                        running != null -> {
                            TransferProgress(running)
                            TextButton(onClick = onJumpToQueue) { Text("View queue") }
                        }
                        p.installed -> {
                            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                                Icon(Icons.Outlined.CheckCircle, contentDescription = null, tint = MaterialTheme.colorScheme.primary)
                                TextButton(onClick = { pendingDeleteModel = p.fileName }) {
                                    Text("Delete", color = MaterialTheme.colorScheme.error)
                                }
                            }
                        }
                        p.url.isNotBlank() -> {
                            failed?.error?.let { Text(it, color = MaterialTheme.colorScheme.onSurface) }
                            StartPack(p, modelsDir, failed != null, onJumpToQueue)
                        }
                    }
                }
            }
        }

        val delModel = pendingDeleteModel
        if (delModel != null) {
            androidx.compose.material3.AlertDialog(
                onDismissRequest = { pendingDeleteModel = null },
                title = { Text("Delete model?") },
                text = { Text("Remove $delModel from this device to reclaim storage? You can re-download it anytime.") },
                confirmButton = {
                    Button(onClick = {
                        pendingDeleteModel = null
                        scope.launch {
                            withContext(Dispatchers.IO) {
                                File(modelsDir, delModel).delete()
                                File(modelsDir, "$delModel.part").delete()
                            }
                        }
                    }) { Text("Delete") }
                },
                dismissButton = {
                    TextButton(onClick = { pendingDeleteModel = null }) { Text("Cancel") }
                },
            )
        }

        Surface(
            shape = RoundedCornerShape(16.dp),
            color = MaterialTheme.colorScheme.surfaceContainer,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(
                    Modifier.fillMaxWidth().clickable { showCustomUrl = !showCustomUrl },
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text("Custom GGUF URL", style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
                    Text(
                        if (showCustomUrl) "Hide" else "Advanced",
                        style = MaterialTheme.typography.labelMedium,
                        color = MaterialTheme.colorScheme.primary,
                    )
                }
                if (showCustomUrl) {
                    Text(
                        "To resume a custom download, use the same URL, filename and expected SHA-256.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    OutlinedTextField(
                        value = customUrl,
                        onValueChange = { customUrl = it },
                        label = { Text("GGUF URL") },
                        placeholder = { Text("https://huggingface.co/.../model.gguf") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = customName,
                        onValueChange = { customName = it },
                        label = { Text("Filename (optional)") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = customSha,
                        onValueChange = { customSha = it },
                        label = { Text("Expected SHA-256 (optional)") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    error?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error) }
                    Button(
                        enabled = customUrl.isNotBlank(),
                        onClick = {
                            error = null
                            scope.launch {
                                runCatching {
                                    withContext(Dispatchers.IO) {
                                        NativeCore.startGgufDownload(customUrl.trim(), modelsDir.absolutePath, customName.trim(), customSha.trim())
                                    }
                                }.onSuccess {
                                    customUrl = ""
                                    customName = ""
                                    customSha = ""
                                    onJumpToQueue()
                                }.onFailure { error = it.message ?: "Download failed to start" }
                            }
                        },
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Icon(Icons.Outlined.CloudDownload, null)
                        Spacer(Modifier.width(6.dp))
                        Text("Start Resumable Download")
                    }
                }
            }
        }
    }
}

@Composable
private fun DownloadQueuePage(
    presets: List<ModelPreset>,
    modelsDir: File,
    jobs: List<DownloadJob>,
    onOpenInStudio: (WavAnalysis) -> Unit,
) {
    val scope = rememberCoroutineScope()
    if (jobs.isEmpty()) {
        Text(
            "No downloads yet. Choose a voice pack or model in Models, or fetch audio in Studio.",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        return
    }
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        jobs.forEach { job ->
            Surface(
                shape = RoundedCornerShape(16.dp),
                color = MaterialTheme.colorScheme.surfaceContainer,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text(job.title, style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
                            val kindTag = when {
                                job.kind != "gguf" -> "Audio"
                                job.title.endsWith(".obb") -> "Pack"
                                else -> "Model"
                            }
                            Text("$kindTag · ${job.stage}", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurface)
                        }
                        if (job.isActive) {
                            TextButton(
                                modifier = Modifier.semantics { contentDescription = "Cancel ${job.title}" },
                                onClick = { scope.launch(Dispatchers.IO) { NativeCore.cancelDownload(job.id) } },
                            ) { Text("Cancel") }
                        }
                    }
                    if (job.isActive) {
                        TransferProgress(job)
                    } else if (job.status == "completed" && job.bytesDone > 0) {
                        Text(packBytes(job.bytesDone), color = MaterialTheme.colorScheme.onSurface)
                    }
                    if (job.status == "failed") {
                        job.error?.let { Text(it, color = MaterialTheme.colorScheme.onSurface) }
                    }
                    if (job.kind == "gguf" && job.status == "failed" && presets.none { it.url == job.url }) {
                        Text("Retry in Models → Custom GGUF URL with the original filename and checksum.", color = MaterialTheme.colorScheme.onSurface)
                    }
                    job.retryPreset(presets, jobs)?.let { preset ->
                        if (preset.partialBytes > 0) {
                            Text("${packBytes(preset.partialBytes)} saved", color = MaterialTheme.colorScheme.onSurface)
                        }
                        StartPack(preset, modelsDir, retry = true, onStarted = {})
                    }
                    if (job.status == "completed" && job.analysis != null) {
                        OutlinedButton(onClick = { onOpenInStudio(job.analysis) }) {
                            Icon(Icons.Outlined.ContentCut, null)
                            Spacer(Modifier.width(6.dp))
                            Text("Trim & Clone in Studio")
                        }
                    }
                }
            }
        }
    }
}
