package dev.musubi.app

import java.io.File
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.encodeToJsonElement
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

/** What went wrong in the key library, in its own words. */
class KeyError(val word: String) : Trouble(when (word) {
    "bad_code" -> "復元コードに書きまちがいがあります。もう一度確かめてください。"
    "wrong_code" -> "この復元コードは、今のアカウントのものではありません。作り直した新しいコードがないか確かめてください。"
    "needs_code" -> "ログイン方法を変えるには、復元コードが必要です。"
    "vault", "unreadable" -> "この端末に保存できませんでした。空き容量を確かめてください。"
    "nothing_left" -> "このコードで開ける会話の控えが、サーバーにありません。"
    "not_listed" -> "この端末は、まだ許可されていません。"
    "changed", "old", "split", "bad_list" -> "サーバーから届いた端末の情報が、前と食い違っています。安全のため、操作を止めました。"
    else -> "鍵の処理ができませんでした。"
})

/** My own list with what this device remembers of it, or anyone else's. */
@Serializable class Listed(val list: String, val pin: Pin, val fingerprint: String, val active: List<String>, val removed: List<String>) {
    /** Short enough to read out on the phone, long enough that nobody can make a key to match it. */
    val number: String get() = fingerprint.take(32).chunked(8).joinToString(" ") { ((it.toLongOrNull(16) ?: 0L) % 100_000).toString().padStart(5, '0') }
}

/** Remembered about each person, to notice when the server shows another key or an older list. */
@Serializable data class Pin(val person: String, val version: Long, val mark: String)

/** [box]: where others can leave something that only the code opens. [swap]: set when it replaces an
 * older package. Only the person's key can sign for that. */
@Serializable class Recovery(val code: String, val sealed: String, val box: String, val swap: Swap? = null) {
    @Serializable class Swap(val sealed: String, val old: String, val signature: String, val box: String)
}

/** A new account that has been asked for, in place of one that is lost. Kept until the server has it, because it cannot be made twice. */
@Serializable class NewStart(val account: String, val device: String, val list: String, val pin: Pin, val recovery: Recovery)

/** The Rust library that the server uses too. Nothing here is kept: every call gets what it needs. */
object Keys {
    @Serializable data class Device(val secret: String, val public: String)

    private fun json(value: Any?): JsonElement = when (value) {
        null -> JsonNull
        is JsonElement -> value
        is String -> JsonPrimitive(value)
        is Number -> JsonPrimitive(value)
        is Pin -> plain.encodeToJsonElement(value)
        is List<*> -> plain.encodeToJsonElement(value.map { it as String })
        else -> throw KeyError("")
    }

    private fun ask(op: String, vararg fields: Pair<String, Any?>): JsonObject {
        val request = JsonObject((fields.toList() + ("op" to op)).filter { it.second != null }.associate { (k, v) -> k to json(v) })
        val answer = Native.keys(request.toString().toByteArray()) ?: throw KeyError("")
        val reply = maybe { plain.parseToJsonElement(answer.decodeToString()).jsonObject } ?: throw KeyError("")
        reply.text("error")?.let { throw KeyError(it) }
        return reply
    }

    private fun JsonObject.text(key: String): String? = (this[key] as? JsonPrimitive)?.contentOrNull
    private fun JsonObject.need(key: String): String = text(key) ?: throw KeyError("")
    private fun listed(answer: JsonElement?): Listed = maybe { plain.decodeFromJsonElement<Listed>(answer!!) } ?: throw KeyError("")

    private fun recovery(answer: JsonObject?): Recovery {
        if (answer == null) throw KeyError("")
        val (sealed, box) = answer.need("sealed") to answer.need("box")
        val (old, signature) = answer.text("old") to answer.text("signature")
        return Recovery(answer.need("code"), sealed, box, if (old != null && signature != null) Recovery.Swap(sealed, old, signature, box) else null)
    }

