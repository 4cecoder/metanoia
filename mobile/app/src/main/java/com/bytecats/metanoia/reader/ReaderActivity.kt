package com.bytecats.metanoia.reader

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.lifecycleScope
import com.bytecats.metanoia.core.CoreAction
import com.bytecats.metanoia.core.CoreState
import com.bytecats.metanoia.core.CoreViewModel
import com.bytecats.metanoia.core.Job
import com.bytecats.metanoia.core.NativeCore
import com.bytecats.metanoia.core.Passage
import com.bytecats.metanoia.core.Verse
import com.bytecats.metanoia.core.Witnesses
import com.bytecats.metanoia.ui.theme.MetanoiaTheme
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * Reader over the pure-Rust core. Content shards ship inside the APK (see
 * [ContentInstaller]); chapters, search and navigation are Rust state rendered
 * from [CoreViewModel.state].
 */
class ReaderActivity : ComponentActivity() {
    private var vm by mutableStateOf<CoreViewModel?>(null)
    private var books by mutableStateOf<List<BookEntry>>(emptyList())
    private var failure by mutableStateOf<String?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            MetanoiaTheme {
                Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
                    val core = vm
                    when {
                        failure != null -> Centered { Text("Could not start: $failure") }
                        core == null -> Centered { CircularProgressIndicator() }
                        else -> ReaderScreen(core, books)
                    }
                }
            }
        }
        lifecycleScope.launch {
            try {
                val handle = withContext(Dispatchers.IO) {
                    val dir = ContentInstaller.ensureInstalled(applicationContext)
                    books = BookCatalog.parse(NativeCore.booksJson(dir.absolutePath, Witnesses.DEFAULT_CANON))
                    NativeCore.open(
                        contentDir = dir.absolutePath,
                        userDb = File(filesDir, "user.db").absolutePath,
                        settingsPath = File(filesDir, "settings.json").absolutePath,
                    )
                }
                val core = CoreViewModel(handle)
                core.dispatch(CoreAction.navigate(Passage(Witnesses.GREEK_BIBLE, "Matthew", 1, null)))
                vm = core
            } catch (t: Throwable) {
                failure = t.message ?: t.javaClass.simpleName
            }
        }
    }

    override fun onDestroy() {
        vm?.close()
        super.onDestroy()
    }
}

@Composable
private fun Centered(content: @Composable () -> Unit) =
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { content() }

@Composable
private fun ReaderScreen(core: CoreViewModel, books: List<BookEntry>) {
    val state by core.state.collectAsState()
    var picking by remember { mutableStateOf(false) }
    var searching by remember { mutableStateOf(false) }
    val titles = remember(books) { books.associate { it.id to it.title } }
    Column(Modifier.fillMaxSize().statusBarsPadding()) {
        Header(state, core, titles, onPick = { picking = !picking; searching = false }, onSearch = { searching = !searching; picking = false })
        HorizontalDivider()
        when {
            picking -> BookPicker(core, books) { picking = false }
            searching -> SearchPane(state, core, titles) { searching = false }
            else -> ChapterView(state)
        }
    }
}

@Composable
private fun Header(state: CoreState, core: CoreViewModel, titles: Map<String, String>, onPick: () -> Unit, onSearch: () -> Unit) {
    val p = state.passage
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        TextButton(onClick = { core.dispatch(CoreAction.prevChapter()) }) { Text("‹") }
        TextButton(onClick = onPick) {
            Text("${titles[p.book] ?: p.book} ${p.chapter}", fontWeight = FontWeight.SemiBold)
        }
        TextButton(onClick = onSearch) { Text("Search") }
        TextButton(onClick = { core.dispatch(CoreAction.nextChapter()) }) { Text("›") }
    }
}

