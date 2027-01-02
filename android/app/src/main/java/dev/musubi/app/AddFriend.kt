package dev.musubi.app

import android.Manifest
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.graphics.PixelFormat
import android.graphics.PorterDuff
import android.net.Uri
import android.provider.Settings
import android.util.Size
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.core.resolutionselector.AspectRatioStrategy
import androidx.camera.core.resolutionselector.ResolutionSelector
import androidx.camera.core.resolutionselector.ResolutionStrategy
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.lifecycle.awaitInstance
import androidx.camera.view.PreviewView
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Link
import androidx.compose.material.icons.filled.NoPhotography
import androidx.compose.material.icons.filled.PersonOff
import androidx.compose.material.icons.filled.Photo
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Share
import androidx.compose.material.icons.outlined.VerifiedUser
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.core.content.getSystemService
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.MultiFormatReader
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.RGBLuminanceSource
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.multi.qrcode.QRCodeMultiReader
import com.google.zxing.qrcode.decoder.ErrorCorrectionLevel
import com.google.zxing.qrcode.encoder.Encoder
import java.util.concurrent.Executors
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private sealed interface AddStep {
    data object Scan : AddStep
    data object Search : AddStep
    data class LookUp(val source: Found.Source) : AddStep
    data class Person(val found: Found) : AddStep
}

/** Every way to add someone: show or read a QR code, send a link, or search by ID. */
@Composable fun AddFriendScreen() {
    val store = LocalStore.current
    val nav = LocalNav.current
    var path by remember { mutableStateOf(emptyList<AddStep>()) }
    var searched by rememberSaveable { mutableStateOf("") }
    var invite: Invite? by remember { mutableStateOf(null) }
    var problem: String? by remember { mutableStateOf(null) }
    var notice: String? by remember { mutableStateOf(null) }
    var renewing by remember { mutableStateOf(false) }
    var known by remember { mutableStateOf(store.joined) }
    var arrived: User? by remember { mutableStateOf(null) }
    val scope = rememberCoroutineScope()

    suspend fun load(renew: Boolean = false) {
        problem = null
        try {
            invite = store.invite(renew)
            if (renew) notice = "新しい QR コードとリンクになりました。"
        } catch (e: CancellationException) { throw e } catch (e: Exception) { if (renew) notice = e.message else problem = e.message }
    }
    LaunchedEffect(Unit) { load() }
    // Someone just used the code on this screen.
    LaunchedEffect(store.joined) {
        val user = store.joined.firstOrNull { it !in known }
        known = store.joined
        if (path.isNotEmpty() || user == null) return@LaunchedEffect
        renewing = false
        path = listOf(AddStep.Person(Found(Found.Source.Id(user.handle), user, Found.Status.Friends, null)))
        arrived = user
    }
    // Counts as seen only once it has really been on screen, not while this is closing.
    LaunchedEffect(arrived) {
        val user = arrived ?: return@LaunchedEffect
        delay(1000)
        lasting.launch { store.seen(user) }
    }

    val back = { path = path.dropLast(1) }
    BackHandler(path.isNotEmpty()) { back() }
    when (val step = path.lastOrNull()) {
        // Replaces the scanner, so going back does not read the same code again.
        AddStep.Scan -> return QrScanPage("相手の QR コードを映してください。", "友だち追加用の QR コードではありません。", back) { text ->
            Invite.code(text, inPerson = true)?.let { path = listOf(AddStep.LookUp(Found.Source.ByInvite(it))) } != null
        }
        AddStep.Search -> return SearchPage(searched, { searched = it }, back) { path = path + AddStep.Person(it) }
        is AddStep.LookUp -> return FindPersonPage(step.source, back)
        is AddStep.Person -> return PersonPage(step.found, back)
        null -> {}
    }

    // My invite with the fingerprint of my key, which the server cannot swap.
    val link = store.myFingerprint?.let { invite?.link(it) }
    val context = LocalContext.current
    val pick = rememberQrPhoto({ Invite.code(it) != null }) { texts ->
        val code = texts?.firstNotNullOfOrNull { Invite.code(it) }
        if (code != null) path = listOf(AddStep.LookUp(Found.Source.ByInvite(code)))
        else notice = if (texts == null) "写真を読み込めませんでした。" else if (texts.isEmpty()) "QR コードが見つかりませんでした。" else "友だち追加用の QR コードではありません。"
    }
    FormPage("友だちを追加", { nav.back() }) {
        MyCode(link, problem) { scope.launch { load() } }
        invite?.let { Text("この QR コードかリンクを受け取った人は、${it.expiresAt.day}まで、承認なしで友だちになれます。", style = MaterialTheme.typography.bodySmall, color = LocalColors.current.quiet) }
        Column {
            HorizontalDivider()
            if (link != null) {
                val message = "${store.me?.name ?: ""}です。「${stringResource(R.string.app_name)}」というアプリで、このリンクから友だちになれます。"
                QrRow(Icons.Default.Share, "招待リンクを送る") {
                    context.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, "$message\n$link"), null))
                }
                CopyLink(link)
            }
            if (remember { hasCamera(context) }) QrRow(Icons.Default.QrCodeScanner, "QR コードを読み取る") { path = listOf(AddStep.Scan) }
            QrRow(Icons.Default.Photo, if (pick.busy) "写真を確認しています…" else "写真の QR コードを読み取る", !pick.busy) { pick.start() }
            QrRow(Icons.Default.Search, "ID かリンクで探す") { path = listOf(AddStep.Search) }
            HorizontalDivider()
            if (invite != null) QrRow(Icons.Default.Refresh, "QR コードとリンクを作り直す", isDangerous = true) { renewing = true }
        }
    }
    if (renewing) Confirm("QR コードとリンクを作り直しますか？", "これまでの QR コードとリンクは使えなくなります。すでに友だちになった人は、そのままです。友だちは、アカウントの画面から外せます。",
        "作り直す", isDangerous = true, onNo = { renewing = false }) { lasting.launch { load(renew = true) } }
    notice?.let { AlertDialog({ notice = null }, text = { Text(it) }, confirmButton = { TextButton({ notice = null }) { Text("OK") } }) }
}

