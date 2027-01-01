package dev.musubi.app

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonObject

/** Why something in an encrypted chat did not work. Trouble with the server is an [ApiError]. */
class TalkError(val word: String) : Trouble(when (word) {
    "unsure" -> "届いたかどうか、まだ分かりません。もう一度送っても、二重にはなりません。"
    "cancelled" -> "この予定は、もう取り消されています。"
    "ask" -> "参加している人を確かめるまで、送れません。"
    "held" -> "送る途中でトークの鍵が変わりました。もう一度送るかどうかを選んでください。"
    "out" -> "このトークには、もう参加していません。"
    "wait" -> "トークの準備をしています。"
    "not_ready" -> "相手がまだこのアプリを新しくしていないため、送れません。"
    "unproven" -> "相手の鍵をまだ確かめられないため、送れませんでした。少し待ってから、もう一度お試しください。"
    "changed" -> "相手の設定が、前と食い違っています。安全のため、送りませんでした。"
    else -> "トークの鍵の処理ができませんでした。"
}) {
    /** Whether it may work later without anybody deciding anything. */
    val passes: Boolean get() = word in listOf("ask", "wait", "not_ready", "unproven")
}

private fun JsonObject.text(key: String): String = (this[key] as? JsonPrimitive)?.content ?: ""

/** The encrypted chats of one account, in the same file as its vault. Every step may wait for
 * the server, so they run one after another on a thread of their own. */
class Talk(private val path: String, token: String?) {
    /** What this device knows about a chat. Nothing in here is the server's word. */
    @Serializable data class Chat(
        val title: String? = null, val people: List<String>, val inside: Boolean, val left: Boolean,
        /** People to look at before this device goes in. */
        val ask: List<String>, val last: Message? = null,
        /** When anything last happened there. */
        val since: Long? = null, val unread: Int, val plans: List<Card>, val tasks: List<UserTask>,
        /** The question is only whether this device may come in. I am in there on another one. */
        val own: Boolean,
        /** Not everything there could be read, so a message of mine may have arrived unnoticed. */
        val behind: Boolean,
        /** Somebody has begun a call there and has not said that it is over. */
        val call: JsonObject? = null,
    )
    @Serializable class State(
        val rooms: Map<String, Chat>, val problem: String? = null,
        /** My conversations as kept for all my devices, and the keys of people that came with them. */
        val history: History? = null,
        /** The number of the newest box for my recovery code that was checked here. */
        val codeN: Long? = null, val keys: Map<String, Told>? = null, val ledger: Ledger? = null,
    )
    /** How the server's public record of everybody's keys stands. */
    @Serializable data class Ledger(
        /** When its newest state was made, as the server says, and when all was last looked up. */
        val made: Long, val at: Long,
        /** Since when that is, or since when this device has tried. */
        val since: Long? = null, val faults: List<Fault>,
        /** Whom nothing can be sent to for now, because the record does not show their key. */
        val late: List<String> = emptyList(),
    ) {
        /** [account], for [Kind.Split]: who sees another one, or me. */
        @Serializable data class Fault(val id: Long, val kind: Kind, val account: String, val read: Boolean)
        @Serializable enum class Kind {
            /** A key under my name that is not mine. */
            @SerialName("own") Own,
            /** A friend's key is not in it. */
            @SerialName("person") Person,
            /** A friend had one key in it, and then another one. One of the two is false. */
            @SerialName("swap") Swap,
            /** It is not the same for everybody. */
            @SerialName("split") Split,
        }
    }
    /** A key that my devices know, and which comparison by me it comes from. 0 if it was only seen. */
    @Serializable data class Told(val person: String, val count: Long)
    @Serializable enum class History {
        @SerialName("ready") Ready,
        /** Another device of mine has yet to pass its key on. */
        @SerialName("waiting") Waiting,
        /** The server shows less than before, or something that is not from my devices. */
        @SerialName("wrong") Wrong,
    }
    @Serializable class Known(
        val friends: List<String>, val mine: String,
        /** Whom each chat between two people is with. */
        val direct: Map<String, String>, val pins: Map<String, String>,
        /** Whose key was compared, in person or by number, and which comparison it was. */
        val sure: Map<String, Long>, val reads: Map<String, Long>, val now: Long, val box: String?, val desk: String?,
        /** The ID of everybody that is shown here, me included. The record says whose each one is. */
        val names: Map<String, String>,
    )

