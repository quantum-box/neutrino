package dev.musubi.app

import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.ZonedDateTime
import java.time.format.DateTimeFormatter
import java.util.Locale
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable data class User(val id: String, val handle: String, val name: String, val kind: String) {
    /** The number of a bot follows from its key and has a form of its own, so the server's word is not needed. */
    val isBot: Boolean get() = id.toByteArray().size == 36 && id.getOrNull(14) == '8'
}

/** Where a photo lies at the server, and what opens it. The vault has checked its form. */
@Serializable data class Photo(val file: String, val key: String, val hash: String, val w: Int, val h: Int)

@Serializable data class Message(
    /** Its place in the chat. */
    val seq: Long, val roomId: String, val senderId: String, val clientId: String, val body: String, val createdAt: Long,
    /** Empty for what somebody wrote. Otherwise something that happened in the chat. */
    val kind: String = "",
    /** How many earlier messages of this person never got here. */
    /** Whoever wrote it chose this number, so it can be any. */
    val missing: Long = 0,
    /** Sent again later by whoever wrote it, because this device could not get it at the time. */
    val again: Boolean = false,
    /** What is known about a part of the chat that this device could not read. */
    val hole: Hole? = null,
    /** The poll or plan it made, as it stands now. */
    val card: Card? = null,
    /** What the secretary said. My own device wrote it down. */
    val answer: Answer? = null,
    val photo: Photo? = null,
    /** Which one it is. This app may not have it yet. */
    val sticker: String? = null,
    /** With [Sticker.OWN]: one that somebody has made. */
    val drawn: Drawn? = null,
    /** What it answers, as this device knows it. */
    val reply: Reply? = null,
    val reactions: List<Reaction> = emptyList(),
    val call: CallLine? = null,
) {
    val id: String get() = "$senderId:$clientId"
    val isText: Boolean get() = kind.isEmpty()
    /** Someone's contribution, not just something that happened. */
    val isSaid: Boolean get() = isText || card != null || answer != null || photo != null || sticker != null || call != null
    /** What it says, in words alone. */
    val words: String get() = card?.let { c -> (listOf(c.title) + c.options.map { "・${it.text}" }).joinToString("\n") } ?: if (photo != null) "（写真）" else if (sticker != null) "（$stickerWords）" else if (call != null) "（${call.name}）" else body

    /** With [sticker], what it is called where only words can go. */
    val stickerWords: String get() = Sticker.words(sticker ?: "", drawn?.title)
    /** The file at the server that goes with it. */
    val file: String? get() = photo?.file ?: drawn?.picture?.file
    /** [title]: the words on it. May be empty. */
    @Serializable data class Drawn(val title: String, val picture: Photo)

    /** [of] said it. [seq]: its place here, if this device has it. */
    @Serializable data class Reply(val to: String, val of: String, val seq: Long? = null, val kind: String, val body: String, /** The words on a sticker that somebody has made. */ val title: String? = null) {
        val words: String get() = when (kind) {
            "" -> body
            "photo" -> "写真"
            Sticker.KIND -> Sticker.words(body, title)
            "poll" -> "投票：$body"
            "plan" -> "予定：$body"
            "unsent" -> "取り消されたメッセージ"
            else -> "この端末にないメッセージ"
        }
    }
    @Serializable data class Reaction(val emoji: String, val who: List<String>)

    /** The same for a reply that is still being written. */
    fun quoted(): Reply = Reply(clientId, senderId, seq, if (photo != null) "photo" else if (sticker != null) Sticker.KIND else "", sticker ?: body, drawn?.title)
    /** A poll or a plan is cancelled instead. */
    val canBeUnsent: Boolean get() = isText || photo != null || sticker != null

    @Serializable data class Answer(
        /** The request it belongs to. */
        val to: String, val text: String, val draft: String? = null, val tasks: List<New>,
        /** What it ticked off. */
        val done: List<New>, val wantsChat: Boolean,
        /** The chat that I showed it. */
        val used: Used? = null,
        /** It went by what it had just said about such a chat. */
        val heard: Boolean,
    ) {
        @Serializable data class New(val id: String, val title: String, val dueAt: Long? = null, val state: State)
        /** Proposed: it came of a chat, so it counts only once I take it. */
        @Serializable enum class State { @SerialName("proposed") Proposed, @SerialName("open") Open, @SerialName("done") Done }
        @Serializable data class Used(val room: String, val count: Int)
        /** Others had a say in it. */
        val isFromChat: Boolean get() = used != null || heard
    }
    /** [waits]: how many will still come, and [from] whom, when they open the app. [lost]: how many nobody can send again. */
    @Serializable data class Hole(val waits: Long, val from: List<String>, val lost: Long)
    @Serializable data class Change(@SerialName("in") val came: List<String>, @SerialName("out") val went: List<String>)
    /** Who came and who went. */
    val change: Change? get() = if (kind == "people" || kind == "added") maybe { plain.decodeFromString<Change>(body) } else null
}

