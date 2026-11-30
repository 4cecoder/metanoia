package com.bytecats.metanoia.core

/**
 * Receives the wake signal from the Rust core. It runs on a native worker thread,
 * so do no UI work here. Move to a dispatcher and call [CoreHandle.poll].
 *
 * The JNI side calls `onWake()` by name, so R8 must keep this interface (see
 * docs/ANDROID_RUST_BRIDGE.md, "Release build").
 */
fun interface WakeListener {
    fun onWake()
}

/**
 * Plays narration for the Rust runtime with the platform speech engine. [speak] gets
 * `{"voice":..,"verses":[{"number":n,"text":..}]}`; progress goes back to the core as
 * `tts_verse_started` / `tts_finished` actions.
 */
interface Speaker {
    fun speak(json: String)
    fun stop()
    fun pause()
    fun resume()
}

/**
 * JNI surface of `libmetanoia_jni.so`. The library loads on first use, not when the
 * class is initialised, so JVM tests that never open a core never load native code.
 *
 * Every Rust function is in `rust/apps/metanoia-jni/src/jni_api.rs`. Logic is in Rust.
 * The natives take and return JSON strings only.
 */
object NativeCore {
    private const val LIBRARY = "metanoia_jni"

    private val loaded: Boolean by lazy {
        System.loadLibrary(LIBRARY)
        true
    }

    /**
     * Opens the core. [contentDir] is the sharded content directory (`files/content`)
     * holding `core.db`, witness shards, `index.db` and any installed lexicon shards.
     * [settingsPath] is the path of the settings file (holding JSON). Missing settings
     * fall back to defaults.
     *
     * @throws IllegalStateException when a DB cannot be opened.
     */
    fun open(contentDir: String, userDb: String, settingsPath: String): CoreHandle {
        check(loaded)
        return CoreHandle(nativeInit(contentDir, userDb, settingsPath))
    }

    /**
     * Finds and verifies the OBB packs for [packageName] in [obbDir] and extracts the
     * content layer packs (`content-orthodox`, `lexicon`, ...) into `[filesDir]/content`
     * when newer. Returns the JSON read by [AssetPacks]. Never throws for a bad pack.
     * Problems are listed in the returned JSON.
     */
    fun resolvePacks(obbDir: String, filesDir: String, packageName: String): String {
        check(loaded)
        return nativeResolvePacks(obbDir, filesDir, packageName)
    }

    /**
     * The book list of [canon] (`"orthodox"` by default) from the core, as JSON
     * `[{id,title,section,chapters}]` in canon order. Parse with `BookCatalog.parse`.
     */
    fun booksJson(contentDir: String, canon: String): String {
        check(loaded)
        return nativeBooks(contentDir, canon)
    }

    /**
     * Downloads the latest release APK into [dir] and verifies its SHA-256 in Rust.
     * Returns the APK path. Blocking; throws on any failure.
     */
    fun downloadUpdate(dir: String): String {
        check(loaded)
        return nativeDownloadUpdate(dir)
    }

    @JvmStatic
    private external fun nativeDownloadUpdate(dir: String): String

    @JvmStatic
    private external fun nativeBooks(contentDir: String, canon: String): String

    @JvmStatic
    private external fun nativeInit(contentDir: String, userDb: String, settingsJson: String): Long

    @JvmStatic
    private external fun nativeDispatch(handle: Long, actionJson: String)

    @JvmStatic
    private external fun nativeSnapshot(handle: Long): String

    @JvmStatic
    private external fun nativePoll(handle: Long): Boolean

    @JvmStatic
    private external fun nativeSetWaker(handle: Long, callback: WakeListener)

    @JvmStatic
    private external fun nativeSetSpeaker(handle: Long, speaker: Speaker?)

    @JvmStatic
    private external fun nativeRelease(handle: Long)

    @JvmStatic
    private external fun nativeResolvePacks(obbDir: String, filesDir: String, packageName: String): String

    /**
     * One open core. Owns a native thread and a runtime. Call [close] exactly once
     * (or let the owning [CoreViewModel] do it). Calls after [close] throw IllegalStateException.
     */
    class CoreHandle internal constructor(private var handle: Long) : AutoCloseable {

        /** Sends one action (JSON from [CoreAction]). Effects run on the core's workers. */
        @Synchronized
        fun dispatch(actionJson: String) {
            nativeDispatch(live(), actionJson)
        }

        /** The current `State` as JSON. Parse with [CoreState.fromJson]. */
        @Synchronized
        fun snapshotJson(): String = nativeSnapshot(live())

        /** Applies finished worker results. True when the state changed. */
        @Synchronized
        fun poll(): Boolean = nativePoll(live())

        /** Registers the wake listener. Replaces any previous one. */
        @Synchronized
        fun setWaker(listener: WakeListener) {
            nativeSetWaker(live(), listener)
        }

        /** Attaches the narration engine (`null` detaches it). */
        fun setSpeaker(speaker: Speaker?) {
            nativeSetSpeaker(live(), speaker)
        }

        @Synchronized
        override fun close() {
            val h = handle
            if (h != 0L) {
                handle = 0L
                nativeRelease(h)
            }
        }

        private fun live(): Long {
            val h = handle
            check(h != 0L) { "core handle is closed" }
            return h
        }
    }
}
