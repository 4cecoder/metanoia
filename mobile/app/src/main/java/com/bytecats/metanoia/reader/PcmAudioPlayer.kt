package com.bytecats.metanoia.reader

import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import android.os.Build
import com.bytecats.metanoia.core.PcmSink
import java.util.concurrent.CountDownLatch
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger

/** Start on the first synthesis callback, then accumulate a larger cushion after a gap. */
internal class PlaybackBuffer(private val rate: Int) {
    private var lastUnderruns = 0
    private var target = rate * 350L / 1000

    fun ready(samples: Long, underruns: Int): Boolean {
        if (underruns > lastUnderruns) {
            lastUnderruns = underruns
            target = rate.toLong()
        }
        if (samples < target) return false
        target = 0
        return true
    }
}

/**
 * Decoupled, jitter-buffered PCM playback sink backed by Android [AudioTrack].
 *
 * Rust synthesis pushes chunks via [write] without blocking on audio hardware. A dedicated
 * playback thread buffers 350 ms of audio at startup and 1 s after an underrun. Short
 * utterances start immediately on [drain]. [drain] waits until the hardware playback head finishes
 * the last written frame so verses never cut off abruptly.
 */
class PcmAudioPlayer : PcmSink {
    private sealed interface Cmd {
        data class Open(val sampleRate: Int, val gen: Int) : Cmd
        data class Chunk(val samples: ShortArray, val gen: Int) : Cmd
        data class Drain(val gen: Int, val done: CountDownLatch) : Cmd
    }

    private val queue = LinkedBlockingQueue<Cmd>()
    private val generation = AtomicInteger(0)
    private val paused = AtomicBoolean(false)
    private val alive = AtomicBoolean(true)

    private val trackLock = Any()
    private var track: AudioTrack? = null
    private var currentRate = 0

    private val worker = Thread({ runLoop() }, "metanoia-pcm-out").apply {
        isDaemon = true
        priority = Thread.MAX_PRIORITY
        start()
    }

    override fun open(sampleRate: Int) {
        val gen = generation.get()
        queue.offer(Cmd.Open(sampleRate, gen))
    }

    override fun write(samples: ShortArray) {
        if (samples.isEmpty()) return
        val gen = generation.get()
        queue.offer(Cmd.Chunk(samples, gen))
    }

    override fun drain() {
        val gen = generation.get()
        val done = CountDownLatch(1)
        queue.offer(Cmd.Drain(gen, done))
        while (generation.get() == gen && alive.get()) {
            try {
                if (done.await(20, TimeUnit.MILLISECONDS)) break
            } catch (_: InterruptedException) {
                break
            }
        }
    }

    override fun pause() {
        paused.set(true)
        synchronized(trackLock) {
            runCatching {
                if (track?.playState == AudioTrack.PLAYSTATE_PLAYING) {
                    track?.pause()
                }
            }
        }
    }

    override fun resume() {
        paused.set(false)
        synchronized(trackLock) {
            runCatching {
                if (track?.playState == AudioTrack.PLAYSTATE_PAUSED) {
                    track?.play()
                }
            }
        }
    }

    override fun stop() {
        generation.incrementAndGet()
        paused.set(false)
        queue.clear()
        synchronized(trackLock) {
            runCatching {
                track?.pause()
                track?.flush()
            }
        }
    }

    fun shutdown() {
        alive.set(false)
        stop()
        worker.interrupt()
        synchronized(trackLock) { releaseLocked() }
    }

    private fun runLoop() {
        val pending = ArrayDeque<ShortArray>()
        var pendingSamples = 0L
        var buffer = PlaybackBuffer(24_000)
        var playing = false
        var totalFramesWritten = 0L
        var activeGen = -1

        while (alive.get()) {
            val cmd = try {
                queue.take()
            } catch (_: InterruptedException) {
                continue
            }

            when (cmd) {
                is Cmd.Open -> {
                    if (cmd.gen != generation.get()) continue
                    activeGen = cmd.gen
                    pending.clear()
                    pendingSamples = 0L
                    playing = false
                    totalFramesWritten = 0L
                    buffer = PlaybackBuffer(cmd.sampleRate)
                    ensureTrack(cmd.sampleRate)
                }

                is Cmd.Chunk -> {
                    if (cmd.gen != generation.get()) continue
                    if (cmd.gen != activeGen) {
                        activeGen = cmd.gen
                        pending.clear()
                        pendingSamples = 0L
                        playing = false
                        totalFramesWritten = 0L
                        buffer = PlaybackBuffer(currentRate.takeIf { it > 0 } ?: 24_000)
                    }
                    val underruns = if (playing) {
                        synchronized(trackLock) { track?.underrunCount ?: 0 }
                    } else 0
                    if (!buffer.ready(pendingSamples + cmd.samples.size, underruns)) {
                        pending.addLast(cmd.samples)
                        pendingSamples += cmd.samples.size
                    } else {
                        if (!playing) {
                            startTrack()
                            playing = true
                        }
                        while (pending.isNotEmpty() && cmd.gen == generation.get()) {
                            totalFramesWritten += writeBlocking(pending.removeFirst(), cmd.gen)
                        }
                        pendingSamples = 0L
                        totalFramesWritten += writeBlocking(cmd.samples, cmd.gen)
                    }
                }

                is Cmd.Drain -> {
                    try {
                        if (cmd.gen != generation.get()) continue
                        if (pending.isNotEmpty()) {
                            if (!playing) startTrack()
                            playing = true
                            while (pending.isNotEmpty() && cmd.gen == generation.get()) {
                                val buf = pending.removeFirst()
                                totalFramesWritten += writeBlocking(buf, cmd.gen)
                            }
                            pendingSamples = 0L
                        }
                        if (playing && totalFramesWritten > 0) {
                            waitForPlaybackHead(totalFramesWritten, cmd.gen)
                        }
                    } finally {
                        playing = false
                        totalFramesWritten = 0L
                        cmd.done.countDown()
                    }
                }
            }
        }
    }

