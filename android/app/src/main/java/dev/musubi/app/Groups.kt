package dev.musubi.app

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.Logout
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.outlined.Feedback
import androidx.compose.material.icons.outlined.Notifications
import androidx.compose.material.icons.outlined.NotificationsOff
import androidx.compose.material.icons.outlined.PersonAdd
import androidx.compose.material.icons.outlined.PersonRemove
import androidx.compose.material.icons.outlined.VerifiedUser
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import java.util.UUID
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

@Composable fun NewGroupScreen() {
    val store = LocalStore.current
    val nav = LocalNav.current
    val work = rememberLasting()
    var title by rememberSaveable { mutableStateOf("") }
    var picked by rememberSaveable { mutableStateOf(emptySet<String>()) }
    // The same for every try, so that there is only one group.
    val id = rememberSaveable { UUID.randomUUID().toString().replace("-", "") }
    val friends = store.friends.filter { !it.isBot }
    val members = friends.map { it.id }.filter { it in picked }
    PickPage("グループを作成", nav::back, "作成", title.isNotBlank() && members.isNotEmpty(), work, {
        store.createGroup(id, title.trim(), members)
        // They may have gone elsewhere meanwhile.
        if (nav.top == Screen.NewGroup) nav.openChat(id)
    }) {
        OutlinedTextField(title, { title = it }, Modifier.fillMaxWidth(), enabled = !work.busy, label = { Text("グループの名前") }, singleLine = true)
        Part("メンバー") { FriendPicker(friends, picked, !work.busy) { picked = it } }
        // A grey button alone does not say what it waits for.
        val missing = listOfNotNull("グループの名前".takeIf { title.isBlank() }, "メンバー".takeIf { members.isEmpty() })
        if (missing.isNotEmpty()) Text("${missing.joinToString("と")}を${if (title.isBlank()) "決める" else "選ぶ"}と、作成できます。", color = LocalColors.current.quiet, style = MaterialTheme.typography.bodyMedium)
    }
}

private enum class InfoPart { AddMembers, Report }

@Composable fun ChatInfoScreen(room: Room) {
    val store = LocalStore.current
    val nav = LocalNav.current
    var part: InfoPart? by rememberSaveable(room.id) { mutableStateOf(null) }
    var member: String? by rememberSaveable(room.id) { mutableStateOf(null) }
    val close = { part = null; member = null }
    BackHandler(part != null || member != null) { close() }
    val shown = room.members.firstOrNull { it.id == member }
    when {
        part == InfoPart.AddMembers -> AddMembersPage(room, close)
        part == InfoPart.Report -> ReportPage(room, close)
        shown != null -> MemberPage(shown, close)
        room.kind == "group" -> GroupInfo(room, { part = it }, { member = it.id })
        else -> PairInfo(room, nav::back) { part = InfoPart.Report }
    }
    // They were taken out meanwhile.
    LaunchedEffect(member != null && shown == null) { if (shown == null) member = null }
}

