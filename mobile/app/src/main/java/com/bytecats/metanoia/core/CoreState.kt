package com.bytecats.metanoia.core

import org.json.JSONArray
import org.json.JSONObject

// Mirrors rust/app/metanoia-state/src/{model,settings,action}.rs. Field names are
// the serde names in snake_case; Kotlin uses camelCase. Keep the two in sync: a
// new Rust field must be added here, or it is silently dropped on parse.

/** Default composite witness IDs and canon matching `APP.v2-corpus`. */
object Witnesses {
    const val GREEK_BIBLE = "greek-bible"
    const val ENGLISH_BIBLE = "english-bible"
    const val DEFAULT_CANON = "orthodox"
}

/**
 * A position in the Bible. `chapter` and `verse` use the canonical (LXX) numbering.
 * `version` holds a witness id (`eng-web`, `grc-rp2018`) or a composite such as
 * `greek-bible` (wire name kept as `version` for compatibility with Rust state).
 */
data class Passage(
    val version: String,
    val book: String,
    val chapter: Int,
    val verse: Int?,
)

data class Verse(val number: Int, val text: String)

data class SearchHit(val passage: Passage, val text: String)

/** Serde `Job<T>`: `"idle"`, `"loading"`, `{"ready": T}` or `{"failed": msg}`. */
sealed interface Job<out T> {
    data object Idle : Job<Nothing>
    data object Loading : Job<Nothing>
    data class Ready<out T>(val value: T) : Job<T>
    data class Failed(val message: String) : Job<Nothing>
}

enum class Tab(val wire: String) {
    READER("reader"), SEARCH("search"), STUDY("study"), NOTES("notes"),
    LIBRARY("library"), VOICE("voice"), STATS("stats"), SETTINGS("settings");

    companion object {
        fun fromWire(value: String): Tab = entries.first { it.wire == value }
    }
}

enum class Panel(val wire: String) {
    INTERLINEAR("interlinear"), LEXICON("lexicon"), NOTES("notes"), CROSS_REFS("cross_refs");
}

enum class TtsStatus(val wire: String) {
    IDLE("idle"), SYNTHESIZING("synthesizing"), PLAYING("playing"), PAUSED("paused");

    companion object {
        fun fromWire(value: String): TtsStatus = entries.first { it.wire == value }
    }
}

enum class GlassQuality(val wire: String) {
    OFF("off"), STATIC("static"), FLUID("fluid");

    companion object {
        fun fromWire(value: String): GlassQuality = entries.first { it.wire == value }
    }
}

data class Panels(
    val interlinear: Boolean = false,
    val lexicon: Boolean = false,
    val notes: Boolean = false,
    val crossRefs: Boolean = false,
)

data class Tts(
    val status: TtsStatus = TtsStatus.IDLE,
    val voice: String = Settings().selectedVoice,
    val currentVerse: Int? = null,
)

data class NoteSummary(
    val id: Long,
    val book: String,
    val chapter: Int,
    val verse: Int,
    val content: String,
    val createdAt: String,
)

data class ChapterAnnotations(
    /** Verse number to highlight colour (`#RRGGBB`). */
    val highlights: Map<Int, String> = emptyMap(),
    val notes: Map<Int, List<NoteSummary>> = emptyMap(),
    /** Verse number to bookmark id. */
    val bookmarks: Map<Int, Long> = emptyMap(),
)

data class StudyWord(
    val originalText: String,
    val strongs: String,
    val translation: String,
    val lemma: String = "",
    val morph: String = "",
)

data class CrossRef(val toBook: String, val toChapter: Int, val toVerse: Int)

data class LexiconView(
    val strongs: String,
    val language: String,
    val lemma: String,
    val transliteration: String,
    val definition: String,
    val usage: String,
    val license: String = "",
    val attribution: String = "",
)

data class StudyData(
    val verse: Int,
    val words: List<StudyWord>,
    val crossRefs: List<CrossRef>,
    val selectedWord: Int?,
    val lexicon: LexiconView?,
)

