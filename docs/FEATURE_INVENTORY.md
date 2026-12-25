# Feature inventory: Metanoia apps vs desktop (egui) parity

> **Historical record.** This is a migration snapshot. Consult the [parity table](../rust/migration/parity.toml) for the tracked state. [Documentation index](index.md)

Generated from `docs/RUST_MIGRATION.md` scope. Every user-facing function of the GTK app (Zig), the Android app (Kotlin) and the iOS app (Swift), plus the docs, consolidated into one row per function. Row ids match `rust/migration/parity.toml` (column "Parity id" when the function maps to an existing feature). Paths are repo-relative with line numbers from the readers.

## Status legend

- `ported-core`: logic already exists in Rust (state reducer, db, core, adapters) but there is no desktop UI yet. Parity status `porting` in the manifest.
- `todo`: no Rust logic and no desktop UI.
- `drop`: not carried to desktop, with reason in the description (gateway-only features are deprecated per `docs/GATEWAY_DEPRECATION_REPORT.md`).

## Counts

| Tab | Functions | ported-core | todo | drop |
| --- | ---: | ---: | ---: | ---: |
| Reader | 16 | 11 | 5 | 0 |
| Search | 8 | 5 | 3 | 0 |
| Study | 8 | 4 | 4 | 0 |
| Notes | 8 | 6 | 2 | 0 |
| Library | 10 | 4 | 5 | 1 |
| Voice | 21 | 7 | 11 | 3 |
| Stats | 10 | 9 | 1 | 0 |
| Settings | 25 | 9 | 13 | 3 |
| Global | 8 | 1 | 6 | 1 |
| **Total** | **114** | **56** | **50** | **8** |

## Reader tab

| ID | Function | Description | GTK (Zig) | Android (Kotlin) | iOS (Swift) | Rust backing | Status | Parity id |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `reader.next_chapter` | Next chapter | Move to the next chapter, crossing into the next book | src/main.zig:583<br>src/ui/components/header.zig:51 | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:218 | ios/Metanoia/Metanoia/Screens/Bible/BibleScreen.swift:146 | `app/metanoia-state` | ported-core | - |
| `reader.prev_chapter` | Previous chapter | Move to the previous chapter, crossing into the previous book | src/main.zig:573<br>src/ui/components/header.zig:47 | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:218 | ios/Metanoia/Metanoia/Screens/Bible/BibleScreen.swift:126 | `app/metanoia-state` | ported-core | - |
| `reader.load_chapter` | Load chapter text | Render the verses of the current chapter in the reading column | src/ui/components/reader.zig:69<br>src/main.zig:387 | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:313 | ios/Metanoia/Metanoia/Screens/Bible/BibleScreen.swift:178 | `data/metanoia-db` | ported-core | reader.chapter |
| `reader.navigate_passage` | Go to passage | Open the passage picker and navigate to a chosen book, chapter and verse | src/ui/navigation_dialog.zig:63<br>src/main.zig:867 | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:246 | ios/Metanoia/Metanoia/Screens/Bible/BookGridView.swift:37 | `app/metanoia-state` | ported-core | - |
| `reader.picker_book` | Pick book | Choose a book in the passage picker (OT, NT, Ethiopian groups) | src/ui/navigation_dialog.zig:169<br>src/ui/navigation_dialog.zig:39 | mobile/app/src/main/java/com/bytecats/metanoia/ui/components/bible/BookGrid.kt:57<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:246 | ios/Metanoia/Metanoia/Screens/Bible/BookGridView.swift:37 | `foundation/metanoia-core` | ported-core | - |
| `reader.picker_chapter` | Pick chapter | Choose a chapter number in the passage picker | src/ui/navigation_dialog.zig:211 | mobile/app/src/main/java/com/bytecats/metanoia/ui/components/bible/ChapterGrid.kt:16<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:313 | ios/Metanoia/Metanoia/Screens/Bible/ChapterGridView.swift:21 | `foundation/metanoia-core` | ported-core | - |
| `reader.picker_verse` | Pick verse | Choose a verse and navigate there, closing the picker | src/ui/navigation_dialog.zig:254<br>src/kit/components/flow_picker.zig:179 | - | - | `foundation/metanoia-core` | ported-core | - |
| `reader.picker_back` | Picker back | Step back from verses to chapters to books in the passage picker | src/ui/navigation_dialog.zig:264<br>src/kit/components/flow_picker.zig:202 | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:138 | ios/Metanoia/Metanoia/Screens/Bible/BibleScreen.swift:169 | - | todo | - |
| `reader.versions` | Switch Bible version | Switch the active translation (version pill) | - | mobile/app/src/main/java/com/bytecats/metanoia/bible/BibleManager.kt | - | `data/metanoia-db` | ported-core | - |
| `reader.verse_select` | Select verse | Tap a verse to toggle it in the selection set | src/ui/components/reader.zig:169 | mobile/app/src/main/java/com/bytecats/metanoia/ui/components/bible/VerseItem.kt:67 | ios/Metanoia/Metanoia/Screens/Bible/VerseItemView.swift:55 | `app/metanoia-state` | ported-core | - |
| `reader.clear_selection` | Clear selection | Clear all selected verses | - | - | - | `app/metanoia-state` | ported-core | - |
| `reader.verse_menu` | Verse actions menu | Verse context menu: highlight, note, copy, interlinear, speak, re-render | src/ui/components/reader.zig:179<br>src/main.zig:611<br>src/main.zig:638 | mobile/app/src/main/java/com/bytecats/metanoia/ui/components/bible/VerseItem.kt:67 | ios/Metanoia/Metanoia/Screens/Bible/VerseItemView.swift:55 | - | todo | - |
| `reader.verse_scroll_sync` | Active verse highlight and split-pane scroll | Highlight the active verse and keep study panes scrolled together | src/main.zig:281<br>src/ui/components/reader.zig:208<br>src/main.zig:1424 | - | - | - | todo | - |
| `reader.parallel_view` | Parallel interlinear pane | Show or hide the right-hand parallel pane | src/ui/components/header.zig:56<br>src/main.zig:717 | - | - | `app/metanoia-state` | ported-core | - |
| `reader.sidebar_toggle` | Sidebar toggle | Show or hide the right inspector sidebar | src/ui/components/header.zig:35<br>src/main.zig:726 | - | - | - | todo | - |
| `reader.restore_last_passage` | Restore last passage | Reopen the last book, chapter and verse on launch | src/main.zig:387<br>src/main.zig:1250 | - | ios/Metanoia/Metanoia/MetanoiaApp.swift | - | todo | - |

