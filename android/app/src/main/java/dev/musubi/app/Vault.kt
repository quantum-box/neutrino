package dev.musubi.app

import android.util.Base64
import java.io.File
import java.security.SecureRandom
import java.util.UUID
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.encodeToJsonElement
import kotlinx.serialization.json.jsonObject

/** One request for the library: what to do with the file at [path]. */
inline fun <reified Input> request(path: String, op: String, input: Input): ByteArray =
    JsonObject(plain.encodeToJsonElement(input).jsonObject + mapOf("path" to JsonPrimitive(path), "op" to JsonPrimitive(op))).toString().toByteArray()

/** The encrypted file with everything this device keeps about one account. What is in there is
 * safe from being killed at any moment. It stays out of backups, and its key never leaves the device. */
class Vault private constructor(val account: String, lock: Lock) {
    @Serializable class State(val found: Found, val home: String? = null, val outgoing: List<Outgoing>, val drafts: Map<String, String>,
                              val plans: Map<String, List<Card>>, val tasks: Map<String, List<UserTask>>, val ledger: Talk.Ledger? = null)
    @Serializable enum class Found { @SerialName("new") New, @SerialName("same") Same, @SerialName("restored") Restored }
    class Opened(val vault: Vault, val state: State, /** There was a file that is gone or could not be read completely. */ val damaged: Boolean)

    /** A photo for the server, and what the chat is told about it. */
    class Sealed(val photo: Photo, val data: ByteArray)

    /** Outside the file: what opens it, and the marks by which an old copy is noticed. */
    @Serializable data class Lock(val key: String, val stamps: List<String>, /** Every file has a name of its own. */ val file: String,
                                  /** A damaged one that is still to be read. */ val broken: String? = null)

    val path: String = path(lock)
    /** Damage was found while in use. The file is set aside then, and opening again starts a new one. */
    private val damage = AtomicBoolean(false)
    val isDamaged: Boolean get() = damage.get()

    companion object {
        private val folder: File get() = File(Place.folder, "vault")
        fun path(lock: Lock): String = File(folder, lock.file).path
        private fun files(account: String): List<File> = folder.listFiles { f -> f.name.startsWith("$account.") }?.toList() ?: emptyList()
        private fun fresh(account: String) = "$account.${UUID.randomUUID()}.db"

        fun open(account: String): Opened {
            if (!folder.isDirectory && !folder.mkdirs()) throw KeyError("vault")
            // Throws if the key store cannot be asked right now. Only a key that is surely gone may be replaced.
            Secrets.lock(account)?.let { lock ->
                try { return Vault(account, lock).open(lock) } catch (e: KeyError) {
                    if (e.word != "unreadable") throw e
                    val next = setAside(account, lock)
                    return Vault(account, next).open(next)
                }
            }
            // Without its key, a file is noise.
            val damaged = files(account).isNotEmpty()
            remove(account)
            val key = ByteArray(32).also { SecureRandom().nextBytes(it) }.joinToString("") { "%02x".format(it) }
            val lock = Lock(key, emptyList(), fresh(account))
            val new = Vault(account, lock).open(lock)
            return Opened(new.vault, new.state, damaged)
        }

        /** Keeps a damaged file for the next opening, which takes over what it can. */
        private fun setAside(account: String, lock: Lock): Lock = lock.copy(broken = lock.file, file = fresh(account)).also { Secrets.save(it, account) }

        private fun remove(account: String, but: String? = null) { for (f in files(account)) if (but == null || !f.name.startsWith(but)) f.delete() }

        /** The person is done with this account here. */
        fun erase(account: String) {
            // Without the key, whatever is left of the file is noise.
            Secrets.forgetLock(account)
            remove(account)
        }

        /** [kept]: the account before a new beginning. Its code may still turn up. */
        fun eraseOthers(account: String, kept: String?) {
            for (other in folder.list().orEmpty().map { it.substringBefore('.') }.toSet()) if (other != account && other != kept) erase(other)
        }

        // Photos. These need no file.
        @Serializable private class ToSeal(val jpeg: String, val w: Int, val h: Int)
        @Serializable private class IsSealed(val photo: Photo, val sealed: String)
        @Serializable private class IsOpen(val jpeg: String)

        fun seal(jpeg: ByteArray, width: Int, height: Int): Sealed =
            call<_, IsSealed>("", "seal_photo", ToSeal(jpeg.base64, width, height)).let { Sealed(it.photo, Base64.decode(it.sealed, Base64.DEFAULT)) }
        /** Throws unless it is the very photo that the message means. */
        fun open(photo: Photo, sealed: ByteArray): ByteArray = Base64.decode(call<_, IsOpen>("", "open_photo", IsSealed(photo, sealed.base64)).jpeg, Base64.DEFAULT)
        private val ByteArray.base64: String get() = Base64.encodeToString(this, Base64.NO_WRAP)

        private inline fun <reified Input, reified Output> call(path: String, op: String, input: Input): Output {
            val answer = Native.vault(request(path, op, input))?.decodeToString() ?: throw KeyError("vault")
            val word = maybe { (Json.parseToJsonElement(answer).jsonObject["error"] as? JsonPrimitive)?.content }
            if (word != null) throw KeyError(if (word == "unreadable") "unreadable" else "vault")
            return try { snake.decodeFromString<Output>(answer) } catch (_: IllegalArgumentException) { throw KeyError("vault") }
        }
    }

