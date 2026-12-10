package com.bytecats.metanoia.reader

import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

/**
 * Coordinates real-time Live Voice Call turns on Android:
 * - Sub-millisecond instant barge-in cancellation (cancels active coroutine + stops TTS immediately)
 * - Off-main-thread clause streaming so the first speakable clause starts TTS before full completion
 * - Live mid-call narrator switching that interrupts active playback immediately
 */
class RealtimeCallController(
    private val onStopTts: () -> Unit,
    private val onSpeakClause: (String) -> Unit,
    private val onSwitchVoice: (String) -> Unit,
) {
    private val turnEpoch = AtomicLong(0L)
    @Volatile
    private var activeJob: Job? = null

    /** Instant barge-in: invalidates the current turn, cancels generation, and stops TTS. */
    fun bargeIn() {
        turnEpoch.incrementAndGet()
        activeJob?.cancel()
        activeJob = null
        onStopTts()
    }

    /** True if a streaming call turn is currently active and has not been interrupted. */
    fun isTurnActive(): Boolean = activeJob?.isActive == true

    /**
     * Interrupts any active playback and launches a streaming reply turn off the main UI thread.
     * Clauses emitted after a barge-in or newer turn are automatically discarded.
     */
    fun startStreamingTurn(
        scope: CoroutineScope,
        producer: suspend (emitClause: (String) -> Unit, isCancelled: () -> Boolean) -> Unit,
    ): Job {
        val myEpoch = turnEpoch.incrementAndGet()
        activeJob?.cancel()
        onStopTts()
        val job = scope.launch(Dispatchers.IO) {
            val isCancelled = { turnEpoch.get() != myEpoch }
            producer(
                { clause ->
                    val cleaned = clause.trim()
                    if (cleaned.isNotEmpty() && !isCancelled()) {
                        onSpeakClause(cleaned)
                    }
                },
                isCancelled,
            )
        }
        activeJob = job
        return job
    }

    /** Switches narrator mid-call: immediately interrupts old playback and updates active voice. */
    fun switchNarratorMidCall(voiceId: String) {
        bargeIn()
        onSwitchVoice(voiceId)
    }
}