## Search tab

| ID | Function | Description | GTK (Zig) | Android (Kotlin) | iOS (Swift) | Rust backing | Status | Parity id |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `search.open` | Open search | Open the search (header button, Cmd+K / F); clears previous query | src/ui/components/search.zig:86<br>src/main.zig:862<br>src/ui/components/header.zig:42 | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:160 | ios/Metanoia/Metanoia/Screens/Bible/BibleScreen.swift:55 | - | todo | - |
| `search.query` | Type query | Enter the search text (search as you type, from 3 characters) | src/ui/components/search.zig:112<br>src/ui/components/search.zig:274<br>src/kit/components/search_window.zig:215 | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:187<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/CorpusExplorerScreen.kt:83 | ios/Metanoia/Metanoia/Screens/Bible/SearchView.swift:54 | `app/metanoia-state` | ported-core | - |
| `search.submit` | Submit search | Submit the query with Enter or the search button | src/ui/components/search.zig:285<br>src/kit/components/search_window.zig:228 | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:187 | ios/Metanoia/Metanoia/Screens/Bible/SearchView.swift:59 | `app/metanoia-state` | ported-core | - |
| `search.keyword` | Keyword verse search | Keyword LIKE search over verses, up to 40 highlighted hits | src/ui/components/search.zig:200 | mobile/app/src/main/java/com/bytecats/metanoia/ui/components/search/UniversalSearchComponents.kt:28<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:199 | ios/Metanoia/Metanoia/Screens/Bible/SearchView.swift:131 | `data/metanoia-db` | ported-core | search |
| `search.reference` | Go-to reference result | Show a Go to row when the query parses as book, chapter and verse | src/ui/components/search.zig:131 | - | ios/Metanoia/Metanoia/Screens/Bible/SearchView.swift:149 | `foundation/metanoia-core` | ported-core | - |
| `search.open_result` | Open result | Open a clicked search result passage and close search | src/ui/components/search.zig:299<br>src/kit/components/search_window.zig:242 | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:199<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/CorpusExplorerScreen.kt:155 | ios/Metanoia/Metanoia/Screens/Bible/SearchView.swift:97 | `app/metanoia-state` | ported-core | - |
| `search.close` | Close search | Close with Escape, close button, or on focus loss | src/ui/components/search.zig:307<br>src/ui/components/search.zig:314<br>src/ui/components/search.zig:326<br>src/kit/components/search_window.zig:250 | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:190 | ios/Metanoia/Metanoia/Screens/Bible/SearchView.swift:34 | - | todo | - |
| `search.corpus_books` | Find books across traditions | Search books by name across Protestant, LXX, Ethiopic and missing tabs | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/CorpusExplorerScreen.kt:83<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/CorpusExplorerScreen.kt:155 | - | - | todo | - |

## Study tab

