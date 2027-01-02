package dev.musubi.app

import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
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
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.autofill.ContentType
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentType
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import java.text.Normalizer
import kotlinx.coroutines.delay

/** Prove a phone number or an account elsewhere, then go on to the account behind it or make one. */
@Composable fun SignInScreen() {
    val store = LocalStore.current
    var ticket: Ticket? by remember { mutableStateOf(null) }
    val now = ticket
    if (now == null) SignInPage("${stringResource(R.string.app_name)}へようこそ", when {
        store.wasEnded -> "ログインが終わりました。ほかの端末から外されたか、始め直しを止められたか、アカウントが削除された可能性があります。使うには、もう一度ログインしてください。"
        store.openedInvite == null -> "家族や友だちとのトークと予定を、ひとつに。"
        else -> "招待を受け取りました。ログインすると、続きを開きます。"
    }) { Proofs { ticket = it } }
    else if (now.user == null) NewNumber(now) { ticket = null }
    else KnownNumber(now, now.user) { ticket = it }
}

/** Nobody uses this number or account elsewhere yet. Someone with a new one must not end up with a second account. */
@Composable private fun NewNumber(ticket: Ticket, back: () -> Unit) {
    val store = LocalStore.current
    val work = rememberLasting()
    var isNew by remember { mutableStateOf(false) }
    var typing by remember { mutableStateOf(false) }
    var code by remember { mutableStateOf("") }
    var found: Findings? by remember { mutableStateOf(null) }
    val account = found
    if (isNew) NewAccount(ticket, { isNew = false }, back)
    else if (typing) TypeCode({ typing = false }) { typed ->
        found = store.find(typed)
        code = typed
        typing = false
    }
    else if (account != null) SignInPage("あなたのアカウントですか？", "復元コードで見つかりました。") {
        fun leave() { found = null; code = ""; work.error = null }
        BackHandler { if (!work.busy) leave() }
        Person(account.name, account.handle)
        Quiet(if (ticket.isPhone) "続けると、これからはこの電話番号でログインします。前の番号では入れなくなります。" else "続けると、これからはこの${ticket.place}でもログインできます。")
        Problem(work.error)
        GoingIn("このアカウントに戻る", work, account.account, account.handle) { store.comeBack(account, ticket, code) }
        Other("戻る", !work.busy) { leave() }
    }
    else SignInPage(if (ticket.isPhone) "はじめての番号です" else "はじめてのログインです", "この${ticket.place}のアカウントは、まだありません。") {
        Address(ticket)
        BackHandler(onBack = back)
        MainButton("新しくはじめる") { isNew = true }
        Quiet(if (ticket.isPhone) "前から使っている方は、新しくはじめないでください。前のスマホが使えるなら、先にそちらの「ログイン方法」で番号を変えます。前の番号が使えるなら、その番号でログインします。どちらもなければ、復元コードを使います。" else "前から使っている方は、新しくはじめないでください。前と同じ方法でログインするか、復元コードを使います。")
        Other("復元コードがある") { typing = true }
        Other("前からのアカウントでログイン", onClick = back)
    }
}

@Composable private fun TypeCode(back: () -> Unit, use: suspend (String) -> Unit) {
    var code by remember { mutableStateOf("") }
    // Nothing is found any more once the page is closed.
    val work = rememberWork()
    val focus = remember { FocusRequester() }
    fun submit() { if (code.isNotEmpty()) work.run { use(code) } }
    Secret()
    BackHandler(onBack = back)
    FormPage("復元コード", back) {
        OutlinedTextField(code, { code = it }, Modifier.fillMaxWidth().focusRequester(focus), label = { Text("復元コード") }, placeholder = { Text("例: ABCD-EFGH-…") },
            supportingText = { Text("4文字ずつ、7つに分かれたコードです。空白や「-」は、なくてもかまいません。") },
            textStyle = MaterialTheme.typography.bodyLarge.copy(fontFamily = FontFamily.Monospace),
            // As for a password, so that the keyboard does not learn it.
            keyboardOptions = KeyboardOptions(KeyboardCapitalization.Characters, autoCorrectEnabled = false, KeyboardType.Password, ImeAction.Done), keyboardActions = KeyboardActions { submit() })
        Problem(work.error)
        MainButton("決定", code.isNotEmpty(), work.busy) { submit() }
    }
    LaunchedEffect(Unit) { focus.requestFocus() }
}

