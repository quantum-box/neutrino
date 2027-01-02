package dev.musubi.app

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.os.Build
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.AnimationVector1D
import androidx.compose.animation.core.animate
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.Image
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.offset
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.IntOffset
import kotlin.math.roundToInt
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Logout
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.automirrored.outlined.Chat
import androidx.compose.material.icons.automirrored.outlined.Notes
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Error
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.PersonOff
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.outlined.CalendarMonth
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.outlined.EmojiEmotions
import androidx.compose.material.icons.outlined.Flag
import androidx.compose.material.icons.outlined.GppMaybe
import androidx.compose.material.icons.outlined.Group
import androidx.compose.material.icons.outlined.HourglassEmpty
import androidx.compose.material.icons.outlined.Image
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material.icons.outlined.Poll
import androidx.compose.material.icons.outlined.SecurityUpdateWarning
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.SmallFloatingActionButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerEventTimeoutCancellationException
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.onLongClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.core.content.getSystemService
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.automirrored.outlined.Reply
import androidx.compose.material.icons.automirrored.outlined.Undo
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.AlertDialog
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.text.style.TextOverflow
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

@Composable fun ChatScreen(room: Room) = key(room.id) { RoomLook(room) { Chat(room) } }

@OptIn(ExperimentalLayoutApi::class)
@Composable private fun Chat(room: Room) {
    val (store, nav) = LocalStore.current to LocalNav.current
    // Stays open when the text field makes way for a notice.
    var dialog: ChatDialog? by remember { mutableStateOf(null) }
    val isWithBot = !room.isSecretary && room.members.any { it.isBot }
    Page(room.name(store.me?.id ?: ""), { nav.back() }, actions = {
        if (canCall(room, store)) CallButtons(room)
        if (!room.isSecretary) IconButton({ nav.open(Screen.ChatInfo(room.id)) }) {
            if (room.kind == "group") Icon(Icons.Outlined.Group, "メンバー") else Icon(Icons.Outlined.Info, "トークの情報")
        }
    }, bottom = {
        Column {
            val colors = LocalColors.current
            val time = if (colors.theme == Theme.Windows) daytime() else null
            // A light in the window while somebody is there, and after they spoke last. Makes way for the keyboard.
            if (time != null && !WindowInsets.isImeVisible) Town(listOf(store.typing[room.id] != null || room.lastMessage?.let { it.senderId != store.me?.id } == true), time, Modifier.fillMaxWidth().height(64.dp))
            Column(Modifier.fillMaxWidth().then(if (time != null) Modifier.background(time.near) else Modifier).windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal + WindowInsetsSides.Bottom))) {
                val stop = store.stop(room)
                if (stop != null) StopNotice(stop, room) else {
                    if (isWithBot) Text("人ではなくボットです。ここに書いたことは、ボットを動かしている人が読めます。", Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 8.dp),
                        if (time != null) Color.White else LocalColors.current.quiet, textAlign = TextAlign.Center, style = MaterialTheme.typography.bodySmall)
                    MessageInput(room, if (room.isSecretary) "秘書に頼む" else "メッセージ", if (room.isSecretary || isWithBot) null else { it -> dialog = it })
                }
            }
        }
    }) { MessageList(room, Modifier.fillMaxSize().padding(it)) }
    when (val open = dialog) {
        is ChatDialog.NewPoll -> PollDialog(room, { dialog = null }, open.title)
        is ChatDialog.NewPlan -> PlanDialog(room, null, { dialog = null }, open.title)
        is ChatDialog.Assist -> AssistDialog(open.what, room, { idea ->
            val old = store.drafts[room.id] ?: ""
            store.draft(old + (if (old.isBlank()) "" else "\n") + idea, room.id)
        }) { dialog = null }
        else -> {}
    }
}

sealed interface ChatDialog {
    data class NewPoll(val title: String) : ChatDialog
    data class NewPlan(val title: String) : ChatDialog
    data class Change(val card: Card) : ChatDialog
    data class Assist(val what: Store.Assist) : ChatDialog
}

