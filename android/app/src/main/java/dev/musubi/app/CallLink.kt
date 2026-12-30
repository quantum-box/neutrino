package dev.musubi.app

import android.content.Context
import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.util.concurrent.Executors
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.cancel
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonObjectBuilder
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonObject
import org.webrtc.AudioTrack
import org.webrtc.Camera2Enumerator
import org.webrtc.CameraVideoCapturer
import org.webrtc.DataChannel
import org.webrtc.DefaultVideoDecoderFactory
import org.webrtc.DefaultVideoEncoderFactory
import org.webrtc.EglBase
import org.webrtc.IceCandidate
import org.webrtc.MediaConstraints
import org.webrtc.MediaStream
import org.webrtc.PeerConnection
import org.webrtc.PeerConnectionFactory
import org.webrtc.RtpReceiver
import org.webrtc.SdpObserver
import org.webrtc.SessionDescription
import org.webrtc.SurfaceTextureHelper
import org.webrtc.VideoTrack
import org.webrtc.audio.JavaAudioDeviceModule

/** The connection between two phones, with voice and picture, encrypted from one to the other.
 * Both are always part of it, so that a camera can come and go without asking the other side again. */
class CallLink(private val call: String, servers: Deferred<List<Calls.Server>>?, private val tell: (JsonObject) -> Unit) {
    /** What the other camera sees, and what mine does. */
    var theirs: VideoTrack? by mutableStateOf(null)
        private set
    var mine: VideoTrack? by mutableStateOf(null)
        private set
    var isFront by mutableStateOf(true)
        private set

    private val main = Handler(Looper.getMainLooper())
    private val scope = CoroutineScope(SupervisorJob() + thread)
    /** One after another, in the order in which the library said so. */
    private val steps = Channel<suspend () -> Unit>(Channel.UNLIMITED)
    @Volatile private var isClosed = false

    private var link: PeerConnection? = null
    private var voice: AudioTrack? = null
    private var picture: VideoTrack? = null
    private var camera: CameraVideoCapturer? = null
    private var isFilming = false
    /** To be let go of at the end. */
    private val parts = ArrayList<() -> Unit>()

    init {
        scope.launch {
            try {
                val known = withTimeoutOrNull(4000) { servers?.await() }.orEmpty()
                if (isClosed) return@launch
                begin(known)
                for (step in steps) step()
            } catch (e: Exception) {
                android.util.Log.e("CallLink", "broken", e)
                say("broken")
            }
        }
    }

    private fun step(work: suspend () -> Unit) { steps.trySend(work) }

    private fun say(what: String, more: JsonObjectBuilder.() -> Unit = {}) {
        if (!isClosed) tell(buildJsonObject { put("is", what); put("call", call); more() })
    }

    private fun begin(servers: List<Calls.Server>) {
        val factory = factory
        val how = PeerConnection.RTCConfiguration(servers.map { s ->
            PeerConnection.IceServer.builder(s.urls).apply { s.username?.let { setUsername(it) }; s.credential?.let { setPassword(it) } }.createIceServer()
        }).apply {
            sdpSemantics = PeerConnection.SdpSemantics.UNIFIED_PLAN
            bundlePolicy = PeerConnection.BundlePolicy.MAXBUNDLE
            rtcpMuxPolicy = PeerConnection.RtcpMuxPolicy.REQUIRE
            // From Wi-Fi to the mobile network and back without a gap.
            continualGatheringPolicy = PeerConnection.ContinualGatheringPolicy.GATHER_CONTINUALLY
            // Every address that leads nowhere costs time: see `is_of_use` in calls.rs. And try them faster than usual.
            tcpCandidatePolicy = PeerConnection.TcpCandidatePolicy.DISABLED
            iceCheckIntervalWeakConnectivityMs = 20
        }
        val link = factory.createPeerConnection(how, Watcher()) ?: error("no connection")
        this.link = link
        val sound = factory.createAudioSource(MediaConstraints())
        val film = factory.createVideoSource(false)
        val voice = factory.createAudioTrack("voice", sound).also { voice = it }
        val picture = factory.createVideoTrack("picture", film).also { picture = it }
        picture.setEnabled(false)
        // Not as transceivers: whoever answers uses those of the offer.
        link.addTrack(voice, listOf("call"))
        link.addTrack(picture, listOf("call"))
        val cameras = Camera2Enumerator(context)
        val name = cameras.deviceNames.let { all -> all.firstOrNull { cameras.isFrontFacing(it) } ?: all.firstOrNull() }
        if (name != null) {
            val helper = SurfaceTextureHelper.create("camera", egl.eglBaseContext)
            camera = cameras.createCapturer(name, null).also { it.initialize(helper, context, film.capturerObserver) }
            val isFront = cameras.isFrontFacing(name)
            main.post { this.isFront = isFront }
            parts += { camera?.dispose(); helper.dispose() }
        }
        parts += { voice.dispose(); picture.dispose(); film.dispose(); sound.dispose() }
        main.post { if (!isClosed) mine = picture }
    }

    fun use(microphone: Boolean, camera: Boolean) = step {
        voice?.setEnabled(microphone)
        picture?.setEnabled(camera)
        if (camera != isFilming) {
            isFilming = camera
            // Without a camera, or while another app has it, the call goes on without a picture.
            maybe { if (camera) this.camera?.startCapture(1280, 720, 30) else this.camera?.stopCapture() }
        }
    }