/** All that the server lets people sign in with here. */
@Composable private fun Proofs(onProof: suspend (Ticket) -> Unit) {
    val work = rememberLasting()
    val asking = rememberWork()
    val activity = LocalActivity.current
    var methods: SignInMethods? by remember { mutableStateOf(null) }
    fun ask() = asking.run { methods = Api.call("GET", "/v1/methods", null) }
    LaunchedEffect(Unit) { ask() }
    LaunchedEffect(Member.back) {
        val back = Member.back ?: return@LaunchedEffect
        Member.back = null
        work.run { Member.finish(back, adding = false)?.let { onProof(it) } }
    }
    val known = methods
    if (known == null) {
        Problem(asking.error)
        if (asking.error != null) MainButton("もう一度つなぐ") { ask() }
        else Row(Modifier.fillMaxWidth().heightIn(min = 50.dp), Arrangement.spacedBy(12.dp, Alignment.CenterHorizontally), Alignment.CenterVertically) {
            CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
            Quiet("サーバーにつないでいます…")
        }
        return
    }
    if (known.phone) PhoneProof("", onProof)
    if (known.google != null || known.tachyon) Problem(work.error)
    if (known.tachyon) MainButton("TACHYON で続ける", activity != null, work.busy) { work.run { Member.begin(adding = false) } }
    known.google?.let { client ->
        MainButton("Google で続ける", activity != null, work.busy) {
            work.run { Google.prove(activity!!, client)?.let { onProof(it) } }
        }
    }
    if (!known.phone && known.google == null && !known.tachyon) Quiet("このサーバーでは、まだ Android からログインできません。")
}

/** Asks for a phone number and the code sent to it. [purpose]: a sentence shown above the number, if there is anything to say. */
@Composable fun PhoneProof(purpose: String, onProof: suspend (Ticket) -> Unit) {
    var phone by rememberSaveable { mutableStateOf("") }
    var code by remember { mutableStateOf("") }
    // Kept if the app is closed while its owner reads the message.
    var sent by rememberSaveable { mutableStateOf(false) }
    /** Goes with the code. Only this device has it. */
    var request by rememberSaveable { mutableStateOf("") }
    var sentAt by remember { mutableLongStateOf(0) }
    /** Only from a development server, for a phone that no SMS reaches. */
    var shown: String? by rememberSaveable { mutableStateOf(null) }
    var again by remember { mutableStateOf(false) }
    val work = rememberLasting()

    fun send() {
        if (phone.isEmpty()) return
        work.run {
            val reply: Map<String, String> = try { Api.call("POST", "/v1/phone", null, mapOf("phone" to phone)) } catch (e: Exception) { code = ""; throw e }
            request = reply["request"] ?: ""
            shown = reply["shown"]
            code = ""
            sentAt = now()
            sent = true
        }
    }
    fun check() {
        if (code.length < 6) return
        // Full-width digits count too.
        val typed = Normalizer.normalize(code, Normalizer.Form.NFKC)
        work.run { try { onProof(Api.call("POST", "/v1/phone/check", null, mapOf("request" to request, "code" to typed))) } catch (e: Exception) { code = ""; throw e } }
    }
    fun correct() { sent = false; code = ""; work.error = null }

    Column(Modifier.fillMaxWidth(), Arrangement.spacedBy(12.dp)) {
        if (sent) {
            BackHandler(!work.busy) { correct() }
            val focus = remember { FocusRequester() }
            LaunchedEffect(Unit) { focus.requestFocus() }
            LaunchedEffect(sentAt) { again = false; delay(30_000); again = true }
            Text(shown?.let { "試験中のため、SMS は届きません。確認コードは $it です。" } ?: "$phone に確認コードを送りました。")
            OutlinedTextField(code, { code = it; if (it.length == 6) check() }, Modifier.fillMaxWidth().focusRequester(focus).semantics { contentType = ContentType.SmsOtpCode },
                label = { Text("6桁の確認コード") }, singleLine = true,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number, imeAction = ImeAction.Done), keyboardActions = KeyboardActions { check() })
            Problem(work.error)
            MainButton("続ける", code.length >= 6, work.busy) { check() }
            FlowRow(Modifier.fillMaxWidth(), Arrangement.SpaceBetween) {
                TextButton({ correct() }, Modifier.heightIn(min = 48.dp), !work.busy) { Text("番号を直す") }
                TextButton({ send() }, Modifier.heightIn(min = 48.dp), again && !work.busy) { Text("もう一度送る") }
            }
        } else {
            if (purpose.isNotEmpty()) Text(purpose)
            OutlinedTextField(phone, { phone = it }, Modifier.fillMaxWidth().semantics { contentType = ContentType.PhoneNumber },
                label = { Text("携帯電話の番号") }, singleLine = true,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Phone, imeAction = ImeAction.Done), keyboardActions = KeyboardActions { send() })
            Problem(work.error)
            MainButton("確認コードを受け取る", phone.isNotEmpty(), work.busy) { send() }
        }
    }
}