/** The people in a group. Those who are not friends yet can be added from here. */
@Composable private fun GroupInfo(room: Room, open: (InfoPart) -> Unit, show: (User) -> Unit) {
    val store = LocalStore.current
    val nav = LocalNav.current
    val work = rememberLasting()
    var title by rememberSaveable(room.title) { mutableStateOf(room.title) }
    var removing: User? by remember { mutableStateOf(null) }
    var leaving by remember { mutableStateOf(false) }
    var forgetting by remember { mutableStateOf(false) }
    val stop = store.stop(room)
    val usable = stop == null && !work.busy
    val name = title.trim()
    fun home() { if (nav.top == Screen.ChatInfo(room.id)) nav.home() }

    FormPage("グループ", nav::back) {
        Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
            OutlinedTextField(title, { title = it }, Modifier.weight(1f), enabled = usable, label = { Text("グループの名前") }, singleLine = true)
            if (name.isNotEmpty() && name != room.title) TextButton({ work.run { store.rename(room, name) } }, enabled = usable) { Text("変更") }
        }
        Part("メンバー") {
            for (user in room.members) {
                val isPlain = user.id == store.me?.id || user.handle.isEmpty()
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    MemberRow(user, Modifier.weight(1f).then(if (isPlain) Modifier else Modifier.clickable { show(user) }))
                    // Someone in doubt can still be taken out.
                    if (!isPlain) MemberMenu(user.name, usable || !work.busy && (stop as? Store.Stop.Person)?.user == user) { removing = user }
                }
            }
            ActionRow("友だちを追加", Icons.Outlined.PersonAdd, usable) { open(InfoPart.AddMembers) }
        }
        HorizontalDivider()
        Column {
            if (stop != Store.Stop.Out) MuteRow(room)
            ActionRow("通報", Icons.Outlined.Feedback) { open(InfoPart.Report) }
            if (stop == Store.Stop.Out) ActionRow("このトークを削除", Icons.Outlined.Delete, !work.busy, isDangerous = true) { forgetting = true }
            else ActionRow("グループから退出", Icons.AutoMirrored.Outlined.Logout, !work.busy, isDangerous = true) { leaving = true }
        }
    }

    removing?.let { user ->
        Confirm("${user.name}さんをグループから外しますか？", "これから先の会話は、読めなくなります。", "外す", true, onNo = { removing = null }) { work.run { store.remove(user, room) } }
    }
    if (forgetting) Confirm("このトークを削除しますか？", "あなたのすべての端末と、預けた控えから消えます。元には戻せません。ほかのメンバーの会話は、そのまま残ります。", "削除", true, onNo = { forgetting = false }) {
        work.run { store.forget(room); home() }
    }
    ErrorDialog(work.error) { work.error = null }
    if (leaving) Confirm("このグループから退出しますか？", "この端末の一覧から消えます。ほかのメンバーには、退出したことが表示されます。", "退出", true, onNo = { leaving = false }) {
        work.run { store.leave(room); home() }
    }
}

@Composable private fun MemberMenu(name: String, enabled: Boolean, onRemove: () -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        IconButton({ open = true }, enabled = enabled) { Icon(Icons.Default.MoreVert, "${name}さんのその他の操作") }
        DropdownMenu(open, { open = false }) {
            DropdownMenuItem({ Text("グループから外す", color = MaterialTheme.colorScheme.error) }, { open = false; onRemove() })
        }
    }
}

@Composable private fun MemberRow(user: User, modifier: Modifier) {
    val store = LocalStore.current
    val note = when {
        user.id == store.me?.id -> "自分"
        store.friends.any { it.id == user.id } -> "友だち"
        user.handle.isEmpty() -> ""
        else -> "@${user.handle}"
    }
    Row(modifier.heightIn(min = 64.dp).padding(vertical = 8.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
        Avatar(user.name, id = user.id)
        Column {
            Text(user.name, style = MaterialTheme.typography.titleMedium)
            if (note.isNotEmpty()) Text(note, color = LocalColors.current.quiet, style = MaterialTheme.typography.bodyMedium)
            if (user.id != store.me?.id && store.hasMet(user.id)) Met()
        }
    }
}

@Composable private fun Met() = Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
    Icon(Icons.Outlined.VerifiedUser, null, Modifier.size(16.dp), LocalColors.current.quiet)
    Text("会って確認しました", color = LocalColors.current.quiet, style = MaterialTheme.typography.bodyMedium)
}