    private val wire = Wire(token)
    private val queue = Dispatchers.IO.limitedParallelism(1)

    /** Lets go of the server, so that whatever is running ends soon. */
    fun stop() = wire.stop()
    val isStopped: Boolean get() = wire.isStopped

    suspend fun begin(key: String, account: String, person: String, device: String) {
        ask<_, Empty>("begin", mapOf("key" to key, "account" to account, "person" to person, "device" to device))
    }
    suspend fun sync(known: Known): State = ask("sync", known)
    suspend fun overview(reads: Map<String, Long>): State = ask("overview", mapOf("reads" to reads))

    @Serializable private class Send(val id: String, val room: String, val with: String?, val kind: String, val text: String, val tried: List<String>, val desk: Boolean)
    /** Safe to repeat with the same id. [with]: the other person, in a chat between two.
     * [tried]: for anything but messages, the ids under which the same was tried before. */
    suspend fun send(id: String, text: String, room: String, with: String?, kind: String = "", tried: List<String> = emptyList(), desk: Boolean = false) {
        ask<_, Empty>("send", Send(id, room, with, kind, text, tried, desk))
    }

    @Serializable private class Held(val held: Boolean)
    /** Keeps a message from going out. False if it has arrived already. */
    suspend fun hold(id: String): Boolean = ask<_, Held>("hold", mapOf("id" to id)).held

    @Serializable private class Create(val room: String, val title: String, val people: List<String>)
    suspend fun create(room: String, title: String, people: List<String>) { ask<_, Empty>("create", Create(room, title, people)) }

    @Serializable private class Changing(val room: String, val add: List<String>, val remove: List<String>)
    suspend fun change(room: String, add: List<String> = emptyList(), remove: List<String> = emptyList()) { ask<_, Empty>("change", Changing(room, add, remove)) }

    /** [kept]: it is all in my history. [handed]: my other devices can read that without this one. */
    @Serializable class Kept(val kept: Boolean, val handed: Boolean)
    @Serializable private class Keep(val mine: String, val now: Long, val box: String?)
    /** Puts everything new into my history. */
    suspend fun keep(mine: String, box: String?): Kept = ask("keep", Keep(mine, now(), box))
    /** Begins a new history with what is on this device, in place of one that cannot be read. */
    suspend fun keepAnew(mine: String) { ask<_, Empty>("keep_anew", mapOf("mine" to mine)) }

    /** I have read these about the public record. */
    suspend fun ledgerRead(ids: List<Long>) { ask<_, Empty>("ledger_read", mapOf("ids" to ids)) }

    suspend fun leave(room: String) { ask<_, Empty>("leave", mapOf("room" to room)) }
    /** Takes what was said in a chat I am no longer in off this device. */
    suspend fun forget(room: String) { ask<_, Empty>("forget", mapOf("room" to room)) }

    @Serializable private class Decide(val room: String, val who: List<String>, val yes: Boolean)
    suspend fun decide(room: String, who: List<String>, yes: Boolean) { ask<_, Empty>("decide", Decide(room, who, yes)) }

    private suspend inline fun <reified Input, reified Output> ask(op: String, input: Input): Output {
        val request = request(path, op, input)
        // Whoever asked may no longer wait, but what was begun is brought to its end.
        val answer = withContext(NonCancellable) { withContext(queue) { Native.talk(request, wire)?.decodeToString() } } ?: throw TalkError("trouble")
        val problem: JsonObject? = maybe { plain.parseToJsonElement(answer).jsonObject.takeIf { it["error"] is JsonPrimitive } }
        if (problem != null) {
            if (wire.isStopped) stopped()
            when (val word = problem.text("error")) {
                "server" -> {
                    val status = (problem["status"] as? JsonPrimitive)?.intOrNull ?: 0
                    throw ApiError(status, if (status == 0) NO_CONNECTION else problem.text("said").ifEmpty { "うまくいきませんでした（$status）" })
                }
                "unreadable" -> throw KeyError("unreadable")
                "closed" -> stopped()
                "storage" -> throw KeyError("vault")
                else -> throw TalkError(word)
            }
        }
        return try { snake.decodeFromString<Output>(answer) } catch (_: IllegalArgumentException) { throw TalkError("trouble") }
    }
}
