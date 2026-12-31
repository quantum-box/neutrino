package dev.musubi.app

import android.Manifest
import android.app.KeyguardManager
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioAttributes
import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.Ringtone
import android.media.RingtoneManager
import android.media.ToneGenerator
import android.os.Build
import android.os.PowerManager
import android.os.VibrationEffect
import android.os.Vibrator
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.getSystemService
import java.util.UUID
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonObjectBuilder
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/** Connected while the app is on screen, and for as long as a call needs it. */
object Connection {
    private val reasons = HashSet<String>()
    private var job: Job? = null
    fun want(reason: String, yes: Boolean) {
        if (yes) reasons += reason else reasons -= reason
        if (reasons.isEmpty()) { job?.cancel(); job = null }
        else if (job?.isActive != true) job = App.store?.let { store -> lasting.launch { store.stayConnected() } }
    }
}

/** What a chat shows about a call. [how]: nothing yet, or how whoever called says that it ended. */
@Serializable data class CallLine(val video: Boolean, val how: How? = null, val secs: Long = 0) {
    @Serializable enum class How {
        @SerialName("answered") Answered, @SerialName("declined") Declined, @SerialName("missed") Missed, @SerialName("cancelled") Cancelled,
        @SerialName("busy") Busy, @SerialName("failed") Failed,
        /** Only while the end of a call is on screen. */
        @SerialName("elsewhere") Elsewhere, @SerialName("lost") Lost,
    }
    val name: String get() = if (video) "ビデオ通話" else "音声通話"
    /** It rang here, and nobody talked. */
    fun isMissed(mine: Boolean): Boolean = !mine && how in listOf(How.Missed, How.Cancelled, How.Busy)
    fun text(mine: Boolean): String = when (how) {
        How.Answered, How.Lost -> "$name ${secs.asTime}"
        How.Failed -> "${name}（つながりませんでした）"
        How.Declined, How.Missed -> if (mine) "${name}（応答なし）" else if (how == How.Missed) "不在着信（$name）" else "${name}（出ませんでした）"
        How.Cancelled -> if (mine) "${name}（キャンセル）" else "不在着信（$name）"
        How.Busy -> if (mine) "${name}（相手は通話中でした）" else "不在着信（$name）"
        How.Elsewhere, null -> if (mine) name else "${name}の着信"
    }
}

/** Minutes and seconds, as on any phone. */
val Long.asTime: String get() = if (this >= 3600) "%d:%02d:%02d".format(this / 3600, this / 60 % 60, this % 60) else "%d:%02d".format(this / 60, this % 60)

/** The call of this phone. The library decides who rings and when it is over, the same as on
 * Apple devices: see calls.rs. This does what it says. Only used on the main thread. */
object Calls {
    @Serializable enum class Phase { @SerialName("calling") Calling, @SerialName("ringing") Ringing, @SerialName("linking") Linking, @SerialName("talking") Talking }
    @Serializable data class Shown(
        val call: String, val room: String, val video: Boolean, val outgoing: Boolean, val phase: Phase, val reached: Boolean, val secs: Long, val lost: Boolean,
        val camera: Boolean, val muted: Boolean, val theirCamera: Boolean, val theirMute: Boolean)
    @Serializable data class Ended(val call: String, val room: String, val outgoing: Boolean, val video: Boolean, val how: CallLine.How, val secs: Long)
    @Serializable data class View(val now: Shown? = null, val ended: Ended? = null, val busy: Boolean = false)
    @Serializable private class Act(
        @SerialName("do") val what: String, val room: String = "", val call: String = "", val text: String = "", val id: String = "", val bytes: String = "",
        val turn: Int = 0, val sdp: String = "", val candidate: String = "", val mid: String? = null, val line: Int = 0)
    @Serializable private class Answer(val acts: List<Act>, val view: View)
    /** Where to ask how this phone can be reached from outside, and who passes a call on if nothing else works. */
    @Serializable class Server(val urls: List<String>, val username: String? = null, val credential: String? = null)
    @Serializable private class Servers(val servers: List<Server>)

    var view: View by mutableStateOf(View())
        private set
    val now: Shown? get() = view.now
    /** The person looks at something else in the app meanwhile. */
    var isSmall by mutableStateOf(false)
        private set
    var line: CallLink? by mutableStateOf(null)
        private set
    /** What a notification says is ringing, until this phone has asked the server itself. */
    class Expected(val room: String, val name: String?, val video: Boolean, /** Shown if nothing comes of it. */ val missed: () -> Unit)
    var expected: Expected? by mutableStateOf(null)
        private set
    /** They have answered or declined in the notification before the call was known here. */
    private var wish: Boolean? = null
    private var waiting: Job? = null
    private var ticking: Job? = null
    private var servers: Deferred<List<Server>>? = null
    /** Whether they want to be seen, also while another app is in front and the camera is off. */
    private var wantsCamera = false
    /** The app is on screen. */
    var isVisible = false
        set(new) { field = new; follow(); if (now != null) show() }

