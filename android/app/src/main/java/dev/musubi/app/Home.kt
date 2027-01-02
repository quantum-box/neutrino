package dev.musubi.app

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.MarkEmailUnread
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.NotificationsOff
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.outlined.AccountCircle
import androidx.compose.material.icons.outlined.CalendarMonth
import androidx.compose.material.icons.outlined.ChatBubbleOutline
import androidx.compose.material.icons.outlined.CloudOff
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.GroupAdd
import androidx.compose.material.icons.outlined.PersonAdd
import androidx.compose.material.icons.outlined.Smartphone
import androidx.compose.material.icons.outlined.SupportAgent
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card as Panel
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.res.painterResource
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.LineBreak
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import java.text.Normalizer
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

@Composable fun HomeScreen() {
    val nav = LocalNav.current
    Scaffold(contentWindowInsets = WindowInsets(0), bottomBar = {
        NavigationBar {
            for ((tab, name, icon) in tabs) NavigationBarItem(nav.tab == tab, { nav.tab = tab }, { Icon(icon, null) }, label = { Text(name) })
        }
    }) { inside ->
        // Each tab has a bar of its own above, and must not leave room for the system's below once more.
        Box(Modifier.padding(inside).consumeWindowInsets(inside)) {
            when (nav.tab) {
                Nav.Tab.Talk -> TalkTab()
                Nav.Tab.Plans -> PlansTab()
                Nav.Tab.Secretary -> SecretaryTab()
            }
        }
    }
}

private val tabs: List<Triple<Nav.Tab, String, ImageVector>> = listOf(
    Triple(Nav.Tab.Talk, "トーク", Icons.Outlined.ChatBubbleOutline),
    Triple(Nav.Tab.Plans, "予定", Icons.Outlined.CalendarMonth),
    Triple(Nav.Tab.Secretary, "秘書", Icons.Outlined.SupportAgent))

/** Where the list was, for whoever comes back from a chat. */
private class TalkPlace(val who: String) {
    /** Nothing while nobody searches. */
    var search: String? by mutableStateOf(null)
    var index = 0
    var offset = 0
    companion object {
        private var last: TalkPlace? = null
        fun of(who: String): TalkPlace = last?.takeIf { it.who == who } ?: TalkPlace(who).also { last = it }
    }
}

/** Without regard to case, width and accents. */
private fun plainForm(text: String): String = Normalizer.normalize(text, Normalizer.Form.NFKD).replace(Regex("\\p{Mn}+"), "").lowercase()

