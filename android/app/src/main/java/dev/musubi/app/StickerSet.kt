package dev.musubi.app

import android.graphics.Bitmap
import android.util.Base64
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable

/** Several stickers of one [character], drawn together. The server goes on with them when the app is closed, and then rings.
 * What it has is sealed with a key of the order that asked for it, and each is kept here as soon as it is fetched.
 * The Apple apps have the same in StickerSet.swift. */
class StickerSet(private val store: Store, val character: Bitmap) {
    @Serializable enum class Stage { Waiting, Drawing, Done, Failed }
    /** [pose]: what the AI is told. [image]: without the words. [made]: with them. */
    data class Piece(val pose: String, val words: String, val stage: Stage = Stage.Waiting, val image: Bitmap? = null, val made: Bitmap? = null, val kept: OwnSticker? = null, val trouble: String? = null)

    /** [left]: what is still to be fetched, from its number in the order to its number here. */
    @Serializable private data class Order(val id: String, val key: String, val left: Map<Int, Int>, val isRedo: Boolean = false, val isSent: Boolean = false)
    /** [from]: a picture to go by. */
    @Serializable class Asked(val id: String, val key: String, val from: String?, val wishes: List<String>, val style: String? = null)
    @Serializable class Progress(val pieces: List<String>, /** Whether this phone will hear of it. */ val rings: Boolean = false)
    @Serializable private class SavedPiece(val pose: String, val words: String, val stage: Stage, val kept: String?, val trouble: String?)
    @Serializable private class Saved(val character: String, val redos: Int, val pieces: List<SavedPiece>, val orders: List<Order>)

    var pieces: List<Piece> by mutableStateOf(IDEAS.map { (words, pose) -> Piece(pose, words) })
        private set
    var isBegun by mutableStateOf(false)
        private set
    /** How many good ones may still be drawn anew. */
    var redos by mutableIntStateOf(REDOS)
        private set
    private var orders: List<Order> by mutableStateOf(emptyList())
    /** The server has all of it, so that the app may be closed. */
    val isHandedOver: Boolean get() = orders.all { it.isSent }
    var rings by mutableStateOf(false)
        private set
    /** About all of it. */
    var trouble: String? by mutableStateOf(null)
        private set
    /** On screen, so that nobody has to be told. */
    var isShown = false
    val done: Int get() = pieces.count { it.stage == Stage.Done }
    val isBusy: Boolean get() = pieces.any { it.stage == Stage.Drawing }
    private val work = SupervisorJob()
    private var following: Job? = null

    /** The server goes on. */
    fun stop() = work.cancel()

    /** Nobody wants the rest any more. */
    fun giveUp() {
        stop()
        store.keepWork(Vault.Work.Set, null)
        for (order in orders) lasting.launch { try { store.clearSet(order.id) } catch (e: CancellationException) { throw e } catch (_: Exception) {} }
        orders = emptyList()
    }

    private fun change(at: Int, to: (Piece) -> Piece) { pieces = pieces.mapIndexed { n, piece -> if (n == at) to(piece) else piece } }

    private fun save() { val picture = store.maker.code(character);  store.keepWork(Vault.Work.Set, plain.encodeToString(Saved(picture, redos, pieces.map { SavedPiece(it.pose, it.words, it.stage, it.kept?.id, it.trouble) }, orders))) }

    fun begin() { if (!isBegun) { isBegun = true; ask(pieces.indices.toList(), isRedo = false) } }

    fun edit(at: Int, pose: String, words: String) {
        val before = pieces[at]
        if (before.stage == Stage.Drawing) return
        change(at) { it.copy(pose = pose.trim().ifEmpty { it.pose }, words = words.trim()) }
        if (before.image != null && before.words != words.trim()) lasting.launch(work) { put(at, before.image, isNew = false) }
        else if (isBegun) save()
    }

    fun drawAgain(at: Int) {
        val isGood = pieces[at].stage == Stage.Done
        if (pieces[at].stage == Stage.Drawing || isGood && redos == 0) return
        if (isGood) redos--
        ask(listOf(at), isGood)
    }

    private fun ask(which: List<Int>, isRedo: Boolean) {
        trouble = null
        for (at in which) change(at) { it.copy(stage = Stage.Drawing, trouble = null) }
        orders = orders + Order(random(16), random(32), which.withIndex().associate { (n, at) -> n to at }, isRedo)
        // Before it is sent, so that it can be asked for whatever happens.
        save()
        follow()
        lasting.launch { Reminders.askOnce() }
    }