/** Everything said in a chat, the newest at the bottom. [extra] comes right below what somebody said. */
@Composable fun MessageList(room: Room, modifier: Modifier, extra: @Composable (Message) -> Unit = {}) = key(room.id) {
    val store = LocalStore.current
    val me = store.me?.id ?: ""
    val all = store.messages[room.id]
    // Between two people, who is there goes without saying.
    val messages = remember(all, room.kind) { all.orEmpty().filter { room.kind == "group" || it.kind != "people" && it.kind != "added" } }
    val newestFirst = remember(messages) { messages.asReversed() }
    // The last message of mine that someone has read. Only that one says so.
    val read = remember(all, room, me) { lastRead(room, all.orEmpty(), me) }
    val outgoing = store.outgoing.filter { it.roomId == room.id }
    val photos = store.photos.filter { it.roomId == room.id }
    var opened: Message? by remember { mutableStateOf(null) }
    val typing = store.typing[room.id]?.user
    val isThinking = room.isSecretary && store.thinking != null
    val canPost = !room.isSecretary && room.members.none { it.isBot } && store.stop(room) == null
    var dialog: ChatDialog? by remember { mutableStateOf(null) }
    val list = rememberLazyListState()
    val scope = rememberCoroutineScope()
    // The one that somebody asked to see.
    var found: Long? by remember { mutableStateOf(null) }
    // Where what I had not read begins. It stays while the chat is open.
    val readBefore = remember { room.reads[me] ?: 0L }
    var firstNew: Long? by remember { mutableStateOf(null) }
    var hasLooked by remember { mutableStateOf(false) }

    /** [part]: how far up the screen it should stand. */
    suspend fun goTo(seq: Long, part: Float) {
        // The rows and their places as they are after the next frame.
        withFrameNanos {}
        val row = store.messages[room.id].orEmpty().filter { room.kind == "group" || it.kind != "people" && it.kind != "added" }.asReversed().indexOfFirst { it.seq == seq }
        if (row < 0) return
        val below = store.photos.count { it.roomId == room.id } + store.outgoing.count { it.roomId == room.id } + (if (store.typing[room.id] != null) 1 else 0) + if (room.isSecretary && store.thinking != null) 1 else 0
        list.scrollToItem(row + below, -(list.layoutInfo.viewportSize.height * part).toInt())
    }
    fun show(seq: Long) { scope.launch {
        if (!store.reach(room.id, seq)) return@launch
        goTo(seq, 0.5f)
        found = seq
        delay(1600)
        if (found == seq) found = null
    } }
    val jump = store.jump?.takeIf { it.room == room.id }
    LaunchedEffect(jump, all != null) { if (jump != null && all != null) { store.jump = null; hasLooked = true; show(jump.seq) } }
    LaunchedEffect(all, store.isCaughtUp) {
        if (hasLooked || all == null || jump != null) return@LaunchedEffect
        val first = if (room.isSecretary) null else messages.firstOrNull { it.seq > readBefore && it.isSaid && it.senderId != me }?.seq
        val isNew = first != null && firstNew == null
        firstNew = first
        // More may still come from while the app was closed.
        if (store.isCaughtUp) hasLooked = true
        if (isNew) goTo(first, 0.7f)
    }

    // What comes while the chat is open comes in with a movement. Not what is only loaded, nor what was waiting before.
    val arrivals = remember { mutableMapOf<String, Animatable<Float, AnimationVector1D>>() }
    val waitedBefore = remember { outgoing.map { it.id }.toSet() }
    val knownUntil = remember { longArrayOf(Long.MAX_VALUE) }
    if (all != null && (knownUntil[0] == Long.MAX_VALUE || !store.isCaughtUp)) knownUntil[0] = all.lastOrNull()?.seq ?: 0L
    /** Where its movement is. What I sent goes on with the one that began before it was out. */
    fun arrival(message: Message): Animatable<Float, AnimationVector1D>? = arrivals[message.clientId]
        ?: if (message.seq > knownUntil[0] && (message.senderId != me || message.answer != null)) Animatable(0f).also { arrivals[message.clientId] = it } else null

    // The list holds on to what is on screen. At the end, and for what I just sent, it goes to the newest.
    val (sent, last) = (photos.lastOrNull()?.id ?: outgoing.lastOrNull()?.id) to messages.lastOrNull()
    val end = listOf(sent, last?.seq, typing, isThinking)
    val before = remember { arrayOf(end) }
    SideEffect {
        if (end == before[0]) return@SideEffect
        val isMine = sent != null && sent != before[0][0] || last?.senderId == me && last.seq != before[0][1]
        if (isMine || list.firstVisibleItemIndex == 0 && list.firstVisibleItemScrollOffset < 100) list.requestScrollToItem(0)
        before[0] = end
    }

    Box(modifier) {
        if (room.isSecretary && all != null && messages.isEmpty() && outgoing.isEmpty())
            ChatEmptyNotice(Icons.AutoMirrored.Outlined.Chat, "何を手伝いましょうか", "例えば「土曜の10時に歯医者」「母への返信を考えて」のように書いてください。")
        LazyColumn(Modifier.fillMaxSize(), list, PaddingValues(16.dp, 10.dp), reverseLayout = true) {
            if (isThinking) item("thinking") { Aside("考えています…") }
            if (typing != null) item("typing") { Aside("${store.user(typing).name}さんが入力中…") }
            items(photos.asReversed(), { "photo:${it.id}" }) { SendingPhotoBubble(it) }
            items(outgoing.asReversed(), { "out:${it.id}" }) { Arriving(if (it.id in waitedBefore) null else arrivals.getOrPut(it.id) { Animatable(0f) }, true) { Pending(it) } }
            itemsIndexed(newestFirst, { _, message -> "in:${message.seq}" }) { index, message ->
                Arriving(arrival(message), message.senderId == me && message.answer == null) { MessageRow(message, newestFirst.getOrNull(index + 1), room, read?.takeIf { it.first == message.seq }?.second, message.seq == firstNew, message.seq == found, canPost, { dialog = it }, { opened = message }, ::show, extra) }
            }
            if (room.id in store.hasEarlier) item("earlier") {
                Box(Modifier.fillMaxWidth(), Alignment.Center) { TextButton({ store.showEarlier(room.id) }, colors = ButtonDefaults.textButtonColors(contentColor = LocalColors.current.run { over ?: accent })) { Text("以前のメッセージを表示") } }
            }
        }
        val isAway by remember { derivedStateOf { list.firstVisibleItemIndex > 1 } }
        if (isAway) SmallFloatingActionButton({ scope.launch { list.scrollToItem(0) } }, Modifier.align(Alignment.BottomEnd).padding(12.dp).size(48.dp),
            containerColor = MaterialTheme.colorScheme.surfaceContainerHighest, contentColor = MaterialTheme.colorScheme.onSurface) { Icon(Icons.Default.KeyboardArrowDown, "最新のメッセージへ") }
    }
    opened?.let { message -> message.photo?.let { PhotoPage(message, it) { opened = null } } }
    when (val open = dialog) {
        is ChatDialog.NewPoll -> PollDialog(room, { dialog = null }, open.title)
        is ChatDialog.NewPlan -> PlanDialog(room, null, { dialog = null }, open.title)
        is ChatDialog.Change -> PlanDialog(room, open.card, { dialog = null })
        else -> {}
    }
}

/** Its place, and how many have read it. */
private fun lastRead(room: Room, all: List<Message>, me: String): Pair<Long, Int>? {
    if (room.isSecretary) return null
    val here = room.members.map { it.id }.toSet() - me
    val reads = room.reads.filter { it.key in here }
    val most = reads.values.maxOrNull() ?: return null
    // Whoever came later has not seen it, although their place in the chat is further on.
    val newcomers = all.filter { it.kind == "people" }.map { it.seq to it.change?.came.orEmpty() }
    return all.asReversed().asSequence().filter { it.isSaid && it.senderId == me && it.seq <= most }.map { message ->
        val later = newcomers.filter { it.first > message.seq }.flatMap { it.second }.toSet()
        message.seq to reads.count { it.value >= message.seq && it.key !in later }
    }.firstOrNull { it.second > 0 }
}

@Composable private fun Quiet(text: String, modifier: Modifier = Modifier, align: TextAlign? = null, color: Color = LocalColors.current.run { over ?: quiet }) =
    Text(text, modifier, color, textAlign = align, style = MaterialTheme.typography.bodySmall)

@Composable private fun Aside(text: String) = Quiet(text, Modifier.fillMaxWidth().padding(top = 10.dp))

