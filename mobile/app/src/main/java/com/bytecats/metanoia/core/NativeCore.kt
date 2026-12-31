package com.bytecats.metanoia.core

import androidx.annotation.Keep

/** JNI calls this method by name on the download thread. A zero total means unknown size. */
@Keep
fun interface UpdateProgress {
    @Keep
    fun onProgress(downloaded: Long, total: Long)
}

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
 * Receives 24 kHz mono 16-bit PCM chunks streamed from the in-process Rust Qwen3 engine.
 * Backed by Android `AudioTrack`.
 */
interface PcmSink {
    fun open(sampleRate: Int)
    /** JNI transfers ownership of a fresh array. The sink may retain it after return. */
    fun write(samples: ShortArray)
    fun drain()
    fun pause()
    fun resume()
    fun stop()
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

    /** Returns a verified APK for [expectedTag]. Blocks the caller while native code resumes the download. */
    fun downloadUpdate(dir: String, expectedTag: String, listener: UpdateProgress): String {
        check(loaded)
        return nativeDownloadUpdateWithProgress(dir, expectedTag, listener)
    }

    /** Hardware / Tensor G4 profile (SoC, P-core mask, NEON dotprod/i8mm, TPU note) as JSON. */
    fun hardwareInfoJson(): String {
        check(loaded)
        return nativeHardwareInfo()
    }

    /** Custom Qwen3 model availability and registered clone voices as JSON. */
    fun ttsStatusJson(modelsDir: String, voicesDir: String): String {
        check(loaded)
        return nativeTtsStatus(modelsDir, voicesDir)
    }

    /** Validates and registers a custom voice WAV into [voicesDir]/voices.json. */
    fun registerVoice(voicesDir: String, name: String, wavPath: String, transcript: String): String {
        check(loaded)
        return nativeRegisterVoice(voicesDir, name, wavPath, transcript)
    }

    /** Removes a custom voice from [voicesDir]/voices.json and deletes its WAV/prep files. */
    fun deleteVoice(voicesDir: String, name: String) {
        check(loaded)
        nativeDeleteVoice(voicesDir, name)
    }

    /** Offline verse-grounded Koine Greek tutor reply from `metanoia-tutor`. */
    fun greekTutorReply(contextJson: String, question: String): String {
        check(loaded)
        return nativeGreekTutorReply(contextJson, question)
    }

    /** Catalog of known GGUF models and their on-disk status in [modelsDir]. */
    fun downloadCatalogJson(modelsDir: String): String {
        check(loaded)
        return nativeDownloadCatalog(modelsDir)
    }

    /** Live snapshot of all GGUF and mediagrab (yt-dlp port) download jobs as JSON. */
    fun downloadsSnapshotJson(): String {
        check(loaded)
        return nativeDownloadsSnapshot()
    }

    /** Starts a resumable GGUF download job into [destDir]/[fileName]. Returns `jobId`. */
    fun startGgufDownload(url: String, destDir: String, fileName: String, expectedSha256: String): String {
        check(loaded)
        return nativeStartGgufDownload(url, destDir, fileName, expectedSha256)
    }

    /** Starts a pure-Rust `mediagrab` (yt-dlp port) audio extraction job. Returns `jobId`. */
    fun startMediaGrab(url: String, cacheDir: String, startSec: Double = -1.0, endSec: Double = -1.0): String {
        check(loaded)
        return nativeStartMediaGrab(url, cacheDir, startSec, endSec)
    }

    /** Analyzes a WAV file: duration, suggested cleanest 10-20s span, and 64 waveform peaks. */
    fun analyzeWavJson(wavPath: String): String {
        check(loaded)
        return nativeAnalyzeWav(wavPath)
    }

    /** Trims [sourceWav] to [startSec]..[endSec] at 24 kHz mono and registers it as a voice clone. */
    fun trimAndRegisterVoice(
        sourceWav: String,
        voicesDir: String,
        name: String,
        startSec: Double,
        endSec: Double,
        transcript: String,
    ): String {
        check(loaded)
        return nativeTrimAndRegisterVoice(sourceWav, voicesDir, name, startSec, endSec, transcript)
    }

    /** Magic Transcribe: runs pure-Rust Whisper Tiny on [startSec]..[endSec] of [wavPath]. */
    fun transcribeClip(modelsDir: String, wavPath: String, startSec: Double, endSec: Double): String {
        check(loaded)
        return nativeTranscribeClip(modelsDir, wavPath, startSec, endSec)
    }

    /** Cancels an active download job. */
    fun cancelDownload(jobId: String): Boolean {
        check(loaded)
        return nativeCancelDownload(jobId)
    }

    /** Starts a LAN Send QR session for [voiceName]. Returns JSON with QR grid & payload. */
    fun voiceShareStartSend(voicesDir: String, voiceName: String): String {
        check(loaded)
        return nativeVoiceShareStartSend(voicesDir, voiceName)
    }

    /** Starts a LAN Receive QR inbox session. Returns JSON with QR grid & payload. */
    fun voiceShareStartReceive(voicesDir: String): String {
        check(loaded)
        return nativeVoiceShareStartReceive(voicesDir)
    }

    /** Polls the active LAN Voice Share session status (auto-registering received voices). */
    fun voiceShareStatus(voicesDir: String): String {
        check(loaded)
        return nativeVoiceShareStatus(voicesDir)
    }