/** The other one in a chat between two, or a bot. */
@Composable private fun PairInfo(room: Room, onBack: () -> Unit, onReport: () -> Unit) {
    val store = LocalStore.current
    val me = store.me?.id ?: ""
    val work = rememberLasting()
    var deleting by remember { mutableStateOf(false) }
    var parting by remember { mutableStateOf(false) }
    val other = room.members.firstOrNull { it.id != me }
    FormPage(room.name(me), onBack) {
        if (other != null) Person(other)
        if (!room.isSecretary) Column {
            MuteRow(room)
            if (other?.isBot != true) {
                ActionRow("通報", Icons.Outlined.Feedback, onClick = onReport)
                if (store.friends.any { it.id == other?.id }) ActionRow("友だちから外す", Icons.Outlined.PersonRemove, !work.busy, isDangerous = true) { parting = true }
            }
            else if (other in store.bots) ActionRow("このボットを削除", Icons.Outlined.Delete, !work.busy, isDangerous = true) { deleting = true }
        }
    }
    if (deleting && other != null) Confirm("${other.name}を削除しますか？", "ボットは止まり、元には戻せません。これまでの会話は残ります。", "削除", true, onNo = { deleting = false }) { work.run { store.remove(other) } }
    if (parting && other != null) Confirm("${other.name}さんを友だちから外しますか？", "お互いにメッセージを送れなくなります。これまでの会話は残ります。", "外す", true, onNo = { parting = false }) { work.run { store.remove(other) } }
    ErrorDialog(work.error) { work.error = null }
}

@Composable private fun Person(user: User) {
    val store = LocalStore.current
    Column(Modifier.fillMaxWidth().padding(vertical = 16.dp), Arrangement.spacedBy(4.dp), Alignment.CenterHorizontally) {
        Avatar(user.name, size = 76.dp, id = user.id)
        Text(user.name, Modifier.padding(top = 12.dp), style = MaterialTheme.typography.headlineSmall, textAlign = TextAlign.Center)
        if (user.handle.isNotEmpty()) Text("@${user.handle}", color = LocalColors.current.quiet)
        if (user.id != store.me?.id && store.hasMet(user.id)) Met()
    }
}

/** Looks a member up, as the search by ID does, before anything is sent to them. */
@Composable private fun MemberPage(user: User, onBack: () -> Unit) {
    val store = LocalStore.current
    val nav = LocalNav.current
    val work = rememberLasting()
    var found: Found? by remember { mutableStateOf(null) }
    var problem: ApiError? by remember { mutableStateOf(null) }
    var tries by remember { mutableIntStateOf(0) }
    var asked by remember { mutableStateOf(false) }
    LaunchedEffect(tries) {
        problem = null
        if (found == null) try { found = store.lookUp(Found.Source.Id(user.handle)) } catch (e: CancellationException) { throw e } catch (e: Exception) { problem = e as? ApiError ?: ApiError(0, e.message ?: "") }
    }
    FormPage(if (user in store.friends) "友だち" else "友だちを追加", onBack) {
        val person = found
        val trouble = problem
        if (person == null) {
            if (trouble == null) Waiting() else Column(Modifier.fillMaxWidth().padding(vertical = 48.dp), Arrangement.spacedBy(12.dp), Alignment.CenterHorizontally) {
                Text("開けませんでした", style = MaterialTheme.typography.titleLarge)
                Text(trouble.text, color = LocalColors.current.quiet, textAlign = TextAlign.Center)
                if (trouble.status != 404) TextButton({ tries++ }) { Text("もう一度試す") }
            }
            return@FormPage
        }
        // Follows the live list, so an answer from the other person shows at once.
        val status = when {
            person.status == Found.Status.Me -> Found.Status.Me
            store.friends.any { it.id == person.user.id } -> Found.Status.Friends
            store.requests.any { it.id == person.user.id } -> Found.Status.Asking
            asked || person.status == Found.Status.Asked -> Found.Status.Asked
            else -> Found.Status.None
        }
        Person(person.user)
        when (status) {
            Found.Status.Me -> Quiet("これはあなたです。")
            Found.Status.Friends -> {
                val room = store.directRoom(person.user.id)
                if (room == null) Waiting() else { Quiet("友だちです。"); MainButton("トークを開く") { nav.openChat(room.id) } }
            }
            Found.Status.Asked -> Quiet("友だち申請を送りました。相手が承認すると、トークを始められます。")
            Found.Status.Asking, Found.Status.None -> {
                if (status == Found.Status.Asking) Quiet("友だち申請が届いています。")
                MainButton(if (status == Found.Status.Asking) "承認" else "友だち申請を送る", busy = work.busy) { work.run { asked = !store.add(person) } }
            }
        }
        ErrorLine(work.error)
    }
}

