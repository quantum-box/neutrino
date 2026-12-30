package dev.musubi.app

import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.util.UUID
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

/** What this phone keeps, with the real key store and the real library. Each test has an account of its own. */
class KeptTest {
    private val account = UUID.randomUUID().toString()
    private val room = "0123456789abcdef0123456789abcdef"

    @Before fun begin() = Place.begin(InstrumentationRegistry.getInstrumentation().targetContext)

    /** As if the app had been started again. */
    private fun restart() {
        for (name in listOf("open", "key")) Secrets::class.java.getDeclaredField(name).apply { isAccessible = true }.let { field ->
            if (name == "open") (field.get(Secrets) as MutableMap<*, *>).clear() else field.set(Secrets, null)
        }
    }
    private fun sealed(name: String) = File(Place.folder, "secrets/" + name.toByteArray().joinToString("") { "%02x".format(it) })
    private fun item(text: String) = Outgoing(UUID.randomUUID().toString(), room, text, now())

    @Test fun secretsSurviveARestartAndAreSealed() {
        val device = Keys.newDevice()
        Secrets.save(device, account)
        restart()
        assertEquals(device, Secrets.certainDevice(account))
        assertFalse(sealed("device:$account").readBytes().decodeToString().contains(device.secret))
        assertNull(Secrets.certainDevice(UUID.randomUUID().toString()))
    }

    @Test fun oneSecretCannotStandInForAnother() {
        val other = UUID.randomUUID().toString()
        Secrets.save(Keys.newDevice(), account)
        sealed("device:$account").copyTo(sealed("device:$other"))
        restart()
        // Unreadable is not the same as absent: nothing may be replaced because of it.
        assertThrows(KeyError::class.java) { Secrets.certainDevice(other) }
    }

    @Test fun aNewPersonsListAndCodeFitTogether() {
        val device = Keys.newDevice()
        val (mine, recovery) = Keys.newPerson(account, device)
        val seen = Keys.check(account, mine.list, null)
        assertEquals(mine.pin, seen.pin)
        assertEquals(listOf(device.public), seen.active)
        assertEquals(recovery.code, Keys.tryCode(account, mine.list, mine.pin, recovery.code.lowercase(), recovery.sealed))
        assertThrows(KeyError::class.java) { Keys.check(UUID.randomUUID().toString(), mine.list, null) }
        val another = Keys.newPerson(account, Keys.newDevice()).first
        assertEquals("changed", assertThrows(KeyError::class.java) { Keys.check(account, another.list, mine.pin) }.word)
    }

    @Test fun whatWasWrittenIsThereAfterARestart() {
        val opened = Vault.open(account)
        assertEquals(Vault.Found.New, opened.state.found)
        assertFalse(opened.damaged)
        val item = item("こんにちは 👋")
        opened.vault.queue(item)
        opened.vault.draft("書きかけ", room)
        opened.vault.close()
        restart()
        val again = Vault.open(account)
        assertEquals(Vault.Found.Same, again.state.found)
        assertEquals(listOf(item.body), again.state.outgoing.map { it.body })
        assertEquals(mapOf(room to "書きかけ"), again.state.drafts)
        val file = File(again.vault.path)
        again.vault.close()
        val bytes = file.readBytes()
        assertFalse(String(bytes, Charsets.ISO_8859_1).startsWith("SQLite format"))
        assertFalse(bytes.decodeToString().contains("書きかけ"))
        Vault.erase(account)
        assertFalse(file.exists())
    }

    @Test fun anOldCopyIsNoticed() {
        val first = Vault.open(account).vault
        first.close()
        val copy = File(first.path).readBytes()
        Vault.open(account).vault.apply { queue(item("あとで書いた")); close() }
        for (rest in listOf("-wal", "-shm")) File(first.path + rest).delete()
        File(first.path).writeBytes(copy)
        restart()
        assertEquals(Vault.Found.Restored, Vault.open(account).state.found)
        Vault.erase(account)
    }

    @Test fun aDamagedFileIsSetAside() {
        val first = Vault.open(account).vault
        first.queue(item("消えてはいけない"))
        first.close()
        File(first.path).writeBytes(ByteArray(8192) { 7 })
        restart()
        val opened = Vault.open(account)
        assertTrue(opened.damaged)
        assertNotEquals(first.path, opened.vault.path)
        opened.vault.queue(item("また書ける"))
        assertEquals(1, opened.vault.outgoing().size)
        Vault.erase(account)
    }
}
