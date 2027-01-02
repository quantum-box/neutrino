package dev.musubi.app

import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.ImageDecoder
import android.net.Uri
import android.os.PersistableBundle
import android.provider.Settings
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.ArrowCircleDown
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Description
import androidx.compose.material.icons.filled.GppMaybe
import androidx.compose.material.icons.filled.Image
import androidx.compose.material.icons.filled.Key
import androidx.compose.material.icons.filled.PhoneAndroid
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.SecureFlagPolicy
import androidx.core.content.getSystemService
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.RGBLuminanceSource
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.multi.qrcode.QRCodeMultiReader
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

// Parts of these pages

@Composable private fun Trouble(text: String?) {
    if (text != null) Text(text, Modifier.semantics { liveRegion = LiveRegionMode.Polite }, color = MaterialTheme.colorScheme.error)
}

@Composable private fun Part(title: String? = null, footer: String? = null, content: @Composable ColumnScope.() -> Unit) =
    Column(Modifier.fillMaxWidth(), Arrangement.spacedBy(6.dp)) {
        if (title != null) Text(title, Modifier.padding(horizontal = 4.dp).semantics { heading() }, style = MaterialTheme.typography.titleSmall)
        Card(Modifier.fillMaxWidth(), colors = CardDefaults.cardColors(MaterialTheme.colorScheme.surfaceContainerLow), content = content)
        if (footer != null) Text(footer, Modifier.padding(horizontal = 4.dp), LocalColors.current.quiet, style = MaterialTheme.typography.bodySmall)
    }

@Composable private fun Line(text: String, under: String? = null, modifier: Modifier = Modifier, color: Color = MaterialTheme.colorScheme.onSurface,
                             start: (@Composable () -> Unit)? = null, end: (@Composable () -> Unit)? = null) =
    Row(modifier.fillMaxWidth().heightIn(min = 56.dp).padding(horizontal = 16.dp, vertical = 8.dp), Arrangement.spacedBy(16.dp), Alignment.CenterVertically) {
        start?.invoke()
        Column(Modifier.weight(1f)) {
            Text(text, color = color)
            if (under != null) Text(under, color = LocalColors.current.quiet, style = MaterialTheme.typography.bodyMedium)
        }
        end?.invoke()
    }

/** What it is called, and below that what it is. */
@Composable private fun Fact(label: String, value: String) =
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp)) {
        Text(label, color = LocalColors.current.quiet, style = MaterialTheme.typography.bodyMedium)
        SelectionContainer { Text(value, style = MaterialTheme.typography.bodyLarge.copy(fontFeatureSettings = "tnum")) }
    }

@Composable private fun Act(text: String, icon: ImageVector? = null, isDangerous: Boolean = false, enabled: Boolean = true, leads: Boolean = false, onClick: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    Line(text, modifier = Modifier.clickable(enabled, role = Role.Button, onClick = onClick),
        color = when { !enabled -> LocalColors.current.quiet; isDangerous -> scheme.error; leads -> scheme.onSurface; else -> scheme.primary },
        start = icon?.let { { Icon(it, null, tint = scheme.primary) } },
        end = if (leads) ({ Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null, tint = LocalColors.current.quiet) }) else null)
}

/** Something the owner should know about, with what can be done. */
@Composable private fun Notice(title: String, text: String, icon: ImageVector, modifier: Modifier, content: @Composable ColumnScope.() -> Unit) =
    Card(modifier.fillMaxWidth(), colors = CardDefaults.cardColors(MaterialTheme.colorScheme.surfaceContainerLow)) {
        Column(Modifier.padding(16.dp), Arrangement.spacedBy(8.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Icon(icon, null, tint = MaterialTheme.colorScheme.primary)
                Text(title, Modifier.semantics { heading() }, style = MaterialTheme.typography.titleMedium)
            }
            Text(text)
            content()
        }
    }

/** In a list, which has no margin of its own. */
private val inList = Modifier.padding(horizontal = 16.dp, vertical = 6.dp)

private fun Context.copy(text: String, isSecret: Boolean) = getSystemService<ClipboardManager>()!!.setPrimaryClip(ClipData.newPlainText("", text).apply {
    if (isSecret) description.extras = PersistableBundle().apply { putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true) }
})

@Composable private fun CopyButton(text: String, label: String, isSecret: Boolean = false) {
    val context = LocalContext.current
    var copied by remember(text) { mutableStateOf(false) }
    TextButton({ context.copy(text, isSecret); copied = true }) {
        Icon(if (copied) Icons.Default.Check else Icons.Default.ContentCopy, null, Modifier.size(18.dp))
        Text(if (copied) "コピーしました" else label, Modifier.padding(start = 8.dp))
    }
}

private const val aboutCode = "すべての端末をなくしたとき、このコードでアカウントに戻れます。運営も知らないので、なくすと教えられません。紙に書いて、家の安全な場所に置いてください。コードを知った人は、確認コードも手に入れると、あなたになりすませます。"

@Composable private fun CodeText(code: String) = Column(Modifier.fillMaxWidth().padding(12.dp), horizontalAlignment = Alignment.CenterHorizontally) {
    // Never cut off or shrunk: it gets copied by hand.
    FlowRow(Modifier.padding(vertical = 8.dp).clearAndSetSemantics { contentDescription = "復元コード"; stateDescription = code.toList().joinToString(" ") },
        Arrangement.spacedBy(16.dp), Arrangement.spacedBy(8.dp), maxItemsInEachRow = 4) {
        code.split("-").forEach { Text(it, softWrap = false, style = MaterialTheme.typography.titleLarge, fontFamily = FontFamily.Monospace, fontWeight = FontWeight.Medium) }
    }
    CopyButton(code, "復元コードをコピー", isSecret = true)
}