@Composable private fun NewAccount(ticket: Ticket, back: () -> Unit, restart: () -> Unit) {
    val store = LocalStore.current
    val work = rememberLasting()
    var name by rememberSaveable { mutableStateOf("") }
    var handle by rememberSaveable { mutableStateOf("") }
    BackHandler { if (!work.busy) back() }
    SignInPage("はじめまして", "トークに出る名前と、友だちがあなたを探すための ID を決めてください。どちらも、あとから変えられません。") {
        val isLong = name.trim().points > 30
        OutlinedTextField(name, { name = it }, Modifier.fillMaxWidth(), label = { Text("名前") }, singleLine = true, isError = isLong,
            supportingText = if (isLong) ({ Text("30文字までにしてください。") }) else null,
            keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Next))
        // The Japanese keyboard opens with letters only for this type.
        var free: Boolean? by remember { mutableStateOf(null) }
        LaunchedEffect(handle) {
            free = null
            if (!Handle.isRight(handle)) return@LaunchedEffect
            delay(400)
            free = store.isFree(handle, ticket)
        }
        val mistake = Handle.problem(handle) ?: if (free == false) Handle.TAKEN else null
        OutlinedTextField(handle, { handle = Handle.typed(it) }, Modifier.fillMaxWidth(), label = { Text("ID") }, placeholder = { Text("例: hanako_24") }, singleLine = true, isError = mistake != null,
            supportingText = { Text(mistake ?: if (free == true) Handle.FREE else Handle.RULE, if (mistake == null && free == null) Modifier else Modifier.semantics { liveRegion = LiveRegionMode.Polite }) },
            keyboardOptions = KeyboardOptions(KeyboardCapitalization.None, autoCorrectEnabled = false, KeyboardType.Password, ImeAction.Done))
        Problem(work.error)
        GoingIn("はじめる", work, ticket.account, null, name.isNotBlank() && !isLong && Handle.isRight(handle) && free != false) { store.signUp(ticket, handle, name) }
        Other("最初に戻る", !work.busy, restart)
    }
}

