# Reading with Metanoia

[Download the app](../README.md#download-metanoia) · [Try John 1](../README.md#spend-five-minutes-in-john-1) · [Documentation](index.md)

## Open a passage

On desktop, choose **Books** to browse or type a reference into **Go to** and press Enter. Try `Jn 3:16`. The arrows beside the chapter number take you back or forward one chapter. On Android, tap the book name, then choose the book and chapter.

If you remember just a few words, choose **Search**. On desktop, type in the top bar and press Enter. In a narrow window, the magnifying glass opens the search box. Start with **English Bible** for an English phrase. If the phrase gives no results, try a single distinctive word. Searching for `shepherd` can help you find both the familiar psalm and Jesus’ teaching in John 10.

## Update Android

Open Metanoia while online. The reader checks for updates when it opens or returns to the foreground, at most once every five minutes. When an update is available, the app downloads and checks the full APK. Tap **Install** and confirm in Android. If the system asks you to allow installs from this source, return to the reader after choosing whether to allow it.

From build 06 onward, the banner and **Settings** show the same download. Tap **Later** to hide the banner while you read. Open **Settings** to see progress or install when ready. If your connection drops, the downloader retries automatically. Tap **Retry** if it stops. The app uses any valid partial download still in its cache and checks the full file before enabling **Install**.

If you dismissed the prompt on an older version, use the [Android download](../README.md#download-metanoia). Back up your profile first. Install over the existing app to retain its private storage. If Android reports a signing conflict, keep the installed copy and check which build you have before proceeding.

## Keep multiple passages open on Android

Use **build 04** or later. Install the update over the previous version to keep app data. Passages already overwritten by an earlier build cannot be reconstructed.

1. Open John 1. Tap **+ Tab** and choose Mark 2. Both passages should be listed.
2. Tap **John 1** to return to it. Tap the chapter title above the tabs and choose John 3. The Mark tab stays at Mark 2.
3. Swipe the row sideways when there are more tabs than fit on screen. The **+ Tab** button stays visible.
4. Tap **×** to close only the selected tab. The last tab stays open.

The reader shows one tab at a time and saves the selection and positions on this device. Reopening the app should bring back the same set of passages.

## Texts and Psalm numbers

The New Testament lets you compare the Robinson–Pierpont Greek text and the World English Bible. Open **Parallel** to read the two together. You can follow a repeated word without knowing the alphabet. In John 1:1, for example, compare the three appearances of **λόγος** with *Word*. Right-click the verse on desktop or tap it on Android and choose **Study**. Select a word to see the available dictionary entry.

The Old Testament in the desktop download uses Brenton’s English translation of the Septuagint. A Greek Old Testament text is still in preparation. The books and Psalm numbers follow the Orthodox tradition. If the Bible beside you puts “The Lord is my shepherd” at Psalm 23, open **Psalm 22** here. On desktop, try `Ps 23 (Heb)` in **Go to** to look up that reference using Hebrew numbering.

## Keep a place or a thought

A **bookmark** can mark where to start tomorrow. A **highlight** can help you spot a repeated phrase. A **note** gives you room for a question or a prayer. Right-click a verse on desktop or tap it on Android to choose an action. On desktop, revisit your writing in **Notes**. On Android, open **Library** to return to saved verses.

## Listen to a chapter

**Desktop** Open **Voice** to choose and test a voice. Right-click a verse and choose **Play this verse** to hear a single verse or **Play from here** to keep going. Some voice features require an additional download. You can read the text without setting up narration.

**Android** In the reader, use the headphones button to start listening. The [earlier Android release page](https://github.com/4cecoder/metanoia/releases/tag/2026.12.13) also lists optional voice packs. The APK is the app to install first.

**Optional voices on desktop** are under **Voice → Voice packs** or **Settings → Download voice packs**. Choose a pack and select its install button. The speech models are a separate download.

## If the reader won’t open

On Linux, follow the [first launch steps](LINUX.md). On Windows, extract the whole archive before launching the reader. Keep the `content` folder beside the programs. If the error says the app cannot open `user.db`, check that the folder below exists and your account can write to it. Create it if it is missing.

| Device | Personal data folder |
| --- | --- |
| Windows | `%APPDATA%\\Metanoia` |
| Mac | `~/Library/Application Support/Metanoia` |
| Linux | `~/.local/share/Metanoia` or `$XDG_DATA_HOME/Metanoia` |

Before moving to a new computer, close Metanoia and back up this folder. It contains your personal reading data. The downloadable Bible text is separate.
