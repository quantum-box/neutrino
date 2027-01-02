package dev.musubi.app

import android.content.Context
import android.content.SharedPreferences
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.AtomicFile
import java.io.File
import java.security.KeyStore
import java.security.SecureRandom
import java.util.concurrent.ConcurrentHashMap
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlinx.serialization.Serializable

/** Where this app keeps things. Nothing of it goes into backups: an old copy would make every newer list look wrong. */
object Place {
    lateinit var context: Context
        private set
    val folder: File get() = context.noBackupFilesDir
    lateinit var settings: SharedPreferences
        private set

    fun begin(context: Context) {
        this.context = context.applicationContext
        settings = this.context.getSharedPreferences("settings", Context.MODE_PRIVATE)
    }

    /** On disk when this returns. */
    fun set(name: String, value: Boolean) { settings.edit().putBoolean(name, value).commit() }
    fun set(name: String, value: String?) { settings.edit().putString(name, value).commit() }
    fun forget(name: String) { settings.edit().remove(name).commit() }
    fun isSet(name: String): Boolean = settings.getBoolean(name, false)
}

fun File.replace(bytes: ByteArray) {
    parentFile?.mkdirs()
    val file = AtomicFile(this)
    val out = file.startWrite()
    try { out.write(bytes); file.finishWrite(out) } catch (e: Exception) { file.failWrite(out); throw e }
    // finishWrite only logs when it could not finish.
    if (!file.readFully().contentEquals(bytes)) throw java.io.IOException("not written")
}

/** Small secrets, each in a file of its own, sealed with a key that never leaves the phone's key store. */
object Secrets {
    private const val ALIAS = "secrets"
    private val folder: File get() = File(Place.folder, "secrets")
    /** Opened already. The key store takes its time. */
    private val open = ConcurrentHashMap<String, ByteArray>()
    private var key: SecretKey? = null

    @Synchronized private fun key(): SecretKey = key ?: run {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        // Throws if the store cannot be asked right now, unlike containsAlias, which then says no.
        (store.getKey(ALIAS, null) as? SecretKey ?: run {
            // Only a key that is surely gone may be replaced. Before Android 12, nothing could also mean trouble.
            if (Build.VERSION.SDK_INT < 31 && !folder.list().isNullOrEmpty()) throw KeyError("keychain")
            // Without its key, whatever was sealed is noise.
            folder.deleteRecursively()
            KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").apply {
                init(KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                    .setKeySize(256).setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build())
            }.generateKey()
        }).also { key = it }
    }

    private fun file(name: String) = File(folder, name.toByteArray().joinToString("") { "%02x".format(it) })

    /** Nothing only if there is surely nothing. */
    private fun read(name: String): ByteArray? {
        open[name]?.let { return it }
        try {
            val key = key()
            val file = AtomicFile(file(name))
            val sealed = try { file.readFully() } catch (e: java.io.FileNotFoundException) { if (file(name).exists()) throw e else return null }
            val cipher = Cipher.getInstance("AES/GCM/NoPadding").apply {
                init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, sealed, 0, 12))
                // One secret cannot stand in for another.
                updateAAD(name.toByteArray())
            }
            return cipher.doFinal(sealed, 12, sealed.size - 12).also { open[name] = it }
        } catch (e: KeyError) { throw e } catch (e: Exception) { throw KeyError("keychain") }
    }

    private fun write(name: String, data: ByteArray?) {
        try {
            if (data == null) {
                open.remove(name)
                AtomicFile(file(name)).delete()
                if (file(name).exists()) throw KeyError("keychain")
                return
            }
            val cipher = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, key()); updateAAD(name.toByteArray()) }
            file(name).replace(cipher.iv + cipher.doFinal(data))
            open[name] = data
        } catch (e: KeyError) { throw e } catch (e: Exception) { open.remove(name); throw KeyError("keychain") }
    }

    private inline fun <reified T> certain(name: String): T? = read(name)?.let { try { plain.decodeFromString<T>(it.decodeToString()) } catch (_: IllegalArgumentException) { throw KeyError("keychain") } }
    private inline fun <reified T> put(name: String, item: T?) = write(name, item?.let { plain.encodeToString<T>(it).toByteArray() })

    fun certainSession(): Session? = certain("session")
    /** Who is signed in here. One item, so that its parts cannot come apart. */
    var session: Session?
        get() = maybe { certainSession() }
        set(new) { maybe { put("session", new) } }

    fun certainDevice(account: String): Keys.Device? = certain("device:$account")
    /** This device's key for an account. It never leaves the device. */
    fun device(account: String): Keys.Device? = maybe { certainDevice(account) }
    fun save(device: Keys.Device?, account: String) = put("device:$account", device)

    fun certainLast(): User? = certain("last")
    /** Who was signed in when the server ended it, to notice if it leads somewhere else next time. */
    var last: User?
        get() = maybe { certainLast() }
        set(new) { maybe { put("last", new) } }

    /** What opens the vault. */
    fun lock(account: String): Vault.Lock? = certain("vault:$account")
    fun save(lock: Vault.Lock, account: String) = put("vault:$account", lock)
    fun forgetLock(account: String) { maybe { write("vault:$account", null) } }

    /** A sign-in that is going on in the browser. */
    var member: Member.Begun?
        get() = maybe { certain("member") }
        set(new) = put("member", new)

    /** The address of the Google account that leads to this one. The server does not know it. */
    fun email(account: String): String? = maybe { certain("email:$account") }
    fun saveEmail(email: String?, account: String) { maybe { put("email:$account", email) } }

    /** Opens what the server puts into notifications for this device. */
    fun noteKey(create: Boolean = false): ByteArray? = read("notes") ?: if (create) ByteArray(32).also { SecureRandom().nextBytes(it); write("notes", it) } else null
    fun forgetNoteKey() { maybe { write("notes", null) } }

    /** Not among the codes: it opens nothing until the wait is over. */
    fun start(account: String): NewStart? = maybe { certain("start:$account") }
    fun save(start: NewStart?, account: String) = put("start:$account", start)

    @Serializable private class Before(val devices: List<Keys.Device>)
    /** The keys this device had before the server showed lists that do not follow from the known one.
     * Kept until the owner confirms such a list, in case it was made up. */
    fun before(account: String): List<Keys.Device> = maybe { certain<Before>("before:$account") }?.devices ?: emptyList()
    fun saveBefore(devices: List<Keys.Device>, account: String) = put("before:$account", if (devices.isEmpty()) null else Before(devices))

    @Serializable private class Codes(val codes: List<String>)
    /** Recovery codes that may be the current one, newest first. Only on this phone, unlike on Apple devices. */
    fun codes(account: String): List<String> = maybe { certain<Codes>("recovery:$account") }?.codes ?: emptyList()
    fun saveCodes(codes: List<String>, account: String) = put("recovery:$account", Codes(codes))
    fun forgetCodes(account: String) { maybe { write("recovery:$account", null) } }
}