data class BookmarkEntry(
    val id: Long,
    val book: String,
    val chapter: Int,
    val verse: Int,
    val note: String?,
    val createdAt: String,
)

data class HighlightEntry(val book: String, val chapter: Int, val verse: Int, val color: String)

data class LibraryData(val bookmarks: List<BookmarkEntry>, val highlights: List<HighlightEntry>)

data class BookCount(val book: String, val count: Long)

data class ChapterCount(val book: String, val chapter: Int, val count: Long)

data class StatsSummary(
    val totalReads: Long = 0,
    val chaptersRead: Long = 0,
    val booksRead: Long = 0,
    val currentStreakDays: Long = 0,
    val longestStreakDays: Long = 0,
    val readsLast7Days: Long = 0,
    val readsLast30Days: Long = 0,
    val mostReadBooks: List<BookCount> = emptyList(),
    val hotChapters: List<ChapterCount> = emptyList(),
    /** Epoch milliseconds of the first recorded read. */
    val firstReadMs: Long? = null,
)

data class UpdateNotice(val tag: String, val url: String)

data class ReadingClock(val startedMs: Long? = null, val recorded: Boolean = false)

data class ScrollAnchor(
    val book: String,
    val chapter: Int,
    val verse: Int?,
)

data class ChapterBlock(
    val passage: Passage,
    val verses: Job<List<Verse>> = Job.Idle,
    val parallel: Job<List<Verse>> = Job.Idle,
)

data class PrefetchedWindow(
    val passage: Passage,
    val parallel: Boolean,
)

data class ReaderWindow(
    val before: List<ChapterBlock> = emptyList(),
    val after: List<ChapterBlock> = emptyList(),
    val anchor: ScrollAnchor? = null,
    val anchorSeq: Long = 0,
    val prefetched: PrefetchedWindow? = null,
)

/** Mirrors `Settings` in settings.rs. Defaults are the Rust defaults. */
data class Settings(
    val useNativeTts: Boolean = true,
    val selectedVoice: String = "qwen_tts_2b",
    val speechSpeed: Float = 1.0f,
    val speechPitch: Float = 1.0f,
    val speechTemperature: Float = 0.5f,
    val customModelDir: String = "",
    val gatewayIp: String = "192.168.122.2",
    val gatewayPort: String = "8000",
    val useGatewayBible: Boolean = true,
    val tpuEnabled: Boolean = true,
    val speakDefinitionsOnTap: Boolean = false,
    val themeMode: String = "system",
    val englishFontSize: Int = 20,
    val ancientFontSize: Int = 22,
    val hapticFeedbackEnabled: Boolean = true,
    val showEthiopianCanon: Boolean = true,
    val showApocrypha: Boolean = true,
    val otTextTradition: String = "septuagint",
    val scraperUserAgent: String = "Mozilla/5.0 (Linux; Android 15; Pixel 9 Pro)",
    val nightlyUpdatesEnabled: Boolean = false,
    val lastUpdateCheckMillis: Long = 0,
    val dismissedUpdateSha: String = "",
    val accentColor: String = "#22d3ee",
    val uiScale: Float = 1.0f,
    val reduceMotion: Boolean = false,
    val glassQuality: GlassQuality = GlassQuality.FLUID,
    val canon: String = Witnesses.DEFAULT_CANON,
    val primaryWitness: String = Witnesses.GREEK_BIBLE,
    val parallel: Boolean = false,
    val parallelWitness: String = Witnesses.ENGLISH_BIBLE,
    val showVerseNumbers: Boolean = true,
)

