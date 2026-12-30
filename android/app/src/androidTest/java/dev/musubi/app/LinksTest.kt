package dev.musubi.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class LinksTest {
    private fun of(text: String) = links(text).map { text.substring(it.start, it.start + it.length) to it.url }

    @Test fun addresses() {
        assertEquals(listOf("example.com" to "https://example.com"), of("See example.com."))
        assertEquals(listOf("example.co.jp/a" to "https://example.co.jp/a"), of("example.co.jp/aを見て"))
        assertEquals(listOf("example.com:8080/x" to "https://example.com:8080/x"), of("example.com:8080/x"))
        assertEquals(listOf("example.com?a=1" to "https://example.com?a=1"), of("example.com?a=1"))
        assertEquals(listOf("HTTPS://a.jp/b_(c)" to "https://a.jp/b_(c)"), of("(HTTPS://a.jp/b_(c))."))
        assertEquals(emptyList<Any>(), of("info.jp@example.com https:// v1.2 a.b taro@example.com"))
    }

    @Test fun phones() {
        assertEquals(listOf("tel:0312345678", "tel:09012345678"), of("03-1234-5678、090 1234 5678").map { it.second })
        assertEquals(listOf("tel:+81312345678"), of("+81 3 1234 5678").map { it.second })
        assertEquals(listOf("tel:+33612345678"), of("+33 6 12 34 56 78").map { it.second })
        assertEquals(emptyList<Any>(), of("2026-12-27 12:30 1234567890123456"))
    }

    @Test fun veryLongOnesAreQuick() {
        for (part in listOf(")", "(", "a.", "0 ", "1", "https://", "a-", "a.jp ")) {
            val text = "https://a.jp/ " + part.repeat(100_000) + " https://a.jp/" + part.repeat(100_000)
            val start = System.nanoTime()
            links(text)
            val seconds = (System.nanoTime() - start) / 1e9
            assertTrue("$part took $seconds", seconds < 3)
        }
    }
}