@Composable private fun TypeCodeDialog(onClose: () -> Unit, use: suspend (String) -> Unit) {
    // Not saved with the state of the window, because it is a secret.
    var code by remember { mutableStateOf("") }
    val work = rememberLasting()
    val here = rememberHere()
    fun submit() { if (code.isNotEmpty()) work.run { use(code); if (here()) onClose() } }
    AlertDialog(onClose, properties = DialogProperties(dismissOnClickOutside = false, securePolicy = SecureFlagPolicy.SecureOn), title = { Text("復元コード") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(12.dp)) {
                // As for a password, so that the keyboard does not learn it.
                OutlinedTextField(code, { code = it }, Modifier.fillMaxWidth(), label = { Text("復元コード") }, placeholder = { Text("例: ABCD-EFGH-…") },
                    textStyle = MaterialTheme.typography.bodyLarge.copy(fontFamily = FontFamily.Monospace),
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Password, imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions { submit() })
                Text("4文字ずつ、7つに分かれたコードです。空白や「-」は、なくてもかまいません。")
                Trouble(work.error)
            }
        },
        confirmButton = {
            TextButton({ submit() }, enabled = code.isNotEmpty() && !work.busy) {
                if (work.busy) CircularProgressIndicator(Modifier.size(20.dp).semantics { contentDescription = "確かめています" }, strokeWidth = 2.dp) else Text("決定")
            }
        }, dismissButton = { TextButton(onClose) { Text("キャンセル") } })
}

// Before this device is let in

/** Signed in, but this device is not on the owner's list yet. */
@Composable fun WaitingScreen() {
    val store = LocalStore.current
    val life = LocalLifecycleOwner.current.lifecycle
    val work = rememberLasting()
    var typing by remember { mutableStateOf(false) }
    var startingOver by remember { mutableStateOf(false) }
    var leaving by remember { mutableStateOf(false) }
    var stopping by remember { mutableStateOf(false) }
    var time by remember { mutableLongStateOf(now()) }
    LaunchedEffect(store) {
        life.repeatOnLifecycle(Lifecycle.State.STARTED) {
            while (true) {
                time = now()
                store.checkWaiting()
                delay(3000)
            }
        }
    }
    val me = store.me
    val device = remember(me?.id, time) { store.thisDevice }
    val hasCode = remember(store.keys, time) { store.hasCode }
    val restart = store.keys?.restart?.takeIf { it.device == device }

    FormPage("新しい端末でログイン", null) {
        if (me != null) Part("ログインするアカウント") { Line(me.name, "@${me.handle}") }
        MyDoubtNotice()
        if (hasCode && me != null) Part("この端末に復元コードがあります", "この端末をほかの人も使っていたときは、自分の名前か確かめてください。") {
            Act("${me.name}さん（@${me.handle}）の会話を、この端末に戻す", enabled = !work.busy) {
                work.run { if (confirmOwner("${me.name}さんの会話を、この端末に戻します")) store.recoverWithSavedCode() }
            }
        }
        if (restart != null) Part("はじめ直しの受付中", "乗っ取りを防ぐため、1日待ちます。その間に前の端末でアプリを開くと、知らせが出ます。前の端末から止められると、はじめ直せません。") {
            if (restart.readyAt <= time) Act("はじめ直す", enabled = !work.busy) { work.run { store.finishStartingOver() } }
            else Fact("使えるようになる時刻", "${restart.readyAt.day} ${restart.readyAt.clock}")
            Act("やめる", isDangerous = true, enabled = !work.busy) { stopping = true }
        }
        Part("前の端末がある", "前の端末でアカウントの画面から「スマホを替える・なくした」→「新しい端末を追加」を開き、この QR コードを読み取ってください。前の端末のカメラアプリで読み取っても開きます。") {
            if (device != null) Column(Modifier.fillMaxWidth().padding(16.dp), Arrangement.spacedBy(8.dp), Alignment.CenterHorizontally) {
                QrCode(DeviceCode.text(device), "この端末の QR コード")
                CopyButton(DeviceCode.text(device), "端末のコードをコピー")
            }
        }
        Part("前の端末がない", "紙などに書き留めた復元コードを入力してください。この端末には自動で届きません。") {
            Act("復元コードを入力", enabled = !work.busy) { typing = true }
        }
        if (restart == null) Part { Act("どちらもない", enabled = !work.busy) { startingOver = true } }
        if (work.busy) LinearProgressIndicator(Modifier.fillMaxWidth())
        Trouble(work.error)
        Part { Act("ログインをやめる", isDangerous = true, enabled = !work.busy) { leaving = true } }
    }
    if (typing) TypeCodeDialog({ typing = false }) { store.recover(it) }
    if (stopping) Confirm("はじめ直しをやめますか？", "もう一度はじめるときは、また1日待ちます。", "はじめ直しをやめる", isDangerous = true, onNo = { stopping = false }) { work.run { store.stopStartingOver() } }
    if (leaving) Confirm("ログインをやめますか？", "はじめ直しの受付も取り消します。この端末にあるトークと、まだ送れていないメッセージは消えません。", "ログインをやめる", isDangerous = true, onNo = { leaving = false }) { work.run { store.signOut() } }
    if (startingOver) Confirm("はじめ直しますか？", "名前と ID は同じですが、新しいアカウントになります。これまでのトークと用事は見られません。ボットは止まるので、もう一度追加してください。友だちには新しい申請が届くので、電話などで本人だと伝えて、承認してもらってください。使えるのは1日後からです。",
        "はじめ直す", isDangerous = true, onNo = { startingOver = false }) { work.run { store.startOver() } }
}