| ID | Function | Description | GTK (Zig) | Android (Kotlin) | iOS (Swift) | Rust backing | Status | Parity id |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `study.interlinear_toggle` | Interlinear toggle | Expand or collapse the interlinear word breakdown for a verse | src/ui/components/reader.zig:117 | mobile/app/src/main/java/com/bytecats/metanoia/ui/components/bible/VerseItem.kt:105<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:372 | ios/Metanoia/Metanoia/Screens/Bible/VerseItemView.swift:46 | `data/metanoia-db` | ported-core | study.interlinear |
| `study.interlinear_word` | Interlinear word tap | Tap an interlinear word to open its Strong's entry | src/ui/components/reader.zig:145<br>src/main.zig:344 | mobile/app/src/main/java/com/bytecats/metanoia/ui/components/bible/VerseItem.kt:179<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:379 | ios/Metanoia/Metanoia/Screens/Bible/VerseItemView.swift:125 | `data/metanoia-db` | ported-core | - |
| `study.lexicon_sheet` | Lexicon entry | Show the Strong's lexicon entry for a word (sidebar or sheet) | src/ui/components/sidebar.zig:67<br>src/kit/components/sidebar.zig:34 | mobile/app/src/main/java/com/bytecats/metanoia/ui/components/bible/LexiconSheet.kt:25<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:423 | ios/Metanoia/Metanoia/Database/LexiconDAO.swift:11 | `data/metanoia-db` | ported-core | study.lexicon |
| `study.lexicon_favorite` | Save lexicon favorite | Pin a Strong's entry to favorites (Treasure collection) | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/components/bible/LexiconSheet.kt:63<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:425 | ios/Metanoia/Metanoia/Database/FavoritesDAO.swift:11 | `data/metanoia-db` | ported-core | - |
| `study.verse_study_sheet` | Verse study sheet | Long-press a verse to open the study sheet with highlights and notes | src/main.zig:228 | mobile/app/src/main/java/com/bytecats/metanoia/ui/components/bible/StudySheet.kt:32<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:365 | ios/Metanoia/Metanoia/Screens/Bible/VerseItemView.swift:55 | - | todo | - |
| `study.chapter_summary` | LLM chapter summary | Show the LLM chapter summary in the sidebar | src/ui/components/sidebar.zig:55<br>src/main.zig:132 | - | - | - | todo | - |
| `study.llm_analyze` | LLM study of verse | Send the active verse to the local Ollama LLM and show the analysis | src/main.zig:673<br>src/services/llm_engine.zig:36 | - | - | - | todo | - |
| `study.word_study` | LLM word study | Study a clicked word with the LLM and show the result | src/ui/components/reader.zig:159<br>src/ui/components/sidebar.zig:67 | - | - | - | todo | - |

## Notes tab

| ID | Function | Description | GTK (Zig) | Android (Kotlin) | iOS (Swift) | Rust backing | Status | Parity id |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `notes.edit_note` | Edit verse note | Type a free-form note for the selected verse in the sidebar editor | src/ui/components/sidebar.zig:87<br>src/kit/components/sidebar.zig:37 | mobile/app/src/main/java/com/bytecats/metanoia/ui/components/bible/StudySheet.kt:98 | - | - | todo | - |
| `notes.save_note` | Save verse note | Save the note text for a verse | src/main.zig:255<br>src/ui/components/sidebar.zig:37 | mobile/app/src/main/java/com/bytecats/metanoia/ui/components/bible/StudySheet.kt:102<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:412 | ios/Metanoia/Metanoia/Database/NotesDAO.swift:11 | `data/metanoia-db` | ported-core | user.notes |
| `notes.list_notes` | List notes | List saved notes with last-updated time | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/CollectionScreen.kt:38<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/InsightsRepositoryScreen.kt:22 | ios/Metanoia/Metanoia/Screens/Collection/NotesView.swift:62 | `data/metanoia-db` | ported-core | - |
| `notes.delete_note` | Delete note | Delete a note by swipe or action | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/InsightsRepositoryScreen.kt:22 | ios/Metanoia/Metanoia/Screens/Collection/NotesView.swift:52<br>ios/Metanoia/Metanoia/Database/NotesDAO.swift:40 | `data/metanoia-db` | ported-core | - |
| `notes.highlight_color` | Highlight verse color | Apply or clear a highlight color on a verse | src/ui/components/sidebar.zig:103<br>src/ui/components/sidebar.zig:123<br>src/main.zig:204<br>src/kit/components/sidebar.zig:148 | mobile/app/src/main/java/com/bytecats/metanoia/ui/components/bible/StudySheet.kt:66<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:406 | ios/Metanoia/Metanoia/Screens/Bible/BibleScreen.swift:190<br>ios/Metanoia/Metanoia/Database/HighlightsDAO.swift:11 | `data/metanoia-db` | ported-core | user.highlights |
| `notes.bookmark_add` | Bookmarks and favorites store | Persist bookmarks and favorites (data layer; no client UI) | - | - | - | `data/metanoia-db` | ported-core | user.bookmarks |
| `notes.collection_treasure` | Collection treasure list | Browse, open and delete pinned lexicon favorites | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/CollectionScreen.kt:37<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/CollectionScreen.kt:55 | ios/Metanoia/Metanoia/Screens/Collection/FavoritesView.swift:30<br>ios/Metanoia/Metanoia/Screens/Collection/FavoritesView.swift:36 | `data/metanoia-db` | ported-core | - |
| `notes.collection_tabs` | Collection tabs and back | Switch between Treasure and Insights tabs, go back | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/CollectionScreen.kt:29<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/CollectionScreen.kt:38 | ios/Metanoia/Metanoia/Screens/Collection/CollectionScreen.swift:21 | - | todo | - |

## Library tab

