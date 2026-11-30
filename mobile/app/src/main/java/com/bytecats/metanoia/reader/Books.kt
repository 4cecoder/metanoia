package com.bytecats.metanoia.reader

import org.json.JSONArray

/** A book from the core's catalog: work id, display title, section label and chapter count. */
data class BookEntry(val id: String, val title: String, val section: String, val chapters: Int)

/** Parses the JSON from `NativeCore.booksJson`. The canon and its order live in Rust. */
object BookCatalog {
    fun parse(json: String): List<BookEntry> {
        val a = JSONArray(json)
        return List(a.length()) {
            val o = a.getJSONObject(it)
            BookEntry(o.getString("id"), o.getString("title"), o.getString("section"), o.getInt("chapters"))
        }
    }
}
