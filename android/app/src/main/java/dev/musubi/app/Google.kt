package dev.musubi.app

import android.app.Activity
import android.util.Log
import androidx.credentials.CredentialManager
import androidx.credentials.CustomCredential
import androidx.credentials.GetCredentialRequest
import androidx.credentials.exceptions.GetCredentialCancellationException
import androidx.credentials.exceptions.GetCredentialException
import androidx.credentials.exceptions.NoCredentialException
import com.google.android.libraries.identity.googleid.GetSignInWithGoogleOption
import com.google.android.libraries.identity.googleid.GoogleIdTokenCredential
import com.google.android.libraries.identity.googleid.GoogleIdTokenParsingException

/** Lets the person choose one of their Google accounts. The server only keeps Google's number for
 * it, not the address or the name. The address stays on this device, to show which account it was. */
object Google {
    /** Who they are by the account they chose, or nothing if they thought better of it. */
    suspend fun prove(activity: Activity, client: String): Ticket? {
        val nonce: Map<String, String> = Api.call("POST", "/v1/google/nonce", null)
        val given = token(activity, client, nonce["nonce"] ?: "") ?: return null
        return Api.call<Ticket, _>("POST", "/v1/google", null, mapOf("token" to given.idToken)).copy(by = Ticket.By.Google, email = given.id)
    }

    /** What Google signed for the server that [client] stands for, or nothing if they thought better of it. */
    private suspend fun token(activity: Activity, client: String, nonce: String): GoogleIdTokenCredential? {
        val option = GetSignInWithGoogleOption.Builder(client).setNonce(nonce).build()
        try {
            val given = CredentialManager.create(activity).getCredential(activity, GetCredentialRequest(listOf(option))).credential
            if (given is CustomCredential && given.type == GoogleIdTokenCredential.TYPE_GOOGLE_ID_TOKEN_CREDENTIAL) return GoogleIdTokenCredential.createFrom(given.data)
            Log.w("Google", "unexpected credential: ${given.type}")
        } catch (e: GetCredentialCancellationException) {
            // Also what comes if Google does not know this app's signature.
            Log.w("Google", "cancelled: ${e.message}")
            return null
        } catch (e: NoCredentialException) {
            Log.w("Google", "no account: ${e.message}")
            throw ApiError(0, "この端末で使える Google アカウントが見つかりません。端末の設定で追加してから、もう一度お試しください。")
        } catch (e: GetCredentialException) {
            Log.w("Google", "failed: ${e.type} ${e.message}")
        } catch (e: GoogleIdTokenParsingException) {
            Log.w("Google", "cannot be read", e)
        }
        throw ApiError(0, "Google での確認ができませんでした。もう一度お試しください。")
    }
}