| ID | Function | Description | GTK (Zig) | Android (Kotlin) | iOS (Swift) | Rust backing | Status | Parity id |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `library.book_grid` | Book grid | Browse books in Old and New Testament sections with canon filter | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:246<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/components/bible/BookGrid.kt:57 | ios/Metanoia/Metanoia/Screens/Bible/BookGridView.swift:37<br>ios/Metanoia/Metanoia/Models/BibleBook.swift:178<br>ios/Metanoia/Metanoia/Models/BibleBook.swift:191 | `foundation/metanoia-core` | ported-core | - |
| `library.chapter_progress` | Per-book progress | Show chapters read and completion per book | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/components/bible/ChapterGrid.kt:16 | ios/Metanoia/Metanoia/Screens/Bible/ChapterGridView.swift:48<br>ios/Metanoia/Metanoia/Database/VerseDAO.swift:116 | `data/metanoia-db` | ported-core | - |
| `library.book_options` | Book options dialog | Long-press a book for download-whole-book and open-chapters options | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:247<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:446<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:456 | - | - | todo | - |
| `library.refetch_chapter` | Re-fetch chapter text | Re-scrape the current chapter text and interlinear data | src/main.zig:1071 | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:165 | ios/Metanoia/Metanoia/Services/ScraperService.swift:21<br>ios/Metanoia/Metanoia/Services/BibleHubScraper.swift:16 | `adapters/metanoia-scrape` | ported-core | - |
| `library.corpus_explorer` | Corpus explorer | Browse Corpus, LXX, Ethiopic and Missing-from-Protestant tabs and open books | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/CorpusExplorerScreen.kt:68<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/CorpusExplorerScreen.kt:94<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/CorpusExplorerScreen.kt:114<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/CorpusExplorerScreen.kt:123<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/CorpusExplorerScreen.kt:142 | ios/Metanoia/Metanoia/Models/BibleBook.swift:178 | `foundation/metanoia-core` | ported-core | - |
| `library.data_management` | Data command center | Optimize and reindex, wipe tables, factory reset | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/DataManagementScreen.kt:61<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/DataManagementScreen.kt:74<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/DataManagementScreen.kt:80 | ios/Metanoia/Metanoia/Database/VerseDAO.swift:173<br>ios/Metanoia/Metanoia/Database/VerseDAO.swift:182<br>ios/Metanoia/Metanoia/Database/VerseDAO.swift:194 | `data/metanoia-db` | todo | - |
| `library.table_inspector` | Table inspector | Inspect rows of a database table | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/TableInspectorScreen.kt:31<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/DataManagementScreen.kt:68 | - | - | todo | - |
| `library.insights_repository` | Insights repository | Browse the insights repository | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/InsightsRepositoryScreen.kt:22 | - | - | todo | - |
| `library.downloaded_chapters` | Offline cached chapters | List which chapters of a book are cached offline | - | - | ios/Metanoia/Metanoia/Database/VerseDAO.swift:105 | - | todo | - |
| `library.biblegateway_scrape` | BibleGateway text scrape | Fetch chapter text from BibleGateway (gateway; use_gateway_bible deprecated) | - | - | ios/Metanoia/Metanoia/Services/ScraperService.swift:21 | - | drop | - |

## Voice tab

