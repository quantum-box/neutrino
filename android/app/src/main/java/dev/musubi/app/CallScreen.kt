package dev.musubi.app

import android.view.ViewGroup
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.CallMissed
import androidx.compose.material.icons.automirrored.filled.VolumeUp
import androidx.compose.material.icons.filled.Call
import androidx.compose.material.icons.filled.CallEnd
import androidx.compose.material.icons.filled.Cameraswitch
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material.icons.filled.MicOff
import androidx.compose.material.icons.filled.Videocam
import androidx.compose.material.icons.filled.VideocamOff
import androidx.compose.material.icons.outlined.Call
import androidx.compose.material.icons.outlined.Videocam
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import kotlinx.coroutines.launch
import org.webrtc.RendererCommon
import org.webrtc.SurfaceViewRenderer
import org.webrtc.VideoTrack

/** Only between two people who are friends, and not while something about them is in question. */
fun canCall(room: Room, store: Store): Boolean = room.kind == "direct" && room.isEarlier != true && store.stop(room) == null &&
    room.members.firstOrNull { it.id != store.me?.id }?.let { other -> !other.isBot && store.friends.any { it.id == other.id } } == true

@Composable fun CallButtons(room: Room) {
    IconButton({ lasting.launch { Calls.place(room.id, false) } }) { Icon(Icons.Outlined.Call, "音声通話をかける") }
    IconButton({ lasting.launch { Calls.place(room.id, true) } }) { Icon(Icons.Outlined.Videocam, "ビデオ通話をかける") }
}

/** A call in the chat. Tapping it offers to call back. */
@Composable fun CallBubble(message: Message, call: CallLine, room: Room, mine: Boolean) {
    val store = LocalStore.current
    val colors = LocalColors.current
    var menu by remember { mutableStateOf(false) }
    val ink = if (mine) colors.bubbleText else MaterialTheme.colorScheme.onSurface
    val isMissed = call.isMissed(mine)
    val text = call.text(mine)
    Box {
        Row(Modifier.clip(RoundedCornerShape(18.dp)).background(if (mine) colors.bubble else colors.received).clickable(canCall(room, store), "かけ直す") { menu = true }
            .padding(horizontal = 14.dp, vertical = 10.dp).semantics(mergeDescendants = true) { contentDescription = "$text、${message.createdAt.clock}" },
            Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
            Icon(if (isMissed) Icons.AutoMirrored.Filled.CallMissed else if (call.video) Icons.Default.Videocam else Icons.Default.Call, null, Modifier.size(20.dp),
                if (isMissed) MaterialTheme.colorScheme.error else ink)
            Text(text, Modifier.clearAndSetSemantics {}, ink)
        }
        DropdownMenu(menu, { menu = false }) {
            for ((name, icon, video) in listOf(Triple("音声通話をかける", Icons.Outlined.Call, false), Triple("ビデオ通話をかける", Icons.Outlined.Videocam, true)))
                DropdownMenuItem({ Text(name) }, { menu = false; lasting.launch { Calls.place(room.id, video) } }, leadingIcon = { Icon(icon, null) })
        }
    }
}