    /** Stops any active LAN Voice Share session. */
    fun voiceShareStop() {
        if (loaded) nativeVoiceShareStop()
    }

    /** Pulls or pushes a voice using a scanned/pasted `metanoia://voice-pull` or `metanoia://voice-push` link. */
    fun voiceShareExecuteLink(voicesDir: String, link: String, sendVoiceName: String): String {
        check(loaded)
        return nativeVoiceShareExecuteLink(voicesDir, link, sendVoiceName)
    }

    /** Cross-testament Strong's Greek concordance (OT LXX + NT) as JSON. */
    fun concordanceJson(contentDir: String, strongs: String): String {
        check(loaded)
        return nativeConcordanceJson(contentDir, strongs)
    }

    /** Side-by-side witness comparison for a single verse as JSON. */
    fun compareVerseJson(contentDir: String, work: String, chapter: Int, verse: Int): String {
        check(loaded)
        return nativeCompareVerseJson(contentDir, work, chapter, verse)
    }

    /** Configures or clears the optional remote Home GPU / Tailnet TTS server (`POST /v1/tts`). */
    fun setRemoteServer(enabled: Boolean, url: String) {
        check(loaded)
        nativeSetRemoteServer(enabled, url)
    }

    @JvmStatic
    private external fun nativeTranscribeClip(
        modelsDir: String,
        wavPath: String,
        startSec: Double,
        endSec: Double,
    ): String

    @JvmStatic
    private external fun nativeDownloadCatalog(modelsDir: String): String

    @JvmStatic
    private external fun nativeDownloadsSnapshot(): String

    @JvmStatic
    private external fun nativeStartGgufDownload(
        url: String,
        destDir: String,
        fileName: String,
        expectedSha256: String,
    ): String

    @JvmStatic
    private external fun nativeStartMediaGrab(
        url: String,
        cacheDir: String,
        startSec: Double,
        endSec: Double,
    ): String

    @JvmStatic
    private external fun nativeAnalyzeWav(wavPath: String): String

    @JvmStatic
    private external fun nativeTrimAndRegisterVoice(
        sourceWav: String,
        voicesDir: String,
        name: String,
        startSec: Double,
        endSec: Double,
        transcript: String,
    ): String

    @JvmStatic
    private external fun nativeCancelDownload(jobId: String): Boolean

    @JvmStatic
    private external fun nativeHardwareInfo(): String

    @JvmStatic
    private external fun nativeTtsStatus(modelsDir: String, voicesDir: String): String

    @JvmStatic
    private external fun nativeConfigureCustomTts(
        handle: Long,
        enabled: Boolean,
        modelsDir: String,
        voicesDir: String,
    )

    @JvmStatic
    private external fun nativeSetPcmSink(handle: Long, sink: PcmSink?)

    @JvmStatic
    private external fun nativeTtsLastError(handle: Long): String

    @JvmStatic
    private external fun nativeTtsProgress(handle: Long): String

    @JvmStatic
    private external fun nativeRegisterVoice(
        voicesDir: String,
        name: String,
        wavPath: String,
        transcript: String,
    ): String

    @JvmStatic
    private external fun nativeDeleteVoice(voicesDir: String, name: String)

    @JvmStatic
    private external fun nativeGreekTutorReply(contextJson: String, question: String): String

    @JvmStatic
    private external fun nativeVoiceShareStartSend(voicesDir: String, voiceName: String): String

    @JvmStatic
    private external fun nativeVoiceShareStartReceive(voicesDir: String): String

    @JvmStatic
    private external fun nativeVoiceShareStatus(voicesDir: String): String

    @JvmStatic
    private external fun nativeVoiceShareStop()

    @JvmStatic
    private external fun nativeVoiceShareExecuteLink(
        voicesDir: String,
        link: String,
        sendVoiceName: String,
    ): String

    @JvmStatic
    private external fun nativeConcordanceJson(contentDir: String, strongs: String): String

    @JvmStatic
    private external fun nativeCompareVerseJson(
        contentDir: String,
        work: String,
        chapter: Int,
        verse: Int,
    ): String

    @JvmStatic
    private external fun nativeDownloadUpdate(dir: String): String

    @JvmStatic
    private external fun nativeDownloadUpdateWithProgress(
        dir: String,
        expectedTag: String,
        listener: UpdateProgress,
    ): String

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

    @JvmStatic
    private external fun nativeSetRemoteServer(enabled: Boolean, url: String)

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

        /** Attaches the PCM playback sink for in-process Qwen3 TTS (`null` detaches it). */
        fun setPcmSink(sink: PcmSink?) {
            nativeSetPcmSink(live(), sink)
        }

        /** Switches narration between Android system TTS and in-process Qwen3 TTS. */
        fun configureCustomTts(enabled: Boolean, modelsDir: String, voicesDir: String) {
            nativeConfigureCustomTts(live(), enabled, modelsDir, voicesDir)
        }

        /** Last custom TTS error message, or empty string if none. */
        fun ttsLastError(): String = nativeTtsLastError(live())

        /** Live custom TTS generation progress telemetry as JSON. */
        fun ttsProgressJson(): String = nativeTtsProgress(live())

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