    fun newDevice(): Device = ask("device").let { Device(it.need("secret"), it.need("public")) }

    fun newPerson(account: String, device: Device): Pair<Listed, Recovery> {
        val a = ask("person", "account" to account, "device" to device.secret)
        return listed(a["mine"]) to recovery(a["recovery"] as? JsonObject)
    }

    fun signature(device: Device, ticket: String): String = ask("sign_in", "device" to device.secret, "ticket" to ticket).need("signature")

    fun check(account: String, list: String, pin: Pin?): Listed = listed(ask("check", "account" to account, "list" to list, "pin" to pin))

    fun change(account: String, list: String, pin: Pin?, by: Device, add: List<String> = emptyList(), remove: List<String> = emptyList()): Listed =
        listed(ask("change", "account" to account, "list" to list, "pin" to pin, "device" to by.secret, "add" to add, "remove" to remove))

    /** Also returns what was left for the code, now sealed for this device. */
    fun recover(account: String, now: MyKeys, pin: Pin?, device: Device, code: String): Pair<Listed, String?> {
        val parcel = now.codeParcel?.let { maybe { plain.parseToJsonElement(it) } }
        val a = ask("recover", "account" to account, "list" to now.list, "pin" to pin, "device" to device.secret, "code" to code, "sealed" to now.sealed, "parcel" to parcel)
        return listed(a) to (a["parcel"] as? JsonObject)?.toString()
    }

    /** The key of my history, left for the code, now sealed for this device. */
    fun passOn(account: String, now: MyKeys, pin: Pin?, device: Device, code: String): String {
        val parcel = now.codeParcel?.let { maybe { plain.parseToJsonElement(it) } } ?: throw KeyError("nothing_left")
        val a = ask("pass_on", "account" to account, "list" to now.list, "pin" to pin, "device" to device.secret, "code" to code, "parcel" to parcel)
        return (a["parcel"] as? JsonObject)?.toString() ?: throw KeyError("nothing_left")
    }

    /** [atLeast]: the number of the newest box this device knows of. The server may say a higher one,
     * made on another device just now, but not so high that no number is left after it. */
    fun newCode(account: String, now: MyKeys, pin: Pin?, by: Device, code: String, atLeast: Long): Recovery =
        recovery(ask("new_code", "account" to account, "list" to now.list, "pin" to pin, "code" to code, "sealed" to now.sealed, "device" to by.secret,
            "n" to maxOf(minOf(now.codeN, atLeast + 100_000), atLeast)))

    /** For a code from before there were boxes. */
    fun firstBox(account: String, now: MyKeys, pin: Pin?, by: Device, code: String): String =
        ask("box", "account" to account, "list" to now.list, "pin" to pin, "code" to code, "sealed" to now.sealed, "device" to by.secret).need("box")

    /** What the server finds the account by. It does not tell the code. */
    fun finder(code: String): String = ask("finder", "code" to code).need("finder")

    /** Allows this ticket's number to take the place of the old one. */
    fun swapLogin(account: String, list: String, pin: Pin?, code: String, sealed: String, ticket: String): String =
        ask("swap_login", "account" to account, "list" to list, "pin" to pin, "code" to code, "sealed" to sealed, "ticket" to ticket).need("signature")

    class Bot(val id: String, val list: Listed, val greeting: String)
    /** Reads the code on a bot's screen. The greeting tells the bot who I am, and only it can open that. */
    fun bot(code: String, account: String, person: String): Bot {
        val a = ask("bot", "code" to code, "account" to account, "person" to person)
        return Bot(a.need("account"), listed(a["mine"]), a.need("greeting"))
    }

    /** The code as it should be written, if it opens the package. */
    fun tryCode(account: String, list: String, pin: Pin?, code: String, sealed: String): String =
        ask("try_code", "account" to account, "list" to list, "pin" to pin, "code" to code, "sealed" to sealed).text("code") ?: code
}