/** Something that happened, rather than something said. */
@Composable private fun Event(text: String) = Quiet(text, Modifier.padding(vertical = 6.dp), TextAlign.Center)

@Composable private fun MessageRow(message: Message, previous: Message?, room: Room, readers: Int?, isFirstNew: Boolean, isFound: Boolean, canPost: Boolean, open: (ChatDialog) -> Unit, view: () -> Unit, show: (Long) -> Unit, extra: @Composable (Message) -> Unit) {
    val store = LocalStore.current
    val mine = message.senderId == store.me?.id && message.answer == null
    val pause = previous == null || message.createdAt - previous.createdAt > 30 * 60_000 || message.createdAt.date != previous.createdAt.date
    val newSpeaker = pause || previous.senderId != message.senderId || !previous.isSaid || message.answer != null || previous.answer != null || message.missing > 0
    val light by animateColorAsState(if (isFound) LocalColors.current.accent.copy(alpha = 0.3f) else Color.Transparent, tween(400))
    Column(Modifier.fillMaxWidth().background(light, RoundedCornerShape(18.dp)).padding(top = if (newSpeaker) 10.dp else 2.dp), Arrangement.spacedBy(4.dp), Alignment.CenterHorizontally) {
        if (pause) Text(buildAnnotatedString { withStyle(SpanStyle(fontWeight = FontWeight.Bold)) { append(message.createdAt.day) }; append(" ${message.createdAt.clock}") },
            Modifier.padding(vertical = 10.dp).semantics { heading() }, LocalColors.current.run { over ?: quiet }, style = MaterialTheme.typography.bodySmall)
        if (isFirstNew) Row(Modifier.fillMaxWidth().padding(vertical = 8.dp).semantics(mergeDescendants = true) { heading() }, Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
            HorizontalDivider(Modifier.weight(1f))
            Text("ここから未読", color = LocalColors.current.run { over ?: accent }, style = MaterialTheme.typography.labelMedium)
            HorizontalDivider(Modifier.weight(1f))
        }
        if (message.missing > 0) Event("この前に、届かなかったメッセージが${message.missing}件あります")
        if (message.isSaid) Row(Modifier.fillMaxWidth()) {
            // In a group, whose words these are.
            if (!mine && room.kind == "group" && message.answer == null) Box(Modifier.width(40.dp)) { if (newSpeaker) store.user(message.senderId).let { Avatar(it.name, size = 32.dp, id = it.id) } }
            Column(Modifier.weight(1f).padding(start = if (mine) 48.dp else 0.dp, end = if (mine) 0.dp else 48.dp), Arrangement.spacedBy(4.dp), if (mine) Alignment.End else Alignment.Start) {
            // Between two people the name goes without saying, unless it is somebody else.
            if (!mine && newSpeaker && message.answer == null && (room.kind == "group" || room.members.none { it.id == message.senderId }))
                Text(store.user(message.senderId).name, Modifier.padding(start = 14.dp).clearAndSetSemantics {}, if (LocalColors.current.theme == Theme.People) Tone.of(message.senderId).ink(LocalColors.current.dark) else LocalColors.current.run { over ?: quiet },
                    fontWeight = if (LocalColors.current.theme == Theme.People) FontWeight.Bold else null, style = MaterialTheme.typography.bodySmall)
            if (message.card != null) CardView(message.card, room) { open(ChatDialog.Change(message.card)) }
            else if (message.answer != null) AnswerView(message, room)
            else if (message.call != null) CallBubble(message, message.call, room, mine)
            else Answerable(canPost, mine, { store.reply(message) }) {
                WithMenu(message, room, mine, canPost, open) { onMenu ->
                    if (message.photo != null) PhotoBubble(message, message.photo, mine, onMenu, view)
                    else if (message.drawn != null) DrawnBubble(message, message.drawn, mine, onMenu)
                    else if (message.sticker != null) StickerBubble(message, message.sticker, mine, onMenu)
                    else Said(message, mine, onMenu, show)
                }
            }
            val reacted = message.reactions.sumOf { it.who.size }
            val hadNone = remember { reacted == 0 }
            if (reacted > 0) Reacting(reacted, if (hadNone) 0 else reacted) { Reactions(message) }
            // It failed, or the app was closed, or this was written on another device.
            if (room.isSecretary && store.thinking == null && store.online && store.isUnanswered(message))
                OutlinedButton({ lasting.launch { store.answer(message.clientId) } }) { Icon(Icons.Default.Refresh, null, Modifier.size(18.dp)); Text("返事をもらう", Modifier.padding(start = 8.dp)) }
            extra(message)
            if (readers != null) Quiet(if (room.kind == "group") "既読 $readers" else "既読", Modifier.padding(end = 4.dp))
        } } else if (message.kind != "lost") Event(store.text(message))
    }
}

/** Pulled to the left, it is answered. The other way is how one goes back. */
@Composable private fun Answerable(canPost: Boolean, mine: Boolean, answer: () -> Unit, content: @Composable () -> Unit) {
    val touch = LocalHapticFeedback.current
    val enough = with(LocalDensity.current) { 56.dp.toPx() }
    var pulled by remember { mutableFloatStateOf(0f) }
    val pull = rememberDraggableState { by ->
        val before = pulled
        pulled = (pulled + by).coerceIn(-enough * 1.25f, 0f)
        if (before > -enough && pulled <= -enough) touch.performHapticFeedback(HapticFeedbackType.LongPress)
    }
    // As wide as the chat, so that a short message is as easy to catch as a long one.
    Box(Modifier.fillMaxWidth().draggable(pull, Orientation.Horizontal, canPost, onDragStopped = {
        if (pulled <= -enough) answer()
        animate(pulled, 0f) { now, _ -> pulled = now }
    }), if (mine) Alignment.CenterEnd else Alignment.CenterStart) {
        if (pulled < 0) Box(Modifier.align(Alignment.CenterEnd).graphicsLayer {
            val part = (-pulled / enough).coerceIn(0f, 1f)
            alpha = part; scaleX = 0.6f + 0.4f * part; scaleY = scaleX
        }.size(36.dp).background(if (pulled <= -enough) LocalColors.current.fill else LocalColors.current.received, CircleShape), Alignment.Center) {
            Icon(Icons.AutoMirrored.Outlined.Reply, null, Modifier.size(20.dp), if (pulled <= -enough) Color.White else LocalColors.current.quiet)
        }
        Box(Modifier.offset { IntOffset(pulled.roundToInt(), 0) }) { content() }
    }
}

