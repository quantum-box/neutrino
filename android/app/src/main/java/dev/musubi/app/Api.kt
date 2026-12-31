package dev.musubi.app

import java.io.IOException
import java.net.ConnectException
import java.net.NoRouteToHostException
import java.net.UnknownHostException
import java.util.concurrent.TimeUnit
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNamingStrategy
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.Call
import okhttp3.Callback
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener

/** Something to show to the person, in their language. */
abstract class Trouble(message: String) : Exception(message)

class ApiError(val status: Int, val text: String, /** A signed device list that proves what the server says. */ val list: String? = null,
               /** It never reached the server. */ val unsent: Boolean = false) : Trouble(text)

@Serializable class Empty

const val NO_CONNECTION = "サーバーにつながりません。通信状況を確認してください。"

/** As the server and the library write it. */
@OptIn(ExperimentalSerializationApi::class)
val snake = Json { ignoreUnknownKeys = true; explicitNulls = false; encodeDefaults = true; coerceInputValues = true; namingStrategy = JsonNamingStrategy.SnakeCase }
/** With the names as they stand. */
@OptIn(ExperimentalSerializationApi::class)
val plain = Json { ignoreUnknownKeys = true; explicitNulls = false; encodeDefaults = true; coerceInputValues = true }

inline fun <T> maybe(work: () -> T): T? = try { work() } catch (_: Exception) { null }

object Api {
    val base: String = BuildConfig.SERVER
    val json = "application/json".toMediaType()
    val client: OkHttpClient = OkHttpClient.Builder()
        // Of silence, not in all: a slow line gets there too. The AI may think for 50 seconds.
        .connectTimeout(20, TimeUnit.SECONDS).readTimeout(60, TimeUnit.SECONDS).writeTimeout(60, TimeUnit.SECONDS).followRedirects(false).build()
    private val live = client.newBuilder().pingInterval(20, TimeUnit.SECONDS).build()

    fun request(path: String, token: String?): Request.Builder =
        Request.Builder().url(base + path).apply { token?.let { header("Authorization", "Bearer $it") } }

    suspend fun raw(method: String, path: String, token: String?, body: String?): String =
        // OkHttp wants a body with these.
        answer(method, path, token, (body ?: if (method in listOf("POST", "PUT")) "" else null)?.toRequestBody(if (body == null) null else json)).decodeToString()

    /** Bytes as they are. */
    suspend fun bytes(method: String, path: String, token: String?, body: ByteArray?): ByteArray =
        answer(method, path, token, body?.toRequestBody("application/octet-stream".toMediaType()))

    /** The same, for a question in JSON. */
    suspend fun bytesFor(path: String, token: String?, question: String): ByteArray = answer("POST", path, token, question.toRequestBody(json))

    private suspend fun answer(method: String, path: String, token: String?, body: RequestBody?): ByteArray {
        val call = client.newCall(request(path, token).method(method, body).build())
        val (status, bytes) = suspendCancellableCoroutine { done ->
            done.invokeOnCancellation { call.cancel() }
            call.enqueue(object : Callback {
                override fun onFailure(call: Call, e: IOException) = failed(e)
                override fun onResponse(call: Call, response: Response) {
                    val answer = try { response.use { it.code to it.body.bytes() } } catch (e: IOException) { return failed(e) }
                    done.resume(answer)
                }
                private fun failed(e: IOException) {
                    if (done.isActive) done.resumeWithException(ApiError(0, NO_CONNECTION, unsent = e is UnknownHostException || e is ConnectException || e is NoRouteToHostException))
                }
            })
        }
        if (status !in 200..<300) {
            val reply = maybe { plain.parseToJsonElement(bytes.decodeToString()).jsonObject }
            fun said(key: String) = maybe { reply?.get(key)?.jsonPrimitive?.content }
            throw ApiError(status, said("error") ?: "うまくいきませんでした（$status）", said("list"))
        }
        return bytes
    }

    suspend inline fun <reified Reply> call(method: String, path: String, token: String?): Reply = read(raw(method, path, token, null))
    suspend inline fun <reified Reply, reified Input> call(method: String, path: String, token: String?, body: Input): Reply =
        read(raw(method, path, token, snake.encodeToString(body)))

    inline fun <reified Reply> read(text: String): Reply = try { snake.decodeFromString<Reply>(text) } catch (e: IllegalArgumentException) {
        throw ApiError(1, "サーバーの返事を読めませんでした。アプリが古い場合は、更新してください。")
    }

    /** What the server tells as it happens. */
    class Live(token: String) {
        private val heard = Channel<String>(Channel.UNLIMITED)
        /** Of a connection that was refused. */
        @Volatile var status: Int? = null
            private set
        private val socket: WebSocket = live.newWebSocket(request("/v1/ws", token).build(), object : WebSocketListener() {
            override fun onMessage(webSocket: WebSocket, text: String) { heard.trySend(text) }
            override fun onClosing(webSocket: WebSocket, code: Int, reason: String) { webSocket.close(1000, null); ended() }
            override fun onClosed(webSocket: WebSocket, code: Int, reason: String) = ended()
            override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) { status = response?.code; ended() }
        })
        private fun ended() { heard.close(ApiError(0, NO_CONNECTION)) }

        suspend fun receive(): String = heard.receive()
        fun send(text: String) { socket.send(text) }
        fun cancel() { socket.cancel(); ended() }
    }
}

/** Sends the requests of the library and waits for the answers. */
class Wire(private val token: String?, seconds: Long = 20) : Native.Wire {
    @Serializable private class Asked(val method: String, val path: String, val body: String? = null)
    @Serializable private class Answer(val status: Int, val body: String)

    private val client = Api.client.newBuilder().connectTimeout(seconds, TimeUnit.SECONDS).readTimeout(seconds, TimeUnit.SECONDS).writeTimeout(seconds, TimeUnit.SECONDS).build()
    private val lock = Any()
    private var call: Call? = null
    @Volatile var isStopped = false
        private set

    fun stop() {
        val running = synchronized(lock) { isStopped = true; call }
        running?.cancel()
    }

    override fun call(request: ByteArray): ByteArray {
        val nothing = """{"status":0,"body":""}""".toByteArray()
        return try {
            val asked = plain.decodeFromString<Asked>(request.decodeToString())
            val sent = asked.body ?: if (asked.method in listOf("POST", "PUT")) "" else null
            val new = client.newCall(Api.request(asked.path, token).method(asked.method, sent?.toRequestBody(if (asked.body == null) null else Api.json)).build())
            synchronized(lock) {
                if (isStopped) return nothing
                call = new
            }
            // Cut off in the middle, even an answer that began with "200" says nothing.
            val answer = new.execute().use { Answer(it.code, it.body.string()) }
            plain.encodeToString(answer).toByteArray()
        } catch (_: IOException) { nothing } catch (_: IllegalArgumentException) { nothing } finally { synchronized(lock) { call = null } }
    }
}

fun stopped(): Nothing = throw CancellationException("no longer needed")
