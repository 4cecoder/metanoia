# Metanoia · Offline Bible study and Biblical Greek

Read the **Greek New Testament** beside the World English Bible, search Brenton’s English translation of the **Septuagint**, and keep notes with the verses that prompted them. The installed reader keeps Scripture on your device. Narration is optional.

**[Download Metanoia](#download-metanoia)** · [Learn Koine Greek online](https://4cecoder.github.io/metanoia/learn/grammar/) · [Reading guide](docs/READING.md) · [Developer guide](docs/DEVELOPMENT.md)

| [Read John 1 side by side](#spend-five-minutes-in-john-1) | [Try the Greek course](https://4cecoder.github.io/metanoia/learn/grammar/) |
| :---: | :---: |
| [<img src="docs/images/john-1-parallel.png" width="264" alt="Desktop Bible reader with John 1 aligned in Greek and English">](docs/images/john-1-parallel.png) | [<img src="docs/images/greek-lab.png" width="480" alt="Metanoia’s interactive Biblical Greek course in a browser">](docs/images/greek-lab.png) |

## Download Metanoia

| Your device | Download | First launch |
| --- | --- | --- |
| Windows, 64-bit | [Windows ZIP](https://github.com/4cecoder/metanoia/releases/download/2026.12.01/Metanoia-2026.12.01-windows-x64.zip) | Choose **Extract All**, then open **metanoia.exe** in the extracted folder. |
| Mac with Apple silicon | [Mac ZIP](https://github.com/4cecoder/metanoia/releases/download/2026.12.01/Metanoia-2026.12.01-macos-arm64.zip) | Unzip, move **Metanoia** to Applications, then open it. |
| Gentoo Linux, 64-bit Intel or AMD (glibc 2.44+) | [Gentoo archive](https://github.com/4cecoder/metanoia/releases/download/gentoo-2026.12.25/Metanoia-2026.12.25-linux-x64.tar.gz) · [SHA256SUMS](https://github.com/4cecoder/metanoia/releases/download/gentoo-2026.12.25/SHA256SUMS) | [Verify and install](docs/LINUX.md#install-on-gentoo) with the included installer. |
| Other Linux, 64-bit Intel or AMD | [Linux archive](https://github.com/4cecoder/metanoia/releases/download/2026.12.01/Metanoia-2026.12.01-linux-x64.tar.gz) | Extract the folder and follow the [first launch instructions](docs/LINUX.md#older-linux-archive). |
| Android 9+, ARM64 | [Android APK](https://github.com/4cecoder/metanoia/releases/download/2026.12.31/metanoia-android-2026.12.31-03.apk) | Open the downloaded APK on your phone and choose **Install**. |

These downloads come from separate releases for [Android](https://github.com/4cecoder/metanoia/releases/tag/2026.12.31), [Gentoo](https://github.com/4cecoder/metanoia/releases/tag/gentoo-2026.12.25) and [other desktops](https://github.com/4cecoder/metanoia/releases/tag/2026.12.01). On iPhone or iPad, open the [web course](https://4cecoder.github.io/metanoia/learn/grammar/). The [manual iOS build](docs/DEVELOPMENT.md#ios) produces an unsigned developer package.

## Learn Biblical Greek

Start with **λόγος** in John 1:1. Can you find the letter **λ**? The [Greek course](https://4cecoder.github.io/metanoia/learn/grammar/) introduces one idea at a time through 44 short lessons. Practice the alphabet, search 5,523 Strong’s Greek entries, or start with the word and verse of the day. [See how daily review works](docs/GREEK.md).

**Learn to parse a sentence.** In **Grammar toolkit**, tap a form of “the”, trace a preposition or see which ten words turn up most in the Septuagint and Greek New Testament. [Try a guided sentence](docs/GREEK.md#read-your-first-sentence).

**Try a five-word round.** In the [web course](https://4cecoder.github.io/metanoia/learn/grammar/), open **Vocabulary → Animals → Play 5 words**. Pick a meaning to reveal the picture. Switch to **All words** to practice across the full deck. Missed words return for review after ten minutes.

[<img src="docs/images/greek-animals.png" width="320" alt="The Greek word λέων and its illustrated lion card after a correct answer">](https://4cecoder.github.io/metanoia/learn/grammar/)

Android 2026.12.31 includes offline Greek lessons, [voice cloning improvements](docs/DEVELOPMENT.md#speech-performance), and a fix for reading tabs disappearing after navigation or restart. The APK uses the same public development key as 2026.12.13. Download directly from GitHub, verify the accompanying checksum and back up your profile before updating.

## Spend five minutes in John 1

1. **Read the first five verses.** Choose **John** and chapter **1** at the top of the reader. If you prefer English, choose **English Bible**. Notice how John moves from *the Word* to *life* to *light*.
2. **Look at one word.** Turn on **Parallel** (the overlapping squares on desktop) and put Greek and English side by side. Find **λόγος** in verse 1. Can you spot it all three times? Each time, the English reads *Word*.
3. **Save a question.** Right-click verse 5 on desktop or tap it on Android. Add a note such as “Where else does John talk about light and darkness?” Bookmark the verse so you can come back to it.
4. **Follow the thought.** Open **Search** and try `light` in English. Read John 8:12 alongside your note. What does Jesus say about light there?

## What would you like to do next?

- **Find a passage you half remember.** Try `living water` in English and compare the conversation at the well in John 4 with the invitation in John 7.
- **Explore a Greek word.** Choose **Study** on a New Testament verse and select a word to read its dictionary entry.
- **Listen as you read.** Tap the headphones on Android or open **Voice** on desktop. On Gentoo, choose **Voice → Narrate → Install speech models** (884 MB on a fresh install). [Try a narrator, add a pack or record your own voice](docs/LINUX.md#listen-on-gentoo).

In the desktop releases, the Old Testament uses Brenton’s English translation of the Septuagint, even when **Greek Bible** is selected. The [guide to editions and Psalm numbers](docs/READING.md#texts-and-psalm-numbers) explains why the shepherd psalm is numbered 22 here.

[Project website](https://4cecoder.github.io/metanoia/) · [All documentation](docs/index.md) · [Contributing and building from source](docs/DEVELOPMENT.md)
