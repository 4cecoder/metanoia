package com.bytecats.metanoia.core

import java.util.concurrent.Executors

/** One FIFO per native handle. Closing rejects new callbacks, then drains
 * accepted actions and their saves before releasing the handle exactly once. */
internal class SessionQueue {
    private val executor = Executors.newSingleThreadExecutor { runnable ->
        Thread(runnable, "metanoia-core-ui").apply { isDaemon = true }
    }

    @Synchronized
    fun submit(action: () -> Unit): Boolean {
        if (executor.isShutdown) return false
        executor.execute(action)
        return true
    }

    @Synchronized
    fun finish(release: () -> Unit) {
        if (executor.isShutdown) return
        executor.execute(release)
        executor.shutdown()
    }
}
