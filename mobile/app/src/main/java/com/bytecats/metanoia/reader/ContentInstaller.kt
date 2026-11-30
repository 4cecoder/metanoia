package com.bytecats.metanoia.reader

import android.content.Context
import java.io.File

/**
 * Copies the bundled content shards (the `.db` files under `assets/content`) into `files/content`
 * on first run, and again whenever the bundled `CONTENT_VERSION` changes. Shards are
 * written to a temp name and renamed, so an interrupted copy never leaves a half file.
 */
object ContentInstaller {
    private const val ASSET_DIR = "content"
    private const val VERSION_FILE = "CONTENT_VERSION"

    /** Returns the content directory, ready for `NativeCore.open`. Blocking: run off the main thread. */
    fun ensureInstalled(context: Context): File {
        val dir = File(context.filesDir, ASSET_DIR).apply { mkdirs() }
        val shards = context.assets.list(ASSET_DIR).orEmpty().filter { it.endsWith(".db") }
        require(shards.isNotEmpty()) { "APK has no bundled content shards" }
        val bundled = context.assets.open("$ASSET_DIR/$VERSION_FILE").use { it.readBytes().decodeToString() }
        val marker = File(dir, VERSION_FILE)
        val upToDate = marker.isFile && marker.readText() == bundled && shards.all { File(dir, it).isFile }
        if (upToDate) return dir
        for (name in shards) {
            val tmp = File(dir, "$name.part")
            context.assets.open("$ASSET_DIR/$name").use { input ->
                tmp.outputStream().use { input.copyTo(it, 1 shl 16) }
            }
            val dest = File(dir, name)
            dest.delete()
            check(tmp.renameTo(dest)) { "could not install $name" }
        }
        marker.writeText(bundled)
        return dir
    }
}
