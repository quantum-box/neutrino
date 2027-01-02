package dev.musubi.app

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.Message
import androidx.compose.material.icons.automirrored.outlined.PlaylistAdd
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.outlined.CheckCircle
import androidx.compose.material.icons.outlined.Checklist
import androidx.compose.material.icons.outlined.Forum
import androidx.compose.material.icons.outlined.Person
import androidx.compose.material.icons.outlined.RadioButtonUnchecked
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedCard
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

/** The secretary: a chat with nobody else in it. Asking the AI is the only time that anything from
 * here can be read outside my devices. */
@Composable fun SecretaryTab() {
    val store = LocalStore.current
    val desk = store.desk
    if (!store.aiAllowed) return FormPage("秘書", null) { ConsentWords { store.aiAllowed = true } }
    if (desk == null) return Page(if (store.online) "秘書" else "接続中…", null) { Waiting() }
    key(desk.id) {
        Page(desk.name(store.me?.id ?: ""), null, actions = { SecretaryMenu() }, bottom = {
            // The bar with the tabs takes care of what is below.
            Box(Modifier.windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal))) {
                val stop = store.stop(desk)
                if (stop != null) StopNotice(stop, desk) else MessageInput(desk, "秘書に頼む", null)
            }
        }) { inside ->
            val here = Modifier.fillMaxSize().padding(inside)
            val isEmpty = store.messages[desk.id].orEmpty().none { it.kind != "people" && it.kind != "added" }
            if (isEmpty && desk.id !in store.hasEarlier && store.outgoing.none { it.roomId == desk.id }) NothingAsked(here)
            else MessageList(desk, here)
        }
    }
}

@Composable private fun SecretaryMenu() {
    val store = LocalStore.current
    var open by remember { mutableStateOf(false) }
    IconButton({ open = true }) { Icon(Icons.Default.MoreVert, "その他") }
    DropdownMenu(open, { open = false }) { DropdownMenuItem({ Text("秘書を使うのをやめる") }, { open = false; store.aiAllowed = false }) }
}

@Composable private fun NothingAsked(modifier: Modifier) =
    Column(modifier.verticalScroll(rememberScrollState()).padding(horizontal = 32.dp, vertical = 56.dp), Arrangement.spacedBy(8.dp), Alignment.CenterHorizontally) {
        Text("何を手伝いましょうか", style = MaterialTheme.typography.titleLarge, textAlign = TextAlign.Center)
        Text("例えば「土曜の10時に歯医者」「母への返信を考えて」のように書いてください。", color = LocalColors.current.quiet, textAlign = TextAlign.Center)
    }

/** Before anything goes to the AI for the first time. */
@Composable fun AiConsent(onClose: () -> Unit) {
    val store = LocalStore.current
    FormPage("秘書", onClose) { ConsentWords { store.aiAllowed = true; onClose() } }
}

@Composable private fun ColumnScope.ConsentWords(agree: () -> Unit) {
    Text("秘書は、頼んだことに答える AI です。用事を覚えて時刻に知らせたり、返信を下書きしたりします。")
    HorizontalDivider()
    Text("AI に渡るもの", Modifier.semantics { heading() }, style = MaterialTheme.typography.titleMedium)
    Given(Icons.AutoMirrored.Outlined.Message, "秘書に書いた文と、残っている用事")
    Given(Icons.Outlined.Forum, "あなたが選んだときだけ、そのトークの直近${Store.SHOWN_AT_MOST}件まで")
    Given(Icons.Outlined.Person, "あなたの名前と、渡したトークで話した人の名前")
    HorizontalDivider()
    Text("渡した内容は、このアプリのサーバーと、運営会社の AI 中継サービス（Tachyon）を通って、AI を提供する米国の Anthropic 社に届きます。サーバーと中継サービスには残しません。Anthropic 社には原則30日、規約違反の疑いがあると判定された場合は最長2年残ります。")
    Text("トークの会話を渡すと、そのトークの全員に「AI に渡しました」と表示されます。")
    Text("秘書がほかの人にメッセージを送ることはありません。")
    MainButton("同意して使う", onClick = agree)
    Quiet("この端末での設定です。あとから秘書の画面でやめられます。")
}

@Composable private fun Given(icon: ImageVector, text: String) = Row(horizontalArrangement = Arrangement.spacedBy(14.dp)) {
    Icon(icon, null, tint = LocalColors.current.accent)
    Text(text)
}

@Composable private fun Quiet(text: String, modifier: Modifier = Modifier) = Text(text, modifier, LocalColors.current.quiet, style = MaterialTheme.typography.bodyMedium)

private enum class SecretaryPicking { Show, Draft }