/** With a corner that points to whoever speaks, in the theme with the strongest forms. */
@Composable private fun bubbleShape(mine: Boolean): RoundedCornerShape = when (LocalColors.current.theme) {
    Theme.People -> if (mine) RoundedCornerShape(20.dp, 8.dp, 20.dp, 20.dp) else RoundedCornerShape(8.dp, 20.dp, 20.dp, 20.dp)
    Theme.Sunny -> RoundedCornerShape(22.dp)
    else -> RoundedCornerShape(18.dp)
}

/** [quote] stands above the text, in the same bubble. */
@Composable private fun Bubble(text: AnnotatedString, mine: Boolean, modifier: Modifier = Modifier, quote: (@Composable () -> Unit)? = null) {
    val colors = LocalColors.current
    Column(Modifier.widthIn(max = 480.dp).clip(bubbleShape(mine)).background(if (mine) colors.bubble else colors.received).then(modifier)
        .then(if (quote != null) Modifier.width(IntrinsicSize.Max).padding(start = 6.dp, end = 6.dp, top = 6.dp, bottom = 8.dp) else Modifier.padding(horizontal = 14.dp, vertical = 8.dp)), Arrangement.spacedBy(6.dp)) {
        quote?.invoke()
        Text(text, if (quote != null) Modifier.padding(horizontal = 8.dp) else Modifier, color = if (mine) colors.bubbleText else MaterialTheme.colorScheme.onSurface)
    }
}

/** Who said what is answered, and the beginning of it, set apart from the answer. */
@Composable private fun Quote(reply: Message.Reply, roomId: String, mine: Boolean, modifier: Modifier = Modifier) {
    val colors = LocalColors.current
    val text = if (mine) colors.bubbleText else MaterialTheme.colorScheme.onSurface
    val mark = if (mine) colors.bubbleText else colors.accent
    Row(Modifier.fillMaxWidth().height(IntrinsicSize.Min).clip(RoundedCornerShape(12.dp)).background(if (mine) text.copy(alpha = 0.16f) else MaterialTheme.colorScheme.surface.copy(alpha = 0.6f)).then(modifier), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.width(4.dp).fillMaxHeight().background(mark))
        QuoteWords(reply, LocalStore.current.called(reply.of), mark, text, Modifier.weight(1f).padding(horizontal = 8.dp, vertical = 6.dp))
        QuotePicture(reply, roomId, Modifier.padding(end = 6.dp, top = 6.dp, bottom = 6.dp))
    }
}

@Composable private fun QuoteWords(reply: Message.Reply, title: String, mark: Color, text: Color, modifier: Modifier) = Column(modifier) {
    Text(title, color = mark, style = MaterialTheme.typography.labelMedium, fontWeight = FontWeight.Bold, maxLines = 1, overflow = TextOverflow.Ellipsis)
    Text(reply.words, color = text.copy(alpha = 0.8f), style = MaterialTheme.typography.bodySmall, maxLines = 2, overflow = TextOverflow.Ellipsis)
}

/** The photo or sticker that is answered, if this device has it. The words beside it say what it is. */
@Composable private fun QuotePicture(reply: Message.Reply, roomId: String, modifier: Modifier) {
    val store = LocalStore.current
    val shape = modifier.size(40.dp).clip(RoundedCornerShape(8.dp))
    if (reply.kind == Sticker.KIND) Sticker.known(reply.body)?.let { Image(painterResource(it.picture), null, shape) }
    if (reply.kind != "photo" && (reply.kind != Sticker.KIND || reply.body != Sticker.OWN)) return
    val about = store.messages[roomId]?.firstOrNull { it.clientId == reply.to && it.senderId == reply.of }
    val drawn = about?.drawn?.picture
    val photo = drawn ?: about?.photo ?: return
    var image: ImageBitmap? by remember(photo.file) { mutableStateOf(null) }
    LaunchedEffect(photo.file, store.online) {
        if (image == null) try { image = (if (drawn != null) Photos.sticker(photo, roomId, store.token) else Photos.image(photo, roomId, store.token, 200)).asImageBitmap() } catch (e: CancellationException) { throw e } catch (_: Exception) {}
    }
    image?.let { Image(it, null, shape, contentScale = if (drawn != null) ContentScale.Fit else ContentScale.Crop) }
}

private fun Store.called(id: String) = if (id == me?.id) "自分" else user(id).name

/** What somebody wrote. */
@Composable private fun Said(message: Message, mine: Boolean, onMenu: () -> Unit, show: (Long) -> Unit) {
    val store = LocalStore.current
    val colors = LocalColors.current
    val link = if (mine) colors.bubbleLink else colors.accent
    val browser = LocalUriHandler.current
    val text = remember(message.body, link, mine) {
        // Not every device can call.
        linked(message.body, SpanStyle(link, textDecoration = if (mine) TextDecoration.Underline else TextDecoration.None)) { url -> maybe { browser.openUri(url) } }
    }
    val reply = message.reply
    val about = reply?.let { "、${store.called(it.of)}の「${it.words}」への返信" } ?: ""
    Bubble(text, mine, Modifier.semantics(mergeDescendants = true) {
        contentDescription = "${if (mine) "自分" else store.user(message.senderId).name}$about、${message.body}"
        stateDescription = message.createdAt.clock
        onLongClick("メニューを開く") { onMenu(); true }
    }, reply?.let { { Quote(it, message.roomId, mine, it.seq?.let { seq -> Modifier.clickable(onClickLabel = "元のメッセージを見る") { show(seq) } } ?: Modifier) } })
}

/** The ones on offer. Others show too, if a newer app sends them. */
private val reactions = listOf("👍", "❤️", "😂", "😮", "😢", "🙏")