@Composable private fun MyCode(link: String?, problem: String?, onRetry: () -> Unit) = Column(Modifier.fillMaxWidth(), Arrangement.spacedBy(12.dp), Alignment.CenterHorizontally) {
    val me = LocalStore.current.me
    if (link != null) QrCode(link, "あなたの QR コード")
    else Box(Modifier.widthIn(max = if (problem == null) 240.dp else 560.dp).fillMaxWidth().heightIn(min = 240.dp).background(MaterialTheme.colorScheme.surfaceVariant, RoundedCornerShape(16.dp)).padding(16.dp), Alignment.Center) {
        if (problem == null) CircularProgressIndicator()
        else Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Text(problem, textAlign = TextAlign.Center)
            TextButton(onRetry) { Text("もう一度試す") }
        }
    }
    Column(horizontalAlignment = Alignment.CenterHorizontally) {
        Text(me?.name ?: "", style = MaterialTheme.typography.titleMedium, textAlign = TextAlign.Center)
        SelectionContainer { Text("@${me?.handle ?: ""}", color = LocalColors.current.quiet) }
    }
}

/** One thing to choose from a list, with its symbol. */
@Composable internal fun QrRow(icon: ImageVector, text: String, enabled: Boolean = true, isDangerous: Boolean = false, onClick: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    Row(Modifier.fillMaxWidth().clickable(enabled, role = Role.Button, onClick = onClick).heightIn(min = 56.dp).padding(vertical = 8.dp), Arrangement.spacedBy(16.dp), Alignment.CenterVertically) {
        Icon(icon, null, tint = if (!enabled) LocalColors.current.quiet else if (isDangerous) scheme.error else LocalColors.current.accent)
        Text(text, color = if (!enabled) LocalColors.current.quiet else if (isDangerous) scheme.error else scheme.onSurface, style = MaterialTheme.typography.bodyLarge)
    }
}