/** The app, and in front of it the call. Made small, that is a line at the top. */
@Composable fun CallCover(content: @Composable () -> Unit) {
    val (now, ended) = Calls.view.now to Calls.view.ended
    val isSmall = Calls.isSmall && now != null && now.phase != Calls.Phase.Ringing
    Box(Modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize()) {
            if (isSmall) Row(Modifier.fillMaxWidth().background(Color(0xFF1E7D3C)).clickable(onClickLabel = "通話の画面に戻る") { Calls.grow() }
                .windowInsetsPadding(WindowInsets.statusBars).heightIn(min = 44.dp).padding(horizontal = 16.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
                Icon(Icons.Default.Call, null, Modifier.size(18.dp), Color.White)
                Text("${nameOf(now.room)}　${stateOf(now)}", Modifier.weight(1f), Color.White, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text("戻る", color = Color.White)
            }
            Box(Modifier.weight(1f).then(if (isSmall) Modifier.consumeWindowInsets(WindowInsets.statusBars) else Modifier)) { content() }
        }
        val expected = Calls.expected
        if (now != null && !isSmall) CallScreen(now)
        else if (now == null && ended != null && !Calls.isSmall) EndedScreen(ended)
        // Opened from the notification, perhaps on a locked phone, where nothing else may be seen.
        else if (now == null && expected != null) ExpectedScreen(expected)
    }
}

@Composable private fun nameOf(room: String): String {
    val store = LocalStore.current
    // Whoever has chosen that notifications hide names does not want them on a locked screen either.
    if (Place.isSet(Reminders.HIDES) && Calls.isLocked) return "着信"
    return store.room(room)?.name(store.me?.id ?: "") ?: ""
}

private fun stateOf(now: Calls.Shown): String = when (now.phase) {
    Calls.Phase.Calling -> if (now.reached) "呼び出し中…" else "発信中…"
    Calls.Phase.Ringing -> if (now.video) "ビデオ通話の着信" else "音声通話の着信"
    Calls.Phase.Linking -> "接続中…"
    Calls.Phase.Talking -> if (now.lost) "つなぎ直しています…" else now.secs.asTime
}

private fun textOf(ended: Calls.Ended): String = when (ended.how) {
    CallLine.How.Answered -> "通話が終わりました　${ended.secs.asTime}"
    CallLine.How.Lost -> "接続が切れました　${ended.secs.asTime}"
    CallLine.How.Elsewhere -> "ほかの端末で応答しました"
    CallLine.How.Failed -> "つながりませんでした"
    CallLine.How.Busy -> "相手は通話中です"
    CallLine.How.Cancelled -> "通話をやめました"
    CallLine.How.Declined -> if (ended.outgoing) "応答がありませんでした" else "通話に出ませんでした"
    CallLine.How.Missed -> if (ended.outgoing) "応答がありませんでした" else "不在着信"
}

@Composable private fun ExpectedScreen(expected: Calls.Expected) = Dark({}) {
    Column(Modifier.align(Alignment.Center).padding(32.dp), Arrangement.spacedBy(12.dp), Alignment.CenterHorizontally) {
        Text(nameOf(expected.room), color = Color.White, textAlign = TextAlign.Center, style = MaterialTheme.typography.headlineMedium)
        Text("つないでいます…", color = Color(0xFFD5D8DE))
    }
    Box(Modifier.align(Alignment.BottomCenter).windowInsetsPadding(WindowInsets.safeDrawing).padding(bottom = 32.dp)) { Round("出ない", Icons.Default.CallEnd, RED) { Calls.hang() } }
}

@Composable private fun EndedScreen(ended: Calls.Ended) = Dark({}) {
    Column(Modifier.align(Alignment.Center).padding(32.dp), Arrangement.spacedBy(12.dp), Alignment.CenterHorizontally) {
        Text(nameOf(ended.room), color = Color.White, textAlign = TextAlign.Center, style = MaterialTheme.typography.headlineMedium)
        Text(textOf(ended), Modifier.semantics { liveRegion = LiveRegionMode.Polite }, Color.White, textAlign = TextAlign.Center)
    }
}

/** Also in front of whatever else is open, such as a photo. */
@Composable private fun Dark(onBack: () -> Unit, content: @Composable androidx.compose.foundation.layout.BoxScope.() -> Unit) =
    Dialog(onBack, DialogProperties(dismissOnClickOutside = false, usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        Box(Modifier.fillMaxSize().background(Color(0xFF16181D)), content = content)
    }

@Composable private fun CallScreen(now: Calls.Shown) = Dark({ if (now.phase != Calls.Phase.Ringing) Calls.shrink() }) {
    val line = Calls.line
    val rings = now.phase == Calls.Phase.Ringing
    val theirs = line?.theirs?.takeIf { now.phase == Calls.Phase.Talking && now.theirCamera }
    val mine = line?.mine?.takeIf { now.camera }
    val window = LocalView.current
    if (now.camera || theirs != null) DisposableEffect(window) { window.keepScreenOn = true; onDispose { window.keepScreenOn = false } }

    if (theirs != null) Video(theirs, Modifier.fillMaxSize(), isMirrored = false, isSmall = false, "相手の映像")
    Box(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing)) {
        if (!rings) IconButton({ Calls.shrink() }, Modifier.align(Alignment.TopStart).padding(4.dp)) { Icon(Icons.Default.KeyboardArrowDown, "通話の画面を小さくする", tint = Color.White) }
        Column(Modifier.align(Alignment.TopCenter).padding(top = if (theirs == null) 96.dp else 8.dp).widthIn(max = 480.dp).padding(horizontal = 56.dp), Arrangement.spacedBy(10.dp), Alignment.CenterHorizontally) {
            val name = nameOf(now.room)
            if (theirs == null) Avatar(name, size = 112.dp, id = App.store?.let { store -> store.rooms.firstOrNull { it.id == now.room }?.let { Tone.key(it, store.me?.id ?: "") } })
            Text(name, Modifier.semantics { heading() }, Color.White, textAlign = TextAlign.Center, maxLines = 2, overflow = TextOverflow.Ellipsis,
                style = if (theirs == null) MaterialTheme.typography.headlineMedium else MaterialTheme.typography.titleMedium)
            // The time would be read out every second.
            Text(stateOf(now), if (now.phase == Calls.Phase.Talking && !now.lost) Modifier else Modifier.semantics { liveRegion = LiveRegionMode.Polite }, Color(0xFFD5D8DE))
            if (now.phase == Calls.Phase.Talking && now.theirMute) Text("相手はマイクを切っています", color = Color(0xFFD5D8DE), textAlign = TextAlign.Center)
        }
        if (mine != null) Video(mine, Modifier.align(Alignment.TopEnd).padding(12.dp).size(108.dp, 160.dp).clip(RoundedCornerShape(12.dp)), isMirrored = line.isFront, isSmall = true, "自分の映像")
        Row(Modifier.align(Alignment.BottomCenter).fillMaxWidth().widthIn(max = 480.dp).padding(start = 12.dp, end = 12.dp, bottom = 32.dp), Arrangement.SpaceEvenly, Alignment.Top) {
            if (rings) {
                Round("出ない", Icons.Default.CallEnd, RED) { Calls.hang() }
                Round("出る", if (now.video) Icons.Default.Videocam else Icons.Default.Call, GREEN) { lasting.launch { Calls.accept() } }
            } else {
                Round(if (now.muted) "マイク オフ" else "マイク", if (now.muted) Icons.Default.MicOff else Icons.Default.Mic, isOn = now.muted) { Calls.mute(!now.muted) }
                Round("スピーカー", Icons.AutoMirrored.Filled.VolumeUp, isOn = Sound.isSpeaker) { Sound.choose(!Sound.isSpeaker) }
                Round(if (now.camera) "カメラ" else "カメラ オフ", if (now.camera) Icons.Default.Videocam else Icons.Default.VideocamOff, isOn = now.camera) { lasting.launch { Calls.camera(!now.camera) } }
                if (now.camera && line != null) Round("切り替え", Icons.Default.Cameraswitch) { line.turnCamera() }
                Round("終わる", Icons.Default.CallEnd, RED) { Calls.hang() }
            }
        }
    }
}

private val RED = Color(0xFFD3302F)
private val GREEN = Color(0xFF1E8E46)

@Composable private fun Round(name: String, icon: ImageVector, color: Color? = null, isOn: Boolean = false, act: () -> Unit) =
    Column(Modifier.widthIn(max = 84.dp), Arrangement.spacedBy(6.dp), Alignment.CenterHorizontally) {
        FilledIconButton(act, Modifier.size(60.dp), shape = CircleShape,
            colors = IconButtonDefaults.filledIconButtonColors(color ?: if (isOn) Color.White else Color(0x40FFFFFF), if (isOn) Color.Black else Color.White)) { Icon(icon, name, Modifier.size(28.dp)) }
        Text(name, Modifier.clearAndSetSemantics {}, Color.White, textAlign = TextAlign.Center, style = MaterialTheme.typography.labelMedium)
    }

@Composable private fun Video(track: VideoTrack, modifier: Modifier, isMirrored: Boolean, isSmall: Boolean, about: String) = key(track) {
    AndroidView({ context ->
        SurfaceViewRenderer(context).apply {
            layoutParams = ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
            if (isSmall) setZOrderMediaOverlay(true)
            init(CallLink.egl.eglBaseContext, null)
            setScalingType(if (isSmall) RendererCommon.ScalingType.SCALE_ASPECT_FILL else RendererCommon.ScalingType.SCALE_ASPECT_FIT)
            setEnableHardwareScaler(true)
            maybe { track.addSink(this) }
        }
    }, modifier.semantics { contentDescription = about }, onRelease = { view ->
        // The call may be over and the track gone.
        maybe { track.removeSink(view) }
        view.release()
    }, update = { it.setMirror(isMirrored) })
}
