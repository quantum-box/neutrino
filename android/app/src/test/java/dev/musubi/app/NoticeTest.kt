package dev.musubi.app

import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** What a notification says. Runs without a phone: ./gradlew :app:testDebugUnitTest */
class NoticeTest {
    private val me = User("me", "me", "私", "human")
    private val haru = User("haru", "haru", "はる", "human")
    private val mina = User("mina", "mina", "みな", "human")
    private val direct = Room("a-b", "direct", "", listOf(me, haru), mapOf("me" to 4L), unread = 0)
    private val group = Room("g", "group", "", listOf(me, haru), emptyMap(), unread = 0)
    private val home = Home(me, listOf(haru), emptyList(), emptyList(), listOf(direct, group), emptyMap(), seen = listOf(mina))
    private val now = 1_800_000_000_000L
    private fun said(seq: Long, by: User = haru, body: String = "駅に着いたよ", at: Long = now) = Message(seq, "a-b", by.id, "c", body, at)
    private fun note(room: String, n: Long) = Note(Note.Kind.Message, room, n)

    @Test fun namesOnlyWhomTheAppKnows() {
        assertEquals(Glance.Answer.Words("はる", null, "駅に着いたよ", now), Glance.words(note("a-b", 5), said(5), null, home, now))
        assertEquals(Glance.Answer.Known, Glance.words(note("a-b", 4), said(4), null, home, now))
        for (answer in listOf(
            Glance.words(note("a-b", 5), null, null, home, now),
            Glance.words(note("a-b", 5), said(6), null, home, now),
            Glance.words(note("other", 5), said(5), null, home, now),
            Glance.words(note("a-b", 5), said(5, mina), null, home, now),
            Glance.words(note("a-b", 5), said(5), null, home.copy(doubtful = listOf("haru")), now),
            Glance.words(note("a-b", 5), said(5), null, home.copy(doubtful = listOf("a-b")), now),
        )) assertEquals(Glance.Answer.Nothing, answer)
    }

    @Test fun groupsPollsAndOldMessages() {
        assertEquals("旅行", (Glance.words(note("g", 1), said(1, mina), "旅行", home, now) as Glance.Answer.Words).group)
        assertEquals("グループ（はるさん）", (Glance.words(note("g", 1), said(1), "", home, now) as Glance.Answer.Words).group)
        val poll = said(5).copy(kind = "poll", body = "", card = Card("c", "haru", "夕飯", emptyList(), cancelled = false))
        assertEquals("投票: 夕飯", (Glance.words(note("a-b", 5), poll, null, home, now) as Glance.Answer.Words).body)
        val photo = said(5).copy(kind = "photo", body = "", photo = Photo("f", "k", "h", 4, 3))
        assertEquals("写真", (Glance.words(note("a-b", 5), photo, null, home, now) as Glance.Answer.Words).body)
        val sticker = said(5).copy(kind = "sticker", body = "", sticker = "thanks")
        assertEquals("スタンプ：ありがとう", (Glance.words(note("a-b", 5), sticker, null, home, now) as Glance.Answer.Words).body)
        assertEquals("（スタンプ：ありがとう）", sticker.words)
        // From a newer app that has more of them.
        assertEquals("スタンプ", (Glance.words(note("a-b", 5), sticker.copy(sticker = "dance"), null, home, now) as Glance.Answer.Words).body)
        val late = Glance.words(note("a-b", 5), said(5, at = now - 2 * 3_600_000), null, home, now) as Glance.Answer.Words
        assert(late.body.startsWith("（") && late.body.endsWith("）駅に着いたよ"))
    }

    @Test fun stickersSayWhichOneTheyAre() {
        assertEquals(Sticker.all.size, Sticker.all.map { it.id }.toSet().size)
        // As vault/src/stickers.rs wants it.
        for (sticker in Sticker.all) {
            assert(Regex("[a-z0-9_]{1,32}").matches(sticker.id))
            assertEquals("{\"id\":\"${sticker.id}\"}", sticker.body)
            assertEquals(sticker.id, Outgoing("o", "a-b", sticker.body, now, kind = Sticker.KIND).sticker)
        }
        assertNull(Outgoing("o", "a-b", "{\"id\":\"thanks\"}", now).sticker)
    }

