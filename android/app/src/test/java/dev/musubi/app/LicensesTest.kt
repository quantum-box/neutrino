package dev.musubi.app

import java.io.File
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class LicensesTest {
    private val all: List<License> = Json.decodeFromString(File("src/main/assets/licenses.json").readText())

    @Test fun everyPartHasItsTerms() {
        assertTrue(all.all { it.names.isNotEmpty() && it.text.length > 200 })
        for (name in listOf("WebRTC", "openmls", "hpke-rs", "com.squareup.okhttp3", "M PLUS Rounded 1c")) assertTrue(name, all.any { name in it.names })
    }

    @Test fun aLongListOfNamesIsCut() {
        assertEquals("a、b、c ほか2件", License(listOf("a", "b", "c", "d", "e"), "").title)
        assertEquals("a、b、c", License(listOf("a", "b", "c"), "").title)
    }
}