| ID | Function | Description | GTK (Zig) | Android (Kotlin) | iOS (Swift) | Rust backing | Status | Parity id |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `voice.play_chapter` | Play chapter narration | Narrate the current chapter from the first verse | src/main.zig:644<br>src/services/tts_engine.zig:88 | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:164<br>mobile/app/src/main/java/com/bytecats/metanoia/viewmodel/MainViewModel.kt:320 | ios/Metanoia/Metanoia/Screens/Bible/BibleScreen.swift:138<br>ios/Metanoia/Metanoia/Services/TTSService.swift:51 | `app/metanoia-state` | ported-core | - |
| `voice.stop` | Stop narration | Stop narration playback | src/main.zig:644<br>src/services/tts_engine.zig:55 | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:163<br>mobile/app/src/main/java/com/bytecats/metanoia/viewmodel/MainViewModel.kt:342 | ios/Metanoia/Metanoia/Services/TTSService.swift:63 | `app/metanoia-state` | ported-core | - |
| `voice.pause_resume` | Pause and resume narration | Pause playback and resume it | - | - | ios/Metanoia/Metanoia/Services/TTSService.swift:73<br>ios/Metanoia/Metanoia/Services/TTSService.swift:79 | `app/metanoia-state` | ported-core | - |
| `voice.play_from_verse` | Play from verse | Double-click a verse to narrate the chapter from that verse | src/main.zig:594<br>src/ui/components/reader.zig:179 | - | - | `app/metanoia-state` | todo | - |
| `voice.speak_verse` | Speak one verse | Speak a single verse with the speaker icon | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/components/bible/VerseItem.kt:92<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/BibleScreen.kt:370 | ios/Metanoia/Metanoia/Services/TTSService.swift:45 | - | todo | - |
| `voice.rerender_verse` | Re-render verse audio | Re-synthesize the selected verse with the gold mode | src/main.zig:617<br>src/services/tts_engine.zig:330 | - | - | - | todo | - |
| `voice.select_voice` | Choose narrator voice | Pick the narrator voice (header dropdown or voice list) | src/main.zig:735<br>src/ui/components/sidebar.zig:189<br>src/kit/components/sidebar.zig:256 | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/VoiceLabScreen.kt:136 | ios/Metanoia/Metanoia/Screens/Settings/AudioSettingsView.swift:18 | `app/metanoia-state` | ported-core | - |
| `voice.speech_speed` | Speech speed | Set speech rate (slider) | - | - | ios/Metanoia/Metanoia/Screens/Settings/AudioSettingsView.swift:37 | `app/metanoia-state` | ported-core | - |
| `voice.speech_pitch` | Speech pitch | Set speech pitch (slider, iOS only) | - | - | ios/Metanoia/Metanoia/Screens/Settings/AudioSettingsView.swift:54 | - | todo | - |
| `voice.auto_scroll` | Auto-scroll during narration | Scroll to the verse being spoken | - | - | ios/Metanoia/Metanoia/Screens/Settings/AudioSettingsView.swift:66 | - | todo | - |
| `voice.test_voice` | Test voice | Play a sample with the selected voice | - | - | ios/Metanoia/Metanoia/Screens/Settings/AudioSettingsView.swift:89 | - | todo | - |
| `voice.speak_definitions` | Speak definitions on tap | Read lexicon definitions aloud when tapped | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/settings/AudioSettingsPage.kt:87 | ios/Metanoia/Metanoia/Settings/AppSettings.swift:134 | `app/metanoia-state` | ported-core | - |
| `voice.status_highlight` | Narration status and verse highlight | Show narration state and highlight the spoken verse | src/main.zig:83<br>src/main.zig:87<br>src/main.zig:91 | - | - | `app/metanoia-state` | ported-core | - |
| `voice.lab_synthesize` | Voice Lab synthesis | Type text and synthesize it with the selected voice | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/VoiceLabScreen.kt:128<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/VoiceLabScreen.kt:151 | - | `engines/metanoia-tts` | todo | - |
| `voice.lab_clone_profile` | Create cloned voice profile | Create a cloned voice from a reference WAV and transcript | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/VoiceLabScreen.kt:83<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/VoiceLabScreen.kt:175<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/VoiceLabScreen.kt:176<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/VoiceLabScreen.kt:178 | - | `engines/metanoia-tts` | todo | - |
| `voice.model_download` | Download TTS model | Download the TTS model pack with progress | src/main.zig:1071<br>src/main.zig:1054 | - | - | `foundation/metanoia-assets` | todo | - |
| `voice.init_engine` | Initialize native TTS | Load the native TTS engine and list GGUF voice models | - | mobile/app/src/main/java/com/bytecats/metanoia/viewmodel/MainViewModel.kt:116<br>mobile/app/src/main/java/com/bytecats/metanoia/viewmodel/MainViewModel.kt:139 | - | `engines/metanoia-tts` | todo | - |
| `voice.telemetry_log` | Voice and system logs | Show, clear and expand the telemetry and system log | src/ui/components/sidebar.zig:155<br>src/main.zig:178 | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/VoiceLabScreen.kt:78 | - | - | todo | - |
| `voice.lab_upload_sample` | Upload voice sample to server | Upload a WAV sample for a server-side cloned voice (gateway) | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/VoiceLabScreen.kt:141<br>mobile/app/src/main/java/com/bytecats/metanoia/viewmodel/MainViewModel.kt:275 | - | - | drop | - |
| `voice.lab_delete_voice` | Delete server voice | Delete a server-side voice (gateway; deprecated no-op in VM) | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/VoiceLabScreen.kt:140<br>mobile/app/src/main/java/com/bytecats/metanoia/viewmodel/MainViewModel.kt:265 | - | - | drop | - |
| `voice.lab_remote_discovery` | Remote voice server refresh and discovery | Refresh server voices and auto-discover the TTS server (gateway) | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/VoiceLabScreen.kt:77<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/VoiceLabScreen.kt:110<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/VoiceLabScreen.kt:115<br>mobile/app/src/main/java/com/bytecats/metanoia/viewmodel/MainViewModel.kt:241 | - | - | drop | - |

## Stats tab