/** The whole `State`. The defaults equal `State::default()` in Rust. */
data class CoreState(
    val passage: Passage = Passage(Witnesses.GREEK_BIBLE, "Genesis", 1, null),
    val chapter: Job<List<Verse>> = Job.Idle,
    val parallel: Job<List<Verse>> = Job.Idle,
    val reader: ReaderWindow = ReaderWindow(),
    val selection: Set<Int> = emptySet(),
    val searchQuery: String = "",
    val search: Job<List<SearchHit>> = Job.Idle,
    val panels: Panels = Panels(),
    val tts: Tts = Tts(),
    val settings: Settings = Settings(),
    val activeTab: Tab = Tab.READER,
    val inspectorOpen: Boolean = false,
    val searchOpen: Boolean = false,
    val annotations: ChapterAnnotations = ChapterAnnotations(),
    val study: Job<StudyData> = Job.Idle,
    val notesList: Job<List<NoteSummary>> = Job.Idle,
    val library: Job<LibraryData> = Job.Idle,
    val stats: Job<StatsSummary> = Job.Idle,
    val reading: ReadingClock = ReadingClock(),
    val userError: String? = null,
    /** A newer release found by the Rust update check (`check_for_update`), not yet dismissed. */
    val updateNotice: UpdateNotice? = null,
) {
    companion object {
        /** Parses a snapshot from `CoreHandle.snapshotJson()`. Throws on malformed JSON. */
        fun fromJson(json: String): CoreState = parseState(JSONObject(json))
    }
}

// ---- parsing -------------------------------------------------------------

private fun parseState(o: JSONObject): CoreState = CoreState(
    passage = parsePassage(o.getJSONObject("passage")),
    chapter = parseJob(o.get("chapter")) { arr -> (arr as JSONArray).mapObjects(::parseVerse) },
    parallel = if (o.has("parallel")) {
        parseJob(o.get("parallel")) { arr -> (arr as JSONArray).mapObjects(::parseVerse) }
    } else {
        Job.Idle
    },
    reader = o.optJSONObject("reader")?.let(::parseReaderWindow) ?: ReaderWindow(),
    selection = o.getJSONArray("selection").let { arr -> List(arr.length()) { arr.getInt(it) }.toSet() },
    searchQuery = o.getString("search_query"),
    search = parseJob(o.get("search")) { arr -> (arr as JSONArray).mapObjects(::parseSearchHit) },
    panels = o.getJSONObject("panels").let {
        Panels(
            interlinear = it.getBoolean("interlinear"),
            lexicon = it.getBoolean("lexicon"),
            notes = it.getBoolean("notes"),
            crossRefs = it.getBoolean("cross_refs"),
        )
    },
    tts = o.getJSONObject("tts").let {
        Tts(
            status = TtsStatus.fromWire(it.getString("status")),
            voice = it.getString("voice"),
            currentVerse = it.optIntOrNull("current_verse"),
        )
    },
    settings = parseSettings(o.getJSONObject("settings")),
    activeTab = Tab.fromWire(o.getString("active_tab")),
    inspectorOpen = o.getBoolean("inspector_open"),
    searchOpen = o.getBoolean("search_open"),
    annotations = parseAnnotations(o.getJSONObject("annotations")),
    study = parseJob(o.get("study")) { parseStudy(it as JSONObject) },
    notesList = parseJob(o.get("notes_list")) { arr -> (arr as JSONArray).mapObjects(::parseNote) },
    library = parseJob(o.get("library")) { parseLibrary(it as JSONObject) },
    stats = parseJob(o.get("stats")) { parseStats(it as JSONObject) },
    reading = o.getJSONObject("reading").let {
        ReadingClock(startedMs = it.optLongOrNull("started_ms"), recorded = it.getBoolean("recorded"))
    },
    userError = o.optStringOrNull("user_error"),
    updateNotice = o.optJSONObject("update_notice")?.let { UpdateNotice(it.getString("tag"), it.getString("url")) },
)

