# Learn Biblical Greek with Metanoia

[Open the course](https://4cecoder.github.io/metanoia/learn/grammar/) · [Reader guide](READING.md) · [Documentation index](index.md)

The web course works in a browser. Choose **Library → Greek Grammar** on Android or **Study → Greek Grammar School** on desktop.

## Start with one word

Read **ἐν ἀρχῇ ἦν ὁ λόγος** in John 1:1. Find the last word, **λόγος** (*word*). Its first letter is lowercase lambda, **λ**. Look for it again in the [parallel reading exercise](../README.md#spend-five-minutes-in-john-1).

The 44 lessons in 11 modules pair a short passage with a word, a grammar question and spelling practice. On the web you can leave out accents and breathings in the spelling exercise. If your device offers Greek speech, **Listen** uses modern Greek pronunciation. The alphabet cards give approximate classroom sounds.

## Read your first sentence

Open **Grammar toolkit → Guided parsing**. Try **ὁ μαθητὴς ἀκούει τὸν λόγον**. Cover the English and find one clue at a time.

1. What happens? **ἀκούει** means “he or she hears.” The ending **-ει** points to one person in this example.
2. Who hears? **ὁ μαθητής** means “the disciple.” The subject takes the **nominative** case.
3. What does the disciple hear? **τὸν λόγον** means “the word.” The thing heard takes the **accusative** case.

Now say the thought in English. **The disciple hears the word.**

Open **Articles** and compare **ὁ** with **τόν**. Then open **Declensions** and watch **λόγος** change to **λόγον**. A declension is a pattern of noun endings. Context matters when endings look alike. For example, the neuter article **τό** can introduce either a subject or an object.

<img src="images/greek-articles.png" width="400" alt="Singular article chart showing the masculine nominative article ὁ in the phrase ὁ λόγος">

### What does “present active indicative” mean?

Take **γράφω**. Ask three small questions.

| Question | Answer in this sentence | Term |
| --- | --- | --- |
| When or how do I picture it? | I write regularly or I am writing now. | Present |
| Who does the writing? | I do it. | Active |
| Am I making a statement or giving an order? | I am making a statement. | Indicative |

Compare **γράψον**, “write!” The speaker gives an instruction. That is the imperative. Its aorist form presents writing as a whole task. It does not mean the task is in the past.

### Which words should I learn first?

Choose **Common words**, pick a text and practice the top ten. Look for **καί** in Genesis 1:1. What two things does it join? Then compare **ἐν** (in) and **εἰς** (into) under **Prepositions**. [Prepositions and Prefixes](https://pressbooks.pub/ancientgreek/chapter/13/) explains how a change of case can change a preposition’s meaning.

| Most frequent entries | Greek New Testament | Septuagint |
| --- | ---: | ---: |
| 10 | 37.9% | 40.1% |
| 25 | 49.4% | 50.1% |
| 50 | 58.5% | 57.0% |

These percentages count occurrences, including repeated forms of the same word. Even if you know all 50, a new sentence can still be hard to translate. Try identifying just the subject and the action on your first pass.

The [chart generator](../scripts/greek_toolkit.py) groups forms by Strong’s number. The RP2018 index has 140,149 tokens. The Swete OCR index has 560,963 tokens, of which 470,405 match the deck. Unmatched tokens stay in the denominator. OCR and automatic tags can be wrong. Short English glosses are starting points.

## Play a short round

Open **Vocabulary → Animals** on the web and start a round. Look at the Greek first. Which animal is **λέων**? Pick a meaning to reveal the picture and pronunciation guide. Try saying the word from memory before moving on.

<img src="images/greek-animals.png" alt="Illustration of a lion for λέων" width="320">

Choose **All words** to play from 5,523 entries. The game starts with due words, then introduces new ones. A correct answer counts as **Good**. A miss counts as **Again** and schedules a review in ten minutes. A short themed deck can repeat earlier if you choose to play again.

## Make a daily habit

1. Start with the 24 letters or search the vocabulary cards. Try `λόγος`, `word` or `G3056`.
2. Say the answer before revealing it. On the web, your first rating sets the next review for **10 minutes** (Again), **1 day** (Hard), **2 days** (Good) or **4 days** (Easy). Later reviews can extend the interval.
3. Open **Review** to practice cards that are due. Browser progress stays in that browser profile. Clearing site data removes it.
4. Open **Today’s Greek** for a word and a Scripture reading. They rotate independently each day. Android also offers an optional reminder around 9 AM local time.

## Read a whole thought

Open **Passage study → From witnesses to runners**. Read Hebrews 11:39–12:3 before revealing the suggested breaks. Who is “all these”? What changes when the writer says “we too”? The word **τοιγαροῦν** (“therefore”) links the new instruction to the people in the previous chapter. Try translating the connection aloud before revealing the English.

Try the same exercise across Genesis 1 and 2. Mark a change of subject, a repeated phrase or a conclusion. The five guided passages offer one reading of the structure. You may find another reasonable break. [Early manuscripts](https://new.csntm.org/why-manuscripts/) vary in their spacing and reading aids. [Particles](https://pressbooks.pub/ancientgreek/chapter/45/) help you follow the argument, while verb endings tell you more about the action.

## Take your progress to another device

**Daily report** shows recent practice. Each lesson, card or passage unit counts once per day. To combine study across devices, keep their clocks accurate.

1. Export a backup from each device. Use the same learner code for yourself and a different device name on each client. Give each learner a separate profile.
2. Move the exported JSON using a private LAN folder or USB. Anyone with the file can read it. Labels help avoid mix-ups but cannot authenticate a sender.
3. Import on the other device. Check the learner and source in the preview, then confirm the merge. Completed items and study days are combined. The most recent review determines when a card is due.
4. Export the combined result back to the first device. Transfers are manual. Reader notes, tabs and notification preferences stay local.

## Texts and credits

- [Lessons](../data/greek_school.json) use short teaching excerpts and English explanations.
- The [vocabulary deck](../data/greek_cards.json) adapts 5,523 entries from James Strong’s Greek dictionary, with XML by Ulrik Petersen and JSON by Open Scriptures. The adapted cards use CC BY-SA 4.0. See the [source, modifications and license](../data/greek_cards.LICENSE.md).
- The [28 daily passages](../data/greek_daily.json) use public-domain texts from eBible.org. The Greek readings come from [Brenton’s Greek Septuagint (grcbrent)](https://ebible.org/grcbrent/copyright.htm) and the [1904 Patriarchal Greek New Testament with later corrections (grcbyz)](https://ebible.org/grcbyz/copyright.htm). The English readings use the [World English Bible (engwebp)](https://ebible.org/engwebp/copyright.htm).

The [desktop reader editions](READING.md#texts-and-psalm-numbers) differ from these daily selections. For example, the desktop download uses Brenton’s English translation for the Old Testament.
