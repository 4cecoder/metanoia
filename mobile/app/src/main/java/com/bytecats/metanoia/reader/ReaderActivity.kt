package com.bytecats.metanoia.reader

import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.core.splashscreen.SplashScreen.Companion.installSplashScreen
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.MenuBook
import androidx.compose.material.icons.outlined.CollectionsBookmark
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material.icons.outlined.Tune
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.unit.dp
import androidx.lifecycle.lifecycleScope
import com.bytecats.metanoia.core.CoreAction
import com.bytecats.metanoia.core.CoreState
import com.bytecats.metanoia.core.CoreViewModel
import com.bytecats.metanoia.core.NativeCore
import com.bytecats.metanoia.core.Passage
import com.bytecats.metanoia.core.Witnesses
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * Android app over the pure-Rust core. Content shards ship inside the APK (see
 * [ContentInstaller]). Rust owns the reading state (passage, window, selection,
 * annotations, search, library, settings); Kotlin owns only which page is showing.
 *
 * Navigation map (bottom bar, one tap each):
 *  - Read: continuous chapters; title opens the book → chapter picker; tap a verse for
 *    actions (highlight, bookmark, note, copy, share, study).
 *  - Search: query → hits → tap opens the verse in Read.
 *  - Library: bookmarks / highlights / notes → tap opens the verse in Read.
 *  - Settings: text, witness, parallel, theme, reading stats.
 * Back always returns to Read, then leaves the app.
 */