    @Test fun aCallRingsOnlyWhileSomebodyIsCalling() {
        fun told(call: CallLine, at: Long = now) = Glance.words(note("a-b", 5), said(5, at = at).copy(kind = "call", body = "", call = call), null, home, now + 1000) as Glance.Answer.Words
        assert(told(CallLine(true)).rings && told(CallLine(true)).body == "ビデオ通話の着信")
        assert(!told(CallLine(true), now - 60_000).rings)
        val over = told(CallLine(false, CallLine.How.Cancelled))
        assertEquals(false to "不在着信（音声通話）", over.rings to over.body)
    }

    @Test fun whatTheChatSaysAboutACall() {
        val read = snake.decodeFromString<CallLine>("""{"video":true,"how":"answered","secs":3725}""")
        assertEquals("ビデオ通話 1:02:05", read.text(true))
        assertEquals(CallLine(false), snake.decodeFromString<CallLine>("""{"video":false,"how":null,"secs":0}"""))
        // Whoever called does not learn that it was declined.
        assertEquals(CallLine(false, CallLine.How.Missed).text(true), CallLine(false, CallLine.How.Declined).text(true))
        assertEquals("音声通話 0:09", CallLine(false, CallLine.How.Answered, 9).text(false))
    }

    @Test fun aLaterAnswerTakesThePlaceOfTheFixedText() {
        val fixed = Push.Line(5, came = 1)
        val words = Push.Line(5, "はる", "駅に着いたよ", 1, 1)
        val first = Push.Notice(emptyList()).with(fixed, null)
        assertEquals(listOf(words), first.with(words, "旅行").lines)
        assertEquals(Push.Notice(listOf(words), "旅行"), first.with(words, "旅行").with(fixed, null))
        // They may come out of order.
        assertEquals(listOf(4L, 5L), first.with(Push.Line(4, came = 2), null).lines.map { it.n })
        assertEquals((13L..20L).toList(), (1L..20L).fold(Push.Notice(emptyList())) { all, n -> all.with(Push.Line(n, came = n), null) }.lines.map { it.n })
    }

    @Test fun hidingLeavesNoWords() {
        val shown = Push.Notice(listOf(Push.Line(5, "はる", "駅に着いたよ", 1, 2)), "旅行")
        assertEquals(Push.Notice(listOf(Push.Line(5, came = 2))), shown.withoutWords())
        assert(shown.has(5) && !shown.has(6))
    }

    @Test fun opensOnlyItsOwnNotes() {
        val key = ByteArray(32) { 7 }
        fun seal(text: String): String = Cipher.getInstance("AES/GCM/NoPadding").run {
            init(Cipher.ENCRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(128, ByteArray(12) { 1 }))
            // As the server does it: always the same length.
            Base64.getEncoder().encodeToString(ByteArray(12) { 1 } + doFinal(text.padEnd(200).toByteArray()))
        }
        val good = seal("""{"kind":"message","room":"a-b","n":5,"unread":1}""")
        assertEquals(note("a-b", 5), Note.open(good, key))
        assertNull(Note.open(good, ByteArray(32)))
        assertNull(Note.open(seal("""{"kind":"other","room":"a-b","n":5}"""), key))
        assertNull(Note.open("", key))
    }

    @Test fun repliesOnlyNameWhatTheyAreAbout() {
        val waiting = Outgoing("o", "a-b", plain.encodeToString(NewReply("c", "haru", "7時")), now, kind = NewReply.KIND)
        // As vault/src/replies.rs wants it.
        assertEquals("""{"to":"c","of":"haru","text":"7時"}""", waiting.body)
        assertEquals("7時", waiting.words)
        assertEquals("スタンプ：ありがとう", Outgoing("o", "a-b", "{\"id\":\"thanks\"}", now, kind = Sticker.KIND).words)
        assertEquals("駅に着いたよ", said(5).quoted().words)
        val message = snake.decodeFromString<Message>("""{"seq":6,"room_id":"a-b","sender_id":"haru","client_id":"d","body":"うん","created_at":1,"kind":"","card":null,
            "reply":{"to":"c","of":"me","seq":null,"kind":"unknown","body":""},"reactions":[{"emoji":"👍","who":["me","haru"]}]}""")
        assertEquals("この端末にないメッセージ", message.reply?.words)
        assertEquals(listOf("me", "haru"), message.reactions.single().who)
    }

    @Test fun whatWasTakenBackSaysNothing() =
        assertEquals(Glance.Answer.Nothing, Glance.words(note("a-b", 5), said(5, body = "").copy(kind = "unsent"), null, home, now))
}