    private val context get() = Place.context
    fun has(permission: String) = context.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

    val isLocked: Boolean get() = context.getSystemService<KeyguardManager>()!!.isKeyguardLocked

    // What the person does

    /** What is behind the call is not for somebody who cannot unlock the phone. */
    fun shrink() { if (isLocked) MainActivity.current?.askToUnlock() else { isSmall = true; show() } }
    fun grow() { isSmall = false; show() }

    /** The microphone is asked for first: a call without it would be of no use. */
    suspend fun place(room: String, video: Boolean) {
        val store = App.store ?: return
        if (now != null) return grow()
        if (!store.online) { store.error = NO_CONNECTION; return }
        if (!mayTalk(video) || now != null) return
        askServers()
        isSmall = false
        tell("place") { put("room", room); put("video", video) }
    }

    suspend fun accept() {
        val ringing = now?.takeIf { it.phase == Phase.Ringing }
        if (ringing == null) { if (expected != null) wish = true; return }
        // Somebody else may be calling by the time they have allowed it.
        if (!mayTalk(ringing.video) || now?.call != ringing.call) return
        askServers()
        isSmall = false
        tell("accept")
    }

    private suspend fun mayTalk(video: Boolean): Boolean {
        val window = MainActivity.current ?: return false
        if (!window.ask(Manifest.permission.RECORD_AUDIO)) {
            App.store?.error = "通話には、マイクの許可が必要です。スマートフォンの設定で、このアプリにマイクを許可してください。"
            return false
        }
        wantsCamera = video && window.ask(Manifest.permission.CAMERA)
        return true
    }

    /** Declines, gives up or ends. */
    fun hang() { if (now != null) tell("hang") else if (expected != null) wish = false }
    fun mute(yes: Boolean) = tell("mute") { put("on", yes) }
    suspend fun camera(yes: Boolean) {
        if (yes && MainActivity.current?.ask(Manifest.permission.CAMERA) != true) {
            App.store?.error = "カメラを使うには、スマートフォンの設定で、このアプリにカメラを許可してください。"
            return
        }
        wantsCamera = yes
        if (yes) Sound.preferSpeaker()
        follow()
    }

    // What comes from outside

    /** After every look at the chats: the calls that others have begun there. */
    fun look(open: List<JsonObject>) = tell("open") { put("calls", kotlinx.serialization.json.JsonArray(open)) }
    fun heard(call: String, bytes: String) = tell("heard") { put("call", call); put("bytes", bytes) }

    /** A notification says that somebody calls, while the app is closed or behind another one. */
    fun expect(new: Expected) {
        if (App.store == null) App.store = Store.ifPossible()
        val store = App.store
        if (store?.token == null || store.waiting) return new.missed()
        // The app has heard of it itself.
        if (now?.room == new.room) return
        if (now != null) return new.missed()
        expected = new
        wish = null
        waiting?.cancel()
        waiting = lasting.launch { delay(20_000); expected = null; new.missed(); show() }
        show()
    }

    /** Signed out, or this account cannot be read any more. */
    fun reset() {
        waiting?.cancel(); expected = null; wish = null
        tell("reset")
        // The library knows nothing of a call that was only expected.
        show()
    }

    // What the library makes of it

    private fun tell(what: String, more: JsonObjectBuilder.() -> Unit = {}) = tell(buildJsonObject { put("is", what); more() })

    fun tell(event: JsonObject) {
        val said = Native.vault(request("", "call", mapOf("event" to event)))?.decodeToString() ?: return
        val answer = maybe { snake.decodeFromString<Answer>(said) } ?: return android.util.Log.e("Calls", "not understood").let {}
        val before = view
        view = answer.view
        for (act in answer.acts) act(act)
        val now = view.now
        if (now != null && now.call != before.now?.call) begun(now)
        if (now?.phase != Phase.Ringing || now.call != before.now?.call) Ringer.stop()
        if (now?.phase == Phase.Ringing && !Ringer.isOn) Ringer.start()
        if (view.ended != null && view.ended != before.ended) ended(view.ended!!)
        if (view.busy && ticking?.isActive != true) ticking = lasting.launch { while (view.busy) { delay(250); tell("tick") } }
        follow()
        // The time is counted by the notification itself.
        if (now?.copy(secs = 0) != before.now?.copy(secs = 0) || view.busy != before.busy) show()
    }