/** Everything that can be done about something that was said is behind a long press. */
@Composable private fun WithMenu(message: Message, room: Room, mine: Boolean, canPost: Boolean, open: (ChatDialog) -> Unit, content: @Composable (() -> Unit) -> Unit) {
    val (store, nav) = LocalStore.current to LocalNav.current
    val context = LocalContext.current
    val touch = LocalHapticFeedback.current
    var menu by remember { mutableStateOf(false) }
    var unsending by remember { mutableStateOf(false) }
    val show by rememberUpdatedState { touch.performHapticFeedback(HapticFeedbackType.LongPress); menu = true }
    Box(Modifier.pointerInput(Unit) {
        // Before the links get to see it, so that a long press on one opens the menu too.
        awaitEachGesture {
            awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
            try { withTimeout(viewConfiguration.longPressTimeoutMillis) { waitForUpOrCancellation(PointerEventPass.Initial) } } catch (_: PointerEventTimeoutCancellationException) {
                show()
                do {
                    val event = awaitPointerEvent(PointerEventPass.Initial)
                    event.changes.forEach { it.consume() }
                } while (event.changes.any { it.pressed })
            }
        }
    }) {
        content { menu = true }
        DropdownMenu(menu, { menu = false }) {
            @Composable fun choice(text: String, icon: ImageVector, color: Color = Color.Unspecified, act: () -> Unit) = MenuChoice(text, icon, color) { menu = false; act() }
            if (canPost) {
                val given = message.reactions.firstOrNull { store.me?.id in it.who }?.emoji
                Row(Modifier.padding(horizontal = 4.dp)) {
                    for (emoji in reactions) Box(Modifier.size(48.dp).clip(CircleShape).background(if (emoji == given) LocalColors.current.accent.copy(alpha = 0.2f) else Color.Transparent)
                        .selectable(emoji == given, role = Role.Button) { menu = false; touch.performHapticFeedback(HapticFeedbackType.Confirm); lasting.launch { store.react(if (emoji == given) null else emoji, message) } }, Alignment.Center) {
                        // As large at every text size: there is no more room.
                        Text(emoji, fontSize = with(LocalDensity.current) { 26.dp.toSp() })
                    }
                }
                HorizontalDivider()
            }
            Quiet(message.createdAt.clock + if (message.again) "・あとから届きました" else "", Modifier.padding(horizontal = 12.dp, vertical = 8.dp), color = LocalColors.current.quiet)
            if (canPost) choice("返信", Icons.AutoMirrored.Outlined.Reply) { store.reply(message) }
            if (message.isText) choice("コピー", Icons.Outlined.ContentCopy) { copyMessage(context, message.body) }
            // It may be from another phone, or from before this one.
            if (mine && message.drawn != null) choice("自分のスタンプに加える", Icons.Outlined.EmojiEmotions) { lasting.launch { store.keep(message) } }
            if (canPost && message.isText) {
                choice("投票にする", Icons.Outlined.Poll) { open(ChatDialog.NewPoll(message.body)) }
                choice("予定にする", Icons.Outlined.CalendarMonth) { open(ChatDialog.NewPlan(message.body)) }
            }
            if (canPost && mine && message.canBeUnsent) choice("送信を取り消す", Icons.AutoMirrored.Outlined.Undo, MaterialTheme.colorScheme.error) { unsending = true }
            // Where it is chosen what is shown to whom.
            if (!mine && !room.isSecretary && !store.user(message.senderId).isBot) choice("通報", Icons.Outlined.Flag) { nav.open(Screen.ChatInfo(room.id)) }
        }
    }
    if (unsending) AlertDialog({ unsending = false }, { TextButton({ unsending = false; lasting.launch { store.unsend(message) } }, colors = ButtonDefaults.textButtonColors(contentColor = MaterialTheme.colorScheme.error)) { Text("取り消す") } },
        dismissButton = { TextButton({ unsending = false }) { Text("やめる") } },
        title = { Text("送信を取り消しますか？") }, text = { Text("相手の画面からも消え、取り消したことが表示されます。もう読まれたり、コピーされたりしているかもしれません。") })
}

/** Below what they are about. A tap tells who they are from. */
@Composable private fun Reactions(message: Message) {
    val store = LocalStore.current
    val me = store.me?.id
    var who by remember { mutableStateOf(false) }
    fun names(of: Message.Reaction) = of.who.joinToString("、") { if (it == me) "自分" else store.user(it).name }
    Box {
        FlowRow(Modifier.clip(RoundedCornerShape(16.dp)).clickable(onClickLabel = "だれのリアクションか見る") { who = true }
            .clearAndSetSemantics { contentDescription = "リアクション、" + message.reactions.joinToString("、") { "${it.emoji} ${names(it)}" }; onClick("だれのリアクションか見る") { who = true; true } }
            .padding(vertical = 2.dp), Arrangement.spacedBy(4.dp), Arrangement.spacedBy(4.dp)) {
            for (it in message.reactions) Row(Modifier.background(if (me in it.who) LocalColors.current.accent.copy(alpha = 0.2f) else LocalColors.current.received, CircleShape).padding(horizontal = 10.dp, vertical = 4.dp), Arrangement.spacedBy(4.dp), Alignment.CenterVertically) {
                Text(it.emoji, style = MaterialTheme.typography.bodyMedium)
                if (it.who.size > 1) Text("${it.who.size}", style = MaterialTheme.typography.labelMedium)
            }
        }
        DropdownMenu(who, { who = false }) {
            for (it in message.reactions) Row(Modifier.padding(horizontal = 16.dp, vertical = 10.dp).widthIn(max = 260.dp), Arrangement.spacedBy(12.dp)) { Text(it.emoji); Text(names(it)) }
        }
    }
}

@Composable private fun MenuChoice(text: String, icon: ImageVector, color: Color = Color.Unspecified, act: () -> Unit) =
    DropdownMenuItem({ Text(text, color = color) }, act, leadingIcon = { Icon(icon, null, tint = if (color == Color.Unspecified) LocalColors.current.quiet else color) })

private fun copyMessage(context: Context, text: String) {
    context.getSystemService<ClipboardManager>()!!.setPrimaryClip(ClipData.newPlainText(null, text))
    // Newer systems say so themselves.
    if (Build.VERSION.SDK_INT < 33) Toast.makeText(context, "コピーしました", Toast.LENGTH_SHORT).show()
}