/** A poll, or a plan once it has a date. Worked out on this device from what everyone sent. */
@Serializable data class Card(
    val id: String,
    /** Whoever made it. Only they can change it. */
    val by: String, val title: String, val options: List<Option>, val at: Long? = null, val cancelled: Boolean,
    /** From before I came here, as this person told it. */
    val toldBy: String? = null,
    /** It may have changed or been cancelled while this device could not see it. */
    val unsure: Boolean? = null,
) {
    @Serializable data class Option(val text: String, val voters: List<String>)
    val isPlan: Boolean get() = at != null
}

/** A plan and the chat it was made in. */
data class Plan(val room: String, val card: Card, val date: Long) { val id: String get() = "$room:${card.id}" }

@Serializable data class Room(
    val id: String, val kind: String, val title: String, val members: List<User>, val reads: Map<String, Long>, val lastMessage: Message? = null, val unread: Int,
    /** I want no notice of what is said there. */
    val muted: Boolean? = null,
    /** With an account that its owner has replaced since. Only this device says so, never the server. */
    val isEarlier: Boolean? = null,
) {
    val isSecretary: Boolean get() = kind == "secretary"
    fun name(me: String): String {
        if (isSecretary) return "秘書"
        val others = members.filter { it.id != me }
        if (kind != "group") return (others.firstOrNull()?.name ?: "トーク") + if (isEarlier == true) "（前のアカウント）" else ""
        if (title.isNotEmpty()) return title
        // Until this device hears the name.
        return others.firstOrNull()?.let { "グループ（${it.name}さん${if (others.size > 1) "ほか" else ""}）" } ?: "グループ"
    }
}

/** My link, also shown as a QR code. Whoever opens it can become my friend. */
@Serializable data class Invite(val url: String, val expiresAt: Long) {
    /** My link. Only the code comes from the server, so it cannot put another key's fingerprint in. */
    fun link(fingerprint: String): String? {
        val id = code(url)?.id ?: return null
        return "${Api.base}/i/$id#$fingerprint".takeIf { code(it)?.fingerprint == fingerprint }
    }

    data class Code(val id: String,
        /** Of the key of whoever made it. The part after # never reaches the server. */
        val fingerprint: String?,
        /** Read from the other person's screen, so nobody can have changed it on the way. */
        val inPerson: Boolean)

    companion object {
        // Anything odd behind it is refused rather than ignored: it may be a second fingerprint.
        private val form = Regex("""/i/([0-9a-f]{24})(?:#([0-9a-f]{64}))?(?![0-9a-zA-Z#%&?/_=+~-])""")
        /** The invite in a link, whether it starts with https or with the app's own scheme. */
        fun code(text: String, inPerson: Boolean = false): Code? = form.find(text)?.let { Code(it.groupValues[1], it.groupValues[2].ifEmpty { null }, inPerson) }
    }
}

/** Someone found by ID or invite, and how they stood to me at that moment. [pin]: the key that the invite's fingerprint vouched for. */
data class Found(val source: Source, val user: User, val status: Status, val pin: Pin?) {
    sealed interface Source { data class Id(val id: String) : Source; data class ByInvite(val code: Invite.Code) : Source }
    @Serializable enum class Status { @SerialName("self") Me, @SerialName("friends") Friends, @SerialName("asked") Asked, @SerialName("asking") Asking, @SerialName("none") None }
    val byInvite: Boolean get() = source is Source.ByInvite
}

@Serializable data class UserTask(val id: String, val title: String, val dueAt: Long? = null)

@Serializable data class Home(
    val me: User, val friends: List<User>, val requests: List<User>,
    /** Came in through my invite since I last looked. */
    val joined: List<User>, val rooms: List<Room>,
    /** Signed device lists, by person. */
    val lists: Map<String, String>,
    /** Accounts in my chats that have ended, with the one that took their place, if any. */
    val closed: Map<String, String?>? = null,
    /** Only on this device: everyone seen so far, for the names on what they said. */
    val seen: List<User>? = null,
    /** People and chats that the app would ask about first. Notifications do not name them. */
    val doubtful: List<String>? = null,
)

/** [active] is false while this device waits to be let in. */
@Serializable data class Session(val token: String, val user: User, val active: Boolean)

/** Proof of a phone number or an account elsewhere, good for one sign-in. [user]: nobody yet for a new one. [by] is this app's own note. */
@Serializable data class Ticket(val ticket: String, val account: String, val user: User? = null, val by: By = By.Phone,
                                /** Of the Google account. Only this device knows it: the server is not told. */ val email: String? = null) {
    enum class By(val title: String) { Phone("番号"), Google("Google アカウント"), Tachyon("TACHYON アカウント") }
    val isPhone: Boolean get() = by == By.Phone
    /** After "この". */
    val place: String get() = if (isPhone) by.title else " ${by.title}"
}