@OptIn(ExperimentalMaterial3Api::class)
@Composable private fun TalkTab() {
    val store = LocalStore.current
    val nav = LocalNav.current
    val me = store.me?.id ?: ""
    val place = remember(me) { TalkPlace.of(me) }
    val list = rememberLazyListState(place.index, place.offset)
    DisposableEffect(place, list) { onDispose { place.index = list.firstVisibleItemIndex; place.offset = list.firstVisibleItemScrollOffset } }
    val search = place.search?.trim() ?: ""
    val rooms = remember(store.rooms, search, me) { plainForm(search).let { word -> store.rooms.filter { !it.isSecretary && plainForm(it.name(me)).contains(word) } } }
    var hits: List<Hit> by remember { mutableStateOf(emptyList()) }
    /** What [hits] are for. */
    var searched by remember { mutableStateOf("") }
    LaunchedEffect(search) {
        // Not for every letter.
        if (search.isNotEmpty()) delay(200)
        hits = if (search.isEmpty()) emptyList() else store.search(search)
        searched = search
    }
    BackHandler(place.search != null) { place.search = null }

    Scaffold(Modifier.imePadding(), floatingActionButton = { if (place.search == null) NewChat() }, topBar = {
        TalkBar(rooms.takeIf { place.search == null }) { hello ->
            TopAppBar({ Text(if (!store.online) "接続中…" else if (store.catchingUp) "受信中…" else hello ?: "トーク", fontWeight = if (LocalColors.current.theme.isPlain) null else FontWeight.Bold) }, colors = barColors(),
                navigationIcon = { if (place.search != null) IconButton({ place.search = null }) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "検索を終わる") } },
                actions = {
                    if (place.search == null) IconButton({ place.search = "" }) { Icon(Icons.Default.Search, "検索") }
                    IconButton({ nav.open(Screen.Account) }) { Icon(Icons.Outlined.AccountCircle, "アカウント") }
                })
            place.search?.let { SearchField(it) { new -> place.search = new; list.requestScrollToItem(0) } }
        }
    }) { inside ->
        Box(Modifier.fillMaxSize().padding(inside), Alignment.TopCenter) {
            LazyColumn(Modifier.widthIn(max = 640.dp).fillMaxSize(), list, contentPadding = PaddingValues(bottom = 96.dp)) {
                // Never quite empty: the list holds on to its first row, and what is new must come into view at the top.
                item("notices") { Box(Modifier.heightIn(min = 1.dp)) { if (search.isEmpty()) Notices() } }
                if (search.isEmpty()) {
                    if (store.requests.isNotEmpty()) {
                        item("requests") { Heading("友だち申請") }
                        items(store.requests, { "request:${it.id}" }) { RequestRow(it) }
                    }
                    if (store.joined.isNotEmpty()) {
                        item("joined") { Heading("あなたの招待で友だちになった人") }
                        items(store.joined, { "joined:${it.id}" }) { JoinedRow(it) }
                    }
                    if ((store.requests.isNotEmpty() || store.joined.isNotEmpty()) && rooms.isNotEmpty()) item("talk") { Heading("トーク") }
                }
                if (search.isNotEmpty() && rooms.isNotEmpty() && hits.isNotEmpty()) item("talk") { Heading("トーク") }
                items(rooms, { "room:${it.id}" }) { RoomRow(it, me) }
                if (search.isNotEmpty() && hits.isNotEmpty()) {
                    item("said") { Heading("メッセージ") }
                    items(hits, { "hit:${it.roomId}:${it.seq}" }) { HitRow(it, me) }
                }
                if (rooms.isEmpty() && hits.isEmpty() && store.loaded) {
                    if (search.isNotEmpty()) { if (searched == search) item("empty") { Nothing("「$search」は見つかりませんでした", null) } }
                    else if (store.requests.isEmpty()) item("empty") { Beginning { nav.open(Screen.AddFriend) } }
                }
            }
        }
    }
}

/** What whoever has just come sees first. */
@Composable private fun Beginning(onAdd: () -> Unit) {
    val colors = LocalColors.current
    if (colors.theme.isPlain) return Nothing("トークはまだありません", "友だちを追加すると、ここに表示されます。", onAdd)
    val (title, text) = when (colors.theme) {
        Theme.People -> "だれと話す？" to "友だちが増えるほど、画面に色が増えます。"
        Theme.Sunny -> "最初のひとりを呼ぼう" to "QR コードを見せるか、リンクを送るだけです。"
        else -> "あなたの窓に、灯りがつきました" to "友だちが来ると、となりの窓もともります。"
    }
    Column(Modifier.fillMaxWidth().padding(horizontal = 32.dp, vertical = 40.dp), Arrangement.spacedBy(12.dp), Alignment.CenterHorizontally) {
        if (colors.theme != Theme.Windows) Image(painterResource(if (colors.theme == Theme.People) R.drawable.empty_people else R.drawable.empty_sunny), null, Modifier.width(260.dp).padding(bottom = 12.dp))
        Text(title, style = MaterialTheme.typography.headlineSmall.copy(lineBreak = LineBreak.Heading), fontWeight = FontWeight.Bold, textAlign = TextAlign.Center)
        Text(text, color = colors.quiet, textAlign = TextAlign.Center, style = LocalTextStyle.current.copy(lineBreak = LineBreak.Heading))
        MainButton("友だちを追加", modifier = Modifier, onClick = onAdd)
    }
}

/** The top of the list. [rooms]: for the town, one house each. */
@Composable private fun TalkBar(rooms: List<Room>?, content: @Composable (hello: String?) -> Unit) {
    val colors = LocalColors.current
    if (colors.theme != Theme.Windows) return Column { content(null) }
    val time = daytime()
    val sky = Brush.verticalGradient(listOf(time.high, time.low))
    Column(Modifier.background(sky)) {
        CompositionLocalProvider(LocalColors provides colors.copy(bar = time.high, barInk = time.ink, sky = sky)) { content(time.hello) }
        // Not where there is little height, as on a phone that lies on its side.
        if (rooms != null && LocalConfiguration.current.screenHeightDp > 480) Town(if (rooms.isEmpty()) listOf(false, true) else rooms.map { it.unread > 0 }, time, Modifier.fillMaxWidth().height(96.dp))
    }
}