@Composable
private fun ChapterView(state: CoreState) {
    when (val job = state.chapter) {
        is Job.Ready ->
            if (job.value.isEmpty()) {
                // The witness lacks this book: the core settles it as empty, not as an error.
                Centered { Text("Not in ${witnessLabel(state.passage.version)}", color = MaterialTheme.colorScheme.onSurfaceVariant) }
            } else {
                VerseList(job.value, state.settings.ancientFontSize)
            }
        is Job.Failed -> Centered { Text("Could not load chapter: ${job.message}") }
        else -> Centered { CircularProgressIndicator() }
    }
}

@Composable
private fun VerseList(verses: List<Verse>, fontSize: Int) {
    LazyColumn(Modifier.fillMaxSize().padding(horizontal = 16.dp)) {
        items(verses, key = { it.number }) { v ->
            Text(
                "${v.number}  ${v.text}",
                fontSize = fontSize.sp,
                lineHeight = (fontSize * 1.5f).sp,
                modifier = Modifier.padding(vertical = 6.dp),
            )
        }
    }
}

private fun witnessLabel(id: String): String = when (id) {
    Witnesses.GREEK_BIBLE -> "Greek Bible"
    Witnesses.ENGLISH_BIBLE -> "English Bible"
    else -> id
}

@Composable
private fun BookPicker(core: CoreViewModel, books: List<BookEntry>, done: () -> Unit) {
    var book by remember { mutableStateOf<BookEntry?>(null) }
    val current = book
    LazyColumn(Modifier.fillMaxSize().padding(horizontal = 16.dp)) {
        if (current == null) {
            var lastSection: String? = null
            for (b in books) {
                if (b.section != lastSection) {
                    lastSection = b.section
                    item(key = "section-${b.section}") {
                        Text(
                            b.section,
                            fontWeight = FontWeight.Bold,
                            color = MaterialTheme.colorScheme.primary,
                            modifier = Modifier.padding(top = 16.dp, bottom = 4.dp),
                        )
                    }
                }
                item(key = b.id) {
                    Text(
                        b.title,
                        fontSize = 18.sp,
                        modifier = Modifier.fillMaxWidth().clickable { book = b }.padding(vertical = 12.dp),
                    )
                }
            }
        } else {
            item {
                Text(current.title, fontWeight = FontWeight.Bold, fontSize = 20.sp, modifier = Modifier.padding(vertical = 8.dp))
            }
            items((1..current.chapters).toList(), key = { it }) { ch ->
                Text(
                    "Chapter $ch",
                    fontSize = 18.sp,
                    modifier = Modifier.fillMaxWidth().clickable {
                        core.dispatch(CoreAction.navigate(Passage(Witnesses.GREEK_BIBLE, current.id, ch, null)))
                        done()
                    }.padding(vertical = 12.dp),
                )
            }
        }
    }
}

@Composable
private fun SearchPane(state: CoreState, core: CoreViewModel, titles: Map<String, String>, done: () -> Unit) {
    var query by remember { mutableStateOf(state.searchQuery) }
    Column(Modifier.fillMaxSize().padding(horizontal = 16.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            OutlinedTextField(
                value = query,
                onValueChange = { query = it; core.dispatch(CoreAction.setSearchQuery(it)) },
                modifier = Modifier.weight(1f),
                singleLine = true,
                label = { Text("Search") },
            )
            Button(onClick = { core.dispatch(CoreAction.submitSearch()) }, modifier = Modifier.padding(start = 8.dp)) {
                Text("Go")
            }
        }
        when (val job = state.search) {
            is Job.Ready -> LazyColumn {
                itemsIndexed(job.value) { i, hit ->
                    Column(
                        Modifier.fillMaxWidth().clickable {
                            core.dispatch(CoreAction.openSearchHit(i))
                            done()
                        }.padding(vertical = 8.dp),
                    ) {
                        Text(
                            "${titles[hit.passage.book] ?: hit.passage.book} ${hit.passage.chapter}:${hit.passage.verse ?: ""}",
                            fontWeight = FontWeight.SemiBold,
                        )
                        Text(hit.text)
                    }
                }
            }
            is Job.Loading -> Centered { CircularProgressIndicator() }
            is Job.Failed -> Text("Search failed: ${job.message}")
            else -> {}
        }
    }
}