/** A device's own code, shown on a device that waits to be let in. A link, so that the camera of
 * a phone can read it too. It only leads to the question whether to add that device. */
object DeviceCode {
    private val form = Regex("(?:musubi-device:|https?://[^/\\s?#]+/d#)([0-9a-f]{64})")
    fun text(key: String): String = "${Api.base}/d#$key"
    fun key(text: String): String? = form.matchEntire(text.trim())?.groupValues?.get(1)
}

/** The code that a bot shows until somebody has added it, alone or in a link. The secret in it is
 * behind the #, which never reaches the server. */
object BotCode {
    private val form = Regex("(?:MUSUBI-BOT:|HTTPS?://[^/?#]+/B#)([0-9A-F]{320})")
    fun find(text: String): String? = text.filterNot { it.isWhitespace() }.uppercase().let(form::matchEntire)?.let { "MUSUBI-BOT:${it.groupValues[1]}" }
}

/** A device or a bot whose link opened the app. Nothing is added before the owner agrees. */
sealed interface OpenedCode {
    data class Device(val key: String) : OpenedCode
    data class Bot(val code: String) : OpenedCode

    companion object {
        fun find(text: String): OpenedCode? = DeviceCode.key(text)?.let(::Device) ?: BotCode.find(text)?.let(::Bot)
    }
}

/** What this device knows about people and chats, in one file per account. */
class People(private val account: String = "") {
    /** The ID never changes. A second person with the same one is somebody else.
     * The name is what chats show, so another one has to be confirmed. */
    @Serializable data class Known(val pin: Pin, val met: Boolean = false, val handle: String? = null, val name: String? = null, val compared: Long? = null) {
        /** Which comparison by the owner this key comes from, on whatever device. 0 if they never
         * looked at it, on the other screen or by its number. */
        val count: Long get() = compared ?: if (met) 1 else 0
    }

    @Serializable private data class Saved(
        val account: String,
        val known: Map<String, Known> = emptyMap(),
        /** Whom each chat between two people is with, to notice when the server says otherwise. */
        val rooms: Map<String, List<String>> = emptyMap(),
        /** The room for me and the AI. An account has only one, ever, so the server cannot name another
         * one later, nor say that this one is a chat with somebody. */
        val desk: String? = null,
        /** Friends that became so by something I did here. The server's word alone is not enough to let
         * somebody bring me into groups without asking. */
        val chosen: Set<String> = emptySet(),
        /** By which ID I looked for somebody or let them in. The server must not call them otherwise later. */
        val shown: Map<String, String> = emptyMap(),
        /** The keys that my devices know together. It outlives a start, so it is there before the server is. */
        val told: Map<String, Talk.Told>? = null,
        /** People whose record was lost here, until they are confirmed again. */
        val unsure: Set<String> = emptySet(),
        /** The file was damaged once, so someone without a record may be someone I knew. */
        val lost: Boolean = false,
        /** The newest box for my recovery code. Whatever the server shows, nothing goes into an older one. */
        val box: String? = null,
        /** The number of the newest box that this device has checked, whoever made it. */
        val boxSeen: Long = 0,
    )

    private var now = Saved(account)
    /** The file was there but could not be read. */
    var damaged = false
        private set
    val known get() = now.known
    val rooms get() = now.rooms
    val desk get() = now.desk
    val chosen get() = now.chosen
    val told get() = now.told
    val unsure get() = now.unsure
    val lost get() = now.lost
    val box get() = now.box

    private val file = File(Place.folder, "people/$account.json")

    init {
        if (account.isNotEmpty() && (file.exists() || File(file.path + ".bak").exists())) {
            val saved = maybe { plain.decodeFromString<Saved>(android.util.AtomicFile(file).readFully().decodeToString()) }
            if (saved?.account == account) now = saved else damaged = true
        }
    }

