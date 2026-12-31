package com.bytecats.metanoia.core

import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import org.junit.Assert.*
import org.junit.Test

class SessionLifecycleTest {
    @Test fun closingDrainsAcceptedEventsAndRejectsLateCallbacks() {
        val started = CountDownLatch(1)
        val resume = CountDownLatch(1)
        val closed = CountDownLatch(1)
        val trace = mutableListOf<String>()
        val queue = SessionQueue()
        queue.submit { started.countDown(); resume.await(5,TimeUnit.SECONDS); trace.add("read") }
        assertTrue(started.await(5,TimeUnit.SECONDS))
        queue.submit { trace.add("save") }
        queue.finish { trace.add("close"); closed.countDown() }
        queue.submit { trace.add("late") }
        queue.finish { trace.add("duplicate") }
        resume.countDown()
        assertTrue(closed.await(5,TimeUnit.SECONDS))
        assertEquals(listOf("read","save","close"),trace)
    }

    @Test fun racingProducersCannotRunAfterNativeRelease() {
        repeat(30) {
            val queue = SessionQueue()
            val accepted = AtomicInteger()
            val completed = AtomicInteger()
            val closed = CountDownLatch(1)
            val start = CountDownLatch(1)
            val producers = List(3) {
                kotlin.concurrent.thread {
                    start.await()
                    repeat(100) { if (queue.submit { completed.incrementAndGet() }) accepted.incrementAndGet() }
                }
            }
            start.countDown()
            queue.finish { closed.countDown() }
            producers.forEach { it.join() }
            assertTrue(closed.await(5,TimeUnit.SECONDS))
            assertEquals(accepted.get(),completed.get())
            assertFalse(queue.submit { fail("released") })
        }
    }

    @Test fun repeatedNavigationAndRestartsKeepIndependentAnchors() {
        val random = kotlin.random.Random(42)
        val first = Passage(Witnesses.GREEK_BIBLE,"John",1,1)
        var state = ReadingTabs(listOf(first),0)
        val model = mutableListOf(first)
        var active = 0
        repeat(2500) {
            val p = first.copy(chapter=random.nextInt(1,21),verse=random.nextInt(1,15))
            when (random.nextInt(5)) {
                0 -> if (model.size < 25) {
                    state=state.open(p); model.add(p); active=model.lastIndex
                }
                1 -> { active=random.nextInt(model.size); state=state.select(active) }
                2 -> { state=state.navigate(p); model[active]=p }
                3 -> if(model.size>1) {
                    val i=random.nextInt(model.size)
                    state=state.close(i); model.removeAt(i)
                    active=if(i<active) active-1 else minOf(active,model.lastIndex)
                }
                else -> state=ReadingTabs.restore(state.encode(), first){true}
            }
            assertEquals(model,state.entries)
            assertEquals(active,state.active)
        }
    }
}