@Composable private fun CopyLink(link: String) {
    val context = LocalContext.current
    var copied by remember(link) { mutableStateOf(false) }
    LaunchedEffect(copied) { if (copied) { delay(2000); copied = false } }
    QrRow(if (copied) Icons.Default.Check else Icons.Default.Link, if (copied) "コピーしました" else "招待リンクをコピー") {
        context.getSystemService<ClipboardManager>()?.setPrimaryClip(ClipData.newPlainText("招待リンク", link))
        copied = true
    }
}

/** Finds someone by ID. A pasted invite link works here too. */
@Composable private fun SearchPage(text: String, onText: (String) -> Unit, onBack: () -> Unit, onFound: (Found) -> Unit) {
    val store = LocalStore.current
    val work = rememberWork()
    val focus = remember { FocusRequester() }
    val trimmed = text.trim()
    fun search() { if (trimmed.isNotEmpty()) work.run { onFound(store.lookUp(Invite.code(trimmed)?.let { Found.Source.ByInvite(it) } ?: Found.Source.Id(trimmed))) } }
    LaunchedEffect(Unit) { focus.requestFocus() }
    FormPage("ID かリンクで探す", onBack) {
        OutlinedTextField(text, { onText(it); work.error = null }, Modifier.fillMaxWidth().focusRequester(focus), label = { Text("ID または招待リンク") }, singleLine = true,
            supportingText = { Text("ID は、相手の「友だちを追加」の画面に出ています。") },
            keyboardOptions = KeyboardOptions(KeyboardCapitalization.None, autoCorrectEnabled = false, keyboardType = KeyboardType.Password, imeAction = ImeAction.Search),
            keyboardActions = KeyboardActions(onSearch = { search() }))
        QrProblem(work.error)
        MainButton("探す", trimmed.isNotEmpty(), work.busy) { search() }
    }
}

/** What went wrong, also read aloud. */
@Composable internal fun QrProblem(text: String?) {
    if (text != null) Text(text, Modifier.semantics { liveRegion = LiveRegionMode.Polite }, color = MaterialTheme.colorScheme.error)
}

/** Opened by an invite link from outside the app. */
@Composable fun InviteScreen(code: Invite.Code) {
    val store = LocalStore.current
    val nav = LocalNav.current
    // Kept when the sign-in turned out to be over, to go on after the next one.
    DisposableEffect(code) { onDispose { if (store.token == null) store.openedInvite = code } }
    key(code) { FindPersonPage(Found.Source.ByInvite(code)) { nav.back() } }
}

/** Finds a person, then shows them. */
@Composable internal fun FindPersonPage(source: Found.Source, onBack: () -> Unit) {
    val store = LocalStore.current
    var found: Found? by remember(source) { mutableStateOf(null) }
    var problem: Exception? by remember(source) { mutableStateOf(null) }
    var tries by remember { mutableIntStateOf(0) }
    LaunchedEffect(source, tries) {
        problem = null
        try { found = store.lookUp(source) } catch (e: CancellationException) { throw e } catch (e: Exception) { problem = e }
    }
    found?.let { return PersonPage(it, onBack) }
    Page("友だちを追加", onBack) { inside ->
        Box(Modifier.fillMaxSize().padding(inside)) {
            when (val e = problem) {
                null -> Waiting()
                // An invite that has ended stays that way.
                else -> QrTrouble(Icons.Default.PersonOff, "開けませんでした", e.message ?: "", if ((e as? ApiError)?.status == 404) null else "もう一度試す") { tries++ }
            }
        }
    }
}

@Composable private fun QrTrouble(icon: ImageVector, title: String, text: String, button: String? = null, onClick: () -> Unit = {}) =
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(32.dp), Arrangement.spacedBy(12.dp, Alignment.CenterVertically), Alignment.CenterHorizontally) {
        Icon(icon, null, Modifier.size(48.dp), LocalColors.current.quiet)
        Text(title, style = MaterialTheme.typography.titleLarge, textAlign = TextAlign.Center)
        Text(text, color = LocalColors.current.quiet, textAlign = TextAlign.Center)
        if (button != null) OutlinedButton(onClick, Modifier.heightIn(min = 48.dp)) { Text(button) }
    }