private fun parseReaderWindow(o: JSONObject): ReaderWindow = ReaderWindow(
    before = o.getJSONArray("before").mapObjects(::parseChapterBlock),
    after = o.getJSONArray("after").mapObjects(::parseChapterBlock),
    anchor = o.optJSONObject("anchor")?.let(::parseScrollAnchor),
    anchorSeq = o.optLong("anchor_seq", 0L),
    prefetched = o.optJSONArray("prefetched")?.let { arr ->
        PrefetchedWindow(
            passage = parsePassage(arr.getJSONObject(0)),
            parallel = arr.getBoolean(1),
        )
    },
)

private fun parseScrollAnchor(o: JSONObject) = ScrollAnchor(
    book = o.getString("book"),
    chapter = o.getInt("chapter"),
    verse = o.optIntOrNull("verse"),
)

private fun parseChapterBlock(o: JSONObject) = ChapterBlock(
    passage = parsePassage(o.getJSONObject("passage")),
    verses = parseJob(o.get("verses")) { arr -> (arr as JSONArray).mapObjects(::parseVerse) },
    parallel = parseJob(o.get("parallel")) { arr -> (arr as JSONArray).mapObjects(::parseVerse) },
)

/**
 * Parses a serde `Job<T>`. [ready] receives the value under `"ready"`, typed as the
 * JSON value (a JSONArray or JSONObject).
 */
private fun <T> parseJob(v: Any?, ready: (Any) -> T): Job<T> = when (v) {
    "idle" -> Job.Idle
    "loading" -> Job.Loading
    is JSONObject -> if (v.has("ready")) {
        Job.Ready(ready(v.get("ready")))
    } else {
        Job.Failed(v.getString("failed"))
    }
    else -> throw IllegalArgumentException("unexpected Job JSON: $v")
}

private fun parsePassage(o: JSONObject) = Passage(
    version = o.getString("version"),
    book = o.getString("book"),
    chapter = o.getInt("chapter"),
    verse = o.optIntOrNull("verse"),
)

private fun parseVerse(o: JSONObject) = Verse(number = o.getInt("number"), text = o.getString("text"))

private fun parseSearchHit(o: JSONObject) = SearchHit(
    passage = parsePassage(o.getJSONObject("passage")),
    text = o.getString("text"),
)

private fun parseNote(o: JSONObject) = NoteSummary(
    id = o.getLong("id"),
    book = o.getString("book"),
    chapter = o.getInt("chapter"),
    verse = o.getInt("verse"),
    content = o.getString("content"),
    createdAt = o.getString("created_at"),
)

private fun parseAnnotations(o: JSONObject): ChapterAnnotations {
    val highlights = o.getJSONObject("highlights").let { m ->
        m.keys().asSequence().associate { it.toInt() to m.getString(it) }
    }
    val notes = o.getJSONObject("notes").let { m ->
        m.keys().asSequence().associate { key ->
            key.toInt() to m.getJSONArray(key).mapObjects(::parseNote)
        }
    }
    val bookmarks = o.getJSONObject("bookmarks").let { m ->
        m.keys().asSequence().associate { it.toInt() to m.getLong(it) }
    }
    return ChapterAnnotations(highlights, notes, bookmarks)
}

private fun parseStudy(o: JSONObject) = StudyData(
    verse = o.getInt("verse"),
    words = o.getJSONArray("words").mapObjects {
        StudyWord(
            originalText = it.getString("original_text"),
            strongs = it.getString("strongs"),
            translation = it.getString("translation"),
            lemma = it.optString("lemma", ""),
            morph = it.optString("morph", ""),
        )
    },
    crossRefs = o.getJSONArray("cross_refs").mapObjects {
        CrossRef(
            toBook = it.getString("to_book"),
            toChapter = it.getInt("to_chapter"),
            toVerse = it.getInt("to_verse"),
        )
    },
    selectedWord = o.optIntOrNull("selected_word"),
    lexicon = o.optJSONObject("lexicon")?.let(::parseLexicon),
)

private fun parseLexicon(o: JSONObject) = LexiconView(
    strongs = o.getString("strongs"),
    language = o.getString("language"),
    lemma = o.getString("lemma"),
    transliteration = o.getString("transliteration"),
    definition = o.getString("definition"),
    usage = o.getString("usage"),
    license = o.optString("license", ""),
    attribution = o.optString("attribution", ""),
)