/** What the secretary said, with what came of it. */
@Composable fun AnswerView(message: Message, room: Room) {
    val answer = message.answer ?: return
    val store = LocalStore.current
    val nav = LocalNav.current
    var picking by remember { mutableStateOf<SecretaryPicking?>(null) }
    var busy by remember { mutableStateOf(false) }
    var silent by remember { mutableStateOf(false) }
    val state by LocalLifecycleOwner.current.lifecycle.currentStateFlow.collectAsStateWithLifecycle()
    LaunchedEffect(state.isAtLeast(Lifecycle.State.RESUMED), store.thinking == null, store.remindersAsked) { silent = !Reminders.isAllowed() }

    val all = store.messages[room.id].orEmpty()
    val request = remember(all, message.id) { requestOf(message, answer, all) }
    // The answer that needed a chat has come.
    val isSettled = all.any { it.answer?.to == answer.to && it.answer.wantsChat == false }

    fun use(draft: String, chat: String) {
        val old = store.drafts[chat].orEmpty()
        store.draft(if (old.isEmpty()) draft else old + "\n" + draft, chat)
        nav.openChat(chat)
    }
    fun change(task: Message.Answer.New) {
        busy = true
        lasting.launch {
            val worked = store.finish(task.id, false)
            busy = false
            if (worked && (task.dueAt ?: 0L) > now()) {
                Reminders.ask()
                silent = !Reminders.isAllowed()
            }
        }
    }

    val edge = Modifier.padding(horizontal = 14.dp)
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        // Said again when others came in between.
        if (request != null) Text("「$request」への返事", edge, LocalColors.current.quiet, style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
        answer.used?.let { Quiet("「${store.nameOfRoom(it.room)}」の会話${it.count}件を見て答えました", edge) }
        SelectionContainer {
            Text(answer.text, Modifier.background(LocalColors.current.received, RoundedCornerShape(18.dp)).padding(horizontal = 14.dp, vertical = 8.dp)
                .semantics { contentDescription = "秘書、${answer.text}" })
        }
        if (answer.wantsChat && !isSettled && store.thinking == null) OutlinedButton({ picking = SecretaryPicking.Show }) { Text("見せるトークを選ぶ") }
        for (task in answer.tasks) {
            val isProposed = task.state == Message.Answer.State.Proposed
            TaskLine(task, if (task.state == Message.Answer.State.Done) "（完了）" else "", if (isProposed) Icons.AutoMirrored.Outlined.PlaylistAdd else Icons.Outlined.Checklist)
            if (isProposed) TaskButton("用事に追加", "「${task.title}」を用事に追加", !busy) { change(task) }
        }
        if (silent && answer.tasks.any { it.state == Message.Answer.State.Open && (it.dueAt ?: 0L) > now() })
            Quiet("お知らせがオフのため、時刻になっても知らせません。スマートフォンの設定の「通知」でオンにできます。", edge)
        for (task in answer.done) {
            val isDone = task.state == Message.Answer.State.Done
            TaskLine(task, if (isDone) "（完了）" else "（完了を取り消しました）", if (isDone) Icons.Outlined.CheckCircle else Icons.Outlined.RadioButtonUnchecked)
            if (isDone) TaskButton("完了を取り消す", "「${task.title}」の完了を取り消す", !busy) { change(task) }
        }
        answer.draft?.let { draft ->
            // Its chat may be gone by now, or closed. And it may be meant for somebody else.
            val target = answer.used?.let { store.room(it.room) }?.takeIf { store.stop(it) == null }
            DraftCard(draft, target?.name(store.me?.id ?: ""), { target?.let { use(draft, it.id) } }) { picking = SecretaryPicking.Draft }
        }
    }
    when (picking) {
        SecretaryPicking.Show -> RoomPicker("見せるトーク", "選んだトークの直近${Store.SHOWN_AT_MOST}件までを AI に渡します。渡したことは、そのトークの全員に表示されます。", { picking = null }) {
            lasting.launch { store.answer(answer.to, it) }
        }
        SecretaryPicking.Draft -> RoomPicker("下書きを入れるトーク", "入力欄に入ります。まだ送信されません。", { picking = null }) { use(answer.draft.orEmpty(), it.id) }
        null -> {}
    }
}

/** What it is the answer to, if that does not stand right above. */
private fun requestOf(message: Message, answer: Message.Answer, all: List<Message>): String? {
    // What the list does not show between two people is not in between either.
    val shown = all.filter { it.kind != "people" && it.kind != "added" }
    val above = shown.getOrNull(shown.indexOfFirst { it.id == message.id } - 1) ?: return null
    if (above.clientId == answer.to || above.answer?.to == answer.to) return null
    return shown.lastOrNull { it.isText && it.clientId == answer.to }?.body
}

