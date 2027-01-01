package dev.musubi.app

import android.content.ActivityNotFoundException
import android.net.Uri
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.security.MessageDigest
import java.security.SecureRandom
import kotlinx.serialization.Serializable

/** Signing in and leaving on Tachyon's own pages, in a browser that covers the app. The link back
 * into the app is worth nothing without a secret that never left it. */
object Member {
    /** What is needed when the browser comes back, perhaps to an app that was ended meanwhile. */
    @Serializable class Begun(val verifier: String, val adding: Boolean, val until: Long)

    /** Where the browser came back to after signing in, until somebody takes it. */
    var back: Uri? by mutableStateOf(null)
    /** Counts how often the page for leaving was closed. */
    var closed by mutableIntStateOf(0)
        private set
    private var leaving = false

    /** A link into the app. Any app and any page can send one. */
    fun take(link: Uri) {
        if (link.scheme != "musubi" || link.host != "member") return
        if (link.getQueryParameter("account") != null) closed++ else back = link
    }

    /** The browser is gone. Those that cannot hand the link over say so even though it comes: see [take]. */
    fun ended(link: Uri?) {
        if (link != null) take(link) else if (leaving) closed++
        leaving = false
    }

    /** [adding]: to the account that is signed in here, not to sign in with. */
    suspend fun begin(adding: Boolean) {
        val verifier = hex(ByteArray(32).also { SecureRandom().nextBytes(it) })
        val challenge = hex(MessageDigest.getInstance("SHA-256").digest(verifier.toByteArray()))
        val page: Map<String, String> = Api.call("POST", "/v1/member/start", null, mapOf("challenge" to challenge))
        back = null
        Secrets.member = Begun(verifier, adding, now() + 15 * 60_000)
        open(page["url"])
    }

    /** What the sign-in came to, or nothing if it was begun for something else. */
    suspend fun finish(link: Uri, adding: Boolean): Ticket? {
        val begun = Secrets.member?.takeIf { it.until > now() } ?: throw failed
        if (begun.adding != adding) return null
        val code = link.getQueryParameter("code") ?: throw failed
        val ticket: Ticket = Api.call("POST", "/v1/member/finish", null, mapOf("code" to code, "verifier" to begun.verifier))
        Secrets.member = null
        return ticket.copy(by = Ticket.By.Tachyon)
    }

    /** The page on which a member leaves for good. */
    suspend fun openAccount(token: String?) {
        val page: Map<String, String> = Api.call("GET", "/v1/member/account", token)
        leaving = true
        open(page["url"])
    }

    private fun open(url: String?) {
        val activity = MainActivity.current ?: throw failed
        try { activity.openMemberPage(Uri.parse(url ?: throw failed)) } catch (_: ActivityNotFoundException) {
            leaving = false
            throw ApiError(0, "ブラウザーが見つかりません。ブラウザーを入れてから、もう一度お試しください。")
        }
    }

    private val failed get() = ApiError(0, "ログインできませんでした。もう一度お試しください。")
    private fun hex(bytes: ByteArray) = bytes.joinToString("") { "%02x".format(it) }
}