class ReaderActivity : ComponentActivity() {
    private var vm by mutableStateOf<CoreViewModel?>(null)
    private var books by mutableStateOf<List<BookEntry>>(emptyList())
    private var failure by mutableStateOf<String?>(null)
    private var speaker by mutableStateOf<PlatformSpeaker?>(null)
    private var pcmPlayer by mutableStateOf<PcmAudioPlayer?>(null)
    private var shareStatusBanner by mutableStateOf<String?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        // Switches from the splash theme to Theme.Metanoia (no action bar). Without it the
        // window keeps the splash theme's system title bar above the app.
        installSplashScreen()
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            val core = vm
            val state = core?.state?.collectAsState()?.value
            ReaderTheme(state?.settings?.themeMode ?: "system") {
                Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
                    when {
                        failure != null -> Centered { Text("Could not start: $failure") }
                        core == null || state == null -> Centered { CircularProgressIndicator() }
                        else -> AppShell(core, state, books, speaker, shareStatusBanner) { shareStatusBanner = null }
                    }
                }
            }
        }
        lifecycleScope.launch {
            try {
                val (handle, start) = withContext(Dispatchers.IO) {
                    val dir = ContentInstaller.ensureInstalled(applicationContext)
                    books = BookCatalog.parse(NativeCore.booksJson(dir.absolutePath, Witnesses.DEFAULT_CANON))
                    val h = NativeCore.open(
                        contentDir = dir.absolutePath,
                        userDb = File(filesDir, "user.db").absolutePath,
                        settingsPath = File(filesDir, "settings.json").absolutePath,
                    )
                    h to CoreState.fromJson(h.snapshotJson())
                }
                val core = readingSession(applicationContext, handle, start, books)
                speaker = PlatformSpeaker(applicationContext, { core.dispatch(it) }, { core.state.value.settings }).also { core.attachSpeaker(it) }
                pcmPlayer = PcmAudioPlayer().also { core.attachPcmSink(it) }
                val modelsDir = resolveModelsDir(applicationContext, start.settings.customModelDir)
                val voicesDir = File(filesDir, "voices").apply { mkdirs() }
                core.configureCustomTts(
                    enabled = !start.settings.useNativeTts,
                    modelsDir = modelsDir.absolutePath,
                    voicesDir = voicesDir.absolutePath,
                )
                intent?.dataString?.let { handleIncomingUri(it, core) }
                core.dispatch(CoreAction.checkForUpdate(System.currentTimeMillis(), com.bytecats.metanoia.BuildConfig.VERSION_NAME))
                vm = core
                intent?.let { handleBenchIntent(it, core) }
            } catch (t: Throwable) {
                failure = t.message ?: t.javaClass.simpleName
            }
        }
    }

    override fun onResume() {
        super.onResume()
        vm?.dispatch(
            CoreAction.checkForUpdate(
                System.currentTimeMillis(),
                com.bytecats.metanoia.BuildConfig.VERSION_NAME,
            ),
        )
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        // Still opening: onCreate reads the new intent once the core is up.
        val core = vm ?: return
        intent.dataString?.let { handleIncomingUri(it, core) }
        handleBenchIntent(intent, core)
    }

    private fun handleIncomingUri(uri: String, core: CoreViewModel) {
        if (uri.startsWith("metanoia://voice-pull") || uri.startsWith("metanoia://voice-push")) {
            val voicesDir = File(filesDir, "voices").apply { mkdirs() }
            val sendVoice = core.state.value.settings.selectedVoice
            lifecycleScope.launch {
                val msg = withContext(Dispatchers.IO) {
                    runCatching {
                        val raw = NativeCore.voiceShareExecuteLink(voicesDir.absolutePath, uri, sendVoice)
                        val obj = org.json.JSONObject(raw)
                        val action = obj.optString("action")
                        val name = obj.optString("voiceName", "voice")
                        if (action == "pull") {
                            core.dispatch(CoreAction.updateSettings("use_native_tts" to false, "selected_voice" to name))
                            "Installed '$name' over LAN!"
                        } else {
                            "Sent '$name' to waiting peer over LAN!"
                        }
                    }.getOrElse { err ->
                        "LAN voice share failed: ${err.message ?: err.javaClass.simpleName}"
                    }
                }
                shareStatusBanner = msg
            }
            return
        }
        core.dispatch(CoreAction.openLink(uri))
    }

    /**
     * Developer E2E benchmark trigger via ADB:
     * `adb shell am start -n com.bytecats.metanoia/.reader.ReaderActivity --es bench_voice dawkins --es bench_text "In the beginning..."`
     */
    private fun handleBenchIntent(intent: Intent, core: CoreViewModel) {
        val benchVoice = intent.getStringExtra("bench_voice")?.trim().orEmpty()
        val benchText = intent.getStringExtra("bench_text")?.trim().orEmpty()
        val benchVerse = intent.getIntExtra("bench_verse", -1)
        val benchPlay = intent.getBooleanExtra("bench_play", false)
        if (benchVoice.isEmpty() && benchText.isEmpty() && benchVerse < 0 && !benchPlay) return

        val voicesDir = File(filesDir, "voices").apply { mkdirs() }
        val modelsDir = resolveModelsDir(applicationContext, core.state.value.settings.customModelDir)
        if (intent.getBooleanExtra("bench_clear_cache", false)) {
            File(voicesDir, "tts_cache").deleteRecursively()
        }
        val patch = buildList<Pair<String, Any?>> {
            add("use_native_tts" to false)
            if (benchVoice.isNotEmpty()) add("selected_voice" to benchVoice)
        }
        core.dispatch(CoreAction.updateSettings(*patch.toTypedArray()))
        core.configureCustomTts(
            enabled = true,
            modelsDir = modelsDir.absolutePath,
            voicesDir = voicesDir.absolutePath,
        )
        when {
            benchText.isNotEmpty() -> core.dispatch(CoreAction.ttsSpeakText(benchText))
            benchVerse > 0 -> core.dispatch(CoreAction.ttsSpeakVerse(benchVerse))
            benchPlay -> core.dispatch(CoreAction.ttsPlay())
        }
    }

    override fun onDestroy() {
        vm?.attachSpeaker(null)
        vm?.attachPcmSink(null)
        speaker?.shutdown()
        pcmPlayer?.shutdown()
        vm?.close()
        super.onDestroy()
    }
}

/** Resolves the Qwen3 GGUF models directory (custom override or app-private `files/models`). */
internal fun resolveModelsDir(context: android.content.Context, customDir: String): File {
    val trimmed = customDir.trim()
    return if (trimmed.isNotEmpty()) File(trimmed) else File(context.filesDir, "models").apply { mkdirs() }
}

/** The restored session passage when its book ships, else the first book. */
internal fun startPassage(state: CoreState, books: List<BookEntry>): Passage {
    val p = state.passage
    val version = if (p.version == Witnesses.GREEK_BIBLE || p.version == Witnesses.ENGLISH_BIBLE) {
        p.version
    } else {
        state.settings.primaryWitness
    }
    val book = books.firstOrNull { it.id == p.book }
    return if (book != null) {
        Passage(version, book.id, p.chapter.coerceIn(1, book.chapters), null)
    } else {
        Passage(version, books.firstOrNull()?.id ?: "Genesis", 1, null)
    }
}

enum class Page(val label: String, val icon: ImageVector) {
    READ("Read", Icons.AutoMirrored.Outlined.MenuBook),
    SEARCH("Search", Icons.Outlined.Search),
    LIBRARY("Library", Icons.Outlined.CollectionsBookmark),
    SETTINGS("Settings", Icons.Outlined.Tune),
}