// What must be answered before anything else

/** Going back must not change the pages behind it. It leaves the app, as on any first page. */
@Composable private fun BackLeavesApp() {
    val activity = LocalActivity.current
    BackHandler { activity?.moveTaskToBack(true) }
}

/** Shown once for every new code. */
@Composable fun KeepCodeScreen() {
    val store = LocalStore.current
    BackLeavesApp()
    Secret()
    FormPage("復元コードを書き留めてください", null) {
        store.codeToKeep?.let { Part { CodeText(it) } }
        Text(aboutCode)
        Text("コードは、この端末の中だけに保管しています。アカウントの画面の「スマホを替える・なくした」で、あとからも見られます。", color = LocalColors.current.quiet)
        MainButton("書き留めました") { store.codeIsKept() }
    }
}

/** After coming back with the code: is the old phone still here, or did somebody take it? */
@Composable fun OldDevicesScreen() {
    val store = LocalStore.current
    val work = rememberLasting()
    var removing: MyKeys.Device? by remember { mutableStateOf(null) }
    BackLeavesApp()
    FormPage("前の端末の確認", null) {
        Text("前の端末は、手元にありますか？", Modifier.semantics { heading() }, style = MaterialTheme.typography.titleLarge)
        Part(footer = "「ない」を押すと、その端末からは新しいメッセージを見られなくなります。復元コードも新しくなります。") {
            for (device in store.oldDevices) Line(device.name, "最後に使った日：${device.seenAt.day}") {
                OutlinedButton({ removing = device }, enabled = !work.busy) {
                    Text("ない", Modifier.semantics { contentDescription = "${device.name}は手元にない" }, color = if (work.busy) Color.Unspecified else MaterialTheme.colorScheme.error)
                }
            }
        }
        Trouble(work.error)
        MainButton(if (store.oldDevices.size == 1) "手元にある" else "残りは手元にある", busy = work.busy) { store.oldDevicesAreHere() }
    }
    removing?.let { device ->
        val before = remember(device) { store.beforeRemoving }
        Confirm("${device.name}を外しますか？", before + "最後に使った日は ${device.seenAt.day} です。外した端末は、もう一度追加するまで使えません。復元コードも新しくなるので、書き留め直してください。",
            "外す", isDangerous = true, onNo = { removing = null }) {
            work.run {
                if (!confirmOwner("端末を外します")) return@run
                store.removeDevices(listOf(device.key))
                if (store.oldDevices.isEmpty()) store.oldDevicesAreHere()
            }
        }
    }
}

// Notices

/** The account is about to be deleted. Seen on all my devices, any of which can stop it. */
@Composable fun LeavingNotice() = LeavingCard(inList)

@Composable private fun LeavingCard(modifier: Modifier = Modifier) {
    val store = LocalStore.current
    val work = rememberLasting()
    val at = store.keys?.leavesAt ?: 0
    if (at == 0L) return
    Notice("このアカウントは、${at.day} ${at.clock}に削除されます", "覚えがないときや、気が変わったときは、取り消してください。", Icons.Default.Delete, modifier) {
        OutlinedButton({ work.run { store.stay() } }, enabled = !work.busy) { Text("削除を取り消す") }
        Trouble(work.error)
    }
}

/** When the server's public record of everybody's keys is not as it should be. */
@Composable fun LedgerNotice() {
    val store = LocalStore.current
    val work = rememberLasting()
    val new = store.ledgerFaults.filter { !it.read }
    val own = new.filter { it.kind == Talk.Ledger.Kind.Own }
    val split = new.filter { it.kind == Talk.Ledger.Kind.Split }
    val swap = new.filter { it.kind == Talk.Ledger.Kind.Swap }
    val gone = store.ledgerFaultsOfTheGone.filter { !it.read }
    val late = store.ledger?.late.orEmpty()
    fun names(ids: List<String>): String {
        val all = ids.distinct().sorted().map { store.knownName(it) + "さん" }
        return all.take(3).joinToString("、") + if (all.size > 3) "ほか${all.size - 3}人" else ""
    }
    @Composable fun notice(title: String, text: String, faults: List<Talk.Ledger.Fault>) = Notice(title, text, Icons.Default.GppMaybe, inList) {
        if (faults.isNotEmpty()) OutlinedButton({ work.run { store.readLedger(faults) } }, enabled = !work.busy) { Text("確認しました") }
    }
    if (own.isNotEmpty()) notice("あなたの名前で、別の鍵が登録されました", "だれかがあなたになりすまし、友だちのメッセージを読んでいるおそれがあります。電話など、このアプリ以外の方法で友だちに知らせてください。", own)
    if (split.isNotEmpty()) notice("サーバーの記録が食い違っています", "人によって違う鍵を見せているおそれがあります。原因がわかるまで、大事な話は、会って QR コードで確かめた人とだけにしてください。", split)
    if (swap.isNotEmpty()) notice("${names(swap.map { it.account })}の鍵が、途中で入れ替えられました", "前の鍵か新しい鍵のどちらかが偽物です。これまでのメッセージを、だれかに読まれたおそれがあります。会って QR コードを読み取り、本人の鍵か確かめてください。", swap)
    if (gone.isNotEmpty()) notice("${names(gone.map { it.account })}の鍵が、公開の記録と違います", "この端末が使っていた鍵は、偽物のおそれがあります。これまでのメッセージを、だれかに読まれたかもしれません。電話など、このアプリ以外の方法で本人に知らせてください。", gone)
    if (late.isNotEmpty()) notice("${names(late)}の鍵を確かめられません", "サーバーの公開の記録で確かめられるまで、メッセージを送らずに待ちます。会って QR コードを読み取れば、すぐに送れます。" + if (store.isLedgerLate) "端末の日付と時刻がずれていると確かめられないので、合っているか見てください。" else "", emptyList())
    else if (own.isEmpty() && split.isEmpty() && swap.isEmpty() && gone.isEmpty() && store.isLedgerLate) notice("友だちの鍵を、しばらく確かめられていません", "通信できる場所でアプリを開いても消えないときは、端末の日付と時刻を確かめてください。合っていれば、サーバーが答えていません。", emptyList())
}

