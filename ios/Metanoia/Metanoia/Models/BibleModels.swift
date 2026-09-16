import Foundation

struct Verse: Identifiable, Codable, Hashable {
    let book: String
    let chapter: Int
    let number: Int
    let text: String
    var id: String { "\(book)-\(chapter)-\(number)" }
    var reference: String { "\(book) \(chapter):\(number)" }

    init(book: String, chapter: Int, number: Int, text: String) {
        self.book = book
        self.chapter = chapter
        self.number = number
        self.text = text
    }

    // BibleGateway/BibleHub use `verse` and carry the source version in their parser output.
    init(book: String, chapter: Int, verse: Int, text: String, version: String) {
        self.init(book: book, chapter: chapter, number: verse, text: text)
    }
}

struct InterlinearWord: Identifiable, Codable {
    let book: String
    let chapter: Int
    let verse: Int
    let wordIndex: Int
    let originalText: String
    let translation: String
    let strongs: String
    var id: String { "\(book)-\(chapter)-\(verse)-\(wordIndex)" }

    init(book: String, chapter: Int, verse: Int, wordIndex: Int, originalText: String, translation: String, strongs: String) {
        self.book = book
        self.chapter = chapter
        self.verse = verse
        self.wordIndex = wordIndex
        self.originalText = originalText
        self.translation = translation
        self.strongs = strongs
    }

    // Keep scraper vocabulary at the model boundary without duplicating stored data.
    init(book: String, chapter: Int, verse: Int, wordIndex: Int, originalWord: String, transliteration: String, englishTranslation: String, strongsNumber: String, language: OriginalLanguage) {
        self.init(
            book: book,
            chapter: chapter,
            verse: verse,
            wordIndex: wordIndex,
            originalText: originalWord,
            translation: englishTranslation,
            strongs: strongsNumber
        )
    }
}

enum OriginalLanguage: String, Codable, Hashable {
    case hebrew
    case greek
}

struct LexiconEntry: Identifiable, Codable, Hashable {
    let strongsNumber: String
    let originalWord: String
    let transliteration: String
    let pronunciation: String
    let language: OriginalLanguage
    let definition: String
    let meanings: [String]
    let partOfSpeech: String
    let tense: String
    let voice: String
    let mood: String
    let case_: String
    let number: String
    let gender: String
    let root: String

    var id: String { strongsNumber }
    var strongs: String { strongsNumber }
    var lemma: String { originalWord }

    init(
        strongsNumber: String,
        originalWord: String,
        transliteration: String,
        pronunciation: String,
        language: OriginalLanguage,
        definition: String,
        meanings: [String] = [],
        partOfSpeech: String = "",
        tense: String = "",
        voice: String = "",
        mood: String = "",
        case_: String = "",
        number: String = "",
        gender: String = "",
        root: String = ""
    ) {
        self.strongsNumber = strongsNumber
        self.originalWord = originalWord
        self.transliteration = transliteration
        self.pronunciation = pronunciation
        self.language = language
        self.definition = definition
        self.meanings = meanings
        self.partOfSpeech = partOfSpeech
        self.tense = tense
        self.voice = voice
        self.mood = mood
        self.case_ = case_
        self.number = number
        self.gender = gender
        self.root = root
    }

    init(strongs: String, language: String, lemma: String, transliteration: String, definition: String) {
        self.init(
            strongsNumber: strongs,
            originalWord: lemma,
            transliteration: transliteration,
            pronunciation: "",
            language: language.lowercased().hasPrefix("g") ? .greek : .hebrew,
            definition: definition
        )
    }
}

struct Favorite: Identifiable, Codable {
    let strongs: String
    let lemma: String
    let definition: String
    var id: String { strongs }
}

struct Highlight: Identifiable, Codable {
    let book: String
    let chapter: Int
    let verse: Int
    let color: Int
    var id: String { "\(book)-\(chapter)-\(verse)" }
}

struct Note: Identifiable, Codable {
    let id: Int64
    let book: String
    let chapter: Int
    let verse: Int
    let content: String
    let timestamp: Date
}

struct SearchResult: Identifiable {
    let book: String
    let chapter: Int
    let verse: Int
    let text: String
    var id: String { "\(book)-\(chapter)-\(verse)" }
}

struct ReadingProgress: Codable {
    let book: String
    let chapter: Int
    let firstReadAt: Date?
    let lastReadAt: Date?
    let readCount: Int
    let readingTimeSeconds: Int
}

struct LibraryStats {
    let versesOt: Int
    let versesNt: Int
    let lexiconHeb: Int
    let lexiconGk: Int
    let notesCount: Int
    let highlightsCount: Int
    let interlinearCount: Int
    let dbSizeMb: Double
}

struct HotChapter: Identifiable {
    let book: String
    let chapter: Int
    let views: Int
    var id: String { "\(book)-\(chapter)" }
}
