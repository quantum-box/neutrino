package dev.musubi.app

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.outlined.CalendarMonth
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.Poll
import androidx.compose.material.icons.outlined.RadioButtonUnchecked
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DatePicker
import androidx.compose.material3.DatePickerDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TimePicker
import androidx.compose.material3.TimePickerDialog
import androidx.compose.material3.TimePickerDialogDefaults
import androidx.compose.material3.TimePickerDisplayMode
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.rememberDatePickerState
import androidx.compose.material3.rememberTimePickerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogProperties
import androidx.lifecycle.compose.LifecycleResumeEffect
import java.time.Instant
import java.time.LocalDate
import java.time.LocalTime
import java.time.ZoneId
import java.time.ZoneOffset
import java.time.ZonedDateTime
import java.time.temporal.ChronoUnit
import java.util.UUID
import kotlinx.coroutines.launch

/** A poll or a plan inside a chat. A poll turns into its plan in the same place.
 * [onEdit]: whoever shows the card can keep the form open although the card scrolls away. */
@Composable fun CardView(card: Card, room: Room, onEdit: (() -> Unit)? = null) {
    val store = LocalStore.current
    val quiet = LocalColors.current.quiet
    var cancelling by remember { mutableStateOf(false) }
    var editing by remember { mutableStateOf(false) }
    val edit = onEdit ?: { editing = true }
    val isMine = card.by == store.me?.id
    // Until whoever is in this chat is confirmed, nothing goes there.
    val stopped = store.stop(room) != null
    Column(Modifier.widthIn(max = 320.dp).fillMaxWidth().background(LocalColors.current.received, RoundedCornerShape(18.dp)).padding(start = 14.dp, bottom = 14.dp), Arrangement.spacedBy(10.dp)) {
        Row(Modifier.fillMaxWidth().heightIn(min = 40.dp), Arrangement.spacedBy(6.dp), Alignment.CenterVertically) {
            Icon(if (card.isPlan) Icons.Outlined.CalendarMonth else Icons.Outlined.Poll, null, Modifier.size(18.dp), quiet)
            Text(if (card.isPlan) "予定" else "投票", Modifier.weight(1f), quiet, style = MaterialTheme.typography.bodySmall)
            if (isMine && !card.cancelled) CardMenu(card, stopped, edit) { cancelling = true }
        }
        Column(Modifier.fillMaxWidth().padding(end = 14.dp), Arrangement.spacedBy(10.dp)) {
            if (card.cancelled) {
                Text(card.title, color = quiet, textDecoration = TextDecoration.LineThrough)
                Text("取り消されました", color = quiet, style = MaterialTheme.typography.bodySmall)
            } else {
                Text(card.title, style = MaterialTheme.typography.titleMedium)
                if (card.at != null) Text("${card.at.day} ${card.at.clock}") else PollChoices(card, room, stopped)
                if (card.at == null && isMine) {
                    HorizontalDivider()
                    TextButton(edit, Modifier.fillMaxWidth(), enabled = !stopped) { Text("予定にする") }
                }
                if (card.unsure == true && (card.at == null || card.at > now())) Text("この後に、変わったか取り消されたかもしれません。", color = quiet, style = MaterialTheme.typography.bodySmall)
                else if (card.toldBy != null) Text("あなたが参加する前の内容です。${store.user(card.toldBy).name}さんの端末から届きました。", color = quiet, style = MaterialTheme.typography.bodySmall)
            }
        }
    }
    if (cancelling) Confirm("「${card.title}」を取り消しますか？", "トークの全員に「取り消されました」と表示されます。", "取り消す", isDangerous = true, no = "やめる", onNo = { cancelling = false }) {
        lasting.launch { store.cancel(card, room.id) }
    }
    if (editing) PlanDialog(room, card, { editing = false })
}

@Composable private fun CardMenu(card: Card, stopped: Boolean, edit: () -> Unit, cancel: () -> Unit) = Box {
    var open by remember { mutableStateOf(false) }
    val error = MaterialTheme.colorScheme.error
    IconButton({ open = true }, Modifier.size(48.dp)) { Icon(Icons.Default.MoreVert, "その他", tint = LocalColors.current.quiet) }
    DropdownMenu(open, { open = false }) {
        if (card.isPlan) DropdownMenuItem({ Text("変更") }, { open = false; edit() }, leadingIcon = { Icon(Icons.Outlined.Edit, null) }, enabled = !stopped)
        DropdownMenuItem({ Text("取り消す", color = if (stopped) Color.Unspecified else error) }, { open = false; cancel() }, leadingIcon = { Icon(Icons.Outlined.Delete, null) }, enabled = !stopped)
    }
}