| ID | Function | Description | GTK (Zig) | Android (Kotlin) | iOS (Swift) | Rust backing | Status | Parity id |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `stats.reading_analytics` | Reading analytics dashboard | Reading analytics screen (streaks, totals, weekly chart) | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/ReadingAnalyticsScreen.kt:123 | ios/Metanoia/Metanoia/Screens/Reading/ReadingAnalyticsView.swift:12 | `foundation/metanoia-core` | ported-core | reading.stats |
| `stats.streaks` | Reading streaks | Current and longest reading streaks | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/ReadingAnalyticsScreen.kt:123 | ios/Metanoia/Metanoia/Screens/Reading/ReadingAnalyticsView.swift:23<br>ios/Metanoia/Metanoia/Screens/Reading/ReadingAnalyticsView.swift:97<br>ios/Metanoia/Metanoia/Screens/Reading/ReadingAnalyticsView.swift:128 | `foundation/metanoia-core` | ported-core | - |
| `stats.totals` | Reading totals | Chapters read and time totals | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/ReadingAnalyticsScreen.kt:123 | ios/Metanoia/Metanoia/Screens/Reading/ReadingAnalyticsView.swift:42 | `data/metanoia-db` | ported-core | - |
| `stats.daily_chart` | Last 7 days chart | Daily chapters-read counts for the last 7 days | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/ReadingAnalyticsScreen.kt:123 | ios/Metanoia/Metanoia/Screens/Reading/ReadingAnalyticsView.swift:61 | `data/metanoia-db` | ported-core | - |
| `stats.hot_chapters` | Most-read chapters | List most-read chapters; open one in the reader | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/ReadingAnalyticsScreen.kt:323 | ios/Metanoia/Metanoia/Database/ReadingAnalyticsDAO.swift:102 | `data/metanoia-db` | ported-core | - |
| `stats.most_read_books` | Most-read books | List most-read books | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/ReadingAnalyticsScreen.kt:123 | ios/Metanoia/Metanoia/Database/ReadingAnalyticsDAO.swift:91 | `data/metanoia-db` | ported-core | - |
| `stats.reset_history` | Reset reading history | Clear reading history and streaks (confirm or cancel) | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/ReadingAnalyticsScreen.kt:128<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/ReadingAnalyticsScreen.kt:355<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/ReadingAnalyticsScreen.kt:359 | ios/Metanoia/Metanoia/Database/ReadingAnalyticsDAO.swift:201 | `data/metanoia-db` | ported-core | - |
| `stats.reading_habits` | Reading habits by weekday and time | Most active weekday and time of day | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/ReadingAnalyticsScreen.kt:123 | - | `foundation/metanoia-core` | ported-core | - |
| `stats.reading_goal` | Daily chapter goal | Set the daily chapter reading goal | - | - | ios/Metanoia/Metanoia/Settings/AppSettings.swift:163 | - | todo | - |
| `stats.library_overview` | Library overview | Library counts and database size | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/LibraryStatsScreen.kt:27<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/LibraryStatsScreen.kt:54<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/MainMenu.kt:96 | ios/Metanoia/Metanoia/Database/DatabaseManager.swift:51 | `data/metanoia-db` | ported-core | - |

## Settings tab