@Composable private fun SearchField(text: String, onChange: (String) -> Unit) {
    val focus = remember { FocusRequester() }
    val manager = LocalFocusManager.current
    // Not when coming back to what was found.
    LaunchedEffect(Unit) { if (text.isEmpty()) focus.requestFocus() }
    Box(Modifier.fillMaxWidth(), Alignment.Center) {
        OutlinedTextField(text, onChange, Modifier.widthIn(max = 640.dp).fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 8.dp).focusRequester(focus), singleLine = true,
            placeholder = { Text("検索") }, leadingIcon = { Icon(Icons.Default.Search, null) },
            colors = OutlinedTextFieldDefaults.colors(focusedContainerColor = MaterialTheme.colorScheme.surface, unfocusedContainerColor = MaterialTheme.colorScheme.surface),
            trailingIcon = { if (text.isNotEmpty()) IconButton({ onChange(""); focus.requestFocus() }) { Icon(Icons.Default.Close, "文字を消す") } },
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search), keyboardActions = KeyboardActions(onSearch = { manager.clearFocus() }))
    }
}

@Composable private fun NewChat() {
    val store = LocalStore.current
    val nav = LocalNav.current
    var open by remember { mutableStateOf(false) }
    Box {
        FloatingActionButton({ open = true }, containerColor = LocalColors.current.fill, contentColor = Color.White) { Icon(Icons.Outlined.Edit, "新しいトーク") }
        DropdownMenu(open, { open = false }) {
            DropdownMenuItem({ Text("友だちを追加") }, { open = false; nav.open(Screen.AddFriend) }, leadingIcon = { Icon(Icons.Outlined.PersonAdd, null) })
            DropdownMenuItem({ Text("グループを作成") }, { open = false; nav.open(Screen.NewGroup) }, leadingIcon = { Icon(Icons.Outlined.GroupAdd, null) }, enabled = store.friends.any { !it.isBot })
        }
    }
}

@Composable private fun Notices() {
    val store = LocalStore.current
    val nav = LocalNav.current
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp), Arrangement.spacedBy(12.dp)) {
        OfflineNotice()
        RestartNotice()
        LeavingNotice()
        LedgerNotice()
        HistoryNotice()
        // A device that signed in within the last hour and is not let in yet.
        val arrival = store.keys?.let { keys -> keys.devices.lastOrNull { !it.active && it.addedAt > now() - 3_600_000 && it.key != keys.restart?.device } }
        if (arrival != null) Panel(Modifier.fillMaxWidth()) {
            Column(Modifier.padding(16.dp), Arrangement.spacedBy(8.dp)) {
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    Icon(Icons.Outlined.Smartphone, null)
                    Text("新しい${arrival.name}がログインを待っています", style = MaterialTheme.typography.titleMedium)
                }
                Text("自分の端末なら、画面の QR コードを読み取って追加してください。覚えがなければ、何もしないでください。", style = MaterialTheme.typography.bodyMedium)
                OutlinedButton({ nav.open(Screen.AddDevice()) }) { Text("端末を追加") }
            }
        }
    }
}

/** Short breaks pass by themselves. A longer one is for the person to look into. */
@Composable private fun OfflineNotice() {
    val store = LocalStore.current
    var isLong by remember { mutableStateOf(false) }
    LaunchedEffect(store.online, store.brokenAt) {
        isLong = false
        if (!store.online) { delay(store.brokenAt + 10_000 - now()); isLong = true }
    }
    if (isLong) Panel(Modifier.fillMaxWidth()) {
        Row(Modifier.padding(16.dp).semantics { liveRegion = LiveRegionMode.Polite }, Arrangement.spacedBy(12.dp)) {
            Icon(Icons.Outlined.CloudOff, null)
            Text("サーバーにつながりません。通信状況を確認してください。書いたメッセージは、つながってから送ります。", style = MaterialTheme.typography.bodyMedium)
        }
    }
}

@Composable private fun Heading(text: String) =
    Text(text, Modifier.padding(start = 16.dp, end = 16.dp, top = 16.dp, bottom = 4.dp).semantics { heading() }, LocalColors.current.quiet, style = MaterialTheme.typography.titleSmall)

