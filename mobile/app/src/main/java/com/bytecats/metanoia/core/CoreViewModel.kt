package com.bytecats.metanoia.core

import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

/**
 * Drop-in replacement for the data side of `MainViewModel`. It holds the core
 * handle, sends actions, and publishes [CoreState] as a [StateFlow]. Compose screens
 * read [state] and send [CoreAction] strings through [dispatch].
 *
 * Threading: every native call runs on one dedicated thread, so actions keep their
 * order. The wake callback arrives on a Rust worker thread and is posted to that same
 * thread. Parsing happens there too, never on the main thread.
 *
 * Lifecycle: this class is not an `androidx.lifecycle.ViewModel`, so it can be unit
 * tested. The cutover wraps it in one and calls [close] from `onCleared()`.
 */
class CoreViewModel(
    private val core: NativeCore.CoreHandle,
    initialTabs: ReadingTabs = ReadingTabs(listOf(CoreState().passage), 0),
    private val saveTabs: (String) -> Unit = {},
) : AutoCloseable {

    private val executor = Executors.newSingleThreadExecutor { runnable ->
        Thread(runnable, "metanoia-core-ui").apply { isDaemon = true }
    }
    private val scope = CoroutineScope(SupervisorJob() + executor.asCoroutineDispatcher())
    private val closed = AtomicBoolean(false)

    private val _state = MutableStateFlow(CoreState())
    val state: StateFlow<CoreState> = _state.asStateFlow()

    // Mutations share the native action queue. A delayed scroll from a previous
    // screen cannot overwrite a newly selected tab, even in the same chapter.
    private val _tabs = MutableStateFlow(initialTabs)
    val tabs = _tabs.asStateFlow()

    private fun store(next: ReadingTabs) {
        if (_tabs.value == next) return
        _tabs.value = next
        saveTabs(next.encode())
    }

    private fun switch(next: ReadingTabs) {
        val previous = _tabs.value
        if (previous == next) return
        if (previous.current != next.current || next.entries.size > previous.entries.size) {
            core.dispatch(CoreAction.navigate(next.current))
        }
        store(next)
        refresh()
    }

    fun openTab(p: Passage) = post { switch(_tabs.value.open(p)) }
    fun selectTab(index: Int) = post { switch(_tabs.value.select(index)) }
    fun closeTab(index: Int) = post { switch(_tabs.value.close(index)) }
    fun rememberScroll(snapshot: ReadingTabs, p: Passage) = post {
        if (snapshot === _tabs.value) store(snapshot.scrolled(snapshot.active, p))
    }

    /** Failures from actions or the core (bad JSON, closed handle). Not persisted. */
    private val _errors = MutableSharedFlow<String>(extraBufferCapacity = 16)
    val errors: SharedFlow<String> = _errors.asSharedFlow()

    init {
        core.setWaker(WakeListener { post { refresh() } })
        post {
            core.dispatch(CoreAction.navigate(initialTabs.current))
            refresh()
        }
    }

    /** Sends one action built with [CoreAction], then publishes the new state. */
    fun dispatch(actionJson: String) = post {
        core.dispatch(actionJson)
        refresh()
    }

    /** Attaches the narration engine (see [Speaker]); `null` detaches it. */
    fun attachSpeaker(speaker: Speaker?) = post { core.setSpeaker(speaker) }

    /** Attaches the PCM sink for in-process Qwen3 TTS; `null` detaches it. */
    fun attachPcmSink(sink: PcmSink?) = post { core.setPcmSink(sink) }

    /** Switches narration between system TTS and custom in-process Qwen3 TTS. */
    fun configureCustomTts(enabled: Boolean, modelsDir: String, voicesDir: String) = post {
        core.configureCustomTts(enabled, modelsDir, voicesDir)
    }

    /** Reads the last custom TTS error from the native core (if any). */
    fun checkTtsError(onResult: (String) -> Unit) = post {
        onResult(core.ttsLastError())
    }

    /** Reads live custom TTS generation progress JSON from the native core. */
    fun pollTtsProgress(onResult: (String) -> Unit) = post {
        onResult(core.ttsProgressJson())
    }

    /** Stops the core. Later calls are ignored. Safe to call from any thread. */
    override fun close() {
        if (!closed.compareAndSet(false, true)) return
        scope.launch { core.close() }.invokeOnCompletion {
            executor.shutdown()
            scope.cancel()
        }
    }

    /** Runs on the core thread. Drains finished results, then publishes the snapshot. */
    private fun refresh() {
        core.poll()
        val next = CoreState.fromJson(core.snapshotJson())
        val previous = _state.value
        store(_tabs.value.reconcile(previous.passage, next.passage,
            previous.reader.anchorSeq != next.reader.anchorSeq))
        _state.value = next
    }

    private fun post(block: () -> Unit) {
        if (closed.get()) return
        scope.launch {
            if (closed.get()) return@launch
            try {
                block()
            } catch (e: IllegalArgumentException) {
                _errors.tryEmit(e.message ?: "invalid action")
            } catch (e: IllegalStateException) {
                _errors.tryEmit(e.message ?: "core error")
            }
        }
    }
}
