package com.bytecats.metanoia.reader

/** A work id as stored in `core.db`, its display title and chapter count. */
data class BookEntry(val id: String, val title: String, val chapters: Int)

/** Canonical books offered by the book picker, Old Testament then New Testament. */
object Books {
    val all: List<BookEntry> = listOf(
        BookEntry("Genesis", "Genesis", 50), BookEntry("Exodus", "Exodus", 40),
        BookEntry("Leviticus", "Leviticus", 27), BookEntry("Numbers", "Numbers", 36),
        BookEntry("Deuteronomy", "Deuteronomy", 34), BookEntry("Joshua", "Joshua", 24),
        BookEntry("Judges", "Judges", 21), BookEntry("1Samuel", "1 Samuel", 31),
        BookEntry("2Samuel", "2 Samuel", 24), BookEntry("1Kings", "1 Kings", 22),
        BookEntry("2Kings", "2 Kings", 25), BookEntry("1Chronicles", "1 Chronicles", 29),
        BookEntry("2Chronicles", "2 Chronicles", 36), BookEntry("Ezra", "Ezra", 10),
        BookEntry("Nehemiah", "Nehemiah", 13), BookEntry("Esther", "Esther", 10),
        BookEntry("Job", "Job", 42), BookEntry("Psalms", "Psalms", 150),
        BookEntry("Proverbs", "Proverbs", 31), BookEntry("Ecclesiastes", "Ecclesiastes", 12),
        BookEntry("Isaiah", "Isaiah", 66), BookEntry("Jeremiah", "Jeremiah", 52),
        BookEntry("Lamentations", "Lamentations", 5), BookEntry("Ezekiel", "Ezekiel", 48),
        BookEntry("Daniel", "Daniel", 12), BookEntry("Hosea", "Hosea", 14),
        BookEntry("Joel", "Joel", 3), BookEntry("Amos", "Amos", 9),
        BookEntry("Obadiah", "Obadiah", 1), BookEntry("Jonah", "Jonah", 4),
        BookEntry("Micah", "Micah", 7), BookEntry("Nahum", "Nahum", 3),
        BookEntry("Habakkuk", "Habakkuk", 3), BookEntry("Haggai", "Haggai", 2),
        BookEntry("Malachi", "Malachi", 4),
        BookEntry("Matthew", "Matthew", 28), BookEntry("Mark", "Mark", 16),
        BookEntry("Luke", "Luke", 24), BookEntry("John", "John", 21),
        BookEntry("Acts", "Acts", 28), BookEntry("Romans", "Romans", 16),
        BookEntry("1Corinthians", "1 Corinthians", 16), BookEntry("2Corinthians", "2 Corinthians", 13),
        BookEntry("Galatians", "Galatians", 6), BookEntry("Ephesians", "Ephesians", 6),
        BookEntry("Philippians", "Philippians", 4), BookEntry("Colossians", "Colossians", 4),
        BookEntry("1Thessalonians", "1 Thessalonians", 5), BookEntry("2Thessalonians", "2 Thessalonians", 3),
        BookEntry("1Timothy", "1 Timothy", 6), BookEntry("2Timothy", "2 Timothy", 4),
        BookEntry("Titus", "Titus", 3), BookEntry("Philemon", "Philemon", 1),
        BookEntry("Hebrews", "Hebrews", 13), BookEntry("James", "James", 5),
        BookEntry("1Peter", "1 Peter", 5), BookEntry("2Peter", "2 Peter", 3),
        BookEntry("1John", "1 John", 5), BookEntry("2John", "2 John", 1),
        BookEntry("3John", "3 John", 1), BookEntry("Jude", "Jude", 1),
        BookEntry("Revelation", "Revelation", 22),
    )

    fun title(id: String): String = all.firstOrNull { it.id == id }?.title ?: id
}