/** Shows who was found before anything is sent to them. */
@Composable internal fun PersonPage(found: Found, onBack: () -> Unit) {
    val store = LocalStore.current
    val nav = LocalNav.current
    val quiet = LocalColors.current.quiet
    val user = found.user
    var asked by remember(found) { mutableStateOf(false) }
    val work = rememberLasting(found)
    // Follows the live list, so an answer from the other person shows at once.
    val status = when {
        found.status == Found.Status.Me -> Found.Status.Me
        store.friends.any { it.id == user.id } -> Found.Status.Friends
        store.requests.any { it.id == user.id } && !found.byInvite -> Found.Status.Asking
        asked -> Found.Status.Asked
        // An invite can still settle a request that is waiting.
        found.byInvite || found.status == Found.Status.Friends || found.status == Found.Status.Asking -> Found.Status.None
        else -> found.status
    }
    val add = { work.run { asked = !store.add(found) } }
    FormPage("友だちを追加", onBack) {
        Column(Modifier.fillMaxWidth().padding(vertical = 24.dp), Arrangement.spacedBy(20.dp), Alignment.CenterHorizontally) {
            Avatar(user.name, size = 74.dp, id = user.id)
            Column(horizontalAlignment = Alignment.CenterHorizontally) {
                Text(user.name, style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.Bold, textAlign = TextAlign.Center)
                Text("@${user.handle}", color = quiet, textAlign = TextAlign.Center)
                if (user.id != store.me?.id && store.hasMet(user.id)) Row(Modifier.padding(top = 4.dp), Arrangement.spacedBy(6.dp), Alignment.CenterVertically) {
                    Icon(Icons.Outlined.VerifiedUser, null, Modifier.size(18.dp), quiet)
                    Text("会って確認しました", color = quiet, style = MaterialTheme.typography.bodyMedium)
                }
            }
            when (status) {
                Found.Status.Me -> Text("これはあなたです。", color = quiet)
                Found.Status.Friends -> {
                    val room = store.directRoom(user.id)
                    if (room == null) CircularProgressIndicator() else {
                        Text("友だちです。", color = quiet)
                        MainButton("トークを開く") { nav.openChat(room.id) }
                    }
                }
                Found.Status.Asked -> Text("友だち申請を送りました。相手が承認すると、トークを始められます。", color = quiet, textAlign = TextAlign.Center)
                Found.Status.Asking -> {
                    Text("友だち申請が届いています。", color = quiet)
                    MainButton("承認", busy = work.busy, onClick = add)
                }
                Found.Status.None -> MainButton(if (found.byInvite) "友だちになる" else "友だち申請を送る", busy = work.busy, onClick = add)
            }
            QrProblem(work.error)
        }
    }
}

// Drawing

/** Always dark on white with a white edge, so that any camera can read it. */
@Composable fun QrCode(text: String, label: String) {
    val code = remember(text) { Encoder.encode(text, ErrorCorrectionLevel.M).matrix }
    Canvas(Modifier.widthIn(max = 240.dp).fillMaxWidth().aspectRatio(1f).background(Color.White, RoundedCornerShape(16.dp)).semantics { contentDescription = label; role = Role.Image }) {
        // Whole pixels, so that no line between two modules is blurred.
        val side = (size.width / (code.width + 8)).toInt().coerceAtLeast(1)
        val start = ((size.width - side * code.width) / 2).toInt()
        for (y in 0 until code.height) for (x in 0 until code.width) if (code.get(x, y).toInt() == 1)
            drawRect(Color.Black, Offset((start + x * side).toFloat(), (start + y * side).toFloat()), androidx.compose.ui.geometry.Size(side.toFloat(), side.toFloat()))
    }
}

// Reading with the camera

internal fun hasCamera(context: Context): Boolean = context.packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY)

