package dev.musubi.app

import org.junit.Assert.assertEquals
import org.junit.Test

class ThemesTest {
    /** The Apple apps give the same people the same colours. */
    @Test fun aPersonAlwaysHasTheSameColour() {
        assertEquals(listOf(5, 4, 0, 7), listOf("", "a", "foobar", "0190b8a2-7c1e-7d30-8a55-3f1c2b9d4e10").map { Tone.index(it, 8) })
    }

    @Test fun theSkyFollowsTheClock() {
        assertEquals(listOf(Daytime.Night, Daytime.Morning, Daytime.Day, Daytime.Evening, Daytime.Night), listOf(4, 5, 10, 18, 19).map { Daytime.at(it) })
    }
}
