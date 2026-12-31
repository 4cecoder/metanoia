package com.bytecats.metanoia.reader

import com.bytecats.metanoia.core.UpdateProgress
import java.io.File
import java.util.Locale
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

internal enum class UpdatePhase {
    CONNECTING, DOWNLOADING, VERIFYING, FAILED, READY,
    REQUEST_PERMISSION, WAIT_PERMISSION, OPEN_INSTALLER, WAIT_INSTALLER,
}

internal data class VerifiedApk(val file: File, val length: Long, val modified: Long) {
    fun available() = file.isFile && file.length() == length && file.lastModified() == modified
}

internal data class AppUpdate(
    val tag: String,
    val phase: UpdatePhase = UpdatePhase.CONNECTING,
    val downloaded: Long = 0,
    val total: Long = 0,
    val apk: VerifiedApk? = null,
    val collapsed: Boolean = false,
    val message: String? = null,
) {
    val fraction: Float?
        get() = if (total <= 0) null else (downloaded.toDouble() / total).coerceIn(0.0, 1.0).toFloat()

    val sizeText: String get() = updateBytes(downloaded)

    val progressText: String
        get() = if (total > 0) {
            val percent = if (downloaded >= total) 100 else (downloaded.toDouble() * 100 / total).toInt().coerceIn(0, 99)
            "$percent% · ${updateBytes(downloaded)} of ${updateBytes(total)}"
        } else "${updateBytes(downloaded)} downloaded"
}

private fun updateBytes(bytes: Long): String {
    val units = listOf("B", "KB", "MB", "GB")
    var value = bytes.coerceAtLeast(0L).toDouble()
    var unit = 0
    while (value >= 1000 && unit < units.lastIndex) {
        value /= 1000.0
        unit++
    }
    return if (unit == 0) "${value.toLong()} B" else String.format(Locale.getDefault(), "%.1f %s", value, units[unit])
}

/**
 * One process-wide job independent of any Activity or composition. Native downloads are blocking
 * and write resumable files. Serialize different tags too, and ignore superseded callbacks.
 */
internal class UpdateCoordinator(
    private val scope: CoroutineScope,
    private val download: (String, String, UpdateProgress) -> String,
) {
    private val current = MutableStateFlow<AppUpdate?>(null)
    val state = current.asStateFlow()
    private val writer = Mutex()
    private var generation = 0L

    @Synchronized
    fun ensure(directory: File, tag: String, retry: Boolean = false) {
        val existing = current.value
        if (tag.isBlank()) return
        if (retry) {
            if (existing?.tag != tag || existing.phase != UpdatePhase.FAILED) return
        } else if (existing?.tag == tag) return
        val ticket = ++generation
        current.value = AppUpdate(tag, collapsed = existing?.tag == tag && existing.collapsed)
        scope.launch {
            writer.withLock {
                if (!active(ticket)) return@withLock
                try {
                    val result = download(directory.absolutePath, tag, UpdateProgress { done, total ->
                        progress(ticket, done, total)
                    })
                    // The JNI method returns only after verification. Never publish a partial path,
                    // a sibling cache entry or an arbitrary location through the FileProvider.
                    val file = File(result).canonicalFile
                    check(file.parentFile == directory.canonicalFile && file.extension.equals("apk", true))
                    check(file.isFile && file.length() > 0)
                    complete(ticket, VerifiedApk(file, file.length(), file.lastModified()))
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (error: Exception) {
                    fail(ticket, error.message.orEmpty())
                } catch (_: LinkageError) {
                    fail(ticket, "unavailable")
                }
            }
        }
    }

    @Synchronized private fun active(ticket: Long) = generation == ticket

    @Synchronized private fun progress(ticket: Long, done: Long, total: Long) {
        val update = current.value ?: return
        if (!active(ticket) || update.phase !in listOf(
                UpdatePhase.CONNECTING, UpdatePhase.DOWNLOADING, UpdatePhase.VERIFYING,
            )
        ) return
        current.value = update.copy(
            phase = if (total > 0 && done >= total) UpdatePhase.VERIFYING else UpdatePhase.DOWNLOADING,
            downloaded = done.coerceAtLeast(0), total = total.coerceAtLeast(0),
        )
    }

    @Synchronized private fun complete(ticket: Long, apk: VerifiedApk) {
        if (active(ticket)) current.value = current.value?.copy(
            phase = UpdatePhase.READY, apk = apk, downloaded = apk.length, total = apk.length,
        )
    }

    @Synchronized private fun fail(ticket: Long, detail: String) {
        if (!active(ticket)) return
        val message = when {
            detail.contains("checksum", true) || detail.contains("sha256", true) ||
                detail.contains("sha-256", true) -> "Verification failed. Retry to download a fresh copy."
            detail.contains("no space", true) -> "Free up storage, then retry."
            else -> "Download interrupted. Retry to resume."
        }
        current.value = current.value?.copy(phase = UpdatePhase.FAILED, apk = null, message = message)
    }

    @Synchronized fun later(tag: String) {
        val update = current.value ?: return
        if (tag == update.tag) current.value = update.copy(collapsed = true)
    }

    @Synchronized fun requestInstall(tag: String, allowed: Boolean) {
        val update = current.value ?: return
        if (update.tag != tag || update.phase != UpdatePhase.READY) return
        current.value = update.copy(
            phase = if (allowed) UpdatePhase.OPEN_INSTALLER else UpdatePhase.REQUEST_PERMISSION, message = null,
        )
    }

    /** Claim the system action before launching it, so rotation cannot start it twice. */
    @Synchronized fun claim(tag: String, event: UpdatePhase): File? {
        val update = current.value ?: return null
        if (update.tag != tag || update.phase != event) return null
        val waiting = when (event) {
            UpdatePhase.REQUEST_PERMISSION -> UpdatePhase.WAIT_PERMISSION
            UpdatePhase.OPEN_INSTALLER -> UpdatePhase.WAIT_INSTALLER
            else -> return null
        }
        val apk = update.apk
        if (apk == null || !apk.available()) {
            current.value = update.copy(
                phase = UpdatePhase.FAILED, apk = null, message = "The cached update is unavailable. Retry to download it.",
            )
            return null
        }
        current.value = update.copy(phase = waiting)
        return apk.file
    }

    @Synchronized fun permissionReturned(tag: String?, allowed: Boolean) {
        val update = current.value ?: return
        if (tag != update.tag || update.phase != UpdatePhase.WAIT_PERMISSION) return
        current.value = if (allowed) update.copy(phase = UpdatePhase.OPEN_INSTALLER)
        else update.copy(phase = UpdatePhase.READY, message = "Allow installs from Metanoia to continue.")
    }

    @Synchronized fun installerReturned(tag: String?, failed: Boolean = false) {
        val update = current.value ?: return
        if (tag != update.tag || update.phase != UpdatePhase.WAIT_INSTALLER) return
        current.value = update.copy(
            phase = UpdatePhase.READY,
            message = if (failed) "Couldn’t open the installer. Try again." else null,
        )
    }
}