    private fun save(new: Saved) {
        now = new
        if (account.isEmpty()) throw KeyError("")
        try { file.replace(plain.encodeToString(new).toByteArray()) } catch (_: java.io.IOException) { throw KeyError("vault") }
    }

    operator fun get(id: String): Known? = now.known[id]

    @Serializable private class Box(val n: Long)
    val boxNumber: Long get() = maxOf(box?.let { maybe { plain.decodeFromString<Box>(it).n } } ?: 0L, now.boxSeen)
    fun saw(number: Long) { if (number > now.boxSeen) save(now.copy(boxSeen = number)) }
    fun rememberBox(new: String) = save(now.copy(box = new))

    /** The ID by which I know them, whatever the server says now. */
    fun handleOf(id: String): String? = known[id]?.handle ?: now.shown[id]

    /** Before the server is asked to bring us together. */
    fun show(user: User) { if (handleOf(user.id) == null) save(now.copy(shown = now.shown + (user.id to user.handle))) }

    /** True if this ID belongs to someone else I know, or this person had another one. */
    fun contradicts(id: String, handle: String): Boolean {
        handleOf(id)?.let { if (it != handle) return true }
        return known.any { it.key != id && it.value.handle == handle }
    }

    /** Only something the owner did or read [settles] a doubt, never news from the server. */
    fun remember(id: String, pin: Pin, met: Boolean? = null, compared: Boolean = false, user: User? = null, name: String? = null, settles: Boolean = false) {
        val old = known[id]
        var new = old ?: Known(pin)
        val count = new.count
        // Having met them says nothing about a different key.
        if (new.pin.person != pin.person) new = new.copy(met = false, compared = null)
        new = new.copy(pin = pin)
        if (met != null) new = new.copy(met = met)
        // The last comparison counts everywhere, also one that goes back to a key from before.
        if ((compared || met == true) && (new.count == 0L || told?.get(id)?.let { it.count >= new.count && it.person != pin.person } == true)) {
            val last = maxOf(count, told?.get(id)?.count ?: 0L)
            new = new.copy(compared = if (last == Long.MAX_VALUE) last else last + 1)
        }
        if (user != null) new = new.copy(handle = user.handle, name = user.name)
        if (name != null) new = new.copy(name = name)
        if (new == old && !(settles && id in unsure)) return
        save(now.copy(known = known + (id to new), unsure = if (settles) unsure - id else unsure))
    }

    fun rememberRoom(room: String, members: List<String>) { if (rooms[room] != members) save(now.copy(rooms = rooms + (room to members))) }
    fun rememberDesk(room: String) { if (desk != room) save(now.copy(desk = room)) }

    fun choose(ids: Collection<String>, yes: Boolean = true) {
        val new = if (yes) chosen + ids else chosen - ids.toSet()
        if (new != chosen) save(now.copy(chosen = new))
    }

    /** The owner of this ID has shown their own screen. Whoever else was listed with it is in
     * doubt, and returned. */
    fun free(handle: String, id: String): List<String> {
        val others = known.filter { it.key != id && it.value.handle == handle }.keys.toList()
        save(now.copy(known = known.mapValues { (k, v) -> if (k in others) v.copy(handle = null) else v }, shown = now.shown - others.toSet(), unsure = unsure + others))
        return others
    }

    /** My other devices know these keys. This one may have had to take the server's word at first.
     * Returns whom it was told something else about. */
    fun compare(new: Map<String, Talk.Told>): List<String> {
        val wrong = new.filter { (id, key) -> known[id]?.let { id !in unsure && it.pin.person != key.person && key.count >= it.count } == true }.keys.toList()
        val all = (told ?: emptyMap()) + new
        if (wrong.isNotEmpty() || all != told) save(now.copy(unsure = unsure + wrong, told = all))
        return wrong
    }

    /** Goes on after a damaged file: these people have to be confirmed again. */
    fun startAgain(unsure: Set<String>) {
        save(now.copy(lost = true, unsure = unsure - known.keys))
        damaged = false
    }
}