/** The scanner as a page. [read] returns true once it has what it needs. */
@Composable internal fun QrScanPage(hint: String, mistake: String, onBack: () -> Unit, read: (String) -> Boolean) {
    // Counts up, so that another wrong code shows for its full time.
    var wrong by remember { mutableIntStateOf(0) }
    LaunchedEffect(wrong) { if (wrong > 0) { delay(3000); wrong = 0 } }
    Page("QR コードを読み取る", onBack) { inside ->
        Box(Modifier.fillMaxSize().padding(inside)) { QrCamera(if (wrong > 0) mistake else hint) { if (!read(it)) wrong++ } }
    }
}

/** What the camera sees. Says every text that it reads once. */
@Composable fun QrScanner(onText: (String) -> Unit) = QrCamera(null, onText)

@Composable private fun QrCamera(hint: String?, onText: (String) -> Unit) {
    val context = LocalContext.current
    fun isAllowed() = ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED
    var allowed: Boolean? by remember { mutableStateOf(if (isAllowed()) true else null) }
    var broken by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) { if (allowed == null) allowed = MainActivity.current?.ask(Manifest.permission.CAMERA) ?: false }
    // Back from the settings.
    LifecycleResumeEffect(Unit) { if (isAllowed()) allowed = true; onPauseOrDispose {} }
    // A place that scrolls has no height of its own.
    BoxWithConstraints(Modifier.fillMaxSize()) { Box(if (constraints.hasBoundedHeight) Modifier.fillMaxSize() else Modifier.fillMaxWidth().height(400.dp), Alignment.BottomCenter) {
        when {
            broken -> QrTrouble(Icons.Default.NoPhotography, "カメラを使えません", "ほかのアプリがカメラを使っていないか、確かめてください。", "もう一度試す") { broken = false }
            allowed == true -> {
                QrPreview(Modifier.matchParentSize(), { broken = true }, onText)
                if (hint != null) Surface(Modifier.padding(24.dp).semantics { liveRegion = LiveRegionMode.Polite }, RoundedCornerShape(24.dp), MaterialTheme.colorScheme.surface) {
                    Text(hint, Modifier.padding(horizontal = 16.dp, vertical = 10.dp), textAlign = TextAlign.Center)
                }
            }
            allowed == false -> QrTrouble(Icons.Default.NoPhotography, "カメラを使えません", "設定で、カメラの使用を許可してください。", "設定を開く") {
                context.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", context.packageName, null)))
            }
            else -> Waiting()
        }
    } }
}

@Composable private fun QrPreview(modifier: Modifier, onBroken: () -> Unit, onText: (String) -> Unit) {
    val context = LocalContext.current
    val owner = LocalLifecycleOwner.current
    val say by rememberUpdatedState(onText)
    val fail by rememberUpdatedState(onBroken)
    // Drawn as part of the page, so that it stays within its place.
    val view = remember { PreviewView(context).apply { implementationMode = PreviewView.ImplementationMode.COMPATIBLE } }
    AndroidView({ view }, modifier)
    LaunchedEffect(owner) {
        val texts = Channel<String>(Channel.UNLIMITED)
        val worker = Executors.newSingleThreadExecutor()
        // A bot's code is dense, so the usual 640 x 480 would not do.
        val analysis = ImageAnalysis.Builder().setResolutionSelector(ResolutionSelector.Builder()
            .setAspectRatioStrategy(AspectRatioStrategy.RATIO_16_9_FALLBACK_AUTO_STRATEGY)
            .setResolutionStrategy(ResolutionStrategy(Size(1280, 720), ResolutionStrategy.FALLBACK_RULE_CLOSEST_HIGHER_THEN_LOWER)).build()).build()
        val preview = Preview.Builder().build()
        var provider: ProcessCameraProvider? = null
        try {
            provider = ProcessCameraProvider.awaitInstance(context)
            val reader = MultiFormatReader().apply { setHints(qrHints) }
            val told = mutableSetOf<String>()
            analysis.setAnalyzer(worker) { image -> image.use { frame -> reader.read(frame)?.let { if (told.add(it)) texts.trySend(it) } } }
            preview.surfaceProvider = view.surfaceProvider
            val side = if (provider.hasCamera(CameraSelector.DEFAULT_BACK_CAMERA)) CameraSelector.DEFAULT_BACK_CAMERA else CameraSelector.DEFAULT_FRONT_CAMERA
            provider.bindToLifecycle(owner, side, preview, analysis)
            for (text in texts) say(text)
        } catch (e: CancellationException) { throw e } catch (_: Exception) { fail() } finally {
            analysis.clearAnalyzer()
            provider?.unbind(preview, analysis)
            worker.shutdown()
        }
    }
}