@Composable private fun PollChoices(card: Card, room: Room, stopped: Boolean) {
    val store = LocalStore.current
    val quiet = LocalColors.current.quiet
    val me = store.me?.id
    var busy by remember { mutableStateOf(false) }
    Column {
        card.options.forEachIndexed { index, option ->
            val chosen = me in option.voters
            val names = if (room.kind == "group") option.voters.map { store.user(it).name } else emptyList()
            Row(Modifier.fillMaxWidth().selectable(chosen, enabled = !busy && !stopped, role = Role.Button) {
                busy = true
                lasting.launch { try { store.vote(if (chosen) null else index, card, room.id) } finally { busy = false } }
            }.clearAndSetSemantics { contentDescription = (listOf("${option.text}、${option.voters.size}票") + names).joinToString("、") }
                .heightIn(min = 48.dp).padding(vertical = 4.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
                Icon(if (chosen) Icons.Default.CheckCircle else Icons.Outlined.RadioButtonUnchecked, null, tint = if (chosen) LocalColors.current.accent else quiet)
                Column(Modifier.weight(1f)) {
                    Text(option.text)
                    if (names.isNotEmpty()) Text(names.joinToString("、"), color = quiet, style = MaterialTheme.typography.bodySmall)
                }
                Text("${option.voters.size}", color = quiet)
            }
        }
    }
}

internal val String.points: Int get() = codePointCount(0, length)
private fun isTitle(text: String) = text.isNotBlank() && text.points <= 500

@Composable fun PollDialog(room: Room, onClose: () -> Unit, title: String = "") {
    val store = LocalStore.current
    var question by remember { mutableStateOf(title) }
    val options = remember { mutableStateListOf("", "") }
    val filled = options.map { it.trim() }.filter { it.isNotEmpty() }
    SendDialog("投票", isTitle(question) && filled.size >= 2 && filled.all { it.points <= 200 }, onClose, { store.postPoll(question, filled, room.id, it) }) { enabled ->
        OutlinedTextField(question, { question = it }, Modifier.fillMaxWidth(), enabled, label = { Text("質問") })
        options.forEachIndexed { index, option -> OutlinedTextField(option, { options[index] = it }, Modifier.fillMaxWidth(), enabled, label = { Text("選択肢${index + 1}") }, singleLine = true) }
        if (options.size < 10) TextButton({ options += "" }, enabled = enabled) { Icon(Icons.Default.Add, null, Modifier.size(18.dp)); Text("選択肢を追加", Modifier.padding(start = 8.dp)) }
    }
}

/** A new plan, or a change to [card]. */
@Composable fun PlanDialog(room: Room, card: Card?, onClose: () -> Unit, title: String = card?.title ?: "") {
    val store = LocalStore.current
    var name by remember { mutableStateOf(title) }
    var at by remember { mutableLongStateOf(card?.at ?: ZonedDateTime.now().truncatedTo(ChronoUnit.HOURS).plusHours(1).toInstant().toEpochMilli()) }
    var picking: Picking? by remember { mutableStateOf(null) }
    SendDialog(if (card?.isPlan == true) "予定を変更" else "予定", isTitle(name), onClose, {
        if (card != null) store.setPlan(card, name, at, room.id, it) else store.postPlan(name, at, room.id, it)
    }) { enabled ->
        OutlinedTextField(name, { name = it }, Modifier.fillMaxWidth(), enabled, label = { Text("タイトル") })
        Text("日時", color = LocalColors.current.quiet, style = MaterialTheme.typography.bodySmall)
        OutlinedButton({ picking = Picking.Day }, Modifier.fillMaxWidth().semantics { contentDescription = "日付、${at.day}" }, enabled) { Text(at.day) }
        OutlinedButton({ picking = Picking.Time }, Modifier.fillMaxWidth().semantics { contentDescription = "時刻、${at.clock}" }, enabled) { Text(at.clock) }
    }
    when (picking) {
        Picking.Day -> DayPicker(at, { picking = null }) { at = it }
        Picking.Time -> TimeOfDayPicker(at, { picking = null }) { at = it }
        null -> {}
    }
}

private enum class Picking { Day, Time }

private fun moment(day: LocalDate, time: LocalTime): Long = ZonedDateTime.of(day, time, ZoneId.systemDefault()).toInstant().toEpochMilli()
private val Long.time: LocalTime get() = Instant.ofEpochMilli(this).atZone(ZoneId.systemDefault()).toLocalTime()

@OptIn(ExperimentalMaterial3Api::class)
@Composable private fun DayPicker(at: Long, onClose: () -> Unit, onPick: (Long) -> Unit) {
    // The picker counts days in UTC.
    val state = rememberDatePickerState(at.date.atStartOfDay(ZoneOffset.UTC).toInstant().toEpochMilli())
    DatePickerDialog(onClose, confirmButton = {
        TextButton({
            state.selectedDateMillis?.let { onPick(moment(Instant.ofEpochMilli(it).atZone(ZoneOffset.UTC).toLocalDate(), at.time)) }
            onClose()
        }, enabled = state.selectedDateMillis != null) { Text("OK") }
    }, dismissButton = { TextButton(onClose) { Text("キャンセル") } }) { DatePicker(state, Modifier.verticalScroll(rememberScrollState())) }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable private fun TimeOfDayPicker(at: Long, onClose: () -> Unit, onPick: (Long) -> Unit) {
    // As everywhere in the app.
    val state = rememberTimePickerState(at.time.hour, at.time.minute, is24Hour = true)
    TimePickerDialog(onClose, confirmButton = { TextButton({ onPick(moment(at.date, LocalTime.of(state.hour, state.minute))); onClose() }) { Text("OK") } },
        title = { TimePickerDialogDefaults.Title(TimePickerDisplayMode.Picker) }, dismissButton = { TextButton(onClose) { Text("キャンセル") } }) { TimePicker(state) }
}

/** The standard form with キャンセル and 送信. Nothing reaches the chat until 送信. */
@Composable private fun SendDialog(name: String, ready: Boolean, onClose: () -> Unit, send: suspend (List<String>) -> Unit, fields: @Composable (Boolean) -> Unit) {
    var busy by remember { mutableStateOf(false) }
    val tries = remember { ArrayList<String>() }
    var problem: String? by remember { mutableStateOf(null) }
    // While it is on its way, closing would not stop it. A tap beside it must not cost what was written.
    AlertDialog({ if (!busy) onClose() }, properties = DialogProperties(dismissOnClickOutside = false), title = { Text(name) }, text = {
        Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(10.dp)) {
            fields(!busy)
            problem?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        }
    }, confirmButton = {
        if (busy) CircularProgressIndicator(Modifier.padding(12.dp).size(24.dp), strokeWidth = 2.dp) else TextButton({
            busy = true
            problem = null
            tries += UUID.randomUUID().toString()
            lasting.launch { try { send(tries.toList()); onClose() } catch (e: Exception) { problem = e.message } finally { busy = false } }
        }, enabled = ready) { Text("送信") }
    }, dismissButton = { TextButton(onClose, enabled = !busy) { Text("キャンセル") } })
}

// The tab with everything that was agreed on, in all chats

private const val REFUSED = "remindersRefused"

/** Whether the system would still show its question. */
private fun canAskToRemind(): Boolean {
    val activity = MainActivity.current ?: return false
    if (Build.VERSION.SDK_INT < 33 || activity.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED) return false
    return !Place.isSet(REFUSED) || activity.shouldShowRequestPermissionRationale(Manifest.permission.POST_NOTIFICATIONS)
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable fun PlansTab() {
    val (store, nav) = LocalStore.current to LocalNav.current
    val quiet = LocalColors.current.quiet
    var allowed by remember { mutableStateOf(Reminders.isAllowed()) }
    var canAsk by remember { mutableStateOf(canAskToRemind()) }
    LifecycleResumeEffect(Unit) {
        allowed = Reminders.isAllowed()
        canAsk = canAskToRemind()
        onPauseOrDispose {}
    }
    // Ticked off since this came on screen. They keep their place.
    val finished = remember { mutableStateListOf<UserTask>() }
    val days = store.plans.groupBy { it.date.date }.toSortedMap()
    val tasks = (store.tasks.filter { t -> finished.none { it.id == t.id } } + finished).sortedWith(compareBy({ it.dueAt ?: Long.MAX_VALUE }, { it.id }))
    // Whoever only received plans was never asked.
    val isEmpty = days.isEmpty() && store.tasks.none { it.dueAt != null }
    Column(Modifier.fillMaxSize()) {
        TopAppBar({ Text(if (store.online) "予定" else "接続中…") }, colors = barColors())
        if (!store.loaded) Waiting()
        else if (days.isEmpty() && tasks.isEmpty()) ChatEmptyNotice(Icons.Outlined.CalendarMonth, "予定はありません", "トークで決めた予定と、秘書に頼んだ用事が、ここに表示されます。")
        else LazyColumn(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal))) {
            if (!isEmpty && !allowed) item("notice") {
                Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp)) {
                    if (canAsk) {
                        OutlinedButton({
                            lasting.launch {
                                Reminders.ask()
                                allowed = Reminders.isAllowed()
                                if (!allowed) Place.set(REFUSED, true)
                                canAsk = canAskToRemind()
                            }
                        }) { Text("お知らせをオンにする") }
                        Text("予定の1時間前と、用事の時刻に、この端末でお知らせします。", color = quiet, style = MaterialTheme.typography.bodySmall)
                    } else Text("お知らせはオフになっています。OS の設定の「通知」でオンにできます。", color = quiet)
                }
            }
            if (tasks.isNotEmpty()) {
                item("tasks") { SectionTitle("用事") }
                items(tasks, { "task:${it.id}" }) { task ->
                    TaskRow(task, finished.any { it.id == task.id }) { done ->
                        if (done && finished.none { it.id == task.id }) finished += task
                        // Whatever failed is as it was.
                        if (store.finish(task.id, done) != done) finished.removeAll { it.id == task.id }
                    }
                }
            }
            for ((day, plans) in days) {
                item("day:$day") { SectionTitle(plans.first().date.day) }
                items(plans, { "plan:${it.id}" }) { plan -> PlanRow(plan) { nav.open(Screen.Chat(plan.room)) } }
            }
        }
    }
}