/** My conversations as kept for all my devices, when something is the matter with them. */
@Composable fun HistoryNotice() = HistoryCard(inList)

@Composable private fun HistoryCard(modifier: Modifier = Modifier) {
    val store = LocalStore.current
    val work = rememberLasting()
    var asking by remember { mutableStateOf(false) }
    var typing by remember { mutableStateOf(false) }
    val alone = (store.mine?.active?.size ?: 1) <= 1
    when (store.history) {
        Talk.History.Waiting -> Notice("前の会話を待っています",
            if (alone) "使っている端末はこれだけなので、復元コードで受け取ってください。" else "ほかの端末でこのアプリを開くと、これまでの会話が届きます。その端末が手元になければ、復元コードでも受け取れます。",
            Icons.Default.ArrowCircleDown, modifier) {
            OutlinedButton({ typing = true }, enabled = !work.busy) { Text("復元コードで受け取る") }
            if (alone) TextButton({ asking = true }, enabled = !work.busy) { Text("あきらめて、控えを作り直す", color = if (work.busy) Color.Unspecified else MaterialTheme.colorScheme.error) }
            Trouble(work.error)
        }
        Talk.History.Wrong -> Notice("会話の控えを確かめられません", "サーバーに預けた会話が、前と食い違っています。この端末の会話は無事です。続くようなら、この端末の会話で控えを作り直せます。", Icons.Default.GppMaybe, modifier) {
            OutlinedButton({ asking = true }, enabled = !work.busy) { Text("控えを作り直す") }
            Trouble(work.error)
        }
        else -> return
    }
    if (typing) TypeCodeDialog({ typing = false }) { store.bringHistory(it) }
    if (asking) Confirm("控えを作り直しますか？", "前の控えにだけ残っている会話は、失われます。", "作り直す", isDangerous = true, onNo = { asking = false }) { work.run { store.beginHistoryAnew() } }
}

/** The server shows another key for me than this device knows. */
@Composable private fun MyDoubtNotice() {
    val store = LocalStore.current
    val work = rememberLasting()
    var asked: String? by remember { mutableStateOf(null) }
    val doubt = store.myDoubt ?: return
    if (doubt is Store.Doubt.NewKey) {
        val number = remember(doubt, store.me) { store.me?.let { store.number(it, doubt.list) } }
        Notice("この端末の記録がなくなりました", "ほかの端末のアカウントの画面で「確認番号」を見て、下と同じなら続けてください。違うときは、だれかがあなたになりすましているおそれがあります。", Icons.Default.GppMaybe, Modifier) {
            if (number != null) Text(number, style = MaterialTheme.typography.titleMedium.copy(fontFeatureSettings = "tnum"))
            OutlinedButton({ asked = doubt.list }, enabled = !work.busy) { Text("同じだった") }
            Trouble(work.error)
        }
    } else Notice(if (doubt == Store.Doubt.Mismatch) "あなたの情報を確かめられません" else "この端末の記録がなくなりました",
        "サーバーから届いた情報が、前と食い違っています。安全のため、直るまで使えません。", Icons.Default.GppMaybe, Modifier) {}
    asked?.let { list -> Confirm("確認番号は同じでしたか？", null, "同じだった", onNo = { asked = null }) { work.run { store.acceptMyNewKey(list) } } }
}

private fun intruding(restart: MyKeys.Restart) = "覚えがなければ、止めてください。止めないと、${restart.readyAt.day} ${restart.readyAt.clock}から、この端末は使えなくなります。"

/** Seen on my other devices when someone wants to begin again without my key. */
@Composable fun RestartNotice() = RestartCard(inList)

@Composable private fun RestartCard(modifier: Modifier = Modifier) {
    val store = LocalStore.current
    val work = rememberLasting()
    val restart = store.keys?.restart ?: return
    val device = remember(store.me?.id, store.keys) { store.thisDevice }
    if (restart.device == device) return
    Notice("別の端末が、このアカウントを使い始めようとしています", intruding(restart), Icons.Default.GppMaybe, modifier) {
        OutlinedButton({ work.run { store.stopStartingOver() } }, enabled = !work.busy) { Text("止める", color = if (work.busy) Color.Unspecified else MaterialTheme.colorScheme.error) }
        Trouble(work.error)
    }
}

/** The same as a question on whatever is in front: there is only a day to say no. */
@Composable fun IntruderWarning() {
    val store = LocalStore.current
    val work = rememberLasting()
    val restart = store.keys?.restart
    val intruder = remember(restart, store.seenRestart, store.me?.id) { store.intruder }
    if (intruder != null && !store.waiting) {
        // Only an answer closes it, not a touch beside it.
        AlertDialog({}, properties = DialogProperties(dismissOnBackPress = false, dismissOnClickOutside = false),
            title = { Text("別の端末が、このアカウントを使い始めようとしています") }, text = { Text(intruding(intruder), Modifier.verticalScroll(rememberScrollState())) },
            confirmButton = { TextButton({ store.seenRestart = intruder; work.run { store.stopStartingOver() } }) { Text("止める", color = MaterialTheme.colorScheme.error) } },
            dismissButton = { TextButton({ store.seenRestart = intruder }) { Text("自分がしている") } })
    }
    // Asks again, because it is still going on.
    ErrorDialog(work.error, "止められませんでした") { work.error = null; store.seenRestart = null }
}

