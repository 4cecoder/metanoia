package com.bytecats.metanoia.reader

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference

/**
 * Pure-JVM concurrency and lifecycle safety tests for [PcmAudioPlayer].
 *
 * Verifies rapid `write()` / `pause()` / `resume()` / `stop()` / `drain()` / `shutdown()`
 * calls across concurrent threads never throw or deadlock (no Android `AudioTrack` hardware
 * or Robolectric required).
 */
class PcmAudioPlayerTest {
    @Test
    fun playbackStartsQuicklyAndRebuffersOnlyAfterUnderruns() {
        for (rate in listOf(16_000, 24_000, 48_000)) {
            val buffer = PlaybackBuffer(rate)
            val startup = rate * 350L / 1000
            assertFalse(buffer.ready(startup - 1, underruns = 0))
            assertTrue(buffer.ready(startup, underruns = 0))
            assertTrue(buffer.ready(1, underruns = 0))
            assertFalse(buffer.ready(startup, underruns = 1))
            assertFalse(buffer.ready(rate - 1L, underruns = 1))
            assertTrue(buffer.ready(rate.toLong(), underruns = 1))
            assertTrue(buffer.ready(1, underruns = 1))
            assertFalse(buffer.ready(startup, underruns = 2))
        }
    }


    @Test
    fun rapidConcurrentStopPauseResumeAndShutdownNeverThrowsOrDeadlocks() {
        val player = PcmAudioPlayer()
        val failure = AtomicReference<Throwable?>(null)
        val pool = Executors.newFixedThreadPool(4)
        val startGate = CountDownLatch(1)
        val doneGate = CountDownLatch(4)

        try {
            val tasks = listOf<() -> Unit>(
                {
                    val chunk = ShortArray(1024) { (it % 128).toShort() }
                    repeat(150) { player.write(chunk) }
                },
                {
                    repeat(150) {
                        player.pause()
                        player.resume()
                    }
                },
                {
                    repeat(150) {
                        player.stop()
                    }
                },
                {
                    repeat(75) {
                        player.pause()
                        player.stop()
                        player.resume()
                    }
                },
            )

            for (task in tasks) {
                pool.execute {
                    try {
                        startGate.await(2, TimeUnit.SECONDS)
                        task()
                    } catch (t: Throwable) {
                        failure.compareAndSet(null, t)
                    } finally {
                        doneGate.countDown()
                    }
                }
            }

            startGate.countDown()
            assertTrue(
                "concurrent lifecycle stress tasks must finish without deadlock",
                doneGate.await(5, TimeUnit.SECONDS),
            )
            failure.get()?.let { throw AssertionError("unexpected exception during lifecycle stress", it) }
        } finally {
            player.shutdown()
            pool.shutdownNow()
        }
    }

    @Test
    fun drainUnblocksImmediatelyOnStopAndShutdownIsIdempotent() {
        val player = PcmAudioPlayer()
        val drainFinished = CountDownLatch(1)
        val failure = AtomicReference<Throwable?>(null)

        try {
            player.pause()
            player.write(ShortArray(2048) { 100 })

            val drainThread = Thread {
                try {
                    player.drain()
                } catch (t: Throwable) {
                    failure.compareAndSet(null, t)
                } finally {
                    drainFinished.countDown()
                }
            }.apply {
                isDaemon = true
                start()
            }

            Thread.sleep(30)
            val t0 = System.nanoTime()
            player.stop()
            assertTrue(
                "drain() must unblock promptly when stop() increments generation",
                drainFinished.await(500, TimeUnit.MILLISECONDS),
            )
            val unblockMs = (System.nanoTime() - t0) / 1_000_000.0
            assertTrue("drain() unblock took ${unblockMs}ms, expected < 500ms", unblockMs < 500.0)
            drainThread.join(500)
            failure.get()?.let { throw AssertionError("unexpected exception in drain()", it) }
        } finally {
            player.shutdown()
            // Calling shutdown() twice must be safe and idempotent.
            player.shutdown()
        }
    }

    @Test
    fun drainCompletesCleanlyForQueuedChunksWithoutHardwareAudioTrack() {
        val player = PcmAudioPlayer()
        val finished = CountDownLatch(1)
        val failure = AtomicReference<Throwable?>(null)

        try {
            // Queue enough samples to exceed the 0.35s pre-buffer threshold (8,400 samples at 24 kHz)
            // plus a short trailing chunk, then drain cleanly.
            player.write(ShortArray(9_000) { (it % 64).toShort() })
            player.write(ShortArray(512) { 0 })

            Thread {
                try {
                    player.drain()
                } catch (t: Throwable) {
                    failure.compareAndSet(null, t)
                } finally {
                    finished.countDown()
                }
            }.apply {
                isDaemon = true
                start()
            }

            assertTrue(
                "drain() should finish cleanly even when AudioTrack is null in JVM tests",
                finished.await(2, TimeUnit.SECONDS),
            )
            failure.get()?.let { throw AssertionError("unexpected exception during drain()", it) }
        } finally {
            player.shutdown()
        }
    }
}