// Only characters that can stand in an address: Japanese text often follows without a space.
private const val REST = """[A-Za-z0-9\-._~:/?#\[\]@!$&'()*+,;=%]"""
private val address = Regex("""(?<![A-Za-z0-9])https?://$REST{1,2000}|(?<![A-Za-z0-9@._/-])(?:[a-z0-9-]+\.)+(?:com|net|org|info|jp|io|app|dev|me|tv)(?![A-Za-z0-9@-]|\.[A-Za-z0-9])(?::[0-9]{1,5})?(?:[/?#]$REST{0,2000})?""", RegexOption.IGNORE_CASE)
private val phone = Regex("""(?<![0-9A-Za-z+\-/.=])(?:\+[1-9][0-9]{0,2}|0)[0-9]{0,4}(?:[-() ]{0,2}[0-9]{1,4}){2,5}(?![0-9-])""")

internal data class Link(val start: Int, val length: Int, val url: String)

/** The web addresses and phone numbers in a [text], in order and not overlapping. */
internal fun links(text: String): List<Link> {
    // Regex.findAll copies the whole text for each one that it finds.
    fun <T : Any> each(what: Regex, take: (String, Int) -> T?): List<T> = buildList {
        val matcher = what.toPattern().matcher(text)
        while (matcher.find()) take(text.substring(matcher.start(), matcher.end()), matcher.start())?.let { add(it) }
    }
    val found = each(address) { said, start ->
        var end = said.length
        // Once, and then kept up to date: whoever wrote this may have put in very many.
        var open = said.count { it == ')' } - said.count { it == '(' }
        while (end > 0) {
            val last = said[end - 1]
            if (last == ')' && open > 0) open-- else if (last !in ".,;:!?'") break
            end--
        }
        val url = said.substring(0, end)
        // Android only knows the scheme in small letters.
        val full = if ("://" in url.take(8)) url.substringBefore(':').lowercase() + ":" + url.substringAfter(':') else "https://$url"
        if (url.endsWith("//")) null else Link(start, url.length, full)
    } + each(phone) { said, start ->
        val digits = said.filter { it.isDigit() || it == '+' }
        if (digits.count { it.isDigit() } in 10..13) Link(start, said.length, "tel:$digits") else null
    }
    var at = 0
    return found.sortedBy { it.start }.filter { link -> (link.start >= at).also { if (it) at = link.start + link.length } }
}

/** The text itself always stays as written. */
private fun linked(text: String, style: SpanStyle, open: (String) -> Unit): AnnotatedString = buildAnnotatedString {
    var at = 0
    for ((start, length, url) in links(text)) {
        append(text, at, start)
        withLink(LinkAnnotation.Url(url, TextLinkStyles(style)) { open(url) }) { append(text, start, start + length) }
        at = start + length
    }
    append(text, at, text.length)
}

/** Written here, but not out yet. */
@Composable private fun Pending(item: Outgoing) {
    val store = LocalStore.current
    var menu by remember { mutableStateOf(false) }
    Column(Modifier.fillMaxWidth().padding(start = 48.dp, top = 2.dp), Arrangement.spacedBy(4.dp), Alignment.End) {
        val sticker = item.sticker
        Box(Modifier.alpha(0.6f)) { if (sticker != null) StickerImage(sticker) else {
            val about = item.reply
            // From what is on screen: it will be looked up again once it is out.
            val quoted = about?.let { r -> store.messages[item.roomId]?.firstOrNull { it.clientId == r.to && it.senderId == r.of }?.quoted() ?: Message.Reply(r.to, r.of, null, "unknown", "") }
            Bubble(AnnotatedString(item.words), true, quote = quoted?.let { { Quote(it, item.roomId, true) } })
        } }
        val error = MaterialTheme.colorScheme.error
        if (item.held) Box {
            TextButton({ menu = true }, colors = ButtonDefaults.textButtonColors(contentColor = LocalColors.current.over ?: error)) { Icon(Icons.Default.Error, null, Modifier.size(18.dp)); Text("未送信", Modifier.padding(start = 6.dp)) }
            DropdownMenu(menu, { menu = false }) {
                MenuChoice("もう一度送信", Icons.Default.Refresh) { menu = false; store.retry(item) }
                MenuChoice("削除", Icons.Outlined.Delete, error) { menu = false; store.discard(item) }
            }
        } else if (!store.online) Quiet(if (item.isOld) "時間がたったので、自動では送りません" else "つながったら送ります")
        else store.waitingFor[item.roomId]?.let { Quiet(it) }
    }
}