// Devices and the recovery code

private enum class DevicesPart { Add, Code }

/** My devices, the recovery code, and what to do when a phone is replaced or lost. */
@Composable private fun DevicesPage(onBack: () -> Unit) {
    val store = LocalStore.current
    val work = rememberLasting()
    var part: DevicesPart? by rememberSaveable { mutableStateOf(null) }
    var removing: Pair<String, String>? by remember { mutableStateOf(null) }
    val device = remember(store.me?.id, store.keys) { store.thisDevice }
    BackHandler { onBack() }
    LaunchedEffect(Unit) { try { store.loadKeys() } catch (e: CancellationException) { throw e } catch (e: Exception) { work.error = e.message } }
    when (part) {
        DevicesPart.Add -> return AddDevicePage { part = null }
        DevicesPart.Code -> return RecoveryCodePage { part = null }
        null -> {}
    }
    FormPage("スマホを替える・なくした", onBack) {
        MyDoubtNotice()
        RestartCard()
        HistoryCard()
        Part("使っている端末", "なくしたときは、次の順に進めてください。\n1. Google や Apple の「探す」機能で、その端末をロックする\n2. 携帯電話会社に連絡して、SIM を止める\n3. ここで「外す」を押す") {
            // The signed list decides who is here. The server only adds names and dates.
            for (key in store.mine?.active ?: emptyList()) {
                val known = store.keys?.devices?.firstOrNull { it.key == key }
                val name = known?.name ?: "不明な端末"
                Line(name, if (key == device) "この端末" else known?.let { "追加：${it.addedAt.day}\n最後に使った日：${it.seenAt.day}" } ?: "覚えがなければ外してください") {
                    if (key != device) TextButton({ removing = key to name }, enabled = !work.busy) {
                        Text("外す", Modifier.semantics { contentDescription = "${name}を外す" }, color = if (work.busy) Color.Unspecified else MaterialTheme.colorScheme.error)
                    }
                }
            }
        }
        if (work.busy) LinearProgressIndicator(Modifier.fillMaxWidth())
        Trouble(work.error)
        Part {
            Act("新しい端末を追加", Icons.Default.Add, leads = true) { part = DevicesPart.Add }
            Act("復元コード", Icons.Default.Description, leads = true) { part = DevicesPart.Code }
        }
    }
    removing?.let { (key, name) ->
        val before = remember(key) { store.beforeRemoving }
        Confirm("${name}を外しますか？", before + "外したあとのメッセージは、その端末では見られません。画面のロックを開けられる人がいれば、これまでの会話は見られたおそれがあります。\n\nなくした端末が iPhone・iPad・Mac なら、先に Apple Account からも外してください。残っていると、新しい復元コードがその端末にも届くことがあります。\n\n復元コードは新しくなります。紙に書いたものは書き直してください。",
            "外す", isDangerous = true, onNo = { removing = null }) {
            work.run {
                if (confirmOwner("端末を外します") && !store.removeDevices(listOf(key)))
                    throw ApiError(1, "端末は外しました。ただし、この端末に復元コードがないため、コードは前のままです。「復元コード」で紙のコードを入力してから、作り直してください。")
            }
        }
    }
}

@Composable fun AddDeviceScreen(opened: String?) {
    val nav = LocalNav.current
    AddDevicePage(opened) { nav.back() }
}

/** Reads the code of a new device and signs for it. [opened]: the key from a link that opened the app. */
@Composable private fun AddDevicePage(opened: String? = null, onBack: () -> Unit) {
    val store = LocalStore.current
    val context = LocalContext.current
    val work = rememberLasting()
    val here = rememberHere()
    var text by remember { mutableStateOf("") }
    var scanning by remember { mutableStateOf(false) }
    var found: MyKeys.Device? by remember { mutableStateOf(null) }
    val hasCamera = remember { context.packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY) }
    BackHandler { onBack() }

    suspend fun lookUp(key: String) {
        val device = store.loadKeys().devices.firstOrNull { it.key == key } ?: throw ApiError(1, "このコードの端末は、あなたのアカウントにログインしていません。")
        if (device.active) throw ApiError(1, "この端末は、もう追加されています。")
        found = device
    }
    LaunchedEffect(opened) { if (opened != null) work.run { lookUp(opened) } }
    val photo = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        if (uri != null) work.run { lookUp(withContext(Dispatchers.Default) { deviceKey(context, uri) } ?: throw ApiError(1, "端末を追加する QR コードが見つかりませんでした。")) }
    }

    if (scanning) return ScanDevicePage({ scanning = false }) { scanning = false; work.run { lookUp(it) } }
    FormPage("新しい端末を追加", onBack) {
        Part {
            if (hasCamera) Act("QR コードを読み取る", Icons.Default.QrCodeScanner, enabled = !work.busy) { scanning = true }
            Act("写真の QR コードを読み取る", Icons.Default.Image, enabled = !work.busy) { photo.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) }
        }
        OutlinedTextField(text, { new ->
            val before = text
            text = new
            if (new != before) DeviceCode.key(new)?.let { work.run { lookUp(it) } }
        }, Modifier.fillMaxWidth(), label = { Text("端末のコードを貼り付け") }, keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Ascii))
        if (work.busy) LinearProgressIndicator(Modifier.fillMaxWidth())
        Trouble(work.error)
        Text("新しい端末でログインすると、QR コードが出ます。追加できるのは、自分の手元にある端末だけです。人から送られてきたコードは、絶対に使わないでください。", color = LocalColors.current.quiet)
    }
    found?.let { device ->
        Confirm("この${device.name}を追加しますか？", "${device.addedAt.day} ${device.addedAt.clock}にログインした端末です。追加すると、この端末と同じように、あなたのトークを読み書きできます。今の端末を手放すときは、先にログアウトしてください。" +
            if (opened == null) "" else "人から送られてきたリンクで開いたときは、追加しないでください。",
            "追加する", onNo = { found = null }) {
            work.run {
                if (!confirmOwner("新しい端末を追加します")) { text = ""; return@run }
                store.allow(device.key)
                if (here()) onBack()
            }
        }
    }
}

