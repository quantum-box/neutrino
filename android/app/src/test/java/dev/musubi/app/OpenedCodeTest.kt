package dev.musubi.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Test

/** Which links from outside may lead to adding a device or a bot. */
class OpenedCodeTest {
    private val key = "0123456789abcdef".repeat(4)
    private val secret = "0123456789ABCDEF".repeat(20)

    @Test fun devicesAndBots() {
        assertEquals(OpenedCode.Device(key), OpenedCode.find("https://chat.example/d#$key"))
        assertEquals(OpenedCode.Bot("MUSUBI-BOT:$secret"), OpenedCode.find("https://chat.example/b#$secret"))
    }

    @Test fun anythingOddIsRefused() {
        for (link in listOf(
            "https://chat.example/d", "https://chat.example/d#", "https://chat.example/d#${key.dropLast(1)}", "https://chat.example/d#${key}0",
            "https://chat.example/x/d#$key", "https://chat.example/d?a#$key", "musubi://chat.example/d#$key",
            "https://chat.example/b#${secret}0", "https://chat.example/b#${secret.drop(1)}", "musubi://chat.example/b#$secret", "https://chat.example/i/$key",
        )) assertNull(link, OpenedCode.find(link))
    }

    @Test fun invitesAreNoCodes() {
        val invite = "https://chat.example/i/${key.take(24)}#$key"
        assertNull(OpenedCode.find(invite))
        assertEquals(key, Invite.code(invite)?.fingerprint)
        assertNull(Invite.code("https://chat.example/d#$key"))
    }

    @Test fun theNameOfThePageHoldsNoSecret() = assertFalse(secret in Screen.AddBot("MUSUBI-BOT:$secret").toString())
}