private fun parseLibrary(o: JSONObject) = LibraryData(
    bookmarks = o.getJSONArray("bookmarks").mapObjects {
        BookmarkEntry(
            id = it.getLong("id"),
            book = it.getString("book"),
            chapter = it.getInt("chapter"),
            verse = it.getInt("verse"),
            note = it.optStringOrNull("note"),
            createdAt = it.getString("created_at"),
        )
    },
    highlights = o.getJSONArray("highlights").mapObjects {
        HighlightEntry(
            book = it.getString("book"),
            chapter = it.getInt("chapter"),
            verse = it.getInt("verse"),
            color = it.getString("color"),
        )
    },
)

private fun parseStats(o: JSONObject) = StatsSummary(
    totalReads = o.getLong("total_reads"),
    chaptersRead = o.getLong("chapters_read"),
    booksRead = o.getLong("books_read"),
    currentStreakDays = o.getLong("current_streak_days"),
    longestStreakDays = o.getLong("longest_streak_days"),
    readsLast7Days = o.getLong("reads_last_7_days"),
    readsLast30Days = o.getLong("reads_last_30_days"),
    mostReadBooks = o.getJSONArray("most_read_books").mapObjects {
        BookCount(book = it.getString("book"), count = it.getLong("count"))
    },
    hotChapters = o.getJSONArray("hot_chapters").mapObjects {
        ChapterCount(book = it.getString("book"), chapter = it.getInt("chapter"), count = it.getLong("count"))
    },
    firstReadMs = o.optLongOrNull("first_read_ms"),
)

/** Every key falls back to the Kotlin default, which equals the Rust default. */
private fun parseSettings(o: JSONObject): Settings {
    val d = Settings()
    return Settings(
        useNativeTts = o.optBoolean("use_native_tts", d.useNativeTts),
        selectedVoice = o.optString("selected_voice", d.selectedVoice),
        speechSpeed = o.optDouble("speech_speed", d.speechSpeed.toDouble()).toFloat(),
        speechPitch = o.optDouble("speech_pitch", d.speechPitch.toDouble()).toFloat(),
        speechTemperature = o.optDouble("speech_temperature", d.speechTemperature.toDouble()).toFloat(),
        customModelDir = o.optString("custom_model_dir", d.customModelDir),
        gatewayIp = o.optString("gateway_ip", d.gatewayIp),
        gatewayPort = o.optString("gateway_port", d.gatewayPort),
        useGatewayBible = o.optBoolean("use_gateway_bible", d.useGatewayBible),
        tpuEnabled = o.optBoolean("tpu_enabled", d.tpuEnabled),
        speakDefinitionsOnTap = o.optBoolean("speak_definitions_on_tap", d.speakDefinitionsOnTap),
        themeMode = o.optString("theme_mode", d.themeMode),
        englishFontSize = o.optInt("english_font_size", d.englishFontSize),
        ancientFontSize = o.optInt("ancient_font_size", d.ancientFontSize),
        hapticFeedbackEnabled = o.optBoolean("haptic_feedback_enabled", d.hapticFeedbackEnabled),
        showEthiopianCanon = o.optBoolean("show_ethiopian_canon", d.showEthiopianCanon),
        showApocrypha = o.optBoolean("show_apocrypha", d.showApocrypha),
        otTextTradition = o.optString("ot_text_tradition", d.otTextTradition),
        scraperUserAgent = o.optString("scraper_user_agent", d.scraperUserAgent),
        nightlyUpdatesEnabled = o.optBoolean("nightly_updates_enabled", d.nightlyUpdatesEnabled),
        lastUpdateCheckMillis = o.optLong("last_update_check_millis", d.lastUpdateCheckMillis),
        dismissedUpdateSha = o.optString("dismissed_update_sha", d.dismissedUpdateSha),
        accentColor = o.optString("accent_color", d.accentColor),
        uiScale = o.optDouble("ui_scale", d.uiScale.toDouble()).toFloat(),
        reduceMotion = o.optBoolean("reduce_motion", d.reduceMotion),
        glassQuality = GlassQuality.fromWire(o.optString("glass_quality", d.glassQuality.wire)),
        canon = o.optString("canon", d.canon),
        primaryWitness = o.optString("primary_witness", d.primaryWitness),
        parallel = o.optBoolean("parallel", d.parallel),
        parallelWitness = o.optString("parallel_witness", d.parallelWitness),
        showVerseNumbers = o.optBoolean("show_verse_numbers", d.showVerseNumbers),
    )
}