@Composable private fun ScanDevicePage(onBack: () -> Unit, onKey: (String) -> Unit) {
    var isWrong by remember { mutableStateOf(false) }
    // The camera may see the same code many times.
    var isDone by remember { mutableStateOf(false) }
    BackHandler { onBack() }
    LaunchedEffect(isWrong) { if (isWrong) { delay(3000); isWrong = false } }
    Page("QR コードを読み取る", onBack) { inside ->
        Column(Modifier.fillMaxSize().padding(inside)) {
            Text(if (isWrong) "端末を追加する QR コードではありません。" else "新しい端末の QR コードを映してください。",
                Modifier.fillMaxWidth().padding(20.dp).semantics { liveRegion = LiveRegionMode.Polite }, color = if (isWrong) MaterialTheme.colorScheme.error else Color.Unspecified)
            Box(Modifier.fillMaxWidth().weight(1f), Alignment.Center) {
                QrScanner { text ->
                    val key = DeviceCode.key(text)
                    if (key == null) isWrong = true else if (!isDone) { isDone = true; onKey(key) }
                }
            }
        }
    }
}

/** From a picture, read on this phone. */
private fun deviceKey(context: Context, uri: Uri): String? = maybe {
    val image = ImageDecoder.decodeBitmap(ImageDecoder.createSource(context.contentResolver, uri)) { decoder, info, _ ->
        decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
        decoder.setTargetSampleSize((maxOf(info.size.width, info.size.height) + 1999) / 2000)
    }
    val dots = IntArray(image.width * image.height)
    image.getPixels(dots, 0, image.width, 0, 0, image.width, image.height)
    QRCodeMultiReader().decodeMultiple(BinaryBitmap(HybridBinarizer(RGBLuminanceSource(image.width, image.height, dots))), mapOf(DecodeHintType.TRY_HARDER to true))
        .firstNotNullOfOrNull { DeviceCode.key(it.text) }
}

@Composable private fun RecoveryCodePage(onBack: () -> Unit) {
    val store = LocalStore.current
    val work = rememberLasting()
    /** With the package it opens. Once that is replaced, the code is an old one. */
    var shown: Pair<String, String>? by remember { mutableStateOf(null) }
    var isMissing by remember { mutableStateOf(false) }
    var typing by remember { mutableStateOf(false) }
    var renewing by remember { mutableStateOf(false) }
    var isLocked by remember { mutableStateOf(true) }
    LifecycleResumeEffect(Unit) { isLocked = hasScreenLock(); onPauseOrDispose {} }
    BackHandler { onBack() }
    Secret()

    fun show() = work.run {
        isMissing = store.currentCode(store.loadKeys()) == null
        if (isMissing || !confirmOwner("復元コードを表示します")) return@run
        // It may have been replaced while the owner was asked.
        shown = store.keys?.let { now -> store.currentCode(now)?.let { it to now.sealed } }
    }
    val code = shown?.takeIf { it.second == store.keys?.sealed }?.first
    FormPage("復元コード", onBack) {
        if (code != null) {
            Part { CodeText(code) }
            Text(aboutCode, color = LocalColors.current.quiet)
            Part { Act("コードを作り直す", isDangerous = true, enabled = !work.busy) { renewing = true } }
        } else if (isMissing) Part(footer = "この端末には復元コードがありません。紙に書いたコードを入力すると、ここで見たり、作り直したりできます。") {
            Act("紙のコードを入力", enabled = !work.busy) { typing = true }
        } else {
            Part { Act("復元コードを表示", enabled = !work.busy) { show() } }
            Text(aboutCode, color = LocalColors.current.quiet)
        }
        if (!isLocked) Text("この端末には画面のロックがないので、手にした人はだれでも復元コードを見られます。「設定」アプリで、画面のロックを付けてください。")
        if (work.busy) LinearProgressIndicator(Modifier.fillMaxWidth())
        Trouble(work.error)
    }
    if (typing) TypeCodeDialog({ typing = false }) { store.keepCode(it); show() }
    if (renewing) Confirm("コードを作り直しますか？", "今のコードは使えなくなります。", "作り直す", isDangerous = true, onNo = { renewing = false }) {
        // Gone from here first: if the answer is lost, it may be the old one already.
        shown = null
        work.run { store.renewCode() }
    }
}

// The account

private enum class AccountPart { Devices, Logins, Delete, Licenses }