@Composable private fun SectionTitle(text: String) =
    Text(text, Modifier.padding(start = 16.dp, end = 16.dp, top = 18.dp, bottom = 6.dp).semantics { heading() }, LocalColors.current.accent, style = MaterialTheme.typography.titleSmall)

@Composable private fun PlanRow(plan: Plan, open: () -> Unit) {
    val store = LocalStore.current
    val quiet = LocalColors.current.quiet
    Row(Modifier.fillMaxWidth().clickable(onClick = open).heightIn(min = 56.dp).padding(horizontal = 16.dp, vertical = 8.dp), Arrangement.spacedBy(16.dp), Alignment.CenterVertically) {
        Text(plan.date.clock, color = quiet, style = MaterialTheme.typography.bodyLarge.copy(fontFeatureSettings = "tnum"))
        Column(Modifier.weight(1f)) {
            Text(plan.card.title)
            Text(store.room(plan.room)?.name(store.me?.id ?: "") ?: "", color = quiet, style = MaterialTheme.typography.bodyMedium)
        }
        Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null, tint = quiet)
    }
}

/** [isDone]: ticked off just now. It stays in sight for a while, in case that was a mistake. */
@Composable private fun TaskRow(task: UserTask, isDone: Boolean, change: suspend (Boolean) -> Unit) {
    val quiet = LocalColors.current.quiet
    var busy by remember { mutableStateOf(false) }
    Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(start = 4.dp, end = 16.dp, top = 4.dp, bottom = 4.dp), Arrangement.spacedBy(4.dp), Alignment.CenterVertically) {
        IconButton({
            busy = true
            lasting.launch { try { change(!isDone) } finally { busy = false } }
        }, Modifier.size(48.dp), enabled = !busy) {
            Icon(if (isDone) Icons.Default.CheckCircle else Icons.Outlined.RadioButtonUnchecked, if (isDone) "「${task.title}」の完了を取り消す" else "「${task.title}」を完了にする", tint = LocalColors.current.accent)
        }
        Column(Modifier.weight(1f)) {
            Text(task.title, color = if (isDone) quiet else MaterialTheme.colorScheme.onSurface)
            if (isDone) Text("完了。丸をもう一度押すと戻せます", color = quiet, style = MaterialTheme.typography.bodyMedium)
            else task.dueAt?.let { at ->
                val late = at < now()
                Text("${at.day} ${at.clock}${if (late) "・時刻を過ぎています" else ""}", color = if (late) MaterialTheme.colorScheme.error else quiet, style = MaterialTheme.typography.bodyMedium)
            }
        }
    }
}