private inline fun <T> JSONArray.mapObjects(f: (JSONObject) -> T): List<T> =
    List(length()) { f(getJSONObject(it)) }

private fun JSONObject.optIntOrNull(key: String): Int? = if (isNull(key)) null else getInt(key)

private fun JSONObject.optLongOrNull(key: String): Long? = if (isNull(key)) null else getLong(key)

private fun JSONObject.optStringOrNull(key: String): String? = if (isNull(key)) null else getString(key)

// ---- actions -------------------------------------------------------------

/**
 * Builders for the JSON `Action` wire form (`{"type": "snake_case", ...}`). Output
 * is exact and keeps serde's field order, so the strings are stable in tests.
 * Results from workers (`chapter_loaded` and so on) are produced by Rust and never built here.
 */
object CoreAction {
    fun navigate(passage: Passage): String = obj("navigate", "passage" to passage)

    fun nextChapter(): String = obj("next_chapter")

    fun prevChapter(): String = obj("prev_chapter")

    fun extendWindow(forward: Boolean): String = obj("extend_window", "forward" to forward)

    fun focusChapter(passage: Passage): String = obj("focus_chapter", "passage" to passage)

    fun prefetchNeighbours(): String = obj("prefetch_neighbours")

    fun selectVerse(number: Int): String = obj("select_verse", "number" to number)

    fun moveVerse(delta: Int): String = obj("move_verse", "delta" to delta)

    fun clearSelection(): String = obj("clear_selection")

    fun setSearchQuery(query: String): String = obj("set_search_query", "query" to query)

    fun submitSearch(): String = obj("submit_search")

    fun ttsPlay(): String = obj("tts_play")

    fun ttsPause(): String = obj("tts_pause")

    fun ttsStop(): String = obj("tts_stop")

    /** Narration starts at [verse] of the loaded chapter and continues forward. */
    fun ttsPlayFrom(verse: Int): String = obj("tts_play_from", "verse" to verse)

    /** Synthesizes and plays ONLY verse [number] of the loaded chapter. */
    fun ttsSpeakVerse(number: Int): String = obj("tts_speak_verse", "number" to number)

    /** Plays a short sample sentence with the currently selected voice. */
    fun ttsTestVoice(): String = obj("tts_test_voice")

    /** Synthesizes arbitrary [text] with the currently selected voice (Voice Clone Studio). */
    fun ttsSpeakText(text: String): String = obj("tts_speak_text", "text" to text)

    fun ttsVerseStarted(number: Int): String = obj("tts_verse_started", "number" to number)

    fun ttsFinished(): String = obj("tts_finished")

    /**
     * Partial settings update. Only the given keys change. Keys are the snake_case
     * names of [Settings] in Rust (e.g. `"ui_scale" to 1.25f`). Values are Strings,
     * numbers, Booleans or null.
     */
    fun updateSettings(vararg fields: Pair<String, Any?>): String =
        obj("update_settings", "patch" to Raw(fields.toList().toJsonObject()))

    fun togglePanel(panel: Panel): String = obj("toggle_panel", "panel" to panel.wire)

    fun switchTab(tab: Tab): String = obj("switch_tab", "tab" to tab.wire)

    fun toggleInspector(): String = obj("toggle_inspector")