    @Serializable private class Open(val key: String, val known: List<String>, val next: String, val broken: String?)

    private fun open(lock: Lock): Opened {
        // Both marks are kept while the file changes from one to the other. A second one is left
        // from a time when that did not finish.
        val next = if (lock.stamps.size > 1) lock.stamps.last() else UUID.randomUUID().toString()
        Secrets.save(lock.copy(stamps = lock.stamps - next + next), account)
        val broken = lock.broken?.let { File(folder, it) }?.takeIf { it.exists() }
        val state: State = ask("open", Open(lock.key, lock.stamps, next, broken?.path))
        Secrets.save(lock.copy(stamps = listOf(next), broken = null), account)
        remove(account, File(path).name)
        return Opened(this, state, broken != null || state.found == Found.New && lock.stamps.isNotEmpty())
    }

    fun close() { maybe { ask<Empty, Empty>("close", Empty()) } }

    // What is in it

    @Serializable class Page(val messages: List<Message>, val more: Boolean)
    @Serializable private class PageOf(val room: String, val limit: Int, val from: Long?)
    /** [from]: at least everything from this place on. */
    fun page(room: String, limit: Int, from: Long? = null): Page = ask("page", PageOf(room, limit, from))

    @Serializable private class Search(val words: String, val without: List<String>, val limit: Int)
    @Serializable private class Hits(val hits: List<Hit>)
    /** The newest texts with all of these words. */
    fun search(words: String, without: List<String>): List<Hit> = ask<_, Hits>("search", Search(words, without, 100)).hits

    fun keep(home: Home) { ask<_, Empty>("keep_home", mapOf("home" to plain.encodeToString(home))) }

    @Serializable private class New(val id: String, val room: String, val body: String, val at: Long, val kind: String)
    fun queue(item: Outgoing) { ask<_, Empty>("queue", New(item.id, item.roomId, item.body, item.createdAt, item.kind)) }
    fun hold(id: String) { ask<_, Empty>("hold", mapOf("id" to id)) }
    @Serializable private class Renew(val id: String, val new: String, val at: Long)
    /** To send it after all. The old id may still arrive, so it goes out under a new one. */
    fun renew(id: String, new: String, at: Long) { ask<_, Empty>("renew", Renew(id, new, at)) }
    @Serializable private class Waiting(val outgoing: List<Outgoing>)
    fun outgoing(): List<Outgoing> = ask<_, Waiting>("outgoing", Empty()).outgoing
    fun discard(id: String) { ask<_, Empty>("discard", mapOf("id" to id)) }
    fun draft(text: String, room: String) { ask<_, Empty>("draft", mapOf("room" to room, "text" to text)) }

    @Serializable private class Stickers(val stickers: List<OwnSticker>)
    @Serializable private class OfSticker(val id: String, val plain: Boolean)
    @Serializable private class StickerPicture(val picture: String? = null)
    @Serializable private class NewSticker(val id: String, val title: String, val picture: String, val plain: String?, val at: Long)
    fun stickers(): List<OwnSticker> = ask<_, Stickers>("stickers", Empty()).stickers
    /** [plain]: without the words, if that is known. */
    fun sticker(id: String, plain: Boolean): ByteArray? = ask<_, StickerPicture>("sticker", OfSticker(id, plain)).picture?.let { Base64.decode(it, Base64.DEFAULT) }
    /** The same picture again takes its own place. */
    fun keepSticker(title: String, picture: ByteArray, plain: ByteArray?) {
        val id = java.security.MessageDigest.getInstance("SHA-256").digest(picture).joinToString("") { "%02x".format(it) }
        ask<_, Empty>("keep_sticker", NewSticker(id, title, picture.base64, plain?.base64, now()))
    }
    fun dropSticker(id: String) { ask<_, Empty>("drop_sticker", mapOf("id" to id)) }

    enum class Work { Talk, Set }
    @Serializable private class StickerWork(val text: String? = null)
    @Serializable private class NewStickerWork(val name: String, val text: String?)
    /** What [StickerMaker] and [StickerSet] write about themselves. */
    fun stickerWork(of: Work): String? = ask<_, StickerWork>("sticker_work", mapOf("name" to of.name.lowercase())).text
    fun keepStickerWork(of: Work, text: String?) { ask<_, Empty>("keep_sticker_work", NewStickerWork(of.name.lowercase(), text)) }

    /** The encrypted chats in this file. */
    suspend fun talk(token: String?, person: String, device: String): Talk {
        val lock = Secrets.lock(account) ?: throw KeyError("vault")
        return Talk(path, token).also { it.begin(lock.key, account, person, device) }
    }

    /** Something that uses this file could not read it. */
    fun isUnreadable() {
        if (damage.getAndSet(true)) return
        close()
        // If this fails, the next opening finds the damage again.
        maybe { Secrets.lock(account)?.let { if (File(folder, it.file).path == path) setAside(account, it) } }
    }

    private inline fun <reified Input, reified Output> ask(op: String, input: Input): Output =
        try { call(path, op, input) } catch (e: KeyError) {
            if (e.word == "unreadable" && op != "open") isUnreadable()
            throw e
        }
}
