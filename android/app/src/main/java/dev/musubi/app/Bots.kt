package dev.musubi.app

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Photo
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.DialogWindowProvider
import androidx.core.view.WindowCompat

/** Programs that chat with me, and only with me. */
@Composable fun BotSection() {
    val store = LocalStore.current
    var removing: User? by remember { mutableStateOf(null) }
    var adding by remember { mutableStateOf(false) }
    Column(Modifier.fillMaxWidth()) {
        Text("ボット", Modifier.padding(horizontal = 4.dp).semantics { heading() }, style = MaterialTheme.typography.titleSmall)
        for (bot in store.bots) Row(Modifier.fillMaxWidth().heightIn(min = 56.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(bot.name, Modifier.weight(1f), style = MaterialTheme.typography.bodyLarge)
            TextButton({ removing = bot }, Modifier.semantics { contentDescription = "${bot.name}を削除" }) { Text("削除", color = MaterialTheme.colorScheme.error) }
        }
        QrRow(Icons.Default.Add, "ボットを追加") { adding = true }
        Text("自分のパソコンなどで動かすプログラムと、1対1で話せます。グループには入りません。", color = LocalColors.current.quiet, style = MaterialTheme.typography.bodySmall)
    }
    DeleteBotDialog(removing) { removing = null }
    if (adding) AddBotPage { adding = false }
}

/** Asks first, then deletes. Shown while there is a [bot]. */
@Composable internal fun DeleteBotDialog(bot: User?, onClose: () -> Unit) {
    val store = LocalStore.current
    val work = rememberLasting()
    if (bot != null) Confirm("${bot.name}を削除しますか？", "ボットは止まり、元には戻せません。これまでの会話は残ります。", "削除", isDangerous = true, onNo = onClose) { work.run { store.remove(bot) } }
    ErrorDialog(work.error, "削除できませんでした") { work.error = null }
}

/** Reads the code on the bot's screen. A window of its own, because it is opened from within another page. */
@Composable private fun AddBotPage(onClose: () -> Unit) {
    var scanning by remember { mutableStateOf(false) }
    Dialog({ if (scanning) scanning = false else onClose() }, DialogProperties(dismissOnClickOutside = false, usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        val view = LocalView.current
        val isLight = !isSystemInDarkTheme()
        SideEffect {
            (view.parent as? DialogWindowProvider)?.window?.let { window ->
                WindowCompat.getInsetsController(window, view).run { isAppearanceLightStatusBars = isLight; isAppearanceLightNavigationBars = isLight }
            }
        }
        Surface { AddBotSteps(null, scanning, { scanning = it }, onClose) }
    }
}

/** The same for a code from a link that opened the app. */
@Composable fun AddBotScreen(opened: String) {
    val nav = LocalNav.current
    var scanning by remember { mutableStateOf(false) }
    BackHandler { if (scanning) scanning = false else nav.back() }
    AddBotSteps(opened, scanning, { scanning = it }) { nav.back() }
}

@Composable private fun AddBotSteps(opened: String?, scanning: Boolean, onScanning: (Boolean) -> Unit, onClose: () -> Unit) {
    var code by remember { mutableStateOf(opened) }
    var name by remember { mutableStateOf("") }
    val here = rememberHere()
    val work = rememberLasting()
    if (scanning) QrScanPage("ボットの画面の QR コードを映してください。", "ボットを追加する QR コードではありません。", { onScanning(false) }) { text ->
        val found = BotCode.find(text) ?: return@QrScanPage false
        onScanning(false); code = found; work.error = null
        true
    } else AddBotForm(code, code != null && code == opened, { code = it }, name, { name = it }, work, { onScanning(true) }, { if (here()) onClose() }, onClose)
}

@Composable private fun AddBotForm(code: String?, isFromLink: Boolean, onCode: (String?) -> Unit, name: String, onName: (String) -> Unit, work: Work, onScan: () -> Unit, onDone: () -> Unit, onClose: () -> Unit) {
    val store = LocalStore.current
    val context = LocalContext.current
    val quiet = LocalColors.current.quiet
    var text by remember { mutableStateOf("") }
    val photo = rememberQrPhoto({ BotCode.find(it) != null }) { texts ->
        val found = texts?.firstNotNullOfOrNull { BotCode.find(it) }
        if (found != null) { onCode(found); work.error = null } else work.error = "ボットを追加する QR コードが見つかりませんでした。"
    }
    fun add() {
        if (code == null || name.isBlank()) return
        work.run {
            if (!confirmOwner("ボットを追加します")) return@run
            try { store.addBot(code, name.trim()) } catch (e: KeyError) {
                throw if (e.word == "bad_code") ApiError(0, "このコードは正しくありません。ボットの画面から、もう一度読み取ってください。") else e
            }
            onDone()
        }
    }
    FormPage("ボットを追加", onClose) {
        if (code == null) {
            Column {
                if (remember { hasCamera(context) }) QrRow(Icons.Default.QrCodeScanner, "QR コードを読み取る", !photo.busy, onClick = onScan)
                QrRow(Icons.Default.Photo, if (photo.busy) "写真を確認しています…" else "写真の QR コードを読み取る", !photo.busy) { work.error = null; photo.start() }
            }
            OutlinedTextField(text, {
                text = it
                BotCode.find(it)?.let { found -> onCode(found); text = ""; work.error = null }
            }, Modifier.fillMaxWidth(), label = { Text("ボットのコードを貼り付け") }, maxLines = 4,
                keyboardOptions = KeyboardOptions(KeyboardCapitalization.None, autoCorrectEnabled = false, keyboardType = KeyboardType.Password))
            Text("ボットを始めると、その画面に QR コードが出ます。自分で動かしているボットのコードだけを使ってください。人から送られてきたコードを使うと、書いたことをその人に読まれます。", color = quiet, style = MaterialTheme.typography.bodyMedium)
            QrProblem(work.error)
        } else {
            OutlinedTextField(name, onName, Modifier.fillMaxWidth(), label = { Text("ボットの名前") }, singleLine = true,
                supportingText = { Text("コードを読み取りました。名前は、サーバーにも保存されます。" + if (isFromLink) "人から送られてきたリンクで開いたときは、追加しないでください。書いたことをその人に読まれます。" else "") },
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done), keyboardActions = KeyboardActions(onDone = { add() }))
            QrProblem(work.error)
            MainButton("追加する", name.isNotBlank(), work.busy) { add() }
            TextButton({ onCode(null); work.error = null }, Modifier.fillMaxWidth().heightIn(min = 48.dp), !work.busy) { Text("コードを読み直す") }
        }
    }
}