@Composable
internal fun Centered(content: @Composable () -> Unit) =
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { content() }

@Composable
private fun AppShell(
    core: CoreViewModel,
    state: CoreState,
    books: List<BookEntry>,
    speaker: PlatformSpeaker?,
    shareBanner: String?,
    onShareBannerConsumed: () -> Unit,
) {
    var page by rememberSaveable { mutableStateOf(Page.READ) }
    val snackbar = remember { SnackbarHostState() }
    val titles = remember(books) { books.associate { it.id to it.title } }
    val appCtx = androidx.compose.ui.platform.LocalContext.current.applicationContext
    LaunchedEffect(core) { core.errors.collect { snackbar.showSnackbar(it) } }
    LaunchedEffect(state.userError) { state.userError?.let { snackbar.showSnackbar(it) } }
    LaunchedEffect(shareBanner) {
        if (shareBanner != null) {
            snackbar.showSnackbar(shareBanner)
            onShareBannerConsumed()
        }
    }
    LaunchedEffect(state.settings.useNativeTts, state.settings.customModelDir) {
        val modelsDir = resolveModelsDir(appCtx, state.settings.customModelDir)
        val voicesDir = File(appCtx.filesDir, "voices").apply { mkdirs() }
        core.configureCustomTts(
            enabled = !state.settings.useNativeTts,
            modelsDir = modelsDir.absolutePath,
            voicesDir = voicesDir.absolutePath,
        )
    }
    BackHandler(enabled = page != Page.READ) { page = Page.READ }

    val openInReader: (String) -> Unit = { action ->
        core.dispatch(action)
        page = Page.READ
    }
    Scaffold(
        snackbarHost = { SnackbarHost(snackbar) },
        topBar = { AutoUpdateBanner(core, state, visible = page != Page.SETTINGS) },
        bottomBar = {
            NavigationBar(containerColor = MaterialTheme.colorScheme.surfaceContainer, tonalElevation = 0.dp) {
                Page.entries.forEach { p ->
                    NavigationBarItem(
                        selected = page == p,
                        onClick = {
                            page = p
                            when (p) {
                                Page.LIBRARY -> core.dispatch(CoreAction.loadLibrary()).also { core.dispatch(CoreAction.loadNotes()) }
                                Page.SETTINGS -> core.dispatch(CoreAction.loadStats())
                                else -> {}
                            }
                        },
                        icon = {
                            if (p == Page.SETTINGS && state.updateNotice != null) {
                                androidx.compose.material3.BadgedBox(badge = { androidx.compose.material3.Badge() }) { Icon(p.icon, contentDescription = null) }
                            } else {
                                Icon(p.icon, contentDescription = null)
                            }
                        },
                        label = { Text(p.label) },
                    )
                }
            }
        },
    ) { padding ->
        AnimatedContent(
            targetState = page,
            transitionSpec = { fadeIn() togetherWith fadeOut() },
            modifier = Modifier.padding(padding),
            label = "page",
        ) { target ->
            when (target) {
                Page.READ -> ReadScreen(core, state, books, titles)
                Page.SEARCH -> SearchScreen(core, state, titles, openInReader)
                Page.LIBRARY -> LibraryScreen(state, titles, openInReader)
                Page.SETTINGS -> SettingsScreen(core, state, titles, speaker)
            }
        }
    }
}

/** Use the same storage and validation on a fresh launch and Activity recreation. */
internal fun readingSession(
    context: android.content.Context,
    handle: NativeCore.CoreHandle,
    start: CoreState,
    books: List<BookEntry>,
): CoreViewModel {
    val prefs = context.getSharedPreferences("reading_sessions", android.content.Context.MODE_PRIVATE)
    val witnesses = setOf(
        Witnesses.GREEK_BIBLE, Witnesses.ENGLISH_BIBLE, start.settings.primaryWitness,
        start.settings.parallelWitness, "eng-web", "eng-lxxe", "grc-rp2018", "grc-swete",
    )
    val tabs = com.bytecats.metanoia.core.ReadingTabs.restore(
        prefs.getString("tabs", null), startPassage(start, books),
    ) { p -> p.version in witnesses && books.any { it.id == p.book && p.chapter <= it.chapters } }
    return CoreViewModel(handle, tabs) { saved ->
        // This runs on the serialized native worker. Finish the disk write before
        // releasing the handle, even when Android is already closing the Activity.
        if (!prefs.edit().putString("tabs", saved).commit()) {
            android.util.Log.e("ReadingSession", "Unable to persist reading tabs")
        }
    }
}