    private fun begun(now: Shown) {
        if (now.outgoing) return
        waiting?.cancel()
        expected = null
        isSmall = false
        wantsCamera = false
        when (wish.also { wish = null }) {
            true -> lasting.launch { accept() }
            false -> lasting.launch { hang() }
            null -> {}
        }
    }

    private fun ended(ended: Ended) {
        if (ended.outgoing || ended.how != CallLine.How.Missed || isVisible) return
        val room = App.store?.room(ended.room) ?: return
        val name = room.name(App.store?.me?.id ?: "")
        Push.missed(room.id, room.lastMessage?.seq ?: 0, name, CallLine(ended.video, ended.how).text(false))
    }

    /** Keeps microphone, camera and loudspeaker at what is agreed on. */
    private fun follow() {
        val now = view.now
        if (now == null) return Sound.end()
        val camera = wantsCamera && isVisible && has(Manifest.permission.CAMERA)
        if (now.phase != Phase.Ringing && now.camera != camera) return tell("camera") { put("on", camera) }
        if (now.phase == Phase.Ringing) Sound.end()
        line?.use(microphone = !now.muted, camera = now.camera)
        Sound.ringBack(now.phase == Phase.Calling && now.reached)
        Sound.near(now.phase != Phase.Ringing && !now.camera && !now.theirCamera && !Sound.isSpeaker)
    }

    private fun show() {
        Connection.want("call", view.busy || expected != null)
        CallService.show()
        MainActivity.current?.coverLock(now != null && !isSmall || expected != null)
    }

    private fun askServers() {
        val token = App.store?.token
        servers = lasting.async { maybe { Api.call<Servers>("GET", "/v1/calls/servers", token) }?.servers.orEmpty() }
    }

    private fun act(act: Act) {
        val store = App.store ?: return
        // Also said while signing out, when the store has none any more a moment later.
        val token = store.token
        when (act.what) {
            "invite" -> {
                Sound.begin(now?.video == true)
                lasting.launch {
                    val ok = try { store.sayCall("call", UUID.randomUUID().toString(), act.text, act.room); true } catch (e: Exception) {
                        store.error = (e as? Trouble)?.message ?: "電話をかけられませんでした。"
                        false
                    }
                    tell("placed") { put("call", act.call); put("ok", ok) }
                }
            }
            "record" -> lasting.launch {
                // Without it, the chat goes on saying that somebody is calling.
                for (wait in listOf(1L, 2, 4, 8, 15, 30, 60, 0)) {
                    if (store.token != token) return@launch
                    try { return@launch store.sayCall("call_end", act.id, act.text, act.room) } catch (e: Exception) { if (e is kotlinx.coroutines.CancellationException) return@launch }
                    delay(wait * 1000)
                }
            }
            "signal" -> lasting.launch { maybe { Api.call<Empty, _>("POST", "/v1/mls/rooms/${act.room}/signals", token, mapOf("call" to act.call, "bytes" to act.bytes)) } }
            "start" -> {
                line?.close()
                Sound.begin(now?.video == true)
                line = CallLink(act.call, servers) { event -> lasting.launch { tell(event) } }
            }
            "stop" -> { line?.close(); line = null }
            "offer" -> line?.offer(act.turn)
            "answer" -> line?.answer(act.turn, act.sdp)
            "take" -> line?.take(act.turn, act.sdp)
            "candidate" -> line?.add(act.candidate, act.mid, act.line)
        }
    }
}

/** The ringtone that the person chose for calls. The system keeps it quiet when they want that. */
private object Ringer {
    private var tone: Ringtone? = null
    private var vibrator: Vibrator? = null
    var isOn = false
        private set

    fun start() {
        isOn = true
        val context = Place.context
        val how = AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_NOTIFICATION_RINGTONE).setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION).build()
        tone = maybe { RingtoneManager.getRingtone(context, RingtoneManager.getActualDefaultRingtoneUri(context, RingtoneManager.TYPE_RINGTONE)) }?.apply {
            audioAttributes = how
            isLooping = true
            maybe { play() }
        }
        if (context.getSystemService<AudioManager>()!!.ringerMode != AudioManager.RINGER_MODE_SILENT) vibrator = context.getSystemService<Vibrator>()?.also {
            @Suppress("DEPRECATION") maybe { it.vibrate(VibrationEffect.createWaveform(longArrayOf(0, 1000, 1000), 0), how) }
        }
    }

    fun stop() {
        if (!isOn) return
        isOn = false
        maybe { tone?.stop() }
        maybe { vibrator?.cancel() }
        tone = null; vibrator = null
    }
}

