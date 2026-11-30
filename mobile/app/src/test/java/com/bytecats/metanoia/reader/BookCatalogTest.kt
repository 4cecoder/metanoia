package com.bytecats.metanoia.reader

import org.junit.Assert.assertEquals
import org.junit.Test

class BookCatalogTest {
    @Test
    fun parsesCoreBookListInOrder() {
        val json = """[{"id":"Genesis","title":"Genesis","section":"Law","chapters":50},
            |{"id":"Tobit","title":"Tobit","section":"Anagignoskomena","chapters":14}]""".trimMargin()
        val books = BookCatalog.parse(json)
        assertEquals(listOf("Genesis", "Tobit"), books.map { it.id })
        assertEquals("Anagignoskomena", books[1].section)
        assertEquals(14, books[1].chapters)
    }
}