    /** Only while the app is on screen. Otherwise nobody would be rung, because all was fetched already. */
    fun follow() {
        if (following?.isActive == true) return
        following = lasting.launch(work) {
            // One may be asked for while the last line waits.
            while (orders.isNotEmpty()) {
                if (Calls.isVisible) for (order in orders) step(order)
                if (orders.isNotEmpty()) delay(if (Calls.isVisible) 2500 else 1000) else store.maker.look()
            }
            if (isShown) Push.forgetStickers() else Push.stickers("set", done > 0)
        }
    }

    private fun change(order: Order, to: Order?) { orders = orders.mapNotNull { if (it.id == order.id) to else it }; save() }

    private suspend fun step(first: Order) {
        var order = first
        try {
            if (!order.isSent) {
                val from = withContext(Dispatchers.Default) { Base64.encodeToString(Drawing.model(Drawing.png(character)), Base64.NO_WRAP) }
                store.order(Asked(order.id, order.key, from, order.left.toSortedMap().values.map { pieces[it].pose }))
                order = order.copy(isSent = true).also { change(order, it) }
            }
            if (order.left.isNotEmpty()) {
                val now = store.progress(order.id)
                rings = now.rings
                trouble = null
                for ((n, at) in order.left) {
                    when (now.pieces.getOrNull(n)) {
                        "waiting" -> continue
                        "done" -> {
                            val sealed = store.fetchSticker(order.id, n)
                            val image = withContext(Dispatchers.Default) { open(sealed, order.key)?.let { Drawing.decode(it) } }
                            if (image == null) failed(order, at, "この絵は表示できませんでした。") else if (!put(at, image, isNew = true)) failed(order, at, "この端末に保存できませんでした。")
                        }
                        "refused" -> failed(order, at, "この内容の絵は作れません。言葉を変えてお試しください。")
                        else -> failed(order, at, "うまく作れませんでした。もう一度お試しください。")
                    }
                    order = order.copy(left = order.left - n).also { change(order, it) }
                }
            }
            if (order.left.isEmpty()) { store.clearSet(order.id); change(order, null) }
        } catch (e: CancellationException) { throw e } catch (e: Exception) {
            val status = (e as? ApiError)?.status ?: 0
            if (isPassing(status, order.isSent)) { trouble = e.message; return }
            val why = if (order.isSent) LOST else e.message
            if (!order.isSent && order.left.size == pieces.size) {
                // Nothing has begun.
                isBegun = false
                trouble = why
                pieces = pieces.map { it.copy(stage = Stage.Waiting) }
            } else for (at in order.left.values) failed(order, at, why)
            orders = orders.filter { it.id != order.id }
            if (isBegun) save() else store.keepWork(Vault.Work.Set, null)
        }
    }

    private fun failed(order: Order, at: Int, why: String?) {
        if (order.isRedo) redos++
        change(at) { it.copy(stage = if (it.image == null) Stage.Failed else Stage.Done, trouble = why ?: "うまく作れませんでした。") }
    }

    /** In place of the one before, here and among mine. */
    private suspend fun put(at: Int, image: Bitmap, isNew: Boolean): Boolean {
        val words = pieces[at].words
        val (made, picture, plain) = withContext(Dispatchers.Default) { Drawing.sticker(image, words).let { Triple(it, Drawing.png(it), Drawing.png(image)) } }
        // Drawn anew meanwhile. That one gets the words.
        if (!isNew && pieces[at].stage == Stage.Drawing) return true
        if (!store.keep(words, picture, plain)) return false
        val old = pieces[at].kept
        change(at) { it.copy(stage = Stage.Done, image = image, made = made, kept = store.stickers.firstOrNull(), trouble = null) }
        // The same picture has the same id.
        if (old != null && pieces.none { it.kept?.id == old.id }) store.drop(old)
        save()
        return true
    }