@Composable private fun TaskLine(task: Message.Answer.New, note: String, icon: ImageVector) =
    Row(Modifier.padding(horizontal = 14.dp), Arrangement.spacedBy(10.dp)) {
        Icon(icon, null, Modifier.size(20.dp), LocalColors.current.quiet)
        val quiet = LocalColors.current.quiet
        Text(buildAnnotatedString {
            append(task.title + note)
            task.dueAt?.let { withStyle(SpanStyle(quiet)) { append("　${it.day} ${it.clock}") } }
        }, style = MaterialTheme.typography.bodyMedium)
    }

@Composable private fun TaskButton(text: String, label: String, enabled: Boolean, onClick: () -> Unit) =
    OutlinedButton(onClick, Modifier.padding(horizontal = 14.dp).semantics { contentDescription = label }, enabled) { Text(text) }

/** It only fills in the text field; the person sends it. */
@Composable private fun DraftCard(draft: String, target: String?, onUse: () -> Unit, onPick: () -> Unit) =
    OutlinedCard(Modifier.widthIn(max = 320.dp)) {
        Column(Modifier.padding(14.dp), Arrangement.spacedBy(10.dp)) {
            Quiet("下書き")
            SelectionContainer { Text(draft) }
        }
        HorizontalDivider()
        if (target != null) {
            TextButton(onUse, Modifier.fillMaxWidth().heightIn(min = 48.dp)) { Text("「$target」の入力欄に入れる", textAlign = TextAlign.Center) }
            HorizontalDivider()
        }
        TextButton(onPick, Modifier.fillMaxWidth().heightIn(min = 48.dp)) { Text(if (target == null) "トークを選んで入力欄に入れる" else "ほかのトークを選ぶ", textAlign = TextAlign.Center) }
    }

/** Part of the screen, over what it was opened from. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable private fun SecretarySheet(title: String, close: String, onClose: () -> Unit, content: @Composable ColumnScope.() -> Unit) = ModalBottomSheet(onClose) {
    Row(Modifier.fillMaxWidth().padding(start = 20.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(title, Modifier.weight(1f).semantics { heading() }, style = MaterialTheme.typography.titleLarge)
        TextButton(onClose) { Text(close) }
    }
    Column(Modifier.fillMaxWidth().heightIn(min = 260.dp).verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 12.dp), Arrangement.spacedBy(14.dp), content = content)
}

/** One of several things to tap. */
@Composable private fun Choice(text: String, onClick: () -> Unit) =
    Text(text, Modifier.fillMaxWidth().clickable(role = Role.Button, onClick = onClick).heightIn(min = 52.dp).padding(vertical = 14.dp))

@Composable private fun RoomPicker(title: String, note: String, onClose: () -> Unit, onPick: (Room) -> Unit) {
    val store = LocalStore.current
    val rooms = store.rooms.filter { !it.isSecretary && store.stop(it) == null }
    SecretarySheet(title, "キャンセル", onClose) {
        // Above a list that may be long, so that nobody chooses without having seen it.
        Quiet(if (rooms.isEmpty()) "選べるトークがありません。" else note)
        Column { for (room in rooms) key(room.id) { Choice(room.name(store.me?.id ?: "")) { onClose(); onPick(room) }; HorizontalDivider() } }
    }
}

/** Ideas for a reply, or a summary, of the chat it is opened from. [onUse] puts a reply into the text field. */
@Composable fun AssistDialog(what: Store.Assist, room: Room, onUse: (String) -> Unit, onClose: () -> Unit) {
    val store = LocalStore.current
    SecretarySheet(if (what == Store.Assist.Replies) "返信の案" else "会話の要約", "閉じる", onClose) {
        if (!store.aiAllowed) ConsentWords { store.aiAllowed = true } else AssistResult(what, room) { onUse(it); onClose() }
    }
}

@Composable private fun AssistResult(what: Store.Assist, room: Room, onUse: (String) -> Unit) {
    val store = LocalStore.current
    var items by remember { mutableStateOf<List<String>?>(null) }
    var problem by remember { mutableStateOf<String?>(null) }
    var attempt by remember { mutableIntStateOf(0) }
    LaunchedEffect(attempt) {
        problem = null
        try { items = store.assist(what, room) } catch (e: CancellationException) { throw e } catch (e: Exception) { problem = e.message ?: "うまくいきませんでした。" }
    }
    val found = items
    val trouble = problem
    if (found != null) {
        if (what == Store.Assist.Replies) Column { for (item in found) { Choice(item) { onUse(item) }; HorizontalDivider() } }
        else SelectionContainer { Column(verticalArrangement = Arrangement.spacedBy(14.dp)) { for (item in found) Text(item) } }
        Quiet(if (what == Store.Assist.Replies) "選ぶと入力欄に入ります。まだ送信されません。" else "直近${Store.SHOWN_AT_MOST}件までの要約です。AI は間違えることがあります。")
    } else if (trouble != null) {
        Text(trouble)
        OutlinedButton({ attempt += 1 }) { Text("もう一度試す") }
    } else Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
        CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp)
        Quiet("考えています…")
    }
}