    /** Sets the highlight colour of every selected verse. `null` removes it. */
    fun highlightVerse(color: String?): String = obj("highlight_verse", "color" to color)

    fun saveNote(text: String): String = obj("save_note", "text" to text)

    fun deleteNote(id: Long): String = obj("delete_note", "id" to id)

    fun toggleBookmark(): String = obj("toggle_bookmark")

    fun copyVerse(): String = obj("copy_verse")

    fun selectWord(index: Int): String = obj("select_word", "index" to index)

    fun loadNotes(): String = obj("load_notes")

    fun openNote(id: Long): String = obj("open_note", "id" to id)

    fun loadLibrary(): String = obj("load_library")

    fun openVerse(passage: Passage, verse: Int): String =
        obj("open_verse", "passage" to passage, "verse" to verse)

    /** Opens a `metanoia://bible/...` or `https://metanoia.bytecats.codes/bible/...` link (parsed in Rust). */
    fun openLink(uri: String): String = obj("open_link", "uri" to uri)

    fun openSearch(): String = obj("open_search")

    fun closeSearch(): String = obj("close_search")

    fun clearSearch(): String = obj("clear_search")

    fun openSearchHit(index: Int): String = obj("open_search_hit", "index" to index)

    fun loadStats(): String = obj("load_stats")

    fun tick(nowMs: Long): String = obj("tick", "now_ms" to nowMs)

    /** Asks Rust to check GitHub for a release newer than [current] (at most once a day). */
    fun checkForUpdate(nowMs: Long, current: String): String =
        obj("check_for_update", "now_ms" to nowMs, "current" to current)

    fun dismissUpdate(): String = obj("dismiss_update")
}

/** A value already encoded as JSON, embedded as is. */
private class Raw(val json: String)

private fun obj(type: String, vararg fields: Pair<String, Any?>): String =
    (listOf<Pair<String, Any?>>("type" to type) + fields).toJsonObject()

private fun List<Pair<String, Any?>>.toJsonObject(): String =
    joinToString(separator = ",", prefix = "{", postfix = "}") { (k, v) ->
        "${jsonString(k)}:${jsonValue(v)}"
    }

private fun jsonValue(v: Any?): String = when (v) {
    null -> "null"
    is String -> jsonString(v)
    is Boolean -> v.toString()
    is Int, is Long -> v.toString()
    is Float -> finiteNumber(v.toDouble(), v.toString())
    is Double -> finiteNumber(v, v.toString())
    is Passage -> passageJson(v)
    is Raw -> v.json
    is List<*> -> v.joinToString(separator = ",", prefix = "[", postfix = "]") { jsonValue(it) }
    is Map<*, *> -> v.entries.joinToString(separator = ",", prefix = "{", postfix = "}") { (k, value) ->
        "${jsonString(k.toString())}:${jsonValue(value)}"
    }
    else -> throw IllegalArgumentException("not representable as JSON: ${v::class.java.name}")
}

private fun finiteNumber(d: Double, text: String): String {
    require(d.isFinite()) { "JSON cannot carry $text" }
    return text
}

private fun passageJson(p: Passage): String =
    "{\"version\":${jsonString(p.version)},\"book\":${jsonString(p.book)}," +
        "\"chapter\":${p.chapter},\"verse\":${p.verse ?: "null"}}"

/** JSON string literal with escapes for quote, backslash and control characters. */
internal fun jsonString(s: String): String {
    val sb = StringBuilder(s.length + 2)
    sb.append('"')
    for (c in s) {
        when {
            c == '"' -> sb.append("\\\"")
            c == '\\' -> sb.append("\\\\")
            c == '\n' -> sb.append("\\n")
            c == '\r' -> sb.append("\\r")
            c == '\t' -> sb.append("\\t")
            c.code < 0x20 -> sb.append(String.format("\\u%04x", c.code))
            else -> sb.append(c)
        }
    }
    sb.append('"')
    return sb.toString()
}
