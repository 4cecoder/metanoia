package com.bytecats.metanoia.core

import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assume.assumeNotNull
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/** Opt in with a host JNI build and real release databases. See docs/DEVELOPMENT.md. */
@org.junit.runner.RunWith(org.robolectric.RobolectricTestRunner::class)
@org.robolectric.annotation.Config(sdk = [35])
class NativeRoundTripTest {
    @get:Rule val profile = TemporaryFolder()

    @Test fun navigateThroughRealRustAndReopen() {
        val content = System.getProperty("metanoia.fixture")
        assumeNotNull(content)
        fun open() = NativeCore.open(
            checkNotNull(content),
            profile.root.resolve("user.db").path,
            profile.root.resolve("settings.json").path,
        )
        val first = Passage(Witnesses.GREEK_BIBLE, "John", 1, 3)
        val second = Passage(Witnesses.ENGLISH_BIBLE, "John", 3, 16)
        val third = first.copy(verse = 8)
        val writes = LinkedBlockingQueue<String>()
        val saved = CoreViewModel(open(), ReadingTabs(listOf(first), 0)) { writes.put(it) }.use { core ->
            core.openTab(second)
            core.openTab(third)
            core.selectTab(0)
            core.selectTab(1)
            val snapshots = List(4) { checkNotNull(writes.poll(8, TimeUnit.SECONDS)) }
            runBlocking { withTimeout(8000) { core.state.first { it.passage == second } } }
            ReadingTabs.restore(snapshots.last(), first) { true }
        }
        assertEquals(listOf(first, second, third), saved.entries)
        assertEquals(second, saved.current)
        open().use { next ->
            next.dispatch(CoreAction.navigate(saved.current))
            assertEquals(second, CoreState.fromJson(next.snapshotJson()).passage)
        }
    }
}