    companion object {
        const val REDOS = 2
        const val MOST_POSE = 100
        val IDEAS = listOf(
            "おはよう" to "朝日を浴びて、元気に片手を上げる",
            "おやすみ" to "布団に入って、目を閉じて眠る",
            "ありがとう" to "両手を胸の前で合わせて、うれしそうにほほえむ",
            "ごめんね" to "申し訳なさそうに、頭を下げる",
            "りょうかい" to "自信のある顔で、親指を立てる",
            "おつかれさま" to "湯のみのお茶を、そっと差し出す",
            "やったー" to "両手を上げて、跳びはねて喜ぶ",
            "だいすき" to "大きなハートを抱きしめる",
        )

        const val LOST = "時間がたったので、受け取れませんでした。もう一度お試しください。"

        /** No answer, or none that says anything about this order. It may have got there, and asking again does no harm. */
        fun isPassing(status: Int, isSent: Boolean) = status in listOf(0, 500, 502, 504) || isSent && status in listOf(401, 408, 429, 503)

        fun random(n: Int) = ByteArray(n).also(SecureRandom()::nextBytes).joinToString("") { "%02x".format(it) }

        /** What the server has drawn, sealed with the key of the order. */
        fun open(sealed: ByteArray, key: String): ByteArray? = maybe {
            val secret = SecretKeySpec(key.chunked(2).map { it.toInt(16).toByte() }.toByteArray(), "AES")
            Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.DECRYPT_MODE, secret, GCMParameterSpec(128, sealed, 0, 12)) }.doFinal(sealed, 12, sealed.size - 12)
        }

        fun restore(store: Store, text: String): StickerSet? = maybe {
            val saved = plain.decodeFromString<Saved>(text)
            val character = Drawing.decode(Base64.decode(saved.character, Base64.DEFAULT)) ?: return null
            // As it was, so that the talk knows it again.
            store.maker.know(character, saved.character)
            StickerSet(store, character).apply {
                isBegun = true
                redos = saved.redos
                orders = saved.orders
                pieces = saved.pieces.map { p ->
                    val kept = store.stickers.firstOrNull { it.id == p.kept }
                    fun picture(plain: Boolean) = kept?.let { store.picture(it, plain) }?.let { Drawing.decode(it) }
                    val image = picture(true)
                    // Somebody may have deleted it among mine.
                    val isGone = p.stage == Stage.Done && image == null
                    Piece(p.pose, p.words, if (isGone) Stage.Failed else p.stage, image, picture(false), kept, if (isGone) "削除したスタンプです。" else p.trouble)
                }
            }
        }
    }
}

@Composable internal fun StickerSetPage(set: StickerSet, modifier: Modifier, onClose: () -> Unit) {
    val maker = LocalStore.current.maker
    val colors = LocalColors.current
    var editing: Int? by remember { mutableStateOf(null) }
    val left = maker.about?.left ?: 0
    LaunchedEffect(Unit) { maker.look() }
    DisposableEffect(set) { set.isShown = true; Push.forgetStickers(); onDispose { set.isShown = false } }
    Column(modifier.fillMaxWidth()) {
        LazyVerticalGrid(GridCells.Adaptive(150.dp), Modifier.weight(1f), contentPadding = PaddingValues(horizontal = 16.dp, vertical = 8.dp), horizontalArrangement = Arrangement.spacedBy(10.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            item("about", { GridItemSpan(maxLineSpan) }) {
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Image(remember(set) { Drawing.sticker(set.character, "").asImageBitmap() }, "このキャラ", Modifier.size(84.dp))
                    Text(when {
                        !set.isBegun -> "このキャラで、次の8枚を描きます。押すと、ポーズと文字を変えられます。"
                        set.isBusy && !set.isHandedOver -> "サーバーに頼んでいます。"
                        set.isBusy -> "描いています（${set.done}/${set.pieces.size}枚）。数分かかります。" + if (set.rings) "アプリを閉じて大丈夫です。できたら通知します。" else "アプリを閉じても続けます。あとでまた開いてください。"
                        set.done == set.pieces.size -> "${set.done}枚できました。「自分のスタンプ」に入っています。"
                        else -> "${set.done}枚できました。描けなかったものは、押すともう一度試せます。"
                    }, Modifier.semantics { liveRegion = LiveRegionMode.Polite })
                }
            }
            items(set.pieces.size) { at -> PieceCell(set.pieces[at]) { editing = at } }
        }
        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 10.dp), Arrangement.spacedBy(8.dp)) {
            set.trouble?.let { Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall) }
            if (!set.isBegun) {
                // Where the price goes, once there is one.
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text("${set.pieces.size}枚セット", Modifier.weight(1f), fontWeight = FontWeight.Bold)
                    Text("試用中は無料", color = colors.accent, fontWeight = FontWeight.Bold)
                }
                Text("気に入らない絵は、${StickerSet.REDOS}枚まで描き直せます。文字は何度でも変えられます。描いている間、アプリを閉じて大丈夫です。", color = colors.quiet, style = MaterialTheme.typography.bodySmall)
                MainButton("${set.pieces.size}枚を描く", enabled = maker.canDraw && left >= set.pieces.size) { set.begin() }
                if (maker.about != null && left < set.pieces.size) Text("今日の残りは${left}枚なので、セットは作れません。明日の朝9時を過ぎると、また作れます。", color = colors.quiet, style = MaterialTheme.typography.bodySmall)
            } else {
                Text("描き直しは、あと${set.redos}枚できます。絵を押してください。", color = colors.quiet, style = MaterialTheme.typography.bodySmall)
                if (set.isHandedOver) MainButton("トークに戻る", onClick = onClose)
            }
        }
    }
    editing?.let { at -> PieceEditor(set, at) { editing = null } }
}

