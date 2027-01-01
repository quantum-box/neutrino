package dev.musubi.app

import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonObject

/** What the server tells this device in a notification, which passes Google sealed. */
@Serializable data class Note(val kind: Kind, val room: String, /** The place in the room. */ val n: Long) {
    @Serializable enum class Kind { @SerialName("message") Message, @SerialName("read") Read }

    companion object {
        fun open(sealed: String, key: ByteArray): Note? = maybe {
            val all = Base64.getDecoder().decode(sealed)
            val cipher = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.DECRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(128, all, 0, 12)) }
            // Not the reader that puts a value it knows in place of one that it does not.
            strict.decodeFromString<Note>(cipher.doFinal(all, 12, all.size - 12).decodeToString())
        }
        private val strict = Json { ignoreUnknownKeys = true }
    }
}

/** Finds out what a notification is about, beside the app or without it. */
class Glance(private val session: Session) {
    sealed interface Answer {
        /** [group]: the name of the chat, if it is one of several people. */
        data class Words(val who: String, val group: String?, val body: String, val at: Long, val call: CallLine? = null, /** Somebody calls at this moment. */ val rings: Boolean = false) : Answer
        /** I have read it already. */
        data object Known : Answer
        /** Something came, and that is all there is to say. */
        data object Nothing : Answer
    }

    private val wire = Wire(session.token, 6)

    /** Lets go of the server. [read] returns soon after. */
    fun stop() = wire.stop()

    @Serializable private class Input(val key: String, val known: List<String>, val room: String, val n: Long, val seconds: Int)
    @Serializable private class Read(val message: Message? = null, val title: String? = null, val home: String? = null)

    private fun look(lock: Vault.Lock, note: Note): Read? = maybe {
        val said = Native.talk(request(Vault.path(lock), "glance", Input(lock.key, lock.stamps, note.room, note.n, 6)), wire)?.decodeToString() ?: return null
        if (Json.parseToJsonElement(said).jsonObject["error"] is JsonPrimitive) null else snake.decodeFromString<Read>(said)
    }

    fun read(note: Note): Answer {
        val account = session.user.id
        val lock = maybe { Secrets.lock(account) } ?: return Answer.Nothing
        // The second time, if the app was just opening its file.
        val found = look(lock, note) ?: (if (wire.isStopped) null else maybe { Secrets.lock(account) }?.takeIf { it != lock }?.let { look(it, note) }) ?: return Answer.Nothing
        val home = found.home?.let { maybe { plain.decodeFromString<Home>(it) } }?.takeIf { it.me.id == account } ?: return Answer.Nothing
        return words(note, found.message, found.title, home)
    }

    companion object {
        fun words(note: Note, message: Message?, title: String?, home: Home, now: Long = now()): Answer {
            val room = home.rooms.firstOrNull { it.id == note.room }
            if (room != null && (room.reads[home.me.id] ?: 0L) >= note.n) return Answer.Known
            // Names only for people and chats that the app has shown and does not doubt.
            if (message == null || room == null || message.seq != note.n || message.senderId in home.doubtful.orEmpty() || room.id in home.doubtful.orEmpty()) return Answer.Nothing
            val isGroup = room.kind == "group"
            val sender = (home.friends + room.members + if (isGroup) home.seen.orEmpty() else emptyList()).firstOrNull { it.id == message.senderId } ?: return Answer.Nothing
            var body = message.card?.let { (if (it.isPlan) "予定: " else "投票: ") + it.title } ?: if (message.photo != null) "写真" else message.sticker?.let { message.stickerWords } ?: message.call?.text(false) ?: message.body
            if (body.isEmpty()) return Answer.Nothing
            // The server can hold a notification back, so an old message must not look like a new one.
            if (now - message.createdAt > 3_600_000) body = "（${message.createdAt.day} ${message.createdAt.clock}）$body"
            return Answer.Words(sender.name, if (isGroup) title?.ifEmpty { null } ?: room.name(home.me.id) else null, body.take(1000), message.createdAt, message.call,
                rings = message.call != null && message.call.how == null && now - message.createdAt < 45_000)
        }
    }
}
