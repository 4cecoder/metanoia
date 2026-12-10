package com.bytecats.metanoia.reader

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.CheckCircle
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.QrCode2
import androidx.compose.material.icons.outlined.Stop
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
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
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.bytecats.metanoia.core.NativeCore
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

internal data class VoiceShareSessionUi(
    val mode: String,
    val url: String,
    val qrPayload: String,
    val lanIp: String,
    val port: Int,
    val qrWidth: Int,
    val qrBits: String,
    val voiceName: String?,
)

private fun parseSessionUi(json: String): VoiceShareSessionUi {
    val o = JSONObject(json)
    return VoiceShareSessionUi(
        mode = o.optString("mode", ""),
        url = o.optString("url", ""),
        qrPayload = o.optString("qrPayload", ""),
        lanIp = o.optString("lanIp", ""),
        port = o.optInt("port", 0),
        qrWidth = o.optInt("qrWidth", 0),
        qrBits = o.optString("qrBits", ""),
        voiceName = if (o.isNull("voiceName")) null else o.optString("voiceName", ""),
    )
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun VoiceShareLanPage(
    modelsDir: File,
    voicesDir: File,
    selectedVoice: String,
    initialPeerLink: String? = null,
    onVoiceInstalled: (String) -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()

    var modeTab by rememberSaveable { mutableIntStateOf(if (initialPeerLink != null) 2 else 0) }
    var installedVoices by remember { mutableStateOf<List<String>>(emptyList()) }
    var chosenSendVoice by rememberSaveable { mutableStateOf(selectedVoice) }
    var session by remember { mutableStateOf<VoiceShareSessionUi?>(null) }
    var statusLabel by remember { mutableStateOf<String?>(null) }
    var statusSuccess by remember { mutableStateOf(false) }
    var errorMsg by remember { mutableStateOf<String?>(null) }
    var peerLink by rememberSaveable { mutableStateOf(initialPeerLink.orEmpty()) }
    var busy by remember { mutableStateOf(false) }
    var lastHandledTransfers by remember { mutableIntStateOf(0) }

    // Load installed custom voices from Rust TTS status.
    LaunchedEffect(voicesDir, modelsDir, statusSuccess) {
        val list = withContext(Dispatchers.IO) {
            runCatching {
                val raw = NativeCore.ttsStatusJson(modelsDir.absolutePath, voicesDir.absolutePath)
                val arr = JSONObject(raw).optJSONArray("voices")
                buildList {
                    if (arr != null) {
                        for (i in 0 until arr.length()) {
                            val name = arr.optJSONObject(i)?.optString("name").orEmpty()
                            if (name.isNotBlank()) add(name)
                        }
                    }
                }
            }.getOrDefault(emptyList())
        }
        installedVoices = list
        if (chosenSendVoice.isBlank() || chosenSendVoice !in list) {
            chosenSendVoice = list.firstOrNull { it.equals(selectedVoice, ignoreCase = true) }
                ?: list.firstOrNull().orEmpty()
        }
    }

    // Stop ephemeral LAN server when leaving this screen.
    DisposableEffect(Unit) {
        onDispose { NativeCore.voiceShareStop() }
    }

    // Poll active session status (Send downloads or Receive inbox arrivals).
    LaunchedEffect(session) {
        val active = session ?: return@LaunchedEffect
        lastHandledTransfers = 0
        while (true) {
            val pollJson = withContext(Dispatchers.IO) {
                runCatching { NativeCore.voiceShareStatus(voicesDir.absolutePath) }.getOrNull()
            }
            if (pollJson != null) {
                val root = runCatching { JSONObject(pollJson) }.getOrNull()
                val st = root?.optJSONObject("status")
                when (st?.optString("state")) {
                    "waiting" -> {
                        statusSuccess = false
                        statusLabel = if (active.mode == "send") {
                            "Waiting for peer to scan (${active.lanIp}:${active.port})..."
                        } else {
                            "Listening for incoming voice (${active.lanIp}:${active.port})..."
                        }
                    }
                    "completed" -> {
                        val name = st.optString("voice_name", "voice")
                        val bytes = st.optInt("transferred_bytes", 0)
                        val transfers = st.optInt("transfers", 1)
                        val kb = (bytes / 1024).coerceAtLeast(1)
                        statusSuccess = true
                        statusLabel = if (active.mode == "receive") {
                            "Received '$name' ($kb KB)! Installed & ready."
                        } else {
                            "Sent '$name' ($kb KB, ${transfers}x)"
                        }
                        if (active.mode == "receive" && transfers > lastHandledTransfers) {
                            lastHandledTransfers = transfers
                            onVoiceInstalled(name)
                        }
                    }
                    "error" -> {
                        statusSuccess = false
                        errorMsg = st.optString("message", "Transfer error")
                    }
                }
            }
            delay(500)
        }
    }

    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text(
            "Share Voices Over Wi-Fi (QR)",
            style = MaterialTheme.typography.titleMedium,
            fontWeight = FontWeight.SemiBold,
        )
        Text(
            "Send or receive cloned voices (24 kHz WAV + transcript + chibi avatar) directly over local LAN.",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )

        SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
            val modes = listOf("Send QR", "Receive QR", "Connect")
            modes.forEachIndexed { idx, label ->
                SegmentedButton(
                    selected = modeTab == idx,
                    onClick = {
                        if (modeTab != idx) {
                            NativeCore.voiceShareStop()
                            session = null
                            statusLabel = null
                            errorMsg = null
                            modeTab = idx
                        }
                    },
                    shape = SegmentedButtonDefaults.itemShape(idx, modes.size),
                ) { Text(label) }
            }
        }

        if (errorMsg != null) {
            Surface(
                color = MaterialTheme.colorScheme.errorContainer,
                shape = RoundedCornerShape(10.dp),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(
                    errorMsg.orEmpty(),
                    color = MaterialTheme.colorScheme.onErrorContainer,
                    style = MaterialTheme.typography.bodySmall,
                    modifier = Modifier.padding(10.dp),
                )
            }
        }

        when (modeTab) {
            0 -> {
                // SEND MODE
                Text("1. Choose a voice to send", style = MaterialTheme.typography.labelLarge)
                if (installedVoices.isEmpty()) {
                    Text(
                        "No cloned voices installed yet. Clone one in Voice Studio first.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                } else {
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        installedVoices.forEach { name ->
                            FilterChip(
                                selected = chosenSendVoice.equals(name, ignoreCase = true),
                                onClick = {
                                    chosenSendVoice = name
                                    NativeCore.voiceShareStop()
                                    session = null
                                    errorMsg = null
                                },
                                label = { Text(name.replaceFirstChar { it.uppercase() }) },
                            )
                        }
                    }

                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Button(
                            enabled = chosenSendVoice.isNotBlank() && !busy,
                            onClick = {
                                scope.launch {
                                    busy = true
                                    errorMsg = null
                                    val res = withContext(Dispatchers.IO) {
                                        runCatching {
                                            parseSessionUi(
                                                NativeCore.voiceShareStartSend(
                                                    voicesDir.absolutePath,
                                                    chosenSendVoice,
                                                ),
                                            )
                                        }
                                    }
                                    busy = false
                                    res.onSuccess { session = it }
                                        .onFailure { errorMsg = it.message ?: "Failed to start send" }
                                }
                            },
                        ) {
                            Icon(Icons.Outlined.QrCode2, contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.width(6.dp))
                            Text(if (session == null) "Generate Send QR" else "Refresh QR")
                        }
                        if (session != null) {
                            OutlinedButton(
                                onClick = {
                                    NativeCore.voiceShareStop()
                                    session = null
                                    statusLabel = null
                                },
                            ) {
                                Icon(Icons.Outlined.Stop, contentDescription = null, modifier = Modifier.size(18.dp))
                                Spacer(Modifier.width(4.dp))
                                Text("Stop")
                            }
                        }
                    }
                }

                session?.let { active ->
                    QrSessionCard(
                        session = active,
                        instruction = "Scan on another phone or paste the link on your Mac/PC to pull & install.",
                        statusLabel = statusLabel,
                        statusSuccess = statusSuccess,
                        onCopy = { copyShareLinkToClipboard(context, active.qrPayload) },
                    )
                }
            }

            1 -> {
                // RECEIVE MODE
                Text(
                    "Show this QR code and wait. Any phone or computer on your Wi-Fi can scan it and push a voice straight here.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button(
                        enabled = !busy,
                        onClick = {
                            scope.launch {
                                busy = true
                                errorMsg = null
                                val res = withContext(Dispatchers.IO) {
                                    runCatching {
                                        parseSessionUi(
                                            NativeCore.voiceShareStartReceive(voicesDir.absolutePath),
                                        )
                                    }
                                }
                                busy = false
                                res.onSuccess { session = it }
                                    .onFailure { errorMsg = it.message ?: "Failed to start receiver" }
                            }
                        },
                    ) {
                        Icon(Icons.Outlined.QrCode2, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text(if (session == null) "Start Receiving (Show QR)" else "New QR")
                    }
                    if (session != null) {
                        OutlinedButton(
                            onClick = {
                                NativeCore.voiceShareStop()
                                session = null
                                statusLabel = null
                            },
                        ) { Text("Stop") }
                    }
                }

                session?.let { active ->
                    QrSessionCard(
                        session = active,
                        instruction = "Scan from a sender device (or paste this link on desktop) to push a voice here.",
                        statusLabel = statusLabel,
                        statusSuccess = statusSuccess,
                        onCopy = { copyShareLinkToClipboard(context, active.qrPayload) },
                    )
                }
            }

            else -> {
                // CONNECT / PASTE LINK MODE
                Text(
                    "Scan a Metanoia QR with your phone camera (opens here automatically) or paste a share link below:",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                OutlinedTextField(
                    value = peerLink,
                    onValueChange = { peerLink = it },
                    label = { Text("Peer Share Link") },
                    placeholder = { Text("metanoia://voice-pull?url=http://192.168.x.x:...") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )

                val isPush = peerLink.contains("voice-push") || peerLink.contains("/inbox/")
                if (isPush && installedVoices.isNotEmpty()) {
                    Text("Voice to push to waiting receiver:", style = MaterialTheme.typography.labelLarge)
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        installedVoices.forEach { name ->
                            FilterChip(
                                selected = chosenSendVoice.equals(name, ignoreCase = true),
                                onClick = { chosenSendVoice = name },
                                label = { Text(name.replaceFirstChar { it.uppercase() }) },
                            )
                        }
                    }
                }

                Button(
                    enabled = peerLink.isNotBlank() && !busy && (!isPush || chosenSendVoice.isNotBlank()),
                    onClick = {
                        scope.launch {
                            busy = true
                            errorMsg = null
                            statusLabel = null
                            val res = withContext(Dispatchers.IO) {
                                runCatching {
                                    NativeCore.voiceShareExecuteLink(
                                        voicesDir.absolutePath,
                                        peerLink.trim(),
                                        chosenSendVoice,
                                    )
                                }
                            }
                            busy = false
                            res.onSuccess { raw ->
                                val obj = JSONObject(raw)
                                val action = obj.optString("action")
                                val voiceName = obj.optString("voiceName", "voice")
                                statusSuccess = true
                                if (action == "pull") {
                                    statusLabel = "Installed '$voiceName' from peer!"
                                    onVoiceInstalled(voiceName)
                                } else {
                                    statusLabel = "Sent '$voiceName' to waiting peer!"
                                }
                            }.onFailure { err ->
                                statusSuccess = false
                                errorMsg = err.message ?: "Transfer failed"
                            }
                        }
                    },
                ) {
                    if (busy) {
                        CircularProgressIndicator(modifier = Modifier.size(16.dp), strokeWidth = 2.dp)
                        Spacer(Modifier.width(8.dp))
                    }
                    Text(if (isPush) "Push Voice to Receiver" else "Pull & Install Voice")
                }

                if (statusLabel != null) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        if (statusSuccess) {
                            Icon(
                                Icons.Outlined.CheckCircle,
                                contentDescription = null,
                                tint = Color(0xFF23A55A),
                                modifier = Modifier.size(18.dp),
                            )
                            Spacer(Modifier.width(6.dp))
                        }
                        Text(
                            statusLabel.orEmpty(),
                            style = MaterialTheme.typography.bodyMedium,
                            color = if (statusSuccess) Color(0xFF23A55A) else MaterialTheme.colorScheme.onSurface,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun QrSessionCard(
    session: VoiceShareSessionUi,
    instruction: String,
    statusLabel: String?,
    statusSuccess: Boolean,
    onCopy: () -> Unit,
) {
    Surface(
        tonalElevation = 2.dp,
        shape = RoundedCornerShape(14.dp),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(
            modifier = Modifier.padding(16.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            QrCodeView(width = session.qrWidth, bits = session.qrBits, sizeDp = 220)
            Text(
                instruction,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            if (statusLabel != null) {
                Text(
                    statusLabel,
                    style = MaterialTheme.typography.bodyMedium,
                    fontWeight = FontWeight.SemiBold,
                    color = if (statusSuccess) Color(0xFF23A55A) else MaterialTheme.colorScheme.primary,
                )
            }
            Text(
                session.qrPayload,
                style = MaterialTheme.typography.labelSmall.copy(
                    fontFamily = FontFamily.Monospace,
                    fontSize = 10.sp,
                ),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            OutlinedButton(onClick = onCopy) {
                Icon(Icons.Outlined.ContentCopy, contentDescription = null, modifier = Modifier.size(16.dp))
                Spacer(Modifier.width(6.dp))
                Text("Copy Share Link")
            }
        }
    }
}

@Composable
private fun QrCodeView(width: Int, bits: String, sizeDp: Int) {
    Box(
        modifier = Modifier
            .size(sizeDp.dp)
            .clip(RoundedCornerShape(12.dp))
            .background(Color.White)
            .padding(12.dp),
    ) {
        Canvas(modifier = Modifier.size((sizeDp - 24).dp)) {
            if (width <= 0 || bits.length < width * width) return@Canvas
            val cell = size.width / width.toFloat()
            for (r in 0 until width) {
                val rowOffset = r * width
                for (c in 0 until width) {
                    if (bits[rowOffset + c] == '1') {
                        drawRect(
                            color = Color.Black,
                            topLeft = Offset(c * cell, r * cell),
                            size = Size(cell + 0.5f, cell + 0.5f),
                        )
                    }
                }
            }
        }
    }
}

private fun copyShareLinkToClipboard(context: Context, text: String) {
    val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager ?: return
    cm.setPrimaryClip(ClipData.newPlainText("Metanoia Voice Share", text))
}