@Composable fun AccountScreen() {
    val store = LocalStore.current
    val nav = LocalNav.current
    val work = rememberLasting()
    var part: AccountPart? by rememberSaveable { mutableStateOf(null) }
    var removing: User? by remember { mutableStateOf(null) }
    var consenting by remember { mutableStateOf(false) }
    when (part) {
        AccountPart.Devices -> return DevicesPage { part = null }
        AccountPart.Logins -> return LoginsPage { part = null }
        AccountPart.Delete -> return DeleteAccountPage { part = null }
        AccountPart.Licenses -> return LicensesPage { part = null }
        null -> {}
    }
    FormPage("アカウント", { nav.back() }) {
        Part(footer = if (store.mine == null) null else "友だちに「確認番号」を聞かれたときは、この番号を電話で伝えると、本人だと確かめてもらえます。") {
            Fact("名前", store.me?.name ?: "")
            Fact("ID", "@${store.me?.handle ?: ""}")
            store.mine?.let { Fact("確認番号", it.number) }
        }
        Part(footer = "あなたと友だちの鍵がすり替えられていないか、サーバーの公開の記録で自動で確かめています。") {
            val ledger = store.ledger
            val who = store.ledgerFaults.map { it.account }.distinct().sorted().map { if (it == store.me?.id) "あなた" else store.user(it).name }
            Fact("鍵の見張り", if (who.isNotEmpty()) "食い違いがあります（${who.joinToString("、")}）" else if (ledger == null || ledger.at == 0L) "まだ確かめていません" else "問題なし（${ledger.at.day} ${ledger.at.clock}）")
        }
        Part {
            Act("スマホを替える・なくした", Icons.Default.PhoneAndroid, leads = true) { part = AccountPart.Devices }
            Act("ログイン方法", Icons.Default.Key, leads = true) { part = AccountPart.Logins }
        }
        Part("色") {
            Column(Modifier.selectableGroup()) {
                val dark = androidx.compose.foundation.isSystemInDarkTheme()
                for (theme in Theme.entries) Line(theme.label, modifier = Modifier.selectable(theme == Theme.chosen, role = Role.RadioButton) { Theme.choose(theme) },
                    start = { RadioButton(theme == Theme.chosen, null) }, end = { Box(Modifier.size(24.dp).background(theme.bubble(dark), CircleShape)) })
            }
        }
        NoticePart()
        Part("秘書", "この端末での設定です。") {
            Line("AI の秘書を使う", modifier = Modifier.toggleable(store.aiAllowed, role = Role.Switch) { if (it) consenting = true else store.aiAllowed = false }) { Switch(store.aiAllowed, null) }
        }
        if (store.stickerAiAllowed) Part("スタンプ", "この端末での設定です。") {
            Line("AI でスタンプを作る", modifier = Modifier.toggleable(true, role = Role.Switch) { store.allowStickerAi(false) }) { Switch(true, null) }
        }
        BotSection()
        val friends = store.friends.filter { !it.isBot }
        if (friends.isNotEmpty()) Part("友だち") {
            for (friend in friends) Line(friend.name) {
                TextButton({ removing = friend }, enabled = !work.busy) {
                    Text("外す", Modifier.semantics { contentDescription = "${friend.name}を外す" }, color = if (work.busy) Color.Unspecified else MaterialTheme.colorScheme.error)
                }
            }
        }
        Trouble(work.error)
        SignOutPart()
        Part { Act("アカウントの削除", leads = true) { part = AccountPart.Delete } }
        Part { Act("ライセンス", leads = true) { part = AccountPart.Licenses } }
    }
    if (consenting) AiConsent { consenting = false }
    removing?.let { friend ->
        Confirm("${friend.name}さんを友だちから外しますか？", "お互いにメッセージを送れなくなります。これまでの会話は残ります。", "外す", isDangerous = true, onNo = { removing = null }) { work.run { store.remove(friend) } }
    }
}

@Composable private fun NoticePart() {
    val context = LocalContext.current
    var isOff by remember { mutableStateOf(!Reminders.isAllowed()) }
    val messages = Push.isPossible
    var hides by remember { mutableStateOf(Place.isSet(Reminders.HIDES)) }
    // It may have been changed in the settings meanwhile.
    LifecycleResumeEffect(Unit) { isOff = !Reminders.isAllowed(); onPauseOrDispose {} }
    Part("通知", when {
        isOff -> if (messages) "通知がオフのため、アプリを閉じている間は知らせが届きません。" else "通知がオフのため、予定や用事の時刻になっても知らせが届きません。"
        messages -> "オフにすると「新しいメッセージ」とだけ表示し、予定や用事の題名も出しません。本文はこの端末の中で開くので、運営や Google には読めません。"
        else -> "オフにすると、予定や用事の題名を通知に出しません。"
    }) {
        if (isOff) Act("端末の設定で通知をオンにする") {
            try { context.startActivity(Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName)) } catch (_: ActivityNotFoundException) {}
        }
        Line(if (messages) "名前と本文を表示" else "予定や用事の題名を表示", modifier = Modifier.toggleable(!hides, !isOff, Role.Switch) {
            hides = !it
            Place.set(Reminders.HIDES, !it)
            Reminders.renew()
            Push.renew()
        }, color = if (isOff) LocalColors.current.quiet else MaterialTheme.colorScheme.onSurface) { Switch(!hides, null, enabled = !isOff) }
    }
}