/** Where a call is heard. */
object Sound {
    private val context get() = Place.context
    private val audio by lazy { context.getSystemService<AudioManager>()!! }
    private var focus: AudioFocusRequest? = null
    private var tone: ToneGenerator? = null
    private var dark: PowerManager.WakeLock? = null
    var isSpeaker by mutableStateOf(false)
        private set
    /** They have chosen by hand. */
    private var isChosen = false

    private val changes = object : AudioDeviceCallback() {
        override fun onAudioDevicesAdded(new: Array<out AudioDeviceInfo>) { if (new.any { it.type in worn }) { isSpeaker = false; isChosen = false }; route() }
        override fun onAudioDevicesRemoved(gone: Array<out AudioDeviceInfo>) = route()
    }

    /** Headphones and hearing aids, the best first. */
    private val worn = listOf(AudioDeviceInfo.TYPE_BLE_HEADSET, AudioDeviceInfo.TYPE_BLUETOOTH_SCO, AudioDeviceInfo.TYPE_HEARING_AID,
        AudioDeviceInfo.TYPE_USB_HEADSET, AudioDeviceInfo.TYPE_WIRED_HEADSET, AudioDeviceInfo.TYPE_WIRED_HEADPHONES)
    private fun isWorn() = audio.getDevices(AudioManager.GET_DEVICES_OUTPUTS).any { it.type in worn }

    fun begin(video: Boolean) {
        if (focus != null) return
        val speech = AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build()
        focus = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT).setAudioAttributes(speech).setOnAudioFocusChangeListener {}.build().also { audio.requestAudioFocus(it) }
        audio.mode = AudioManager.MODE_IN_COMMUNICATION
        isChosen = false
        isSpeaker = video && !isWorn()
        audio.registerAudioDeviceCallback(changes, null)
        route()
    }

    fun end() {
        ringBack(false)
        near(false)
        val focus = focus ?: return
        this.focus = null
        audio.unregisterAudioDeviceCallback(changes)
        @Suppress("DEPRECATION") if (Build.VERSION.SDK_INT >= 31) audio.clearCommunicationDevice() else audio.isSpeakerphoneOn = false
        audio.mode = AudioManager.MODE_NORMAL
        audio.abandonAudioFocusRequest(focus)
    }

    fun choose(speaker: Boolean) { isChosen = true; isSpeaker = speaker; route() }
    /** Whoever shows themselves holds the phone away from the ear. */
    fun preferSpeaker() { if (!isChosen && !isWorn()) { isSpeaker = true; route() } }

    private fun route() {
        if (focus == null) return
        if (Build.VERSION.SDK_INT < 31) { @Suppress("DEPRECATION") run { audio.isSpeakerphoneOn = isSpeaker }; return }
        val there = audio.availableCommunicationDevices
        val order = if (isSpeaker) listOf(AudioDeviceInfo.TYPE_BUILTIN_SPEAKER) else worn + AudioDeviceInfo.TYPE_BUILTIN_EARPIECE
        // A tablet has nothing to hold to the ear.
        val device = order.firstNotNullOfOrNull { type -> there.firstOrNull { it.type == type } } ?: return audio.clearCommunicationDevice()
        maybe { audio.setCommunicationDevice(device) }
    }

    /** That it rings at the other end. */
    fun ringBack(yes: Boolean) {
        if (yes == (tone != null)) return
        tone = if (yes) maybe { ToneGenerator(AudioManager.STREAM_VOICE_CALL, 60) }?.also { it.startTone(ToneGenerator.TONE_SUP_RINGTONE) } else { tone?.release(); null }
    }

    /** Dark and deaf to touch while it is held to the ear. */
    fun near(yes: Boolean) {
        if (yes == (dark != null)) return
        if (yes) {
            val power = context.getSystemService<PowerManager>()!!
            if (!power.isWakeLockLevelSupported(PowerManager.PROXIMITY_SCREEN_OFF_WAKE_LOCK)) return
            dark = power.newWakeLock(PowerManager.PROXIMITY_SCREEN_OFF_WAKE_LOCK, "musubi:near").also { @Suppress("WakelockTimeout") it.acquire() }
        } else {
            dark?.release(PowerManager.RELEASE_FLAG_WAIT_FOR_NO_PROXIMITY)
            dark = null
        }
    }
}