@Composable private fun Nothing(title: String, text: String?, onAdd: (() -> Unit)? = null) =
    Column(Modifier.fillMaxWidth().padding(horizontal = 32.dp, vertical = 72.dp), Arrangement.spacedBy(12.dp), Alignment.CenterHorizontally) {
        Icon(if (onAdd == null) Icons.Default.Search else Icons.Outlined.ChatBubbleOutline, null, Modifier.size(44.dp), LocalColors.current.quiet)
        Text(title, style = MaterialTheme.typography.titleLarge, textAlign = TextAlign.Center)
        if (text != null) Text(text, color = LocalColors.current.quiet, textAlign = TextAlign.Center)
        if (onAdd != null) MainButton("友だちを追加", modifier = Modifier, onClick = onAdd)
    }

/** At the largest text sizes the words need the whole width. */
@Composable private fun isLargeText(): Boolean = LocalDensity.current.fontScale >= 1.5f

/** Something that was said. A tap goes there. */
@Composable private fun HitRow(hit: Hit, me: String) {
    val store = LocalStore.current
    val nav = LocalNav.current
    val room = store.rooms.firstOrNull { it.id == hit.roomId } ?: return
    val quiet = LocalColors.current.quiet
    Column(Modifier.fillMaxWidth().clickable { store.jump = Store.Jump(hit.roomId, hit.seq); nav.open(Screen.Chat(hit.roomId)) }.heightIn(min = 64.dp).padding(horizontal = 16.dp, vertical = 10.dp), Arrangement.spacedBy(2.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(room.name(me), Modifier.weight(1f), style = MaterialTheme.typography.titleSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(hit.createdAt.short, color = quiet, style = MaterialTheme.typography.bodyMedium)
        }
        val who = if (hit.senderId == me) "自分：" else if (room.kind == "group") "${store.user(hit.senderId).name}：" else ""
        Text(who + hit.body, color = quiet, style = MaterialTheme.typography.bodyMedium, maxLines = 2, overflow = TextOverflow.Ellipsis)
    }
}

@Composable private fun RoomRow(room: Room, me: String) {
    val store = LocalStore.current
    val nav = LocalNav.current
    val large = isLargeText()
    val name = room.name(me)
    val colors = LocalColors.current
    val tone = Tone.of(room, me)
    // In their colour, until it is read.
    val isLit = colors.theme == Theme.People && room.unread > 0
    val quiet = if (isLit) Color.White else colors.quiet
    val stop = store.stop(room)
    val waiting = store.outgoing.lastOrNull { it.roomId == room.id }
    val draft = store.drafts[room.id] ?: ""
    val preview = when {
        draft.isNotEmpty() -> "下書き：$draft"
        waiting != null -> (if (waiting.held) "未送信：" else "送信待ち：") + waiting.words
        stop is Store.Stop.Invited -> "招待が届いています"
        stop is Store.Stop.Another -> "この端末では、まだ使えません"
        else -> room.lastMessage?.let { store.text(it) } ?: "まだメッセージはありません"
    }
    val about: @Composable () -> Unit = {
        if (room.muted == true) Icon(Icons.Default.NotificationsOff, "通知オフ", Modifier.size(16.dp), quiet)
        room.lastMessage?.let { Text(it.createdAt.short, color = quiet, style = MaterialTheme.typography.bodyMedium) }
    }
    val shape = when {
        isLit -> Modifier.background(tone.strong)
        // A card each.
        colors.theme == Theme.Sunny -> Modifier.padding(horizontal = 12.dp, vertical = 4.dp).clip(RoundedCornerShape(24.dp)).background(if (colors.dark) colors.received else Color.White)
        else -> Modifier
    }
    Row(Modifier.fillMaxWidth().then(shape).clickable { nav.open(Screen.Chat(room.id)) }.heightIn(min = 72.dp).padding(horizontal = 16.dp, vertical = if (isLit) 16.dp else 10.dp),
        Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
        if (!large) Avatar(name, room.kind == "group", if (colors.theme.isPlain) 46.dp else 50.dp, Tone.key(room, me), if (isLit) lerp(tone.strong, Color.Black, 0.25f) else tone.strong)
        Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(name, Modifier.weight(1f), if (isLit) Color.White else Color.Unspecified, fontWeight = if (colors.theme == Theme.People) FontWeight.ExtraBold else null, style = MaterialTheme.typography.titleMedium, maxLines = if (large) 2 else 1, overflow = TextOverflow.Ellipsis)
                if (!large) about()
            }
            if (large) Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) { about() }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(preview, Modifier.weight(1f), quiet, style = MaterialTheme.typography.bodyMedium, maxLines = 2, overflow = TextOverflow.Ellipsis)
                if (stop is Store.Stop.Invited) Icon(Icons.Default.MarkEmailUnread, null, tint = if (isLit) Color.White else colors.accent)
                else if (room.unread > 0) Text(if (room.unread > 99) "99+" else "${room.unread}",
                    Modifier.background(if (isLit) Color.White else colors.fill, CircleShape).padding(horizontal = 8.dp, vertical = 2.dp).clearAndSetSemantics { contentDescription = "未読 ${room.unread}件" },
                    if (isLit) Color(0xFF1F1715) else Color.White, style = MaterialTheme.typography.labelMedium, fontWeight = FontWeight.Bold)
            }
        }
    }
}