/** How I sign in, and moving to a new phone number. */
@Composable private fun LoginsPage(onBack: () -> Unit) {
    val store = LocalStore.current
    val work = rememberLasting()
    var changing by remember { mutableStateOf(false) }
    /** What to do once the code was typed. */
    var typing: (suspend () -> Unit)? by remember { mutableStateOf(null) }
    var methods: SignInMethods? by remember { mutableStateOf(null) }
    val phone = store.keys?.phone
    val activity = LocalActivity.current
    var email: String? by remember { mutableStateOf(store.me?.let { Secrets.email(it.id) }) }
    BackHandler { onBack() }
    LaunchedEffect(Unit) { try { methods = Api.call("GET", "/v1/methods", null) } catch (e: CancellationException) { throw e } catch (_: Exception) {} }
    /** The code on this device may be used only by its owner. Otherwise the one on paper is needed. */
    fun withCode(reason: String, go: suspend () -> Unit) = work.run {
        if (store.currentCode(store.loadKeys()) == null) typing = go else if (confirmOwner(reason)) go()
    }
    LaunchedEffect(Unit) { try { store.loadKeys() } catch (e: CancellationException) { throw e } catch (_: Exception) {} }
    FormPage("ログイン方法", onBack) {
        Part(footer = "新しい端末でログインするときの本人確認に使います。" +
            if (store.keys?.tachyon == true) "\n\nTACHYON のメールアドレスは、本人確認の後に TACHYON の画面に出ます。同じ画面で退会すると、このアカウントもすぐに消えます。" else "") {
            Fact("電話番号", phone ?: "なし")
            if (store.keys?.google == true) {
                Fact("Google アカウント", email ?: "使えます")
                val client = methods?.google
                if (email == null && client != null && activity != null) Act("どの Google アカウントか確かめる", enabled = !work.busy) {
                    work.run { Google.prove(activity, client)?.let { store.learnEmail(it); email = it.email } }
                }
            }
            if (store.keys?.tachyon == true) {
                Fact("TACHYON アカウント", "使えます")
                Act("TACHYON の登録メールを確かめる", enabled = !work.busy) { work.run { Member.openAccount(store.token) } }
            } else if (methods?.tachyon == true) Act("TACHYON アカウントを追加", enabled = !work.busy) { withCode("ログイン方法を追加します") { Member.begin(adding = true) } }
            if (store.keys?.apple == true) Fact("Apple Account", "iPhone や Mac で使えます")
        }
        Trouble(work.error)
        // Without SMS, nobody could finish what this begins.
        if (methods?.phone == false) return@FormPage Text("電話番号でのログインは、まだ使えません。", color = LocalColors.current.quiet)
        Text(if (phone == null) "番号を登録" else "番号を変える", Modifier.padding(horizontal = 4.dp).semantics { heading() }, style = MaterialTheme.typography.titleSmall)
        if (changing) PhoneProof("新しい番号を確かめます。") { ticket ->
            lasting.async { store.addLogin(ticket) }.await()
            changing = false
        } else MainButton(if (phone == null) "電話番号を登録" else "新しい番号に変える", busy = work.busy) { withCode("ログインに使う電話番号を変えます") { changing = true } }
        Text("盗まれた端末から変えられないように、復元コードも使います。", color = LocalColors.current.quiet)
    }
    typing?.let { go -> TypeCodeDialog({ typing = null }) { store.keepCode(it); go() } }
}

@Composable private fun SignOutPart() {
    val store = LocalStore.current
    val asker = rememberWork()
    val work = rememberLasting()
    /** Some of what was said is only on this device. */
    var state: Talk.Kept? by remember { mutableStateOf(null) }
    Part { Act("この端末からログアウト", isDangerous = true, enabled = !asker.busy && !work.busy) { asker.run { state = store.everythingIsKept() } } }
    state?.let {
        val last = (store.mine?.active?.size ?: 1) <= 1
        Confirm("ログアウトしますか？",
            (if (it.handed) "" else "ほかの端末に、これまでの会話がまだ届いていません。先にその端末でアプリを開き、会話が出るまで待ってください。\n\n") +
                (if (it.kept) "" else "この端末の会話を、まだ全部は控えに入れられていません。通信できる場所でやり直すと、失わずに済みます。\n\n") +
                (if (store.hasUnsent) "まだ送れていないメッセージと、書きかけの文は消えます。" else "") +
                (if (last) "使っている端末はこれだけです。先に復元コードを書き留めてください。コードがないと、これまでのトークは見られなくなります。"
                else "この端末を一覧から外します。もう一度使うには、ほかの端末からの追加か、復元コードが必要です。") + "この端末に保管している復元コードも消えます。",
            "ログアウト", isDangerous = true, onNo = { state = null }) { work.run { store.signOut() } }
    }
    ErrorDialog(work.error, "ログアウトできませんでした") { work.error = null }
}

/** Deleting the account, with a week to think again. Members of Tachyon leave there, and at once. */
@Composable private fun DeleteAccountPage(onBack: () -> Unit) {
    val store = LocalStore.current
    val work = rememberLasting()
    var asking by remember { mutableStateOf(false) }
    BackHandler { onBack() }
    FormPage("アカウントの削除", onBack) {
        LeavingCard()
        Text("スマホを替えるだけなら、削除はいりません。「スマホを替える・なくした」から移せます。")
        val isMember = store.keys?.tachyon == true
        if (isMember || (store.keys?.leavesAt ?: 0L) == 0L) {
            Part(footer = (if (isMember) "TACHYON の画面を開きます。そこで退会すると、このアカウントもすぐに削除します。取り消せません。同じ画面の「すべての端末からログアウト」は、このアプリには効きません。端末は「スマホを替える・なくした」から外せます。" else "7日後に削除します。それまでは、どの端末からでも取り消せます。") +
                "\n\n名前、友だち、予定、預けた会話の控え、送った写真がサーバーから消えます。ID は、なりすましを見つけるための記録に残ります。友だちが受け取ったメッセージは、友だちの端末に残ります。" + if (store.bots.isEmpty()) "" else "\n\nボットも止まり、元には戻せません。") {
                Act("アカウントを削除", isDangerous = true, enabled = !work.busy) {
                    if (isMember) work.run { if (confirmOwner("アカウントを削除します")) Member.openAccount(store.token) } else asking = true
                }
            }
            Trouble(work.error)
        }
    }
    if (asking) Confirm("7日後に削除しますか？", null, "削除する", isDangerous = true, onNo = { asking = false }) { work.run { if (confirmOwner("アカウントを削除します")) store.askToDelete() } }
}