    fun turnCamera() = step {
        if (isFilming) camera?.switchCamera(object : CameraVideoCapturer.CameraSwitchHandler {
            override fun onCameraSwitchDone(front: Boolean) { main.post { isFront = front } }
            override fun onCameraSwitchError(what: String?) {}
        })
    }

    fun offer(turn: Int) = step {
        val link = link ?: return@step
        val how = MediaConstraints().apply { if (turn > 1) mandatory += MediaConstraints.KeyValuePair("IceRestart", "true") }
        val sdp = made { link.createOffer(it, how) }
        set { link.setLocalDescription(it, sdp) }
        say("made") { put("turn", turn); put("sdp", sdp.description) }
    }

    fun answer(turn: Int, offer: String) = step {
        val link = link ?: return@step
        set { link.setRemoteDescription(it, SessionDescription(SessionDescription.Type.OFFER, offer)) }
        val sdp = made { link.createAnswer(it, MediaConstraints()) }
        set { link.setLocalDescription(it, sdp) }
        say("made") { put("turn", turn); put("sdp", sdp.description) }
    }

    fun take(turn: Int, answer: String) = step {
        val link = link ?: return@step
        set { link.setRemoteDescription(it, SessionDescription(SessionDescription.Type.ANSWER, answer)) }
        say("took") { put("turn", turn) }
    }

    fun add(candidate: String, mid: String?, line: Int) = step { link?.addIceCandidate(IceCandidate(mid, line, candidate)) }

    fun close() {
        isClosed = true
        // What shows them lets go of them first.
        theirs = null; mine = null
        steps.close()
        main.postDelayed({
            scope.launch {
                steps.cancel()
                maybe { if (isFilming) camera?.stopCapture() }
                maybe { link?.dispose() }
                parts.forEach { maybe(it) }
                link = null; camera = null; voice = null; picture = null
                scope.cancel()
            }
        }, 200)
        // Nobody hears or sees anything more from here, also before that.
        scope.launch { maybe { voice?.setEnabled(false) }; maybe { picture?.setEnabled(false) }; maybe { link?.close() } }
    }

    private suspend fun made(ask: (SdpObserver) -> Unit): SessionDescription = suspendCancellableCoroutine { done ->
        ask(object : Told() {
            override fun onCreateSuccess(sdp: SessionDescription) = done.resume(sdp)
            override fun onCreateFailure(why: String?) = done.resumeWithException(IllegalStateException(why))
        })
    }

    private suspend fun set(ask: (SdpObserver) -> Unit): Unit = suspendCancellableCoroutine { done ->
        ask(object : Told() {
            override fun onSetSuccess() = done.resume(Unit)
            override fun onSetFailure(why: String?) = done.resumeWithException(IllegalStateException(why))
        })
    }

    private open class Told : SdpObserver {
        override fun onCreateSuccess(sdp: SessionDescription) {}
        override fun onSetSuccess() {}
        override fun onCreateFailure(why: String?) {}
        override fun onSetFailure(why: String?) {}
    }

    private inner class Watcher : PeerConnection.Observer {
        override fun onIceCandidate(found: IceCandidate) = say("found") {
            putJsonObject("candidate") { put("candidate", found.sdp); put("mid", found.sdpMid); put("line", found.sdpMLineIndex) }
        }
        override fun onConnectionChange(new: PeerConnection.PeerConnectionState) {
            when (new) {
                PeerConnection.PeerConnectionState.CONNECTED -> say("link") { put("up", true) }
                PeerConnection.PeerConnectionState.DISCONNECTED, PeerConnection.PeerConnectionState.FAILED -> say("link") { put("up", false) }
                else -> {}
            }
        }
        override fun onAddTrack(receiver: RtpReceiver, streams: Array<out MediaStream>) {
            val track = receiver.track() as? VideoTrack ?: return
            main.post { if (!isClosed) theirs = track }
        }
        override fun onSignalingChange(new: PeerConnection.SignalingState) {}
        override fun onIceConnectionChange(new: PeerConnection.IceConnectionState) {}
        override fun onIceConnectionReceivingChange(receiving: Boolean) {}
        override fun onIceGatheringChange(new: PeerConnection.IceGatheringState) {}
        override fun onIceCandidatesRemoved(gone: Array<out IceCandidate>) {}
        override fun onAddStream(stream: MediaStream) {}
        override fun onRemoveStream(stream: MediaStream) {}
        override fun onDataChannel(channel: DataChannel) {}
        override fun onRenegotiationNeeded() {}
    }

    companion object {
        private val context: Context get() = Place.context
        private val thread by lazy { Executors.newSingleThreadExecutor().asCoroutineDispatcher() }
        /** These stay for the next call. */
        val egl: EglBase by lazy { EglBase.create() }
        private val factory: PeerConnectionFactory by lazy {
            PeerConnectionFactory.initialize(PeerConnectionFactory.InitializationOptions.builder(context).createInitializationOptions())
            PeerConnectionFactory.builder().setAudioDeviceModule(JavaAudioDeviceModule.builder(context).createAudioDeviceModule())
                .setVideoEncoderFactory(DefaultVideoEncoderFactory(egl.eglBaseContext, true, false)).setVideoDecoderFactory(DefaultVideoDecoderFactory(egl.eglBaseContext))
                .createPeerConnectionFactory()
        }
    }
}