@Composable private fun RequestRow(user: User) {
    val store = LocalStore.current
    var asking by remember { mutableStateOf(false) }
    val anew = store.isAnew(user)
    fun accept() { lasting.launch { store.accept(user) } }
    PersonRow(user, if (anew) "前と同じ ID の、新しいアカウントです。電話などで、本人に確かめてから承認してください。" else null,
        button = { Button({ if (anew) asking = true else accept() }, Modifier.heightIn(min = 48.dp).semantics { contentDescription = "${user.name}さんを承認" }, colors = ButtonDefaults.buttonColors(LocalColors.current.fill, Color.White)) { Text("承認") } }) { close ->
        DropdownMenuItem({ Text("申請を断る", color = MaterialTheme.colorScheme.error) }, { close(); lasting.launch { store.attempt { store.remove(user) } } })
    }
    if (asking) Confirm("${user.name}さん本人と話して確かめましたか？", "名前と ID は、別の人でも同じにできます。このアプリのメッセージではなく、電話や対面で確かめてください。", "確かめたので承認する", onNo = { asking = false }) { accept() }
}

/** Tells me who used my invite, with a way to undo it. */
@Composable private fun JoinedRow(user: User) {
    val store = LocalStore.current
    val nav = LocalNav.current
    PersonRow(user, button = {
        OutlinedButton({
            store.directRoom(user.id)?.let { nav.open(Screen.Chat(it.id)) }
            lasting.launch { store.seen(user) }
        }, Modifier.heightIn(min = 48.dp).semantics { contentDescription = "${user.name}さんとのトークを開く" }) { Text("開く") }
    }) { close ->
        DropdownMenuItem({ Text("このお知らせを消す") }, { close(); lasting.launch { store.seen(user) } })
        DropdownMenuItem({ Text("友だちから外す", color = MaterialTheme.colorScheme.error) }, { close(); lasting.launch { store.attempt { store.remove(user) } } })
    }
}

@Composable private fun PersonRow(user: User, note: String? = null, button: @Composable () -> Unit, menu: @Composable (close: () -> Unit) -> Unit) {
    val large = isLargeText()
    var open by remember { mutableStateOf(false) }
    val words: @Composable (Modifier) -> Unit = { modifier ->
        Column(modifier) {
            Text(user.name, style = MaterialTheme.typography.titleMedium)
            Text("@${user.handle}", color = LocalColors.current.quiet, style = MaterialTheme.typography.bodyMedium)
            if (note != null) Text(note, style = MaterialTheme.typography.bodySmall)
        }
    }
    val actions: @Composable () -> Unit = {
        Row(verticalAlignment = Alignment.CenterVertically) {
            button()
            Box {
                IconButton({ open = true }) { Icon(Icons.Default.MoreVert, "${user.name}さんのその他の操作") }
                DropdownMenu(open, { open = false }) { menu { open = false } }
            }
        }
    }
    val modifier = Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp, top = 8.dp, bottom = 8.dp)
    if (large) Column(modifier, Arrangement.spacedBy(8.dp)) { words(Modifier); actions() }
    else Row(modifier, Arrangement.spacedBy(12.dp), Alignment.CenterVertically) { Avatar(user.name, id = user.id); words(Modifier.weight(1f)); actions() }
}
