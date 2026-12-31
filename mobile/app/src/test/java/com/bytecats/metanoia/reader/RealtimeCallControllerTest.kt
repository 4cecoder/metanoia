package com.bytecats.metanoia.reader

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * CI-enforced real-time Live Voice Call unit tests for Android.
 *
 * Verifies:
 * 1. Instant barge-in dispatches `ttsStop` first and cancels in-flight reply generation in < 20 ms.
 * 2. Clause streaming emits the first speakable clause to TTS BEFORE the full reply completes.
 * 3. Live mid-call narrator switching immediately interrupts active playback and updates voice.
 */
class RealtimeCallControllerTest {

    @Test
    fun stopIsQueuedBeforeCancellationHandlersAndLateSpeechIsDropped() = runBlocking {
        val events = java.util.concurrent.CopyOnWriteArrayList<String>()
        val ready = CompletableDeferred<Unit>()
        val controller = RealtimeCallController(
            onStopTts = { events += "STOP" },
            onSpeakClause = { events += it },
            onSwitchVoice = {},
        )
        val job = controller.startStreamingTurn(this) { emit, _ ->
            kotlinx.coroutines.suspendCancellableCoroutine<Unit> { pending ->
                pending.invokeOnCancellation {
                    events += "CANCEL"
                    emit("stale")
                }
                ready.complete(Unit)
            }
        }
        ready.await()
        events.clear()
        controller.bargeIn()
        job.join()
        assertEquals(listOf("STOP", "CANCEL"), events.toList())
    }

    @Test
    fun bargeInCancelsActiveTurnAndDispatchesTtsStopImmediately() = runBlocking {
        // Warm up Dispatchers.IO so we measure true cancellation latency rather than JVM pool init.
        kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { Unit }
        val dispatched = java.util.concurrent.CopyOnWriteArrayList<String>()
        var stopAt = 0L
        val started = CompletableDeferred<Unit>()
        val controller = RealtimeCallController(
            onStopTts = { dispatched += "STOP"; stopAt = System.nanoTime() },
            onSpeakClause = { clause -> dispatched += "SPEAK:$clause" },
            onSwitchVoice = { v -> dispatched += "VOICE:$v" },
        )

        val job = controller.startStreamingTurn(this) { emitClause, isCancelled ->
            started.complete(Unit)
            for (i in 1..20) {
                if (isCancelled()) return@startStreamingTurn
                delay(5)
                emitClause("Clause $i.")
            }
        }

        started.await()
        dispatched.clear()
        stopAt = 0L
        val t0 = System.nanoTime()
        controller.bargeIn()
        val dispatchMs = (stopAt - t0) / 1_000_000.0
        job.join()
        val teardownMs = (System.nanoTime() - t0) / 1_000_000.0
        println("[REALTIME-ANDROID] bargeIn dispatch = ${"%.2f".format(dispatchMs)} ms, teardown = ${"%.2f".format(teardownMs)} ms")

        assertEquals("STOP", dispatched.last())
        assertTrue(job.isCancelled)
        assertTrue("bargeIn dispatch must complete within 5 ms, took ${dispatchMs}ms", dispatchMs <= 5.0)
        assertTrue("bargeIn coroutine teardown must complete within 50 ms, took ${teardownMs}ms", teardownMs <= 50.0)
        assertFalse("in-flight turn should be inactive after bargeIn", controller.isTurnActive())
    }

    @Test
    fun streamingReplyEmitsFirstClauseBeforeFullCompletion() = runBlocking {
        val events = mutableListOf<String>()
        val controller = RealtimeCallController(
            onStopTts = { events += "STOP" },
            onSpeakClause = { clause -> events += "SPEAK:$clause" },
            onSwitchVoice = {},
        )

        val job = controller.startStreamingTurn(this) { emitClause, _ ->
            emitClause("In John 3:16, agape means steadfast love.")
            events += "HALFWAY"
            delay(15)
            emitClause("It is an aorist active verb.")
        }
        job.join()

        val firstSpeakIdx = events.indexOf("SPEAK:In John 3:16, agape means steadfast love.")
        val halfwayIdx = events.indexOf("HALFWAY")
        assertTrue("first clause must be spoken BEFORE full reply completes: $events", firstSpeakIdx in 0 until halfwayIdx)
    }

    @Test
    fun midCallNarratorSwitchInterruptsPlaybackAndUpdatesVoiceImmediately() {
        val events = mutableListOf<String>()
        val controller = RealtimeCallController(
            onStopTts = { events += "STOP" },
            onSpeakClause = {},
            onSwitchVoice = { v -> events += "VOICE:$v" },
        )

        controller.switchNarratorMidCall("lennox")
        assertEquals(listOf("STOP", "VOICE:lennox"), events)
    }
}
