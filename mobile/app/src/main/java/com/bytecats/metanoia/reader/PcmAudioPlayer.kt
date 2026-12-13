package com.bytecats.metanoia.reader

import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import com.bytecats.metanoia.core.PcmSink
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong

/**
 * Decoupled, jitter-buffered PCM playback sink backed by Android [AudioTrack].
 *
 * Rust synthesis pushes chunks via [write] without blocking on audio hardware. A dedicated
 * playback thread pre-buffers ~2.0 seconds of audio before starting [AudioTrack.play] (or
 * starts immediately on [drain] for short verses), eliminating choppy underruns during
 * real-time custom voice cloning. [drain] waits until the hardware playback head finishes
 * the last written frame so verses never cut off abruptly.
 */
class PcmAudioPlayer : PcmSink {
    private sealed interface Cmd {
        data class Open(val sampleRate: Int, val gen: Int) : Cmd
        data class Chunk(val samples: ShortArray, val gen: Int) : Cmd
        data class Drain(val gen: Int, val done: AtomicBoolean) : Cmd
    }

    private val queue = LinkedBlockingQueue<Cmd>()
    private val generation = AtomicInteger(0)
    private val paused = AtomicBoolean(false)
    private val alive = AtomicBoolean(true)
    private val queuedSamples = AtomicLong(0)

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
        queuedSamples.addAndGet(samples.size.toLong())
        queue.offer(Cmd.Chunk(samples.copyOf(), gen))
    }

    override fun drain() {
        val gen = generation.get()
        val done = AtomicBoolean(false)
        queue.offer(Cmd.Drain(gen, done))
        while (!done.get() && generation.get() == gen && alive.get()) {
            try {
                Thread.sleep(20)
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
        queuedSamples.set(0)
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
        var playing = false
        var totalFramesWritten = 0L
        var activeGen = -1

        while (alive.get()) {
            val cmd = try {
                queue.poll(50, TimeUnit.MILLISECONDS)
            } catch (_: InterruptedException) {
                continue
            } ?: continue

            when (cmd) {
                is Cmd.Open -> {
                    if (cmd.gen != generation.get()) continue
                    activeGen = cmd.gen
                    pending.clear()
                    pendingSamples = 0L
                    playing = false
                    totalFramesWritten = 0L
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
                    }
                    queuedSamples.addAndGet(-cmd.samples.size.toLong()).coerceAtLeast(0L)
                    if (!playing) {
                        pending.addLast(cmd.samples)
                        pendingSamples += cmd.samples.size
                        // Segments are already smoothly assembled on Rust side; start quickly once
                        // 0.35s is buffered so playback begins immediately without stutter.
                        val threshold = (currentRate.coerceAtLeast(24_000) * 35 / 100).toLong()
                        if (pendingSamples >= threshold) {
                            startTrack()
                            playing = true
                            while (pending.isNotEmpty() && cmd.gen == generation.get()) {
                                val buf = pending.removeFirst()
                                totalFramesWritten += writeBlocking(buf, cmd.gen)
                            }
                            pendingSamples = 0L
                        }
                    } else {
                        totalFramesWritten += writeBlocking(cmd.samples, cmd.gen)
                    }
                }

                is Cmd.Drain -> {
                    try {
                        if (cmd.gen != generation.get()) continue
                        if (!playing && pending.isNotEmpty()) {
                            startTrack()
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
                        cmd.done.set(true)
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
            ).coerceAtLeast(sampleRate / 2)
            // 4-second hardware ring buffer prevents underruns across verse boundaries.
            val bufferBytes = (sampleRate * 2 * 4).coerceAtLeast(minBuf * 4)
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