@Composable private fun Quiet(text: String) = Text(text, Modifier.fillMaxWidth(), LocalColors.current.quiet, textAlign = TextAlign.Center)

@Composable private fun AddMembersPage(room: Room, onBack: () -> Unit) {
    val store = LocalStore.current
    val work = rememberLasting()
    var picked by rememberSaveable { mutableStateOf(emptySet<String>()) }
    var done by remember { mutableStateOf(false) }
    val others = store.friends.filter { friend -> !friend.isBot && room.members.none { it.id == friend.id } }
    val members = others.map { it.id }.filter { it in picked }
    LaunchedEffect(done) { if (done) onBack() }
    PickPage("友だちを追加", onBack, "追加", members.isNotEmpty() && store.stop(room) == null, work, { store.add(members, room); done = true }) {
        Column { FriendPicker(others, picked, !work.busy) { picked = it } }
        Text(if (others.isEmpty()) "追加できる友だちはいません。" else "追加した人は、これから先の会話と、いまある投票と予定を読めます。", color = LocalColors.current.quiet, style = MaterialTheme.typography.bodyMedium)
    }
}

@Composable private fun FriendPicker(friends: List<User>, picked: Set<String>, enabled: Boolean, onChange: (Set<String>) -> Unit) {
    for (friend in friends) CheckRow(friend.id in picked, enabled, { onChange(if (it) picked + friend.id else picked - friend.id) }) {
        Avatar(friend.name, size = 36.dp, id = friend.id)
        Text(friend.name)
    }
}

/** Shows us what someone wrote. Only the messages that are ticked leave this device. */
@Composable private fun ReportPage(room: Room, onBack: () -> Unit) {
    val store = LocalStore.current
    val work = rememberLasting()
    var about by rememberSaveable { mutableStateOf("") }
    var reason by rememberSaveable { mutableStateOf("spam") }
    var unfriend by rememberSaveable { mutableStateOf(true) }
    var done by remember { mutableStateOf(false) }
    val messages = store.messages[room.id] ?: emptyList()
    // Also those who have left since.
    val gone = messages.filter { it.isSaid }.map { it.senderId }.toSet() - room.members.map { it.id }.toSet()
    val others = (room.members + gone.sorted().map { store.user(it) }).filter { it.id != store.me?.id }
    val person = others.firstOrNull { it.id == about } ?: others.firstOrNull()
    var picked by rememberSaveable(person?.id) { mutableStateOf(emptySet<String>()) }
    val said = messages.filter { it.isSaid && it.senderId == person?.id && it.card?.toldBy == null }.takeLast(20)
    val isFriend = store.friends.any { it.id == person?.id }

    PickPage("通報", onBack, "送信", person != null && !done, work, {
        if (person != null) {
            store.report(person, room, reason, said.filter { it.id in picked })
            if (isFriend && unfriend) store.remove(person)
            done = true
        }
    }) {
        if (others.size > 1) Part("だれを") {
            Column(Modifier.selectableGroup()) { for (user in others) ChoiceRow(user.name, user.id == person?.id, !work.busy) { about = user.id } }
        }
        Part("理由") {
            Column(Modifier.selectableGroup()) {
                for ((word, name) in listOf("spam" to "迷惑な宣伝", "abuse" to "いやがらせ", "fraud" to "詐欺", "other" to "その他")) ChoiceRow(name, word == reason, !work.busy) { reason = word }
            }
        }
        Part("運営に見せるメッセージ") {
            for (message in said) CheckRow(message.id in picked, !work.busy, { picked = if (it) picked + message.id else picked - message.id }) {
                Column {
                    Text(message.words, maxLines = 3, overflow = TextOverflow.Ellipsis)
                    Text("${message.createdAt.day} ${message.createdAt.clock}", color = LocalColors.current.quiet, style = MaterialTheme.typography.bodySmall)
                }
            }
            Text("会話は暗号化されていて、運営には読めません。選んだメッセージだけを、この端末から運営に送ります。相手には知らせません。", Modifier.padding(top = 8.dp), LocalColors.current.quiet, style = MaterialTheme.typography.bodyMedium)
        }
        if (isFriend) Row(Modifier.fillMaxWidth().toggleable(unfriend, enabled = !work.busy, role = Role.Switch) { unfriend = it }.heightIn(min = 56.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
            Text("友だちからも外す", Modifier.weight(1f))
            Switch(unfriend, null, enabled = !work.busy)
        }
    }
    if (done) AlertDialog(onBack, confirmButton = { TextButton(onBack) { Text("OK") } }, title = { Text("通報を受け付けました") })
}

/** For this chat, on all my devices. */
@Composable private fun MuteRow(room: Room) {
    val store = LocalStore.current
    val isMuted = room.muted == true
    ActionRow(if (isMuted) "通知をオンにする" else "通知をオフにする", if (isMuted) Icons.Outlined.Notifications else Icons.Outlined.NotificationsOff) {
        lasting.launch { store.attempt { store.mute(room.id, !isMuted) } }
    }
}

/** A page to choose on. Its one button stays in reach however long the list is. */
@Composable private fun PickPage(title: String, onBack: () -> Unit, button: String, enabled: Boolean, work: Work, onDone: suspend () -> Unit, content: @Composable ColumnScope.() -> Unit) =
    Page(title, onBack, bottom = {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 20.dp, vertical = 12.dp), Arrangement.spacedBy(8.dp), Alignment.CenterHorizontally) {
            ErrorLine(work.error)
            MainButton(button, enabled, work.busy, Modifier.widthIn(max = 520.dp).fillMaxWidth()) { work.run(onDone) }
        }
    }) { inside ->
        Box(Modifier.fillMaxSize().padding(inside), Alignment.TopCenter) {
            Column(Modifier.widthIn(max = 560.dp).fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 12.dp), Arrangement.spacedBy(14.dp), content = content)
        }
    }