| ID | Function | Description | GTK (Zig) | Android (Kotlin) | iOS (Swift) | Rust backing | Status | Parity id |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `settings.open` | Open settings | Open the settings panel from the header gear or menu | src/main.zig:1119<br>src/ui/components/header.zig:65 | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/MainMenu.kt:37 | ios/Metanoia/Metanoia/Screens/Settings/SettingsScreen.swift | - | todo | - |
| `settings.save` | Save settings | Validate and save all settings fields | src/ui/settings_dialog.zig:410<br>src/main.zig:1094<br>src/kit/components/settings_panel.zig:298 | - | - | `app/metanoia-state` | ported-core | - |
| `settings.cancel` | Cancel settings | Discard unsaved settings changes | src/ui/settings_dialog.zig:395<br>src/kit/components/settings_panel.zig:292 | - | - | - | todo | - |
| `settings.restore_defaults` | Restore defaults | Reset all settings to their defaults | src/ui/settings_dialog.zig:401<br>src/kit/components/settings_panel.zig:308 | - | ios/Metanoia/Metanoia/Settings/AppSettings.swift:241 | `app/metanoia-state` | ported-core | - |
| `settings.theme_mode` | Theme mode | Choose system, light or dark theme | - | - | ios/Metanoia/Metanoia/Screens/Settings/SettingsScreen.swift:67 | `app/metanoia-state` | ported-core | - |
| `settings.accent_color` | Accent color | Choose the accent color (conflicts with brand palette; decide before porting) | - | - | ios/Metanoia/Metanoia/Screens/Settings/SettingsScreen.swift:87 | - | todo | - |
| `settings.reader_font_size` | Reader font sizes | English and ancient verse font sizes | src/main.zig:702 | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/settings/ReaderSettingsPage.kt:33<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/settings/ReaderSettingsPage.kt:35 | ios/Metanoia/Metanoia/Screens/Settings/ReaderSettingsView.swift:15<br>ios/Metanoia/Metanoia/Screens/Settings/ReaderSettingsView.swift:30 | `app/metanoia-state` | ported-core | - |
| `settings.reader_typography` | Reader typography | Serif font, verse and chapter numbers, line spacing | - | - | ios/Metanoia/Metanoia/Screens/Settings/ReaderSettingsView.swift:45<br>ios/Metanoia/Metanoia/Screens/Settings/ReaderSettingsView.swift:49<br>ios/Metanoia/Metanoia/Screens/Settings/ReaderSettingsView.swift:53<br>ios/Metanoia/Metanoia/Screens/Settings/ReaderSettingsView.swift:74 | - | todo | - |
| `settings.canon_ethiopian` | Show Ethiopian canon | Include Ethiopian canon books in the grid | src/main.zig:1119 | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/settings/ReaderSettingsPage.kt:40 | ios/Metanoia/Metanoia/Screens/Settings/ReaderSettingsView.swift:59 | `app/metanoia-state` | ported-core | - |
| `settings.canon_apocrypha` | Show apocrypha | Include Tobit, Judith, Wisdom and Sirach | src/main.zig:1094 | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/settings/ReaderSettingsPage.kt:47 | ios/Metanoia/Metanoia/Screens/Settings/ReaderSettingsView.swift:63 | `app/metanoia-state` | ported-core | - |
| `settings.ot_tradition` | OT text tradition | Masoretic versus Septuagint OT text | src/main.zig:1094 | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/settings/ReaderSettingsPage.kt:58 | - | `app/metanoia-state` | ported-core | - |
| `settings.nightly_updates` | Nightly builds opt-in | Opt in to nightly and experimental builds | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/settings/UpdateSettingsPage.kt:65 | - | `app/metanoia-state` | ported-core | - |
| `settings.haptics` | Haptic feedback | Enable haptic feedback | - | - | ios/Metanoia/Metanoia/Screens/Settings/ReaderSettingsView.swift:41 | `app/metanoia-state` | ported-core | - |
| `settings.default_book` | Default book on launch | Choose the default book opened on launch | - | - | ios/Metanoia/Metanoia/Settings/AppSettings.swift:144<br>ios/Metanoia/Metanoia/Settings/AppSettings.swift:153 | - | todo | - |
| `settings.daily_reminder` | Daily reading reminder | Enable a daily reminder and choose its time (iOS only) | - | - | ios/Metanoia/Metanoia/Settings/AppSettings.swift:191<br>ios/Metanoia/Metanoia/Settings/AppSettings.swift:196 | - | todo | - |
| `settings.icloud_backup` | iCloud sync and auto backup | Enable iCloud sync and automatic backups (iOS only) | - | - | ios/Metanoia/Metanoia/Settings/AppSettings.swift:179<br>ios/Metanoia/Metanoia/Settings/AppSettings.swift:184 | - | todo | - |
| `settings.show_interlinear_default` | Show interlinear by default | Show interlinear words under verses by default | - | - | ios/Metanoia/Metanoia/Settings/AppSettings.swift:139 | - | todo | - |
| `settings.custom_model_dir` | Custom model directory | Choose a custom model directory for TTS | - | - | - | `app/metanoia-state` | todo | - |
| `settings.changelog` | Development changelog | Show the development timeline | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/settings/ChangelogScreen.kt:99 | - | - | todo | - |
| `settings.report_issue` | Report an issue | Compose an issue and open it on GitHub | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/settings/ReportIssueScreen.kt:37<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/settings/ReportIssueScreen.kt:72<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/settings/ReportIssueScreen.kt:81<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/settings/ReportIssueScreen.kt:105<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/settings/ReportIssueScreen.kt:122 | ios/Metanoia/Metanoia/Screens/Settings/SettingsScreen.swift:128 | - | todo | - |
| `settings.labs_hub` | Labs hub | Open the Labs hub that leads to Voice Lab | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/ExperimentalHub.kt:19<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/MainMenu.kt:91 | - | - | todo | - |
| `settings.llm_endpoint` | LLM endpoint URL | Edit the Ollama LLM endpoint URL | src/ui/settings_dialog.zig:218 | - | - | - | todo | - |
| `settings.tts_server_url` | TTS server URL and discovery | Edit TTS server URL, find server on LAN, test ping (gateway) | src/ui/settings_dialog.zig:168<br>src/ui/settings_dialog.zig:436<br>src/ui/settings_dialog.zig:503<br>src/services/network_discovery.zig:78 | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/VoiceLabScreen.kt:102<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/VoiceLabScreen.kt:110<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/VoiceLabScreen.kt:115 | - | - | drop | - |
| `settings.gateway_connection` | Gateway connection settings | Timeout, retry count and gateway page (gateway) | src/ui/settings_dialog.zig:247<br>src/ui/settings_dialog.zig:503 | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/settings/GatewaySettingsPage.kt:38<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/settings/GatewaySettingsPage.kt:80<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/settings/GatewaySettingsPage.kt:96<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/settings/GatewaySettingsPage.kt:137 | - | - | drop | - |
| `settings.bible_gateway_version` | BibleGateway translation version | BibleGateway translation and Bible API toggle (gateway) | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/settings/GatewaySettingsPage.kt:38 | ios/Metanoia/Metanoia/Settings/AppSettings.swift:129 | - | drop | - |

## Global tab

