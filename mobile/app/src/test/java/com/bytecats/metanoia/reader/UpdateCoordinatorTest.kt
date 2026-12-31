package com.bytecats.metanoia.reader

import com.bytecats.metanoia.core.UpdateProgress
import java.io.File
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.yield
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class UpdateCoordinatorTest {
    @get:Rule val cache = TemporaryFolder()

    private fun apk(name: String = "release.apk") = cache.newFile(name).apply { writeBytes(ByteArray(200)) }

    @Test fun singleDownloadSurvivesDismissalAndRotationAndWaitsForVerification() = runBlocking {
        val file = apk()
        var calls = 0
        lateinit var updates: UpdateCoordinator
        updates = UpdateCoordinator(this) { dir, tag, listener ->
            calls++
            assertEquals(cache.root.absolutePath, dir)
            assertEquals("v2", tag)
            listener.onProgress(50, 200)
            assertEquals(0.25f, updates.state.value!!.fraction)
            assertEquals("25% · 50 B of 200 B", updates.state.value!!.progressText)
            updates.later(tag)
            updates.ensure(cache.root, tag)
            listener.onProgress(200, 200)
            assertEquals(UpdatePhase.VERIFYING, updates.state.value!!.phase)
            assertNull(updates.state.value!!.apk)
            updates.requestInstall(tag, true)
            assertNull(updates.claim(tag, UpdatePhase.OPEN_INSTALLER))
            file.path
        }
        repeat(3) { updates.ensure(cache.root, "v2") }
        yield()
        assertEquals(UpdatePhase.READY, updates.state.value!!.phase)
        assertTrue(updates.state.value!!.collapsed)
        updates.ensure(cache.root, "v2")
        yield()
        assertEquals(1, calls)
        updates.requestInstall("v2", true)
        assertEquals(file.canonicalFile, updates.claim("v2", UpdatePhase.OPEN_INSTALLER))
        assertNull(updates.claim("v2", UpdatePhase.OPEN_INSTALLER))
    }

    @Test fun retryResumesUsingSameDirectoryAndIgnoresStaleProgress() = runBlocking {
        val file = apk()
        var calls = 0
        lateinit var interrupted: UpdateProgress
        lateinit var updates: UpdateCoordinator
        updates = UpdateCoordinator(this) { dir, _, listener ->
            assertEquals(cache.root.absolutePath, dir)
            if (++calls == 1) {
                interrupted = listener
                listener.onProgress(70, 0)
                assertNull(updates.state.value!!.fraction)
                assertEquals("70 B downloaded", updates.state.value!!.progressText)
                error("connection lost")
            }
            listener.onProgress(70, 200)
            interrupted.onProgress(10, 200)
            assertEquals(70L, updates.state.value!!.downloaded)
            file.path
        }
        updates.ensure(cache.root, "v2")
        yield()
        assertEquals(UpdatePhase.FAILED, updates.state.value!!.phase)
        updates.ensure(cache.root, "v2")
        yield()
        assertEquals(1, calls)
        repeat(3) { updates.ensure(cache.root, "v2", retry = true) }
        yield()
        assertEquals(2, calls)
        assertEquals(UpdatePhase.READY, updates.state.value!!.phase)
    }

    @Test fun failedVerificationCannotBeInstalledEvenAtOneHundredPercent() = runBlocking {
        val updates = UpdateCoordinator(this) { _, _, listener ->
            listener.onProgress(200, 200)
            error("checksum mismatch")
        }
        updates.ensure(cache.root, "v2")
        yield()
        assertTrue(updates.state.value!!.message!!.contains("Verification failed"))
        updates.requestInstall("v2", true)
        assertNull(updates.claim("v2", UpdatePhase.OPEN_INSTALLER))
        assertNull(updates.state.value!!.apk)
    }

    @Test fun permissionReturnChecksActualGrantAndCannotLaunchTwice() = runBlocking {
        val file = apk()
        val updates = UpdateCoordinator(this) { _, _, _ -> file.path }
        updates.ensure(cache.root, "v2")
        yield()
        updates.requestInstall("v2", false)
        assertNotNull(updates.claim("v2", UpdatePhase.REQUEST_PERMISSION))
        assertNull(updates.claim("v2", UpdatePhase.REQUEST_PERMISSION))
        updates.permissionReturned("v2", false)
        assertEquals(UpdatePhase.READY, updates.state.value!!.phase)
        assertNotNull(updates.state.value!!.message)
        updates.requestInstall("v2", false)
        assertNotNull(updates.claim("v2", UpdatePhase.REQUEST_PERMISSION))
        updates.permissionReturned("older-tag", true)
        assertNull(updates.claim("v2", UpdatePhase.OPEN_INSTALLER))
        updates.permissionReturned("v2", true)
        assertEquals(file.canonicalFile, updates.claim("v2", UpdatePhase.OPEN_INSTALLER))
        updates.permissionReturned("v2", true)
        assertNull(updates.claim("v2", UpdatePhase.OPEN_INSTALLER))
        updates.installerReturned("v2")
        assertEquals(UpdatePhase.READY, updates.state.value!!.phase)
    }

    @Test fun partialOutsideOrEvictedFilesAreNeverHandedToInstaller() = runBlocking {
        val valid = apk()
        val external = File(cache.newFolder("other"), "elsewhere.apk").apply { writeText("outside") }
        for (file in listOf(apk("bad.apk.part"), external, valid)) {
            val updates = UpdateCoordinator(this) { _, _, _ -> file.path }
            updates.ensure(cache.root, "v2")
            yield()
            if (file == valid) file.delete()
            updates.requestInstall("v2", true)
            assertNull(updates.claim("v2", UpdatePhase.OPEN_INSTALLER))
            assertEquals(UpdatePhase.FAILED, updates.state.value!!.phase)
        }
    }

    @Test fun supersededTagCannotPublishLaterOrCarryOverDismissal() = runBlocking {
        val first = apk("one.apk")
        val second = apk("two.apk")
        lateinit var updates: UpdateCoordinator
        updates = UpdateCoordinator(this) { _, tag, listener ->
            if (tag == "v1") {
                updates.later("v1")
                updates.ensure(cache.root, "v2")
                listener.onProgress(20, 20)
                assertEquals(UpdatePhase.CONNECTING, updates.state.value!!.phase)
                first.path
            } else second.path
        }
        updates.ensure(cache.root, "v1")
        yield()
        yield()
        assertEquals(second.canonicalFile, updates.state.value!!.apk!!.file)
        assertFalse(updates.state.value!!.collapsed)
    }
}
