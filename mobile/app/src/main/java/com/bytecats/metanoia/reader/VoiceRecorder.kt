package com.bytecats.metanoia.reader

import android.annotation.SuppressLint
import android.content.Context
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.net.Uri
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Records 24 kHz mono 16-bit PCM directly into a standard RIFF WAV file for Qwen3 voice
 * cloning. Also copies user-imported WAV URIs into a staging file for Rust validation.
 */
class VoiceRecorder {
    companion object {
        const val SAMPLE_RATE = 24_000

        /** Copies a picked `content://` WAV URI into [dest] for Rust validation. */
        fun copyUriToFile(context: Context, uri: Uri, dest: File): File {
            context.contentResolver.openInputStream(uri)?.use { input ->
                FileOutputStream(dest).use { output -> input.copyTo(output) }
            } ?: error("Could not read selected file")
            return dest
        }

        /** Writes mono 16-bit PCM bytes into a standard 44-byte header RIFF WAV file. */
        fun writeWav(pcmBytes: ByteArray, sampleRate: Int, dest: File) {
            val dataSize = pcmBytes.size
            val header = ByteBuffer.allocate(44).order(ByteOrder.LITTLE_ENDIAN).apply {
                put("RIFF".toByteArray(Charsets.US_ASCII))
                putInt(36 + dataSize)
                put("WAVE".toByteArray(Charsets.US_ASCII))
                put("fmt ".toByteArray(Charsets.US_ASCII))
                putInt(16) // PCM chunk size
                putShort(1) // PCM format
                putShort(1) // mono
                putInt(sampleRate)
                putInt(sampleRate * 2) // byte rate
                putShort(2) // block align
                putShort(16) // bits per sample
                put("data".toByteArray(Charsets.US_ASCII))
                putInt(dataSize)
            }.array()
            FileOutputStream(dest).use { out ->
                out.write(header)
                out.write(pcmBytes)
            }
        }
    }

    private val recording = AtomicBoolean(false)
    private var worker: Thread? = null
    private val pcm = ByteArrayOutputStream()

    val isRecording: Boolean get() = recording.get()

    /** Starts capturing microphone audio. Caller must already hold `RECORD_AUDIO`. */
    @SuppressLint("MissingPermission")
    fun start() {
        if (!recording.compareAndSet(false, true)) return
        pcm.reset()
        val minBuf = AudioRecord.getMinBufferSize(
            SAMPLE_RATE,
            AudioFormat.CHANNEL_IN_MONO,
            AudioFormat.ENCODING_PCM_16BIT,
        ).coerceAtLeast(4096)
        val recorder = AudioRecord(
            MediaRecorder.AudioSource.VOICE_RECOGNITION,
            SAMPLE_RATE,
            AudioFormat.CHANNEL_IN_MONO,
            AudioFormat.ENCODING_PCM_16BIT,
            minBuf * 2,
        )
        if (recorder.state != AudioRecord.STATE_INITIALIZED) {
            recording.set(false)
            recorder.release()
            error("Microphone could not be initialized")
        }
        worker = Thread({
            val buf = ByteArray(minBuf)
            try {
                recorder.startRecording()
                while (recording.get()) {
                    val n = recorder.read(buf, 0, buf.size)
                    if (n > 0) {
                        synchronized(pcm) { pcm.write(buf, 0, n) }
                    }
                }
            } finally {
                runCatching { recorder.stop() }
                recorder.release()
            }
        }, "metanoia-voice-rec").apply {
            isDaemon = true
            start()
        }
    }

    /** Stops recording and writes the captured audio to [dest]. Returns duration in seconds. */
    fun stopToWav(dest: File): Float {
        recording.set(false)
        worker?.join(2_000)
        worker = null
        val bytes = synchronized(pcm) { pcm.toByteArray() }
        writeWav(bytes, SAMPLE_RATE, dest)
        return bytes.size.toFloat() / (SAMPLE_RATE * 2)
    }

    fun cancel() {
        recording.set(false)
        worker?.join(1_000)
        worker = null
        synchronized(pcm) { pcm.reset() }
    }
}