/** Also light on dark, as a terminal may show it. */
private val qrHints = mapOf(DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE), DecodeHintType.TRY_HARDER to true, DecodeHintType.ALSO_INVERTED to true)

private fun MultiFormatReader.read(frame: ImageProxy): String? {
    val plane = frame.planes[0]
    // The last row may come without its padding.
    val bytes = ByteArray(plane.rowStride * frame.height)
    plane.buffer.rewind()
    plane.buffer.get(bytes, 0, minOf(bytes.size, plane.buffer.remaining()))
    val source = PlanarYUVLuminanceSource(bytes, plane.rowStride, frame.height, 0, 0, frame.width, frame.height, false)
    return try { decodeWithState(BinaryBitmap(HybridBinarizer(source))).text } catch (_: Exception) { null } finally { reset() }
}

// Reading from a photo

internal class QrPhoto(val busy: Boolean, val start: () -> Unit)

/** Lets a photo be chosen and reads the codes in it. [isRight]: what is looked for. Nothing at all: the photo cannot be read. */
@Composable internal fun rememberQrPhoto(isRight: (String) -> Boolean, onRead: (List<String>?) -> Unit): QrPhoto {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    val done by rememberUpdatedState(onRead)
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        if (uri != null && !busy) scope.launch {
            busy = true
            try { done(readQr(context, uri, isRight)) } finally { busy = false }
        }
    }
    return QrPhoto(busy) { picker.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) }
}

private suspend fun readQr(context: Context, uri: Uri, isRight: (String) -> Boolean): List<String>? = withContext(Dispatchers.IO) {
    val texts = mutableSetOf<String>()
    var opened = false
    var longest = Int.MAX_VALUE
    // A blurred code is easier to find when it is small, a tiny one when it is large.
    for (wanted in listOf(1600, 3200, 800)) {
        if (opened && wanted > 1600 && longest <= 1600) continue
        val image = try { decode(context, uri, wanted) { longest = it } } catch (_: Exception) { continue } catch (_: OutOfMemoryError) { continue }
        opened = true
        try {
            val pixels = IntArray(image.width * image.height)
            image.getPixels(pixels, 0, image.width, 0, 0, image.width, image.height)
            val source = RGBLuminanceSource(image.width, image.height, pixels)
            maybe { QRCodeMultiReader().decodeMultiple(BinaryBitmap(HybridBinarizer(source)), qrHints) }?.forEach { texts += it.text }
            if (texts.none(isRight)) maybe { MultiFormatReader().decode(BinaryBitmap(HybridBinarizer(source)), qrHints) }?.let { texts += it.text }
        } catch (_: OutOfMemoryError) {} finally { image.recycle() }
        if (texts.any(isRight)) break
    }
    if (opened) texts.toList() else null
}

private fun decode(context: Context, uri: Uri, wanted: Int, onSize: (Int) -> Unit): Bitmap =
    ImageDecoder.decodeBitmap(ImageDecoder.createSource(context.contentResolver, uri)) { decoder, info, _ ->
        val longest = maxOf(info.size.width, info.size.height)
        onSize(longest)
        val scale = minOf(1f, wanted.toFloat() / longest)
        decoder.setTargetSize((info.size.width * scale).toInt().coerceAtLeast(1), (info.size.height * scale).toInt().coerceAtLeast(1))
        decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
        // White behind a picture that can be seen through.
        decoder.setPostProcessor { it.drawColor(android.graphics.Color.WHITE, PorterDuff.Mode.DST_OVER); PixelFormat.OPAQUE }
    }