/** The number or account elsewhere has an account here. Numbers get new owners, so ask before going in. */
@Composable private fun KnownNumber(ticket: Ticket, user: User, use: (Ticket?) -> Unit) {
    val store = LocalStore.current
    val work = rememberLasting()
    BackHandler { if (!work.busy) use(null) }
    SignInPage("あなたのアカウントですか？", "この${ticket.place}には、すでにアカウントがあります。") {
        Address(ticket)
        Person(user.name, user.handle)
        Problem(work.error)
        GoingIn("自分のアカウント", work, ticket.account, user.handle) { store.signIn(ticket) }
        // Unlike numbers, these are never given to somebody else.
        if (ticket.isPhone) Other("ほかの人のアカウント", !work.busy) {
            work.run {
                use(try { Api.call<Ticket, _>("POST", "/v1/separate", null, mapOf("ticket" to ticket.ticket)) } catch (e: ApiError) {
                    throw if (e.status == 409) ApiError(409, "このアカウントは最近も使われているので、この番号ではまだ始められません。別の番号を使ってください。") else e
                })
            }
        }
        Other("最初に戻る", !work.busy) { use(null) }
    }
}

/** Asks before another account takes the place of the one that was used here. */
@Composable private fun GoingIn(title: String, work: Work, account: String, handle: String?, enabled: Boolean = true, go: suspend () -> Unit) {
    val store = LocalStore.current
    var asking by remember { mutableStateOf(Store.Switch.None) }
    MainButton(title, enabled, work.busy) {
        val change = try { store.replaces(account, handle) } catch (e: Exception) { work.error = e.message; return@MainButton }
        if (change == Store.Switch.None) work.run(go) else asking = change
    }
    if (asking == Store.Switch.None) return
    val anew = asking == Store.Switch.BegunAnew
    Confirm(if (anew) "ご自分で、はじめ直しましたか？" else "別のアカウントに切り替えますか？",
        (if (anew) "ID は同じですが、この端末で使っていたものとは別の、新しいアカウントです。覚えがなければ、だれかがあなたになりすましているおそれがあります。" else "この端末で前に使っていたアカウントとは別です。") +
            "前のアカウントのトーク、書きかけた文、まだ送れていないメッセージは、この端末から消えます。",
        if (anew) "はじめ直した" else "切り替える", isDangerous = true, onNo = { asking = Store.Switch.None }) { work.run(go) }
}

/** In the middle while it fits, and scrolls when it does not. */
@Composable private fun SignInPage(title: String, text: String, content: @Composable ColumnScope.() -> Unit) =
    Box(Modifier.fillMaxSize().safeDrawingPadding(), Alignment.Center) {
        Column(Modifier.widthIn(max = 420.dp).fillMaxWidth().verticalScroll(rememberScrollState()).padding(24.dp), Arrangement.spacedBy(14.dp)) {
            Text(title, Modifier.fillMaxWidth().semantics { heading() }, textAlign = TextAlign.Center, fontWeight = FontWeight.Bold, style = MaterialTheme.typography.headlineMedium)
            Text(text, Modifier.fillMaxWidth().padding(bottom = 6.dp), color = LocalColors.current.quiet, textAlign = TextAlign.Center)
            content()
        }
    }

@Composable private fun Person(name: String, handle: String) = Column(Modifier.fillMaxWidth(), Arrangement.spacedBy(6.dp), Alignment.CenterHorizontally) {
    Avatar(name)
    Text(name, textAlign = TextAlign.Center, fontWeight = FontWeight.Bold, style = MaterialTheme.typography.titleLarge)
    Text("@$handle", color = LocalColors.current.quiet)
}

/** Which of their accounts elsewhere it was. */
@Composable private fun Address(ticket: Ticket) {
    if (ticket.email != null) Text(ticket.email, Modifier.fillMaxWidth(), textAlign = TextAlign.Center, fontWeight = FontWeight.Medium)
}

@Composable private fun Quiet(text: String) = Text(text, color = LocalColors.current.quiet, style = MaterialTheme.typography.bodyMedium)

/** Always there, because screen readers only announce what changes in something they know. */
@Composable private fun Problem(text: String?) = Text(text ?: "", Modifier.fillMaxWidth().semantics { liveRegion = LiveRegionMode.Assertive },
    color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodyMedium)

@Composable private fun Other(text: String, enabled: Boolean = true, onClick: () -> Unit) =
    TextButton(onClick, Modifier.fillMaxWidth().heightIn(min = 48.dp), enabled) { Text(text, textAlign = TextAlign.Center) }
