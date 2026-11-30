package com.bytecats.metanoia.reader

import android.content.Context
import android.os.Bundle
import android.speech.tts.TextToSpeech
import android.speech.tts.UtteranceProgressListener
import com.bytecats.metanoia.core.CoreAction
import com.bytecats.metanoia.core.Speaker
import java.util.Locale
import org.json.JSONObject

/**
 * Narration with Android's built-in speech engine. The Rust core decides what to read
 * and owns play/pause/stop; this only voices the verses it is handed and reports each
 * verse start and the end back as core actions.
 */
class PlatformSpeaker(
    context: Context,
    private val dispatch: (String) -> Unit,
    private val settings: () -> com.bytecats.metanoia.core.Settings,
) : Speaker {
    /** A voice the user can pick: engine name, a friendly label, and its language. */
    data class VoiceChoice(val name: String, val label: String, val greek: Boolean)

    private data class Line(val number: Int, val text: String)

    @Volatile private var ready = false
    private var lines: List<Line> = emptyList()
    @Volatile private var index = 0
    @Volatile private var paused = false
    @Volatile private var generation = 0
    @Volatile private var greek = false

    private val tts: TextToSpeech = TextToSpeech(context.applicationContext) { status ->
        ready = status == TextToSpeech.SUCCESS
        if (ready && lines.isNotEmpty() && !paused) speakFrom(index)
    }

    init {
        tts.setOnUtteranceProgressListener(object : UtteranceProgressListener() {
            override fun onStart(id: String) {
                val (gen, i) = parse(id) ?: return
                if (gen != generation) return
                index = i
                dispatch(CoreAction.ttsVerseStarted(lines[i].number))
            }

            override fun onDone(id: String) {
                val (gen, i) = parse(id) ?: return
                if (gen != generation || paused) return
                if (i == lines.lastIndex) dispatch(CoreAction.ttsFinished())
            }

            @Deprecated("Deprecated in Java")
            override fun onError(id: String) = onDone(id)
        })
    }

    @Synchronized
    override fun speak(json: String) {
        val o = JSONObject(json)
        val a = o.getJSONArray("verses")
        lines = List(a.length()) { Line(a.getJSONObject(it).getInt("number"), a.getJSONObject(it).getString("text")) }
        index = 0
        paused = false
        greek = looksGreekText(lines.take(3).joinToString(" ") { it.text })
        if (ready) speakFrom(0)
    }

    @Synchronized
    override fun stop() {
        generation++
        paused = false
        lines = emptyList()
        tts.stop()
    }

    @Synchronized
    override fun pause() {
        paused = true
        generation++
        tts.stop()
    }

    @Synchronized
    override fun resume() {
        paused = false
        if (ready) speakFrom(index)
    }

    fun shutdown() {
        stop()
        tts.shutdown()
    }

    /** Installed voices for English and Greek, best quality first. Empty until the engine is ready. */
    fun voices(): List<VoiceChoice> {
        if (!ready) return emptyList()
        val all = runCatching { tts.voices.orEmpty() }.getOrDefault(emptySet())
        val wanted = all.filter { (it.locale.language == "en" || it.locale.language == "el") && !it.isNetworkConnectionRequired }
        val counters = HashMap<String, Int>()
        return wanted
            .sortedWith(compareBy<android.speech.tts.Voice>({ it.locale.language != "en" }, { it.locale.displayCountry }, { -it.quality }, { it.name }))
            .map { v ->
                val key = v.locale.toLanguageTag()
                val n = (counters[key] ?: 0) + 1
                counters[key] = n
                val country = v.locale.displayCountry.takeIf { it.isNotBlank() }?.let { " ($it)" } ?: ""
                VoiceChoice(v.name, "${v.locale.displayLanguage}$country · Voice $n", v.locale.language == "el")
            }
    }

    /** Plays a short sample in [voiceName] with the current speed and pitch (not narration). */
    fun preview(voiceName: String, greekSample: Boolean) {
        if (!ready) return
        generation++
        apply(greekSample, voiceName)
        tts.speak(
            if (greekSample) "Ἐν ἀρχῇ ἦν ὁ λόγος." else "In the beginning was the Word.",
            TextToSpeech.QUEUE_FLUSH, Bundle(), "preview",
        )
    }

    /** Language, voice, speed and pitch for the next utterances. */
    private fun apply(greekText: Boolean, voiceName: String? = null) {
        val s = settings()
        tts.setSpeechRate(s.speechSpeed.coerceIn(0.25f, 3f))
        tts.setPitch(s.speechPitch.coerceIn(0.5f, 2f))
        val lang = if (greekText) "el" else "en"
        val chosen = (voiceName ?: s.selectedVoice).let { name ->
            runCatching { tts.voices.orEmpty() }.getOrDefault(emptySet()).firstOrNull { it.name == name && it.locale.language == lang }
        }
        if (chosen != null) tts.voice = chosen
        else tts.language = if (greekText) Locale.forLanguageTag("el-GR") else Locale.US
    }

    @Synchronized
    private fun speakFrom(start: Int) {
        val gen = ++generation
        tts.stop()
        apply(greek)
        for (i in start until lines.size) {
            tts.speak(lines[i].text, TextToSpeech.QUEUE_ADD, Bundle(), "$gen:$i")
        }
    }

    private fun parse(id: String): Pair<Int, Int>? {
        val (g, i) = id.split(':').takeIf { it.size == 2 } ?: return null
        val index = i.toIntOrNull()?.takeIf { it in lines.indices } ?: return null
        return (g.toIntOrNull() ?: return null) to index
    }
}

private fun looksGreekText(s: String): Boolean {
    val greek = s.count { it in 'Ͱ'..'Ͽ' || it in 'ἀ'..'῿' }
    val latin = s.count { it in 'a'..'z' || it in 'A'..'Z' }
    return greek >= latin
}
