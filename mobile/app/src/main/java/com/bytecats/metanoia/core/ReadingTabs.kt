package com.bytecats.metanoia.core

import org.json.JSONArray
import org.json.JSONObject

/** The native core displays one passage. This ordered snapshot owns the other positions. */
data class ReadingTabs(val entries: List<Passage>, val active: Int) {
    init { require(active in entries.indices) }
    val current get() = entries[active]

    fun open(p: Passage) = ReadingTabs(entries + p, entries.size)
    fun select(index: Int) = if (index in entries.indices) copy(active = index) else this

    fun close(index: Int): ReadingTabs {
        if (index !in entries.indices || entries.size == 1) return this
        val remaining = entries.toMutableList().apply { removeAt(index) }
        val next = if (index < active) active - 1 else active.coerceAtMost(remaining.lastIndex)
        return ReadingTabs(remaining, next)
    }

    fun navigate(p: Passage) = if (p == current) this else
        copy(entries = entries.toMutableList().apply { set(active, p) })

    // A refresh from a background job should retain the scrolled position.
    // A repeated explicit jump to the same verse, however, must reset it.
    fun reconcile(previous: Passage, next: Passage, newAnchor: Boolean): ReadingTabs =
        if (previous != next || newAnchor) navigate(next) else this

    fun scrolled(index: Int, p: Passage) =
        if (index == active && p.copy(verse = null) == current.copy(verse = null)) navigate(p) else this

    fun encode(): String {
        val pages = JSONArray()
        entries.forEach { p ->
            pages.put(JSONObject().put("version", p.version).put("book", p.book)
                .put("chapter", p.chapter).put("verse", p.verse))
        }
        return JSONObject().put("active", active).put("pages", pages).toString()
    }

    companion object {
        fun restore(saved: String?, fallback: Passage, available: (Passage) -> Boolean): ReadingTabs {
            val initial = ReadingTabs(listOf(fallback), 0)
            val json = runCatching { JSONObject(saved ?: return initial) }.getOrNull() ?: return initial
            val pages = json.optJSONArray("pages") ?: return initial
            val valid = mutableListOf<Passage>()
            var selected = 0
            for (i in 0 until pages.length()) {
                val row = pages.optJSONObject(i) ?: continue
                val p = Passage(row.optString("version"), row.optString("book"), row.optInt("chapter"),
                    row.optInt("verse").takeIf { it > 0 })
                if (p.book.isBlank() || p.version.isBlank() || p.chapter < 1 || !available(p)) continue
                if (i == json.optInt("active")) selected = valid.size
                valid.add(p)
            }
            return if (valid.isEmpty()) initial else ReadingTabs(valid, selected)
        }
    }
}