    private fun ensureTrack(sampleRate: Int) {
        synchronized(trackLock) {
            // Recreate track on each fresh utterance so playbackHeadPosition resets cleanly to 0.
            releaseLocked()
            val minBuf = AudioTrack.getMinBufferSize(
                sampleRate,
                AudioFormat.CHANNEL_OUT_MONO,
                AudioFormat.ENCODING_PCM_16BIT,
            )
            // AudioTrack normally waits for a full ring before playback. On Android 12+
            // decouple its start threshold from capacity. Older devices use a short ring
            // with the worker queue retaining the rest of the generated audio.
            val frames = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                sampleRate * 4
            } else {
                sampleRate / 4
            }
            val bufferBytes = (frames * 2).coerceAtLeast(minBuf)
            val attrs = AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_MEDIA)
                .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                .build()
            val format = AudioFormat.Builder()
                .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                .setSampleRate(sampleRate)
                .setChannelMask(AudioFormat.CHANNEL_OUT_MONO)
                .build()
            track = AudioTrack.Builder()
                .setAudioAttributes(attrs)
                .setAudioFormat(format)
                .setBufferSizeInBytes(bufferBytes)
                .setTransferMode(AudioTrack.MODE_STREAM)
                .build()
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                track?.setStartThresholdInFrames(sampleRate / 8)
            }
            currentRate = sampleRate
        }
    }

    private fun startTrack() {
        while (paused.get() && alive.get()) {
            try {
                Thread.sleep(25)
            } catch (_: InterruptedException) {
                return
            }
        }
        synchronized(trackLock) {
            runCatching { track?.play() }
        }
    }

    private fun writeBlocking(samples: ShortArray, gen: Int): Long {
        var offset = 0
        var writtenTotal = 0L
        while (offset < samples.size && gen == generation.get() && alive.get()) {
            while (paused.get() && gen == generation.get() && alive.get()) {
                try {
                    Thread.sleep(25)
                } catch (_: InterruptedException) {
                    return writtenTotal
                }
            }
            if (gen != generation.get()) break
            val n = synchronized(trackLock) {
                val t = track
                if (t == null || t.state != AudioTrack.STATE_INITIALIZED) {
                    -1
                } else {
                    runCatching {
                        val step = (samples.size - offset).coerceAtMost(2048)
                        t.write(samples, offset, step, AudioTrack.WRITE_BLOCKING)
                    }.getOrDefault(-1)
                }
            }
            if (n <= 0) break
            offset += n
            writtenTotal += n
        }
        return writtenTotal
    }

    private fun waitForPlaybackHead(targetFrames: Long, gen: Int) {
        val startMs = System.currentTimeMillis()
        val maxWaitMs = ((targetFrames * 1000L) / currentRate.coerceAtLeast(24_000)) + 1500L
        while (gen == generation.get() && alive.get()) {
            if (paused.get()) {
                try {
                    Thread.sleep(25)
                } catch (_: InterruptedException) {
                    return
                }
                continue
            }
            val head = synchronized(trackLock) {
                runCatching { track?.playbackHeadPosition?.toLong()?.and(0xFFFFFFFFL) ?: targetFrames }
                    .getOrDefault(targetFrames)
            }
            if (head >= targetFrames) break
            if (System.currentTimeMillis() - startMs > maxWaitMs) break
            try {
                Thread.sleep(20)
            } catch (_: InterruptedException) {
                return
            }
        }
    }

    private fun releaseLocked() {
        runCatching {
            track?.pause()
            track?.flush()
            track?.stop()
            track?.release()
        }
        track = null
        currentRate = 0
    }
}