| ID | Function | Description | GTK (Zig) | Android (Kotlin) | iOS (Swift) | Rust backing | Status | Parity id |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `global.tab_navigation` | Left rail tab navigation | Switch between Reader, Search, Study, Notes, Library, Voice, Stats, Settings | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/MainMenu.kt:80<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/MainMenu.kt:83<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/MainMenu.kt:88<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/MainMenu.kt:91<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/MainMenu.kt:96 | ios/Metanoia/Metanoia/ContentView.swift:13 | - | todo | - |
| `global.keyboard_search` | Keyboard search shortcut | Cmd+K or F opens search in any tab | src/main.zig:853<br>src/ui/components/search.zig:99<br>src/kit/components/search_window.zig:134 | - | - | - | todo | - |
| `global.deep_link` | Deep links | metanoia://bible links and https App Links open a passage | - | mobile/app/src/main/java/com/bytecats/metanoia/bible/DeepLink.kt | - | `foundation/metanoia-core` | ported-core | deeplink |
| `global.update_check` | Update check and install | Check the latest release on launch; show notice; install (Android APK, iOS App Store) | src/main.zig:1236<br>src/services/update_checker.zig:257<br>src/services/update_checker.zig:166 | mobile/app/src/main/java/com/bytecats/metanoia/viewmodel/MainViewModel.kt:174<br>mobile/app/src/main/java/com/bytecats/metanoia/update/UpdateChecker.kt<br>mobile/app/src/main/java/com/bytecats/metanoia/update/ApkInstaller.kt<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/settings/UpdateSettingsPage.kt:91<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/settings/UpdateSettingsPage.kt:138 | ios/Metanoia/Metanoia/Services/UpdateService.swift:34<br>ios/Metanoia/Metanoia/Services/UpdateService.swift:88<br>ios/Metanoia/Metanoia/Services/UpdateService.swift:95 | - | todo | - |
| `global.update_dismiss` | Dismiss update notice | Hide the update notice until the next release | - | mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/MainMenu.kt:70<br>mobile/app/src/main/java/com/bytecats/metanoia/viewmodel/MainViewModel.kt:220<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/screens/settings/UpdateSettingsPage.kt:167 | ios/Metanoia/Metanoia/Services/UpdateService.swift:136 | - | todo | - |
| `global.window_persistence` | Window and divider persistence | Remember sidebar divider position and window size | src/main.zig:693 | - | - | - | todo | - |
| `global.confirm_dialog` | Confirm destructive action dialog | Confirm or cancel a destructive action | src/kit/components/dialog.zig:121 | mobile/app/src/main/java/com/bytecats/metanoia/ui/components/SharedComponents.kt:117<br>mobile/app/src/main/java/com/bytecats/metanoia/ui/components/SharedComponents.kt:124 | - | - | todo | - |
| `global.network_discovery` | LAN TTS server discovery | Scan the local subnet for a TTS server (gateway) | src/services/network_discovery.zig:78 | - | - | - | drop | - |

## Android and iOS features to bring to desktop

Rows with no GTK counterpart and a status other than `drop`. Desktop should get these, prioritised by the reading workflow.

- Android-only: `library.data_management`, `library.table_inspector`, `library.insights_repository`, `library.downloaded_chapters` (iOS), `voice.lab_clone_profile`, `voice.lab_synthesize`, `notes.collection_tabs`, `settings.labs_hub`, `settings.report_issue`, `settings.changelog`.
- iOS-only: `voice.speech_pitch`, `voice.auto_scroll`, `voice.test_voice`, `settings.reader_typography`, `settings.default_book`, `settings.daily_reminder`, `settings.icloud_backup`, `settings.show_interlinear_default`, `stats.reading_goal`, `settings.accent_color` (conflicts with the cyan/teal brand palette; decide before porting).

## State gaps in `rust/app/metanoia-state`

Fields the inventory needs and `State` does not have:

- `active_tab` (tab enum: reader, search, study, notes, library, voice, stats, settings). Every tab scenario asserts it.
- Panels: `Panel` has only interlinear, lexicon, notes. Sidebar and parallel view need entries (`reader.parallel_view`, `reader.sidebar_toggle`).
- Async jobs: interlinear words per verse, lexicon detail, notes list and draft, highlights per chapter, reading stats, library/voice-list job, update check status (latest version, available update; only `last_update_check_millis` and `dismissed_update_sha` exist), LLM (endpoint, analysis job, chapter summary).
- Settings: `accent_color`, `serif_font`, `show_verse_numbers`, `show_chapter_numbers`, `line_spacing`, `speech_pitch`, `auto_scroll_during_tts`, `default_book`, `default_chapter`, `reading_goal`, `daily_reminder` (+ time), `icloud_sync`, `auto_backup`, `show_interlinear_default`, `llm_endpoint`.
- Window: sidebar divider and window size are not persisted (GTK hardcodes 1280x800).
- Persistence: `store.rs` does not persist the last passage, so `reader.restore_last_passage` is missing.

Actions the inventory needs and `Action` does not have:

- `SetActiveTab` / `OpenSearch` / `CloseSearch` / `ClearSearch`
- `ToggleVerseHighlight { number, color }`, `SaveNote`, `DeleteNote`, `LoadNotes`
- `LoadInterlinear { verse }` / `InterlinearLoaded`, `LoadLexicon { strongs }` / `LexiconLoaded`, `SaveFavorite`, `DeleteFavorite`
- `SpeakVerse`, `PlayFrom { verse }` (`TtsPlay` takes no start verse), `RerenderVerse`
- `RecordChapterRead` (no chapter-read event on `NextChapter`/`Navigate`), `ResetReadingHistory`
- `CheckForUpdate`, `UpdateChecked`, `DismissUpdate`
- `LlmAnalyzeVerse`, `ChapterSummaryLoaded`
- `LoadVoices`, `VoicesLoaded`, `SynthesizeText`
- `PersistState` / restore on launch

## Dropped functions

`drop` rows are gateway-only features deprecated by `docs/GATEWAY_DEPRECATION_REPORT.md` (remote TTS server URL, discovery, connection timeout/retry, BibleGateway version and scrape, server voice upload/delete/refresh), plus the LAN discovery service. They are not written to `rust/migration/parity.toml`; the dropped ids are listed in a comment at the end of that file.