/** The text field with its buttons. [open]: also polls, plans and the AI. */
@Composable fun MessageInput(room: Room, placeholder: String, open: ((ChatDialog) -> Unit)?) = key(room.id) {
    val store = LocalStore.current
    val colors = LocalColors.current
    val text = store.drafts[room.id] ?: ""
    // With the place of the cursor, which goes to the end when the text comes from elsewhere.
    var field by remember { mutableStateOf(TextFieldValue(text, TextRange(text.length))) }
    val touch = LocalHapticFeedback.current
    val tellsTyping = !room.isSecretary && room.members.none { it.isBot }
    var menu by remember { mutableStateOf(false) }
    var stickers by remember { mutableStateOf(false) }
    if (stickers) StickerSheet(room) { stickers = false }
    val context = LocalContext.current.applicationContext
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.PickMultipleVisualMedia(10)) { chosen ->
        // One by one: several large photos at once would take too much memory.
        if (chosen.isNotEmpty()) lasting.launch {
            val failed = chosen.count { uri -> Picture.from(context, uri)?.let { store.send(it, room.id) } == null }
            if (failed > 0) store.error = "${failed}枚の写真を読み込めませんでした。"
        }
    }
    val focus = remember { FocusRequester() }
    val replying = store.replying[room.id]
    val before = remember { arrayOf(replying?.id) }
    LaunchedEffect(replying?.id) { if (replying != null && replying.id != before[0]) focus.requestFocus(); before[0] = replying?.id }
    Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 8.dp), Arrangement.spacedBy(4.dp), Alignment.Bottom) {
        if (open != null) Box(Modifier.padding(bottom = 4.dp)) {
            IconButton({ menu = true }, Modifier.size(48.dp)) { Icon(Icons.Default.Add, "追加", tint = if (colors.sky != null) Color.White else LocalContentColor.current) }
            DropdownMenu(menu, { menu = false }) {
                @Composable fun choice(text: String, icon: ImageVector, what: ChatDialog) = MenuChoice(text, icon) { menu = false; open(what) }
                MenuChoice("写真", Icons.Outlined.Image) { menu = false; picker.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) }
                choice("投票", Icons.Outlined.Poll, ChatDialog.NewPoll(""))
                choice("予定", Icons.Outlined.CalendarMonth, ChatDialog.NewPlan(""))
                HorizontalDivider()
                Quiet("AI", Modifier.padding(horizontal = 12.dp, vertical = 8.dp), color = colors.quiet)
                choice("返信の案", Icons.AutoMirrored.Outlined.Chat, ChatDialog.Assist(Store.Assist.Replies))
                choice("会話の要約", Icons.AutoMirrored.Outlined.Notes, ChatDialog.Assist(Store.Assist.Summary))
            }
        }
        // One shape: what is answered belongs to what is being written.
        Column(Modifier.weight(1f).clip(RoundedCornerShape(28.dp)).background(colors.received)) {
            if (replying != null) Answering(replying)
            TextField(if (field.text == text) field else TextFieldValue(text, TextRange(text.length)), {
                // What is kept now: two changes may come before the first is on screen.
                val isNew = it.text != store.drafts[room.id].orEmpty()
                field = it
                if (isNew) store.draft(it.text, room.id)
                if (isNew && it.text.isNotBlank() && tellsTyping) store.sayTyping(room.id)
            }, Modifier.fillMaxWidth().focusRequester(focus), placeholder = { Text(placeholder) }, maxLines = 6,
                trailingIcon = if (open == null) null else ({ IconButton({ stickers = true }) { Icon(Icons.Outlined.EmojiEmotions, "スタンプ") } }), shape = RectangleShape,
                keyboardOptions = KeyboardOptions(KeyboardCapitalization.Sentences),
                colors = TextFieldDefaults.colors(focusedContainerColor = Color.Transparent, unfocusedContainerColor = Color.Transparent,
                    focusedIndicatorColor = Color.Transparent, unfocusedIndicatorColor = Color.Transparent))
        }
        // What is there now: a second tap may come before the field is seen to be empty.
        FilledIconButton({ store.drafts[room.id].orEmpty().trim().let { if (it.isNotEmpty()) { touch.performHapticFeedback(HapticFeedbackType.Confirm); store.say(it, room.id) } } }, Modifier.padding(bottom = 4.dp).size(48.dp), enabled = text.isNotBlank(),
            colors = IconButtonDefaults.filledIconButtonColors(colors.fill, Color.White, if (colors.sky != null) Color.White.copy(alpha = 0.25f) else Color.Unspecified, if (colors.sky != null) Color.White.copy(alpha = 0.7f) else Color.Unspecified)) { Icon(Icons.AutoMirrored.Filled.Send, "送信") }
    }
}

/** What the text will answer. A tap goes there. */
@Composable private fun Answering(message: Message) {
    val store = LocalStore.current
    val colors = LocalColors.current
    val reply = message.quoted()
    Row(Modifier.fillMaxWidth().clickable(onClickLabel = "元のメッセージを見る") { store.jump = Store.Jump(message.roomId, message.seq) }.padding(start = 16.dp, top = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(Icons.AutoMirrored.Outlined.Reply, null, Modifier.size(20.dp), colors.accent)
        QuoteWords(reply, if (reply.of == store.me?.id) "自分に返信" else "${store.user(reply.of).name}さんに返信", colors.accent, MaterialTheme.colorScheme.onSurface, Modifier.weight(1f).padding(horizontal = 10.dp, vertical = 8.dp))
        QuotePicture(reply, message.roomId, Modifier)
        IconButton({ store.stopReplying(message.roomId) }) { Icon(Icons.Default.Close, "返信をやめる", tint = colors.quiet) }
    }
    HorizontalDivider(Modifier.padding(horizontal = 16.dp))
}

/** Says why a page has nothing to show. */
@Composable internal fun ChatEmptyNotice(icon: ImageVector, title: String, text: String) =
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(32.dp), Arrangement.spacedBy(8.dp, Alignment.CenterVertically), Alignment.CenterHorizontally) {
        Icon(icon, null, Modifier.size(40.dp), LocalColors.current.quiet)
        Text(title, textAlign = TextAlign.Center, style = MaterialTheme.typography.titleLarge)
        Text(text, color = LocalColors.current.quiet, textAlign = TextAlign.Center)
    }

// Whom to trust

/** Takes the place of the text field until what changed is confirmed. */
@Composable fun StopNotice(stop: Store.Stop, room: Room) = key(room.id) {
    val store = LocalStore.current
    // What the person was asked about, so that the answer cannot be used for anything else.
    var asked: Store.Stop.Person? by remember { mutableStateOf(null) }
    var refusing: Store.Stop? by remember { mutableStateOf(null) }
    var busy by remember { mutableStateOf(false) }
    fun decide(who: List<User>, yes: Boolean) {
        busy = true
        lasting.launch { try { store.decide(who, room, yes) } finally { busy = false } }
    }
    val number = remember(stop) { ((stop as? Store.Stop.Person)?.doubt as? Store.Doubt.NewKey)?.let { store.number(stop.user, it.list) } }
    Surface(Modifier.fillMaxWidth().padding(12.dp), RoundedCornerShape(16.dp), MaterialTheme.colorScheme.surfaceContainer) {
        // At the largest text sizes it may take more than there is room for.
        Column(Modifier.heightIn(max = 360.dp).verticalScroll(rememberScrollState()).padding(16.dp), Arrangement.spacedBy(10.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Icon(symbol(stop), null)
                Text(title(stop, store), Modifier.semantics { heading() }, style = MaterialTheme.typography.titleMedium)
            }
            Text(explanation(stop, room, store), style = MaterialTheme.typography.bodyMedium)
            if (number != null) SelectionContainer {
                Text(number, Modifier.semantics { contentDescription = "確認番号 " + number.toList().joinToString(" ") }, fontWeight = FontWeight.Medium,
                    style = MaterialTheme.typography.titleLarge.copy(fontFeatureSettings = "tnum"))
            }
            when (stop) {
                is Store.Stop.Invited -> Choices("参加する", "断る", busy, { decide(stop.who, true) }) { refusing = stop }
                is Store.Stop.Another -> Choices("この端末で使う", if (room.isSecretary) null else "グループから退出", busy, { decide(stop.who, true) }) { refusing = stop }
                is Store.Stop.Person -> if (stop.doubt is Store.Doubt.NewKey || stop.doubt is Store.Doubt.Renamed)
                    OutlinedButton({ asked = stop }) { Text(if (stop.user.isBot) "確かめた" else "本人に確かめた") }
                else -> {}
            }
        }
    }
    asked?.let { about ->
        val (user, isName) = about.user to (about.doubt is Store.Doubt.Renamed)
        Confirm(if (!user.isBot) "${user.name}さん本人と話して確かめましたか？" else if (isName) "「${user.name}」という名前で使いますか？" else "ボットの画面の確認番号と同じでしたか？",
            if (!user.isBot) "このアプリのメッセージではなく、電話や対面で確かめてください。" else if (isName) "鍵は前と同じです。心当たりがないときは、続けないでください。" else "違うときは、続けないでください。",
            if (!user.isBot) "確かめた" else if (isName) "この名前で使う" else "同じだった", onNo = { asked = null }) { lasting.launch { store.accept(about, room) } }
    }
    when (val about = refusing) {
        is Store.Stop.Invited -> Confirm("招待を断りますか？", "断ったことは、グループに表示されます。ほかの端末でも、このグループには参加しません。", "断る", isDangerous = true, onNo = { refusing = null }) { decide(about.who, false) }
        is Store.Stop.Another -> Confirm("グループから退出しますか？", "この端末だけでなく、あなたのすべての端末で退出します。", "退出する", isDangerous = true, onNo = { refusing = null }) { decide(about.who, false) }
        else -> {}
    }
}

