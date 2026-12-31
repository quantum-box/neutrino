package dev.musubi.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class HandleTest {
    @Test fun `what a keyboard makes of the right letters is put right`() {
        assertEquals("hanako_24", Handle.typed("Ｈanako_２4 "))
        assertTrue(Handle.isRight(Handle.typed("HANAKO")))
    }

    @Test fun `only what the server takes is right`() {
        for (id in listOf("abc", "a_1", "a".repeat(20))) assertTrue(id, Handle.isRight(id))
        for (id in listOf("", "ab", "a".repeat(21), "はなこ", "a-b", "a.b", "é12")) assertFalse(id, Handle.isRight(id))
    }

    @Test fun `too short is no mistake yet`() {
        assertNull(Handle.problem(""))
        assertNull(Handle.problem("ab"))
        assertNotNull(Handle.problem("はな"))
        assertNotNull(Handle.problem("a".repeat(21)))
    }
}