/** [google]: the client id to ask Google with, if that is set up. */
@Serializable data class SignInMethods(val phone: Boolean, val apple: Boolean, val google: String? = null, val tachyon: Boolean = false)

/** Everything about my devices. */
@Serializable data class MyKeys(
    /** Another account than before, once this device has begun anew. */
    val user: User, val active: Boolean, val list: String, val sealed: String,
    /** The number of the recovery code's box, 0 if there is none yet. */
    val codeN: Long,
    /** The key of the history, sealed for the recovery code. */
    val codeParcel: String? = null,
    /** When the account will be deleted, 0 if nobody asked for it. */
    val leavesAt: Long, val devices: List<Device>, val restart: Restart? = null, val phone: String? = null, val apple: Boolean, val google: Boolean = false,
    /** A member at Tachyon, who can only leave there. */
    val tachyon: Boolean = false,
) {
    @Serializable data class Device(val key: String, val name: String, val active: Boolean, val addedAt: Long, val seenAt: Long)
    @Serializable data class Restart(val device: String, val readyAt: Long)
}

/** The account that a recovery code belongs to. */
@Serializable data class Findings(val account: String, val name: String, val handle: String, val list: String, val sealed: String)

/** A message this device has not finished sending. [held]: waits for me to decide, not for the network. */
@Serializable data class Outgoing(val id: String, val roomId: String, val body: String, val createdAt: Long, val held: Boolean = false,
                                    /** Empty for a text, or `sticker` or `reply`. */ val kind: String = "") {
    val sticker: String? get() = if (kind == Sticker.KIND) Sticker.id(body) else null
    val reply: NewReply? get() = if (kind == NewReply.KIND) maybe { plain.decodeFromString<NewReply>(body) } else null
    /** What it says, in words alone. */
    val words: String get() = reply?.text ?: sticker?.let { Sticker.words(it) } ?: body
    /** "On my way" must not arrive hours later. After an hour I decide again. */
    val isOld: Boolean get() = now() - createdAt > 3_600_000
}

/** As it is sent: what it is about is only named, by its id and who said it. */
@Serializable data class NewReply(val to: String, val of: String, val text: String) {
    companion object { const val KIND = "reply" }
}

/** A text found in a chat. [body] is the part of it where the words stand. */
@Serializable data class Hit(val roomId: String, val seq: Long, val senderId: String, val createdAt: Long, val body: String)

@Serializable class LiveEvent(val type: String, val roomId: String? = null, val userId: String? = null, val seq: Long? = null, val call: String? = null, val bytes: String? = null)

/** What the server takes as an ID, told while it is typed. */
object Handle {
    const val RULE = "3〜20文字の英小文字、数字、_ です。"
    const val TAKEN = "この ID は、もう使われています。別の ID にしてください。"
    const val FREE = "この ID は使えます。"
    /** Capitals and full-width letters are what a keyboard makes of the right ones. */
    fun typed(text: String): String = java.text.Normalizer.normalize(text, java.text.Normalizer.Form.NFKC).lowercase(Locale.ROOT).filterNot { it.isWhitespace() }
    private fun fits(c: Char) = c in 'a'..'z' || c in '0'..'9' || c == '_'
    fun isRight(id: String): Boolean = id.length in 3..20 && id.all(::fits)
    /** Nothing while it is only too short: there is more to come. */
    fun problem(id: String): String? = if (!id.all(::fits)) "使えない文字があります。英小文字、数字、_ だけにしてください。" else if (id.length > 20) "20文字までにしてください。" else null
}

fun now(): Long = System.currentTimeMillis()

// Dates, as people here write them.

private fun Long.zoned(): ZonedDateTime = Instant.ofEpochMilli(this).atZone(ZoneId.systemDefault())
private fun form(pattern: String) = DateTimeFormatter.ofPattern(pattern, Locale.JAPAN)
val Long.date: LocalDate get() = zoned().toLocalDate()
val Long.clock: String get() = zoned().format(form("H:mm"))

private fun LocalDate.relative(): String? = when (this) {
    LocalDate.now() -> "今日"
    LocalDate.now().minusDays(1) -> "昨日"
    LocalDate.now().plusDays(1) -> "明日"
    else -> null
}

/** 今日, 昨日, 明日, or a short date with the weekday. */
val Long.day: String get() = date.relative() ?: zoned().format(form(if (date.year == LocalDate.now().year) "M月d日(E)" else "y年M月d日(E)"))

/** For chat lists: the time today, otherwise the day. */
val Long.short: String get() = when (date.relative()) { "今日" -> clock; "昨日" -> "昨日"; else -> zoned().format(form("M/d")) }