@Composable private fun Choices(yes: String, no: String?, busy: Boolean, onYes: () -> Unit, onNo: () -> Unit) =
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Button(onYes, enabled = !busy, colors = ButtonDefaults.buttonColors(LocalColors.current.fill, Color.White)) { Text(yes) }
        if (no != null) OutlinedButton(onNo, enabled = !busy, colors = ButtonDefaults.outlinedButtonColors(contentColor = MaterialTheme.colorScheme.error)) { Text(no) }
    }

private fun symbol(stop: Store.Stop): ImageVector = when (stop) {
    is Store.Stop.Person -> if (stop.doubt is Store.Doubt.Closed) Icons.Default.PersonOff else Icons.Outlined.GppMaybe
    is Store.Stop.Invited -> Icons.Outlined.Group
    is Store.Stop.Another -> Icons.Outlined.SecurityUpdateWarning
    Store.Stop.Starting -> Icons.Outlined.HourglassEmpty
    Store.Stop.Out -> Icons.AutoMirrored.Filled.Logout
    Store.Stop.Broken -> Icons.Outlined.GppMaybe
}

private fun title(stop: Store.Stop, store: Store): String = when (stop) {
    is Store.Stop.Person -> {
        val user = stop.user
        when (val doubt = stop.doubt) {
            is Store.Doubt.NewKey -> if (user.isBot) "${user.name}か確かめてください" else if (store.isAnew(user)) "${user.name}さんの新しいアカウントです" else "${user.name}さんか確かめてください"
            is Store.Doubt.Closed -> if (user.isBot) "このボットは削除されました" else "このアカウントは、もう使われていません"
            is Store.Doubt.Renamed -> "${doubt.before}${if (user.isBot) "" else "さん"}の名前が「${user.name}」に変わりました"
            Store.Doubt.Mismatch -> "${user.name}${if (user.isBot) "" else "さん"}の情報を確かめられません"
        }
    }
    is Store.Stop.Invited -> "参加しますか？"
    is Store.Stop.Another -> "この端末でも使いますか？"
    Store.Stop.Starting -> "準備しています"
    Store.Stop.Out -> "このグループには、もう参加していません"
    Store.Stop.Broken -> "このトークの情報を確かめられません"
}

private const val CONTRADICTS = "サーバーから届いた情報が、前と食い違っています。直るまで、このトークには送れません。"

private fun explanation(stop: Store.Stop, room: Room, store: Store): String = when (stop) {
    is Store.Stop.Person -> {
        val user = stop.user
        when (val doubt = stop.doubt) {
            is Store.Doubt.Closed -> (if (!user.isBot && doubt.begunAnew) "${user.name}さんは、アカウントをはじめ直しました。新しいアカウントから友だち申請が届きます。" else "") + "これまでの会話は残っています。"
            is Store.Doubt.NewKey -> if (user.isBot) "ボットの鍵が、この端末にまだ届いていません。追加した端末でアプリを開くと、自動で確かめます。急ぐときは、ボットの画面に出ている「確認番号」が下と同じか見てください。"
                else (if (store.isAnew(user)) "前と同じ ID です。はじめ直したのかもしれませんが、別の人のおそれもあります。" else if (store.isUnlisted(user.id)) "サーバーの公開の記録と合わない鍵です。別の人のおそれがあります。" else "この端末が知っている情報と違います。別の人のおそれがあります。") +
                    "電話で、相手のアカウントの画面にある「確認番号」が下と同じか聞いてください。会えるなら、QR コードを読み取っても確かめられます。"
            is Store.Doubt.Renamed -> if (user.isBot) "鍵は前と同じです。追加したときの名前と違うので、確かめてください。" else "ID は @${user.handle} です。別の人と入れ替わっていないか、電話などで本人に確かめてください。"
            Store.Doubt.Mismatch -> CONTRADICTS
        }
    }
    is Store.Stop.Another -> if (room.isSecretary) "前の端末を外したため、確かめています。この部屋にいるのは、あなただけです。"
        else "あなたのアカウントは、このグループに入っています。${names(stop.who)}がいます。心当たりがあれば、この端末でも使えます。"
    is Store.Stop.Invited -> "${names(stop.who)}がいます。知らない人がいるときは、断れます。断ったことは、グループに表示されます。"
    Store.Stop.Starting -> "ほかの端末か、グループを作った人の端末がつながると、使えるようになります。"
    Store.Stop.Out -> "これまでの会話は、この端末に残っています。"
    Store.Stop.Broken -> CONTRADICTS
}

private fun names(users: List<User>): String = users.joinToString("、") { if (it.handle.isEmpty()) it.name else "${it.name}（@${it.handle}）" }