@Composable private fun PieceCell(piece: StickerSet.Piece, onEdit: () -> Unit) {
    val colors = LocalColors.current
    val quiet = MaterialTheme.typography.bodySmall
    Column(Modifier.clip(RoundedCornerShape(16.dp)).background(colors.received).clickable(piece.stage != StickerSet.Stage.Drawing, "変える", Role.Button, onClick = onEdit).padding(10.dp), Arrangement.spacedBy(4.dp), Alignment.CenterHorizontally) {
        Box(Modifier.fillMaxWidth().aspectRatio(1f), Alignment.Center) {
            piece.made?.let { made -> Image(remember(made) { made.asImageBitmap() }, piece.words.ifEmpty { piece.pose }, Modifier.fillMaxSize(), alpha = if (piece.stage == StickerSet.Stage.Drawing) 0.3f else 1f) }
            when {
                piece.stage == StickerSet.Stage.Drawing -> CircularProgressIndicator(Modifier.size(28.dp))
                piece.made != null -> {}
                piece.stage == StickerSet.Stage.Failed -> Text(piece.trouble.orEmpty(), color = MaterialTheme.colorScheme.error, textAlign = TextAlign.Center, style = quiet)
                else -> Text(piece.pose, color = colors.quiet, textAlign = TextAlign.Center, style = MaterialTheme.typography.bodyMedium)
            }
        }
        if (piece.made == null) Text(piece.words.ifEmpty { "文字なし" }, fontWeight = FontWeight.Bold, textAlign = TextAlign.Center)
        else piece.trouble?.let { Text(it, color = MaterialTheme.colorScheme.error, style = quiet) }
    }
}

@Composable private fun PieceEditor(set: StickerSet, at: Int, onClose: () -> Unit) {
    val piece = set.pieces[at]
    var pose by remember { mutableStateOf(piece.pose) }
    var words by remember { mutableStateOf(piece.words) }
    val isDone = piece.stage == StickerSet.Stage.Done
    val canDraw = LocalStore.current.maker.canDraw
    fun cut(text: String, most: Int) = text.replace("\n", "").let { it.substring(0, it.offsetByCodePoints(0, minOf(most, it.codePointCount(0, it.length)))) }
    AlertDialog(onClose, title = { Text("ポーズと文字") }, text = {
        Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(10.dp)) {
            OutlinedTextField(pose, { pose = cut(it, StickerSet.MOST_POSE) }, Modifier.fillMaxWidth(), label = { Text("ポーズや表情") }, maxLines = 4)
            OutlinedTextField(words, { words = cut(it, Drawing.MOST_WORDS) }, Modifier.fillMaxWidth(), label = { Text("文字（${Drawing.MOST_WORDS}文字まで）") }, singleLine = true)
            if (isDone) Text("ポーズを変えたときは、「描き直す」を押してください。", color = LocalColors.current.quiet, style = MaterialTheme.typography.bodySmall)
        }
    }, confirmButton = {
        if (set.isBegun) TextButton({ set.edit(at, pose, words); set.drawAgain(at); onClose() }, enabled = canDraw && (!isDone || set.redos > 0)) { Text(if (isDone) "描き直す（あと${set.redos}枚）" else "もう一度描く") }
        if (!set.isBegun || isDone) TextButton({ set.edit(at, pose, words); onClose() }) { Text(if (isDone) "文字を決定" else "決定") }
    }, dismissButton = { TextButton(onClose) { Text("キャンセル") } })
}