@Composable private fun Part(title: String, content: @Composable ColumnScope.() -> Unit) = Column {
    Text(title, Modifier.padding(vertical = 4.dp).semantics { heading() }, LocalColors.current.quiet, style = MaterialTheme.typography.titleSmall)
    content()
}

@Composable private fun ErrorLine(text: String?) {
    if (text != null) Text(text, Modifier.semantics { liveRegion = LiveRegionMode.Polite }, MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodyMedium)
}

@Composable private fun CheckRow(isOn: Boolean, enabled: Boolean, onChange: (Boolean) -> Unit, content: @Composable () -> Unit) =
    Row(Modifier.fillMaxWidth().toggleable(isOn, enabled = enabled, role = Role.Checkbox, onValueChange = onChange).heightIn(min = 52.dp).padding(vertical = 6.dp), Arrangement.spacedBy(16.dp), Alignment.CenterVertically) {
        Checkbox(isOn, null, enabled = enabled)
        content()
    }

@Composable private fun ChoiceRow(text: String, isOn: Boolean, enabled: Boolean, onChoose: () -> Unit) =
    Row(Modifier.fillMaxWidth().selectable(isOn, enabled, Role.RadioButton, onClick = onChoose).heightIn(min = 48.dp).padding(vertical = 6.dp), Arrangement.spacedBy(16.dp), Alignment.CenterVertically) {
        RadioButton(isOn, null, enabled = enabled)
        Text(text)
    }

@Composable private fun ActionRow(text: String, icon: ImageVector, enabled: Boolean = true, isDangerous: Boolean = false, onClick: () -> Unit) {
    val color: Color = if (isDangerous) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface
    Row(Modifier.fillMaxWidth().clickable(enabled, role = Role.Button, onClick = onClick).heightIn(min = 56.dp).padding(vertical = 8.dp).alpha(if (enabled) 1f else 0.38f), Arrangement.spacedBy(16.dp), Alignment.CenterVertically) {
        Icon(icon, null, tint = color)
        Text(text, color = color)
    }
}
